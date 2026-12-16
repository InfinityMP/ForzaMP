//! UPnP for the server's own port (SERVER.md §7, §7.1): at start, TCP and UDP `port` mapped on the
//! default gateway to the **same** external port (never another), each lease renewed when half
//! of it has passed, a failed or missing mapping tried again every 300 s, and every mapping the
//! server made removed at a clean stop. The router exchanges are the engine crate's bounded
//! client (`lobby_engine::upnp`: 3 s per exchange, 256 KiB per answer, LAN addresses only), on a
//! thread of their own: start never waits for them, and a failure is one log line, never an error.
//!
//! The report is `GET /admin/v1/status`'s `upnp` ([`Upnp::status`]).

use fi_protocol::admin::{self as adm, AdminUpnp, UpnpMapped, UpnpMapping};
use lobby_engine::upnp::{self as u, Failure, Igd, Proto};
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

/// The description the router shows for the server's mappings.
pub const DESCRIPTION: &str = "ForzaMP server";
/// A failed or missing mapping is tried again this often (SERVER.md §7.1).
pub const RETRY: Duration = Duration::from_secs(300);
/// How long the gateway search listens (SERVER.md §7.1).
pub const SEARCH_WAIT: Duration = Duration::from_secs(3);
/// How often the thread looks at the stop flag while it waits.
const POLL: Duration = Duration::from_millis(200);

/// Where and how the mapping runs.
#[derive(Clone, Debug)]
pub struct Config {
    /// The server's `port` (TCP and UDP).
    pub port: u16,
    /// The relay's port (UDP), when it runs.
    pub relay: Option<u16>,
    /// Where the SSDP search goes: the multicast group, or a test's loopback responder.
    pub ssdp: SocketAddr,
    /// How long the search listens.
    pub search_wait: Duration,
    /// The pause before a failed mapping is tried again.
    pub retry: Duration,
    /// Print the console line after the first attempt (the server; `check` prints its own).
    pub console: bool,
}

