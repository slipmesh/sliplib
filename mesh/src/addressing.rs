//! Addresses a node's `node_id` gives: `network | node_id`.

use sliplib_net::{Ipv4Net, Ipv6Net};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

/// The low bits of `node_id` in the host part.
pub(crate) fn ipv4_in(network: Ipv4Net, node_id: Ipv4Addr) -> Ipv4Addr {
    network.network() | (node_id & network.hostmask())
}

/// `node_id` in the low bits of the host part, which the loader has checked it fits.
pub(crate) fn ipv6_in(network: Ipv6Net, node_id: Ipv4Addr) -> Ipv6Addr {
    let host = Ipv6Addr::from(u128::from(u32::from(node_id)));
    network.network() | (host & network.hostmask())
}

/// An IPv6 address in brackets.
pub fn endpoint(endpoint: &str, port: u16) -> String {
    match endpoint.parse() {
        Ok(IpAddr::V6(v6)) => format!("[{v6}]:{port}"),
        _ => format!("{endpoint}:{port}"),
    }
}

#[derive(Debug, thiserror::Error)]
#[error("the endpoint {0:?} is not `host:port` of a name or an address")]
pub struct EndpointError(String);

/// The host and the port of an [`endpoint`], an IPv6 address without its brackets.
pub fn split_endpoint(endpoint: &str) -> Result<(&str, u16), EndpointError> {
    let refused = || EndpointError(endpoint.to_owned());
    let (host, port) = endpoint.rsplit_once(':').ok_or_else(refused)?;
    let host = host
        .strip_prefix('[')
        .and_then(|h| h.strip_suffix(']'))
        .unwrap_or(host);
    let is_host = !host.is_empty()
        && host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':'));
    match (is_host, port.parse()) {
        (true, Ok(port)) => Ok((host, port)),
        _ => Err(refused()),
    }
}

/// `fe80::` and the low 32 bits: `3fff::a1b2:c3d4` gives `fe80::a1b2:c3d4`. Under a /p longer than
/// /96 they hold the network's bits too: under `3fff::ab:cd00/120`, `ab:cdXX`.
pub(crate) fn link_local_from_loopback(ipv6_loopback: Ipv6Addr) -> Ipv6Addr {
    let bits = u128::from(ipv6_loopback) as u32;
    let mut segments = [0u16; 8];
    segments[0] = 0xfe80;
    segments[6] = (bits >> 16) as u16;
    segments[7] = bits as u16;
    Ipv6Addr::from(segments)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ipv6_loopback_leaves_middle_bits_zero() {
        let network = "3fff::/32".parse().unwrap();
        let node_id = Ipv4Addr::new(198, 51, 100, 1);
        assert_eq!(ipv6_in(network, node_id).to_string(), "3fff::c633:6401");
    }

    #[test]
    fn an_endpoint_takes_the_port_and_an_ipv6_address_its_brackets() {
        assert_eq!(
            endpoint("node-a.example.com", 51820),
            "node-a.example.com:51820"
        );
        assert_eq!(endpoint("192.0.2.10", 51820), "192.0.2.10:51820");
        assert_eq!(endpoint("2001:db8::10", 51820), "[2001:db8::10]:51820");
    }

    #[test]
    fn an_endpoint_splits_into_the_host_without_brackets_and_the_port() {
        for host in ["node-a.example.com", "192.0.2.10", "2001:db8::10"] {
            assert_eq!(
                split_endpoint(&endpoint(host, 51820)).unwrap(),
                (host, 51820)
            );
        }
    }

    #[test]
    fn an_endpoint_whose_host_no_name_or_address_holds_is_refused_naming_it() {
        for endpoint in [
            "node-a.example.com;evil:51820",
            "node-a example.com:51820",
            ":51820",
            "node-a.example.com",
            "node-a.example.com:port",
        ] {
            let error = split_endpoint(endpoint).unwrap_err().to_string();
            assert!(error.contains(endpoint), "{error}");
        }
    }
}
