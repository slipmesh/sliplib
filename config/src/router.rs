//! The `router` daemon's config, which the RouterOS tool reads too. Nothing is discovered.

use crate::v2::is_name_character;
use crate::v2::network::InterfacePrefix;
use crate::{Prefix, Prefix4, Prefix6};
use serde::{Deserialize, Deserializer, Serialize, Serializer, de};
use sliplib_net::IpNet;
use std::collections::HashSet;
use std::net::{IpAddr, Ipv6Addr};

/// Only what both BIRD and RouterOS take: one end set otherwise would differ from the other. No
/// authentication: the packets travel inside WireGuard.
#[derive(Deserialize, Serialize, Debug, PartialEq, Clone)]
pub struct BfdSettings {
    pub min_rx_ms: u32,
    pub min_tx_ms: u32,
    pub multiplier: u8,
}

/// What both BIRD and RouterOS set on a mesh interface. Hello and dead have to match at both ends
/// of a link, or no adjacency forms; cost weighs only the direction its end sends in.
#[derive(Deserialize, Serialize, Debug, PartialEq, Clone, Copy)]
pub struct OspfSettings {
    pub hello_s: u16,
    pub dead_s: u16,
    pub cost: u16,
}

/// The interface that carries the node's loopbacks: OSPF runs on it as a stub, with no BFD.
pub const ROUTER_LOOPBACK: &str = "router-lo";

/// The loopback interface and every address it holds, applied as written.
#[derive(Deserialize, Serialize, Debug, PartialEq, Clone)]
pub struct RouterLoopback {
    pub interface: String,
    pub addresses: Vec<Prefix>,
}

/// An interface name, or a prefix and `*`: what BIRD's `interface` clause and RouterOS's interface
/// names both match alike.
#[derive(Deserialize, Serialize, Debug, Clone, PartialEq, Eq)]
#[serde(try_from = "String", into = "String")]
pub struct InterfacePattern(String);

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum InterfacePatternError {
    #[error("an interface pattern must not be empty")]
    Empty,
    #[error(
        "interface pattern {pattern:?} holds {character:?}: write an interface name of ASCII letters, digits, `-`, `_` and `.`, or a prefix of them and `*`"
    )]
    Character { pattern: String, character: char },
}

impl InterfacePattern {
    /// Every name that starts with `prefix`.
    pub fn every_name_from(prefix: &InterfacePrefix) -> Self {
        Self(format!("{}*", prefix.as_str()))
    }

    pub fn router_loopback() -> Self {
        Self(ROUTER_LOOPBACK.to_owned())
    }

    pub fn is_router_loopback(&self) -> bool {
        self.0 == ROUTER_LOOPBACK
    }

    pub fn matches(&self, name: &str) -> bool {
        match self.0.strip_suffix('*') {
            Some(prefix) => name.starts_with(prefix),
            None => self.0 == name,
        }
    }

    /// The one name it matches, if it has no `*`.
    pub fn name(&self) -> Option<&str> {
        (!self.0.ends_with('*')).then_some(self.0.as_str())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for InterfacePattern {
    type Error = InterfacePatternError;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        if text.is_empty() {
            return Err(InterfacePatternError::Empty);
        }
        let body = text.strip_suffix('*').unwrap_or(&text);
        if let Some(character) = body.chars().find(|&c| !is_name_character(c)) {
            return Err(InterfacePatternError::Character {
                pattern: text,
                character,
            });
        }
        Ok(Self(text))
    }
}

impl From<InterfacePattern> for String {
    fn from(pattern: InterfacePattern) -> Self {
        pattern.0
    }
}

#[derive(Deserialize, Serialize, Debug, PartialEq)]
pub struct RouterConfig {
    pub node: NodeIdentity,
    pub bgp_as: u32,
    pub bgp_peers: Vec<BgpPeerEntry>,
    pub loopback: RouterLoopback,
    /// BFD on the OSPF links; the RouterOS tool reads it too.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bfd: Option<BfdSettings>,
    pub ospf: OspfSettings,
    pub ospf_interfaces: Vec<InterfacePattern>,
    /// `protocol direct` sources, whose connected routes go out over iBGP as `router-lo`'s do.
    pub direct_interfaces: Vec<InterfacePattern>,
    /// A kernel route at or inside one is announced over iBGP.
    pub learn: Vec<Prefix4>,
    pub announce: Vec<AnnounceEntry>,
}

#[derive(Deserialize, Serialize, Debug, PartialEq)]
pub struct NodeIdentity {
    pub loopback_addresses: Loopbacks,
}

/// The IPv4 one is BIRD's router id and `krt_prefsrc`, the IPv6 one the iBGP source. Written as a
/// list of the two; read from one, a prefix length left out is the host's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Loopbacks {
    pub ipv4: Prefix4,
    pub ipv6: Prefix6,
}

