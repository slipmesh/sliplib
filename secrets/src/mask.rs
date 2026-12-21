//! Secrets kept out of output by value: every occurrence of every secret a tool knows is replaced,
//! wherever it stands, whatever field holds it.

use aho_corasick::{AhoCorasick, MatchKind, PatternID};
use std::collections::HashSet;

pub const REDACTED: &str = "<redacted>";
pub const REDACTED_OLD: &str = "<redacted, old>";
pub const REDACTED_NEW: &str = "<redacted, new>";

/// The secret values a tool knows.
pub struct Masker {
    matcher: AhoCorasick,
}

impl Masker {
    /// An empty value is no secret: it would match everywhere.
    pub fn new<S: AsRef<str>>(secrets: impl IntoIterator<Item = S>) -> Self {
        let secrets: Vec<String> = secrets
            .into_iter()
            .map(|s| s.as_ref().to_owned())
            .filter(|s| !s.is_empty())
            .collect();
        let matcher = AhoCorasick::builder()
            .match_kind(MatchKind::LeftmostLongest)
            .build(secrets)
            .expect("a set of plain strings builds");
        Self { matcher }
    }

    /// `text` with every secret replaced by [`REDACTED`].
    pub fn mask(&self, text: &str) -> String {
        self.replace(text, |_| REDACTED)
    }

    /// `before` and `after` with every secret replaced: by [`REDACTED`] where it stands on both
    /// sides, by [`REDACTED_OLD`] or [`REDACTED_NEW`] where on one side only. A diff of the two
    /// still shows that a secret changed, and never the secret.
    pub fn mask_pair(&self, before: &str, after: &str) -> (String, String) {
        let found = |text: &str| -> HashSet<PatternID> {
            self.matcher.find_iter(text).map(|m| m.pattern()).collect()
        };
        let (in_before, in_after) = (found(before), found(after));
        let marked = |id, other_side: &HashSet<PatternID>, this_side_only| {
            if other_side.contains(&id) {
                REDACTED
            } else {
                this_side_only
            }
        };
        (
            self.replace(before, |id| marked(id, &in_after, REDACTED_OLD)),
            self.replace(after, |id| marked(id, &in_before, REDACTED_NEW)),
        )
    }

    fn replace(&self, text: &str, marker: impl Fn(PatternID) -> &'static str) -> String {
        let mut masked = String::with_capacity(text.len());
        self.matcher
            .replace_all_with(text, &mut masked, |found, _, out| {
                out.push_str(marker(found.pattern()));
                true
            });
        masked
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_occurrence_of_a_secret_is_replaced_the_longer_of_two_overlapping_first() {
        let masker = Masker::new(["key", "keyring", ""]);
        assert_eq!(
            masker.mask("a: key\nb: [keyring, key]\nc: none\n"),
            "a: <redacted>\nb: [<redacted>, <redacted>]\nc: none\n"
        );
    }

    #[test]
    fn a_secret_on_one_side_of_a_pair_is_marked_old_or_new_and_on_both_kept_alike() {
        let masker = Masker::new(["kept", "old-key", "new-key"]);
        assert_eq!(
            masker.mask_pair("a: kept\nb: old-key\n", "a: kept\nb: new-key\n"),
            (
                "a: <redacted>\nb: <redacted, old>\n".to_owned(),
                "a: <redacted>\nb: <redacted, new>\n".to_owned()
            )
        );
    }
}
