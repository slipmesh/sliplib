//! The keys and obfuscation the files lack, generated as `Minted` for the caller to write. The whole
//! network at once: a link's ends share one obfuscation, and a node needs its peers' keys.

use crate::network::{self, Mesh};
use crate::secrets;
use sliplib_config::Obfuscation;
use sliplib_config::v2::network::LinkKind;
use sliplib_secrets::wireguard::PrivateKey;
use std::fmt;

mod obfuscation_gen;

#[derive(Default)]
pub struct Minted {
    /// By position in `nodes`.
    pub node_keys: Vec<(usize, PrivateKey)>,
    /// By position in `mesh.links`; only the fields generated.
    pub link_obfuscation: Vec<(usize, Obfuscation)>,
    names: Vec<String>,
}

impl Minted {
    pub fn is_empty(&self) -> bool {
        self.names.is_empty()
    }

    /// Where each value goes, as a message names it.
    pub fn routes(&self) -> &[String] {
        &self.names
    }
}

/// Its headers, and its type's where it sets none, leave fewer values than it lacks. Named by the
/// entry of the files it is in, if any.
#[derive(Debug, PartialEq, Eq)]
pub struct NoHeaderLeft(Option<String>);

impl fmt::Display for NoHeaderLeft {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(entry) = &self.0 {
            write!(f, "{entry}: ")?;
        }
        f.write_str(
            "the magic headers it holds leave fewer values than the headers it lacks; they are its own h1..h4 and the ones its type's obfuscation gives it - narrow them where they are written, or write all four",
        )
    }
}

impl std::error::Error for NoHeaderLeft {}

/// Fills in the fields `held` lacks of those the module recommends ranges for, and returns them,
/// `None` for none.
pub fn obfuscation(held: &mut Obfuscation) -> Result<Option<Obfuscation>, NoHeaderLeft> {
    let fresh = obfuscation_gen::generate(held).ok_or(NoHeaderLeft(None))?;
    Ok(secrets::fill(held, &fresh))
}

/// As [`obfuscation`], `entry` naming it in a message.
fn mint_obfuscation(
    held: &mut Obfuscation,
    entry: &str,
) -> Result<Option<Obfuscation>, NoHeaderLeft> {
    obfuscation(held).map_err(|_| NoHeaderLeft(Some(entry.to_owned())))
}

/// A `wireguard` link gets none: it would become an obfuscated one.
pub fn create(mesh: &Mesh<'_>) -> Result<Minted, NoHeaderLeft> {
    let mut minted = Minted::default();

    for (index, (name, node)) in mesh.network().nodes.iter().enumerate() {
        if node.private_key().is_some() || !mesh.needs_a_key(name.as_str()) {
            continue;
        }
        minted.node_keys.push((index, PrivateKey::generate()));
        minted.names.push(network::node_key(name.as_str()));
    }

    for (index, (name, link)) in mesh.network().mesh.links.iter().enumerate() {
        if matches!(link.kind, LinkKind::Wireguard(_)) {
            continue;
        }
        let mut obfuscation = link.kind.obfuscation();
        let entry = network::link_obfuscation(name.as_str());
        if let Some(generated) = mint_obfuscation(&mut obfuscation, &entry)? {
            minted.link_obfuscation.push((index, generated));
            minted.names.push(entry);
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
        // By their positions in the network: the link of type `wireguard` is the third.
        let links: Vec<usize> = minted
            .link_obfuscation
            .iter()
            .map(|(link, _)| *link)
            .collect();
        assert_eq!(links, [0, 1]);
    }

    #[test]
    fn a_link_with_no_header_left_is_named_as_the_files_write_it() {
        let full = "{mesh: {links: {a-b: {amneziawg: {obfuscation: {h1: 0-4294967295}}}}}}";
        let refusal = super::create(&unminted(full)).err();
        assert_eq!(
            refusal,
            Some(NoHeaderLeft(Some(
                "mesh.links.a-b.amneziawg.obfuscation".to_owned()
            )))
        );
        let told = refusal.unwrap().to_string();
        assert!(
            told.contains("mesh.links.a-b.amneziawg.obfuscation"),
            "{told}"
        );
    }

    #[test]
    fn a_link_of_type_amneziawg_gets_every_minted_field_it_lacks() {
        let network = unminted("{}");
        let minted = super::create(&network).unwrap();
        // `a-b` and `a-c`; `a-r1` is of type `wireguard`.
        assert_eq!(minted.link_obfuscation.len(), 2);
        for (link, generated) in &minted.link_obfuscation {
            // Exactly the minted fields the link lacked: none it writes, none its type sets.
            let (_, written) = network.network().mesh.links.get_index(*link).unwrap();
            let mut lacked = secrets::unminted(&written.kind.obfuscation());
            let mut generated = sliplib_yaml::to_value(generated)
                .unwrap()
                .as_mapping()
                .unwrap()
                .iter()
                .filter(|(_, value)| !value.is_null())
                .map(|(field, _)| field.as_str().unwrap().to_owned())
                .collect::<Vec<_>>();
            lacked.sort_unstable();
            generated.sort_unstable();
            assert!(!lacked.is_empty(), "{link}");
            assert_eq!(generated, lacked, "{link}");
        }
    }

    // For an obfuscation outside a network's files, which the caller names in its own message.
    #[test]
    fn an_obfuscation_gets_the_fields_it_lacks_and_keeps_its_own() {
        let mut held = Obfuscation {
            jc: Some(7),
            h1: Some(5000.into()),
            ..Obfuscation::default()
        };
        let filled = super::obfuscation(&mut held).unwrap().unwrap();
        assert_eq!((held.jc, held.h1), (Some(7), Some(5000.into())));
        assert_eq!((filled.jc, filled.h1), (None, None));
        assert!(filled.jmin.is_some() && filled.h4.is_some(), "{filled:?}");
        held.validate().unwrap();
        assert_eq!(super::obfuscation(&mut held), Ok(None));

        let mut full = Obfuscation {
            h1: Some("0-4294967295".parse().unwrap()),
            ..Obfuscation::default()
        };
        let refusal = super::obfuscation(&mut full).unwrap_err();
        assert!(
            refusal.to_string().starts_with("the magic headers"),
            "{refusal}"
        );
    }

    #[test]
    fn nothing_is_minted_for_files_that_lack_nothing() {
        let minted = super::create(&crate::test_support::example("{}")).unwrap();
        assert!(minted.is_empty());
    }

    // The `s4` in force on a link is its type's where it sets none of its own.
    #[test]
    fn offsets_go_around_the_s4_the_type_gives_a_link() {
        let network = unminted("{mesh: {amneziawg: {obfuscation: {s4: 100}}}}");
        let off_the_header = |offset: Option<u16>| !(101..=115).contains(&offset.unwrap());
        for _ in 0..200 {
            let minted = super::create(&network).unwrap();
            assert_eq!(minted.link_obfuscation.len(), 2);
            for (link, generated) in &minted.link_obfuscation {
                assert!(
                    off_the_header(generated.s1) && off_the_header(generated.s2),
                    "{link}: {generated:?}"
                );
            }
        }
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
            .map(|(index, _)| {
                network
                    .network()
                    .nodes
                    .get_index(*index)
                    .unwrap()
                    .0
                    .as_str()
            })
            .collect();
        assert_eq!(keyed, ["node-b"]);
    }
}
