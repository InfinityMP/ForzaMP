//! `forzamp-server [host]` (SERVER.md §6): the start order, the console, the `ready` line, the
//! stop. Logs and the console go to standard error; standard output carries the `ready` line only.
//!
//! Order: arguments (2) → the data folder and `server.lock` (4) → `server.toml` (2 when it does
//! not parse) → keys and the management token (4) → game data (a game that fails is skipped,
//! never an exit: SERVER.md §4.2, M1b) → the registry (4 when newer than this build) → the game
//! store (4) → the purge of retired players' game rows (4) → TCP and UDP `port` (3) → the engine
//! child (none without a served game) → LAN discovery → UPnP (its own thread, never waited for)
//! → `run.json` → the console text → the `ready` line. Then serve until
//! Ctrl-C, `SIGTERM` or `POST /admin/v1/stop|restart`: requests answer 503 `SHUTTING_DOWN`,
//! lobbies end, the engine is stopped, LAN discovery closes, the UPnP mappings are removed, the
//! store checkpoints, `run.json` is removed, exit 0
//! (restart: then a detached copy starts with the same arguments, SERVER.md §8).

use crate::cli::HostArgs;
use crate::data::{self, Folder};
use crate::settings::{ServerToml, Value};
use fi_lobby::clock::{Clock, SystemClock};
use fi_lobby::config::{ClientAddress, Keys, Settings};
use fi_protocol::server::{
    EXIT_BAD_ARGUMENTS, EXIT_DATA_UNUSABLE, EXIT_INTERNAL, EXIT_PORT_BUSY, EXIT_STOPPED,
    PORT_DEFAULT, READY_EVENT, Ready,
};
use std::io::Write as _;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;

fn say(line: &str) {
    let mut e = std::io::stderr().lock();
    let _ = writeln!(e, "{line}");
}

/// The first-start console line about the management token (SERVER.md §6 step 4): where the file
/// is and how to read it, never the token itself (OD-254 M1 follow-up).
pub fn token_notice(file: &std::path::Path) -> String {
    let show = if cfg!(windows) { "type" } else { "cat" };
    format!(
        "Management token: kept in {path} (made now; read it with: {show} \"{path}\"). Keep that file private.",
        path = file.display()
    )
}

fn fail(code: i32, line: &str) -> i32 {
    say(&format!("forzamp-server: {line}"));
    code
}

/// The address a LAN player types: the interface the default route leaves by (a UDP `connect`
/// sends nothing), else the bind address, else none.
pub fn lan_address(bind: IpAddr) -> Option<IpAddr> {
    if !bind.is_unspecified() {
        return Some(bind);
    }
    let probe = std::net::UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    probe.connect((Ipv4Addr::new(10, 255, 255, 255), 9)).ok()?;
    let ip = probe.local_addr().ok()?.ip();
    (!ip.is_unspecified() && !ip.is_loopback()).then_some(ip)
}

fn logging() {
    // The one emit point (SERVER.md §14): standard error and the management API's ring.
    crate::logs::init();
}

