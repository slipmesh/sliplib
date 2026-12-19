//! AmneziaWG interfaces converged through the kernel module's own generic netlink family,
//! `amneziawg` version 3, and kernel routes kept for the peers whose handshakes are tracked.
#![cfg(target_os = "linux")]

mod dump;
pub mod genl;
pub mod handshake;
pub mod interface;

use sliplib_config::ObfuscationError;
use sliplib_secrets::wireguard::KeyError;

#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    #[error("failed to open a generic netlink socket")]
    Connect(#[source] std::io::Error),
    #[error("{command}: the request failed")]
    Request {
        command: String,
        #[source]
        source: genetlink::GenetlinkError,
    },
    #[error("{command}: the reply did not decode")]
    Reply {
        command: String,
        #[source]
        source: netlink_packet_core::DecodeError,
    },
    #[error("{command}: the module refused it")]
    Refused {
        command: String,
        #[source]
        source: std::io::Error,
    },
    #[error("interface {interface}: invalid {key}")]
    Key {
        interface: String,
        key: &'static str,
        #[source]
        source: KeyError,
    },
    #[error("interface {interface}: the kernel module refuses or mishandles this obfuscation")]
    Obfuscation {
        interface: String,
        #[source]
        source: ObfuscationError,
    },
    #[error(transparent)]
    Link(#[from] sliplib_net::route::Error),
}

type AnyError = dyn std::error::Error + 'static;

/// For a log field: `tracing` writes the sources of an error it is given as one, not as its text.
fn chain(error: &AnyError) -> &AnyError {
    error
}
