// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-only; see LICENSE and NOTICE.
//! The punch and echo test of `nat punch` (PLAYER_HOSTED.md §2.4, §7 "for each pair, measure")
//! and the plain answerer of `nat echo`.
//!
//! A session: wait for the peer's candidates (pasted, or learnt from the peer's first
//! authenticated PUNCH), then PUNCH every candidate every 100 ms for up to `punch_for`; the first
//! authenticated ACK fixes the path. Then `echo_for` of echo requests (a size sweep, then
//! 1,372-byte bodies) at 30 per second, while answering the peer's own requests, and a short
//! linger so the peer's test can finish. Every wait is bounded.
//!
//! A session reads its socket on its own thread, blocked in `recv_from` and timestamping each
//! datagram as it lands, while the session's loop sends and waits on that thread's channel. The
//! loop itself never times out on the socket: on Windows a receive that hits its timeout leaves
//! the socket "indeterminate" (Winsock's SO_RCVTIMEO), and a loop that timed out ~30 times a
//! second lost about 5 % of what arrived (WINDOWS, same-PC pair, 2026-12-04).

use std::net::{SocketAddr, UdpSocket};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, TryRecvError};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::frame::{self, ID_LEN, Key, Kind};
use super::token::{Candidates, PathKind, sendable};
use crate::stun;

pub const PUNCH_EVERY: Duration = Duration::from_millis(100);
/// The game's largest datagram (§2.4).
pub const GAME_DATAGRAM: usize = 1372;
/// The size sweep at the start of the echo test (body bytes; 1,444 fills a 1,500-byte packet).
pub const SWEEP: [usize; 5] = [64, 576, 1200, 1372, 1444];
const SWEEP_REPEATS: usize = 3;
/// Seconds listed in the report's `lost_by_second`, at most.
const LOST_SECONDS_MAX: usize = 130;
const ECHO_EVERY: Duration = Duration::from_micros(33_333);
/// Peer-reflexive candidates learnt from PUNCH sources, at most.
const LEARNT_MAX: usize = 4;
const TARGETS_MAX: usize = 48;
/// After the own echo test: stragglers, then answering while the peer still asks.
const LINGER_MIN: Duration = Duration::from_secs(1);
const LINGER_QUIET: Duration = Duration::from_millis(1500);
const LINGER_MAX: Duration = Duration::from_secs(5);
/// Answers per second at most (`nat echo` and the session alike).
const ANSWERS_PER_SECOND: u32 = 400;
const STUN_KEEPALIVE: Duration = Duration::from_secs(10);

/// What the peer gave: a token or a typed address.
#[derive(Clone, Debug)]
pub enum Peer {
    Token(Candidates),
    Direct(SocketAddr),
}

impl Peer {
    /// A token, or an `ip:port`.
    pub fn parse(text: &str) -> Result<Peer, String> {
        let t = text.trim();
        if let Ok(a) = t.parse::<SocketAddr>() {
            return if sendable(a) {
                Ok(Peer::Direct(a))
            } else {
                Err(format!("{a} is not an address to send to"))
            };
        }
        Candidates::decode(t).map(Peer::Token).map_err(String::from)
    }

    fn targets(&self) -> Vec<(SocketAddr, PathKind)> {
        match self {
            Peer::Direct(a) => vec![(stun::plain_endpoint(*a), PathKind::Direct)],
            Peer::Token(c) => {
                let mut t = c.targets();
                t.extend(c.predicted().into_iter().map(|a| (a, PathKind::Predicted)));
                t
            }
        }
    }
}

/// Where the peer comes from.
pub enum PeerSource {
    Known(Peer),
    /// Lines typed or pasted later (each a token or an address).
    Later(Receiver<String>),
}

pub struct Config {
    pub key: Key,
    pub punch_for: Duration,
    pub echo_for: Duration,
    /// How long to wait for the peer's token.
    pub wait_for_peer: Duration,
    /// A STUN server pinged every 10 s while waiting (keeps the mapping in the token alive).
    pub keepalive: Option<SocketAddr>,
}

/// Bounded counters of one direction's echo test.
#[derive(Default)]
struct Echo {
    /// Per sequence number: when sent, the body size, whether part of the sweep, the RTT.
    sent: Vec<(Instant, usize, bool, Option<Duration>)>,
    answered_for_peer: u64,
}

