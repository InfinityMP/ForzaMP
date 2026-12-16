//! LAN discovery (SERVER.md §11): its own UDP socket on `lan_discovery_port` (8141), IPv4 only,
//! bound with address reuse so several servers on one PC all answer. A query is exactly 21 bytes
//! (`FIDQ`, version 1, 16 nonce bytes); the answer is one JSON object of at most 1,200 bytes sent
//! back to the query's source, only when that source is loopback, RFC 1918, RFC 4193 or
//! link-local. At most 2 answers per second per source address and 20 in all; everything else is
//! dropped silently, and nothing is logged per query. Switched on and off live by the management
//! settings ([`Lan::set`]).

use fi_protocol::server::{self as srv, LanAnswer};
use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::{Arc, Mutex};

/// What the answer says, read at each query.
#[derive(Clone, Debug)]
pub struct Facts {
    /// The `name` setting.
    pub name: String,
    /// `status.hostKey`.
    pub host_key: String,
    /// The bound TCP `port`.
    pub http_port: u16,
    /// `status.udpPort`.
    pub udp_port: u16,
    /// `status.games`.
    pub games: Vec<String>,
    /// `status.seated`.
    pub players: u32,
    /// `status.seatsTotal`.
    pub capacity: u32,
    /// `status.queued`.
    pub queued: u32,
    /// `status.features`.
    pub features: Vec<String>,
    /// The `bind` address when it is one IPv4 address (then `baseUrl` names it).
    pub bind: Option<Ipv4Addr>,
}

/// Reads the current [`Facts`].
pub type FactsFn = Arc<dyn Fn() -> Facts + Send + Sync>;

/// Whether `ip` may get an answer: loopback, RFC 1918, link-local (IPv4); loopback, RFC 4193 or
/// link-local (IPv6, and IPv4-mapped addresses as IPv4).
pub fn private_source(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_loopback() || v4.is_private() || v4.is_link_local(),
        IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => private_source(IpAddr::V4(v4)),
            None => {
                let first = v6.segments()[0];
                v6.is_loopback() || first & 0xfe00 == 0xfc00 || first & 0xffc0 == 0xfe80
            }
        },
    }
}

/// The nonce of a well-formed query, else `None` (dropped silently).
pub fn query_nonce(datagram: &[u8]) -> Option<[u8; 16]> {
    if datagram.len() != srv::LAN_QUERY_LEN
        || datagram[..4] != srv::LAN_QUERY_MAGIC
        || datagram[4] != srv::LAN_QUERY_VERSION
    {
        return None;
    }
    datagram[5..].try_into().ok()
}

/// The answer's bytes for `nonce`, `address` being the server's IPv4 address towards the
/// querier: built to fit [`srv::LAN_ANSWER_MAX`] (`features` dropped first, then `version`).
pub fn answer_bytes(facts: &Facts, nonce: &[u8; 16], address: Ipv4Addr) -> Vec<u8> {
    let mut a = LanAnswer {
        v: srv::LAN_ANSWER_VERSION,
        nonce: nonce.iter().map(|b| format!("{b:02x}")).collect(),
        name: facts.name.clone(),
        host_key: facts.host_key.clone(),
        http_port: facts.http_port,
        base_url: format!("http://{address}:{}", facts.http_port),
        udp_port: facts.udp_port,
        games: facts.games.clone(),
        players: facts.players,
        capacity: facts.capacity,
        queued: facts.queued,
        full: facts.players >= facts.capacity,
        version: Some(crate::VERSION.into()),
        protocol: fi_protocol::seat::PROTOCOL,
        features: Some(facts.features.clone()),
    };
    let mut out = serde_json::to_vec(&a).unwrap_or_default();
    if out.len() > srv::LAN_ANSWER_MAX {
        a.features = None;
        out = serde_json::to_vec(&a).unwrap_or_default();
    }
    if out.len() > srv::LAN_ANSWER_MAX {
        a.version = None;
        out = serde_json::to_vec(&a).unwrap_or_default();
    }
    out
}

/// The 2-per-source and 20-in-all answers per second (SERVER.md §11).
#[derive(Default)]
pub struct Limiter {
    second: u64,
    total: u32,
    per: HashMap<IpAddr, u32>,
}

impl Limiter {
    /// Whether `ip` may get an answer in second `now_sec` (and counts it).
    pub fn allow(&mut self, ip: IpAddr, now_sec: u64) -> bool {
        if now_sec != self.second {
            self.second = now_sec;
            self.total = 0;
            self.per.clear();
        }
        if self.total >= srv::LAN_TOTAL_PER_SEC {
            return false;
        }
        let n = self.per.entry(ip).or_insert(0);
        if *n >= srv::LAN_PER_SOURCE_PER_SEC {
            return false;
        }
        *n += 1;
        self.total += 1;
        true
    }
}

