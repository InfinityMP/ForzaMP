//! `forzamp-server private-host`: this PC runs its player's private lobbies.
//!
//! The launcher starts it while the player's game session is seated, with one JSON line on standard
//! input ([`Start`]; nothing secret in the arguments or the environment), and closes standard input
//! to end it. It offers the PC to the server, then runs the edge (one public UDP socket,
//! [`fi_link::edge`]) and, on loopback, the Lobby Engine with its agent, which keeps one lobby ready
//! for the player. Standard output carries one JSON line per change ([`Note`]).

use fi_link::edge;
use fi_protocol::seat::{HostOffer, HostPass};
use std::io::Write as _;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{Notify, watch};

const TIMEOUT: Duration = Duration::from_secs(10);
const RETRY: Duration = Duration::from_secs(5);
/// Between one lobby's announces: how soon the engine knows a player who was just given a seat.
const ANNOUNCE_SECONDS: u32 = 2;
const ANSWER_MAX: u64 = 16 * 1024;

/// What standard input says.
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Start {
    /// The server's base URL, as the launcher reaches it.
    server: String,
    session_id: String,
    session_key: String,
    game: String,
}

/// A line of standard output.
#[derive(serde::Serialize)]
struct Note {
    /// `ready` (friends can reach this PC), `waiting` or `ended`.
    state: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    reason: Option<String>,
}

fn note(state: &'static str, reason: Option<String>) {
    let mut out = std::io::stdout().lock();
    let line = serde_json::to_string(&Note { state, reason }).unwrap_or_default();
    let _ = writeln!(out, "{line}").and_then(|()| out.flush());
}

/// The role; the exit code.
pub fn main(args: &[String]) -> i32 {
    use fi_protocol::server::{EXIT_BAD_ARGUMENTS, EXIT_INTERNAL, EXIT_STOPPED};
    if !args.is_empty() {
        eprintln!("forzamp-server: private-host takes no arguments");
        return EXIT_BAD_ARGUMENTS;
    }
    crate::logs::init();
    let mut line = String::new();
    let start = std::io::stdin()
        .read_line(&mut line)
        .ok()
        .and_then(|_| serde_json::from_str::<Start>(&line).ok())
        .filter(|s| fi_identity::origin_ok(&s.server));
    let Some(start) = start else {
        eprintln!("forzamp-server: private-host needs its start line on standard input");
        return EXIT_BAD_ARGUMENTS;
    };
    let Ok(runtime) = tokio::runtime::Runtime::new() else {
        return EXIT_INTERNAL;
    };
    let folder = match Folder::make() {
        Ok(f) => f,
        Err(e) => {
            tracing::error!(error = %e, "no temporary folder");
            return EXIT_INTERNAL;
        }
    };
    let stop = Arc::new(Notify::new());
    let closed = stop.clone();
    std::thread::spawn(move || {
        let _ = std::io::copy(&mut std::io::stdin(), &mut std::io::sink());
        closed.notify_one();
    });
    let code = runtime.block_on(async {
        let mut running = None;
        let code = tokio::select! {
            r = run(&start, &folder.0, &mut running) => match r {
                Ok(reason) => {
                    note("ended", Some(reason));
                    EXIT_STOPPED
                }
                Err(e) => {
                    tracing::error!(error = %e, "this PC cannot run private lobbies");
                    note("ended", Some("failed".into()));
                    EXIT_INTERNAL
                }
            },
            () = stop.notified() => EXIT_STOPPED,
        };
        if let Some(r) = running {
            r.end().await;
        }
        code
    });
    // the blocking calls in flight have their own time limits
    runtime.shutdown_timeout(Duration::from_secs(1));
    code
}

/// A folder of this run's own, gone with it.
struct Folder(PathBuf);

impl Folder {
    fn make() -> std::io::Result<Self> {
        sweep();
        let id = uuid::Uuid::new_v4().simple().to_string();
        let path = std::env::temp_dir().join(format!("forzamp-host-{}", &id[..12]));
        std::fs::create_dir(&path)?;
        Ok(Self(path))
    }
}