impl Echo {
    fn report(&self, seconds: u64) -> Value {
        let stream: Vec<_> = self.sent.iter().filter(|s| !s.2).collect();
        let sent = stream.len() as u64;
        let received = stream.iter().filter(|s| s.3.is_some()).count() as u64;
        let mut rtts: Vec<f64> = self
            .sent
            .iter()
            .filter_map(|s| s.3)
            .map(|d| d.as_secs_f64() * 1000.0)
            .collect();
        rtts.sort_by(f64::total_cmp);
        let pct = |p: f64| -> Value {
            if rtts.is_empty() {
                return Value::Null;
            }
            let i = ((rtts.len() as f64 - 1.0) * p).round() as usize;
            json!((rtts[i] * 10.0).round() / 10.0)
        };
        let sizes: Vec<Value> = SWEEP
            .iter()
            .map(|&size| {
                let of: Vec<_> = self.sent.iter().filter(|s| s.2 && s.1 == size).collect();
                json!({"size": size, "sent": of.len(),
                       "received": of.iter().filter(|s| s.3.is_some()).count()})
            })
            .collect();
        let ok_size = |size: usize| self.sent.iter().any(|s| s.1 == size && s.3.is_some());
        let size_failed = SWEEP
            .iter()
            .filter(|s| **s <= GAME_DATAGRAM)
            .any(|s| !ok_size(*s));
        // Where the losses fall, by whole seconds since the first request: `[second, lost]`, the
        // seconds with a loss only. Losses bunched in the last second or two are the test's own
        // edges (one side ended first), spread ones are the path's.
        let first = self.sent.first().map(|s| s.0);
        let mut by_second = std::collections::BTreeMap::<u64, u64>::new();
        for s in stream.iter().filter(|s| s.3.is_none()) {
            let at = first.map_or(0, |f| s.0.saturating_duration_since(f).as_secs());
            *by_second.entry(at).or_default() += 1;
        }
        let lost_by_second: Vec<Value> = by_second
            .into_iter()
            .take(LOST_SECONDS_MAX)
            .map(|(second, lost)| json!([second, lost]))
            .collect();
        json!({
            "seconds": seconds,
            "size": GAME_DATAGRAM,
            "datagram_bytes": GAME_DATAGRAM + frame::OVERHEAD,
            "sent": sent,
            "received": received,
            "lost": sent - received,
            "loss_pct": if sent == 0 { 0.0 } else { ((sent - received) as f64 * 1000.0 / sent as f64).round() / 10.0 },
            "lost_by_second": lost_by_second,
            "rtt_ms": {"p50": pct(0.5), "p95": pct(0.95), "max": pct(1.0)},
            "sizes": sizes,
            "size_failed": size_failed,
            "largest_ok": SWEEP.iter().copied().filter(|s| ok_size(*s)).max(),
            "answered_for_peer": self.answered_for_peer,
        })
    }
}

/// A per-second answer allowance.
struct Budget {
    window: Instant,
    used: u32,
}

impl Budget {
    fn new() -> Budget {
        Budget {
            window: Instant::now(),
            used: 0,
        }
    }

    fn allow(&mut self) -> bool {
        if self.window.elapsed() >= Duration::from_secs(1) {
            *self = Budget::new();
        }
        self.used += 1;
        self.used <= ANSWERS_PER_SECOND
    }
}

fn random_id() -> [u8; ID_LEN] {
    let mut id = [0u8; ID_LEN];
    if getrandom::fill(&mut id).is_err() {
        id.copy_from_slice(&stun::random_txid()[..ID_LEN]);
    }
    id
}

/// Answers PUNCH with ACK and an echo request with its echo; `Some((kind, source))` when it
/// was an authenticated frame of another sender (the caller's bookkeeping).
fn answer(
    socket: &UdpSocket,
    dual: bool,
    key: &Key,
    own: &[u8; ID_LEN],
    data: &[u8],
    from: SocketAddr,
    budget: &mut Budget,
) -> Option<(Kind, u32, Vec<u8>)> {
    let (kind, seq, body) = frame::open(key, data)?;
    if body[..ID_LEN] == own[..] && matches!(kind, Kind::Punch | Kind::EchoReq) {
        return None; // our own frame reflected back
    }
    let reply = match kind {
        Kind::Punch => {
            let mut b = own.to_vec();
            b.extend_from_slice(body);
            Some(frame::seal(key, Kind::Ack, seq, &b))
        }
        Kind::EchoReq => Some(frame::seal(key, Kind::EchoRep, seq, body)),
        Kind::Ack | Kind::EchoRep => None,
    };
    if let Some(r) = reply
        && budget.allow()
    {
        let _ = socket.send_to(&r, stun::endpoint_for_socket(from, dual));
    }
    Some((kind, seq, body.to_vec()))
}