impl Serialize for Loopbacks {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        (self.ipv4, self.ipv6).serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for Loopbacks {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let (mut ipv4, mut ipv6) = (Vec::new(), Vec::new());
        for text in Vec::<String>::deserialize(deserializer)? {
            let net = loopback(&text)
                .map_err(|error| de::Error::custom(format!("loopback_addresses: {error}")))?;
            match net {
                IpNet::V4(net) => ipv4.push(net),
                IpNet::V6(net) => ipv6.push(net),
            }
        }
        match (ipv4.as_slice(), ipv6.as_slice()) {
            ([v4], [v6]) => Ok(Self {
                ipv4: Prefix4(*v4),
                ipv6: Prefix6(*v6),
            }),
            _ => Err(de::Error::custom(format!(
                "loopback_addresses holds {} IPv4 and {} IPv6 addresses, and takes one of each",
                ipv4.len(),
                ipv6.len()
            ))),
        }
    }
}

fn loopback(text: &str) -> Result<IpNet, String> {
    if text.contains('/') {
        return sliplib_net::parse(text).map_err(|error| error.to_string());
    }
    text.parse::<IpAddr>()
        .map(IpNet::from)
        .map_err(|error| format!("{text:?} is not an IP address: {error}"))
}

#[derive(Deserialize, Serialize, Debug, PartialEq)]
pub struct BgpPeerEntry {
    pub name: String,
    /// As BIRD's `neighbor` takes it; RFC 8950 carries IPv4 over the session.
    pub address: Ipv6Addr,
}

#[derive(Deserialize, Serialize, Debug, Clone, PartialEq)]
pub struct AnnounceEntry {
    pub net: Prefix4,
}

/// What the daemon would refuse, or fail on once running.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Invalid {
    #[error("bgp_as must not be 0 (reserved, RFC 7607)")]
    BgpAsZero,
    #[error("bfd: min_rx_ms and min_tx_ms must be greater than 0")]
    BfdIntervalZero,
    #[error("bfd: multiplier must be greater than 0")]
    BfdMultiplierZero,
    #[error("bgp_peers: name must not be empty")]
    EmptyPeerName,
    #[error("bgp_peers: duplicate name {0:?}")]
    DuplicatePeer(String),
}

