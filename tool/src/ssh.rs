//! A node reached with the system's `ssh` as `ssh <node>`: `~/.ssh/config` gives its host name,
//! port, key and user, `--user` the user over it, and an agent or a key file authenticates. A
//! shim but for the arguments: running `ssh` is tested only against a device.

use std::io::Write;
use std::process::{Command, ExitStatus, Stdio};

#[derive(Debug, thiserror::Error)]
pub enum SshError {
    #[error("failed to run ssh: {0}")]
    Spawn(#[source] std::io::Error),
    #[error("ssh to {node} failed ({status}): {stderr}")]
    Failed {
        node: String,
        status: ExitStatus,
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

    /// `command` in the node's shell, `input` on its standard input; its standard output.
    pub fn run(&self, command: &str, input: &str) -> Result<String, SshError> {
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
            return Err(SshError::Failed {
                node: self.node.clone(),
                status: output.status,
                stderr: String::from_utf8_lossy(&output.stderr).trim().to_owned(),
            });
        }
        String::from_utf8(output.stdout).map_err(|_| SshError::NotUtf8 {
            node: self.node.clone(),
        })
    }

    /// A prompt would hang a run nobody watches: `BatchMode` makes it a failure.
    fn args<'a>(&'a self, command: &'a str) -> Vec<&'a str> {
        let mut args = vec!["-o", "BatchMode=yes"];
        if let Some(user) = &self.user {
            args.extend(["-l", user]);
        }
        args.extend(["--", &self.node, command]);
        args
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_node_is_reached_by_its_name_and_a_user_given_overrides_the_configs() {
        assert_eq!(
            Ssh::new("node-b", None).args("uci show"),
            ["-o", "BatchMode=yes", "--", "node-b", "uci show"]
        );
        assert_eq!(
            Ssh::new("node-b", Some("ops")).args("uci show"),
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
}
