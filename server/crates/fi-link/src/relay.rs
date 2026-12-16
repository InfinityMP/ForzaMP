//! The server's relay. [`Relay`] holds its rules, without socket or clock; [`serve`] runs them on a
//! UDP socket.
//!
//! A player of a lobby on someone's PC tries that PC's addresses and this relay at once. The relay
//! tells the PC where the player is, so both open their routers towards each other, and keeps the
//! engine's first answer back for [`HEAD_START_MS`]: a direct connection wins when there is one.
//! Who still asks after that is carried. A player first sends a cookie back, so the relay never
//! sends traffic to an address that did not ask for it.

use crate::wire::{self, Frame, Id, Key, fiup, plain};
use std::collections::HashMap;
use std::net::{IpAddr, Ipv6Addr, SocketAddr, UdpSocket};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

/// How long after the engine's first answer a direct connection may finish before the relay's.
pub const HEAD_START_MS: u64 = 1_000;
/// A host's address lives this long after its last registration.
pub const HOST_MS: u64 = 45_000;
/// A channel lives this long after its player's last good HELLO.
const CHANNEL_MS: u64 = 45_000;
/// The host is asked to open its router for a waiting player this often.
const PUNCH_EVERY_MS: u64 = 1_000;
/// Cookies change this often; the current and the last are good.
const COOKIE_MS: u64 = 60_000;
const CHANNELS_PER_GRANT: usize = 4;
const CHANNELS_PER_HOST: usize = 64;
/// Strangers' questions looked up per second, all together and per address. Who is registered or has
/// a channel does not count, so a flood keeps newcomers waiting and ends nobody's lobby.
const LOOKUPS_PER_SEC: f64 = 2_000.0;
const LOOKUPS_PER_SOURCE: u32 = 100;
/// A channel's seat is looked up again this often.
const RECHECK_MS: u64 = 1_000;
/// A channel's traffic each way.
const BYTES_PER_SEC: f64 = 256.0 * 1024.0;

/// A live seat in a lobby on a player's PC.
#[derive(Clone)]
pub struct Grant {
    /// The registration of the PC.
    pub host: Id,
    /// The grant, lobby, host and player of its FIUP frames (their bytes 8 to 56).
    pub identity: [u8; 48],
    /// The seat's proof key.
    pub key: Key,
}

/// What the relay asks the server about. Called for registrations and HELLOs only, never for
/// traffic.
pub trait Directory: Send {
    /// The tunnel key of a registration that is still good.
    fn host(&self, id: &Id) -> Option<Key>;
    /// The live seat of a grant.
    fn grant(&self, id: &Id) -> Option<Grant>;
}

/// The address each registered host was last seen at, shared with the server.
#[derive(Clone, Default)]
pub struct Hosts(Arc<RwLock<HashMap<Id, SocketAddr>>>);

impl Hosts {
    /// The host's public address, while it is registered.
    pub fn get(&self, id: &Id) -> Option<SocketAddr> {
        self.0
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .get(id)
            .copied()
    }

    /// Sets or forgets a host's address.
    pub fn set(&self, id: Id, at: Option<SocketAddr>) {
        let mut hosts = self.0.write().unwrap_or_else(|p| p.into_inner());
        match at {
            Some(at) => hosts.insert(id, at),
            None => hosts.remove(&id),
        };
    }
}

/// A datagram to send.
pub type Out = (SocketAddr, Vec<u8>);

struct Bucket {
    left: f64,
    at: u64,
}

impl Bucket {
    fn full(rate: f64, now: u64) -> Self {
        Self {
            left: rate * 2.0,
            at: now,
        }
    }

    fn take(&mut self, n: f64, rate: f64, now: u64) -> bool {
        let gained = now.saturating_sub(self.at) as f64 / 1000.0 * rate;
        self.left = (self.left + gained).min(rate * 2.0);
        self.at = now;
        let ok = self.left >= n;
        if ok {
            self.left -= n;
        }
        ok
    }
}

struct Host {
    key: Key,
    at: SocketAddr,
    seen: u64,
}

struct Channel {
    host: Id,
    grant: Grant,
    player: SocketAddr,
    hello: u64,
    /// When the server last said that the seat is live.
    checked: u64,
    /// When the engine first answered.
    answered: Option<u64>,
    punched: u64,
    /// The engine acknowledged the player's proof: anything may pass.
    proven: bool,
    up: Bucket,
    down: Bucket,
}

