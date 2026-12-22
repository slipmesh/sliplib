//! What every platform tool shares: `slipmesh-<platform> apply --in <file>... [--node <node>]...
//! [--user <user>] [--check] [--diff]`, and how it prints what changes.

pub mod plan;
pub mod ssh;
#[cfg(any(test, feature = "test-support"))]
pub mod test_support;

use anyhow::Context;
use clap::{Args, FromArgMatches};
use sliplib_config::v2::{File, Platform};
use sliplib_mesh::Mesh;
use sliplib_mesh::network::NodeError;
use sliplib_mesh::render::{NodeConfigs, node_configs};
use ssh::Ssh;
use std::path::PathBuf;
use std::process::ExitCode;

/// The flags of a command that configures nodes.
#[derive(clap::Args, Debug, Clone, PartialEq, Eq)]
pub struct Targets {
    /// The files of slipmesh.yaml as plain text, laid over each other; may be repeated. A wrapper
    /// that decrypts them passes their paths here.
    #[arg(long = "in", num_args = 1.., required = true)]
    pub inputs: Vec<PathBuf>,
    /// A node to configure, of the tool's platform; may be repeated. Without one, every node of
    /// the platform.
    #[arg(long = "node")]
    pub nodes: Vec<String>,
    /// Write nothing.
    #[arg(long)]
    pub check: bool,
    /// Print what changes, secrets hidden; with --check, what would.
    #[arg(long)]
    pub diff: bool,
    /// The user to log in as, over the one `~/.ssh/config` gives the node; the host name, port
    /// and key still come from there.
    #[arg(long)]
    pub user: Option<String>,
}

#[derive(Debug, thiserror::Error)]
pub enum ReadError {
    #[error(transparent)]
    Files(#[from] sliplib_config::v2::Error),
    #[error(transparent)]
    Mesh(#[from] sliplib_mesh::network::Error),
    #[error(transparent)]
    Node(#[from] NodeError),
    #[error(transparent)]
    Render(#[from] sliplib_mesh::render::Error),
}

impl Targets {
    /// `node` reached as the command line asks.
    pub fn ssh(&self, node: &str) -> Ssh {
        Ssh::new(node, self.user.as_deref())
    }

    /// The configs of each node the command takes, a node of `platform`, in the order
    /// [`Mesh::nodes_on`] gives.
    pub fn read_nodes(&self, platform: Platform) -> Result<Vec<(String, NodeConfigs)>, ReadError> {
        let files = File::open(&self.inputs)?;
        let mesh = Mesh::of(&files)?;
        mesh.nodes_on(&self.nodes, platform)?
            .into_iter()
            .map(|node| {
                let configs = node_configs(&mesh, &node)?;
                Ok((node, configs))
            })
            .collect()
    }
}

/// What converging one node did, or with `--check` would do.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Converged {
    pub diff_lines: Vec<String>,
    pub counts: Counts,
}

/// A tool's whole `main`: logging set up, `cli` with the command `apply` parsed, then `converge`
/// on each node the command takes, in turn. Each node's diff is printed with `--diff` and its
/// counts logged as soon as it is done; the first error stops the run and is logged as its whole
/// chain. `cli` gives the tool's name, version and about: `clap::command!()`.
pub fn main(
    cli: clap::Command,
    platform: Platform,
    converge: impl FnMut(&Targets, &str, NodeConfigs) -> anyhow::Result<Converged>,
) -> ExitCode {
    sliplib_runtime::init_tracing();
    let tool = cli.get_name().to_owned();
    let targets = targets(&command(cli).get_matches());
    let done = |node: &str, converged: &Converged| {
        if targets.diff {
            print_diff(shown(node, converged));
        }
        converged.counts.log(node, targets.check);
    };
    match apply(&targets, platform, converge, done) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            tracing::error!(error = failure_text(&e), "{tool} failed");
            ExitCode::FAILURE
        }
    }
}

const APPLY: &str = "apply";

/// `cli` with the command `apply` and its flags.
fn command(cli: clap::Command) -> clap::Command {
    let apply =
        clap::Command::new(APPLY).about("Converge the nodes to their state in slipmesh.yaml");
    cli.subcommand_required(true)
        .subcommand(Targets::augment_args(apply))
}

fn targets(matches: &clap::ArgMatches) -> Targets {
    let apply = matches.subcommand_matches(APPLY).unwrap_or(matches);
    Targets::from_arg_matches(apply).unwrap_or_else(|e| e.exit())
}

fn apply(
    targets: &Targets,
    platform: Platform,
    mut converge: impl FnMut(&Targets, &str, NodeConfigs) -> anyhow::Result<Converged>,
    mut done: impl FnMut(&str, &Converged),
) -> anyhow::Result<()> {
    for (node, configs) in targets.read_nodes(platform)? {
        let converged = converge(targets, &node, configs).with_context(|| node.clone())?;
        done(&node, &converged);
    }
    Ok(())
}

/// A node's diff under a line that names it.
fn shown(node: &str, converged: &Converged) -> Vec<String> {
    std::iter::once(format!("{node}:"))
        .chain(converged.diff_lines.iter().cloned())
        .collect()
}

/// The error and every cause.
fn failure_text(error: &anyhow::Error) -> String {
    format!("{error:#}")
}

/// What a command changed on one node, or with `--check` would.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Counts {
    pub added: usize,
    pub updated: usize,
    pub removed: usize,
}