/// The server's own IPv4 address on the interface an answer to `to` leaves by (the OS's choice;
/// a UDP `connect` sends nothing); loopback for a loopback querier; never `0.0.0.0`.
fn address_towards(to: SocketAddr, bind: Option<Ipv4Addr>) -> Option<Ipv4Addr> {
    if let Some(b) = bind.filter(|b| !b.is_unspecified()) {
        return Some(b);
    }
    if to.ip().is_loopback() {
        return Some(Ipv4Addr::LOCALHOST);
    }
    let probe = std::net::UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    probe.connect(to).ok()?;
    match probe.local_addr().ok()?.ip() {
        IpAddr::V4(v4) if !v4.is_unspecified() => Some(v4),
        _ => None,
    }
}

/// The answer to one datagram, or `None` (dropped).
pub fn handle(
    datagram: &[u8],
    from: SocketAddr,
    facts: &FactsFn,
    limiter: &mut Limiter,
    now_sec: u64,
) -> Option<Vec<u8>> {
    let nonce = query_nonce(datagram)?;
    if !private_source(from.ip()) || !limiter.allow(from.ip(), now_sec) {
        return None;
    }
    let f = facts();
    let address = address_towards(from, f.bind)?;
    Some(answer_bytes(&f, &nonce, address))
}

/// The discovery socket: IPv4 `0.0.0.0:port` with address reuse (several servers on one PC).
pub fn bind(port: u16) -> std::io::Result<std::net::UdpSocket> {
    use socket2::{Domain, Protocol, Socket, Type};
    let s = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
    s.set_reuse_address(true)?;
    s.set_nonblocking(true)?;
    s.bind(&SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), port).into())?;
    Ok(s.into())
}

async fn serve(socket: tokio::net::UdpSocket, facts: FactsFn) {
    let mut limiter = Limiter::default();
    let mut buf = [0u8; 64];
    loop {
        let Ok((n, from)) = socket.recv_from(&mut buf).await else {
            // An ICMP error of an earlier answer (Windows) or a transient error: go on.
            tokio::task::yield_now().await;
            continue;
        };
        let now_sec = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        if let Some(answer) = handle(&buf[..n], from, &facts, &mut limiter, now_sec) {
            let _ = socket.send_to(&answer, from).await;
        }
    }
}

/// LAN discovery: off, or a task answering on its socket.
pub struct Lan {
    port: u16,
    facts: FactsFn,
    running: Mutex<Option<(u16, tokio::task::AbortHandle)>>,
}

impl Lan {
    /// Discovery on `port` answering from `facts`; off until [`Lan::set`].
    pub fn new(port: u16, facts: FactsFn) -> Arc<Self> {
        Arc::new(Self {
            port,
            facts,
            running: Mutex::new(None),
        })
    }

    /// Turns discovery on or off (inside the server's runtime); the bound port, or `None` when
    /// off or when the port is busy (one line; it never fails the start).
    pub fn set(&self, on: bool) -> Option<u16> {
        let mut running = self.running.lock().unwrap_or_else(|p| p.into_inner());
        match (on, running.as_ref()) {
            (true, Some((port, _))) => Some(*port),
            (true, None) => {
                let socket = bind(self.port).and_then(tokio::net::UdpSocket::from_std);
                match socket {
                    Ok(s) => {
                        let port = s.local_addr().map_or(self.port, |a| a.port());
                        let task = tokio::spawn(serve(s, self.facts.clone()));
                        *running = Some((port, task.abort_handle()));
                        tracing::info!(port, "lan discovery on");
                        Some(port)
                    }
                    Err(_) => {
                        tracing::warn!(
                            port = self.port,
                            "lan discovery port is busy; discovery stays off"
                        );
                        None
                    }
                }
            }
            (false, _) => {
                if let Some((_, task)) = running.take() {
                    task.abort();
                    tracing::info!("lan discovery off");
                }
                None
            }
        }
    }

    /// The bound port while discovery answers (`status.ports.lan`).
    pub fn port(&self) -> Option<u16> {
        self.running
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .as_ref()
            .map(|(p, _)| *p)
    }
}

