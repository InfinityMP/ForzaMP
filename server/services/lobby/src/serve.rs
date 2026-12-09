//! The accept loop (SEAT review I6, SEAT_API.md §1 "Connections"): HTTP/1.1 over hyper with a
//! cap on open connections (new ones wait for a free slot), a cap per client address (trusted
//! proxies exempt: every player arrives through them), a header read timeout that also closes idle
//! keep-alive connections, and a deadline on reading a request body. A long-poll is not cut: the
//! header timer stops once the request head is read, and a `GET` has no body to wait for.
//!
//! Each request gets the peer as `ConnectInfo<SocketAddr>` (what the routes read) and the
//! connection's local address as [`LocalAddr`] (the `lobbyEndpoint` fallback).

use axum::Router;
use axum::extract::ConnectInfo;
use bytes::Bytes;
use http_body::{Body as HttpBody, Frame, SizeHint};
use std::collections::HashMap;
use std::future::Future;
use std::net::{IpAddr, SocketAddr};
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};
use std::time::Duration;
use tokio::net::TcpListener;
use tokio::sync::Semaphore;
use tower::ServiceExt;

/// `FI_LOBBY_MAX_CONNECTIONS`' default: below the common 1024 open-file limit of a player's shell
/// or a default container, with room for the registry and the listener.
pub const MAX_CONNECTIONS: usize = 768;
/// Open connections per client address (a household behind one NAT with a few launchers and
/// games fits; trusted proxies are exempt).
pub const PER_ADDRESS: usize = 64;
/// The longest wait for a request head, and for the next one on an idle keep-alive connection.
pub const HEADER_READ: Duration = Duration::from_secs(30);
/// The longest wait for a whole request body (bodies are at most 256 KiB).
pub const BODY_READ: Duration = Duration::from_secs(15);

/// The connection limits.
#[derive(Clone, Debug)]
pub struct Limits {
    /// Open connections at most.
    pub max_connections: usize,
    /// Open connections per client address at most (not for `exempt`).
    pub per_address: usize,
    /// [`HEADER_READ`].
    pub header_read: Duration,
    /// [`BODY_READ`].
    pub body_read: Duration,
    /// Peers not capped per address (the trusted proxies).
    pub exempt: Vec<crate::config::ProxyNet>,
}

impl Limits {
    /// The defaults with `max_connections` and the trusted proxies of `settings`.
    pub fn new(max_connections: usize, settings: &crate::config::Settings) -> Self {
        Self {
            max_connections,
            per_address: PER_ADDRESS,
            header_read: HEADER_READ,
            body_read: BODY_READ,
            exempt: settings.trusted_proxies.clone(),
        }
    }
}

/// The local address a connection was accepted on.
#[derive(Clone, Copy, Debug)]
pub struct LocalAddr(pub SocketAddr);

/// A body that did not arrive within [`Limits::body_read`].
#[derive(Debug)]
pub struct BodyTimeout;

impl std::fmt::Display for BodyTimeout {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the request body did not arrive in time")
    }
}

impl std::error::Error for BodyTimeout {}

/// Whether a body read failed on [`BodyTimeout`] (anywhere in its source chain).
pub fn is_body_timeout(e: &(dyn std::error::Error + 'static)) -> bool {
    let mut cur = Some(e);
    while let Some(x) = cur {
        if x.is::<BodyTimeout>() {
            return true;
        }
        cur = x.source();
    }
    false
}

/// The incoming body with a deadline from the moment its request head was read.
struct Timed {
    inner: hyper::body::Incoming,
    deadline: Pin<Box<tokio::time::Sleep>>,
}

impl HttpBody for Timed {
    type Data = Bytes;
    type Error = Box<dyn std::error::Error + Send + Sync>;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, Self::Error>>> {
        let this = &mut *self;
        if let Poll::Ready(frame) = Pin::new(&mut this.inner).poll_frame(cx) {
            return Poll::Ready(frame.map(|r| r.map_err(Into::into)));
        }
        if this.deadline.as_mut().poll(cx).is_ready() {
            return Poll::Ready(Some(Err(Box::new(BodyTimeout))));
        }
        Poll::Pending
    }

    fn is_end_stream(&self) -> bool {
        self.inner.is_end_stream()
    }

    fn size_hint(&self) -> SizeHint {
        self.inner.size_hint()
    }
}

/// One address's open connections; the slot is given back when the connection ends.
struct Slot {
    table: Arc<Mutex<HashMap<IpAddr, usize>>>,
    ip: Option<IpAddr>,
}

impl Slot {
    fn take(
        table: &Arc<Mutex<HashMap<IpAddr, usize>>>,
        ip: IpAddr,
        limits: &Limits,
    ) -> Option<Self> {
        if limits.exempt.iter().any(|n| n.contains(ip)) {
            return Some(Self {
                table: table.clone(),
                ip: None,
            });
        }
        let mut t = table.lock().unwrap_or_else(|p| p.into_inner());
        let n = t.entry(ip).or_insert(0);
        if *n >= limits.per_address {
            return None;
        }
        *n += 1;
        Some(Self {
            table: table.clone(),
            ip: Some(ip),
        })
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        if let Some(ip) = self.ip {
            let mut t = self.table.lock().unwrap_or_else(|p| p.into_inner());
            if let Some(n) = t.get_mut(&ip) {
                *n = n.saturating_sub(1);
                if *n == 0 {
                    t.remove(&ip);
                }
            }
        }
    }
}

/// Serves `router` on `listener` under `limits` until `shutdown` resolves (then stops accepting;
/// open connections end with the process).
pub async fn run(
    listener: TcpListener,
    router: Router,
    limits: Limits,
    shutdown: impl Future<Output = ()>,
) {
    let open = Arc::new(Semaphore::new(limits.max_connections.max(1)));
    let table: Arc<Mutex<HashMap<IpAddr, usize>>> = Arc::default();
    tokio::pin!(shutdown);
    loop {
        let permit = tokio::select! {
            p = open.clone().acquire_owned() => match p {
                Ok(p) => p,
                Err(_) => return,
            },
            () = &mut shutdown => return,
        };
        let (stream, peer) = tokio::select! {
            r = listener.accept() => match r {
                Ok(c) => c,
                // EMFILE and friends: wait a moment instead of spinning.
                Err(_) => {
                    tokio::time::sleep(Duration::from_millis(50)).await;
                    continue;
                }
            },
            () = &mut shutdown => return,
        };
        let Some(slot) = Slot::take(&table, peer.ip().to_canonical(), &limits) else {
            drop(stream);
            continue;
        };
        let local = stream.local_addr().ok();
        let router = router.clone();
        let header_read = limits.header_read;
        let body_read = limits.body_read;
        tokio::spawn(async move {
            let _held = (permit, slot);
            let service =
                hyper::service::service_fn(move |req: hyper::Request<hyper::body::Incoming>| {
                    let (parts, inner) = req.into_parts();
                    let body = Timed {
                        inner,
                        deadline: Box::pin(tokio::time::sleep(body_read)),
                    };
                    let mut req = hyper::Request::from_parts(parts, axum::body::Body::new(body));
                    req.extensions_mut().insert(ConnectInfo(peer));
                    if let Some(l) = local {
                        req.extensions_mut().insert(LocalAddr(l));
                    }
                    router.clone().oneshot(req)
                });
            let _ = hyper::server::conn::http1::Builder::new()
                .timer(hyper_util::rt::TokioTimer::new())
                .header_read_timeout(header_read)
                .serve_connection(hyper_util::rt::TokioIo::new(stream), service)
                .await;
        });
    }
}
