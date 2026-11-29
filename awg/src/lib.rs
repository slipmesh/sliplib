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
        command: &'static str,
        #[source]
        source: genetlink::GenetlinkError,
    },
    #[error("{command}: the reply did not decode")]
    Reply {
        command: &'static str,
        #[source]
        source: netlink_packet_core::DecodeError,
    },
    #[error("{command}: the module refused it")]
    Refused {
        command: &'static str,
        #[source]
        source: std::io::Error,
    },
    /// The reason alone, not the decoder's error: that one names a character of the key and where.
    #[error("interface {interface}: invalid {key}: {reason}")]
    Key {
        interface: String,
        key: &'static str,
        reason: KeyError,
    },
    #[error("interface {interface}")]
    Obfuscation {
        interface: String,
        #[source]
        source: ObfuscationError,
    },
    #[error(transparent)]
    Link(#[from] sliplib_net::route::Error),
}
