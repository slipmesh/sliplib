//! The keys and obfuscation the files lack, generated as `Minted` for the caller to write. The whole
//! network at once: a link's ends share one obfuscation, and a node needs its peers' keys.

use crate::network::{self, Mesh};
use crate::secrets;
use sliplib_config::Obfuscation;
use sliplib_config::v2::Name;
use sliplib_config::v2::network::LinkKind;
use sliplib_secrets::wireguard::PrivateKey;
use std::fmt;

mod obfuscation_gen;

#[derive(Default)]
pub struct Minted {
    /// By node.
    pub node_keys: Vec<(Name, PrivateKey)>,
    /// By link; only the fields generated.
    pub link_obfuscation: Vec<(Name, Obfuscation)>,
}

impl Minted {
    /// Where each value goes, as a message names it; none where nothing is minted.
    pub fn routes(&self) -> Vec<String> {
        let nodes = self.node_keys.iter().map(|(node, _)| node.as_str());
        let links = self.link_obfuscation.iter().map(|(link, _)| link.as_str());
        nodes
            .map(network::node_key)
            .chain(links.map(network::link_obfuscation))
            .collect()
    }
}

/// The headers the named obfuscation holds, its type's where it sets none included, leave fewer
/// values than it lacks.
#[derive(Debug, PartialEq, Eq)]
pub struct NoHeaderLeft(String);

impl fmt::Display for NoHeaderLeft {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}: the magic headers it holds leave fewer values than the headers it lacks; they are its own h1..h4 and the ones its type's obfuscation gives it - narrow them where they are written, or write all four",
            self.0
        )
    }
}

impl std::error::Error for NoHeaderLeft {}

/// The fields `held` lacks of those the module recommends ranges for, drawn beside those it holds.
/// `name` is what a refusal calls it.
pub fn obfuscation(held: &Obfuscation, name: &str) -> Result<Obfuscation, NoHeaderLeft> {
    let fresh = obfuscation_gen::generate(held).ok_or_else(|| NoHeaderLeft(name.to_owned()))?;
    Ok(secrets::lacked(held, &fresh))
}

/// A `wireguard` link gets none: it would become an obfuscated one.
pub fn create(mesh: &Mesh<'_>) -> Result<Minted, NoHeaderLeft> {
    let mut minted = Minted::default();

    for (name, node) in &mesh.network().nodes {
        if node.private_key().is_none() && mesh.needs_a_key(name.as_str()) {
            minted
                .node_keys
                .push((name.clone(), PrivateKey::generate()));
        }
    }

    for (name, link) in &mesh.network().mesh.links {
        if matches!(link.kind, LinkKind::Wireguard(_)) {
            continue;
        }
        let entry = network::link_obfuscation(name.as_str());
        let generated = obfuscation(&link.kind.obfuscation(), &entry)?;
        if generated != Obfuscation::default() {
            minted.link_obfuscation.push((name.clone(), generated));
        }
    }

    Ok(minted)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{NODE_D, example};

    /// The example before anything is minted.
    fn unminted(overlay: &str) -> Mesh<'static> {
        crate::test_support::mesh(crate::test_support::laid(&[
            crate::test_support::EXAMPLE_MESH,
            overlay,
        ]))
    }

    #[test]
    fn what_is_minted_is_named_as_the_files_write_it() {
        let minted = super::create(&unminted("{}")).unwrap();
        assert_eq!(
            minted.routes(),
            [
                "nodes.node-a.wireguard.private_key",
                "nodes.node-b.wireguard.private_key",
                "nodes.node-c.wireguard.private_key",
                "nodes.router1.wireguard.private_key",
                "mesh.links.a-b.amneziawg.obfuscation",
                "mesh.links.a-c.amneziawg.obfuscation",
            ]
        );
    }

    #[test]
    fn a_link_with_no_header_left_is_named_as_the_files_write_it() {
        let full = "{mesh: {links: {a-b: {amneziawg: {obfuscation: {h1: 0-4294967295}}}}}}";
        let refusal = super::create(&unminted(full)).err();
        assert_eq!(
            refusal,
            Some(NoHeaderLeft(
                "mesh.links.a-b.amneziawg.obfuscation".to_owned()
            ))
        );
        let told = refusal.unwrap().to_string();
        assert!(
            told.contains("mesh.links.a-b.amneziawg.obfuscation"),
            "{told}"
        );
    }

    #[test]
    fn nothing_is_minted_for_files_that_lack_nothing() {
        let minted = super::create(&crate::test_support::example("{}")).unwrap();
        assert_eq!(minted.routes(), [""; 0]);
    }

    #[test]
    fn mint_creates_a_key_for_a_node_on_a_link_alone() {
        let network = example(&format!(
            "{{nodes: {{node-b: {{wireguard: null}}, node-d: {NODE_D}}}}}"
        ));
        let minted = super::create(&network).unwrap();
        let keyed: Vec<&str> = minted
            .node_keys
            .iter()
            .map(|(node, _)| node.as_str())
            .collect();
        assert_eq!(keyed, ["node-b"]);
    }
}
