//! What every platform tool shares: `slipmesh-<platform> <command> --in <file>... [--node <node>]...
//! [--user <user>] [--check] [--diff]`, run in two passes, and how it prints what changes.

pub mod plan;
pub mod ssh;
#[cfg(any(test, feature = "test-support"))]
pub mod test_support;

use anyhow::Context;
use clap::{Args, FromArgMatches};
use sliplib_config::v2::{File, Platform};
use sliplib_mesh::Mesh;
use sliplib_secrets::mask::Masker;
use ssh::Ssh;
use std::path::PathBuf;
use std::process::ExitCode;

/// What a tool is: the platform it configures, its command, and whether it reaches a node over
/// ssh.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Spec {
    pub platform: Platform,
    /// The subcommand that takes the nodes: `apply`, `generate`.
    pub command: &'static str,
    pub about: &'static str,
    /// Whether the command takes `--user`.
    pub ssh: bool,
}

/// The command line of a run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Targets {
    pub inputs: Vec<PathBuf>,
    pub nodes: Vec<String>,
    pub check: bool,
    pub diff: bool,
    /// Only for a tool with ssh.
    pub user: Option<String>,
}

#[derive(clap::Args)]
struct Flags {
    /// The files of slipmesh.yaml as plain text, laid over each other; may be repeated. A wrapper
    /// that decrypts them passes their paths here.
    #[arg(long = "in", num_args = 1.., required = true)]
    inputs: Vec<PathBuf>,
    /// A node to configure, of the tool's platform; may be repeated. Without one, every node of
    /// the platform.
    #[arg(long = "node")]
    nodes: Vec<String>,
    /// Write nothing.
    #[arg(long)]
    check: bool,
    /// Print what changes, secrets hidden; with --check, what would.
    #[arg(long)]
    diff: bool,
}

#[derive(clap::Args)]
struct Login {
    /// The user to log in as, over the one `~/.ssh/config` gives the node; the host name, port
    /// and key still come from there.
    #[arg(long)]
    user: Option<String>,
}

impl Targets {
    /// `node` reached as the command line asks.
    pub fn ssh(&self, node: &str) -> Ssh {
        Ssh::new(node, self.user.as_deref())
    }
}

/// A run as [`run`] has read it, given to each call of its [`Tool`].
pub struct Run<'a> {
    pub targets: &'a Targets,
    pub files: &'a File,
    pub mesh: &'a Mesh<'a>,
    /// The nodes the command takes, in the order [`Mesh::nodes_on`] gives.
    pub nodes: &'a [String],
}

/// One node's plan: what it changes, and what its write sends.
pub struct Planned<W> {
    pub converged: Converged,
    pub write: W,
}

/// A platform's own part of a run.
pub trait Tool {
    /// What `prepare` gives every `plan` and `write`.
    type Prepared;
    /// What a node's plan hands to its write.
    type Write;

