//! `forzamp-server check` (SERVER.md §10 "`check` in detail", §7, §7.1): the local facts of one
//! data folder, printed. Nothing outside the host's own network is asked (no outside probe, no
//! STUN); the router is the only other host, and only when `upnp` is on and no server runs.
//!
//! - A server holds the folder's `server.lock`: nothing is bound and the router is not asked; the
//!   running server's `GET /admin/v1/status` (loopback, at most 3 s) gives `ports` and `upnp`.
//! - Otherwise: TCP and UDP `port` on the bind address and LAN discovery's UDP port are bound and
//!   released at once; with `upnp` on, the server's own UPnP runs until its first attempt ends (at
//!   most [`UPNP_WAIT`]), its report is taken, and its mappings are removed before the exit
//!   (Ctrl+C too: the interrupt only ends the wait).
//!
//! A missing data folder is fine (the defaults; nothing is created). Exit 0 whenever the check
//! ran, 2 on bad arguments (or a `server.toml` that does not parse, as `host`), 4 when the folder
//! exists and cannot be used.

use crate::cli::HostArgs;
use crate::data::Folder;
use crate::settings::ServerToml;
use fi_protocol::admin::{AdminStatus, AdminUpnp, CheckBind, CheckBinds, CheckReport};
use fi_protocol::server::{EXIT_BAD_ARGUMENTS, EXIT_DATA_UNUSABLE, EXIT_STOPPED};
use std::io::{Read as _, Write as _};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// The longest wait for the first UPnP attempt (the search, both mappings, the external address).
pub const UPNP_WAIT: Duration = Duration::from_secs(10);
/// The running server's status call, connect to last byte.
pub const STATUS_WAIT: Duration = Duration::from_secs(3);
/// The largest status answer read.
const STATUS_LIMIT: usize = 256 * 1024;

/// `check`'s arguments.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CheckArgs {
    /// `--data`, `--port`, `--bind`, `--no-upnp`, `--no-lan-discovery` as `host` takes them.
    pub host: HostArgs,
    /// `--json`.
    pub json: bool,
}

/// Parses the flags after `check`: `--json` and the `host` flags that matter here.
pub fn parse(args: &[String]) -> Result<CheckArgs, String> {
    let json = args.iter().any(|a| a == "--json");
    if args.iter().filter(|a| *a == "--json").count() > 1 {
        return Err("--json is given twice".into());
    }
    let rest: Vec<String> = args.iter().filter(|a| *a != "--json").cloned().collect();
    let host = crate::cli::parse_host(&rest)?;
    let other = host.name.is_some()
        || host.capacity.is_some()
        || host.public_address.is_some()
        || host.client_address.is_some()
        || host.games.is_some()
        || !host.game_dirs.is_empty()
        || host.parent.is_some();
    if other {
        return Err(
            "check takes --data, --port, --bind, --no-upnp, --no-lan-discovery and --json".into(),
        );
    }
    Ok(CheckArgs { host, json })
}

/// Why the check did not run: an exit code and one line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failure {
    /// 2 or 4.
    pub exit: i32,
    /// The line.
    pub message: String,
}

fn failure(exit: i32, message: impl Into<String>) -> Failure {
    Failure {
        exit,
        message: message.into(),
    }
}

/// Runs the check with the server's own UPnP configuration; `interrupted` ends the UPnP wait.
pub fn check(args: &CheckArgs, interrupted: &AtomicBool) -> Result<CheckReport, Failure> {
    check_with(args, interrupted, &|port| {
        let mut c = crate::upnp::Config::new(port);
        c.console = false;
        c
    })
}

