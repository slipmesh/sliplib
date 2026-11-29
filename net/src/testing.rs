//! For the tests that need a network namespace of their own. Each panics where it fails: it is
//! called from a test, which the panic fails.

use std::process::Command;

/// For the test's thread, which runs its `#[tokio::test]` runtime and the `ip` it starts.
pub fn own_network_namespace() {
    nix::sched::unshare(nix::sched::CloneFlags::CLONE_NEWNET).expect("unshare(CLONE_NEWNET)");
}

/// What `ip <args>` prints, `args` split at spaces.
pub fn ip(args: &str) -> String {
    let output = Command::new("ip")
        .args(args.split(' '))
        .output()
        .expect("ip runs");
    assert!(output.status.success(), "ip {args}: {output:?}");
    String::from_utf8(output.stdout).expect("ip prints UTF-8")
}