/// The relay's state.
pub struct Relay<D> {
    directory: D,
    /// Makes the cookies; new at every start.
    secret: Key,
    hosts: HashMap<Id, Host>,
    by_address: HashMap<SocketAddr, Id>,
    channels: HashMap<u32, Channel>,
    by_player: HashMap<SocketAddr, u32>,
    next: u32,
    lookups: Bucket,
    /// Lookups per source since the last tick.
    asked: HashMap<IpAddr, u32>,
    shared: Hosts,
}

impl<D: Directory> Relay<D> {
    /// A relay that knows nobody yet. `secret` is random.
    pub fn new(directory: D, shared: Hosts, secret: Key) -> Self {
        Self {
            directory,
            secret,
            hosts: HashMap::new(),
            by_address: HashMap::new(),
            channels: HashMap::new(),
            by_player: HashMap::new(),
            next: 1,
            lookups: Bucket::full(LOOKUPS_PER_SEC, 0),
            asked: HashMap::new(),
            shared,
        }
    }

    fn cookie_good(&self, id: &Id, at: SocketAddr, now: u64, cookie: &Id) -> bool {
        let period = now / COOKIE_MS;
        [period, period.saturating_sub(1)]
            .iter()
            .any(|p| self.cookie(id, at, *p) == *cookie)
    }

    fn cookie(&self, host: &Id, at: SocketAddr, period: u64) -> Id {
        let mut m = host.to_vec();
        m.extend_from_slice(&wire::address_bytes(at));
        m.extend_from_slice(&period.to_be_bytes());
        wire::short_mac(&self.secret, &m)
    }

    /// One datagram from `from` at `now` (any steady milliseconds).
    pub fn receive(&mut self, data: &[u8], from: SocketAddr, now: u64, out: &mut Vec<Out>) {
        let from = plain(from);
        if let Some(id) = wire::registering(data) {
            self.register(&id, data, from, now, out);
        } else if let Some((grant, cookie)) = wire::echoed(data) {
            self.echoed(&grant, &cookie, from, now, out);
        } else if wire::is_frame(data) {
            self.host_data(data, from, now, out);
        } else if fiup::kind(data) == Some(1) {
            self.hello(data, from, now, out);
        } else if let Some(n) = self.by_player.get(&from).copied()
            && let Some(c) = self.channels.get(&n)
            && (c.proven || fiup::kind(data).is_some())
        {
            self.up(n, data, now, out);
        }
    }

    /// Whether a stranger's question may be looked up.
    fn may_ask(&mut self, from: SocketAddr, now: u64) -> bool {
        let source = match from.ip() {
            // one household or one machine has a whole /64
            IpAddr::V6(a) => IpAddr::V6(Ipv6Addr::from_bits(a.to_bits() & (!0u128 << 64))),
            v4 => v4,
        };
        if self
            .asked
            .get(&source)
            .is_some_and(|n| *n >= LOOKUPS_PER_SOURCE)
            || !self.lookups.take(1.0, LOOKUPS_PER_SEC, now)
        {
            return false;
        }
        *self.asked.entry(source).or_default() += 1;
        true
    }

    fn register(&mut self, id: &Id, data: &[u8], from: SocketAddr, now: u64, out: &mut Vec<Out>) {
        // a registered PC is known by its address; `tick` forgets it when its registration ends
        let known = self.hosts.get(id).filter(|h| h.at == from).map(|h| h.key);
        let key = match known {
            Some(k) => Some(k),
            None if self.may_ask(from, now) => self.directory.host(id),
            None => None,
        };
        let Some(key) = key else { return };
        let Some(Frame::Register { nonce, cookie, .. }) = Frame::read(data, &key) else {
            return;
        };
        if !self.cookie_good(id, from, now, &cookie) {
            let cookie = self.cookie(id, from, now / COOKIE_MS);
            out.push((from, Frame::Challenge { nonce, cookie }.bytes(&key)));
            return;
        }
        if let Some(old) = self.hosts.insert(
            *id,
            Host {
                key,
                at: from,
                seen: now,
            },
        ) && old.at != from
        {
            self.by_address.remove(&old.at);
        }
        self.by_address.insert(from, *id);
        self.shared.set(*id, Some(from));
        out.push((
            from,
            Frame::Registered {
                nonce,
                address: from,
            }
            .bytes(&key),
        ));
    }