/// Runs the server; the exit code.
pub fn run(args: HostArgs) -> i32 {
    logging();
    let folder = match data::open(args.data.as_deref()) {
        Ok(f) => f,
        Err(e) => return fail(EXIT_DATA_UNUSABLE, &e),
    };
    if let Err(e) = folder.engine_socket_fits() {
        return fail(EXIT_DATA_UNUSABLE, &e);
    }
    let lock = match data::lock(&folder) {
        Ok(l) => l,
        Err(e) => return fail(EXIT_DATA_UNUSABLE, &e),
    };
    let existed = folder.server_toml().exists();
    let mut toml = match ServerToml::read(&folder.server_toml()) {
        Ok(t) => t.unwrap_or_default(),
        Err(e) => return fail(EXIT_BAD_ARGUMENTS, &e),
    };
    // Keys removed in M1b (SERVER.md §5): ignored, named once, dropped at the next write.
    for k in &toml.retired {
        say(&format!(
            "server.toml: {k} is no longer a setting (there is no server directory); it is ignored."
        ));
    }
    // ADMIN_API.md §3 clarification 4: `--name` names a new server only.
    let name_ignored = args.name.is_some() && existed;
    if !existed && let Some(n) = &args.name {
        toml.values.insert("name".into(), Value::Text(n.clone()));
    }
    let made = match data::ensure_keys(&folder) {
        Ok(m) => m,
        Err(e) => return fail(EXIT_DATA_UNUSABLE, &e.0),
    };
    let settings = match resolve(&args, &toml, name_ignored) {
        Ok(s) => s,
        Err(e) => return fail(EXIT_BAD_ARGUMENTS, &e),
    };
    // Game data (SERVER.md §4).
    let mut lines = Vec::new();
    let only = settings.only_games.clone();
    let crate::gamedata::Resolution {
        games,
        keep,
        reasons,
        ..
    } = crate::gamedata::resolve_games(
        &folder,
        &args.game_dirs,
        &toml.games,
        only.as_deref(),
        &mut lines,
    );
    for l in &lines {
        say(l);
    }
    let refused = refused_with(&games, &reasons, only.as_deref());
    if keep != toml.games || !existed || !toml.retired.is_empty() {
        toml.games = keep;
        if data::write_private(&folder.server_toml(), &toml.render()).is_err() {
            return fail(EXIT_DATA_UNUSABLE, "server.toml cannot be written");
        }
    }
    // The registry: refused when newer than this build (SERVER.md §12).
    match fi_registry::Registry::file_schema(&folder.registry()) {
        Ok(v) if v > fi_registry::SCHEMA_VERSION => {
            return fail(
                EXIT_DATA_UNUSABLE,
                &format!(
                    "registry.sqlite is schema {v}, this server knows up to {}: use a newer forzamp-server",
                    fi_registry::SCHEMA_VERSION
                ),
            );
        }
        Ok(_) => {}
        Err(_) => return fail(EXIT_DATA_UNUSABLE, "registry.sqlite is not a registry"),
    }
    let registry = match fi_registry::Registry::open(&folder.registry()) {
        Ok(r) => r,
        Err(_) => return fail(EXIT_DATA_UNUSABLE, "registry.sqlite cannot be opened"),
    };
    let keys = match load_keys(&folder) {
        Ok(k) => k,
        Err(e) => return fail(EXIT_DATA_UNUSABLE, &e),
    };
    let host_key = match public_key(&folder, "host.key") {
        Ok(k) => fi_auth::b64::std_encode(&k),
        Err(e) => return fail(EXIT_DATA_UNUSABLE, &e),
    };
    let plane = match crate::game::GamePlane::open(&folder.game(), &games) {
        Ok(p) => Arc::new(p),
        Err(e) => return fail(EXIT_DATA_UNUSABLE, &format!("game.sqlite: {e}")),
    };
    // The game rows of every retired XUID, before anyone is served (DESIGN.md §7.3).
    if let Err(e) = crate::game::finish_erasures(&registry, &plane) {
        return fail(EXIT_DATA_UNUSABLE, &format!("game.sqlite: {e}"));
    }
    let runtime = match tokio::runtime::Runtime::new() {
        Ok(r) => r,
        Err(_) => return fail(EXIT_INTERNAL, "the runtime cannot start"),
    };
    let stored = crate::admin_api::Stored {
        lan_discovery: settings.lan_discovery,
    };
    let mut settings = settings;
    settings.lobby.host_key = Some(host_key);
    let (code, restart) = runtime.block_on(serve(
        folder,
        settings,
        registry,
        keys,
        plane,
        games,
        made,
        name_ignored,
        (stored, refused),
    ));
    if restart {
        // The data folder and the ports are free before the copy starts (SERVER.md §8).
        drop(lock);
        runtime.shutdown_background();
        respawn();
    }
    code
}

/// `status.gamesRefused` (ADMIN_API.md §4.1): every catalog game not served, and why; a game
/// left out by the `games` setting is not listed. A game with a folder given or stored is
/// `build_failed` here; the start knows the precise reason ([`refused_with`]).
pub fn refused_games(
    served: &std::collections::BTreeMap<String, std::path::PathBuf>,
    given: &std::collections::BTreeMap<String, std::path::PathBuf>,
    stored: &std::collections::BTreeMap<String, String>,
    only: Option<&[String]>,
) -> Vec<fi_protocol::admin::GameRefused> {
    let reasons: std::collections::BTreeMap<String, &'static str> = given
        .keys()
        .chain(stored.keys())
        .map(|g| (g.clone(), "build_failed"))
        .collect();
    refused_with(served, &reasons, only)
}