    /// Once, before any node: what refuses or warns about the files as a whole.
    fn prepare(&self, run: &Run<'_>) -> anyhow::Result<Self::Prepared>;

    /// Everything a node's write needs, read and computed, writing nothing.
    fn plan(
        &self,
        run: &Run<'_>,
        prepared: &Self::Prepared,
        node: &str,
    ) -> anyhow::Result<Planned<Self::Write>>;

    /// Never with `--check`.
    fn write(
        &self,
        run: &Run<'_>,
        prepared: &Self::Prepared,
        node: &str,
        write: Self::Write,
    ) -> anyhow::Result<()>;
}

/// `cli` with the command of `spec` and its flags.
pub fn command(cli: clap::Command, spec: &Spec) -> clap::Command {
    let command = Flags::augment_args(clap::Command::new(spec.command).about(spec.about));
    let command = if spec.ssh {
        Login::augment_args(command)
    } else {
        command
    };
    cli.subcommand_required(true).subcommand(command)
}

/// The command line of the command of `spec`, from the matches of [`command`]'s; `None` where
/// they are of another command of the tool.
pub fn targets(matches: &clap::ArgMatches, spec: &Spec) -> Option<Targets> {
    let matches = matches.subcommand_matches(spec.command)?;
    let flags = Flags::from_arg_matches(matches).unwrap_or_else(|e| e.exit());
    let user = if spec.ssh {
        Login::from_arg_matches(matches)
            .unwrap_or_else(|e| e.exit())
            .user
    } else {
        None
    };
    Some(Targets {
        inputs: flags.inputs,
        nodes: flags.nodes,
        check: flags.check,
        diff: flags.diff,
        user,
    })
}

/// A tool's whole `main`: logging set up, `cli` with the command of `spec` parsed, then [`run`]
/// and [`finish`]. `cli` gives the tool's name, version and about: `clap::command!()`.
pub fn main(cli: clap::Command, spec: &Spec, tool: &impl Tool) -> ExitCode {
    sliplib_runtime::init_tool_tracing();
    let name = cli.get_name().to_owned();
    let result = match targets(&command(cli, spec).get_matches(), spec) {
        Some(targets) => run(&targets, spec.platform, tool),
        None => Err(anyhow::anyhow!(
            "the command {} was not given",
            spec.command
        )),
    };
    finish(&name, result)
}

/// The nodes the command takes, of `platform`, in two passes: every node planned, its diff printed
/// with `--diff` as soon as it is; then, but for `--check`, every node written, and each node's
/// counts logged once it is done. An error in the first pass writes nothing; one in the second
/// stops it at that node.
pub fn run(targets: &Targets, platform: Platform, tool: &impl Tool) -> anyhow::Result<()> {
    execute(
        targets,
        platform,
        tool,
        |node, converged| {
            if targets.diff {
                print_diff(shown(node, converged));
            }
        },
        |node, converged| converged.counts.log(node, targets.check),
    )
}

/// The exit code of a run's `result`, a failure logged with its every cause under `tool`'s name.
pub fn finish(tool: &str, result: anyhow::Result<()>) -> ExitCode {
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            tracing::error!(error = failure_text(&e), "{tool} failed");
            ExitCode::FAILURE
        }
    }
}

fn execute<T: Tool>(
    targets: &Targets,
    platform: Platform,
    tool: &T,
    mut planned: impl FnMut(&str, &Converged),
    mut done: impl FnMut(&str, &Converged),
) -> anyhow::Result<()> {
    let files = File::open(&targets.inputs)?;
    let mesh = Mesh::of(&files)?;
    let nodes = mesh.nodes_on(&targets.nodes, platform)?;
    let run = Run {
        targets,
        files: &files,
        mesh: &mesh,
        nodes: &nodes,
    };
    let prepared = tool.prepare(&run)?;
    let mut plans = Vec::with_capacity(nodes.len());
    for node in &nodes {
        let plan = tool
            .plan(&run, &prepared, node)
            .with_context(|| node.clone())?;
        planned(node, &plan.converged);
        plans.push((node, plan));
    }
    for (node, plan) in plans {
        if !targets.check {
            tool.write(&run, &prepared, node, plan.write)
                .with_context(|| node.clone())?;
        }
        done(node, &plan.converged);
    }
    Ok(())
}

/// What converging one node did, or with `--check` would do.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Converged {
    pub diff_lines: Vec<String>,
    pub counts: Counts,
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

/// `error` with its every cause, the secrets of `masker` hidden: a node may print back a value it
/// was sent.
pub fn masked(masker: &Masker, error: anyhow::Error) -> anyhow::Error {
    anyhow::anyhow!(masker.mask(&failure_text(&error)))
}

/// What a command changed on one node, or with `--check` would.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Counts {
    pub added: usize,
    pub updated: usize,
    pub removed: usize,
}