    /// A host's DATA: to the channel's player.
    fn host_data(&mut self, data: &[u8], from: SocketAddr, now: u64, out: &mut Vec<Out>) {
        let Some((id, host)) = self
            .by_address
            .get(&from)
            .and_then(|id| Some((id, self.hosts.get(id)?)))
        else {
            return;
        };
        let Some(Frame::Data(n, datagram)) = Frame::read(data, &host.key) else {
            return;
        };
        let Some(c) = self.channels.get_mut(&n).filter(|c| c.host == *id) else {
            return;
        };
        if !c.proven {
            match fiup::kind(datagram) {
                None => return,
                Some(4) => {
                    c.proven = fiup::verify(datagram, &c.grant.identity, &c.grant.key);
                }
                Some(_) if now < *c.answered.get_or_insert(now) + HEAD_START_MS => return,
                Some(_) => {}
            }
        }
        if c.down.take(datagram.len() as f64, BYTES_PER_SEC, now) {
            out.push((c.player, datagram.to_vec()));
        }
    }

    fn hello(&mut self, data: &[u8], from: SocketAddr, now: u64, out: &mut Vec<Out>) {
        let Some(id) = fiup::grant(data) else { return };
        let known = self.by_player.get(&from).copied().filter(|n| {
            self.channels
                .get(n)
                .is_some_and(|c| fiup::verify(data, &c.grant.identity, &c.grant.key))
        });
        let Some(n) = known else {
            let Some(grant) = self.seat(&id, from, now) else {
                return;
            };
            if fiup::verify(data, &grant.identity, &grant.key) {
                let cookie = self.cookie(&id, from, now / COOKIE_MS);
                out.push((from, wire::echo(&id, &cookie).to_vec()));
            }
            return;
        };
        let Some(c) = self.channels.get_mut(&n) else {
            return;
        };
        if now >= c.checked + RECHECK_MS {
            let live = self.directory.grant(&id);
            if live.is_none_or(|g| g.identity != c.grant.identity || g.key != c.grant.key) {
                return; // the seat is over: the channel lapses
            }
            c.checked = now;
        }
        c.hello = now;
        if !c.proven {
            self.punch(n, now, out);
        }
        self.up(n, data, now, out);
    }

    /// The live seat of a grant whose host is here.
    fn seat(&mut self, id: &Id, from: SocketAddr, now: u64) -> Option<Grant> {
        if !self.may_ask(from, now) {
            return None;
        }
        let grant = self.directory.grant(id)?;
        self.hosts.contains_key(&grant.host).then_some(grant)
    }

    /// The player's address is its own: a channel.
    fn echoed(&mut self, id: &Id, cookie: &Id, from: SocketAddr, now: u64, out: &mut Vec<Out>) {
        if !self.cookie_good(id, from, now, cookie) {
            return;
        }
        let Some(grant) = self.seat(id, from, now) else {
            return;
        };
        if let Some(n) = self.by_player.get(&from).copied() {
            if self
                .channels
                .get(&n)
                .is_some_and(|c| c.grant.identity == grant.identity && c.grant.key == grant.key)
            {
                return;
            }
            // the same socket with another seat: its old channel is over
            self.close(n, out);
        }
        if let Some(n) = self.open(id, grant, from, now) {
            self.punch(n, now, out);
        }
    }

    fn open(&mut self, id: &Id, grant: Grant, player: SocketAddr, now: u64) -> Option<u32> {
        let of_host = self.channels.values().filter(|c| c.host == grant.host);
        let of_grant = of_host
            .clone()
            .filter(|c| c.grant.identity[..16] == id[..])
            .count();
        if of_grant >= CHANNELS_PER_GRANT || of_host.count() >= CHANNELS_PER_HOST {
            return None;
        }
        while self.channels.contains_key(&self.next) || self.next == 0 {
            self.next = self.next.wrapping_add(1);
        }
        let n = self.next;
        self.next = self.next.wrapping_add(1);
        self.by_player.insert(player, n);
        self.channels.insert(
            n,
            Channel {
                host: grant.host,
                grant,
                player,
                hello: now,
                checked: now,
                answered: None,
                punched: 0,
                proven: false,
                up: Bucket::full(BYTES_PER_SEC, now),
                down: Bucket::full(BYTES_PER_SEC, now),
            },
        );
        Some(n)
    }

