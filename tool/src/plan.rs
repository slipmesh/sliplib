//! The add/update/remove plan of one table: what to add, which held rows to change and which to
//! remove so that the rows the tool owns become the desired ones.

use std::collections::HashMap;
use std::hash::Hash;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan<D> {
    pub add: Vec<D>,
    pub update: Vec<(String, D)>,
    pub remove: Vec<String>,
}

impl<D> Plan<D> {
    pub fn is_empty(&self) -> bool {
        self.add.is_empty() && self.update.is_empty() && self.remove.is_empty()
    }
}

/// A row the device holds, under the id the device gives it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Held<D> {
    pub id: String,
    pub value: D,
}

/// Every held row is the tool's: one it does not want is removed. A row is matched by `key`;
/// `unchanged` takes the held value, then the desired one. A key desired twice takes its last
/// value; what is added keeps the order of `desired`.
pub fn diff<D: Clone, K: Eq + Hash>(
    current: &[Held<D>],
    desired: &[D],
    key: impl Fn(&D) -> K,
    unchanged: impl Fn(&D, &D) -> bool,
) -> Plan<D> {
    let mut desired_by_key: HashMap<K, &D> = desired.iter().map(|d| (key(d), d)).collect();

    let mut remove = Vec::new();
    let mut update = Vec::new();

    for c in current {
        match desired_by_key.remove(&key(&c.value)) {
            Some(d) => {
                if !unchanged(&c.value, d) {
                    update.push((c.id.clone(), d.clone()));
                }
            }
            None => remove.push(c.id.clone()),
        }
    }

    let add = desired
        .iter()
        .filter_map(|d| desired_by_key.remove(&key(d)))
        .cloned()
        .collect();

    Plan {
        add,
        update,
        remove,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn held(id: &str, value: (&'static str, u8)) -> Held<(&'static str, u8)> {
        Held {
            id: id.to_owned(),
            value,
        }
    }

    /// A desired 0 leaves the held value as it is.
    fn plan(
        current: &[Held<(&'static str, u8)>],
        desired: &[(&'static str, u8)],
    ) -> Plan<(&'static str, u8)> {
        diff(
            current,
            desired,
            |(name, _)| *name,
            |held, want| want.1 == 0 || held == want,
        )
    }

    #[test]
    fn a_row_unwanted_is_removed_a_changed_one_updated_by_its_id_and_a_new_one_added() {
        let current = [
            held("*1", ("kept", 1)),
            held("*2", ("changed", 1)),
            held("*3", ("gone", 1)),
            held("*4", ("unset", 1)),
        ];
        assert_eq!(
            plan(
                &current,
                &[("kept", 1), ("changed", 2), ("unset", 0), ("new", 1)]
            ),
            Plan {
                add: vec![("new", 1)],
                update: vec![("*2".to_owned(), ("changed", 2))],
                remove: vec!["*3".to_owned()],
            }
        );
    }

    #[test]
    fn what_is_added_keeps_the_order_it_is_desired_in() {
        let names: Vec<&'static str> = (0..64u8)
            .map(|n| &*Box::leak(format!("row-{n}").into_boxed_str()))
            .collect();
        let desired: Vec<(&'static str, u8)> = names.iter().map(|n| (*n, 0)).collect();
        assert_eq!(plan(&[], &desired).add, desired);
    }

    #[test]
    fn a_key_desired_twice_is_added_or_updated_once_with_its_last_value() {
        let desired = [("twice", 1), ("other", 1), ("twice", 2)];
        assert_eq!(plan(&[], &desired).add, [("twice", 2), ("other", 1)]);
        let current = [held("*1", ("twice", 1))];
        let result = plan(&current, &desired);
        assert_eq!(result.update, [("*1".to_owned(), ("twice", 2))]);
        assert_eq!(result.add, [("other", 1)]);
    }

    #[test]
    fn a_plan_of_one_change_of_any_kind_is_not_empty() {
        let none = || Plan::<u8> {
            add: vec![],
            update: vec![],
            remove: vec![],
        };
        assert!(none().is_empty());
        assert!(
            !Plan {
                add: vec![1],
                ..none()
            }
            .is_empty()
        );
        assert!(
            !Plan {
                update: vec![("*1".to_owned(), 1)],
                ..none()
            }
            .is_empty()
        );
        assert!(
            !Plan {
                remove: vec!["*1".to_owned()],
                ..none()
            }
            .is_empty()
        );
    }
}
