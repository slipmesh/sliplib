//! What every platform tool shares: `slipmesh-<platform> <command> --in <file>... [--node
//! <node>]... [--check] [--diff]`, and how it prints what changes.

pub mod plan;
pub mod ssh;
#[cfg(any(test, feature = "test-support"))]
pub mod test_support;

use sliplib_config::v2::{File, Platform};
use sliplib_mesh::Mesh;
use sliplib_mesh::network::NodeError;
use sliplib_mesh::render::{NodeConfigs, node_configs};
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

/// What a command did on each node it took.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    pub check: bool,
    pub diff: bool,
    pub nodes: Vec<Converged>,
}

/// One node: the lines of its diff and what changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Converged {
    pub node: String,
    pub diff_lines: Vec<String>,
    pub counts: Counts,
}

impl Report {
    pub fn of(targets: &Targets, nodes: Vec<Converged>) -> Self {
        Self {
            check: targets.check,
            diff: targets.diff,
            nodes,
        }
    }

    /// The lines `--diff` prints, none without it.
    fn shown(&self) -> impl Iterator<Item = &str> {
        self.nodes
            .iter()
            .filter(|_| self.diff)
            .flat_map(|node| node.diff_lines.iter().map(String::as_str))
    }
}

/// The `main` of a tool: logging set up, its command line parsed and `run` on it, then the
/// report or the error, which is logged as its whole chain. `tool` names the tool in that line.
pub fn main<C: clap::Parser, E: std::fmt::Display>(
    tool: &str,
    run: impl FnOnce(&C) -> Result<Report, E>,
) -> ExitCode {
    sliplib_runtime::init_tracing();
    finish(tool, run(&C::parse()))
}

fn finish<E: std::fmt::Display>(tool: &str, result: Result<Report, E>) -> ExitCode {
    match result {
        Ok(report) => {
            print_diff(report.shown());
            for node in &report.nodes {
                node.counts.log(&node.node, report.check);
            }
            ExitCode::SUCCESS
        }
        Err(e) => {
            tracing::error!(error = format!("{e:#}"), "{tool} failed");
            ExitCode::FAILURE
        }
    }
}

/// What a command changed on one node, or with `--check` would.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Counts {
    pub added: usize,
    pub updated: usize,
    pub removed: usize,
}

impl Counts {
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

    fn targets(file: &test_support::Written, nodes: &[&str]) -> Targets {
        Targets {
            inputs: vec![file.path()],
            nodes: nodes.iter().map(|n| (*n).to_owned()).collect(),
            check: false,
            diff: false,
            user: None,
        }
    }

    #[test]
    fn the_nodes_read_are_those_the_command_takes_and_one_of_another_platform_is_refused_naming_it()
    {
        let network = test_support::TwoNodes {
            link: "wireguard: {port: 51820}",
            ..Default::default()
        };
        let file = test_support::written(&network.text(Platform::OpenWRT));
        let read = targets(&file, &[]).read_nodes(Platform::OpenWRT).unwrap();
        let names: Vec<&str> = read.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(names, ["node-b"]);
        assert_eq!(read[0].1.awg.interfaces[0].name, "mesh-node-a");
        let refused = targets(&file, &["node-a"])
            .read_nodes(Platform::OpenWRT)
            .unwrap_err();
        assert!(
            matches!(&refused, ReadError::Node(NodeError::OtherPlatform { node, .. }) if node == "node-a"),
            "{refused:?}"
        );
    }

    #[test]
    fn the_diff_is_shown_with_diff_alone_and_a_failure_exits_with_one() {
        let node = |name: &str| Converged {
            node: name.to_owned(),
            diff_lines: vec![format!("+ {name}")],
            counts: Counts::default(),
        };
        let mut report = Report {
            check: false,
            diff: true,
            nodes: vec![node("node-a"), node("node-b")],
        };
        assert_eq!(report.shown().collect::<Vec<_>>(), ["+ node-a", "+ node-b"]);
        report.diff = false;
        assert_eq!(report.shown().count(), 0);
        assert_eq!(finish("tool", Ok::<_, String>(report)), ExitCode::SUCCESS);
        assert_eq!(
            finish::<String>("tool", Err("refused".into())),
            ExitCode::FAILURE
        );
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
