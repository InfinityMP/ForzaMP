//! The relay's rules with a hand-moved clock, and relay and edge together over loopback sockets.

use fi_link::edge;
use fi_link::relay::{Directory, Grant, HEAD_START_MS, HOST_MS, Hosts, Out, Relay, serve};
use fi_link::wire::{Frame, Id, Key};
use hmac::{Hmac, KeyInit, Mac};
use std::net::{SocketAddr, UdpSocket};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

const HOST: Id = [0x11; 16];
const TUNNEL: Key = [0x22; 32];
const GRANT: Id = [0x33; 16];
const SEAT: Key = [0x44; 32];

fn identity() -> [u8; 48] {
    let mut b = [0x55; 48];
    b[..16].copy_from_slice(&GRANT);
    b
}

struct One(Arc<AtomicBool>);

impl Directory for One {
    fn host(&self, id: &Id) -> Option<Key> {
        (*id == HOST && self.0.load(Ordering::Relaxed)).then_some(TUNNEL)
    }
    fn grant(&self, id: &Id) -> Option<Grant> {
        (*id == GRANT).then(|| Grant {
            host: HOST,
            identity: identity(),
            key: SEAT,
        })
    }
}

/// A FIUP frame of the seat.
fn proof(kind: u8, key: &Key) -> Vec<u8> {
    let domain = ["", "hello", "challenge", "response", "ack"][usize::from(kind)];
    let mut f = vec![0x66; if kind == 1 { 104 } else { 147 }];
    f[..8].copy_from_slice(&[b'F', b'I', b'U', b'P', 1, kind, 0, 0]);
    f[8..56].copy_from_slice(&identity());
    let at = f.len() - 32;
    let mut m = <Hmac<sha2::Sha256> as KeyInit>::new_from_slice(key).unwrap();
    m.update(format!("fi-udp-proof-v1/{domain}\n").as_bytes());
    m.update(&f[..at]);
    let tag = m.finalize().into_bytes();
    f[at..].copy_from_slice(&tag);
    f
}

fn at(s: &str) -> SocketAddr {
    s.parse().unwrap()
}

struct Bench {
    relay: Relay<One>,
    hosts: Hosts,
    good: Arc<AtomicBool>,
}

impl Bench {
    fn new() -> Self {
        let (hosts, good) = (Hosts::default(), Arc::new(AtomicBool::new(true)));
        Self {
            relay: Relay::new(One(good.clone()), hosts.clone(), [9; 32]),
            hosts,
            good,
        }
    }

    fn send(&mut self, data: &[u8], from: SocketAddr, now: u64) -> Vec<Out> {
        let mut out = Vec::new();
        self.relay.receive(data, from, now, &mut out);
        out
    }

    fn register(&mut self, from: SocketAddr, now: u64) {
        let ask = |cookie| {
            Frame::Register {
                host: HOST,
                nonce: [1; 16],
                cookie,
            }
            .bytes(&TUNNEL)
        };
        let out = self.send(&ask([0; 16]), from, now);
        let Some(Frame::Challenge { cookie, .. }) = Frame::read(&out[0].1, &TUNNEL) else {
            panic!("no challenge")
        };
        assert!(out[0].1.len() <= ask([0; 16]).len(), "amplifies");
        let out = self.send(&ask(cookie), from, now);
        assert_eq!(
            Frame::read(&out[0].1, &TUNNEL),
            Some(Frame::Registered {
                nonce: [1; 16],
                address: from
            })
        );
        assert_eq!(self.hosts.get(&HOST), Some(from));
    }
}

const PC: &str = "198.51.100.1:5000";
const PLAYER: &str = "203.0.113.2:6000";

#[test]
fn a_cookie_is_good_for_its_own_address_only() {
    let mut b = Bench::new();
    let ask = |cookie| {
        Frame::Register {
            host: HOST,
            nonce: [1; 16],
            cookie,
        }
        .bytes(&TUNNEL)
    };
    let out = b.send(&ask([0; 16]), at(PC), 10);
    let Some(Frame::Challenge { cookie, .. }) = Frame::read(&out[0].1, &TUNNEL) else {
        panic!("no challenge")
    };
    b.send(&ask(cookie), at("198.51.100.1:5001"), 11);
    assert_eq!(b.hosts.get(&HOST), None);
    // and not for ever
    b.send(&ask(cookie), at(PC), 10 + 3 * 60_000);
    assert_eq!(b.hosts.get(&HOST), None);
}

impl Bench {
    /// The player's HELLO, its cookie sent back, and the PUNCH that follows.
    fn join(&mut self, player: SocketAddr, now: u64) {
        let hello = proof(1, &SEAT);
        let out = self.send(&hello, player, now);
        assert_eq!((out.len(), out[0].0), (1, player));
        assert!(out[0].1.len() < hello.len(), "amplifies");
        let stranger = self.send(&out[0].1, at("192.0.2.7:1"), now);
        assert!(stranger.is_empty(), "another address's cookie");
        let out = self.send(&out[0].1, player, now);
        assert_eq!((out.len(), out[0].0), (1, at(PC)));
        assert_eq!(Frame::read(&out[0].1, &TUNNEL), Some(Frame::Punch(player)));
    }

