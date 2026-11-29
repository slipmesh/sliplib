//! An nftables ruleset applied through the `nft` binary.
//!
//! Only the tables a ruleset declares are replaced, never the whole ruleset: other tables on the
//! node, such as kube-proxy's, stay. A ruleset should put no `comment` on a set or a map:
//! kube-proxy's `nft` before Kubernetes 1.36.3 crashes on a full resync over the userdata nft 1.1.3
//! and later writes for one.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::{ExitStatus, Stdio};
use tokio::io::AsyncWriteExt;
use tokio::process::Command;

#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    #[error("failed to run or wait for {} {args}", nft.display())]
    Spawn {
        nft: PathBuf,
        args: &'static str,
        #[source]
        source: std::io::Error,
    },
    #[error("failed to hand the ruleset to {}", nft.display())]
    Write {
        nft: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("{} {args} exited with {status}", nft.display())]
    Failed {
        nft: PathBuf,
        args: &'static str,
        status: ExitStatus,
    },
}

const APPLY: &str = "-f -";
const LIST: &str = "list tables";

/// Loads `ruleset`, each table it declares replacing the one loaded before, in one transaction:
/// the old tables go only if the whole ruleset loads.
pub async fn apply(nft: &Path, ruleset: &str) -> Result<(), Error> {
    let spawn = |source| Error::Spawn {
        nft: nft.to_owned(),
        args: APPLY,
        source,
    };
    let write = |source| Error::Write {
        nft: nft.to_owned(),
        source,
    };
    let mut child = Command::new(nft)
        .args(APPLY.split(' '))
        .stdin(Stdio::piped())
        .spawn()
        .map_err(spawn)?;
    let Some(mut stdin) = child.stdin.take() else {
        return Err(write(std::io::Error::other("nft has no standard input")));
    };
    stdin
        .write_all(transaction(ruleset).as_bytes())
        .await
        .map_err(write)?;
    // nft reads to the end of its input, so it exits only once the pipe is closed.
    drop(stdin);
    let status = child.wait().await.map_err(spawn)?;
    succeeded(nft, APPLY, status)
}

/// Whether every table `ruleset` declares is loaded. A ruleset that declares none runs nothing.
pub async fn all_present(nft: &Path, ruleset: &str) -> Result<bool, Error> {
    if declared_tables(ruleset).is_empty() {
        return Ok(true);
    }
    let output = Command::new(nft)
        .args(LIST.split(' '))
        .stderr(Stdio::inherit())
        .output()
        .await
        .map_err(|source| Error::Spawn {
            nft: nft.to_owned(),
            args: LIST,
            source,
        })?;
    succeeded(nft, LIST, output.status)?;
    Ok(all_listed(
        ruleset,
        &String::from_utf8_lossy(&output.stdout),
    ))
}

fn succeeded(nft: &Path, args: &'static str, status: ExitStatus) -> Result<(), Error> {
    if status.success() {
        return Ok(());
    }
    Err(Error::Failed {
        nft: nft.to_owned(),
        args,
        status,
    })
}

/// `(family, name)` of each `table <family> <name>` that starts a line not commented out.
fn declared_tables(ruleset: &str) -> Vec<(&str, &str)> {
    ruleset
        .lines()
        .filter_map(|line| table(line.trim_start()))
        .collect()
}

fn table(line: &str) -> Option<(&str, &str)> {
    let mut words = line.strip_prefix("table ")?.split_whitespace();
    Some((words.next()?, words.next()?))
}

/// `ruleset`, after a `table` and a `delete table` for each table it declares: the `table` makes
/// the delete succeed on a table not loaded yet.
fn transaction(ruleset: &str) -> String {
    let mut text: String = declared_tables(ruleset)
        .into_iter()
        .map(|(family, name)| format!("table {family} {name}\ndelete table {family} {name}\n"))
        .collect();
    text.push_str(ruleset);
    text
}

/// Whether `nft list tables` printed `listing` with every table `ruleset` declares.
fn all_listed(ruleset: &str, listing: &str) -> bool {
    let listed: HashSet<(&str, &str)> = listing
        .lines()
        .filter_map(|line| table(line.trim()))
        .collect();
    declared_tables(ruleset)
        .iter()
        .all(|declared| listed.contains(declared))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_ruleset_replaces_the_tables_it_declares_in_the_same_transaction() {
        assert_eq!(
            transaction("table inet t {\n}\ntable ip n {\n}\n"),
            "table inet t\ndelete table inet t\ntable ip n\ndelete table ip n\n\
             table inet t {\n}\ntable ip n {\n}\n"
        );
    }

    #[test]
    fn every_table_header_indented_or_not_is_declared_and_none_commented_out() {
        for (ruleset, tables) in [
            (
                "table inet filter {\n    chain forward { }\n}\ntable ip nat {\n}\n",
                vec![("inet", "filter"), ("ip", "nat")],
            ),
            (
                "# table ip6 not_real {\ntable ip6 nat6 {\n",
                vec![("ip6", "nat6")],
            ),
            ("    table inet filter {\n", vec![("inet", "filter")]),
        ] {
            assert_eq!(declared_tables(ruleset), tables, "{ruleset}");
        }
    }

    #[test]
    fn a_ruleset_is_present_when_the_listing_holds_each_table_it_declares() {
        let ruleset = "table inet filter {\n}\ntable ip nat {\n}\n";
        for (listing, present) in [
            (
                "table inet filter\ntable ip nat\ntable ip kube-proxy\n",
                true,
            ),
            ("table inet filter\n", false),
            ("table ip filter\ntable ip nat\n", false),
            ("", false),
        ] {
            assert_eq!(all_listed(ruleset, listing), present, "{listing:?}");
        }
        assert!(all_listed("# nothing declared\n", ""));
    }

    #[test]
    fn an_nft_that_exits_nonzero_is_refused_with_its_arguments_and_status() {
        use std::os::unix::process::ExitStatusExt;
        let nft = Path::new("/usr/sbin/nft");
        succeeded(nft, "-f -", ExitStatus::from_raw(0)).unwrap();
        let exited_1 = ExitStatus::from_raw(1 << 8);
        let refused = succeeded(nft, "-f -", exited_1).unwrap_err();
        assert!(
            matches!(&refused, Error::Failed { nft: path, args: "-f -", status }
                if path == nft && *status == exited_1),
            "{refused:?}"
        );
    }
}
