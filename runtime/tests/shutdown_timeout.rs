//! A test binary of its own: a signal goes to the whole process.
#![cfg(unix)]

use std::time::Duration;

use nix::sys::signal::{Signal, kill};
use nix::unistd::Pid;

#[tokio::test]
async fn work_that_outlasts_the_shutdown_timeout_fails_serve() {
    let served = tokio::time::timeout(
        Duration::from_secs(5),
        sliplib_runtime::serve(
            "test",
            Duration::from_millis(100),
            async |_| -> Result<(), nix::Error> {
                kill(Pid::this(), Signal::SIGTERM)?;
                std::future::pending().await
            },
        ),
    )
    .await
    .expect("serve waited past its shutdown timeout");
    assert!(
        matches!(
            served,
            Err(sliplib_runtime::ServeError::TimedOut { name: "test", .. })
        ),
        "{served:?}"
    );
}
