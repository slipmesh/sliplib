//! What every platform's `awg` daemon shares of its config.

use crate::v2::network::{Endpoint, EndpointError, EndpointKeys, InterfacePrefix};
use crate::{Obfuscation, Prefix, Range};
use serde::{Deserialize, Serialize};
use sliplib_net::Family;
use sliplib_secrets::wireguard::PrivateKey;

#[derive(Deserialize, Serialize, Debug, PartialEq)]
pub struct AwgConfig {
    /// The daemon removes an `amneziawg` interface of this prefix that the config does not name, and
    /// no other.
    pub interface_prefix: InterfacePrefix,
    pub interfaces: Vec<InterfaceEntry>,
}

impl AwgConfig {
    /// Every secret value the config holds, for keeping them out of output.
    pub fn secrets(&self) -> Vec<&str> {
        self.interfaces
            .iter()
            .flat_map(|entry| {
                let header = entry.obfuscation.header_protection_key.as_ref();
                std::iter::once(entry.private_key.expose()).chain(header.map(|key| key.expose()))
            })
            .collect()
    }
}

#[derive(Deserialize, Serialize, Debug, PartialEq)]
pub struct InterfaceEntry {
    /// At most 15 bytes: `IFNAMSIZ` is 16 with the NUL.
    pub name: String,
    pub listen_port: u16,
    pub addresses: Vec<Prefix>,
    /// The daemon generates and keeps none.
    pub private_key: PrivateKey,
    pub obfuscation: Obfuscation,
    /// Unset leaves the kernel's default for a new interface.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mtu: Option<u32>,
    /// Unset sends none, and the mark the device has stays.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fwmark: Option<u32>,
    pub peers: Vec<PeerEntry>,
}

#[derive(Deserialize, Serialize, Debug, PartialEq)]
pub struct PeerEntry {
    pub public_key: String,
    /// For display only: the public key is the identity.
    pub name: String,
    /// Unset, the peer is waited for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub endpoint: Option<PeerEndpoint>,
    /// A full tunnel is `0.0.0.0/0` and `::/0`.
    pub allowed_ips: Vec<Prefix>,
    /// Seconds, or a range the module draws from at every timer; `0` or unset sends none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub persistent_keepalive: Option<Range<u16>>,
}

/// Where a peer is dialed: an address, or a name resolved in its family alone, and a port. Written
/// as `{ipv4: <host>, port: <port>}` or `{ipv6: …}`.
#[derive(Deserialize, Serialize, Debug, Clone, PartialEq, Eq)]
#[serde(try_from = "PeerEndpointKeys", into = "PeerEndpointKeys")]
pub struct PeerEndpoint {
    host: Endpoint,
    port: u16,
}

impl PeerEndpoint {
    pub fn new(host: Endpoint, port: u16) -> Self {
        Self { host, port }
    }

    pub fn family(&self) -> Family {
        self.host.family()
    }

    /// As written.
    pub fn host(&self) -> &str {
        self.host.host()
    }

