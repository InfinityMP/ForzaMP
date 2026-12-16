//! The hosting PC's edge: one public UDP socket in front of an engine that listens on loopback.
//!
//! Each remote, a player's address or a channel of the relay, gets a loopback socket of its own
//! towards the engine, so the engine tells the players apart by address as it always does. The
//! engine checks the proofs; the edge only passes nothing else until the engine took one.

use crate::wire::{self, Frame, Id, Key, fiup, mapped, plain};
use std::collections::HashMap;
use std::io;
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;
use tokio::net::UdpSocket;
use tokio::sync::watch;
use tokio::time::Instant;

const REMOTES_MAX: usize = 64;
const IDLE_MS: u64 = 60_000;
/// A remote whose proof the engine has not taken goes after this.
const UNPROVEN_MS: u64 = 15_000;
/// One the engine never answered goes after this: anyone can send what looks like a HELLO.
const UNANSWERED_MS: u64 = 5_000;
/// Sooner than an engine drops a silent player, so a changed address is known in time.
const REGISTER_EVERY_MS: u64 = 5_000;
const REGISTER_RETRY_MS: u64 = 1_000;
/// Without an answer for this long the relay counts as lost.
const RELAY_LOST_MS: u64 = 45_000;
const PUNCHES_MAX: usize = 32;
const PUNCH_FOR_MS: u64 = 3_000;
const STEP: Duration = Duration::from_millis(200);

/// What an edge needs to know.
#[derive(Clone)]
pub struct Config {
    /// The server's relay.
    pub relay: SocketAddr,
    /// This PC's registration.
    pub host: Id,
    /// Its tunnel key.
    pub key: Key,
    /// The engine's loopback address.
    pub engine: SocketAddr,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Remote {
    Direct(SocketAddr),
    Channel(u32),
}

struct Link {
    engine: Arc<UdpSocket>,
    answered: Arc<AtomicBool>,
    proven: Arc<AtomicBool>,
    /// Last traffic, either way.
    active: Arc<AtomicU64>,
    opened: u64,
    back: tokio::task::JoinHandle<()>,
}

impl Drop for Link {
    fn drop(&mut self) {
        self.back.abort();
    }
}

/// The public socket: IPv4 and IPv6 on `port` (0: any), IPv4 alone where there is no IPv6.
pub fn bind(port: u16) -> io::Result<UdpSocket> {
    use socket2::{Domain, Protocol, Socket, Type};
    let dual = || -> io::Result<Socket> {
        let s = Socket::new(Domain::IPV6, Type::DGRAM, Some(Protocol::UDP))?;
        s.set_only_v6(false)?;
        s.bind(&SocketAddr::from((Ipv6Addr::UNSPECIFIED, port)).into())?;
        Ok(s)
    };
    let socket = match dual() {
        Ok(s) => s,
        Err(_) => {
            let s = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
            s.bind(&SocketAddr::from((Ipv4Addr::UNSPECIFIED, port)).into())?;
            s
        }
    };
    socket.set_nonblocking(true)?;
    UdpSocket::from_std(socket.into())
}

fn random<const N: usize>() -> [u8; N] {
    let mut b = [0; N];
    // a nonce only pairs an answer with its question; the tag is what is trusted
    let _ = getrandom::fill(&mut b);
    b
}

struct Edge {
    socket: Arc<UdpSocket>,
    dual: bool,
    config: Config,
    links: HashMap<Remote, Link>,
    punches: HashMap<SocketAddr, u64>,
    nonce: Id,
    cookie: Id,
    asked: u64,
    answered: Option<u64>,
    started: Instant,
    address: watch::Sender<Option<SocketAddr>>,
}

/// Runs the edge until its future is dropped. `address` is this PC's public address as the relay
/// sees it, `None` while the relay does not answer.
pub async fn run(socket: UdpSocket, config: Config, address: watch::Sender<Option<SocketAddr>>) {
    let dual = socket.local_addr().is_ok_and(|a| a.is_ipv6());
    let mut edge = Edge {
        socket: Arc::new(socket),
        dual,
        config: Config {
            relay: plain(config.relay),
            ..config
        },
        links: HashMap::new(),
        punches: HashMap::new(),
        nonce: [0; 16],
        cookie: [0; 16],
        asked: 0,
        answered: None,
        started: Instant::now(),
        address,
    };
    let mut step = tokio::time::interval(STEP);
    step.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut buffer = [0u8; 2048];
    loop {
        tokio::select! {
            _ = step.tick() => edge.step().await,
            got = edge.socket.recv_from(&mut buffer) => match got {
                Ok((n, from)) => edge.receive(&buffer[..n], plain(from)).await,
                // Windows: an earlier datagram found nobody
                Err(e) if e.kind() == io::ErrorKind::ConnectionReset => {}
                Err(_) => tokio::time::sleep(Duration::from_millis(5)).await,
            },
        }
    }
}

impl Edge {
    fn now(&self) -> u64 {
        self.started.elapsed().as_millis() as u64 + 1
    }