/// `status.gamesRefused` (SERVER.md §4.2): every catalog game not served (within the `games`
/// setting), with the reason its folder failed (`no_folder`, `title_mismatch`, `build_failed`),
/// `not_served_by_build`, or `no_folder` when no folder is known. A game served from an earlier
/// build although its folder failed is served, so not listed.
pub fn refused_with(
    served: &std::collections::BTreeMap<String, std::path::PathBuf>,
    reasons: &std::collections::BTreeMap<String, &'static str>,
    only: Option<&[String]>,
) -> Vec<fi_protocol::admin::GameRefused> {
    fi_protocol::seat::GAMES
        .iter()
        .filter(|g| !served.contains_key(**g))
        .filter(|g| only.is_none_or(|o| o.iter().any(|x| x == **g)))
        .map(|g| {
            let reason = if !crate::gamedata::SERVED.contains(g) {
                "not_served_by_build"
            } else {
                reasons.get(*g).copied().unwrap_or("no_folder")
            };
            fi_protocol::admin::GameRefused {
                game: (*g).to_owned(),
                reason: reason.into(),
            }
        })
        .collect()
}

/// `POST /admin/v1/restart` after the drain (SERVER.md §8): under systemd (`INVOCATION_ID` set)
/// the unit starts the server again; otherwise a detached copy of this file starts with the same
/// arguments once this process has released the data folder and the ports.
fn respawn() {
    if std::env::var_os("INVOCATION_ID").is_some() {
        say("ForzaMP server restarting: the service manager starts it again.");
        return;
    }
    let Ok(exe) = std::env::current_exe() else {
        say("ForzaMP server stopped; restart it by hand (its file cannot be found).");
        return;
    };
    let mut c = std::process::Command::new(exe);
    c.args(std::env::args_os().skip(1))
        .stdin(std::process::Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        c.process_group(0);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP.
        c.creation_flags(0x0000_0008 | 0x0000_0200);
    }
    match c.spawn() {
        Ok(_) => say("ForzaMP server restarting."),
        Err(_) => say("ForzaMP server stopped; the restart failed, start it again by hand."),
    }
}

/// The settings after flags, `server.toml` and defaults.
pub struct Resolved {
    /// The seat service's settings.
    pub lobby: Settings,
    /// `port`.
    pub port: u16,
    /// `max_lobbies`; `None`: no lobby count limit (`-1`, the default).
    pub max_lobbies: Option<u32>,
    /// The `games` setting, when set.
    pub only_games: Option<Vec<String>>,
    /// The `upnp` setting (SERVER.md §7.1).
    pub upnp: bool,
    /// `lan_discovery_port` (SERVER.md §11).
    pub lan_port: u16,
    /// `lan_discovery` (`--no-lan-discovery` turns it off).
    pub lan_discovery: bool,
    /// The listing in a Beholder directory; `None`: not listed.
    pub listing: Option<crate::announce::Listing>,
}

