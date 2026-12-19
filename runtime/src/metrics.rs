//! A daemon's Prometheus endpoint: `/metrics`, its registry asked for on each request.

use std::convert::Infallible;
use std::fmt::Display;
use std::future::Future;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use http_body_util::Full;
use hyper::body::Incoming;
use hyper::header::{CONTENT_TYPE, HeaderValue};
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper::{Method, Request, Response, StatusCode};
use hyper_util::rt::{TokioIo, TokioTimer};
use prometheus_client::registry::Registry;
use socket2::{Domain, Protocol, Socket, Type};
use tokio::net::TcpListener;
use tokio::sync::Semaphore;

/// What prometheus-client's text encoder writes. Prometheus picks its parser by this header.
const OPENMETRICS: &str = "application/openmetrics-text; version=1.0.0; charset=utf-8";

const TEXT: &str = "text/plain; charset=utf-8";

/// Connections served at once; past it a client waits in the listen backlog.
const CONNECTIONS: usize = 4;

/// The whole connection, slow scrapes included.
const CONNECTION_TIMEOUT: Duration = Duration::from_secs(30);

/// How long a connection may wait for a request head, the first or the next: an idle client holds
/// one of the capped connections no longer.
const HEADER_READ_TIMEOUT: Duration = Duration::from_secs(3);

/// A failed accept, such as one past the file limit, is retried after this rather than at once.
const ACCEPT_RETRY: Duration = Duration::from_secs(1);

/// Serves what `registry` gives at `GET /metrics` on `listen`, in a task of its own until the
/// process ends; any other request is a 404 that does not ask for it. The address may be on no
/// interface yet, such as a loopback another service creates: it answers once the address appears.
/// A failure of `registry` is a 500 and is logged with `{:#}`, an `anyhow` error's whole chain: a
/// failed scrape is the signal, and the daemon goes on.
pub fn serve<F, Fut, E>(listen: SocketAddr, registry: F) -> std::io::Result<()>
where
    F: Fn() -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Result<Registry, E>> + Send + 'static,
    E: Display + 'static,
{
    let listener = bind(listen)?;
    tracing::info!(%listen, "metrics endpoint listening");
    tokio::spawn(accept(listener, registry));
    Ok(())
}

/// `IP_FREEBIND` has no tokio API and needs no capability.
fn bind(listen: SocketAddr) -> std::io::Result<TcpListener> {
    let socket = Socket::new(
        Domain::for_address(listen),
        Type::STREAM,
        Some(Protocol::TCP),
    )?;
    if listen.is_ipv4() {
        socket.set_freebind_v4(true)?;
    } else {
        socket.set_freebind_v6(true)?;
    }
    socket.set_reuse_address(true)?;
    socket.set_nonblocking(true)?;
    socket.bind(&listen.into())?;
    socket.listen(128)?;
    TcpListener::from_std(socket.into())
}

async fn accept<F, Fut, E>(listener: TcpListener, registry: F)
where
    F: Fn() -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Result<Registry, E>> + Send + 'static,
    E: Display + 'static,
{
    let registry = Arc::new(registry);
    let open = Arc::new(Semaphore::new(CONNECTIONS));
    loop {
        // Fails only once closed, which nothing does.
        let Ok(permit) = Arc::clone(&open).acquire_owned().await else {
            return;
        };
        let stream = match listener.accept().await {
            Ok((stream, _)) => stream,
            Err(e) => {
                tracing::warn!(error = %e, "metrics: accept failed");
                tokio::time::sleep(ACCEPT_RETRY).await;
                continue;
            }
        };
        let registry = Arc::clone(&registry);
        tokio::spawn(async move {
            let _permit = permit;
            let service = service_fn(move |request: Request<Incoming>| {
                let scraped = (request.method() == Method::GET
                    && request.uri().path() == "/metrics")
                    .then(|| registry());
                async move { Ok::<_, Infallible>(answer(scraped).await) }
            });
            let served = tokio::time::timeout(
                CONNECTION_TIMEOUT,
                http1::Builder::new()
                    .timer(TokioTimer::new())
                    .header_read_timeout(HEADER_READ_TIMEOUT)
                    .serve_connection(TokioIo::new(stream), service),
            )
            .await;
            match served {
                Ok(Err(e)) => tracing::debug!(error = %e, "metrics: connection ended in error"),
                Err(_) => tracing::debug!("metrics: connection timed out"),
                Ok(Ok(())) => {}
            }
        });
    }
}

async fn answer<E: Display>(
    scraped: Option<impl Future<Output = Result<Registry, E>>>,
) -> Response<Full<Bytes>> {
    let Some(scraped) = scraped else {
        return respond(StatusCode::NOT_FOUND, TEXT, "not found\n".to_owned());
    };
    let body = match scraped.await {
        Ok(registry) => encode(&registry).map_err(|e| e.to_string()),
        Err(e) => Err(format!("{e:#}")),
    };
    match body {
        Ok(body) => respond(StatusCode::OK, OPENMETRICS, body),
        Err(error) => {
            tracing::warn!(error, "metrics: the scrape failed");
            respond(StatusCode::INTERNAL_SERVER_ERROR, TEXT, String::new())
        }
    }
}

