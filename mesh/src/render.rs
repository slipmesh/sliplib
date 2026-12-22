//! A node's `awg` and `router` configs.

use crate::addressing;
use crate::mtu::MtuError;
use crate::network::{Mesh, PRIVATE_KEY, UnknownNode};
use crate::secrets::{MissingSecret, unminted};
use sliplib_config::awg::{AwgConfig, InterfaceEntry, PeerEndpoint, PeerEntry};
use sliplib_config::router::{
    AnnounceEntry, BfdSettings, BgpPeerEntry, Loopbacks, NodeIdentity, OspfSettings, RouterConfig,
};
use sliplib_config::v2::network::{LinkKind, Node, uplink_mark};
use sliplib_config::v2::{Name, Platform};
use sliplib_config::{Obfuscation, ObfuscationError, Prefix, Range};
use sliplib_net::{Ipv4Net, Ipv6Net};
use sliplib_secrets::wireguard::KeyError;
use std::net::{IpAddr, Ipv6Addr};

/// Each names the node and which config; the cause is its source.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    #[error("rendering awg config for node {node:?}")]
    RenderingAwg {
        node: String,
        #[source]
        source: RenderError,
    },
    #[error(
        "node {node:?}: the interface name {interface:?} is longer than 15 bytes (IFNAMSIZ) - shorten the name of the node it leads to, or `mesh.interface_prefix`"
    )]
    InterfaceNameTooLong { node: String, interface: String },
    #[error(
        "node {node:?}, interface {interface:?}: the kernel module refuses or mishandles this obfuscation"
    )]
    Obfuscation {
        node: String,
        interface: String,
        #[source]
        source: ObfuscationError,
    },
}

