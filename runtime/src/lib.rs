//! Logging and shutdown, set up alike for every daemon and tool, and a daemon's Prometheus
//! endpoint.

#[cfg(all(feature = "metrics", target_os = "linux"))]
pub mod metrics;
#[cfg(feature = "serve")]
mod serve;
#[cfg(feature = "serve")]
pub use serve::{ServeError, Shutdown, serve};

use tracing_subscriber::EnvFilter;
use tracing_subscriber::filter::LevelFilter;

/// A daemon's: to stdout, by `RUST_LOG`. No timestamp or colour: Talos's service log and the
/// container runtime stamp each line and store it as text.
pub fn init_tracing() {
    init(std::io::stdout);
}

/// A command-line tool's: as [`init_tracing`], to stderr, leaving stdout to what the tool prints.
pub fn init_tool_tracing() {
    init(std::io::stderr);
}

fn init<W>(writer: W)
where
    W: for<'w> tracing_subscriber::fmt::MakeWriter<'w> + Send + Sync + 'static,
{
    tracing_subscriber::fmt()
        .with_env_filter(filter(std::env::var("RUST_LOG").ok().as_deref()))
        .without_time()
        .with_ansi(false)
        .with_writer(writer)
        .init();
}

/// INFO where `RUST_LOG` is unset or empty: Talos starts an extension service with no environment.
fn filter(rust_log: Option<&str>) -> EnvFilter {
    EnvFilter::builder()
        .with_default_directive(LevelFilter::INFO.into())
        .parse_lossy(rust_log.unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn info_and_above_are_logged_unless_rust_log_says_otherwise() {
        for (rust_log, level) in [
            (None, LevelFilter::INFO),
            (Some(""), LevelFilter::INFO),
            (Some("debug"), LevelFilter::DEBUG),
            (Some("error"), LevelFilter::ERROR),
        ] {
            assert_eq!(
                filter(rust_log).max_level_hint(),
                Some(level),
                "{rust_log:?}"
            );
        }
    }
}