fn encode(registry: &Registry) -> Result<String, std::fmt::Error> {
    let mut body = String::new();
    prometheus_client::encoding::text::encode(&mut body, registry)?;
    Ok(body)
}

fn respond(status: StatusCode, content_type: &'static str, body: String) -> Response<Full<Bytes>> {
    let mut response = Response::new(Full::new(Bytes::from(body)));
    *response.status_mut() = status;
    response
        .headers_mut()
        .insert(CONTENT_TYPE, HeaderValue::from_static(content_type));
    response
}

#[cfg(test)]
mod tests {
    use super::*;
    use prometheus_client::metrics::counter::Counter;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpStream;

    async fn one_counter() -> Result<Registry, &'static str> {
        let mut registry = Registry::default();
        registry.register("scrapes", "Scrapes", Counter::<u64>::default());
        Ok(registry)
    }

    /// An endpoint of what `registry` gives.
    async fn serving<F, Fut>(registry: F) -> SocketAddr
    where
        F: Fn() -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<Registry, &'static str>> + Send + 'static,
    {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(accept(listener, registry));
        address
    }

    async fn send(stream: &mut TcpStream, method: &str, path: &str, close: bool) {
        let connection = if close { "close" } else { "keep-alive" };
        stream
            .write_all(
                format!(
                    "{method} {path} HTTP/1.1\r\nHost: localhost\r\nConnection: {connection}\r\n\r\n"
                )
                .as_bytes(),
            )
            .await
            .unwrap();
    }

    async fn request(address: SocketAddr, method: &str, path: &str) -> String {
        let mut stream = TcpStream::connect(address).await.unwrap();
        send(&mut stream, method, path, true).await;
        let mut response = String::new();
        stream.read_to_string(&mut response).await.unwrap();
        response
    }

    #[tokio::test]
    async fn metrics_are_answered_with_their_content_type() {
        // No client takes a port of this address, as it does of 127.0.0.1.
        let free = std::net::TcpListener::bind("127.0.0.2:0").unwrap();
        let address = free.local_addr().unwrap();
        drop(free);
        serve(address, one_counter).unwrap();
        let response = request(address, "GET", "/metrics").await;
        assert!(response.starts_with("HTTP/1.1 200 OK"), "{response}");
        assert!(
            response.contains(&format!("content-type: {OPENMETRICS}")),
            "{response}"
        );
        assert!(response.contains("scrapes_total 0"), "{response}");
    }

    #[tokio::test]
    async fn another_path_or_method_is_a_404_and_asks_for_no_registry() {
        let asked = Arc::new(AtomicUsize::new(0));
        let count = Arc::clone(&asked);
        let address = serving(move || {
            count.fetch_add(1, Ordering::SeqCst);
            one_counter()
        })
        .await;
        let response = request(address, "POST", "/metrics").await;
        assert!(response.starts_with("HTTP/1.1 404 Not Found"), "{response}");
        let response = request(address, "GET", "/").await;
        assert!(response.starts_with("HTTP/1.1 404 Not Found"), "{response}");
        assert_eq!(asked.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn a_registry_that_fails_is_a_500() {
        let address = serving(async || Err("broken")).await;
        let response = request(address, "GET", "/metrics").await;
        assert!(
            response.starts_with("HTTP/1.1 500 Internal Server Error"),
            "{response}"
        );
    }

    #[tokio::test]
    async fn a_connection_past_the_cap_waits_and_an_idle_one_is_cut() {
        let address = serving(one_counter).await;
        let mut silent = Vec::new();
        for _ in 0..CONNECTIONS {
            silent.push(TcpStream::connect(address).await.unwrap());
        }
        tokio::time::sleep(Duration::from_millis(100)).await;

        let mut waiting = TcpStream::connect(address).await.unwrap();
        send(&mut waiting, "GET", "/metrics", false).await;
        let mut buf = [0; 1];
        let early = tokio::time::timeout(Duration::from_millis(300), waiting.read(&mut buf)).await;
        assert!(early.is_err(), "served past the cap");

        let mut response = String::new();
        tokio::time::timeout(
            Duration::from_secs(10),
            waiting.read_to_string(&mut response),
        )
        .await
        .expect("still waiting after the silent client's header timeout")
        .unwrap();
        assert!(response.starts_with("HTTP/1.1 200 OK"), "{response}");
        drop(silent);
    }

    /// An address on no interface yet, such as a loopback another service has still to create.
    #[tokio::test]
    async fn binds_an_address_of_either_family_that_does_not_exist_on_any_interface() {
        for listen in ["198.51.100.126:0", "[2001:db8::126]:0"] {
            let listen: SocketAddr = listen.parse().unwrap();
            let listener = bind(listen).unwrap();
            assert_eq!(listener.local_addr().unwrap().ip(), listen.ip());
        }
    }
}
