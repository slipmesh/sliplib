//! For the tests of a platform tool: a network of two nodes as text, and a file that holds it.

use sliplib_config::v2::Platform;
use sliplib_secrets::wireguard::fixture_key;
use std::path::PathBuf;

/// `node-a`, of `talos`, with an endpoint, and `node-b`, of the tool's platform, without, on the
/// link `a-b`.
#[derive(Debug, Clone, Copy)]
pub struct TwoNodes<'a> {
    /// The link's type and settings: `wireguard: {port: 51820}`; the first key is its type.
    pub link: &'a str,
    /// Lines of keys `node-b` takes as well, indented under it.
    pub own: &'a str,
    /// Lines of further nodes.
    pub nodes: &'a str,
    /// Lines of further links.
    pub links: &'a str,
}

/// A link of type `wireguard`, nothing more.
impl Default for TwoNodes<'_> {
    fn default() -> Self {
        Self {
            link: "wireguard: {port: 51820}",
            own: "",
            nodes: "",
            links: "",
        }
    }
}

impl TwoNodes<'_> {
    pub fn text(&self, platform: Platform) -> String {
        format!(
            r#"slipmesh: {{kind: network, version: 2, revision: 1}}
addressing:
  loopback: {{ipv4: 198.51.100.0/25, ipv6: "3fff::/64"}}
routing:
  bgp: {{as: 64496}}
mesh:
  interface_prefix: mesh-
  links:
    a-b: {{type: {kind}, ends: {{node-a: {{}}, node-b: {{}}}}, {link}}}
{links}
nodes:
  node-a:
    platform: talos
    node_id: 0.0.0.1
    underlay: {{wan: {{endpoint: {{ipv4: 192.0.2.1}}}}}}
    wireguard: {{private_key: "{a}"}}
  node-b:
    platform: {platform}
    node_id: 0.0.0.2
    underlay: {{wan: {{}}}}
    wireguard: {{private_key: "{b}"}}
{own}
{nodes}
"#,
            link = self.link,
            kind = self.link.split(':').next().unwrap_or_default().trim(),
            links = self.links,
            own = self.own,
            nodes = self.nodes,
            a = fixture_key("node-a"),
            b = fixture_key("node-b"),
        )
    }
}

/// A file in a directory of its own, gone with the value.
pub struct Written(tempfile::TempDir);

impl Written {
    pub fn path(&self) -> PathBuf {
        self.0.path().join("slipmesh.yaml")
    }
}

/// # Panics
///
/// Where the file cannot be written: a test's failure.
pub fn written(text: &str) -> Written {
    let file = Written(tempfile::tempdir().expect("a temporary directory"));
    std::fs::write(file.path(), text).expect("the file written");
    file
}
