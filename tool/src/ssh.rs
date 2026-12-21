//! A node reached with the system's `ssh` as `ssh <node>`: `~/.ssh/config` gives its host name,
//! port, key and user, `--user` the user over it, and an agent or a key file authenticates. A
//! shim but for the arguments: running `ssh` is tested only against a device.

use std::io::Write;
use std::process::{Command, ExitStatus, Output, Stdio};

#[derive(Debug, thiserror::Error)]
pub enum SshError {
    #[error("failed to run ssh")]
    Spawn(#[source] std::io::Error),
    #[error("ssh to {node} failed ({status}): {}", [stdout, stderr].map(String::as_str).join("\n").trim())]
    Failed {
        node: String,
        status: ExitStatus,
        stdout: String,
        stderr: String,
    },
    #[error("{node} printed what is not UTF-8")]
    NotUtf8 { node: String },
}

pub struct Ssh {
    node: String,
    user: Option<String>,
}

impl Ssh {
    pub fn new(node: &str, user: Option<&str>) -> Self {
        Self {
            node: node.to_owned(),
            user: user.map(str::to_owned),
        }
    }

    /// `command` in the node's shell, `input` on its standard input; its standard output. Without
    /// a command the node runs `input` itself, which keeps what it holds out of any command line.
    pub fn run(&self, command: Option<&str>, input: &str) -> Result<String, SshError> {
        let mut child = Command::new("ssh")
            .args(self.args(command))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(SshError::Spawn)?;
        if let Some(mut stdin) = child.stdin.take() {
            // ssh gone early fails the write: its exit status and output say why.
            let _ = stdin.write_all(input.as_bytes());
        }
        let output = child.wait_with_output().map_err(SshError::Spawn)?;
        if !output.status.success() {
            return Err(self.failed(output));
        }
        String::from_utf8(output.stdout).map_err(|_| SshError::NotUtf8 {
            node: self.node.clone(),
        })
    }

    fn failed(&self, output: Output) -> SshError {
        let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).trim().to_owned();
        SshError::Failed {
            node: self.node.clone(),
            status: output.status,
            stdout: text(&output.stdout),
            stderr: text(&output.stderr),
        }
    }

    /// A prompt would hang a run nobody watches: `BatchMode` makes it a failure.
    fn args<'a>(&'a self, command: Option<&'a str>) -> Vec<&'a str> {
        let mut args = vec!["-o", "BatchMode=yes"];
        if let Some(user) = &self.user {
            args.extend(["-l", user]);
        }
        args.extend(["--", &self.node]);
        args.extend(command);
        args
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::process::ExitStatusExt;

    #[test]
    fn the_node_is_reached_by_its_name_and_a_user_given_overrides_the_configs() {
        assert_eq!(
            Ssh::new("node-b", None).args(Some("uci show")),
            ["-o", "BatchMode=yes", "--", "node-b", "uci show"]
        );
        assert_eq!(
            Ssh::new("node-b", Some("ops")).args(Some("uci show")),
            [
                "-o",
                "BatchMode=yes",
                "-l",
                "ops",
                "--",
                "node-b",
                "uci show"
            ]
        );
    }

    #[test]
    fn without_a_command_the_node_runs_its_input() {
        assert_eq!(
            Ssh::new("router1", None).args(None),
            ["-o", "BatchMode=yes", "--", "router1"]
        );
    }

    #[test]
    fn a_failure_to_run_ssh_names_its_cause_once_in_the_chain() {
        let cause = std::io::Error::from(std::io::ErrorKind::NotFound);
        let error = SshError::Spawn(cause);
        let mut chain = vec![error.to_string()];
        let mut source = std::error::Error::source(&error);
        while let Some(cause) = source {
            chain.push(cause.to_string());
            source = cause.source();
        }
        let chain = chain.join(": ");
        let cause = std::io::Error::from(std::io::ErrorKind::NotFound).to_string();
        assert_eq!(chain.matches(&cause).count(), 1, "{chain}");
    }

    #[test]
    fn a_failure_names_the_node_and_carries_both_outputs() {
        let output = Output {
            status: ExitStatus::from_raw(1 << 8),
            stdout: b"failure: refused\n".to_vec(),
            stderr: b"warning\n".to_vec(),
        };
        let error = Ssh::new("router1", None).failed(output).to_string();
        for part in ["router1", "failure: refused", "warning"] {
            assert!(error.contains(part), "{error}");
        }
    }
}