    /// Joins and lets the engine's ack through; the channel.
    fn prove(&mut self, player: SocketAddr, now: u64) -> u32 {
        self.join(player, now);
        let out = self.send(&proof(1, &SEAT), player, now);
        let Some(Frame::Data(n, _)) = Frame::read(&out[0].1, &TUNNEL) else {
            panic!("not carried")
        };
        let ack = Frame::Data(n, &proof(4, &SEAT)).bytes(&TUNNEL);
        assert_eq!(self.send(&ack, at(PC), now)[0].0, player);
        n
    }
}

#[test]
fn a_player_is_introduced_first_and_carried_after() {
    let mut b = Bench::new();
    let (pc, player) = (at(PC), at(PLAYER));
    let hello = proof(1, &SEAT);
    assert!(b.send(&hello, player, 5).is_empty(), "no host yet");
    b.register(pc, 10);
    assert!(b.send(&proof(1, &[0; 32]), player, 20).is_empty());
    b.join(player, 100);

    let out = b.send(&hello, player, 200);
    assert_eq!(out.len(), 1, "one punch a second");
    let Some(Frame::Data(n, d)) = Frame::read(&out[0].1, &TUNNEL) else {
        panic!("not carried")
    };
    assert_eq!(d, &hello[..]);

    // the engine's answer waits for a direct connection
    let down = |d: &[u8]| Frame::Data(n, d).bytes(&TUNNEL);
    let challenge = down(&proof(2, &SEAT));
    assert!(b.send(&challenge, pc, 5_000).is_empty());
    assert!(b.send(&challenge, pc, 5_000 + HEAD_START_MS - 1).is_empty());
    let late = 5_000 + HEAD_START_MS;
    assert_eq!(b.send(&challenge, pc, late)[0].0, player);

    // only proofs pass before the engine's ack
    assert!(b.send(b"game", player, late).is_empty());
    assert!(b.send(&down(b"game"), pc, late).is_empty());
    b.send(&down(&proof(4, &[0; 32])), pc, late);
    assert!(b.send(b"game", player, late).is_empty(), "a false ack");
    assert_eq!(b.send(&down(&proof(4, &SEAT)), pc, late)[0].0, player);
    assert_eq!(b.send(b"game", player, late).len(), 1);
    assert_eq!(b.send(&down(b"game"), pc, late)[0].1, b"game");
    assert_eq!(b.relay.carried(), 1);

    // nobody else speaks for the host, and no one borrows the player's channel
    assert!(b.send(&down(b"game"), at("192.0.2.7:1"), late).is_empty());
    assert!(b.send(b"game", at("192.0.2.7:1"), late).is_empty());
}

#[test]
fn a_channel_has_a_rate() {
    let mut b = Bench::new();
    let player = at(PLAYER);
    b.register(at(PC), 10);
    b.prove(player, 100);
    let sent = (0..1000)
        .filter(|_| !b.send(&[0; 1200], player, 100).is_empty())
        .count();
    assert!((400..=440).contains(&sent), "{sent}");
}

#[test]
fn what_lapses_or_ends_is_forgotten() {
    let mut b = Bench::new();
    let (pc, player) = (at(PC), at(PLAYER));
    let hello = proof(1, &SEAT);
    b.register(pc, 10);
    b.send(&hello, player, 100);
    let mut out = Vec::new();
    b.relay.tick(100 + HOST_MS - 100, &mut out);
    assert_eq!(b.hosts.get(&HOST), Some(pc));
    b.relay.tick(11 + HOST_MS, &mut out);
    assert_eq!(b.hosts.get(&HOST), None);
    assert!(b.send(&hello, player, 12 + HOST_MS).is_empty());

    b.register(pc, 100_000);
    b.good.store(false, Ordering::Relaxed);
    b.relay.tick(100_001, &mut out);
    assert_eq!(b.hosts.get(&HOST), None, "the server ended it");
}

/// An engine's part: answers a HELLO with an ACK and echoes the rest, with the address it saw.
fn engine(stop: Arc<AtomicBool>) -> (SocketAddr, std::thread::JoinHandle<()>) {
    let s = UdpSocket::bind("127.0.0.1:0").unwrap();
    s.set_read_timeout(Some(Duration::from_millis(50))).unwrap();
    let at = s.local_addr().unwrap();
    let t = std::thread::spawn(move || {
        let mut b = [0; 2048];
        while !stop.load(Ordering::Relaxed) {
            let Ok((n, from)) = s.recv_from(&mut b) else {
                continue;
            };
            let answer = if b.starts_with(b"FIUP") {
                proof(if b[5] == 1 { 2 } else { 4 }, &SEAT)
            } else {
                let mut v = from.port().to_be_bytes().to_vec();
                v.extend_from_slice(&b[..n]);
                v
            };
            let _ = s.send_to(&answer, from);
        }
    });
    (at, t)
}

