// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-only; see LICENSE and NOTICE.
//! What both commands gather before anything else: the socket, the host's own addresses, the
//! STUN answers (through `crate::nat::NatProbe`, so the NAT kind is the engine's own reading)
//! and, on request, a UPnP mapping held for the test and removed again.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, ToSocketAddrs, UdpSocket};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::nat::{MappingKind, NatProbe, ProbeConfig};
use crate::{stun, upnp};

use super::token::MAX_STEP;

/// Names looked up at most.
pub const MAX_SERVERS: usize = 8;

/// The test socket: dual-stack `[::]:port` when the system allows, IPv4 otherwise (the engine's
/// own bind, `crate::net::bind_world`).
pub fn bind(port: u16) -> Result<(UdpSocket, bool), String> {
    let b = crate::net::bind_world(port)
        .map_err(|f| format!("cannot open UDP port {port} ({})", f.reason()))?;
    crate::net::quiet_connreset(&b.socket);
    Ok((b.socket, b.dual))
}

/// The address the system would send from towards `probe` (no datagram leaves: `connect` on UDP
/// only picks a route).
fn route_source(probe: SocketAddr) -> Option<IpAddr> {
    let any: SocketAddr = if probe.is_ipv4() {
        (Ipv4Addr::UNSPECIFIED, 0).into()
    } else {
        (Ipv6Addr::UNSPECIFIED, 0).into()
    };
    let s = UdpSocket::bind(any).ok()?;
    s.connect(probe).ok()?;
    let ip = s.local_addr().ok()?.ip();
    (!ip.is_unspecified()).then_some(ip)
}

/// The host's IPv4 address on its default route (its LAN address behind a router).
pub fn lan_v4() -> Option<Ipv4Addr> {
    match route_source(SocketAddr::from(([192, 0, 2, 1], 9)))? {
        IpAddr::V4(v4) if !v4.is_loopback() => Some(v4),
        _ => None,
    }
}

/// A global unicast IPv6 address (2000::/3) on the default route.
pub fn global_v6() -> Option<Ipv6Addr> {
    let probe: SocketAddr = "[2001:db8::1]:9".parse().ok()?;
    match route_source(probe)? {
        IpAddr::V6(v6) if is_global_v6(v6) => Some(v6),
        _ => None,
    }
}

pub fn is_global_v6(v6: Ipv6Addr) -> bool {
    v6.to_ipv4_mapped().is_none() && v6.segments()[0] & 0xe000 == 0x2000
}

/// The first IPv4 and first IPv6 address of every `host:port`, looked up on a thread and given
/// up after `wait`; a name that does not resolve in time gets no address.
pub fn resolve(names: &[String], wait: Duration) -> Vec<(String, Vec<SocketAddr>)> {
    let names: Vec<String> = names.iter().take(MAX_SERVERS).cloned().collect();
    let (tx, rx) = mpsc::channel();
    for (i, name) in names.iter().enumerate() {
        let tx = tx.clone();
        let name = name.clone();
        let _ = std::thread::Builder::new()
            .name("fi-nat-dns".into())
            .spawn(move || {
                let found: Vec<SocketAddr> = name
                    .as_str()
                    .to_socket_addrs()
                    .map(|a| a.filter(|a| a.port() != 0).collect())
                    .unwrap_or_default();
                let v4 = found.iter().find(|a| a.is_ipv4()).copied();
                let v6 = found.iter().find(|a| a.is_ipv6()).copied();
                let _ = tx.send((i, v4.into_iter().chain(v6).collect::<Vec<_>>()));
            });
    }
    drop(tx);
    let mut out: Vec<(String, Vec<SocketAddr>)> =
        names.into_iter().map(|n| (n, Vec::new())).collect();
    let until = Instant::now() + wait;
    while let Some(left) = until.checked_duration_since(Instant::now()) {
        match rx.recv_timeout(left) {
            Ok((i, found)) => out[i].1 = found,
            Err(_) => break,
        }
    }
    out
}

/// One STUN server's address and what it answered.
#[derive(Clone, Debug)]
pub struct Answer {
    pub server: String,
    pub address: SocketAddr,
    pub mapped: Option<SocketAddr>,
    pub rtt_ms: Option<u64>,
}

