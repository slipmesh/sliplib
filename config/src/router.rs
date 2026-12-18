//! The `router` daemon's config, which the RouterOS tool reads too. Nothing is discovered.

use crate::v2::is_name_character;
use crate::v2::network::InterfacePrefix;
use crate::{Prefix, Prefix4, Prefix6};
use serde::{Deserialize, Serialize};
use std::net::Ipv6Addr;
use std::num::{NonZeroU8, NonZeroU32};

/// Only what both BIRD and RouterOS take: one end set otherwise would differ from the other. No
/// authentication: the packets travel inside WireGuard.
#[derive(Deserialize, Serialize, Debug, PartialEq, Clone)]
pub struct BfdSettings {
    pub min_rx_ms: NonZeroU32,
    pub min_tx_ms: NonZeroU32,
    pub multiplier: NonZeroU8,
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
    pub bgp_as: NonZeroU32,
    pub bgp_peers: Vec<BgpPeerEntry>,
    /// Every address [`ROUTER_LOOPBACK`] holds, applied as written.
    pub router_loopback_addresses: Vec<Prefix>,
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
/// list of the two.
#[derive(Deserialize, Serialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(from = "(Prefix4, Prefix6)", into = "(Prefix4, Prefix6)")]
pub struct Loopbacks {
    pub ipv4: Prefix4,
    pub ipv6: Prefix6,
}

impl From<(Prefix4, Prefix6)> for Loopbacks {
    fn from((ipv4, ipv6): (Prefix4, Prefix6)) -> Self {
        Self { ipv4, ipv6 }
    }
}

impl From<Loopbacks> for (Prefix4, Prefix6) {
    fn from(Loopbacks { ipv4, ipv6 }: Loopbacks) -> Self {
        (ipv4, ipv6)
    }
}

#[derive(Deserialize, Serialize, Debug, PartialEq)]
pub struct BgpPeerEntry {
    pub name: String,
    /// As BIRD's `neighbor` takes it; RFC 8950 carries IPv4 over the session.
    pub address: Ipv6Addr,
    /// The peer is a route reflector client of this node.
    pub rr_client: bool,
}

#[derive(Deserialize, Serialize, Debug, Clone, PartialEq)]
pub struct AnnounceEntry {
    pub net: Prefix4,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What every config needs beside `node` and `bgp_as`, lists empty.
    const REST: &str = "router_loopback_addresses: [198.51.100.1/32]\n\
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
    fn parses_a_full_config() {
        let yaml = r#"
node:
  loopback_addresses: ["198.51.100.1/32", "3fff::1/128"]
bgp_as: 64496
bgp_peers:
  - name: east
    address: 3fff::2
    rr_client: true
  - name: west
    address: 3fff::3
    rr_client: false
router_loopback_addresses: [198.51.100.1/32, 3fff::1/128, fe80::1/64]
bfd: {min_rx_ms: 250, min_tx_ms: 350, multiplier: 4}
ospf: {hello_s: 5, dead_s: 20, cost: 30}
ospf_interfaces: ["mesh-*", "lan0"]
direct_interfaces: ["lan0"]
learn: ["203.0.113.0/27"]
announce:
  - net: "203.0.113.192/26"
  - net: "203.0.113.128/26"
"#;
        let cfg: RouterConfig = sliplib_yaml::from_str(yaml).unwrap();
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

    #[test]
    fn a_peer_address_learn_or_announce_of_the_wrong_family_is_refused_at_its_key() {
        for (yaml, key) in [
            (
                "bgp_peers: [{name: east, address: 198.51.100.2, rr_client: false}]",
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
    fn a_pattern_is_written_as_read() {
        let yaml = with_list("ospf_interfaces: [mesh-*, lan0]");
        let cfg: RouterConfig = sliplib_yaml::from_str(&yaml).unwrap();
        assert_eq!(
            sliplib_yaml::to_string(&cfg.ospf_interfaces).unwrap(),
            "- mesh-*\n- lan0\n"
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
                "router_loopback_addresses",
                "router_loopback_addresses: [198.51.100.1/32]\n",
            ),
        ] {
            cases.push((key, whole.replace(line, "")));
        }
        let peer = "bgp_peers: [{name: east, address: 3fff::2}]\n";
        cases.push(("rr_client", whole.replace("bgp_peers: []\n", peer)));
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