#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum RenderError {
    #[error(transparent)]
    MissingSecret(#[from] MissingSecret),
    #[error(transparent)]
    UnknownNode(#[from] UnknownNode),
    #[error(transparent)]
    Mtu(#[from] MtuError),
    #[error("node {node:?}: {PRIVATE_KEY}")]
    Key {
        node: String,
        #[source]
        source: KeyError,
    },
}

type Result<T> = std::result::Result<T, RenderError>;

/// The nodes it holds a session with, at their IPv6 loopbacks.
pub(crate) fn bgp_peers_for(mesh: &Mesh<'_>, node_name: &str) -> Vec<BgpPeerEntry> {
    mesh.network()
        .nodes
        .iter()
        .filter(|(name, _)| {
            name.as_str() != node_name && mesh.sessions.joins(node_name, name.as_str())
        })
        .map(|(name, node)| BgpPeerEntry {
            name: name.to_string(),
            address: mesh.addresses(node).loopback.ipv6.0.addr(),
            rr_client: mesh.sessions.reflects(node_name, name.as_str()),
        })
        .collect()
}

/// What every end of the mesh runs, whatever its platform: a hello or dead changed at one end
/// alone breaks its adjacencies.
const OSPF: OspfSettings = OspfSettings {
    hello_s: 10,
    dead_s: 40,
    cost: 10,
};

/// The loopbacks, and a link-local without which OSPFv3 originates no prefix of the interface.
/// Talos and OpenWrt derive it from the IPv6 loopback; RouterOS shares its links' one, and has none
/// on no link.
fn router_loopback_addresses(mesh: &Mesh<'_>, name: &str, node: &Node) -> Vec<Prefix> {
    let own = mesh.addresses(node);
    let Loopbacks { ipv4, ipv6 } = own.loopback;
    let link_local = match node.platform {
        Platform::Talos | Platform::OpenWRT => {
            Some(addressing::link_local_from_loopback(ipv6.0.addr()))
        }
        Platform::RouterOS => mesh.needs_a_key(name).then_some(own.link_local),
    };
    let mut addresses = vec![Prefix(ipv4.0.into()), Prefix(ipv6.0.into())];
    addresses.extend(link_local.map(link_local_prefix));
    addresses
}

fn link_local_prefix(address: Ipv6Addr) -> Prefix {
    // 64 is a prefix length an IPv6 address takes, so the host's is never the one used.
    Prefix(Ipv6Net::new(address, 64).unwrap_or(address.into()).into())
}

pub(crate) fn render_router_config(mesh: &Mesh<'_>, name: &str, node: &Node) -> RouterConfig {
    let routing = &mesh.network().routing;
    RouterConfig {
        node: NodeIdentity {
            loopback_addresses: mesh.addresses(node).loopback,
        },
        bgp_as: routing.bgp.number,
        bgp_peers: bgp_peers_for(mesh, name),
        router_loopback_addresses: router_loopback_addresses(mesh, name, node),
        bfd: routing.bfd.as_ref().map(|bfd| BfdSettings {
            min_rx_ms: bfd.min_rx_ms,
            min_tx_ms: bfd.min_tx_ms,
            multiplier: bfd.multiplier,
        }),
        ospf: OSPF,
        ospf_interfaces: vec![mesh.links_pattern()],
        direct_interfaces: mesh.direct_interfaces(node),
        learn: node.routing.learn.clone(),
        announce: node
            .routing
            .announce
            .iter()
            .map(|&net| AnnounceEntry { net })
            .collect(),
    }
}

fn key_of(node: &str) -> impl Fn(KeyError) -> RenderError {
    move |source| RenderError::Key {
        node: node.to_owned(),
        source,
    }
}

/// One per link, named after the peer: peers know each other by key.
fn mesh_interfaces_for(
    mesh: &Mesh<'_>,
    node_name: &str,
    node: &Node,
) -> Result<Vec<InterfaceEntry>> {
    let own_private_key = node.private_key();
    if own_private_key.is_none() && mesh.needs_a_key(node_name) {
        return Err(MissingSecret(format!("node {node_name:?}: {PRIVATE_KEY} is not set")).into());
    }
    // Decoded whether or not a link uses it: else the daemon would refuse it while running.
    if let Some(own_private_key) = own_private_key {
        own_private_key.public_key().map_err(key_of(node_name))?;
    }

    // Before the links: what refuses the mesh MTU stops a node on no link too.
    let mtu = crate::mtu::mesh_mtu(mesh)?;
    let fwmark = uplink_mark(&mesh.network().routing.classes);
    // Only a node on no link has none.
    let Some(own_private_key) = own_private_key else {
        return Ok(Vec::new());
    };
    let own = mesh.addresses(node);
    let mut out = Vec::new();
    for (link_name, link) in &mesh.network().mesh.links {
        let Some(peer_name) = link.other_end(node_name).map(Name::as_str) else {
            continue;
        };
        let peer_node = &mesh.network().nodes[peer_name];
        let peer_private_key = peer_node.private_key().ok_or_else(|| {
            MissingSecret(format!("node {peer_name:?}: {PRIVATE_KEY} is not set"))
        })?;
        let obfuscation = minted_obfuscation(
            &link.kind.obfuscation(),
            matches!(link.kind, LinkKind::Wireguard(_)),
            &format!("mesh link {link_name}"),
        )?;
        let port = link.kind.port().get();

        let mut addresses = vec![link_local_prefix(own.link_local)];
        if let Some(tunnel_v4) = own.tunnel_ipv4 {
            addresses.push(Prefix(IpAddr::V4(tunnel_v4).into()));
        }

        let endpoint = peer_node
            .underlay()
            .and_then(|underlay| underlay.endpoint.as_ref())
            .map(|endpoint| PeerEndpoint::new(endpoint.clone(), port));
        let persistent_keepalive = endpoint.is_some().then(|| keepalive_of(&link.kind));

        let interface = InterfaceEntry {
            name: format!("{}{peer_name}", mesh.interface_prefix()),
            listen_port: port,
            addresses,
            private_key: own_private_key.clone(),
            obfuscation,
            mtu,
            fwmark,
            peers: vec![PeerEntry {
                public_key: peer_private_key.public_key().map_err(key_of(peer_name))?,
                name: peer_name.to_owned(),
                endpoint,
                allowed_ips: full_tunnel(),
                persistent_keepalive,
            }],
        };
        out.push(interface);
    }
    Ok(out)
}

/// A mesh link's peer is the next hop for whatever the router sends it.
fn full_tunnel() -> Vec<Prefix> {
    vec![
        Prefix(Ipv4Net::default().into()),
        Prefix(Ipv6Net::default().into()),
    ]
}

/// On a `wireguard` link that sets none: what WireGuard's tools suggest behind NAT.
const PLAIN_KEEPALIVE: Range<u16> = Range::constant(25, 25);

/// On `amneziawg`: drawn anew at every timer, so they are no clock to tell it by.
const OBFUSCATED_KEEPALIVE: Range<u16> = Range::constant(20, 30);

/// The link's own, or the default of its type.
fn keepalive_of(kind: &LinkKind) -> Range<u16> {
    kind.persistent_keepalive().unwrap_or(match kind {
        LinkKind::Wireguard(_) => PLAIN_KEEPALIVE,
        LinkKind::Amneziawg(_) => OBFUSCATED_KEEPALIVE,
    })
}

pub(crate) fn render_awg_config(
    mesh: &Mesh<'_>,
    node_name: &str,
    node: &Node,
) -> Result<AwgConfig> {
    Ok(AwgConfig {
        interface_prefix: mesh.interface_prefix.clone(),
        interfaces: mesh_interfaces_for(mesh, node_name, node)?,
    })
}

#[derive(Debug)]
pub struct NodeConfigs {
    pub awg: AwgConfig,
    pub router: RouterConfig,
}

/// Each checked as its node would.
pub fn node_configs(mesh: &Mesh<'_>, host: &str) -> std::result::Result<NodeConfigs, Error> {
    let node = || host.to_owned();
    // As the `awg` config, computed first, would refuse it.
    let found = mesh.node(host).map_err(|source| Error::RenderingAwg {
        node: node(),
        source: source.into(),
    })?;
    let awg_cfg = render_awg_config(mesh, host, found).map_err(|source| Error::RenderingAwg {
        node: node(),
        source,
    })?;
    // Here: a refusal in the running daemon would leave every interface down.
    for iface in &awg_cfg.interfaces {
        if iface.name.len() > 15 {
            return Err(Error::InterfaceNameTooLong {
                node: node(),
                interface: iface.name.clone(),
            });
        }
        iface
            .obfuscation
            .validate()
            .map_err(|source| Error::Obfuscation {
                node: node(),
                interface: iface.name.clone(),
                source,
            })?;
    }
    Ok(NodeConfigs {
        awg: awg_cfg,
        router: render_router_config(mesh, host, found),
    })
}

/// As it is if `plain`. Else refuses one lacking a minted field, and fills in what the file leaves
/// unset, as `written` does.
fn minted_obfuscation(
    obfuscation: &Obfuscation,
    plain: bool,
    what: &str,
) -> std::result::Result<Obfuscation, MissingSecret> {
    let unminted = if plain {
        Vec::new()
    } else {
        unminted(obfuscation)
    };
    if !unminted.is_empty() {
        return Err(MissingSecret(format!(
            "{what}: obfuscation lacks {}",
            unminted.join(", ")
        )));
    }
    Ok(if plain {
        obfuscation.clone()
    } else {
        written(obfuscation)
    })
}

/// Without the decoys left unset, which the daemon clears.
fn written(obfuscation: &Obfuscation) -> Obfuscation {
    Obfuscation {
        i1: obfuscation.i1.clone(),
        i2: obfuscation.i2.clone(),
        i3: obfuscation.i3.clone(),
        i4: obfuscation.i4.clone(),
        i5: obfuscation.i5.clone(),
        ..obfuscation.as_sent()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sliplib_config::Range;
    use sliplib_config::router::InterfacePattern;

    use crate::test_support::{NODE_D, example};

    fn missing_secret(refusal: &Error) -> Option<&MissingSecret> {
        match refusal {
            Error::RenderingAwg {
                source: RenderError::MissingSecret(missing),
                ..
            } => Some(missing),
            _ => None,
        }
    }

    fn configs_of(network: &Mesh<'_>, node: &str) -> std::result::Result<NodeConfigs, Error> {
        super::node_configs(network, node)
    }

    #[test]
    fn an_unknown_node_gets_no_configs() {
        let refusal = configs_of(&example("{}"), "node-x").unwrap_err();
        assert!(
            matches!(&refusal, Error::RenderingAwg { node, .. } if node == "node-x"),
            "{refusal:?}"
        );
    }

    #[test]
    fn a_node_peers_over_bgp_with_every_other_node_at_its_ipv6_loopback() {
        let network = example("{}");
        let peers = super::bgp_peers_for(&network, "node-b");
        let peers: Vec<(&str, String)> = peers
            .iter()
            .map(|peer| (peer.name.as_str(), peer.address.to_string()))
            .collect();
        assert_eq!(
            peers,
            [
                ("node-a", "3fff:0:0:1::1".to_owned()),
                ("node-c", "3fff:0:0:1::3".to_owned()),
                ("router1", "3fff:0:0:1::4".to_owned()),
            ]
        );
    }

    #[test]
    fn a_node_peers_by_its_sessions_and_tells_which_peers_are_its_own_clients() {
        let network =
            example("{routing: {bgp: {sessions: {one: {reflectors: [node-a], clients: [all]}}}}}");
        for (node, peers) in [
            (
                "node-a",
                &[("node-b", true), ("node-c", true), ("router1", true)][..],
            ),
            ("node-b", &[("node-a", false)]),
        ] {
            let entries = super::bgp_peers_for(&network, node);
            let held: Vec<(&str, bool)> = entries
                .iter()
                .map(|peer| (peer.name.as_str(), peer.rr_client))
                .collect();
            assert_eq!(held, peers, "{node}");
        }
    }

    #[test]
    fn a_peer_is_dialed_at_the_host_and_in_the_family_of_its_endpoint() {
        // Both ends of a link are dialed over one family.
        let network = example(
            "{nodes: {node-a: {underlay: {wan: {endpoint: {ipv4: null, ipv6: '2001:db8::1'}}}}, \
             node-b: {underlay: {wan: {endpoint: {ipv4: null, ipv6: '2001:db8::11'}}}}, \
             router1: {underlay: {wan: {endpoint: {ipv4: null, ipv6: '2001:db8::4'}}}}}}",
        );
        let configs = configs_of(&network, "node-a").unwrap();
        let interface = configs
            .awg
            .interfaces
            .iter()
            .find(|interface| interface.name == "mesh-node-b")
            .unwrap();
        let endpoint = interface.peers[0].endpoint.as_ref().unwrap();
        assert_eq!(
            (endpoint.family(), endpoint.host(), endpoint.port()),
            (sliplib_net::Family::Ipv6, "2001:db8::11", 51830)
        );
    }

    #[test]
    fn the_interface_prefix_goes_to_awg_and_names_the_interfaces_and_what_ospf_runs_on() {
        let configs = configs_of(&example("{mesh: {interface_prefix: wg-}}"), "node-a").unwrap();
        assert_eq!(configs.awg.interface_prefix.as_str(), "wg-");
        let names: Vec<&str> = configs
            .awg
            .interfaces
            .iter()
            .map(|interface| interface.name.as_str())
            .collect();
        assert_eq!(names, ["wg-node-b", "wg-node-c", "wg-router1"]);
        let ospf: Vec<&str> = configs
            .router
            .ospf_interfaces
            .iter()
            .map(InterfacePattern::as_str)
            .collect();
        assert_eq!(ospf, ["wg-*"]);
    }

    #[test]
    fn router_lo_holds_the_loopbacks_and_the_link_local_of_its_platform() {
        let network = example(&format!(
            "{{addressing: {{tunnel: {{link_local: fe80::ab:cd00/120}}}}, \
             nodes: {{node-d: {NODE_D}, \
             node-e: {{platform: routeros, node_id: 0.0.0.6, underlay: {{wan: {{}}}}}}, \
             node-f: {{platform: openwrt, node_id: 0.0.0.7, underlay: {{wan: {{}}}}}}}}}}"
        ));
        let router_lo = |node| {
            configs_of(&network, node)
                .unwrap()
                .router
                .router_loopback_addresses
                .iter()
                .map(|address| address.0.to_string())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            router_lo("node-a"),
            ["198.51.100.1/32", "3fff:0:0:1::1/128", "fe80::1/64"]
        );
        assert_eq!(
            router_lo("router1"),
            ["198.51.100.4/32", "3fff:0:0:1::4/128", "fe80::ab:cd04/64"]
        );
        assert_eq!(
            router_lo("node-d"),
            ["198.51.100.5/32", "3fff:0:0:1::5/128", "fe80::5/64"]
        );
        assert_eq!(
            router_lo("node-e"),
            ["198.51.100.6/32", "3fff:0:0:1::6/128"]
        );
        assert_eq!(
            router_lo("node-f"),
            ["198.51.100.7/32", "3fff:0:0:1::7/128", "fe80::7/64"]
        );
    }

    #[test]
    fn a_nodes_configs_are_its_rendered_awg_and_router_configs() {
        let network = example("{}");
        let configs = super::node_configs(&network, "node-a").unwrap();
        assert_eq!(
            configs.awg,
            super::render_awg_config(&network, "node-a", network.node("node-a").unwrap()).unwrap()
        );
        assert_eq!(
            configs.router,
            super::render_router_config(&network, "node-a", network.node("node-a").unwrap())
        );
    }

    #[test]
    fn a_node_whose_own_key_or_a_peers_is_not_written_is_refused_for_a_missing_secret() {
        let network = example("{nodes: {node-b: {wireguard: null}}}");
        for node in ["node-b", "node-a"] {
            let refusal = configs_of(&network, node).unwrap_err();
            assert!(
                matches!(&refusal, Error::RenderingAwg { node: refused, .. } if refused == node),
                "{node}: {refusal:?}"
            );
            let missing = missing_secret(&refusal).map(ToString::to_string);
            assert!(
                missing.is_some_and(|missing| missing.contains("node-b")
                    && missing.contains("wireguard.private_key")),
                "{node}: {refusal:?}"
            );
        }
        configs_of(&network, "node-c").unwrap();
    }

    #[test]
    fn a_key_that_does_not_decode_refuses_its_node_and_its_peers_and_no_secret_cures_it() {
        let network = example("{nodes: {node-b: {wireguard: {private_key: not a key}}}}");
        for node in ["node-b", "node-a"] {
            assert_not_a_key(configs_of(&network, node).unwrap_err(), "node-b");
        }
        configs_of(&network, "node-c").unwrap();
    }

    /// `owner`'s key does not decode, and no secret cures it.
    fn assert_not_a_key(refusal: Error, owner: &str) {
        assert!(
            matches!(&refusal, Error::RenderingAwg { source: RenderError::Key { node, .. }, .. }
                if node == owner),
            "{refusal:?}"
        );
        assert!(missing_secret(&refusal).is_none(), "{refusal:?}");
        let cause = sliplib_secrets::wireguard::decode_key("not a key").unwrap_err();
        let chain = format!("{:#}", anyhow::Error::new(refusal));
        assert!(chain.contains(&cause.to_string()), "{chain}");
    }

    // Every node's own key is decoded, whether or not a link uses it.
    #[test]
    fn a_key_that_does_not_decode_refuses_a_node_on_no_link_too() {
        let network = example(
            "{nodes: {node-d: {platform: talos, node_id: 0.0.0.5, underlay: {wan: {}}, \
             wireguard: {private_key: not a key}}}}",
        );
        assert_not_a_key(configs_of(&network, "node-d").unwrap_err(), "node-d");
        configs_of(&network, "node-a").unwrap();
    }

    #[test]
    fn an_obfuscation_the_kernel_module_refuses_refuses_both_ends_and_no_secret_cures_it() {
        let network = example("{mesh: {links: {a-b: {amneziawg: {obfuscation: {h2: 1101}}}}}}");
        for (node, interface) in [("node-a", "mesh-node-b"), ("node-b", "mesh-node-a")] {
            let refusal = configs_of(&network, node).unwrap_err();
            assert!(
                matches!(&refusal, Error::Obfuscation { node: refused, interface: on, .. }
                    if refused == node && on == interface),
                "{node}: {refusal:?}"
            );
            assert!(missing_secret(&refusal).is_none(), "{node}");
        }
    }

    #[test]
    fn a_secret_of_a_node_or_link_the_rendered_node_does_not_touch_is_not_refused() {
        let network = example(
            "{nodes: {node-c: {wireguard: null}}, \
             mesh: {links: {a-c: {amneziawg: {obfuscation: null}}}}}",
        );
        configs_of(&network, "node-b").unwrap();
        configs_of(&network, "router1").unwrap();
        // The two ends of `a-c` need what the overlay took.
        for node in ["node-a", "node-c"] {
            let refusal = configs_of(&network, node).unwrap_err();
            assert!(missing_secret(&refusal).is_some(), "{node}: {refusal:?}");
        }
    }

    #[test]
    fn a_node_on_no_link_is_configured_without_a_key() {
        let network = example(&format!("{{nodes: {{node-d: {NODE_D}}}}}"));
        let configs = node_configs(&network, "node-d").unwrap();
        assert!(configs.awg.interfaces.is_empty());
        assert_eq!(configs.router.bgp_peers.len(), 4);
    }

    /// With a keyed node of `name` on a link to `node-a`.
    fn with_a_node_named(name: &str) -> Mesh<'static> {
        let key = sliplib_secrets::wireguard::PrivateKey::generate();
        example(&format!(
            "{{nodes: {{{name}: {{platform: talos, node_id: 0.0.0.5, underlay: {{wan: {{}}}}, \
             wireguard: {{private_key: {}}}}}}}, mesh: {{links: {{a-x: {{type: wireguard, \
             ends: {{node-a: {{}}, {name}: {{}}}}, wireguard: {{port: 51840}}}}}}}}}}",
            key.expose()
        ))
    }

    #[test]
    fn a_name_too_long_for_an_interface_is_refused_at_the_other_end_of_its_link() {
        let fits = with_a_node_named("node-abcde");
        node_configs(&fits, "node-a").unwrap();
        let long = with_a_node_named("node-abcdef");
        node_configs(&long, "node-abcdef").unwrap();
        let refusal = node_configs(&long, "node-a").unwrap_err();
        assert!(
            matches!(&refusal, Error::InterfaceNameTooLong { node, interface }
                if node == "node-a" && interface == "mesh-node-abcdef"),
            "{refusal:?}"
        );
    }

    fn mesh_interface(network: &Mesh<'_>, node: &str, peer: &str) -> InterfaceEntry {
        node_configs(network, node)
            .unwrap()
            .awg
            .interfaces
            .into_iter()
            .find(|interface| interface.name == format!("mesh-{peer}"))
            .unwrap()
    }

    fn peer_keepalive(network: &Mesh<'_>, node: &str, peer: &str) -> Option<Range<u16>> {
        mesh_interface(network, node, peer).peers[0].persistent_keepalive
    }

    #[test]
    fn every_link_carries_the_uplink_mark_of_the_network_and_none_without_one() {
        let marked = example("{}");
        for (node, peer) in [
            ("node-a", "node-b"),
            ("node-b", "node-a"),
            ("node-a", "router1"),
            ("node-c", "node-a"),
        ] {
            assert_eq!(
                mesh_interface(&marked, node, peer).fwmark,
                Some(0x10_0000),
                "{node} to {peer}"
            );
        }
        let unmarked = example("{routing: {classes: {egress: null}}}");
        assert_eq!(mesh_interface(&unmarked, "node-a", "node-b").fwmark, None);
    }

    #[test]
    fn a_dialed_peer_gets_the_keepalive_of_its_link_and_one_nobody_dials_none() {
        let network = example("{}");
        // `node-c` dials `node-a`; nobody dials `node-c`, which has no endpoint.
        assert_eq!(
            peer_keepalive(&network, "node-c", "node-a"),
            Some(Range::new(15, 20).unwrap())
        );
        assert_eq!(peer_keepalive(&network, "node-a", "node-c"), None);
    }

    #[test]
    fn a_dialed_peer_on_a_link_that_sets_none_gets_the_default_of_its_type() {
        let network = example("{}");
        assert_eq!(
            peer_keepalive(&network, "node-a", "node-b"),
            Some(OBFUSCATED_KEEPALIVE)
        );
        assert_eq!(
            peer_keepalive(&network, "node-a", "router1"),
            Some(PLAIN_KEEPALIVE)
        );
    }

    #[test]
    fn a_keepalive_set_on_a_type_is_written_as_set() {
        let of_their_own = example(
            "{mesh: {wireguard: {persistent_keepalive: 10}, amneziawg: {persistent_keepalive: 25}}}",
        );
        assert_eq!(
            peer_keepalive(&of_their_own, "node-a", "router1"),
            Some(Range::from(10))
        );
        assert_eq!(
            peer_keepalive(&of_their_own, "node-a", "node-b"),
            Some(Range::from(25))
        );
    }

    fn refused(network: &Mesh<'_>, node: &str) -> crate::render::Error {
        node_configs(network, node).unwrap_err()
    }

    #[test]
    fn a_node_on_no_link_is_still_stopped_by_what_stops_every_node() {
        let network = example(&format!(
            "{{mesh: {{mtu: 9000}}, nodes: {{node-d: {NODE_D}}}}}"
        ));
        let refusal = refused(&network, "node-d");
        assert!(
            matches!(
                &refusal,
                crate::render::Error::RenderingAwg {
                    source: crate::render::RenderError::Mtu(crate::mtu::MtuError::AboveLimit {
                        mtu: 9000,
                        ..
                    }),
                    ..
                }
            ),
            "{refusal:?}"
        );
    }

    #[test]
    fn every_field_of_a_links_obfuscation_reaches_both_its_ends() {
        let every_field = "{jc: 4, jmin: 40, jmax: 400, s1: 64, s2: 48, s3: 40, s4: 16, h1: 1101, \
            h2: 2202, h3: 3303, h4: 4404-4499, i1: '<b 0xabcd>', i2: '<c>', i3: '<t>', i4: '<r 8>', \
            i5: '<rd 6>', header_protection_key: ccccccccccccccccccccccccccccccccccccccccccc=, \
            content_padding_addition: 0-32, rekey_after_time: 100-140, rekey_timeout: 6, \
            reject_after_time: 170, keepalive_timeout: 12, max_handshake_attempts: 20, \
            random_trailers: true, disable_cookies: true}";
        let written: Obfuscation = sliplib_yaml::from_str(every_field).unwrap();
        let fields = sliplib_yaml::to_value(&written).unwrap();
        assert_eq!(fields.as_mapping().unwrap().len(), 25, "a field is not set");

        let network = example(&format!(
            "{{mesh: {{links: {{a-b: {{amneziawg: {{obfuscation: {every_field}}}}}}}}}}}"
        ));
        for (node, peer) in [("node-a", "node-b"), ("node-b", "node-a")] {
            assert_eq!(
                mesh_interface(&network, node, peer).obfuscation,
                written,
                "{node}"
            );
        }
    }

    #[test]
    fn an_amneziawg_interface_carries_what_the_daemon_sends_for_a_value_the_file_leaves_unset() {
        let network = example(
            "{mesh: {amneziawg: {obfuscation: {s3: null, s4: null, i1: null, i2: null, i3: null, \
             i4: null, i5: null, random_trailers: null, disable_cookies: null}}, links: {a-b: {amneziawg: \
             {obfuscation: {header_protection_key: null}}}}}}",
        );
        let obfuscation = mesh_interface(&network, "node-a", "node-b").obfuscation;
        let zero = Some(Range::from(0));
        assert_eq!((obfuscation.s3, obfuscation.s4), (Some(0), Some(0)));
        for (name, value) in [
            (
                "content_padding_addition",
                obfuscation.content_padding_addition,
            ),
            ("rekey_after_time", obfuscation.rekey_after_time),
            ("rekey_timeout", obfuscation.rekey_timeout),
            ("reject_after_time", obfuscation.reject_after_time),
            ("keepalive_timeout", obfuscation.keepalive_timeout),
            ("max_handshake_attempts", obfuscation.max_handshake_attempts),
        ] {
            assert_eq!(value, zero, "{name}");
        }
        assert_eq!(
            (obfuscation.random_trailers, obfuscation.disable_cookies),
            (Some(false), Some(false))
        );
        // Written only when set.
        assert_eq!(obfuscation.header_protection_key, None);
        let Obfuscation {
            i1, i2, i3, i4, i5, ..
        } = obfuscation;
        assert!([i1, i2, i3, i4, i5].iter().all(Option::is_none));
    }

    #[test]
    fn a_wireguard_interface_carries_no_obfuscation_and_keeps_the_plain_keepalive() {
        let interface = mesh_interface(&example("{}"), "node-a", "router1");
        assert_eq!(interface.obfuscation, Obfuscation::default());
        assert_eq!(
            interface.peers[0].persistent_keepalive,
            Some(PLAIN_KEEPALIVE)
        );
    }

    #[test]
    fn a_link_that_lacks_a_field_mint_writes_is_refused_when_its_nodes_are_computed() {
        for overlay in [
            "{mesh: {links: {a-b: {amneziawg: {obfuscation: {jc: null}}}}}}",
            "{mesh: {amneziawg: {obfuscation: null}, \
             links: {a-b: {amneziawg: {obfuscation: null}}}}}",
        ] {
            let unminted = example(overlay);
            let refusal = node_configs(&unminted, "node-b").expect_err(overlay);
            let missing = missing_secret(&refusal).map(ToString::to_string);
            assert!(
                missing.is_some_and(|missing| missing.contains("a-b") && missing.contains("jc")),
                "{overlay}: {refusal:?}"
            );
        }
    }

    #[test]
    fn every_link_has_a_bfd_session_where_the_block_is_and_none_without_it() {
        let with = configs_of(&example("{}"), "node-a").unwrap();
        assert_eq!(
            with.router.bfd,
            Some(BfdSettings {
                min_rx_ms: 300.try_into().unwrap(),
                min_tx_ms: 300.try_into().unwrap(),
                multiplier: 5.try_into().unwrap()
            })
        );
        let without = configs_of(&example("{routing: {bfd: null}}"), "node-a").unwrap();
        assert_eq!(without.router.bfd, None);
    }

    #[test]
    fn an_interface_holds_its_links_port_its_nodes_addresses_key_and_mtu_and_its_peer() {
        let network = example("{}");
        let interface = mesh_interface(&network, "node-b", "node-a");
        assert_eq!(interface.listen_port, 51830);
        let addresses: Vec<String> = interface
            .addresses
            .iter()
            .map(|address| address.0.to_string())
            .collect();
        assert_eq!(addresses, ["fe80::2/64", "198.51.100.130/32"]);
        assert_eq!(
            interface.private_key.expose(),
            format!("{}=", "E".repeat(43))
        );
        assert_eq!(interface.mtu, Some(1320));
        let [peer] = &interface.peers[..] else {
            panic!("{:?}", interface.peers);
        };
        let of_node_a = network.node("node-a").unwrap().private_key().unwrap();
        assert_eq!(peer.public_key, of_node_a.public_key().unwrap());
        assert_eq!(peer.name, "node-a");
        let allowed_ips: Vec<String> = peer.allowed_ips.iter().map(|p| p.0.to_string()).collect();
        assert_eq!(allowed_ips, ["0.0.0.0/0", "::/0"]);
    }

    #[test]
    fn a_router_config_holds_its_nodes_loopbacks_and_lists_and_the_networks_as_and_bfd() {
        let network = example("{routing: {bfd: {min_rx_ms: 250}}}");
        let router = configs_of(&network, "node-a").unwrap().router;
        let loopbacks = &router.node.loopback_addresses;
        assert_eq!(loopbacks.ipv4.0.to_string(), "198.51.100.1/32");
        assert_eq!(loopbacks.ipv6.0.to_string(), "3fff:0:0:1::1/128");
        assert_eq!(router.bgp_as.get(), 64500);
        assert_eq!(
            router.bfd,
            Some(BfdSettings {
                min_rx_ms: 250.try_into().unwrap(),
                min_tx_ms: 300.try_into().unwrap(),
                multiplier: 5.try_into().unwrap()
            })
        );
        for (node, direct, learn, announce) in [
            (
                "node-a",
                &["lan0", "mesh-*"][..],
                &["203.0.113.0/26"][..],
                &["203.0.113.64/26"][..],
            ),
            // Its own lists stand in place of the network's.
            ("router1", &["bridge-lan", "mesh-*"], &[], &[]),
        ] {
            let router = configs_of(&network, node).unwrap().router;
            let written: Vec<&str> = router
                .direct_interfaces
                .iter()
                .map(InterfacePattern::as_str)
                .collect();
            assert_eq!(written, direct, "{node}");
            let learned: Vec<String> = router.learn.iter().map(|net| net.0.to_string()).collect();
            assert_eq!(learned, learn, "{node}");
            let announced: Vec<String> = router
                .announce
                .iter()
                .map(|entry| entry.net.0.to_string())
                .collect();
            assert_eq!(announced, announce, "{node}");
        }
    }
}