/// Flags over `server.toml` over the defaults (SERVER.md §5); `Err` is exit 2. `check` resolves
/// the same way.
pub(crate) fn resolve(
    args: &HostArgs,
    toml: &ServerToml,
    _name_ignored: bool,
) -> Result<Resolved, String> {
    let name = toml.text("name").unwrap_or("ForzaMP").to_owned();
    if !crate::settings::name_ok(&name) {
        return Err("server.toml name: 1-48 characters".into());
    }
    let port = match args.port {
        Some(p) => p,
        None => match toml.int("port") {
            Some(p) => u16::try_from(p)
                .ok()
                .filter(|p| *p > 0)
                .ok_or("server.toml port: 1-65535")?,
            None => PORT_DEFAULT,
        },
    };
    let bind_ip: IpAddr = match args.bind {
        Some(b) => b,
        None => match toml.text("bind") {
            Some(b) => b.parse().map_err(|_| "server.toml bind: an IP address")?,
            None => IpAddr::V4(Ipv4Addr::UNSPECIFIED),
        },
    };
    let bind = SocketAddr::new(bind_ip, port);
    let capacity = match args.capacity {
        Some(c) => c,
        None => match toml.int("capacity") {
            Some(c) => u32::try_from(c)
                .ok()
                .filter(|c| (1..=fi_protocol::seat::CAPACITY_MAX).contains(c))
                .ok_or("server.toml capacity: 1-1000")?,
            None => fi_protocol::seat::CAPACITY_DEFAULT,
        },
    };
    let public_endpoint = args
        .public_address
        .clone()
        .or_else(|| toml.text("public_address").map(str::to_owned));
    if public_endpoint
        .as_deref()
        .is_some_and(|p| !crate::settings::public_address_ok(p))
    {
        return Err("server.toml public_address: host[:port]".into());
    }
    let mode = args
        .client_address
        .clone()
        .or_else(|| toml.text("client_address").map(str::to_owned));
    let client_address = match mode.as_deref() {
        None | Some("peer") => ClientAddress::Peer,
        Some(m) => fi_lobby::config::client_address_mode(Some(m), &bind)
            .map_err(|e| e.0.replace("FI_LOBBY_CLIENT_ADDRESS", "client_address"))?,
    };
    let trusted_proxies = fi_lobby::config::trusted_proxies(toml.text("trusted_proxies"))
        .map_err(|_| "server.toml trusted_proxies: 1-32 addresses or CIDR prefixes")?;
    let only_games = match &args.games {
        Some(g) => Some(g.clone()),
        None => match toml.text("games") {
            Some(g) => Some(crate::settings::game_list(g).ok_or("server.toml games: fh2")?),
            None => None,
        },
    };
    let max_lobbies = crate::settings::max_lobbies(toml.int("max_lobbies"))?;
    let upnp = !args.no_upnp && toml.bool("upnp").unwrap_or(true);
    let lan_port = crate::settings::lan_discovery_port(toml.int("lan_discovery_port"))?;
    let lan_discovery = !args.no_lan_discovery && toml.bool("lan_discovery").unwrap_or(true);
    let listing = crate::announce::Listing::from_toml(toml)?;
    let identity = crate::settings::identity(toml, public_endpoint.as_deref(), port)?;
    let lobby = Settings {
        client_address,
        trusted_proxies,
        name,
        capacity,
        public_endpoint,
        udp_port: port,
        relay_port: crate::settings::relay_port(toml.int("relay_port"))?,
        games: Vec::new(),
        features: vec!["queue".into()],
        bind,
        identity,
        ..Settings::default()
    };
    Ok(Resolved {
        lobby,
        port,
        max_lobbies,
        only_games,
        upnp,
        lan_port,
        lan_discovery,
        listing,
    })
}

fn load_keys(folder: &Folder) -> Result<Keys, String> {
    use fi_registry::secrets::IpHashKey;
    let ip_key = IpHashKey::from_file(&folder.key("ip-hash.key"))
        .map_err(|_| "keys/ip-hash.key cannot be read")?;
    let grant_text = std::fs::read_to_string(folder.key("grant-signing.key"))
        .map_err(|_| "keys/grant-signing.key cannot be read")?;
    let grant = fi_auth::keys::SigningKeys::parse("keys/grant-signing.key", grant_text.trim())
        .map_err(|_| "keys/grant-signing.key is malformed")?;
    Ok(Keys { ip_key, grant })
}

/// The Ed25519 public key of `keys/<name>` (standard base64 of the 32-byte seed): the agent's
/// (`agent.key`) and the server's recognition key (`host.key`, SERVER.md §3.1).
pub fn public_key(folder: &Folder, name: &str) -> Result<[u8; 32], String> {
    key_public(&folder.key(name)).map_err(|e| format!("keys/{name} {e}"))
}

/// The Ed25519 public key of a seed file.
pub(crate) fn key_public(file: &std::path::Path) -> Result<[u8; 32], String> {
    let text = std::fs::read_to_string(file).map_err(|_| "cannot be read")?;
    let seed: [u8; 32] = fi_auth::b64::std_decode(text.trim())
        .and_then(|b| b.try_into().ok())
        .ok_or("is malformed")?;
    Ok(ed25519_dalek::SigningKey::from_bytes(&seed)
        .verifying_key()
        .to_bytes())
}