    async fn send(&self, data: &[u8], to: SocketAddr) {
        let to = if self.dual { mapped(to) } else { to };
        let _ = self.socket.send_to(data, to).await;
    }

    async fn register(&mut self) {
        self.nonce = random();
        self.asked = self.now();
        let frame = Frame::Register {
            host: self.config.host,
            nonce: self.nonce,
            cookie: self.cookie,
        };
        self.send(&frame.bytes(&self.config.key), self.config.relay)
            .await;
    }

    async fn step(&mut self) {
        let now = self.now();
        if self.answered.is_some_and(|at| now > at + RELAY_LOST_MS) {
            self.answered = None;
            self.address.send_replace(None);
        }
        // the answer to the last question, or a new question after a second without one
        let heard = self.answered.is_some_and(|at| at >= self.asked);
        let wait = if heard {
            REGISTER_EVERY_MS
        } else {
            REGISTER_RETRY_MS
        };
        if self.asked == 0 || now >= self.asked + wait {
            self.register().await;
        }
        self.punches.retain(|_, until| *until > now);
        let targets: Vec<SocketAddr> = self.punches.keys().copied().collect();
        for at in targets {
            self.send(&fiup::punch(&random()), at).await;
        }
        self.links.retain(|_, l| {
            let idle = now.saturating_sub(l.active.load(Ordering::Relaxed));
            !l.back.is_finished()
                && idle < IDLE_MS
                && (l.proven.load(Ordering::Relaxed) || now < l.opened + UNPROVEN_MS)
                && (l.answered.load(Ordering::Relaxed) || now < l.opened + UNANSWERED_MS)
        });
    }

    async fn receive(&mut self, data: &[u8], from: SocketAddr) {
        if from != self.config.relay {
            if !wire::is_frame(data) {
                self.pass(Remote::Direct(from), data).await;
            }
            return;
        }
        let key = self.config.key;
        match Frame::read(data, &key) {
            Some(Frame::Challenge { nonce, cookie }) if nonce == self.nonce => {
                if self.cookie != cookie {
                    self.cookie = cookie;
                    self.register().await;
                }
            }
            Some(Frame::Registered { nonce, address }) if nonce == self.nonce => {
                self.answered = Some(self.now());
                self.address.send_if_modified(|a| {
                    let changed = *a != Some(address);
                    *a = Some(address);
                    changed
                });
            }
            Some(Frame::Punch(at)) => {
                if self.punches.len() < PUNCHES_MAX || self.punches.contains_key(&at) {
                    self.punches.insert(at, self.now() + PUNCH_FOR_MS);
                    self.send(&fiup::punch(&random()), at).await;
                }
            }
            Some(Frame::Data(channel, datagram)) => {
                self.pass(Remote::Channel(channel), datagram).await;
            }
            Some(Frame::Closed(channel)) => {
                self.links.remove(&Remote::Channel(channel));
            }
            _ => {}
        }
    }