/// [`check`] with the UPnP configuration a test gives (a loopback responder, never the router).
pub fn check_with(
    args: &CheckArgs,
    interrupted: &AtomicBool,
    upnp_config: &dyn Fn(u16) -> crate::upnp::Config,
) -> Result<CheckReport, Failure> {
    let dir = match &args.host.data {
        Some(d) => d.clone(),
        None => crate::data::default_dir()
            .ok_or_else(|| failure(EXIT_DATA_UNUSABLE, "no default data folder (set --data)"))?,
    };
    let exists = match std::fs::symlink_metadata(&dir) {
        Ok(_) => true,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
        Err(_) => {
            return Err(failure(
                EXIT_DATA_UNUSABLE,
                "the data folder cannot be read",
            ));
        }
    };
    let folder = if exists {
        let dir = std::fs::canonicalize(&dir)
            .map_err(|_| failure(EXIT_DATA_UNUSABLE, "the data folder cannot be read"))?;
        if !dir.is_dir() {
            return Err(failure(
                EXIT_DATA_UNUSABLE,
                "the data folder is not a folder",
            ));
        }
        std::fs::read_dir(&dir)
            .map_err(|_| failure(EXIT_DATA_UNUSABLE, "the data folder cannot be read"))?;
        Some(Folder { dir })
    } else {
        None
    };
    let data_dir = match &folder {
        Some(f) => f.dir.clone(),
        None => std::path::absolute(&dir).unwrap_or(dir),
    };
    let toml = match &folder {
        Some(f) => ServerToml::read(&f.server_toml())
            .map_err(|e| failure(EXIT_BAD_ARGUMENTS, e))?
            .unwrap_or_default(),
        None => ServerToml::default(),
    };
    let resolved = crate::host::resolve(&args.host, &toml, false)
        .map_err(|e| failure(EXIT_BAD_ARGUMENTS, e))?;
    let port = resolved.port;
    let bind = resolved.lobby.bind.ip();
    let mut report = CheckReport {
        running: false,
        data_dir: data_dir.to_string_lossy().into_owned(),
        data_exists: folder.is_some(),
        port,
        bind: bind.to_string(),
        pid: None,
        ports: None,
        binds: None,
        upnp: None,
        status_error: None,
    };
    // Held for the check (so no server starts on the folder meanwhile); never created.
    let _held = match &folder {
        Some(f) => match hold_lock(f)? {
            Some(l) => l,
            None => {
                report.running = true;
                running(f, bind, &mut report);
                return Ok(report);
            }
        },
        None => None,
    };
    report.binds = Some(CheckBinds {
        tcp: tcp_bind(SocketAddr::new(bind, port)),
        udp: udp_bind(SocketAddr::new(bind, port)),
        lan: resolved.lan_discovery.then(|| {
            outcome(
                resolved.lan_port,
                crate::lan::bind(resolved.lan_port).map(drop),
            )
        }),
    });
    report.upnp = Some(if resolved.upnp {
        upnp_round(upnp_config(port), interrupted)
    } else {
        crate::upnp::Upnp::off(port).status()
    });
    Ok(report)
}

/// `Ok(Some(..))`: no server holds the folder (a `server.lock` that exists is held until the
/// value drops); `Ok(None)`: one does. A folder without `server.lock` has never run a server, and
/// nothing is created.
fn hold_lock(folder: &Folder) -> Result<Option<Option<std::fs::File>>, Failure> {
    let path = folder.dir.join("server.lock");
    let f = match std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(&path)
    {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Some(None)),
        Err(_) => return Err(failure(EXIT_DATA_UNUSABLE, "server.lock cannot be opened")),
    };
    match f.try_lock() {
        Ok(()) => Ok(Some(Some(f))),
        Err(std::fs::TryLockError::WouldBlock) => Ok(None),
        Err(std::fs::TryLockError::Error(_)) => {
            Err(failure(EXIT_DATA_UNUSABLE, "server.lock cannot be locked"))
        }
    }
}

fn outcome(port: u16, bound: std::io::Result<()>) -> CheckBind {
    use std::io::ErrorKind;
    let (state, message) = match bound {
        Ok(()) => ("ok", None),
        Err(e) => match e.kind() {
            ErrorKind::AddrInUse => ("in_use", Some("another program uses this port".to_owned())),
            ErrorKind::PermissionDenied => (
                "denied",
                Some(
                    "the system refused this port (reserved, or not allowed for this user)"
                        .to_owned(),
                ),
            ),
            ErrorKind::AddrNotAvailable => (
                "error",
                Some("the bind address is not an address of this PC".to_owned()),
            ),
            _ => ("error", Some(e.to_string())),
        },
    };
    CheckBind {
        port,
        state: state.into(),
        message,
    }
}

/// TCP `port` as the server binds it (`tokio::net::TcpListener::bind`: address reuse on Unix).
fn tcp_bind(at: SocketAddr) -> CheckBind {
    outcome(at.port(), std::net::TcpListener::bind(at).map(drop))
}

/// UDP `port` as the server checks it before the engine starts.
fn udp_bind(at: SocketAddr) -> CheckBind {
    outcome(at.port(), std::net::UdpSocket::bind(at).map(drop))
}

