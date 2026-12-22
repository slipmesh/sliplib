//! Applies one `InterfaceEntry` to the kernel: link/addresses/identity, then a point-wise peer
//! diff against what the kernel holds, read back every time rather than remembered: a caller that
//! restarts keeps no previous state. A mesh link's one peer and a pool's many take the same diff.

use crate::genl::{AwgClient, push_obfuscation_attrs, wire};
use crate::{Error, chain};
use netlink_packet_amneziawg::AmneziaWireguardRange;
use netlink_packet_amneziawg::{
    AmneziaWireguardAddressFamily, AmneziaWireguardAllowedIp, AmneziaWireguardAllowedIpAttr,
    AmneziaWireguardAttribute, AmneziaWireguardPeer, AmneziaWireguardPeerAttribute,
    AmneziaWireguardPeerFlags,
};
use sliplib_config::awg::{InterfaceEntry, PeerEndpoint, PeerEntry};
use sliplib_net::route::RtClient;
use sliplib_net::{Family, IpNet};
use sliplib_secrets::wireguard::decode_key;
use std::collections::HashSet;
use std::net::{IpAddr, SocketAddr};

/// The kind of link the kernel module registers.
const KIND: &str = "amneziawg";

/// One peer as the kernel holds it, its endpoint resolved to an address.
#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) struct Peer {
    pub public_key: String,
    pub allowed_ips: Vec<IpNet>,
    pub endpoint: Option<SocketAddr>,
    /// As the module holds it: it draws the interval out of the range at every re-arm. The zero
    /// range is no keepalive.
    pub persistent_keepalive: AmneziaWireguardRange<u16>,
}

/// What `peer` is sent as its keepalive, as the module takes it. After that long a silence the
/// peer is sent a packet, so that a NAT on the way keeps its mapping; unset or `0` sends none.
fn keepalive_to_send(peer: &PeerEntry) -> AmneziaWireguardRange<u16> {
    peer.persistent_keepalive.map(wire).unwrap_or_default()
}

/// `existing` as the kernel holds it, for a peer whose endpoint could not be resolved this pass.
/// Its keepalive is `keepalive`, the one called for, whatever the kernel holds: the kernel may
/// have no endpoint for the peer yet.
fn last_known_good(existing: &Peer, keepalive: AmneziaWireguardRange<u16>) -> Peer {
    Peer {
        persistent_keepalive: keepalive,
        ..existing.clone()
    }
}

/// Why one peer is left out of a pass, the others going ahead.
#[derive(Debug, thiserror::Error)]
enum Unusable {
    #[error("failed to resolve endpoint {host:?}")]
    Lookup {
        host: String,
        #[source]
        source: sliplib_net::dns::Error,
    },
    #[error("no {family:?} address found for endpoint {host:?}")]
    NoAddress { host: String, family: Family },
}

/// What the kernel holds of the peer `public_key`, if it holds it.
fn held<'a>(previous: &'a [Peer], public_key: &str) -> Option<&'a Peer> {
    previous.iter().find(|peer| peer.public_key == public_key)
}

async fn resolve_peer(
    entry: &PeerEntry,
    keepalive: AmneziaWireguardRange<u16>,
) -> Result<Peer, Unusable> {
    let allowed_ips = entry.allowed_ips.iter().map(|prefix| prefix.0).collect();
    let endpoint = match &entry.endpoint {
        Some(endpoint) => Some(resolve_endpoint(endpoint).await?),
        None => None,
    };
    Ok(Peer {
        public_key: entry.public_key.clone(),
        allowed_ips,
        persistent_keepalive: keepalive,
        endpoint,
    })
}

/// Over its family alone: the MTU of the link is computed for it.
async fn resolve_endpoint(endpoint: &PeerEndpoint) -> Result<SocketAddr, Unusable> {
    let host = endpoint.host();
    let found = sliplib_net::dns::lookup((host, endpoint.port()))
        .await
        .map_err(|source| Unusable::Lookup {
            host: host.to_owned(),
            source,
        })?;
    of_family(found, endpoint.family()).ok_or_else(|| Unusable::NoAddress {
        host: host.to_owned(),
        family: endpoint.family(),
    })
}