impl Config {
    /// The server's configuration for `port`: the real SSDP group, 3 s, 300 s.
    pub fn new(port: u16) -> Self {
        Self {
            port,
            relay: None,
            ssdp: u::SSDP_MULTICAST,
            search_wait: SEARCH_WAIT,
            retry: RETRY,
            console: true,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Off,
    Mapped,
    Failed(&'static str),
}

#[derive(Clone, Debug)]
struct Entry {
    purpose: &'static str,
    proto: Proto,
    port: u16,
    state: State,
    lease: Option<u32>,
    renew_at: Option<u64>,
    /// The router may hold this mapping for us (removed at a clean stop).
    held: bool,
}

#[derive(Clone, Debug)]
struct Report {
    enabled: bool,
    gateway: Option<IpAddr>,
    external: Option<IpAddr>,
    entries: Vec<Entry>,
}

impl Report {
    fn new(enabled: bool, port: u16, relay: Option<u16>) -> Self {
        let state = if enabled {
            State::Failed("pending")
        } else {
            State::Off
        };
        let entry = |purpose, proto, port| Entry {
            purpose,
            proto,
            port,
            state,
            lease: None,
            renew_at: None,
            held: false,
        };
        let mut entries = vec![
            entry(adm::UPNP_PURPOSE_GAME, Proto::Tcp, port),
            entry(adm::UPNP_PURPOSE_GAME, Proto::Udp, port),
        ];
        entries.extend(relay.map(|p| entry(adm::UPNP_PURPOSE_LINK, Proto::Udp, p)));
        Self {
            enabled,
            gateway: None,
            external: None,
            entries,
        }
    }
}

/// The server's UPnP: off, or a thread holding the mappings.
pub struct Upnp {
    port: u16,
    report: Arc<Mutex<Report>>,
    stop: Arc<AtomicBool>,
    thread: Mutex<Option<std::thread::JoinHandle<()>>>,
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn lock(m: &Mutex<Report>) -> std::sync::MutexGuard<'_, Report> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

impl Upnp {
    /// UPnP off (`--no-upnp`, `upnp = false`): nothing is sent to the router.
    pub fn off(port: u16) -> Arc<Self> {
        Arc::new(Self {
            port,
            report: Arc::new(Mutex::new(Report::new(false, port, None))),
            stop: Arc::new(AtomicBool::new(true)),
            thread: Mutex::new(None),
        })
    }

    /// Starts the mapping thread; the report says `pending` until the first attempt ends.
    pub fn start(config: Config) -> Arc<Self> {
        let report = Arc::new(Mutex::new(Report::new(true, config.port, config.relay)));
        let stop = Arc::new(AtomicBool::new(false));
        let port = config.port;
        let thread = {
            let (report, stop) = (report.clone(), stop.clone());
            std::thread::Builder::new()
                .name("upnp".into())
                .spawn(move || run(&config, &report, &stop))
                .ok()
        };
        Arc::new(Self {
            port,
            report,
            stop,
            thread: Mutex::new(thread),
        })
    }

    /// Stops the thread and removes every mapping the server made (blocking: at most one router
    /// exchange of 3 s each after the current one). Idempotent.
    pub fn stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
        let t = self.thread.lock().unwrap_or_else(|p| p.into_inner()).take();
        if let Some(t) = t {
            let _ = t.join();
        }
    }

    /// `status.upnp` (SERVER.md §7.1).
    pub fn status(&self) -> AdminUpnp {
        status_of(&lock(&self.report))
    }

    /// Where the router lets players in over TCP, while it does.
    pub fn external(&self) -> Option<SocketAddr> {
        let r = lock(&self.report);
        let open = r
            .entries
            .iter()
            .any(|e| e.proto == Proto::Tcp && e.state == State::Mapped);
        r.external
            .filter(|_| open)
            .map(|ip| SocketAddr::new(ip, self.port))
    }

    /// The first attempt has ended: no mapping is `pending`, and a live mapping has its
    /// external address (or lost it to `no_external_address`).
    pub fn settled(&self) -> bool {
        let s = self.status();
        let pending = s
            .mappings
            .iter()
            .any(|m| m.reason.as_deref() == Some("pending"));
        !pending && (!(s.mapped.tcp || s.mapped.udp) || s.external_address.is_some())
    }
}

fn status_of(r: &Report) -> AdminUpnp {
    let external = r.external.map(|ip| ip.to_string());
    let mappings: Vec<UpnpMapping> = r
        .entries
        .iter()
        .map(|e| {
            let mapped = e.state == State::Mapped;
            UpnpMapping {
                purpose: e.purpose.into(),
                protocol: e.proto.word().into(),
                internal_port: e.port,
                external_address: external.clone().filter(|_| mapped),
                external_port: mapped.then_some(e.port),
                lease_secs: e.lease.filter(|_| mapped),
                renew_at: e.renew_at.filter(|_| mapped),
                state: match e.state {
                    State::Off => "off",
                    State::Mapped => "mapped",
                    State::Failed(_) => "failed",
                }
                .into(),
                reason: match e.state {
                    State::Failed(why) => Some(why.into()),
                    _ => None,
                },
            }
        })
        .collect();
    let live = |p: Proto| {
        r.entries.iter().any(|e| {
            e.purpose == adm::UPNP_PURPOSE_GAME && e.proto == p && e.state == State::Mapped
        })
    };
    AdminUpnp {
        enabled: r.enabled,
        mapped: UpnpMapped {
            tcp: live(Proto::Tcp),
            udp: live(Proto::Udp),
        },
        error: mappings
            .iter()
            .filter(|m| m.purpose == adm::UPNP_PURPOSE_GAME)
            .find_map(|m| m.reason.clone()),
        gateway: r.gateway.map(|ip| ip.to_string()),
        cgnat: r.external.is_some_and(u::unroutable_external),
        external_address: external,
        mappings,
    }
}

impl Drop for Upnp {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Waits until `until` or the stop flag; false when stopped.
fn wait(until: Instant, stop: &AtomicBool) -> bool {
    loop {
        if stop.load(Ordering::SeqCst) {
            return false;
        }
        let now = Instant::now();
        if now >= until {
            return true;
        }
        std::thread::sleep((until - now).min(POLL));
    }
}

/// One line per change of an entry's state (never per retry of the same failure).
fn note(proto: Proto, before: State, after: State, port: u16) {
    if before == after {
        return;
    }
    match after {
        State::Mapped => {
            tracing::info!(protocol = proto.word(), port, "upnp mapping made");
        }
        State::Failed(reason) => {
            tracing::warn!(protocol = proto.word(), reason, port, "upnp mapping failed");
        }
        State::Off => {}
    }
}

fn set(report: &Mutex<Report>, i: usize, state: State) {
    let mut r = lock(report);
    let before = r.entries[i].state;
    r.entries[i].state = state;
    if state != State::Mapped {
        r.entries[i].renew_at = None;
    }
    let (proto, port) = (r.entries[i].proto, r.entries[i].port);
    drop(r);
    note(proto, before, state, port);
}

fn run(config: &Config, report: &Mutex<Report>, stop: &AtomicBool) {
    let wanted: Vec<(Proto, u16)> = lock(report)
        .entries
        .iter()
        .map(|e| (e.proto, e.port))
        .collect();
    let mut gateway: Option<Igd> = None;
    // The gateway the mappings were made on, for the removal at the stop.
    let mut made_on: Option<Igd> = None;
    // When each mapping is (re)tried next; `None`: never (a permanent lease).
    let mut next_try = vec![Some(Instant::now()); wanted.len()];
    let mut first_round = true;
    while !stop.load(Ordering::SeqCst) {
        if gateway.is_none() {
            match u::find_gateway(config.ssdp, config.search_wait) {
                Ok(g) => {
                    lock(report).gateway = u::gateway_address(&g);
                    gateway = Some(g);
                }
                Err(f) => {
                    lock(report).gateway = None;
                    for i in 0..wanted.len() {
                        set(report, i, State::Failed(f.reason()));
                    }
                    // All are tried as soon as a gateway answers again.
                    next_try.fill(Some(Instant::now()));
                    if first_round {
                        if config.console {
                            console(config.port, report);
                        }
                        first_round = false;
                    }
                    if !wait(Instant::now() + config.retry, stop) {
                        break;
                    }
                    continue;
                }
            }
        }
        let Some(g) = gateway.clone() else { continue };
        let now = Instant::now();
        let mut lost = false;
        for (i, &(proto, port)) in wanted.iter().enumerate() {
            if next_try[i].is_none_or(|t| now < t) || stop.load(Ordering::SeqCst) {
                continue;
            }
            match u::map_exact(&g, proto, port, DESCRIPTION) {
                Ok(lease) => {
                    made_on = Some(g.clone());
                    {
                        let mut r = lock(report);
                        r.entries[i].held = true;
                        r.entries[i].lease = Some(lease);
                        r.entries[i].renew_at =
                            (lease > 0).then(|| unix_now() + u64::from(lease / 2));
                    }
                    set(report, i, State::Mapped);
                    // Permanent: never renewed (the router owner removes it).
                    next_try[i] =
                        (lease > 0).then(|| now + Duration::from_secs(u64::from(lease / 2)));
                }
                Err(f) => {
                    lost |= f == Failure::Timeout;
                    set(report, i, State::Failed(f.reason()));
                    next_try[i] = Some(now + config.retry);
                }
            }
        }
        // The external address, asked once per round that has a live mapping.
        let any_mapped = lock(report)
            .entries
            .iter()
            .any(|e| e.state == State::Mapped);
        if any_mapped {
            match u::external_address_checked(&g) {
                Ok(ip) => lock(report).external = Some(ip),
                Err(_) => {
                    lock(report).external = None;
                    for (i, next) in next_try.iter_mut().enumerate() {
                        if lock(report).entries[i].state == State::Mapped {
                            set(report, i, State::Failed("no_external_address"));
                            *next = Some(now + config.retry);
                        }
                    }
                }
            }
        }
        if first_round {
            if config.console {
                console(config.port, report);
            }
            first_round = false;
        }
        if lost {
            // Search again before the next attempt.
            gateway = None;
        }
        let wake = next_try
            .iter()
            .flatten()
            .min()
            .copied()
            .unwrap_or(now + config.retry);
        if !wait(wake, stop) {
            break;
        }
    }
    // A clean stop: remove what the server made (SERVER.md §7.1).
    if let Some(g) = made_on {
        let held: Vec<(Proto, u16)> = lock(report)
            .entries
            .iter()
            .filter(|e| e.held)
            .map(|e| (e.proto, e.port))
            .collect();
        for (proto, port) in held {
            let removed = u::unmap_exact(&g, proto, port);
            tracing::info!(protocol = proto.word(), removed, "upnp mapping removed");
        }
    }
}

/// The console's one line about the router after the first attempt (SERVER.md §6 step 4).
fn console(port: u16, report: &Mutex<Report>) {
    use std::io::Write as _;
    let line = console_line(port, &status_of(&lock(report)));
    let _ = writeln!(std::io::stderr().lock(), "{line}");
}

/// The console's line for a report: forwarded, forwarded behind a shared address (CGNAT), or not
/// forwarded with the hand-forwarding hint (the server's console and `check`, SERVER.md §10).
pub fn console_line(port: u16, s: &AdminUpnp) -> String {
    if !s.enabled {
        format!("UPnP is off: to play over the internet, forward TCP and UDP {port} to this PC.")
    } else if s.mapped.tcp && s.mapped.udp && s.cgnat {
        format!("UPnP: the router forwards TCP and UDP {port}, but {CGNAT_HINT}")
    } else if s.mapped.tcp && s.mapped.udp {
        format!("UPnP: the router forwards TCP and UDP {port}.")
    } else {
        let why = s.error.as_deref().unwrap_or("refused");
        format!(
            "UPnP: the router did not forward port {port} ({why}); to play over the internet, forward TCP and UDP {port} to this PC by hand."
        )
    }
}

/// The CGNAT hint (SERVER.md §7.1).
pub const CGNAT_HINT: &str = "your internet provider shares one address between customers: friends cannot reach this PC by its address (use LAN or a VPN).";

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read as _, Write as _};
    use std::net::{TcpListener, UdpSocket};
    use std::sync::mpsc;

    /// A loopback gateway (an SSDP responder and an HTTP server); `answer(action, body)` gives
    /// each SOAP answer. Every action seen is sent on the channel. Never the LAN's router.
    fn mock_gateway(
        answer: impl Fn(&str, &str) -> (u16, String) + Send + 'static,
    ) -> (SocketAddr, mpsc::Receiver<String>) {
        let http = TcpListener::bind("127.0.0.1:0").unwrap();
        let http_port = http.local_addr().unwrap().port();
        let ssdp = UdpSocket::bind("127.0.0.1:0").unwrap();
        let at = ssdp.local_addr().unwrap();
        std::thread::spawn(move || {
            let mut buf = [0u8; 2048];
            while let Ok((_, from)) = ssdp.recv_from(&mut buf) {
                let a = format!(
                    "HTTP/1.1 200 OK\r\nST: urn:schemas-upnp-org:device:InternetGatewayDevice:1\r\nLOCATION: http://127.0.0.1:{http_port}/d.xml\r\n\r\n"
                );
                let _ = ssdp.send_to(a.as_bytes(), from);
            }
        });
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            for stream in http.incoming() {
                let Ok(mut s) = stream else { break };
                let mut got = Vec::new();
                let mut chunk = [0u8; 4096];
                loop {
                    let n = s.read(&mut chunk).unwrap_or(0);
                    got.extend_from_slice(&chunk[..n]);
                    let text = String::from_utf8_lossy(&got).to_string();
                    let done = text.find("\r\n\r\n").is_some_and(|h| {
                        let len = text[..h]
                            .lines()
                            .find_map(|l| l.strip_prefix("Content-Length: "))
                            .and_then(|v| v.trim().parse::<usize>().ok())
                            .unwrap_or(0);
                        got.len() >= h + 4 + len
                    });
                    if n == 0 || done {
                        break;
                    }
                }
                let text = String::from_utf8_lossy(&got).to_string();
                let (status, body) = if text.starts_with("GET /d.xml") {
                    (
                        200,
                        "<root><device><serviceList><service><serviceType>urn:schemas-upnp-org:service:WANIPConnection:1</serviceType><controlURL>/ctl</controlURL></service></serviceList></device></root>".to_owned(),
                    )
                } else {
                    let action = text
                        .lines()
                        .find_map(|l| l.strip_prefix("SOAPAction: "))
                        .and_then(|v| v.trim().trim_matches('"').split('#').nth(1))
                        .unwrap_or("")
                        .to_owned();
                    let body = text.split("\r\n\r\n").nth(1).unwrap_or("").to_owned();
                    let proto = if body.contains("<NewProtocol>TCP<") {
                        "TCP"
                    } else {
                        "UDP"
                    };
                    let _ = tx.send(format!("{action} {proto}"));
                    answer(&action, &body)
                };
                let reply = format!(
                    "HTTP/1.1 {status} X\r\nContent-Length: {}\r\n\r\n{body}",
                    body.len()
                );
                let _ = s.write_all(reply.as_bytes());
            }
        });
        (at, rx)
    }