/// The server's UPnP until its first attempt ends, then its mappings removed.
fn upnp_round(config: crate::upnp::Config, interrupted: &AtomicBool) -> AdminUpnp {
    let until = Instant::now() + UPNP_WAIT;
    let u = crate::upnp::Upnp::start(config);
    while !u.settled() && Instant::now() < until && !interrupted.load(Ordering::SeqCst) {
        std::thread::sleep(Duration::from_millis(50));
    }
    let status = u.status();
    // Removes every mapping it made (bounded: the current exchange, then one per mapping).
    u.stop();
    status
}

/// The running server's facts: `run.json`, then its status on loopback.
fn running(folder: &Folder, bind: IpAddr, report: &mut CheckReport) {
    let run: Option<serde_json::Value> = std::fs::read_to_string(folder.run_json())
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok());
    let Some(run) = run else {
        report.status_error = Some("run.json cannot be read (the server may be starting)".into());
        return;
    };
    report.pid = run["pid"].as_u64().and_then(|p| u32::try_from(p).ok());
    let Some(http) = run["http"].as_u64().and_then(|p| u16::try_from(p).ok()) else {
        report.status_error = Some("run.json has no port".into());
        return;
    };
    let Ok(token) = std::fs::read_to_string(folder.admin_token()) else {
        report.status_error = Some("admin-token cannot be read".into());
        return;
    };
    let host = match bind {
        IpAddr::V4(v) if v.is_unspecified() => IpAddr::V4(Ipv4Addr::LOCALHOST),
        IpAddr::V6(v) if v.is_unspecified() => IpAddr::V6(Ipv6Addr::LOCALHOST),
        ip => ip,
    };
    match status(SocketAddr::new(host, http), token.trim()) {
        Ok(s) => {
            report.ports = Some(s.ports);
            report.upnp = Some(s.upnp);
        }
        Err(e) => report.status_error = Some(e),
    }
}

/// `GET /admin/v1/status` with the token, at most [`STATUS_WAIT`] from connect to last byte.
pub fn status(at: SocketAddr, token: &str) -> Result<AdminStatus, String> {
    let until = Instant::now() + STATUS_WAIT;
    let left = || {
        until
            .saturating_duration_since(Instant::now())
            .max(Duration::from_millis(1))
    };
    let mut s = TcpStream::connect_timeout(&at, STATUS_WAIT)
        .map_err(|e| format!("the server's management API did not answer ({e})"))?;
    let _ = s.set_write_timeout(Some(left()));
    let ask = format!(
        "GET {} HTTP/1.1\r\nHost: {at}\r\nAuthorization: Bearer {token}\r\nAccept: application/json\r\nConnection: close\r\n\r\n",
        fi_protocol::routes::admin::STATUS
    );
    s.write_all(ask.as_bytes())
        .map_err(|_| "the server's management API did not take the request".to_owned())?;
    let mut raw = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        let _ = s.set_read_timeout(Some(left()));
        match s.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                raw.extend_from_slice(&chunk[..n]);
                if raw.len() > STATUS_LIMIT {
                    return Err("the server's status answer is too large".into());
                }
            }
            Err(_) => return Err("the server's management API did not answer in time".into()),
        }
        if Instant::now() >= until {
            return Err("the server's management API did not answer in time".into());
        }
    }
    let (code, body) = lobby_engine::upnp::split_http_response(&raw)
        .ok_or("the server's status answer does not parse")?;
    match code {
        200 => serde_json::from_slice(&body)
            .map_err(|_| "the server's status answer does not parse".to_owned()),
        401 => Err("the server refused admin-token (401)".into()),
        c => Err(format!("the server's status answered {c}")),
    }
}

fn bind_line(what: &str, b: &CheckBind) -> String {
    match b.state.as_str() {
        "ok" => format!("{what} {}: free (ok)", b.port),
        "in_use" => format!("{what} {}: in use by another program", b.port),
        "denied" => format!(
            "{what} {}: refused by the system ({})",
            b.port,
            b.message.as_deref().unwrap_or("denied")
        ),
        _ => format!(
            "{what} {}: error ({})",
            b.port,
            b.message.as_deref().unwrap_or("unknown")
        ),
    }
}

fn upnp_lines(port: u16, u: &AdminUpnp, out: &mut Vec<String>) {
    out.push(crate::upnp::console_line(port, u));
    if u.enabled {
        let router = u.gateway.as_deref().unwrap_or("none answered");
        let external = u.external_address.as_deref().unwrap_or("unknown");
        out.push(format!("  router: {router}; external address: {external}"));
        // The forwarded-and-shared case already says so; a partial mapping behind CGNAT too.
        if u.cgnat && !(u.mapped.tcp && u.mapped.udp) {
            out.push(format!("  Also: {}", crate::upnp::CGNAT_HINT));
        }
    }
}

