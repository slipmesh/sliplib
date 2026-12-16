//! Who holds an iBGP session with whom.

use super::check::Invalid;
use super::file::Error;
use super::groups::{Group, Resolved};
use super::network::Session;
use super::{Map, Name};

/// A client speaks to each reflector of its group, and the nodes that are no group's client form
/// one full mesh: every node, without `routing.bgp.sessions`.
#[derive(Debug, Default)]
pub struct Sessions {
    /// Each client with its reflectors.
    reflectors: Map<Name, Vec<Name>>,
}

impl Sessions {
    pub(super) fn resolve(
        written: &Map<Name, Session>,
        nodes: &[Name],
        groups: &Resolved,
    ) -> Result<Self, Error> {
        let mut sessions = Self::default();
        let mut group_of: Map<Name, &Name> = Map::new();
        for (name, session) in written {
            let reach = |group: &Group, key: &str| {
                let whose = format!("routing.bgp.sessions.{name}.{key}");
                groups
                    .reach(&group.selection(), nodes, &whose)
                    .map_err(Error::Groups)
            };
            let reflectors = reach(&session.reflectors, "reflectors")?;
            for client in reach(&session.clients, "clients")? {
                if reflectors.contains(&client) {
                    continue;
                }
                if let Some(first) = group_of.insert(client.clone(), name) {
                    return Err(Invalid::ClientTwice {
                        node: client,
                        first: first.clone(),
                        second: name.clone(),
                    }
                    .into());
                }
                sessions.reflectors.insert(client, reflectors.clone());
            }
        }
        for node in nodes {
            sessions.ends_on_top(node, &mut Vec::new())?;
        }
        Ok(sessions)
    }

    /// Going from `node` to its reflectors, and on, passes no node twice.
    fn ends_on_top<'a>(&'a self, node: &'a Name, way: &mut Vec<&'a Name>) -> Result<(), Invalid> {
        if let Some(start) = way.iter().position(|passed| *passed == node) {
            let round: Vec<&str> = way[start..]
                .iter()
                .copied()
                .chain([node])
                .map(Name::as_str)
                .collect();
            return Err(Invalid::ReflectorLoop(round.join(", ")));
        }
        if let Some(reflectors) = self.reflectors.get(node) {
            way.push(node);
            for reflector in reflectors {
                self.ends_on_top(reflector, way)?;
            }
            way.pop();
        }
        Ok(())
    }

    /// Whether `client` is one of `reflector`'s own.
    pub fn reflects(&self, reflector: &str, client: &str) -> bool {
        self.reflectors
            .get(client)
            .is_some_and(|reflectors| reflectors.iter().any(|name| name.as_str() == reflector))
    }

    /// Whether the two nodes hold a session with each other.
    pub fn joins(&self, a: &str, b: &str) -> bool {
        let top = |node| !self.reflectors.contains_key(node);
        self.reflects(a, b) || self.reflects(b, a) || (top(a) && top(b))
    }
}

#[cfg(test)]
mod tests {
    use super::super::groups::{Groups, GroupsError};
    use super::*;

    const NODES: [&str; 6] = ["a", "b", "c", "d", "e", "f"];

    fn resolve(sessions: &str) -> Result<Sessions, Error> {
        let nodes: Vec<Name> = NODES
            .iter()
            .map(|name| Name::try_from((*name).to_owned()).unwrap())
            .collect();
        let groups = Groups::default().resolve(&nodes).unwrap();
        let written: Map<Name, Session> = sliplib_yaml::from_str(sessions).unwrap();
        Sessions::resolve(&written, &nodes, &groups)
    }

    /// Each session once, `>` from a reflector to its own client.
    fn held(sessions: &str) -> Vec<String> {
        let sessions = resolve(sessions).unwrap();
        let mut held = Vec::new();
        for (index, a) in NODES.iter().enumerate() {
            for b in &NODES[index + 1..] {
                assert_eq!(sessions.joins(a, b), sessions.joins(b, a), "{a} {b}");
                let joins = sessions.joins(a, b);
                if sessions.reflects(a, b) {
                    assert!(joins, "{a} {b}");
                    held.push(format!("{a}>{b}"));
                } else if sessions.reflects(b, a) {
                    assert!(joins, "{a} {b}");
                    held.push(format!("{b}>{a}"));
                } else if joins {
                    held.push(format!("{a}-{b}"));
                }
            }
        }
        held
    }