fn of_family(found: impl IntoIterator<Item = SocketAddr>, family: Family) -> Option<SocketAddr> {
    found
        .into_iter()
        .find(|address| address.is_ipv4() == (family == Family::Ipv4))
}

fn allowed_ip(net: IpNet) -> AmneziaWireguardAllowedIp {
    let (addr, prefix) = (net.addr(), net.prefix_len());
    let family = match addr {
        IpAddr::V4(_) => AmneziaWireguardAddressFamily::Ipv4,
        IpAddr::V6(_) => AmneziaWireguardAddressFamily::Ipv6,
    };
    AmneziaWireguardAllowedIp(vec![
        AmneziaWireguardAllowedIpAttr::Family(family),
        AmneziaWireguardAllowedIpAttr::IpAddr(addr),
        AmneziaWireguardAllowedIpAttr::Cidr(prefix),
    ])
}

/// Reads back the peer set actually configured on the kernel interface. Always called, never
/// assumed empty - see this module's doc comment for why (no in-memory state survives a restart).
pub(crate) async fn current_peers(awg: &mut AwgClient, iface: &str) -> Result<Vec<Peer>, Error> {
    Ok(dumped_peers(&awg.get_device(iface).await?))
}

fn dumped_peers(attrs: &[AmneziaWireguardAttribute]) -> Vec<Peer> {
    crate::dump::peers(attrs)
        .into_values()
        .map(|dumped| dumped.peer)
        .collect()
}

/// One entry per peer that needs to change: `Some(peer)` to add/replace, `None` to remove.
/// `previous`/`desired` need not be pre-sorted - keyed by `public_key` internally.
///
/// A peer counts as unchanged only if `allowed_ips` (compared as a set - CIDR order is not
/// semantically meaningful to WireGuard), `endpoint` and the keepalive all match; any of
/// them changing means the peer gets re-sent with `WGPEER_F_REPLACE_ALLOWEDIPS`.
fn diff_peers(previous: &[Peer], desired: &[Peer]) -> Vec<(String, Option<Peer>)> {
    use std::collections::{BTreeMap, BTreeSet};

    fn as_set(ips: &[IpNet]) -> BTreeSet<&IpNet> {
        ips.iter().collect()
    }

    let prev_map: BTreeMap<&str, &Peer> = previous
        .iter()
        .map(|p| (p.public_key.as_str(), p))
        .collect();
    let desired_map: BTreeMap<&str, &Peer> =
        desired.iter().map(|p| (p.public_key.as_str(), p)).collect();

    let mut ops = Vec::new();
    for (key, peer) in &desired_map {
        let unchanged = prev_map.get(key).is_some_and(|prev| {
            as_set(&prev.allowed_ips) == as_set(&peer.allowed_ips)
                && prev.endpoint == peer.endpoint
                && prev.persistent_keepalive == peer.persistent_keepalive
        });
        if !unchanged {
            ops.push((key.to_string(), Some((*peer).clone())));
        }
    }
    for key in prev_map.keys() {
        if !desired_map.contains_key(key) {
            ops.push((key.to_string(), None));
        }
    }
    ops
}

/// The attributes that add `peer` or replace what the kernel holds for it.
fn replace_peer_attrs(public_key: [u8; 32], peer: &Peer) -> Vec<AmneziaWireguardPeerAttribute> {
    let allowed_ips = peer.allowed_ips.iter().copied().map(allowed_ip).collect();
    let mut attrs = vec![
        AmneziaWireguardPeerAttribute::PublicKey(public_key),
        AmneziaWireguardPeerAttribute::Flags(AmneziaWireguardPeerFlags::ReplaceAllowedIps),
        AmneziaWireguardPeerAttribute::AllowedIps(allowed_ips),
    ];
    if let Some(endpoint) = peer.endpoint {
        attrs.push(AmneziaWireguardPeerAttribute::Endpoint(endpoint));
    }
    // Sent even when zero: an omitted attribute keeps what the kernel holds.
    attrs.push(AmneziaWireguardPeerAttribute::PersistentKeepalive(
        peer.persistent_keepalive,
    ));
    attrs
}