impl Drop for Lan {
    fn drop(&mut self) {
        if let Some((_, task)) = self
            .running
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .take()
        {
            task.abort();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facts(name: &str) -> Facts {
        Facts {
            name: name.into(),
            host_key: "A".repeat(43) + "=",
            http_port: 47_140,
            udp_port: 47_140,
            games: Vec::new(),
            players: 3,
            capacity: 3,
            queued: 1,
            features: fi_protocol::seat::FEATURES.map(str::to_owned).to_vec(),
            bind: None,
        }
    }

    fn query(nonce: u8) -> Vec<u8> {
        let mut q = b"FIDQ\x01".to_vec();
        q.extend([nonce; 16]);
        q
    }

    #[test]
    fn only_the_exact_query_is_read() {
        assert_eq!(query_nonce(&query(7)), Some([7; 16]));
        let mut long = query(7);
        long.push(0);
        assert_eq!(query_nonce(&long), None);
        assert_eq!(query_nonce(&query(7)[..20]), None);
        let mut v2 = query(7);
        v2[4] = 2;
        assert_eq!(query_nonce(&v2), None);
        let mut magic = query(7);
        magic[0] = b'X';
        assert_eq!(query_nonce(&magic), None);
    }

    #[test]
    fn private_sources_only() {
        for ip in [
            "127.0.0.1",
            "10.1.2.3",
            "172.16.0.1",
            "172.31.9.9",
            "192.168.1.20",
            "169.254.3.4",
            "::1",
            "fd00::5",
            "fe80::1",
            "::ffff:192.168.0.2",
        ] {
            assert!(private_source(ip.parse().unwrap()), "{ip}");
        }
        for ip in [
            "8.8.8.8",
            "100.64.0.1",
            "172.32.0.1",
            "2001:db8::1",
            "::ffff:1.1.1.1",
        ] {
            assert!(!private_source(ip.parse().unwrap()), "{ip}");
        }
    }

    #[test]
    fn the_answer_has_exactly_the_fields_and_fits() {
        let a = answer_bytes(
            &facts("Sample"),
            &[0xab; 16],
            Ipv4Addr::new(192, 168, 1, 20),
        );
        let v: serde_json::Value = serde_json::from_slice(&a).unwrap();
        let keys: Vec<&str> = v.as_object().unwrap().keys().map(String::as_str).collect();
        let mut want = [
            "v", "nonce", "name", "hostKey", "httpPort", "baseUrl", "udpPort", "games", "players",
            "capacity", "queued", "full", "version", "protocol", "features",
        ];
        let mut got = keys.clone();
        got.sort_unstable();
        want.sort_unstable();
        assert_eq!(got, want);
        assert_eq!(v["nonce"], "ab".repeat(16));
        assert_eq!(v["baseUrl"], "http://192.168.1.20:47140");
        assert_eq!(v["full"], true);
        assert_eq!(v["protocol"], fi_protocol::seat::PROTOCOL);
        assert_eq!(v["games"], serde_json::json!([]));
        assert!(
            v["features"]
                .as_array()
                .unwrap()
                .iter()
                .any(|f| f == "queue")
        );
        // The longest valid name (48 characters of 4 UTF-8 bytes) keeps every field.
        let widest = answer_bytes(
            &facts(&"\u{1F697}".repeat(48)),
            &[0; 16],
            Ipv4Addr::LOCALHOST,
        );
        let v: serde_json::Value = serde_json::from_slice(&widest).unwrap();
        assert!(widest.len() <= 1200 && v.get("features").is_some());
        // Past 1,200 bytes `features` goes first, then `version`.
        let parse = |n: usize| {
            let b = answer_bytes(&facts(&"n".repeat(n)), &[0; 16], Ipv4Addr::LOCALHOST);
            (
                b.len(),
                serde_json::from_slice::<serde_json::Value>(&b).unwrap(),
            )
        };
        let first = (0..1200)
            .find(|n| parse(*n).1.get("features").is_none())
            .unwrap();
        let (len, v) = parse(first);
        assert!(len <= 1200 && v.get("version").is_some(), "{len}");
        let second = (first..1200)
            .find(|n| parse(*n).1.get("version").is_none())
            .unwrap();
        let (len, v) = parse(second);
        assert!(len <= 1200 && v.get("hostKey").is_some(), "{len}");
    }

    #[test]
    fn two_per_source_and_twenty_in_all_per_second() {
        let mut l = Limiter::default();
        let a: IpAddr = "192.168.1.2".parse().unwrap();
        assert!(l.allow(a, 1) && l.allow(a, 1));
        assert!(!l.allow(a, 1));
        assert!(l.allow(a, 2));
        let mut l = Limiter::default();
        let granted = (0..30u8)
            .filter(|i| l.allow(IpAddr::V4(Ipv4Addr::new(10, 0, 0, *i)), 5))
            .count();
        assert_eq!(granted, 20);
    }

    #[tokio::test]
    async fn a_loopback_query_is_answered_and_off_stops_it() {
        let f: FactsFn = Arc::new(|| facts("Loop"));
        // A high port free on every interface, as discovery binds it.
        let port = std::net::UdpSocket::bind("0.0.0.0:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let lan = Lan::new(port, f);
        assert_eq!(lan.set(true), Some(port));
        // A second server on the same PC binds too (address reuse).
        assert!(bind(port).is_ok());
        let client = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
        client
            .send_to(&query(9), ("127.0.0.1", port))
            .await
            .unwrap();
        let mut buf = [0u8; 1500];
        let (n, _) = tokio::time::timeout(
            std::time::Duration::from_secs(3),
            client.recv_from(&mut buf),
        )
        .await
        .unwrap()
        .unwrap();
        let v: serde_json::Value = serde_json::from_slice(&buf[..n]).unwrap();
        assert_eq!(v["name"], "Loop");
        assert_eq!(v["nonce"], "09".repeat(16));
        assert_eq!(v["baseUrl"], "http://127.0.0.1:47140");
        // A malformed query gets nothing.
        client.send_to(b"FIDQ", ("127.0.0.1", port)).await.unwrap();
        assert!(
            tokio::time::timeout(
                std::time::Duration::from_millis(300),
                client.recv_from(&mut buf)
            )
            .await
            .is_err()
        );
        assert_eq!(lan.set(false), None);
        assert_eq!(lan.port(), None);
    }
}
