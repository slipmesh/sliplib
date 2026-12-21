//! What every platform tool shares: `slipmesh-<platform> <command> --in <file>... [--node
//! <node>]... [--check] [--diff]`, and how it prints what changes.

use std::path::PathBuf;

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