/// The session's outcome: the JSON fields and whether it connected.
pub struct Outcome {
    pub fields: Value,
    pub ok: bool,
    pub error: Option<(&'static str, String)>,
}

/// A datagram as the reader thread received it: when, from where, the bytes.
type Arrival = (Instant, SocketAddr, Vec<u8>);

/// How long the reader thread blocks before it looks at its stop flag (only an idle socket ever
/// waits this long, so the timeout never races a datagram during the test).
const READER_POLL: Duration = Duration::from_millis(250);
/// Datagrams queued between the reader thread and the session, at most (newest dropped past it).
const READER_QUEUE: usize = 4096;

/// Reads `socket` on its own thread until `done` is set; see the module comment.
fn reader(socket: UdpSocket, done: Arc<AtomicBool>, to: mpsc::SyncSender<Arrival>) {
    let _ = socket.set_read_timeout(Some(READER_POLL));
    let mut inbox = vec![0u8; 2048];
    while !done.load(Ordering::Relaxed) {
        match socket.recv_from(&mut inbox) {
            Ok((n, from)) => {
                if let Err(mpsc::TrySendError::Disconnected(_)) =
                    to.try_send((Instant::now(), from, inbox[..n].to_vec()))
                {
                    return;
                }
            }
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) => {}
            // a reset or another transient error: go on reading
            Err(_) => std::thread::sleep(Duration::from_millis(1)),
        }
    }
}

/// One punch-and-echo session on `socket`; see the module comment.
pub fn session(
    socket: &UdpSocket,
    dual: bool,
    cfg: &Config,
    peer: PeerSource,
    stop: &dyn Fn() -> bool,
    progress: &mut dyn FnMut(&str),
) -> Outcome {
    let clone = match socket.try_clone() {
        Ok(c) => c,
        Err(e) => {
            return Outcome {
                fields: json!({}),
                ok: false,
                error: Some(("bind", format!("cannot read the UDP socket ({e})"))),
            };
        }
    };
    let done = Arc::new(AtomicBool::new(false));
    let (tx, rx) = mpsc::sync_channel(READER_QUEUE);
    let thread = {
        let done = Arc::clone(&done);
        std::thread::Builder::new()
            .name("nat-reader".into())
            .spawn(move || reader(clone, done, tx))
    };
    let outcome = run(socket, dual, cfg, peer, stop, progress, &rx);
    done.store(true, Ordering::Relaxed);
    drop(rx);
    if let Ok(t) = thread {
        let _ = t.join();
    }
    outcome
}