    /// A player's datagram, to the channel's host.
    fn up(&mut self, n: u32, data: &[u8], now: u64, out: &mut Vec<Out>) {
        let Some(c) = self.channels.get_mut(&n) else {
            return;
        };
        let Some(host) = self.hosts.get(&c.host) else {
            return;
        };
        if data.len() <= wire::DATAGRAM_MAX && c.up.take(data.len() as f64, BYTES_PER_SEC, now) {
            out.push((host.at, Frame::Data(n, data).bytes(&host.key)));
        }
    }

    fn punch(&mut self, n: u32, now: u64, out: &mut Vec<Out>) {
        let Some(c) = self.channels.get_mut(&n) else {
            return;
        };
        if c.punched != 0 && now < c.punched + PUNCH_EVERY_MS {
            return;
        }
        if let Some(host) = self.hosts.get(&c.host) {
            c.punched = now.max(1);
            out.push((host.at, Frame::Punch(c.player).bytes(&host.key)));
        }
    }

    fn close(&mut self, n: u32, out: &mut Vec<Out>) {
        let Some(c) = self.channels.remove(&n) else {
            return;
        };
        self.by_player.remove(&c.player);
        if let Some(host) = self.hosts.get(&c.host) {
            out.push((host.at, Frame::Closed(n).bytes(&host.key)));
        }
    }

    /// Drops what lapsed and what the server ended; about once a second.
    pub fn tick(&mut self, now: u64, out: &mut Vec<Out>) {
        self.asked.clear();
        let gone: Vec<Id> = self
            .hosts
            .iter()
            .filter(|(id, h)| now > h.seen + HOST_MS || self.directory.host(id) != Some(h.key))
            .map(|(id, _)| *id)
            .collect();
        for id in gone {
            if let Some(h) = self.hosts.remove(&id)
                && self.by_address.get(&h.at) == Some(&id)
            {
                self.by_address.remove(&h.at);
            }
            self.shared.set(id, None);
        }
        let over: Vec<u32> = self
            .channels
            .iter()
            .filter(|(_, c)| now > c.hello + CHANNEL_MS || !self.hosts.contains_key(&c.host))
            .map(|(n, _)| *n)
            .collect();
        for n in over {
            self.close(n, out);
        }
    }

    /// How many players are carried now.
    pub fn carried(&self) -> usize {
        self.channels.values().filter(|c| c.proven).count()
    }
}

/// Runs a relay on `socket` until `stop` says so. Blocking: give it a thread of its own.
pub fn serve<D: Directory>(socket: &UdpSocket, mut relay: Relay<D>, stop: &dyn Fn() -> bool) {
    let _ = socket.set_read_timeout(Some(Duration::from_millis(250)));
    let dual = socket.local_addr().is_ok_and(|a| a.is_ipv6());
    let started = Instant::now();
    let (mut ticked, mut carried) = (0, 0);
    let mut buffer = [0u8; 2048];
    let mut out: Vec<Out> = Vec::new();
    while !stop() {
        let got = socket.recv_from(&mut buffer);
        let now = started.elapsed().as_millis() as u64 + 1;
        match got {
            Ok((n, from)) => relay.receive(&buffer[..n], from, now, &mut out),
            // a timeout, or a reset for an earlier datagram nobody took (Windows)
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
            Err(e) if e.kind() == std::io::ErrorKind::TimedOut => {}
            Err(e) if e.kind() == std::io::ErrorKind::ConnectionReset => {}
            Err(_) => std::thread::sleep(Duration::from_millis(5)),
        }
        if now >= ticked + 1000 {
            ticked = now;
            relay.tick(now, &mut out);
            if relay.carried() != carried {
                carried = relay.carried();
                tracing::info!(players = carried, "players carried by the relay");
            }
        }
        for (to, data) in out.drain(..) {
            let to = if dual { wire::mapped(to) } else { to };
            let _ = socket.send_to(&data, to);
        }
    }
}