/// The text form (English): a few lines.
pub fn text(r: &CheckReport) -> Vec<String> {
    let mut out = Vec::new();
    if r.data_exists {
        out.push(format!("Data folder: {}", r.data_dir));
    } else {
        out.push(format!(
            "Data folder: {} (does not exist yet: the defaults are used; nothing was created)",
            r.data_dir
        ));
    }
    if r.running {
        let pid = r.pid.map(|p| format!(" (pid {p})")).unwrap_or_default();
        out.push(format!(
            "Server: running on this data folder{pid}; nothing was bound and the router was not asked."
        ));
        if let Some(e) = &r.status_error {
            out.push(format!("Its status could not be read: {e}."));
        }
        if let Some(p) = &r.ports {
            let lan = p
                .lan
                .map_or_else(|| "off".to_owned(), |l| format!("UDP {l}"));
            out.push(format!(
                "Ports: TCP {}, UDP {}, LAN discovery {lan}",
                p.http, p.udp
            ));
        }
        if let Some(u) = &r.upnp {
            let port = r.ports.as_ref().map_or(r.port, |p| p.http);
            upnp_lines(port, u, &mut out);
        }
    } else {
        out.push(format!(
            "Server: not running on this data folder; port {} on {}.",
            r.port, r.bind
        ));
        if let Some(b) = &r.binds {
            out.push(bind_line("TCP", &b.tcp));
            out.push(bind_line("UDP", &b.udp));
            match &b.lan {
                Some(l) => out.push(bind_line("LAN discovery UDP", l)),
                None => out.push("LAN discovery: off".into()),
            }
        }
        if let Some(u) = &r.upnp {
            upnp_lines(r.port, u, &mut out);
        }
    }
    out.push("Nothing outside this network was asked; a friend joining is the real test.".into());
    out
}

/// Ctrl+C ends the UPnP wait instead of the process, so the mappings are still removed.
fn interrupt_flag() -> Arc<AtomicBool> {
    let flag = Arc::new(AtomicBool::new(false));
    let (tx, rx) = std::sync::mpsc::sync_channel::<()>(1);
    let set = flag.clone();
    let spawned = std::thread::Builder::new()
        .name("check-interrupt".into())
        .spawn(move || {
            let Ok(rt) = tokio::runtime::Builder::new_current_thread()
                .enable_io()
                .build()
            else {
                return;
            };
            rt.block_on(async move {
                #[cfg(unix)]
                let sig = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::interrupt());
                #[cfg(windows)]
                let sig = tokio::signal::windows::ctrl_c();
                let Ok(mut sig) = sig else {
                    let _ = tx.send(());
                    return;
                };
                let _ = tx.send(());
                sig.recv().await;
                set.store(true, Ordering::SeqCst);
                let _ = writeln!(
                    std::io::stderr().lock(),
                    "forzamp-server: interrupted; removing the router mappings this check made."
                );
            });
        });
    if spawned.is_ok() {
        let _ = rx.recv_timeout(Duration::from_secs(1));
    }
    flag
}

/// `forzamp-server check …`; the exit code.
pub fn cli(args: &[String]) -> i32 {
    let a = match parse(args) {
        Ok(a) => a,
        Err(e) => {
            return print_failure(
                args.iter().any(|x| x == "--json"),
                &failure(EXIT_BAD_ARGUMENTS, format!("check: {e}")),
            );
        }
    };
    let interrupted = interrupt_flag();
    match check(&a, &interrupted) {
        Ok(r) => {
            let mut out = std::io::stdout().lock();
            if a.json {
                let _ = writeln!(out, "{}", serde_json::to_string(&r).unwrap_or_default());
            } else {
                for l in text(&r) {
                    let _ = writeln!(out, "{l}");
                }
            }
            let _ = out.flush();
            EXIT_STOPPED
        }
        Err(f) => print_failure(a.json, &f),
    }
}

fn print_failure(json: bool, f: &Failure) -> i32 {
    if json {
        let code = if f.exit == EXIT_BAD_ARGUMENTS {
            "BAD_ARGUMENTS"
        } else {
            "DATA_UNUSABLE"
        };
        println!(
            "{}",
            serde_json::json!({"error": {"code": code, "message": f.message}})
        );
    } else {
        eprintln!("forzamp-server: {}", f.message);
    }
    f.exit
}