/// A player's proof: greets `to`, sends cookies back, answers the challenge; until the ack.
fn prove(s: &UdpSocket, to: SocketAddr) -> Duration {
    let started = Instant::now();
    s.set_read_timeout(Some(Duration::from_millis(200)))
        .unwrap();
    let mut b = [0; 2048];
    while started.elapsed() < Duration::from_secs(10) {
        s.send_to(&proof(1, &SEAT), to).unwrap();
        while let Ok((n, _)) = s.recv_from(&mut b) {
            if b.starts_with(b"FLNK") {
                s.send_to(&b[..n], to).unwrap();
            } else if b.starts_with(b"FIUP") && b[5] == 2 {
                s.send_to(&proof(3, &SEAT), to).unwrap();
            } else if b.starts_with(b"FIUP") && b[5] == 4 {
                return started.elapsed();
            }
        }
    }
    panic!("no proof at {to}");
}

/// Asks `to` until it answers; the answer and how long it took.
fn until(s: &UdpSocket, data: &[u8], to: SocketAddr, want: fn(&[u8]) -> bool) -> Duration {
    let started = Instant::now();
    s.set_read_timeout(Some(Duration::from_millis(100)))
        .unwrap();
    let mut b = [0; 2048];
    while started.elapsed() < Duration::from_secs(10) {
        s.send_to(data, to).unwrap();
        let asked = Instant::now();
        while asked.elapsed() < Duration::from_millis(200) {
            if let Ok((n, _)) = s.recv_from(&mut b)
                && want(&b[..n])
            {
                return started.elapsed();
            }
        }
    }
    panic!("no answer from {to}");
}

#[tokio::test(flavor = "multi_thread")]
async fn players_reach_an_engine_directly_and_through_the_relay() {
    let stop = Arc::new(AtomicBool::new(false));
    let (engine_at, engine) = engine(stop.clone());
    let relay_socket = UdpSocket::bind("127.0.0.1:0").unwrap();
    let relay_at = relay_socket.local_addr().unwrap();
    let hosts = Hosts::default();
    let relay = Relay::new(One(Arc::new(AtomicBool::new(true))), hosts.clone(), [9; 32]);
    let ends = stop.clone();
    let relay = std::thread::spawn(move || {
        serve(&relay_socket, relay, &|| ends.load(Ordering::Relaxed));
    });
    let public = edge::bind(0).unwrap();
    let port = public.local_addr().unwrap().port();
    let (tx, mut rx) = tokio::sync::watch::channel(None);
    let edge = tokio::spawn(edge::run(
        public,
        edge::Config {
            relay: relay_at,
            host: HOST,
            key: TUNNEL,
            engine: engine_at,
        },
        tx,
    ));
    let seen = tokio::time::timeout(Duration::from_secs(5), rx.wait_for(Option::is_some))
        .await
        .expect("registered in time")
        .unwrap()
        .unwrap();
    assert_eq!(seen, SocketAddr::from(([127, 0, 0, 1], port)));
    assert_eq!(hosts.get(&HOST), Some(seen));

    let players = tokio::task::spawn_blocking(move || {
        let echo: fn(&[u8]) -> bool = |d| d.ends_with(b"game");
        let direct = UdpSocket::bind("127.0.0.1:0").unwrap();
        assert!(prove(&direct, seen) < Duration::from_secs(1));
        until(&direct, b"game", seen, echo);
        let carried = UdpSocket::bind("127.0.0.1:0").unwrap();
        let took = prove(&carried, relay_at);
        assert!(
            took >= Duration::from_millis(HEAD_START_MS - 100),
            "{took:?}"
        );
        until(&carried, b"game", relay_at, echo);
    });
    players.await.unwrap();
    edge.abort();
    stop.store(true, Ordering::Relaxed);
    engine.join().unwrap();
    relay.join().unwrap();
}

#[test]
fn a_flood_of_strangers_ends_nobodys_lobby() {
    let mut b = Bench::new();
    let (pc, player) = (at(PC), at(PLAYER));
    b.register(pc, 1_000);
    b.prove(player, 1_000);
    let junk = Frame::Register {
        host: [0x77; 16],
        nonce: [1; 16],
        cookie: [0; 16],
    }
    .bytes(&TUNNEL);
    for second in 2..62u64 {
        for n in 0..6_000u32 {
            let from = SocketAddr::from((std::net::Ipv4Addr::from(0x0b00_0000 + n), 9));
            b.send(&junk, from, second * 1_000);
        }
        let now = second * 1_000 + 1;
        assert_eq!(b.send(&proof(1, &SEAT), player, now).last().unwrap().0, pc);
        b.register(pc, now);
        let mut out = Vec::new();
        b.relay.tick(now, &mut out);
        assert!(out.is_empty());
    }
    assert_eq!(b.relay.carried(), 1);
    assert_eq!(b.hosts.get(&HOST), Some(pc));
}