/// Applies exactly the peers that changed - unrelated peers keep their live session untouched.
/// No-op if `previous == desired`.
async fn sync_peers(
    awg: &mut AwgClient,
    iface: &str,
    previous: &[Peer],
    desired: &[Peer],
) -> Result<(), Error> {
    let ops = diff_peers(previous, desired);
    if ops.is_empty() {
        return Ok(());
    }

    // Applied independently - one peer with an undecodable public_key or unresolvable endpoint
    // must not block every other peer in the same batch.
    let mut wg_peers = Vec::new();
    for (public_key, peer) in ops {
        let decoded = match decode_key(&public_key) {
            Ok(k) => k,
            Err(e) => {
                tracing::warn!(public_key, error = %e, "skipping peer with undecodable public_key");
                continue;
            }
        };
        match peer {
            Some(peer) => wg_peers.push(AmneziaWireguardPeer(replace_peer_attrs(decoded, &peer))),
            None => {
                wg_peers.push(AmneziaWireguardPeer(vec![
                    AmneziaWireguardPeerAttribute::PublicKey(decoded),
                    AmneziaWireguardPeerAttribute::Flags(AmneziaWireguardPeerFlags::RemoveMe),
                ]));
            }
        }
    }

    if wg_peers.is_empty() {
        return Ok(());
    }

    awg.set_device(
        "SetDevice (peers)",
        vec![
            AmneziaWireguardAttribute::IfName(iface.to_string()),
            AmneziaWireguardAttribute::Peers(wg_peers),
        ],
    )
    .await
}

/// The device's private key, listen port, firewall mark if set, and obfuscation params as the
/// kernel is sent them.
fn identity_attrs(iface: &InterfaceEntry) -> Result<Vec<AmneziaWireguardAttribute>, Error> {
    let invalid = |key| {
        move |source| Error::Key {
            interface: iface.name.clone(),
            key,
            source,
        }
    };
    let mut device_attrs = vec![
        AmneziaWireguardAttribute::IfName(iface.name.clone()),
        AmneziaWireguardAttribute::PrivateKey(
            decode_key(iface.private_key.expose()).map_err(invalid("private_key"))?,
        ),
        AmneziaWireguardAttribute::ListenPort(iface.listen_port),
    ];
    if let Some(fwmark) = iface.fwmark {
        device_attrs.push(AmneziaWireguardAttribute::Fwmark(fwmark));
    }
    push_obfuscation_attrs(&mut device_attrs, &iface.obfuscation)
        .map_err(invalid("header_protection_key"))?;
    Ok(device_attrs)
}

/// What `iface`'s identity is set with, or why the module would refuse or mishandle it, the
/// interface named. It needs no kernel, so that such an interface is refused before it is
/// touched.
fn check(iface: &InterfaceEntry) -> Result<Vec<AmneziaWireguardAttribute>, Error> {
    iface
        .obfuscation
        .validate()
        .map_err(|source| Error::Obfuscation {
            interface: iface.name.clone(),
            source,
        })?;
    identity_attrs(iface)
}

/// Sets the device's private key, listen port, firewall mark if set, and obfuscation params.
/// Idempotent and cheap to call unconditionally every run - nothing about identity changes at
/// runtime within one process.
async fn set_identity(
    awg: &mut AwgClient,
    identity: Vec<AmneziaWireguardAttribute>,
) -> Result<(), Error> {
    awg.set_device("SetDevice (identity)", identity).await
}