fn run(
    socket: &UdpSocket,
    dual: bool,
    cfg: &Config,
    peer: PeerSource,
    stop: &dyn Fn() -> bool,
    progress: &mut dyn FnMut(&str),
    incoming: &Receiver<Arrival>,
) -> Outcome {
    let own = random_id();
    let start = Instant::now();
    let mut lines = match &peer {
        PeerSource::Later(rx) => Some(rx),
        PeerSource::Known(_) => None,
    };
    let mut peer_json = Value::Null;
    let mut targets: Vec<(SocketAddr, PathKind)> = Vec::new();
    let mut learnt = 0usize;
    let mut punch_start: Option<Instant> = None;
    let mut next_punch = Instant::now();
    let mut rounds: u32 = 0;
    let mut locked: Option<(SocketAddr, PathKind, Instant)> = None;
    let mut echo = Echo::default();
    let mut next_echo = Instant::now();
    let mut last_peer_frame: Option<Instant> = None;
    let mut budget = Budget::new();
    let mut next_keepalive = Instant::now() + STUN_KEEPALIVE;
    let mut keepalive_tx: Option<stun::TxId> = None;
    let mut keepalive_seen: Option<SocketAddr> = None;

    let add_peer = |p: &Peer, targets: &mut Vec<(SocketAddr, PathKind)>, peer_json: &mut Value| {
        for t in p.targets() {
            if targets.len() < TARGETS_MAX && !targets.iter().any(|(a, _)| *a == t.0) {
                targets.push(t);
            }
        }
        *peer_json = match p {
            Peer::Direct(_) => json!({"given": "address"}),
            Peer::Token(c) => json!({"given": "token", "nat": c.nat.label(),
                "candidates": c.targets().len(), "predicted": c.predicted().len()}),
        };
    };
    if let PeerSource::Known(p) = &peer {
        add_peer(p, &mut targets, &mut peer_json);
        punch_start = Some(Instant::now());
    }

    let fail = |step: &'static str, msg: String, fields: Value| Outcome {
        fields,
        ok: false,
        error: Some((step, msg)),
    };

    loop {
        let now = Instant::now();
        if stop() {
            return fail(
                "interrupted",
                "stopped by Ctrl+C".into(),
                json!({"peer": peer_json}),
            );
        }
        // the peer's token, when typed later
        if let Some(rx) = lines {
            match rx.try_recv() {
                Ok(line) if line.trim().is_empty() => {}
                Ok(line) => match Peer::parse(&line) {
                    Ok(p) => {
                        add_peer(&p, &mut targets, &mut peer_json);
                        punch_start.get_or_insert(now);
                        lines = None;
                        progress(if locked.is_some() {
                            "got the peer's token (already connected)"
                        } else {
                            "got the peer's token: punching"
                        });
                    }
                    Err(e) => progress(&format!("that is not a token ({e}); paste it again")),
                },
                Err(TryRecvError::Disconnected) => lines = None,
                Err(TryRecvError::Empty) => {}
            }
        }
        // deadlines
        match (punch_start, locked) {
            (None, _) if now.duration_since(start) >= cfg.wait_for_peer => {
                return fail(
                    "peer_token",
                    "no token from the peer in time".into(),
                    json!({"peer": peer_json}),
                );
            }
            (Some(p), None) if now.duration_since(p) >= cfg.punch_for => {
                return fail(
                    "punch",
                    format!(
                        "no authenticated answer from any of the peer's {} addresses in {} s",
                        targets.len(),
                        cfg.punch_for.as_secs()
                    ),
                    json!({"peer": peer_json, "punch_rounds": rounds}),
                );
            }
            (_, Some((_, _, at))) => {
                let over = at + cfg.echo_for;
                let quiet = last_peer_frame.is_none_or(|l| now.duration_since(l) >= LINGER_QUIET);
                if now >= over + LINGER_MAX || (now >= over + LINGER_MIN && quiet) {
                    break;
                }
            }
            _ => {}
        }
        // keepalive while waiting for the token
        if punch_start.is_none()
            && let Some(server) = cfg.keepalive
            && now >= next_keepalive
        {
            let tx = stun::random_txid();
            let _ = socket.send_to(
                &stun::request_binding(&tx),
                stun::endpoint_for_socket(server, dual),
            );
            keepalive_tx = Some(tx);
            next_keepalive = now + STUN_KEEPALIVE;
        }
        // punches
        if locked.is_none() && punch_start.is_some() && now >= next_punch {
            rounds += 1;
            for (i, (to, _)) in targets.iter().enumerate() {
                let mut body = own.to_vec();
                body.push(i as u8);
                let f = frame::seal(&cfg.key, Kind::Punch, rounds, &body);
                let _ = socket.send_to(&f, stun::endpoint_for_socket(*to, dual));
            }
            next_punch = now + PUNCH_EVERY;
        }
        // echo requests
        if let Some((to, _, at)) = locked
            && now < at + cfg.echo_for
            && now >= next_echo
        {
            let seq = echo.sent.len();
            let sweep = seq < SWEEP.len() * SWEEP_REPEATS;
            let size = if sweep {
                SWEEP[seq / SWEEP_REPEATS]
            } else {
                GAME_DATAGRAM
            };
            let mut body = own.to_vec();
            body.resize(size, 0x5a);
            let f = frame::seal(&cfg.key, Kind::EchoReq, seq as u32, &body);
            let _ = socket.send_to(&f, stun::endpoint_for_socket(to, dual));
            echo.sent.push((now, size, sweep, None));
            next_echo = (next_echo + ECHO_EVERY).max(now);
        }
        // wait for the next datagram or the next due time
        let mut due = now + Duration::from_millis(50);
        if locked.is_none() && punch_start.is_some() {
            due = due.min(next_punch);
        }
        if locked.is_some() {
            due = due.min(next_echo);
        }
        let wait = due
            .saturating_duration_since(Instant::now())
            .max(Duration::from_millis(1));
        let (arrived, from, data) = match incoming.recv_timeout(wait) {
            Ok(a) => a,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => {
                std::thread::sleep(wait);
                continue;
            }
        };
        let from = stun::plain_endpoint(from);
        let data = &data[..];
        if let Some(d) = stun::decode(data).filter(|d| d.msg_type == stun::BINDING_SUCCESS) {
            if keepalive_tx == Some(d.transaction)
                && let Some(m) = d.reflexive.map(stun::plain_endpoint)
            {
                if keepalive_seen.is_some_and(|s| s != m) {
                    progress(&format!(
                        "warning: your public port moved (now {}); make a new token if the test fails",
                        m.port()
                    ));
                }
                keepalive_seen = Some(m);
            }
            continue;
        }
        let Some((kind, _seq, body)) =
            answer(socket, dual, &cfg.key, &own, data, from, &mut budget)
        else {
            continue;
        };
        // when the datagram landed (the reader's stamp), so a busy loop never inflates the RTT
        let now = arrived;
        match kind {
            Kind::Punch => {
                last_peer_frame = Some(now);
                if learnt < LEARNT_MAX
                    && targets.len() < TARGETS_MAX
                    && !targets.iter().any(|(a, _)| *a == from)
                {
                    // a peer-reflexive source on a private or loopback address is the LAN
                    let kind = if crate::net::is_private_ip(from.ip())
                        || crate::net::is_loopback(from.ip())
                    {
                        PathKind::Lan
                    } else {
                        PathKind::Punched
                    };
                    targets.push((from, kind));
                    learnt += 1;
                }
                if punch_start.is_none() {
                    progress("the peer reached us first: punching back");
                    punch_start = Some(now);
                }
            }
            Kind::Ack => {
                // ACK body: the acker's id, then our PUNCH body (our id, the target index)
                if locked.is_none()
                    && body.len() == 2 * ID_LEN + 1
                    && body[ID_LEN..2 * ID_LEN] == own[..]
                {
                    let kind = targets
                        .get(usize::from(body[2 * ID_LEN]))
                        .map_or(PathKind::Punched, |t| t.1);
                    locked = Some((from, kind, now));
                    next_echo = now;
                    progress(&format!(
                        "connected ({}): echo test for {} s",
                        kind.label(),
                        cfg.echo_for.as_secs()
                    ));
                }
                last_peer_frame = Some(now);
            }
            Kind::EchoReq => {
                echo.answered_for_peer += 1;
                last_peer_frame = Some(now);
            }
            Kind::EchoRep => {
                if body[..ID_LEN] == own[..]
                    && let Ok(seq) = usize::try_from(_seq)
                    && let Some(s) = echo.sent.get_mut(seq)
                    && s.3.is_none()
                {
                    s.3 = Some(now.duration_since(s.0));
                }
            }
        }
    }

    let (to, kind, at) = locked.expect("the loop only breaks once locked");
    let connect_from = punch_start.unwrap_or(start);
    Outcome {
        fields: json!({
            "peer": peer_json,
            "path": kind.label(),
            "peer_address": to.to_string(),
            "connect_ms": at.saturating_duration_since(connect_from).as_millis() as u64,
            "punch_rounds": rounds,
            "echo": echo.report(cfg.echo_for.as_secs()),
        }),
        ok: true,
        error: None,
    }
}