pub fn validate(cfg: &RouterConfig) -> Result<(), Invalid> {
    // RFC 7607: BIRD would refuse it only when a session starts. Private-use numbers are taken.
    if cfg.bgp_as == 0 {
        return Err(Invalid::BgpAsZero);
    }
    if let Some(bfd) = &cfg.bfd {
        // BIRD refuses a zero, and the daemon would learn so only at `birdc configure`.
        if bfd.min_rx_ms == 0 || bfd.min_tx_ms == 0 {
            return Err(Invalid::BfdIntervalZero);
        }
        if bfd.multiplier == 0 {
            return Err(Invalid::BfdMultiplierZero);
        }
    }

    let mut seen_names = HashSet::new();
    for peer in &cfg.bgp_peers {
        if peer.name.is_empty() {
            return Err(Invalid::EmptyPeerName);
        }
        if !seen_names.insert(peer.name.as_str()) {
            return Err(Invalid::DuplicatePeer(peer.name.clone()));
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    type IsTheRefusal = fn(&Invalid) -> bool;

    /// What every config needs beside `node` and `bgp_as`, lists empty.
    const REST: &str = "loopback: {interface: router-lo, addresses: [198.51.100.1/32]}\n\
                        ospf: {hello_s: 10, dead_s: 40, cost: 10}\nbgp_peers: []\n\
                        ospf_interfaces: []\ndirect_interfaces: []\nlearn: []\nannounce: []\n";

    /// `minimal_yaml` with `line` in place of the empty list it names.
    fn with_list(line: &str) -> String {
        let key = line.split(':').next().unwrap();
        format!(
            "{}{line}\n",
            minimal_yaml().replace(&format!("{key}: []\n"), "")
        )
    }

    fn minimal_yaml() -> String {
        format!(
            "node:\n  loopback_addresses: [\"198.51.100.1/32\", \"3fff::1/128\"]\nbgp_as: 64496\n{REST}"
        )
    }

    #[test]
    fn validate_rejects_what_bird_or_the_daemon_would_fail_on() {
        fn with(edit: fn(&mut RouterConfig)) -> RouterConfig {
            let mut cfg: RouterConfig = sliplib_yaml::from_str(&minimal_yaml()).unwrap();
            edit(&mut cfg);
            cfg
        }
        fn with_bfd(setting: &str) -> RouterConfig {
            let value = |name| if name == setting { 0 } else { 5 };
            sliplib_yaml::from_str(&format!(
                "{}bfd: {{min_rx_ms: {}, min_tx_ms: {}, multiplier: {}}}\n",
                minimal_yaml(),
                value("min_rx_ms"),
                value("min_tx_ms"),
                value("multiplier")
            ))
            .unwrap()
        }
        let cases: [(&str, RouterConfig, IsTheRefusal); 5] = [
            ("bfd.min_rx_ms: 0", with_bfd("min_rx_ms"), |refused| {
                matches!(refused, Invalid::BfdIntervalZero)
            }),
            ("bfd.min_tx_ms: 0", with_bfd("min_tx_ms"), |refused| {
                matches!(refused, Invalid::BfdIntervalZero)
            }),
            ("bfd.multiplier: 0", with_bfd("multiplier"), |refused| {
                matches!(refused, Invalid::BfdMultiplierZero)
            }),
            (
                "two peers named east",
                with(|cfg| {
                    cfg.bgp_peers = ["3fff::2", "3fff::3"]
                        .map(|address| BgpPeerEntry {
                            name: "east".to_string(),
                            address: address.parse().unwrap(),
                        })
                        .into();
                }),
                |refused| matches!(refused, Invalid::DuplicatePeer(name) if name == "east"),
            ),
            ("bgp_as: 0", with(|cfg| cfg.bgp_as = 0), |refused| {
                matches!(refused, Invalid::BgpAsZero)
            }),
        ];
        for (case, cfg, is_the_refusal) in cases {
            let refused = validate(&cfg).expect_err(case);
            assert!(is_the_refusal(&refused), "{case}: {refused:?}");
        }
    }

    #[test]
    fn parses_a_full_config() {
        let yaml = r#"
node:
  loopback_addresses: ["198.51.100.1/32", "3fff::1/128"]
bgp_as: 64496
bgp_peers:
  - name: east
    address: 3fff::2
  - name: west
    address: 3fff::3
loopback:
  interface: router-lo
  addresses: [198.51.100.1/32, 3fff::1/128, fe80::1/64]
bfd: {min_rx_ms: 250, min_tx_ms: 350, multiplier: 4}
ospf: {hello_s: 5, dead_s: 20, cost: 30}
ospf_interfaces: ["mesh-*", "router-lo"]
direct_interfaces: ["lan0"]
learn: ["203.0.113.0/27"]
announce:
  - net: "203.0.113.192/26"
  - net: "203.0.113.128/26"
"#;
        let cfg: RouterConfig = sliplib_yaml::from_str(yaml).unwrap();
        validate(&cfg).unwrap();
        assert_eq!(cfg.bgp_peers.len(), 2);
        let direct: Vec<&str> = cfg
            .direct_interfaces
            .iter()
            .map(InterfacePattern::as_str)
            .collect();
        assert_eq!(direct, ["lan0"]);
        assert_eq!(
            sliplib_yaml::to_value(&cfg).unwrap(),
            sliplib_yaml::from_str::<sliplib_yaml::Value>(yaml).unwrap()
        );
    }

    #[test]
    fn a_config_without_bfd_is_written_without_its_key() {
        let cfg: RouterConfig = sliplib_yaml::from_str(&minimal_yaml()).unwrap();
        let written = sliplib_yaml::to_value(&cfg).unwrap();
        assert_eq!(written.get("bfd"), None);
    }

    fn with_loopbacks(list: &str) -> Result<RouterConfig, String> {
        sliplib_yaml::from_str(&format!(
            "node:\n  loopback_addresses: {list}\nbgp_as: 64496\n{REST}"
        ))
        .map_err(|error| error.to_string())
    }

    #[test]
    fn the_loopbacks_read_as_one_of_each_family_in_either_order_a_bare_address_as_the_hosts() {
        for (list, ipv4, ipv6) in [
            (
                "[198.51.100.1/32, 3fff::1/128]",
                "198.51.100.1/32",
                "3fff::1/128",
            ),
            (
                "[3fff::1/128, 198.51.100.1/32]",
                "198.51.100.1/32",
                "3fff::1/128",
            ),
            (
                "[198.51.100.1, 3fff::1/64]",
                "198.51.100.1/32",
                "3fff::1/64",
            ),
            (
                "[198.51.100.1/25, 3fff::1]",
                "198.51.100.1/25",
                "3fff::1/128",
            ),
        ] {
            let loopbacks = with_loopbacks(list).unwrap().node.loopback_addresses;
            assert_eq!(loopbacks.ipv4.0.to_string(), ipv4, "{list}");
            assert_eq!(loopbacks.ipv6.0.to_string(), ipv6, "{list}");
        }
    }

    #[test]
    fn loopbacks_other_than_one_of_each_family_are_refused_at_their_key() {
        for list in [
            "[3fff::1/128]",
            "[198.51.100.1/32]",
            "[198.51.100.1/32, 198.51.100.2/32, 3fff::1/128]",
            "[198.51.100.1/32, 3fff::1/128, 3fff::2/128]",
            "[198.51.100.1/32, not-an-address]",
        ] {
            let err = with_loopbacks(list).unwrap_err();
            assert!(
                err.starts_with("node: loopback_addresses") && err.contains("at line 2"),
                "{list}: {err}"
            );
        }
    }

    #[test]
    fn the_loopbacks_are_written_ipv4_first() {
        let cfg = with_loopbacks("[3fff::1/128, 198.51.100.1/32]").unwrap();
        assert_eq!(
            sliplib_yaml::to_string(&cfg.node).unwrap(),
            "loopback_addresses:\n- 198.51.100.1/32\n- 3fff::1/128\n"
        );
    }

    #[test]
    fn a_peer_address_learn_or_announce_of_the_wrong_family_is_refused_at_its_key() {
        for (yaml, key) in [
            (
                "bgp_peers: [{name: east, address: 198.51.100.2}]",
                "bgp_peers[0].address",
            ),
            ("learn: [not-a-cidr]", "learn"),
            ("learn: [\"3fff::/64\"]", "learn"),
            ("announce: [{net: \"3fff::/64\"}]", "announce[0]"),
        ] {
            let text = with_list(yaml);
            let err = sliplib_yaml::from_str::<RouterConfig>(&text)
                .unwrap_err()
                .to_string();
            assert!(err.starts_with(&format!("{key}: ")), "{yaml}: {err}");
        }
    }

    fn pattern(text: &str) -> Result<InterfacePattern, InterfacePatternError> {
        InterfacePattern::try_from(text.to_owned())
    }

    #[test]
    fn a_pattern_with_a_star_matches_every_name_it_starts_and_a_name_only_itself() {
        let links = pattern("mesh-*").unwrap();
        assert!(links.matches("mesh-east"));
        assert!(links.matches("mesh-"));
        assert!(!links.matches("lan0"));
        assert_eq!(links.name(), None);
        let lan = pattern("lan0").unwrap();
        assert!(lan.matches("lan0"));
        assert!(!lan.matches("lan01"));
        assert_eq!(lan.name(), Some("lan0"));
    }

    #[test]
    fn a_pattern_takes_the_characters_of_a_name_and_a_star_at_the_end_only() {
        for (text, character) in [
            ("mesh-?", '?'),
            ("me*sh", '*'),
            ("**", '*'),
            ("192.0.2.0/24", '/'),
            ("a\"b", '"'),
            ("lan 0", ' '),
            ("lan\n0", '\n'),
            ("lan:0", ':'),
        ] {
            assert_eq!(
                pattern(text),
                Err(InterfacePatternError::Character {
                    pattern: text.to_owned(),
                    character
                }),
                "{text}"
            );
        }
        assert_eq!(pattern(""), Err(InterfacePatternError::Empty));
        for text in ["mesh-*", "*", "eth0.100", "bridge_lan"] {
            assert!(pattern(text).is_ok(), "{text}");
        }
    }

    #[test]
    fn the_router_loopback_is_known_by_its_entry_not_by_a_name_each_tool_spells() {
        assert!(InterfacePattern::router_loopback().is_router_loopback());
        assert_eq!(
            InterfacePattern::router_loopback().name(),
            Some(ROUTER_LOOPBACK)
        );
        assert!(pattern("router-lo").unwrap().is_router_loopback());
        assert!(!pattern("router-*").unwrap().is_router_loopback());
        assert!(!pattern("mesh-a").unwrap().is_router_loopback());
    }

    #[test]
    fn a_pattern_is_written_as_read() {
        let yaml = with_list("ospf_interfaces: [mesh-*, router-lo]");
        let cfg: RouterConfig = sliplib_yaml::from_str(&yaml).unwrap();
        assert_eq!(
            sliplib_yaml::to_string(&cfg.ospf_interfaces).unwrap(),
            "- mesh-*\n- router-lo\n"
        );
    }

    #[test]
    fn a_list_a_block_or_a_bfd_setting_left_out_is_refused_naming_it() {
        let whole = minimal_yaml();
        sliplib_yaml::from_str::<RouterConfig>(&whole).unwrap();
        let bfd = "bfd: {min_rx_ms: 300, min_tx_ms: 300, multiplier: 5}\n";
        sliplib_yaml::from_str::<RouterConfig>(&format!("{whole}{bfd}")).unwrap();
        let mut cases: Vec<(&str, String)> = [
            "bgp_peers",
            "ospf_interfaces",
            "direct_interfaces",
            "learn",
            "announce",
        ]
        .into_iter()
        .map(|key| (key, whole.replace(&format!("{key}: []\n"), "")))
        .collect();
        for (key, line) in [
            ("ospf", "ospf: {hello_s: 10, dead_s: 40, cost: 10}\n"),
            (
                "loopback",
                "loopback: {interface: router-lo, addresses: [198.51.100.1/32]}\n",
            ),
        ] {
            cases.push((key, whole.replace(line, "")));
        }
        for (key, without) in [
            ("min_rx_ms", "min_rx_ms: 300, "),
            ("min_tx_ms", "min_tx_ms: 300, "),
            ("multiplier", ", multiplier: 5"),
        ] {
            cases.push((key, format!("{whole}{}", bfd.replace(without, ""))));
        }
        for (key, left_out) in cases {
            let refused = sliplib_yaml::from_str::<RouterConfig>(&left_out).unwrap_err();
            assert!(refused.to_string().contains(key), "{key}: {refused}");
        }
    }
}