/// Brings one interface fully up to date: link, addresses, identity, and peer set. An interface
/// `check` refuses is refused first, with nothing of it touched. Safe to call unconditionally on
/// every process start - every step is idempotent.
pub async fn ensure_interface(
    rt: &RtClient,
    awg: &mut AwgClient,
    iface: &InterfaceEntry,
) -> Result<(), Error> {
    let identity = check(iface)?;
    let (index, _created) = rt.ensure_link(&iface.name, KIND).await?;
    let addresses: Vec<IpNet> = iface.addresses.iter().map(|prefix| prefix.0).collect();
    rt.ensure_addresses(index, &addresses).await?;
    if let Some(mtu) = iface.mtu {
        rt.set_mtu(index, mtu).await?;
    }

    // A static address, an IPv6 link-local in particular, is dropped whenever the interface
    // cycles down and up unless `keep_addr_on_down` is set for it. A process in a container cannot
    // write /proc/sys, and the interface does not exist yet at boot, so the node sets
    // `net.ipv6.conf.default.keep_addr_on_down`, which the kernel copies into every interface it
    // creates.

    rt.set_up(index).await?;
    set_identity(awg, identity).await?;

    let previous = current_peers(awg, &iface.name).await?;
    let mut desired = Vec::with_capacity(iface.peers.len());
    for peer in &iface.peers {
        // One peer's failed lookup must not hold up the others. It keeps its live state rather
        // than leaving `desired`: `diff_peers` would read it as removed and end its session over
        // what may be a passing resolver failure.
        let keepalive = keepalive_to_send(peer);
        match resolve_peer(peer, keepalive).await {
            Ok(resolved) => desired.push(resolved),
            Err(e) => match held(&previous, &peer.public_key) {
                Some(existing) => {
                    tracing::warn!(
                        interface = %iface.name,
                        peer = %peer.public_key,
                        error = chain(&e),
                        "failed to resolve peer, keeping its last-known-good state this pass"
                    );
                    desired.push(last_known_good(existing, keepalive));
                }
                None => tracing::warn!(
                    interface = %iface.name,
                    peer = %peer.public_key,
                    error = chain(&e),
                    "failed to resolve new peer with no previous state, skipping it this pass"
                ),
            },
        }
    }
    sync_peers(awg, &iface.name, &previous, &desired).await?;
    Ok(())
}

/// Deletes every `amneziawg` interface whose name starts with `prefix` and is not in `named`; one
/// of another prefix is someone else's and stays. Comes before `ensure_interface`: an interface
/// left over may hold the port of the one replacing it.
pub async fn delete_unnamed(
    rt: &RtClient,
    prefix: &str,
    named: &HashSet<&str>,
) -> Result<(), Error> {
    let links = rt.list_links_by_kind(KIND).await?;
    for (name, index) in unnamed(&links, prefix, named) {
        tracing::info!(interface = %name, "deleting an interface nothing names");
        rt.delete_link(*index).await?;
    }
    Ok(())
}

