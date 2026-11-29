//! Name lookups that give up after a while.

use std::net::SocketAddr;
use std::time::Duration;
use tokio::net::ToSocketAddrs;

/// A resolver that does not answer is an error after this, not a hang that holds the caller.
pub const LOOKUP_TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    #[error("no answer within {LOOKUP_TIMEOUT:?}")]
    Timeout,
    #[error("the lookup failed: {0}")]
    Lookup(#[source] std::io::Error),
}

/// The addresses `target` resolves to.
pub async fn lookup(target: impl ToSocketAddrs) -> Result<impl Iterator<Item = SocketAddr>, Error> {
    tokio::time::timeout(LOOKUP_TIMEOUT, tokio::net::lookup_host(target))
        .await
        .map_err(|_| Error::Timeout)?
        .map_err(Error::Lookup)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn an_ip_target_is_its_own_address() {
        let found: Vec<SocketAddr> = lookup("192.0.2.1:53").await.unwrap().collect();
        assert_eq!(found, ["192.0.2.1:53".parse::<SocketAddr>().unwrap()]);
    }
}