impl Counts {
    fn log(&self, node: &str, check: bool) {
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
    use sliplib_mesh::network::NodeError;
    use sliplib_secrets::wireguard::fixture_key;
    use std::cell::RefCell;

    const APPLY: Spec = Spec {
        platform: Platform::OpenWRT,
        command: "apply",
        about: "Converge the nodes",
        ssh: true,
    };

    const GENERATE: Spec = Spec {
        platform: Platform::OpenWRT,
        command: "generate",
        about: "Write the nodes' files",
        ssh: false,
    };

    /// `args` to a tool of `spec` with a further command of its own, `template`.
    fn parsed(spec: &Spec, args: &[&str]) -> Result<Option<Targets>, clap::Error> {
        let cli = command(
            clap::Command::new("tool").subcommand(clap::Command::new("template")),
            spec,
        );
        cli.clone().debug_assert();
        let matches =
            cli.try_get_matches_from(std::iter::once("tool").chain(args.iter().copied()))?;
        Ok(targets(&matches, spec))
    }

    #[test]
    fn the_command_takes_several_nodes_check_with_diff_and_the_user_where_the_tool_has_ssh() {
        let targets = parsed(
            &APPLY,
            &[
                "apply", "--in", "a.yaml", "b.yaml", "--node", "node-a", "--node", "node-b",
                "--user", "ops", "--check", "--diff",
            ],
        )
        .unwrap()
        .unwrap();
        assert_eq!(
            targets.inputs,
            [PathBuf::from("a.yaml"), PathBuf::from("b.yaml")]
        );
        assert_eq!(targets.nodes, ["node-a", "node-b"]);
        assert_eq!(targets.user.as_deref(), Some("ops"));
        assert!(targets.check && targets.diff);
    }

    #[test]
    fn a_tool_without_ssh_has_its_own_command_and_no_user() {
        let targets = parsed(&GENERATE, &["generate", "--in", "a.yaml", "--check"])
            .unwrap()
            .unwrap();
        assert_eq!(targets.user, None);
        assert!(targets.check && !targets.diff);
        assert!(parsed(&GENERATE, &["generate", "--in", "a.yaml", "--user", "ops"]).is_err());
    }

    #[test]
    fn another_command_of_the_tool_gives_no_targets() {
        assert_eq!(parsed(&GENERATE, &["template"]).unwrap(), None);
    }

    #[test]
    fn a_run_succeeds_or_fails_by_its_result() {
        assert_eq!(finish("tool", Ok(())), ExitCode::SUCCESS);
        assert_eq!(
            finish("tool", Err(anyhow::anyhow!("refused"))),
            ExitCode::FAILURE
        );
    }

    fn taking(file: &test_support::Written, nodes: &[&str], check: bool) -> Targets {
        Targets {
            inputs: vec![file.path()],
            nodes: nodes.iter().map(|n| (*n).to_owned()).collect(),
            check,
            diff: false,
            user: None,
        }
    }

    #[test]
    fn a_node_is_reached_as_the_user_the_command_line_names() {
        let targets = Targets {
            user: Some("ops".to_owned()),
            ..taking(&test_support::written(""), &[], false)
        };
        let ssh = targets.ssh("router1");
        assert_eq!(
            ssh.args(None),
            ["-o", "BatchMode=yes", "-l", "ops", "--", "router1"]
        );
    }

    fn failure() -> anyhow::Error {
        ssh::SshError::Spawn(std::io::ErrorKind::NotFound.into()).into()
    }

    /// What a run asked of its tool, in order.
    #[derive(Default)]
    struct Recording {
        /// The node whose plan fails.
        failing: Option<&'static str>,
        /// The node whose write fails.
        unwritable: Option<&'static str>,
        /// Fails `prepare`.
        unprepared: bool,
        calls: RefCell<Vec<String>>,
    }

    impl Tool for Recording {
        /// The nodes `prepare` saw.
        type Prepared = String;
        type Write = String;

        fn prepare(&self, run: &Run<'_>) -> anyhow::Result<String> {
            let nodes = run.nodes.join(" ");
            self.calls.borrow_mut().push(format!("prepare {nodes}"));
            if self.unprepared {
                anyhow::bail!("the files are refused");
            }
            Ok(nodes)
        }

        fn plan(
            &self,
            _run: &Run<'_>,
            prepared: &String,
            node: &str,
        ) -> anyhow::Result<Planned<String>> {
            self.calls
                .borrow_mut()
                .push(format!("plan {node} of {prepared}"));
            if self.failing == Some(node) {
                return Err(failure());
            }
            Ok(Planned {
                converged: Converged::default(),
                write: format!("the write of {node}"),
            })
        }

        fn write(
            &self,
            _run: &Run<'_>,
            prepared: &String,
            node: &str,
            write: String,
        ) -> anyhow::Result<()> {
            self.calls
                .borrow_mut()
                .push(format!("write {node} {write} of {prepared}"));
            if self.unwritable == Some(node) {
                return Err(failure());
            }
            Ok(())
        }
    }

    /// `node-b` and `node-c`, of openwrt, each on a link to `node-a`.
    fn three_nodes() -> test_support::Written {
        let node_c = format!(
            "  node-c: {{platform: openwrt, node_id: 0.0.0.3, underlay: {{wan: {{}}}}, \
             wireguard: {{private_key: \"{}\"}}}}",
            fixture_key("node-c")
        );
        let network = test_support::TwoNodes {
            nodes: &node_c,
            links: "    a-c: {type: wireguard, ends: {node-a: {}, node-c: {}}, wireguard: {port: 51821}}",
            ..Default::default()
        };
        test_support::written(&network.text(Platform::OpenWRT))
    }

    fn executed(tool: &Recording, targets: &Targets) -> (anyhow::Result<()>, Vec<String>) {
        let shown = RefCell::new(Vec::new());
        let result = execute(
            targets,
            Platform::OpenWRT,
            tool,
            |node, _| shown.borrow_mut().push(format!("planned {node}")),
            |node, _| shown.borrow_mut().push(format!("done {node}")),
        );
        (result, shown.into_inner())
    }

    #[test]
    fn every_node_is_planned_before_any_is_written_and_each_is_done_after_its_write() {
        let file = three_nodes();
        let tool = Recording::default();
        let (result, shown) = executed(&tool, &taking(&file, &[], false));
        result.unwrap();
        assert_eq!(
            tool.calls.into_inner(),
            [
                "prepare node-b node-c",
                "plan node-b of node-b node-c",
                "plan node-c of node-b node-c",
                "write node-b the write of node-b of node-b node-c",
                "write node-c the write of node-c of node-b node-c",
            ]
        );
        assert_eq!(
            shown,
            [
                "planned node-b",
                "planned node-c",
                "done node-b",
                "done node-c"
            ]
        );
    }

    #[test]
    fn a_check_plans_every_node_and_writes_none() {
        let file = three_nodes();
        let tool = Recording::default();
        let (result, shown) = executed(&tool, &taking(&file, &[], true));
        result.unwrap();
        assert_eq!(
            tool.calls.into_inner(),
            [
                "prepare node-b node-c",
                "plan node-b of node-b node-c",
                "plan node-c of node-b node-c",
            ]
        );
        assert_eq!(
            shown,
            [
                "planned node-b",
                "planned node-c",
                "done node-b",
                "done node-c"
            ]
        );
    }

    #[test]
    fn a_secret_a_node_prints_back_is_masked_in_the_error_and_each_cause_stays() {
        let key = fixture_key("own");
        let error = anyhow::anyhow!("refused private_key='{key}'").context("network");
        let masked = failure_text(&masked(&Masker::new([key.as_str()]), error));
        assert_eq!(masked, "network: refused private_key='<redacted>'");
    }

    #[test]
    fn a_failed_plan_on_any_node_stops_the_run_before_any_write_naming_its_node_and_cause() {
        let file = three_nodes();
        let tool = Recording {
            failing: Some("node-c"),
            ..Default::default()
        };
        let result = run(&taking(&file, &[], false), Platform::OpenWRT, &tool);
        let text = failure_text(&result.unwrap_err());
        let cause = std::io::Error::from(std::io::ErrorKind::NotFound).to_string();
        assert!(text.contains("node-c") && text.contains(&cause), "{text}");
        assert!(
            !tool
                .calls
                .into_inner()
                .iter()
                .any(|c| c.starts_with("write")),
            "a node was written"
        );
    }

    #[test]
    fn a_failed_write_stops_the_run_at_its_node_naming_it_and_the_next_node_is_not_written() {
        let file = three_nodes();
        let tool = Recording {
            unwritable: Some("node-b"),
            ..Default::default()
        };
        let (result, _) = executed(&tool, &taking(&file, &[], false));
        let text = failure_text(&result.unwrap_err());
        assert!(text.contains("node-b"), "{text}");
        assert!(
            !tool
                .calls
                .into_inner()
                .iter()
                .any(|c| c.starts_with("write node-c")),
            "node-c was written"
        );
    }

    #[test]
    fn a_refused_preparation_plans_nothing() {
        let file = three_nodes();
        let tool = Recording {
            unprepared: true,
            ..Default::default()
        };
        let (result, shown) = executed(&tool, &taking(&file, &[], false));
        assert!(result.is_err());
        assert_eq!(tool.calls.into_inner(), ["prepare node-b node-c"]);
        assert_eq!(shown, [] as [String; 0]);
    }

    #[test]
    fn a_node_of_another_platform_is_refused_naming_it_before_anything_is_asked_of_the_tool() {
        let file = three_nodes();
        let tool = Recording::default();
        let (result, _) = executed(&tool, &taking(&file, &["node-a"], false));
        let refused = result.unwrap_err();
        assert!(
            matches!(
                refused.downcast_ref::<NodeError>(),
                Some(NodeError::OtherPlatform { node, .. }) if node == "node-a"
            ),
            "{refused:?}"
        );
        assert_eq!(tool.calls.into_inner(), [] as [String; 0]);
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