/// `nat echo`'s answerer: answers authenticated PUNCH and echo frames from anyone until
/// `run_for` is over or Ctrl+C. The summary: frames answered, distinct sources (at most 64 kept).
pub fn serve_echo(
    socket: &UdpSocket,
    dual: bool,
    key: &Key,
    run_for: Duration,
    stop: &dyn Fn() -> bool,
    progress: &mut dyn FnMut(&str),
) -> Value {
    let own = random_id();
    let until = Instant::now() + run_for;
    let mut budget = Budget::new();
    let mut inbox = vec![0u8; 2048];
    let (mut punches, mut echoes) = (0u64, 0u64);
    let mut sources: Vec<SocketAddr> = Vec::new();
    while let Some(left) = until.checked_duration_since(Instant::now()) {
        if stop() {
            break;
        }
        let _ = socket.set_read_timeout(Some(
            left.clamp(Duration::from_millis(1), Duration::from_millis(250)),
        ));
        let Ok((n, from)) = socket.recv_from(&mut inbox) else {
            continue;
        };
        let from = stun::plain_endpoint(from);
        match answer(socket, dual, key, &own, &inbox[..n], from, &mut budget) {
            Some((Kind::Punch, ..)) => punches += 1,
            Some((Kind::EchoReq, ..)) => echoes += 1,
            _ => continue,
        }
        if sources.len() < 64 && !sources.contains(&from) {
            sources.push(from);
            progress(&format!("a tester reached this port from {from}"));
        }
    }
    json!({
        "punches_answered": punches,
        "echoes_answered": echoes,
        "sources": sources.iter().map(|s| s.to_string()).collect::<Vec<_>>(),
    })
}