/// The STUN round's outcome.
#[derive(Clone, Debug, Default)]
pub struct Stun {
    /// Names that resolved to nothing.
    pub unresolved: Vec<String>,
    pub answers: Vec<Answer>,
    pub kind: MappingKind,
    /// A symmetric NAT's port step between the first two IPv4 servers (in the order asked).
    pub step: Option<i32>,
}

impl Stun {
    /// Distinct IPv4 mapped addresses in the order the servers were asked.
    pub fn mapped_v4(&self) -> Vec<SocketAddr> {
        let mut out: Vec<SocketAddr> = Vec::new();
        for m in self
            .answers
            .iter()
            .filter_map(|a| a.mapped)
            .filter(SocketAddr::is_ipv4)
        {
            if !out.contains(&m) {
                out.push(m);
            }
        }
        out
    }

    pub fn mapped_v6(&self) -> Option<SocketAddr> {
        self.answers
            .iter()
            .filter_map(|a| a.mapped)
            .find(SocketAddr::is_ipv6)
    }

    /// The first IPv4 server that answered (the keepalive and idle-check target).
    pub fn first_v4_server(&self) -> Option<SocketAddr> {
        self.answers
            .iter()
            .find(|a| a.address.is_ipv4() && a.mapped.is_some())
            .map(|a| a.address)
    }

    pub fn to_json(&self) -> Value {
        let mut list: Vec<Value> = self
            .answers
            .iter()
            .map(|a| match a.mapped {
                Some(m) => json!({"server": a.server, "address": a.address.to_string(),
                                  "mapped": m.to_string(), "rtt_ms": a.rtt_ms}),
                None => json!({"server": a.server, "address": a.address.to_string(),
                               "error": "no_answer"}),
            })
            .collect();
        list.extend(
            self.unresolved
                .iter()
                .map(|n| json!({"server": n, "error": "dns"})),
        );
        Value::Array(list)
    }
}

/// Asks every resolved server from `socket` (the engine's `NatProbe` sends a round every second
/// until each server answered or `wait` is over) and reads the NAT kind.
pub fn stun_round(
    socket: &UdpSocket,
    dual: bool,
    servers: &[(String, Vec<SocketAddr>)],
    wait: Duration,
    stop: &dyn Fn() -> bool,
) -> Stun {
    let mut out = Stun::default();
    let mut targets: Vec<(String, SocketAddr)> = Vec::new();
    for (name, addrs) in servers {
        if addrs.is_empty() {
            out.unresolved.push(name.clone());
        }
        for a in addrs {
            let a = stun::plain_endpoint(*a);
            if (a.is_ipv4() || dual) && !targets.iter().any(|(_, t)| *t == a) {
                targets.push((name.clone(), a));
            }
        }
    }
    out.answers = targets
        .iter()
        .map(|(n, a)| Answer {
            server: n.clone(),
            address: *a,
            mapped: None,
            rtt_ms: None,
        })
        .collect();
    if targets.is_empty() {
        return out;
    }
    let start = Instant::now();
    let ms = |t: Instant| t.duration_since(start).as_millis() as u64;
    let mut config = ProbeConfig::for_port(socket.local_addr().map_or(0, |a| a.port()));
    config.round_ms = 1_000;
    config.keepalive_ms = 0;
    let mut probe = NatProbe::start(config, dual, 0);
    probe.use_servers(&targets.iter().map(|(_, a)| *a).collect::<Vec<_>>());
    // what was asked: transaction id, server index, when
    let mut asked: Vec<(stun::TxId, usize, Instant)> = Vec::new();
    let mut inbox = [0u8; 1500];
    let until = start + wait;
    loop {
        let now = Instant::now();
        if now >= until || stop() || out.answers.iter().all(|a| a.mapped.is_some()) {
            break;
        }
        probe.service(ms(now), &mut |to, bytes| {
            if bytes.len() >= stun::HEADER_LEN
                && let Some(i) = targets.iter().position(|(_, a)| *a == to)
            {
                let mut tx: stun::TxId = [0; 12];
                tx.copy_from_slice(&bytes[8..20]);
                if asked.len() < 256 {
                    asked.push((tx, i, Instant::now()));
                }
            }
            let _ = socket.send_to(&bytes, stun::endpoint_for_socket(to, dual));
        });
        let left = until.saturating_duration_since(Instant::now());
        let _ = socket.set_read_timeout(Some(
            left.clamp(Duration::from_millis(1), Duration::from_millis(50)),
        ));
        let Ok((n, from)) = socket.recv_from(&mut inbox) else {
            continue;
        };
        let from = stun::plain_endpoint(from);
        let data = &inbox[..n];
        if let Some(d) = stun::decode(data).filter(|d| d.msg_type == stun::BINDING_SUCCESS)
            && let Some(&(_, i, at)) = asked
                .iter()
                .find(|(tx, i, _)| *tx == d.transaction && targets[*i].1 == from)
            && let Some(m) = d
                .reflexive
                .map(stun::plain_endpoint)
                .filter(|m| m.port() != 0)
            && out.answers[i].mapped.is_none()
        {
            out.answers[i].mapped = Some(m);
            out.answers[i].rtt_ms = Some(at.elapsed().as_millis() as u64);
        }
        probe.handle_datagram(data, from, ms(Instant::now()), &mut |_, _| {});
    }
    out.kind = probe.mapping_kind();
    if out.kind == MappingKind::Symmetric {
        let v4: Vec<SocketAddr> = out
            .answers
            .iter()
            .filter_map(|a| a.mapped)
            .filter(SocketAddr::is_ipv4)
            .collect();
        if let [a, b, ..] = v4[..]
            && a.ip() == b.ip()
        {
            let step = i32::from(b.port()) - i32::from(a.port());
            out.step = (step != 0 && step.abs() <= MAX_STEP).then_some(step);
        }
    }
    out
}