/// Removes what runs that were killed left behind, a day old at least.
fn sweep() {
    let Ok(entries) = std::fs::read_dir(std::env::temp_dir()) else {
        return;
    };
    for e in entries.flatten() {
        let old = e
            .metadata()
            .and_then(|m| m.modified())
            .is_ok_and(|t| t.elapsed().is_ok_and(|d| d > Duration::from_secs(86_400)));
        if old && e.file_name().to_string_lossy().starts_with("forzamp-host-") {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// What an offer came to.
enum Answer {
    Pass(HostPass),
    /// Never, for this session or on this server.
    No(String),
    Later,
}

struct Client {
    agent: ureq::Agent,
    url: String,
    key: String,
    game: String,
}

impl Client {
    fn offer(&self, offer: &HostOffer) -> Answer {
        let sent = self
            .agent
            .put(&self.url)
            .header("Authorization", format!("Bearer {}", self.key))
            .header(fi_protocol::headers::LOBBY_GAME, &self.game)
            .header("Content-Type", "application/json")
            .send(serde_json::to_vec(offer).unwrap_or_default());
        let Ok(mut answer) = sent else {
            return Answer::Later;
        };
        let status = answer.status().as_u16();
        let body = answer
            .body_mut()
            .with_config()
            .limit(ANSWER_MAX)
            .read_to_vec()
            .unwrap_or_default();
        match status {
            200 => serde_json::from_slice(&body).map_or(Answer::Later, Answer::Pass),
            400..=499 if status != 408 && status != 429 => {
                let code = serde_json::from_slice::<serde_json::Value>(&body)
                    .ok()
                    .and_then(|v| v["error"]["code"].as_str().map(str::to_owned));
                Answer::No(code.unwrap_or_else(|| format!("HTTP {status}")))
            }
            _ => Answer::Later,
        }
    }
}

/// The running half of one pass.
struct Running {
    pass: HostPass,
    edge: tokio::task::JoinHandle<()>,
    told: tokio::task::JoinHandle<()>,
    engine: tokio::task::JoinHandle<()>,
    stop_engine: Arc<Notify>,
}

impl Running {
    async fn end(self) {
        self.stop_engine.notify_one();
        self.edge.abort();
        self.told.abort();
        let _ = self.edge.await;
        let _ = tokio::time::timeout(Duration::from_secs(8), self.engine).await;
    }
}

/// Runs until the server says no; why.
async fn run(
    start: &Start,
    folder: &Path,
    running: &mut Option<Running>,
) -> Result<String, String> {
    let key_file = folder.join("agent.key");
    fi_lobby::config::ensure_key("agent.key", &key_file, None, true).map_err(|e| e.0)?;
    let public_key = crate::host::key_public(&key_file)?;
    let engine_port = std::net::UdpSocket::bind((Ipv4Addr::LOCALHOST, 0))
        .and_then(|s| s.local_addr())
        .map_err(|e| e.to_string())?
        .port();
    let first = edge::bind(0).map_err(|e| e.to_string())?;
    let port = first.local_addr().map_err(|e| e.to_string())?.port();
    let mut socket = Some(first);
    let client = Arc::new(Client {
        agent: ureq::Agent::config_builder()
            .http_status_as_error(false)
            .max_redirects(0)
            .timeout_global(Some(TIMEOUT))
            .user_agent(format!("forzamp-server/{}", crate::VERSION))
            .build()
            .into(),
        url: format!(
            "{}/seat/v1/sessions/{}/host",
            start.server, start.session_id
        ),
        key: start.session_key.clone(),
        game: start.game.clone(),
    });
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    note("waiting", None);
    loop {
        let offer = HostOffer {
            public_key: fi_auth::b64::std_encode(&public_key),
            engine_port,
            port,
            lan: crate::host::lan_address(IpAddr::V4(Ipv4Addr::UNSPECIFIED))
                .into_iter()
                .collect(),
        };
        let asking = client.clone();
        let answer = tokio::task::spawn_blocking(move || asking.offer(&offer))
            .await
            .unwrap_or(Answer::Later);
        let pass = match answer {
            Answer::Pass(p) => p,
            Answer::No(code) => return Ok(code),
            Answer::Later => {
                tokio::time::sleep(RETRY).await;
                continue;
            }
        };
        let wait = Duration::from_millis(pass.refresh_ms.clamp(1_000, 60_000));
        // a server that restarted gives a new pass: the lobbies of the old one are gone
        if running.as_ref().is_none_or(|r| r.pass != pass) {
            if let Some(old) = running.take() {
                old.end().await;
            }
            let relay = address_of(&pass.relay).await;
            let (Some(relay), Some(host), Some(key)) = (
                relay,
                decoded::<16>(&pass.host_id),
                decoded::<32>(&pass.tunnel_key),
            ) else {
                tracing::warn!("the relay's address is not known");
                tokio::time::sleep(RETRY).await;
                continue;
            };
            let public = match socket.take() {
                Some(s) => s,
                None => edge::bind(port).map_err(|e| e.to_string())?,
            };
            let (address, mut seen) = watch::channel(None::<SocketAddr>);
            let edge = tokio::spawn(edge::run(
                public,
                edge::Config {
                    relay,
                    host,
                    key,
                    engine: SocketAddr::from((Ipv4Addr::LOCALHOST, engine_port)),
                },
                address,
            ));
            let told = tokio::spawn(async move {
                while seen.changed().await.is_ok() {
                    let here = seen.borrow_and_update().is_some();
                    note(if here { "ready" } else { "waiting" }, None);
                }
            });
            let stop_engine = Arc::new(Notify::new());
            let engine = tokio::spawn(crate::engine::supervise(
                crate::engine::EngineArgs {
                    exe: exe.clone(),
                    server_url: start.server.clone(),
                    vm_id: pass.vm_id.clone(),
                    any_http: true,
                    announce_seconds: Some(ANNOUNCE_SECONDS),
                    key_file: key_file.clone(),
                    bind: format!("127.0.0.1:{engine_port}"),
                    control: folder.join("engine.sock"),
                    activities: fi_lobby::hub::private_activity(&start.game)
                        .into_iter()
                        .collect(),
                    max_worlds: 2,
                    catalog: None,
                },
                stop_engine.clone(),
            ));
            *running = Some(Running {
                pass,
                edge,
                told,
                engine,
                stop_engine,
            });
        }
        tokio::time::sleep(wait).await;
    }
}

fn decoded<const N: usize>(text: &str) -> Option<[u8; N]> {
    fi_auth::b64::std_decode(text)?.try_into().ok()
}

/// `host:port` resolved, IPv4 first: that is where most routers map.
async fn address_of(text: &str) -> Option<SocketAddr> {
    let all: Vec<SocketAddr> = tokio::net::lookup_host(text).await.ok()?.collect();
    all.iter()
        .find(|a| a.is_ipv4())
        .or_else(|| all.first())
        .copied()
}