    /// A remote's datagram, to the engine.
    async fn pass(&mut self, remote: Remote, data: &[u8]) {
        let kind = fiup::kind(data);
        if !self.links.contains_key(&remote) {
            if kind != Some(1) {
                return;
            }
            if let Err(e) = self.open(remote).await {
                tracing::warn!(error = %e, "no loopback socket for a player");
                return;
            }
        }
        let now = self.now();
        let Some(link) = self.links.get(&remote) else {
            return;
        };
        if kind.is_some() || link.proven.load(Ordering::Relaxed) {
            link.active.store(now, Ordering::Relaxed);
            let _ = link.engine.send(data).await;
        }
    }

    async fn open(&mut self, remote: Remote) -> io::Result<()> {
        if self.links.len() >= REMOTES_MAX {
            // proven players keep their place; who the engine never answered gives way first
            let oldest = self
                .links
                .iter()
                .filter(|(_, l)| !l.proven.load(Ordering::Relaxed))
                .min_by_key(|(_, l)| (l.answered.load(Ordering::Relaxed), l.opened))
                .map(|(r, _)| *r);
            match oldest {
                Some(r) => self.links.remove(&r),
                None => return Ok(()),
            };
        }
        let engine = Arc::new(UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await?);
        engine.connect(self.config.engine).await?;
        let now = self.now();
        let (answered, proven, active) = (
            Arc::new(AtomicBool::new(false)),
            Arc::new(AtomicBool::new(false)),
            Arc::new(AtomicU64::new(now)),
        );
        let back = Back {
            engine: engine.clone(),
            socket: self.socket.clone(),
            to: match remote {
                Remote::Direct(at) if self.dual => mapped(at),
                Remote::Direct(at) => at,
                Remote::Channel(_) if self.dual => mapped(self.config.relay),
                Remote::Channel(_) => self.config.relay,
            },
            channel: match remote {
                Remote::Channel(n) => Some(n),
                Remote::Direct(_) => None,
            },
            key: self.config.key,
            answered: answered.clone(),
            proven: proven.clone(),
            active: active.clone(),
            started: self.started,
        };
        self.links.insert(
            remote,
            Link {
                engine,
                answered,
                proven,
                active,
                opened: now,
                back: tokio::spawn(back.run()),
            },
        );
        Ok(())
    }
}

/// The way back of one remote: the engine's datagrams to the player.
struct Back {
    engine: Arc<UdpSocket>,
    socket: Arc<UdpSocket>,
    to: SocketAddr,
    channel: Option<u32>,
    key: Key,
    answered: Arc<AtomicBool>,
    proven: Arc<AtomicBool>,
    active: Arc<AtomicU64>,
    started: Instant,
}

impl Back {
    async fn run(self) {
        let mut buffer = [0u8; 2048];
        loop {
            let n = match self.engine.recv(&mut buffer).await {
                Ok(n) => n,
                // the engine is restarting
                Err(_) => {
                    tokio::time::sleep(Duration::from_millis(50)).await;
                    continue;
                }
            };
            let data = &buffer[..n];
            self.answered.store(true, Ordering::Relaxed);
            match fiup::kind(data) {
                Some(4) => self.proven.store(true, Ordering::Relaxed),
                Some(_) => {}
                None if !self.proven.load(Ordering::Relaxed) => continue,
                None => {}
            }
            let now = self.started.elapsed().as_millis() as u64 + 1;
            self.active.store(now, Ordering::Relaxed);
            let _ = match self.channel {
                None => self.socket.send_to(data, self.to).await,
                Some(c) if n <= wire::DATAGRAM_MAX => {
                    let frame = Frame::Data(c, data).bytes(&self.key);
                    self.socket.send_to(&frame, self.to).await
                }
                Some(_) => continue,
            };
        }
    }
}