/// One Binding request to `server` from `socket`, sent up to three times a second apart; the
/// mapped address it answers.
pub fn ask_once(
    socket: &UdpSocket,
    dual: bool,
    server: SocketAddr,
    stop: &dyn Fn() -> bool,
) -> Option<SocketAddr> {
    let mut inbox = [0u8; 1500];
    for _ in 0..3 {
        let tx = stun::random_txid();
        let _ = socket.send_to(
            &stun::request_binding(&tx),
            stun::endpoint_for_socket(server, dual),
        );
        let until = Instant::now() + Duration::from_secs(1);
        while let Some(left) = until.checked_duration_since(Instant::now()) {
            if stop() {
                return None;
            }
            let _ = socket.set_read_timeout(Some(left.max(Duration::from_millis(1))));
            let Ok((n, from)) = socket.recv_from(&mut inbox) else {
                continue;
            };
            if stun::plain_endpoint(from) != server {
                continue;
            }
            if let Some(d) = stun::decode(&inbox[..n])
                && d.msg_type == stun::BINDING_SUCCESS
                && d.transaction == tx
            {
                return d.reflexive.map(stun::plain_endpoint);
            }
        }
    }
    None
}

/// A UPnP mapping held for the test; removed on drop (also on an early return or Ctrl+C).
pub struct Mapping {
    gateway: upnp::Igd,
    pub external: SocketAddr,
    removed: bool,
}

impl Mapping {
    /// Removes it now; whether the router said yes.
    pub fn remove(mut self) -> bool {
        self.removed = true;
        upnp::unmap_port(&self.gateway, self.external.port())
    }
}

impl Drop for Mapping {
    fn drop(&mut self) {
        if !self.removed {
            let _ = upnp::unmap_port(&self.gateway, self.external.port());
        }
    }
}

/// What the UPnP step found.
#[derive(Debug, Default)]
pub struct UpnpResult {
    pub gateway: bool,
    pub external_ip: Option<IpAddr>,
    pub mapping: Option<Mapping>,
    pub map_failed: bool,
}

impl std::fmt::Debug for Mapping {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Mapping({})", self.external)
    }
}

/// Looks for the router (2 s), reads its external address and maps UDP `port`.
pub fn upnp_map(port: u16) -> UpnpResult {
    let Some(gateway) = upnp::discover_igd(Duration::from_secs(2)) else {
        return UpnpResult::default();
    };
    let external_ip = upnp::external_address(&gateway);
    match upnp::map_port(&gateway, port) {
        upnp::MapResult::Mapped {
            public_ip,
            public_port,
            ..
        } => UpnpResult {
            gateway: true,
            external_ip: external_ip.or(Some(public_ip)),
            mapping: Some(Mapping {
                gateway,
                external: SocketAddr::new(public_ip, public_port),
                removed: false,
            }),
            map_failed: false,
        },
        _ => UpnpResult {
            gateway: true,
            external_ip,
            mapping: None,
            map_failed: true,
        },
    }
}