#[allow(clippy::too_many_arguments)]
async fn serve(
    folder: Folder,
    mut resolved: Resolved,
    registry: fi_registry::Registry,
    keys: Keys,
    plane: Arc<crate::game::GamePlane>,
    games: std::collections::BTreeMap<String, std::path::PathBuf>,
    made: data::Made,
    name_ignored: bool,
    (stored, refused): (
        crate::admin_api::Stored,
        Vec<fi_protocol::admin::GameRefused>,
    ),
) -> (i32, bool) {
    let port = resolved.port;
    let bind = resolved.lobby.bind;
    let listener = match tokio::net::TcpListener::bind(bind).await {
        Ok(l) => l,
        Err(_) => {
            return (
                fail(EXIT_PORT_BUSY, &format!("TCP port {port} is busy")),
                false,
            );
        }
    };
    // The engine binds UDP `port`; refuse a busy one before it starts (exit 3, SERVER.md §2).
    match std::net::UdpSocket::bind(bind) {
        Ok(s) => drop(s),
        Err(_) => {
            return (
                fail(EXIT_PORT_BUSY, &format!("UDP port {port} is busy")),
                false,
            );
        }
    }
    // The relay is an extra: without its port private lobbies run on this server.
    let relay_socket = resolved.lobby.relay_port.and_then(|p| {
        std::net::UdpSocket::bind(SocketAddr::new(bind.ip(), p))
            .inspect_err(|_| say(&format!("The relay is off: UDP port {p} is busy.")))
            .ok()
    });
    if relay_socket.is_none() {
        resolved.lobby.relay_port = None;
    }
    let lan = lan_address(bind.ip());
    // The engine's endpoint the free-roam documents name (M1: the LAN address, or
    // `public_address`; players reach the server at the same address, SERVER.md §8a "M1").
    let engine_endpoint = resolved
        .lobby
        .public_endpoint
        .as_deref()
        .and_then(|p| match p.parse::<SocketAddr>() {
            Ok(a) => Some(a),
            Err(_) => p.parse::<IpAddr>().ok().map(|ip| SocketAddr::new(ip, port)),
        })
        .or_else(|| lan.map(|ip| SocketAddr::new(ip, port)))
        .unwrap_or_else(|| SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), port));
    let agent_key = match public_key(&folder, "agent.key") {
        Ok(k) => k,
        Err(e) => return (fail(EXIT_DATA_UNUSABLE, &e), false),
    };
    resolved.lobby.games = games.keys().cloned().collect();
    resolved.lobby.agents = vec![fi_lobby::routes::agent::AgentHost {
        vm_id: crate::engine::VM_ID.into(),
        key: agent_key,
        endpoint: engine_endpoint,
        name: resolved.lobby.name.clone(),
        max_lobbies: resolved.max_lobbies,
        region: None,
        owner: None,
    }];
    if folder.privacy().is_file() {
        match fi_lobby::seat::privacy::Policy::from_file(&folder.privacy()) {
            Ok(p) => resolved.lobby.privacy = p,
            Err(_) => return (fail(EXIT_DATA_UNUSABLE, "privacy.md cannot be read"), false),
        }
    }
    let clock: Arc<dyn Clock> = Arc::new(SystemClock);
    let started_at = clock.now_ms() / 1000;
    let limits = fi_lobby::serve::Limits::new(fi_lobby::serve::MAX_CONNECTIONS, &resolved.lobby);
    let served: Vec<String> = resolved.lobby.games.clone();
    let capacity = resolved.lobby.capacity;
    let host_key = resolved.lobby.host_key.clone().unwrap_or_default();
    let features = resolved.lobby.features.clone();
    let lobby = fi_lobby::App::new(registry, keys, resolved.lobby, clock);
    let node = crate::Node {
        lobby: lobby.clone(),
        game: plane.clone(),
    };
    let admin = crate::admin_api::Admin::new(
        node.clone(),
        folder.clone(),
        crate::admin_api::StartInfo {
            started_at: u64::try_from(started_at).unwrap_or(0),
            http: port,
            udp: port,
            games_refused: refused,
        },
        stored,
    );
    let router = crate::serve_router(node.clone(), admin.clone());
    // The deadlines (presences, seats, lobbies) every second.
    let ticker = lobby.clone();
    tokio::spawn(async move {
        let mut every = tokio::time::interval(std::time::Duration::from_secs(1));
        loop {
            every.tick().await;
            ticker.tick();
        }
    });
    // The periodic tasks (DESIGN.md §7.5): retention, expiry, checkpoints, the daily backup.
    let tasks = crate::tasks::Tasks::new(
        node.clone(),
        folder.clone(),
        lobby.now(),
        std::time::Duration::from_secs(60),
    )
    .spawn();
    // Whether the players here may still play, says the Identity Provider.
    let watching = tokio::spawn(lobby.clone().watch_players());
    let stop_relay = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let relay = relay_socket.zip(lobby.relay()).and_then(|(socket, relay)| {
        let stop = stop_relay.clone();
        std::thread::Builder::new()
            .name("relay".into())
            .spawn(move || {
                fi_link::relay::serve(&socket, relay, &|| {
                    stop.load(std::sync::atomic::Ordering::Relaxed)
                });
            })
            .ok()
    });
    // The engine child (M1: the agent role).
    let stop_engine = Arc::new(tokio::sync::Notify::new());
    let exe = std::env::current_exe().unwrap_or_else(|_| "forzamp-server".into());
    let catalog = toml_catalog(&folder);
    // Each served game's own official activities (its GameRules); FM5's `race` is the spare its
    // private create turns into a private lobby (CR-S99 §5, CR-S174).
    let (activities, spares) = crate::engine::activities_of(&served, catalog.is_some());
    let engine_args = crate::engine::EngineArgs {
        exe,
        server_url: format!("http://127.0.0.1:{port}"),
        vm_id: crate::engine::VM_ID.into(),
        any_http: false,
        announce_seconds: Some(crate::engine::ANNOUNCE_SECONDS),
        key_file: folder.key("agent.key"),
        bind: SocketAddr::new(bind.ip(), port).to_string(),
        control: folder.engine_socket(),
        max_worlds: crate::engine::max_worlds(resolved.max_lobbies, capacity, spares),
        activities,
        catalog,
    };
    let engine = if !engine_args.activities.is_empty() {
        Some(tokio::spawn(crate::engine::supervise(
            engine_args,
            stop_engine.clone(),
        )))
    } else {
        None
    };
    // LAN discovery (SERVER.md §11), then UPnP (§7.1) on its own thread.
    let discovery = crate::lan::Lan::new(resolved.lan_port, {
        let (lobby, host_key, features) = (lobby.clone(), host_key.clone(), features.clone());
        let bind = match bind.ip() {
            IpAddr::V4(v4) if !v4.is_unspecified() => Some(v4),
            _ => None,
        };
        Arc::new(move || {
            let counts = lobby.seat_counts();
            crate::lan::Facts {
                name: lobby.name(),
                host_key: host_key.clone(),
                http_port: port,
                udp_port: port,
                games: lobby.settings().games.clone(),
                players: counts.seated,
                capacity: counts.total,
                queued: counts.queued,
                features: features.clone(),
                bind,
            }
        })
    });
    if admin.lan_discovery() && discovery.set(true).is_none() {
        say(&format!(
            "LAN discovery is off: UDP port {} is busy.",
            resolved.lan_port
        ));
    }
    let upnp = if resolved.upnp {
        crate::upnp::Upnp::start(crate::upnp::Config {
            relay: lobby.settings().relay_port,
            ..crate::upnp::Config::new(port)
        })
    } else {
        crate::upnp::Upnp::off(port)
    };
    // Players elsewhere reach the server at the address the router gave it.
    let (reached, mapped) = (lobby.clone(), upnp.clone());
    tokio::spawn(async move {
        let mut every = tokio::time::interval(std::time::Duration::from_secs(5));
        loop {
            every.tick().await;
            reached.set_external(mapped.external());
        }
    });
    admin.attach(crate::admin_api::Network {
        lan: discovery.clone(),
        upnp: upnp.clone(),
    });
    // The directory listing, once the port is bound.
    let announcer = match resolved.listing.take() {
        Some(l) => match crate::announce::Announcer::new(&folder, l) {
            Ok(a) => Some(Arc::new(a)),
            Err(e) => return (fail(EXIT_DATA_UNUSABLE, &e), false),
        },
        None => None,
    };
    let announcing = announcer.clone().map(|a| {
        let lobby = lobby.clone();
        a.spawn(move || {
            let counts = lobby.seat_counts();
            crate::announce::Facts {
                name: lobby.name(),
                players: counts.seated,
                capacity: counts.total,
                queued: counts.queued,
                games: lobby.settings().games.clone(),
            }
        })
    });
    if data::write_run(&folder, port, port, &lobby.epoch(), started_at).is_err() {
        return (
            fail(EXIT_DATA_UNUSABLE, "run.json cannot be written"),
            false,
        );
    }
    // The console (SERVER.md §6 step 4; English here, pt-BR with M4).
    match lan {
        Some(ip) => say(&format!(
            "ForzaMP server is up. Share this address with players on your network: http://{}",
            SocketAddr::new(ip, port)
        )),
        None => say(&format!(
            "ForzaMP server is up on port {port} (no network address found; players on this PC use http://127.0.0.1:{port})."
        )),
    }
    if served.is_empty() {
        say(
            "No game data: identity and friends work; add a game with --game-dir fh2=<the game's Mount folder>.",
        );
    } else {
        say(&format!("Games served: {}.", served.join(", ")));
    }
    if !resolved.upnp {
        say(&format!(
            "UPnP is off: to play over the internet, forward TCP and UDP {port} to this PC and set public_address in server.toml to the address players use."
        ));
    }
    if let Some(a) = &announcer {
        say(&format!(
            "This server is listed in the server directory. Its key there: {}",
            a.public_key()
        ));
    }
    say(&format!(
        "Players sign in at {}.",
        lobby.settings().identity.issuer
    ));
    say(&format!("Data folder: {}", folder.dir.display()));
    if made.token.is_some() {
        say(&token_notice(&folder.admin_token()));
    }
    if name_ignored {
        say("--name was ignored: this server already has a name in server.toml.");
    }
    let ready = Ready {
        event: READY_EVENT.into(),
        pid: std::process::id(),
        http: port,
        udp: port,
        data_dir: folder.dir.to_string_lossy().into_owned(),
        version: crate::VERSION.into(),
        protocol: fi_protocol::seat::PROTOCOL,
        games: served,
        host_key,
        name_ignored: name_ignored.then_some(true),
    };
    {
        let mut out = std::io::stdout().lock();
        let _ = writeln!(out, "{}", serde_json::to_string(&ready).unwrap_or_default());
        let _ = out.flush();
    }
    tracing::info!(boot_id = %lobby.epoch(), "serving");
    let shutdown = async {
        #[cfg(unix)]
        {
            let mut term =
                tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).ok();
            tokio::select! {
                _ = tokio::signal::ctrl_c() => {}
                _ = async {
                    match term.as_mut() {
                        Some(t) => { t.recv().await; }
                        None => std::future::pending::<()>().await,
                    }
                } => {}
                () = admin.stop_requested() => {}
            }
        }
        #[cfg(not(unix))]
        {
            tokio::select! {
                _ = tokio::signal::ctrl_c() => {}
                () = admin.stop_requested() => {}
            }
        }
        // The same drain for a signal and the stop route (SERVER.md §8).
        admin.begin_drain();
        tracing::info!("stopping");
    };
    fi_lobby::serve::run(listener, router, limits, shutdown).await;
    tasks.abort();
    watching.abort();
    if let Some(t) = announcing {
        // An announce on its way ends first, or it would put the listing back.
        t.abort();
        let _ = t.await;
    }
    if let Some(a) = announcer {
        let _ = tokio::task::spawn_blocking(move || a.withdraw()).await;
    }
    stop_engine.notify_waiters();
    stop_engine.notify_one();
    if let Some(e) = engine {
        let _ = tokio::time::timeout(std::time::Duration::from_secs(8), e).await;
    }
    stop_relay.store(true, std::sync::atomic::Ordering::Relaxed);
    if let Some(r) = relay {
        let _ = tokio::task::spawn_blocking(move || r.join()).await;
    }
    discovery.set(false);
    // The mappings the server made are removed within the drain (SERVER.md §7.1, §8).
    let _ = tokio::time::timeout(
        std::time::Duration::from_secs(8),
        tokio::task::spawn_blocking(move || upnp.stop()),
    )
    .await;
    plane.checkpoint();
    if let Err(e) = lobby.registry().checkpoint_truncate() {
        tracing::warn!(error = %e, "registry.sqlite checkpoint failed");
    }
    data::remove_run(&folder);
    say("ForzaMP server stopped.");
    (EXIT_STOPPED, admin.restart_requested())
}

/// The FH2 catalog of the install stored in `server.toml` (`gamedbRC.slt`), for Road Trip.
fn toml_catalog(folder: &Folder) -> Option<std::path::PathBuf> {
    let toml = ServerToml::read(&folder.server_toml()).ok().flatten()?;
    let mount = toml.games.get("fh2")?;
    let p = std::path::Path::new(mount).join("media/stripped/gamedbRC.slt");
    p.is_file().then_some(p)
}
