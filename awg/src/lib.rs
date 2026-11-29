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
    #[error("failed to open a generic netlink socket: {0}")]
    Connect(#[source] std::io::Error),
    #[error("{command}: the request failed: {source}")]
    Request {
        command: String,
        #[source]
        source: genetlink::GenetlinkError,
    },
    #[error("{command}: the reply did not decode: {source}")]
    Reply {
        command: String,
        #[source]
        source: netlink_packet_core::DecodeError,
    },
    #[error("{command}: the module refused it: {source}")]
    Refused {
        command: String,
        #[source]
        source: std::io::Error,
    },
    #[error("interface {interface}: invalid {key}: {reason}")]
    Key {
        interface: String,
        key: &'static str,
        reason: KeyError,
    },
    #[error("interface {interface}: {source}")]
    Obfuscation {
        interface: String,
        #[source]
        source: ObfuscationError,
    },
    #[error(transparent)]
    Link(#[from] sliplib_net::route::Error),
}