    #[test]
    fn without_sessions_every_node_joins_every_other() {
        let held = held("{}");
        assert_eq!(held.len(), 15);
        assert!(held.iter().all(|session| session.contains('-')), "{held:?}");
    }

    // Its own reflectors are left out of its clients.
    #[test]
    fn a_client_joins_the_reflectors_of_its_group_and_no_other_node() {
        assert_eq!(
            held("{one: {reflectors: [a, b], clients: [all]}}"),
            [
                "a-b", "a>c", "a>d", "a>e", "a>f", "b>c", "b>d", "b>e", "b>f"
            ]
        );
    }

    #[test]
    fn the_nodes_that_are_no_groups_client_form_one_mesh_which_joins_the_groups() {
        assert_eq!(
            held("{east: {reflectors: [a], clients: [b]}, west: {reflectors: [c], clients: [d]}}"),
            ["a>b", "a-c", "a-e", "a-f", "c>d", "c-e", "c-f", "e-f"]
        );
    }

    #[test]
    fn a_reflector_that_is_a_client_speaks_to_its_clients_and_to_its_own_reflectors() {
        assert_eq!(
            held(
                "{top: {reflectors: [a], clients: [b, c]}, \
                 east: {reflectors: [b], clients: [d]}, \
                 west: {reflectors: [c], clients: [e, f]}}"
            ),
            ["a>b", "a>c", "b>d", "c>e", "c>f"]
        );
    }

    #[test]
    fn a_node_that_is_a_client_of_two_groups_is_refused_naming_both() {
        let refusal = resolve(
            "{east: {reflectors: [a], clients: [c]}, west: {reflectors: [b], clients: [c]}}",
        )
        .unwrap_err();
        assert!(
            matches!(
                &refusal,
                Error::Invalid(Invalid::ClientTwice { node, first, second })
                    if node.as_str() == "c" && first.as_str() == "east" && second.as_str() == "west"
            ),
            "{refusal:?}"
        );
    }

    #[test]
    fn reflectors_that_go_round_are_refused_naming_the_way() {
        for (sessions, way) in [
            (
                "{one: {reflectors: [a], clients: [b]}, two: {reflectors: [b], clients: [a]}}",
                "a, b, a",
            ),
            // `a` leads into the loop and is not on it, and `e` is a way out of it.
            (
                "{one: {reflectors: [e, b], clients: [a, d]}, \
                 two: {reflectors: [c], clients: [b]}, three: {reflectors: [d], clients: [c]}}",
                "b, c, d, b",
            ),
        ] {
            let refusal = resolve(sessions).unwrap_err();
            assert!(
                matches!(&refusal, Error::Invalid(Invalid::ReflectorLoop(told)) if told == way),
                "{sessions}: {refusal:?}"
            );
        }
    }

    #[test]
    fn an_empty_list_is_refused_naming_the_session_and_its_key() {
        for (sessions, key) in [
            ("{one: {reflectors: [], clients: [a]}}", "reflectors"),
            ("{one: {reflectors: [a], clients: []}}", "clients"),
        ] {
            let refusal = resolve(sessions).unwrap_err();
            assert!(
                matches!(&refusal, Error::Groups(GroupsError::Empty(whose))
                    if *whose == format!("routing.bgp.sessions.one.{key}")),
                "{sessions}: {refusal:?}"
            );
        }
    }

    #[test]
    fn a_name_nobody_has_is_refused_naming_the_session_and_its_key() {
        for (sessions, key) in [
            ("{one: {reflectors: [x], clients: [a]}}", "reflectors"),
            ("{one: {reflectors: [a], clients: [x]}}", "clients"),
        ] {
            let refusal = resolve(sessions).unwrap_err();
            assert!(
                matches!(&refusal, Error::Groups(GroupsError::UnknownName { whose, .. })
                    if *whose == format!("routing.bgp.sessions.one.{key}")),
                "{sessions}: {refusal:?}"
            );
        }
    }
}