    pub fn port(&self) -> u16 {
        self.port
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct PeerEndpointKeys {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    ipv4: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    ipv6: Option<String>,
    port: u16,
}

impl TryFrom<PeerEndpointKeys> for PeerEndpoint {
    type Error = EndpointError;

    fn try_from(keys: PeerEndpointKeys) -> Result<Self, EndpointError> {
        let host = Endpoint::try_from(EndpointKeys {
            ipv4: keys.ipv4,
            ipv6: keys.ipv6,
        })?;
        Ok(Self::new(host, keys.port))
    }
}

impl From<PeerEndpoint> for PeerEndpointKeys {
    fn from(endpoint: PeerEndpoint) -> Self {
        let EndpointKeys { ipv4, ipv6 } = endpoint.host.into();
        Self {
            ipv4,
            ipv6,
            port: endpoint.port,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn awg(interfaces: Vec<InterfaceEntry>) -> AwgConfig {
        AwgConfig {
            interface_prefix: "mesh-".to_owned().try_into().unwrap(),
            interfaces,
        }
    }

    fn iface(name: &str) -> InterfaceEntry {
        InterfaceEntry {
            name: name.to_string(),
            listen_port: 51820,
            addresses: vec![],
            private_key: "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=".into(),
            obfuscation: Obfuscation::default(),
            mtu: None,
            fwmark: None,
            peers: vec![],
        }
    }

    #[test]
    fn the_secrets_are_every_interfaces_private_key_and_header_protection_key() {
        let mut protected = iface("mesh-b");
        protected.private_key = "BBBB".into();
        protected.obfuscation.header_protection_key = Some("CCCC".into());
        let config = awg(vec![iface("mesh-a"), protected]);
        assert_eq!(
            config.secrets(),
            [
                "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=",
                "BBBB",
                "CCCC"
            ]
        );
    }

    #[test]
    fn an_mtu_is_read_when_given_and_left_out_when_not() {
        let yaml = "interface_prefix: mesh-\ninterfaces:\n  - name: mesh-a\n    listen_port: 51820\n    \
                    addresses: []\n    private_key: \"AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=\"\n    \
                    obfuscation: {}\n    mtu: 1420\n    peers: []\n";
        let cfg: AwgConfig = sliplib_yaml::from_str(yaml).unwrap();
        assert_eq!(cfg.interfaces[0].mtu, Some(1420));
        let unset = awg(vec![iface("mesh-a")]);
        assert!(!sliplib_yaml::to_string(&unset).unwrap().contains("mtu"));
    }

    #[test]
    fn a_fwmark_is_read_when_given_and_left_out_when_not() {
        let yaml = "interface_prefix: mesh-\ninterfaces:\n  - name: mesh-a\n    listen_port: 51820\n    \
                    addresses: []\n    private_key: \"AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=\"\n    \
                    obfuscation: {}\n    fwmark: 1048576\n    peers: []\n";
        let cfg: AwgConfig = sliplib_yaml::from_str(yaml).unwrap();
        assert_eq!(cfg.interfaces[0].fwmark, Some(1_048_576));
        let unset = awg(vec![iface("mesh-a")]);
        assert!(!sliplib_yaml::to_string(&unset).unwrap().contains("fwmark"));
    }

    #[test]
    fn a_list_or_the_obfuscation_left_out_is_refused_naming_it() {
        let whole = "interface_prefix: mesh-\ninterfaces:\n  - name: mesh-a\n    listen_port: 51820\n    \
                     addresses: []\n    private_key: \"AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=\"\n    \
                     obfuscation: {}\n    peers: [{public_key: k, name: n, allowed_ips: []}]\n";
        sliplib_yaml::from_str::<AwgConfig>(whole).unwrap();
        for (key, left_out) in [
            ("interfaces", "interface_prefix: mesh-\n".to_owned()),
            ("addresses", whole.replace("    addresses: []\n", "")),
            ("obfuscation", whole.replace("    obfuscation: {}\n", "")),
            (
                "peers",
                whole.replace(
                    "    peers: [{public_key: k, name: n, allowed_ips: []}]\n",
                    "",
                ),
            ),
            ("name", whole.replace("name: n, ", "")),
            ("allowed_ips", whole.replace(", allowed_ips: []", "")),
        ] {
            let refused = sliplib_yaml::from_str::<AwgConfig>(&left_out).unwrap_err();
            assert!(refused.to_string().contains(key), "{key}: {refused}");
        }
    }

    const FULL_CONFIG: &str = r#"
interface_prefix: mesh-
interfaces:
  - name: mesh-a1b2c3d4
    listen_port: 51820
    addresses: ["fe80::a1b2:c3d4/64"]
    private_key: "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA="
    obfuscation: {jc: 4, jmin: 40, jmax: 70}
    mtu: 1420
    peers:
      - public_key: "BBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBB="
        name: east
        endpoint: {ipv6: "2001:db8::7", port: 51820}
        allowed_ips: ["0.0.0.0/0", "::/0"]
        persistent_keepalive: 20-30
  - name: mesh-e5f6a7b8
    listen_port: 51900
    addresses: ["203.0.113.1/27", "3fff:99::1/64"]
    private_key: "CCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCC="
    obfuscation:
      s1: 50
      s2: 100
      s3: 60
      s4: 20
      h1: 1101
      h2: 2202
      h3: 3303
      h4: 4400-4499
      i1: "<b 0xabcd><c><t>"
      i2: "<r 32>"
      i3: "<r 8>"
      i4: "<rc 12>"
      i5: "<rd 6>"
      header_protection_key: "EEEEEEEEEEEEEEEEEEEEEEEEEEEEEEEEEEEEEEEEEEE="
      content_padding_addition: 128
      rekey_after_time: 120
      rekey_timeout: 6
      reject_after_time: 170
      keepalive_timeout: 12
      max_handshake_attempts: 90
      random_trailers: false
      disable_cookies: false
    peers:
      - public_key: "DDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDD="
        name: west
        allowed_ips: ["203.0.113.5/32"]
        # A key of earlier releases: read, and ignored.
        advanced_security: true
"#;

    #[test]
    fn parses_a_full_config_from_yaml() {
        let yaml = FULL_CONFIG;
        let cfg: AwgConfig = sliplib_yaml::from_str(yaml).unwrap();
        assert_eq!(cfg.interface_prefix.as_str(), "mesh-");
        let without_prefix = yaml.replace("interface_prefix: mesh-\n", "");
        assert!(sliplib_yaml::from_str::<AwgConfig>(&without_prefix).is_err());
        assert_eq!(cfg.interfaces.len(), 2);
        let dialed = &cfg.interfaces[0].peers[0];
        assert_eq!(dialed.name, "east");
        let endpoint = dialed.endpoint.as_ref().unwrap();
        assert_eq!(
            (endpoint.family(), endpoint.host(), endpoint.port()),
            (Family::Ipv6, "2001:db8::7", 51820)
        );
        assert_eq!(
            dialed.persistent_keepalive,
            Some(Range::new(20, 30).unwrap())
        );
        assert_eq!(
            cfg.interfaces[1].peers[0].allowed_ips,
            [Prefix::try_from("203.0.113.5/32".to_owned()).unwrap()]
        );
        assert_eq!(cfg.interfaces[1].obfuscation.s3, Some(60));
        assert_eq!(
            cfg.interfaces[1].obfuscation.i1,
            Some("<b 0xabcd><c><t>".to_string())
        );
        assert_eq!(
            cfg.interfaces[1].obfuscation.header_protection_key,
            Some("EEEEEEEEEEEEEEEEEEEEEEEEEEEEEEEEEEEEEEEEEEE=".into())
        );
        assert_eq!(
            cfg.interfaces[1].obfuscation.content_padding_addition,
            Some(128.into())
        );
        assert_eq!(
            cfg.interfaces[1].obfuscation.max_handshake_attempts,
            Some(90.into())
        );
        let written = sliplib_yaml::to_string(&cfg).unwrap();
        assert_eq!(sliplib_yaml::from_str::<AwgConfig>(&written).unwrap(), cfg);
    }

    #[test]
    fn a_peer_with_nothing_optional_set_is_written_with_its_key_name_and_allowed_ips_alone() {
        let written = sliplib_yaml::to_value(waited_for(dialed(None))).unwrap();
        let keys: Vec<&str> = written["interfaces"][0]["peers"][0]
            .as_mapping()
            .unwrap()
            .keys()
            .map(|key| key.as_str().unwrap())
            .collect();
        assert_eq!(keys, ["public_key", "name", "allowed_ips"]);
    }

    #[test]
    fn an_address_or_allowed_ips_entry_that_is_not_a_cidr_is_refused_at_its_key() {
        for (field, key) in [
            ("addresses: [not-a-cidr]", "interfaces[0].addresses"),
            ("addresses: [198.51.100.1]", "interfaces[0].addresses"),
            (
                "peers: [{public_key: k, name: n, allowed_ips: [not-a-cidr]}]",
                "interfaces[0].peers[0].allowed_ips",
            ),
        ] {
            let yaml = format!(
                "interface_prefix: mesh-\ninterfaces:\n  - name: mesh-a\n    listen_port: 51820\n    private_key: \
                 \"AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=\"\n    {field}\n"
            );
            let err = sliplib_yaml::from_str::<AwgConfig>(&yaml)
                .unwrap_err()
                .to_string();
            assert!(err.starts_with(&format!("{key}: ")), "{field}: {err}");
        }
    }

    fn dialed(persistent_keepalive: Option<Range<u16>>) -> AwgConfig {
        let mut a = iface("mesh-a");
        a.peers.push(PeerEntry {
            public_key: "k".to_string(),
            name: "n".to_string(),
            endpoint: Some(sliplib_yaml::from_str("{ipv4: 192.0.2.1, port: 51820}").unwrap()),
            allowed_ips: vec![],
            persistent_keepalive,
        });
        awg(vec![a])
    }

    #[test]
    fn a_peers_keepalive_is_written_as_a_number_or_a_range_and_left_out_when_unset() {
        for (keepalive, written) in [
            (Some(Range::from(25)), Some("persistent_keepalive: 25\n")),
            (
                Some(Range::new(20, 30).unwrap()),
                Some("persistent_keepalive: 20-30\n"),
            ),
            (None, None),
        ] {
            let cfg = dialed(keepalive);
            let yaml = sliplib_yaml::to_string(&cfg).unwrap();
            match written {
                Some(line) => assert!(yaml.contains(line), "{yaml}"),
                None => assert!(!yaml.contains("persistent_keepalive"), "{yaml}"),
            }
            assert_eq!(sliplib_yaml::from_str::<AwgConfig>(&yaml).unwrap(), cfg);
        }
    }

    /// `config`, whose one peer is dialed, with that peer only waited for.
    fn waited_for(mut config: AwgConfig) -> AwgConfig {
        config.interfaces[0].peers[0].endpoint = None;
        config
    }
}