    fn conflict() -> (u16, String) {
        (
            500,
            "<s:Envelope><s:Body><s:Fault><detail><UPnPError><errorCode>718</errorCode></UPnPError></detail></s:Fault></s:Body></s:Envelope>".into(),
        )
    }

    fn settle(u: &Upnp, done: impl Fn(&AdminUpnp) -> bool) -> AdminUpnp {
        let until = Instant::now() + Duration::from_secs(10);
        loop {
            let s = u.status();
            if done(&s) || Instant::now() > until {
                return s;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn config(port: u16, ssdp: SocketAddr) -> Config {
        Config {
            port,
            relay: None,
            ssdp,
            search_wait: Duration::from_millis(300),
            retry: Duration::from_secs(300),
            console: true,
        }
    }

    #[test]
    fn tcp_maps_udp_conflicts_and_the_stop_removes_only_what_was_made() {
        let (ssdp, seen) = mock_gateway(|action, body| match action {
            "AddPortMapping" if body.contains("<NewProtocol>UDP<") => conflict(),
            "AddPortMapping" | "DeletePortMapping" => (200, String::new()),
            "GetExternalIPAddress" => (
                200,
                "<NewExternalIPAddress>203.0.113.7</NewExternalIPAddress>".into(),
            ),
            _ => (500, String::new()),
        });
        let u = Upnp::start(config(47_001, ssdp));
        let s = settle(&u, |s| {
            s.mappings
                .iter()
                .all(|m| m.reason.as_deref() != Some("pending"))
                && s.external_address.is_some()
        });
        assert!(s.enabled);
        assert_eq!(
            s.mapped,
            UpnpMapped {
                tcp: true,
                udp: false
            }
        );
        assert_eq!(s.gateway.as_deref(), Some("127.0.0.1"));
        assert_eq!(s.external_address.as_deref(), Some("203.0.113.7"));
        assert!(!s.cgnat);
        assert_eq!(s.error.as_deref(), Some("conflict"));
        let tcp = &s.mappings[0];
        assert_eq!(
            (
                tcp.protocol.as_str(),
                tcp.state.as_str(),
                tcp.external_port,
                tcp.lease_secs
            ),
            ("tcp", "mapped", Some(47_001), Some(1800))
        );
        assert!(tcp.renew_at.is_some_and(|r| r >= unix_now() + 890));
        let udp = &s.mappings[1];
        assert_eq!(
            (
                udp.state.as_str(),
                udp.reason.as_deref(),
                udp.external_port,
                udp.external_address.as_deref()
            ),
            ("failed", Some("conflict"), None, None)
        );
        u.stop();
        let actions: Vec<String> = seen.try_iter().collect();
        // One try each (no other external port), then only TCP's removal.
        assert_eq!(
            actions
                .iter()
                .filter(|a| a.starts_with("AddPortMapping"))
                .count(),
            2,
            "{actions:?}"
        );
        assert_eq!(
            actions
                .iter()
                .filter(|a| a.starts_with("DeletePortMapping"))
                .collect::<Vec<_>>(),
            ["DeletePortMapping TCP"]
        );
    }

    #[test]
    fn a_shared_external_address_is_cgnat() {
        let (ssdp, _seen) = mock_gateway(|action, _| match action {
            "GetExternalIPAddress" => (
                200,
                "<NewExternalIPAddress>100.64.0.9</NewExternalIPAddress>".into(),
            ),
            _ => (200, String::new()),
        });
        let u = Upnp::start(config(47_002, ssdp));
        let s = settle(&u, |s| {
            s.mapped.tcp && s.mapped.udp && s.external_address.is_some()
        });
        assert!(s.cgnat, "{s:?}");
        assert_eq!(s.error, None);
        u.stop();
    }

    #[test]
    fn the_relays_port_is_mapped_beside_the_servers() {
        let (ssdp, seen) = mock_gateway(|action, body| match action {
            "AddPortMapping" if body.contains(">47006<") => conflict(),
            "GetExternalIPAddress" => (
                200,
                "<NewExternalIPAddress>203.0.113.7</NewExternalIPAddress>".into(),
            ),
            _ => (200, String::new()),
        });
        let u = Upnp::start(Config {
            relay: Some(47_006),
            ..config(47_005, ssdp)
        });
        let s = settle(&u, |s| {
            s.external_address.is_some() && s.mappings[2].reason.as_deref() == Some("conflict")
        });
        assert_eq!(
            (s.mappings[2].purpose.as_str(), s.mappings[2].internal_port),
            ("link", 47_006)
        );
        // players reach the server all the same
        assert!(s.mapped.tcp && s.mapped.udp && s.error.is_none());
        u.stop();
        let removed = seen
            .try_iter()
            .filter(|a| a.starts_with("DeletePortMapping"));
        assert_eq!(removed.count(), 2);
    }

    #[test]
    fn no_answer_is_no_gateway_and_off_is_off() {
        let quiet = UdpSocket::bind("127.0.0.1:0").unwrap();
        let u = Upnp::start(config(47_003, quiet.local_addr().unwrap()));
        let s = u.status();
        assert_eq!(s.mappings[0].reason.as_deref(), Some("pending"));
        let s = settle(&u, |s| s.error.as_deref() == Some("no_gateway"));
        assert_eq!(s.error.as_deref(), Some("no_gateway"));
        assert_eq!(s.gateway, None);
        assert!(s.mappings.iter().all(|m| m.state == "failed"));
        u.stop();
        let off = Upnp::off(47_004).status();
        assert!(!off.enabled);
        assert!(
            off.mappings
                .iter()
                .all(|m| m.state == "off" && m.reason.is_none())
        );
        assert_eq!(
            (off.gateway, off.external_address, off.error),
            (None, None, None)
        );
    }
}