fn unnamed<'a>(
    links: &'a [(String, u32)],
    prefix: &str,
    named: &HashSet<&str>,
) -> impl Iterator<Item = &'a (String, u32)> {
    links
        .iter()
        .filter(move |(name, _)| name.starts_with(prefix) && !named.contains(name.as_str()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use sliplib_config::{Obfuscation, Range};
    use sliplib_secrets::wireguard::encode_key;

    /// A peer as the kernel holds it; the fixture gives one with an endpoint a keepalive of 25.
    fn peer(public_key: &str, allowed_ips: &[&str], endpoint: Option<&str>) -> Peer {
        Peer {
            public_key: public_key.to_string(),
            allowed_ips: allowed_ips.iter().map(|s| s.parse().unwrap()).collect(),
            endpoint: endpoint.map(|endpoint| endpoint.parse().unwrap()),
            persistent_keepalive: match endpoint {
                Some(_) => wire(Range::from(25)),
                None => AmneziaWireguardRange::default(),
            },
        }
    }

    #[test]
    fn only_an_interface_of_the_prefix_that_is_not_named_is_deleted() {
        let links = ["mesh-a", "mesh-gone", "rw-north"]
            .map(str::to_owned)
            .into_iter()
            .zip(1..)
            .collect::<Vec<_>>();
        let deleted: Vec<_> = unnamed(&links, "mesh-", &HashSet::from(["mesh-a"])).collect();
        assert_eq!(deleted, [&("mesh-gone".to_owned(), 2)]);
    }

    #[test]
    fn a_peer_is_replaced_where_it_differs_removed_where_undesired_and_otherwise_left() {
        let held = Peer {
            persistent_keepalive: wire(Range::new(20, 30).unwrap()),
            ..peer("k1", &["0.0.0.0/0"], Some("192.0.2.1:51820"))
        };
        let k1 = peer("k1", &["203.0.113.1/32"], None);
        let k2 = peer("k2", &["203.0.113.2/32"], None);
        let k3 = peer("k3", &["203.0.113.3/32"], None);
        let at_29 = peer("k1", &["203.0.113.29/32"], None);
        let at_2 = peer("k1", &["0.0.0.0/0", "::/0"], Some("192.0.2.2:51820"));
        let replace = |p: &Peer| (p.public_key.clone(), Some(p.clone()));
        let cases = [
            (vec![held.clone()], vec![held.clone()], vec![]),
            // What a node upgraded from a release that sent 25 sees once, on an obfuscated link.
            (
                vec![peer("k1", &["0.0.0.0/0"], Some("192.0.2.1:51820"))],
                vec![held.clone()],
                vec![replace(&held)],
            ),
            (
                vec![k1.clone(), k2.clone()],
                vec![k1.clone()],
                vec![("k2".to_string(), None)],
            ),
            // A bare 25 held is not the range of one value 25 desired.
            (
                vec![Peer {
                    persistent_keepalive: BARE_25,
                    ..at_2.clone()
                }],
                vec![Peer {
                    persistent_keepalive: KEEPALIVE,
                    ..at_2.clone()
                }],
                vec![replace(&Peer {
                    persistent_keepalive: KEEPALIVE,
                    ..at_2.clone()
                })],
            ),
            (
                vec![peer("k1", &["203.0.113.1/32", "203.0.113.2/32"], None)],
                vec![peer("k1", &["203.0.113.2/32", "203.0.113.1/32"], None)],
                vec![],
            ),
            (vec![k1.clone()], vec![at_29.clone()], vec![replace(&at_29)]),
            // Its endpoint changed and its allowed IPs did not: the endpoint is sent again.
            (
                vec![peer("k1", &["0.0.0.0/0", "::/0"], Some("192.0.2.1:51820"))],
                vec![at_2.clone()],
                vec![replace(&at_2)],
            ),
            (
                vec![k1.clone(), k2.clone()],
                vec![k1, k2, k3.clone()],
                vec![replace(&k3)],
            ),
        ];
        for (previous, desired, ops) in cases {
            assert_eq!(diff_peers(&previous, &desired), ops, "{desired:?}");
        }
    }

    const KEY: [u8; 32] = [7; 32];
    const OTHER_KEY: [u8; 32] = [9; 32];
    const KEEPALIVE: AmneziaWireguardRange<u16> = AmneziaWireguardRange { lo: 25, hi: 25 };
    /// What a number of seconds sent in place of a range left in the module.
    const BARE_25: AmneziaWireguardRange<u16> = AmneziaWireguardRange { lo: 25, hi: 0 };

    #[test]
    fn a_replaced_peer_carries_its_key_its_allowed_ips_its_endpoint_and_its_keepalive() {
        let head = |ip: &str| {
            vec![
                AmneziaWireguardPeerAttribute::PublicKey(KEY),
                AmneziaWireguardPeerAttribute::Flags(AmneziaWireguardPeerFlags::ReplaceAllowedIps),
                AmneziaWireguardPeerAttribute::AllowedIps(vec![allowed_ip(ip.parse().unwrap())]),
            ]
        };
        let dialed = [
            head("203.0.113.1/32"),
            vec![
                AmneziaWireguardPeerAttribute::Endpoint("192.0.2.1:51820".parse().unwrap()),
                AmneziaWireguardPeerAttribute::PersistentKeepalive(KEEPALIVE),
            ],
        ]
        .concat();
        let waited_for = [
            head("203.0.113.1/32"),
            vec![AmneziaWireguardPeerAttribute::PersistentKeepalive(
                AmneziaWireguardRange::default(),
            )],
        ]
        .concat();
        for (peer, attrs) in [
            (
                peer("k1", &["203.0.113.1/32"], Some("192.0.2.1:51820")),
                dialed,
            ),
            (peer("k1", &["203.0.113.1/32"], None), waited_for),
        ] {
            assert_eq!(replace_peer_attrs(KEY, &peer), attrs);
        }
    }

    #[test]
    fn a_peer_is_sent_its_own_keepalive_and_none_without_one() {
        const DIALED: Option<&str> = Some("{ipv4: node-b.example.net, port: 51820}");
        let with = |endpoint, own: Option<Range<u16>>| PeerEntry {
            persistent_keepalive: own,
            ..entry(endpoint)
        };
        let none = AmneziaWireguardRange::default();
        for (peer, sent) in [
            (with(DIALED, None), none),
            (
                with(DIALED, Some(Range::new(20, 30).unwrap())),
                AmneziaWireguardRange { lo: 20, hi: 30 },
            ),
            (with(DIALED, Some(Range::from(0))), none),
            (with(None, None), none),
            (
                with(None, Some(Range::from(7))),
                AmneziaWireguardRange { lo: 7, hi: 7 },
            ),
        ] {
            assert_eq!(keepalive_to_send(&peer), sent, "{peer:?}");
        }
    }

    #[test]
    fn an_endpoint_takes_the_first_address_of_its_family_and_none_of_the_other() {
        let found: Vec<SocketAddr> = ["[2001:db8::1]:51820", "192.0.2.1:51820", "192.0.2.2:51820"]
            .map(|address| address.parse().unwrap())
            .into();
        assert_eq!(of_family(found.clone(), Family::Ipv4), Some(found[1]));
        assert_eq!(of_family(found.clone(), Family::Ipv6), Some(found[0]));
        assert_eq!(of_family(found[1..].to_vec(), Family::Ipv6), None);
    }

    #[test]
    fn a_peer_the_dump_splits_over_two_pieces_reads_whole_and_compares_unchanged() {
        let desired = Peer {
            persistent_keepalive: BARE_25,
            ..peer(
                &encode_key(&KEY),
                &["203.0.113.1/32", "203.0.113.2/32"],
                Some("192.0.2.1:51820"),
            )
        };
        let dump = vec![
            AmneziaWireguardAttribute::Peers(vec![AmneziaWireguardPeer(vec![
                AmneziaWireguardPeerAttribute::PublicKey(KEY),
                AmneziaWireguardPeerAttribute::Endpoint("192.0.2.1:51820".parse().unwrap()),
                AmneziaWireguardPeerAttribute::PersistentKeepalive(BARE_25),
                AmneziaWireguardPeerAttribute::AllowedIps(vec![allowed_ip(
                    "203.0.113.1/32".parse().unwrap(),
                )]),
            ])]),
            AmneziaWireguardAttribute::Peers(vec![AmneziaWireguardPeer(vec![
                AmneziaWireguardPeerAttribute::PublicKey(OTHER_KEY),
                AmneziaWireguardPeerAttribute::AllowedIps(vec![allowed_ip(
                    "203.0.113.9/32".parse().unwrap(),
                )]),
            ])]),
            AmneziaWireguardAttribute::Peers(vec![AmneziaWireguardPeer(vec![
                AmneziaWireguardPeerAttribute::PublicKey(KEY),
                AmneziaWireguardPeerAttribute::AllowedIps(vec![allowed_ip(
                    "203.0.113.2/32".parse().unwrap(),
                )]),
            ])]),
        ];
        let other = Peer {
            public_key: encode_key(&OTHER_KEY),
            allowed_ips: vec!["203.0.113.9/32".parse().unwrap()],
            endpoint: None,
            persistent_keepalive: AmneziaWireguardRange::default(),
        };
        let held = dumped_peers(&dump);
        assert_eq!(held, [desired.clone(), other.clone()]);
        assert_eq!(diff_peers(&held, &[desired, other]), vec![]);
    }

    fn entry(endpoint: Option<&str>) -> PeerEntry {
        PeerEntry {
            public_key: "k1".to_string(),
            name: "node-b".to_string(),
            endpoint: endpoint.map(|endpoint| sliplib_yaml::from_str(endpoint).unwrap()),
            allowed_ips: vec![],
            persistent_keepalive: None,
        }
    }

    #[test]
    fn a_peer_the_kernel_holds_is_found_by_its_public_key_and_none_other() {
        let held_peers = [
            peer("k1", &["203.0.113.1/32"], None),
            peer("k2", &["203.0.113.2/32"], None),
        ];
        assert_eq!(held(&held_peers, "k2"), Some(&held_peers[1]));
        assert_eq!(held(&held_peers, "k3"), None);
    }

    #[test]
    fn a_peer_kept_through_a_failed_lookup_gets_the_keepalive_called_for() {
        let held = Peer {
            persistent_keepalive: BARE_25,
            ..peer("k1", &["0.0.0.0/0"], Some("192.0.2.1:51820"))
        };
        assert_eq!(
            last_known_good(&held, wire(Range::from(25))),
            peer("k1", &["0.0.0.0/0"], Some("192.0.2.1:51820"))
        );
    }

    fn interface(name: &str, obfuscation: Obfuscation) -> InterfaceEntry {
        InterfaceEntry {
            name: name.to_string(),
            listen_port: 51820,
            addresses: vec![],
            private_key: encode_key(&KEY).as_str().into(),
            obfuscation,
            mtu: None,
            fwmark: None,
            peers: vec![],
        }
    }

    #[test]
    fn an_interface_the_kernel_cannot_be_sent_is_refused_by_name() {
        assert!(check(&interface("awg-a", Obfuscation::default())).is_ok());
        let undecodable = Obfuscation {
            header_protection_key: Some("not a key".into()),
            s1: Some(12),
            s2: Some(12),
            s3: Some(12),
            s4: Some(12),
            ..Obfuscation::default()
        };
        let overlapping = Obfuscation {
            h1: Some(5.into()),
            h2: Some(5.into()),
            ..Obfuscation::default()
        };
        let mut unkeyed = interface("awg-b", Obfuscation::default());
        unkeyed.private_key = "not a key".into();
        for (iface, refused) in [
            (
                interface("awg-b", undecodable),
                "interface awg-b: invalid header_protection_key",
            ),
            (
                interface("awg-b", overlapping),
                "interface awg-b: the kernel module refuses or mishandles this obfuscation: obfuscation.h1 (5)",
            ),
            (unkeyed, "interface awg-b: invalid private_key"),
        ] {
            let refusal = check(&iface).unwrap_err();
            let shown = std::iter::successors(Some(&refusal as &dyn std::error::Error), |error| {
                error.source()
            })
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(": ");
            assert!(shown.starts_with(refused), "{shown}");
            // A key's decoder names a character of the configured text and where: neither the
            // logged chain nor `Debug` may carry it.
            assert!(!shown.contains("offset"), "{shown}");
            let debugged = format!("{refusal:?}");
            assert!(!debugged.contains("offset"), "{debugged}");
        }
    }

    #[test]
    fn what_the_identity_of_an_interface_is_set_with_is_its_name_key_port_and_obfuscation() {
        let obfuscation = Obfuscation {
            jc: Some(4),
            ..Obfuscation::default()
        };
        let mut expected = vec![
            AmneziaWireguardAttribute::IfName("awg-a".to_string()),
            AmneziaWireguardAttribute::PrivateKey(KEY),
            AmneziaWireguardAttribute::ListenPort(51820),
        ];
        push_obfuscation_attrs(&mut expected, &obfuscation).unwrap();
        assert!(expected.contains(&AmneziaWireguardAttribute::Jc(4)));
        assert_eq!(check(&interface("awg-a", obfuscation)).unwrap(), expected);
    }

    #[test]
    fn the_identity_carries_the_fwmark_when_set_and_none_when_not() {
        let unset = check(&interface("awg-a", Obfuscation::default())).unwrap();
        assert!(
            !unset
                .iter()
                .any(|attr| matches!(attr, AmneziaWireguardAttribute::Fwmark(_)))
        );
        let mut marked = interface("awg-a", Obfuscation::default());
        marked.fwmark = Some(0x10_0000);
        assert!(
            check(&marked)
                .unwrap()
                .contains(&AmneziaWireguardAttribute::Fwmark(0x10_0000))
        );
    }

    #[tokio::test]
    async fn an_ip_endpoint_resolves_to_itself() {
        for (endpoint, address) in [
            ("{ipv4: 198.51.100.4, port: 51820}", "198.51.100.4:51820"),
            ("{ipv6: '2001:db8::1', port: 51820}", "[2001:db8::1]:51820"),
        ] {
            let endpoint = sliplib_yaml::from_str(endpoint).unwrap();
            assert_eq!(
                resolve_endpoint(&endpoint).await.unwrap(),
                address.parse::<SocketAddr>().unwrap()
            );
        }
    }
}