impl Counts {
    /// Logs what `node` changed, or with `check` would change, as every tool does once a node is
    /// done.
    pub fn log(&self, node: &str, check: bool) {
        tracing::info!(
            node,
            added = self.added,
            updated = self.updated,
            removed = self.removed,
            check,
            "converge complete"
        );
    }
}

/// Lines of a diff, each coloured by its first character where the output takes colour:
/// `anstream` leaves it out when stdout is not a terminal or `NO_COLOR` is set.
pub fn print_diff<L: AsRef<str>>(lines: impl IntoIterator<Item = L>) {
    for line in lines {
        let line = line.as_ref();
        let style = style_of(line);
        anstream::println!("{style}{line}{style:#}");
    }
}

/// `+` added, `-` removed, `~` changed, `@` a hunk's header.
fn style_of(line: &str) -> anstyle::Style {
    use anstyle::AnsiColor::{Cyan, Green, Red, Yellow};
    match line.as_bytes().first() {
        Some(b'+') => Green.on_default(),
        Some(b'-') => Red.on_default(),
        Some(b'~') => Yellow.on_default(),
        Some(b'@') => Cyan.on_default(),
        _ => anstyle::Style::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use anstyle::{AnsiColor, Style};
    use clap::{CommandFactory, Parser};

    #[derive(Parser)]
    struct Cli {
        #[command(flatten)]
        targets: Targets,
    }

    #[test]
    fn the_flags_make_a_valid_command_that_takes_several_nodes() {
        Cli::command().debug_assert();
        let cli = Cli::parse_from([
            "tool", "--in", "a.yaml", "--node", "node-a", "--node", "node-b",
        ]);
        assert_eq!(cli.targets.nodes, ["node-a", "node-b"]);
    }

    fn taking(file: &test_support::Written, nodes: &[&str]) -> Targets {
        Targets {
            inputs: vec![file.path()],
            nodes: nodes.iter().map(|n| (*n).to_owned()).collect(),
            check: false,
            diff: false,
            user: None,
        }
    }

    #[test]
    fn a_node_is_reached_as_the_user_the_command_line_names() {
        let targets = Targets {
            user: Some("ops".to_owned()),
            ..taking(&test_support::written(""), &[])
        };
        let ssh = targets.ssh("router1");
        assert_eq!(
            ssh.args(None),
            ["-o", "BatchMode=yes", "-l", "ops", "--", "router1"]
        );
    }

    #[test]
    fn the_nodes_read_are_those_the_command_takes_and_one_of_another_platform_is_refused_naming_it()
    {
        let network = test_support::TwoNodes {
            link: "wireguard: {port: 51820}",
            ..Default::default()
        };
        let file = test_support::written(&network.text(Platform::OpenWRT));
        let read = taking(&file, &[]).read_nodes(Platform::OpenWRT).unwrap();
        let names: Vec<&str> = read.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(names, ["node-b"]);
        assert_eq!(read[0].1.awg.interfaces[0].name, "mesh-node-a");
        let refused = taking(&file, &["node-a"])
            .read_nodes(Platform::OpenWRT)
            .unwrap_err();
        assert!(
            matches!(&refused, ReadError::Node(NodeError::OtherPlatform { node, .. }) if node == "node-a"),
            "{refused:?}"
        );
    }

    #[test]
    fn the_command_apply_takes_the_flags() {
        let cli = command(clap::Command::new("tool"));
        cli.clone().debug_assert();
        let matches = cli.get_matches_from([
            "tool", "apply", "--in", "a.yaml", "--node", "node-b", "--diff",
        ]);
        let targets = targets(&matches);
        assert_eq!(targets.nodes, ["node-b"]);
        assert!(targets.diff && !targets.check);
    }

    #[test]
    fn a_nodes_diff_is_shown_under_its_name() {
        let converged = Converged {
            diff_lines: vec!["+ one".into(), "- two".into()],
            counts: Counts::default(),
        };
        assert_eq!(shown("node-b", &converged), ["node-b:", "+ one", "- two"]);
    }

    #[test]
    fn each_node_is_done_as_it_converges_and_the_first_failure_stops_the_run_naming_its_node_and_cause()
     {
        let network = test_support::TwoNodes {
            nodes: "  node-c: {platform: openwrt, node_id: 0.0.0.3, underlay: {wan: {}}}",
            ..Default::default()
        };
        let file = test_support::written(&network.text(Platform::OpenWRT));
        let mut done = Vec::new();
        let failed = apply(
            &taking(&file, &[]),
            Platform::OpenWRT,
            |_, node, _| match node {
                "node-b" => Ok(Converged::default()),
                _ => Err(ssh::SshError::Spawn(std::io::ErrorKind::NotFound.into()).into()),
            },
            |node, _| done.push(node.to_owned()),
        )
        .unwrap_err();
        assert_eq!(done, ["node-b"]);
        let text = failure_text(&failed);
        let cause = std::io::Error::from(std::io::ErrorKind::NotFound).to_string();
        assert!(text.contains("node-c") && text.contains(&cause), "{text}");
    }

    #[test]
    fn a_diff_line_is_coloured_by_its_first_character() {
        for (line, style) in [
            ("+ added", AnsiColor::Green.on_default()),
            ("- removed", AnsiColor::Red.on_default()),
            ("~ changed", AnsiColor::Yellow.on_default()),
            ("@@ -1 +1 @@", AnsiColor::Cyan.on_default()),
            ("  kept", Style::new()),
            ("", Style::new()),
        ] {
            assert_eq!(style_of(line), style, "{line:?}");
        }
    }
}
