//! The management API `/admin/v1` (docs/contracts/ADMIN_API.md, CR-S160, CR-S164; DESIGN §14;
//! OD-254 M2 S2): the launcher's server pages, on the server's own port.
//!
//! - **Auth (§1):** `Authorization: Bearer <admin-token>`, compared in constant time with the
//!   data folder's `admin-token`, re-read whenever its size or modification time changes (so
//!   `admin rotate-token` takes effect at the next request). Loopback is not trusted: a request
//!   from 127.0.0.1 needs the token like any other. A request with `Origin` is 403.
//! - **Limits (§2), in order:** the global lockout (100 wrong tokens in an hour → 503
//!   `ADMIN_LOCKED` for 15 minutes, right token or not), then 10 wrong tokens per keyed source in
//!   10 minutes → 429, then the token (401 `ADMIN_TOKEN`, one code for missing, malformed and
//!   wrong), then 120 requests a minute with the right token → 429. Memory only.
//! - **Routes (§4, §5):** status, version, players, kick, reset-pin, bans, reports, settings (the
//!   live keys), privacy, logs (the ring of [`crate::logs`]), backups (create, list, download;
//!   [`crate::backup`]), restart and stop.
//! - Every answer is `no-store`. No answer carries an IP address, a PIN hash, a token, a key or a
//!   path. Every action writes one audit line `{action, target, via: "api"}`: never the token, a
//!   PIN or the privacy text.

use crate::Node;
use crate::data::Folder;
use crate::settings::{ServerToml, Value};
use axum::body::Body;
use axum::extract::{ConnectInfo, Path, Query, Request, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use fi_lobby::seat::privacy::Policy;
use fi_protocol::admin::{self as adm, AdminCode};
use fi_protocol::routes::admin as r;
use fi_registry::limits::Window;
use serde::Serialize;
use serde::de::DeserializeOwned;
use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};
use tokio::sync::Notify;

/// The game store's default soft limit (DESIGN §7.6, 4 GiB; area S4's
/// `game::storefront::GAME_SOFT_LIMIT_BYTES`; `status` reports the process's current one).
pub const GAME_SOFT_LIMIT_BYTES: u64 = crate::game::storefront::GAME_SOFT_LIMIT_BYTES as u64;

/// What `status` reports that only the start knows.
#[derive(Clone, Debug)]
pub struct StartInfo {
    /// Unix seconds.
    pub started_at: u64,
    /// The TCP port.
    pub http: u16,
    /// The UDP port.
    pub udp: u16,
    /// The games not served, and why.
    pub games_refused: Vec<adm::GameRefused>,
}

/// The settings `PATCH` may touch that the seat service does not hold.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stored {
    /// `lan_discovery`.
    pub lan_discovery: bool,
}

/// The running network services the management API reports and switches (SERVER.md §7.1, §11).
pub struct Network {
    /// LAN discovery (live through `PATCH settings`).
    pub lan: Arc<crate::lan::Lan>,
    /// UPnP.
    pub upnp: Arc<crate::upnp::Upnp>,
}

/// The cached `admin-token`: the file's size and modification time, and its token when valid.
#[derive(Default)]
struct TokenFile {
    stamp: Option<(u64, SystemTime)>,
    token: Option<Vec<u8>>,
}

impl TokenFile {
    /// The current token; the file is read again when its size or modification time changed.
    /// `None` when the file is missing or malformed (then every token is wrong).
    fn current(&mut self, path: &std::path::Path) -> Option<Vec<u8>> {
        let Ok(meta) = std::fs::metadata(path) else {
            self.stamp = None;
            self.token = None;
            return None;
        };
        let stamp = (
            meta.len(),
            meta.modified().unwrap_or(SystemTime::UNIX_EPOCH),
        );
        if self.stamp != Some(stamp) {
            self.stamp = Some(stamp);
            self.token = std::fs::read(path).ok().and_then(|b| parse_token(&b));
            if self.token.is_none() {
                tracing::error!(
                    "admin-token is malformed: rotate it with forzamp-server admin rotate-token"
                );
            }
        }
        self.token.clone()
    }
}

/// The 43 base64url characters of the file, before one LF (a CRLF is accepted too).
fn parse_token(bytes: &[u8]) -> Option<Vec<u8>> {
    let t = bytes
        .strip_suffix(b"\r\n")
        .or_else(|| bytes.strip_suffix(b"\n"))
        .unwrap_or(bytes);
    (t.len() == adm::ADMIN_TOKEN_LEN
        && t.iter()
            .all(|c| c.is_ascii_alphanumeric() || *c == b'-' || *c == b'_'))
    .then(|| t.to_vec())
}

struct Limits {
    per_source: Window,
    global: Window,
    locked_until_ms: i64,
    rate: Window,
}

const SPAN: i64 = 1000;

/// The management API's state.
pub struct Admin {
    node: Node,
    folder: Folder,
    info: StartInfo,
    token: Mutex<TokenFile>,
    limits: Mutex<Limits>,
    stored: Mutex<Stored>,
    network: std::sync::OnceLock<Network>,
    logs: Arc<crate::logs::Ring>,
    draining: AtomicBool,
    restart: AtomicBool,
    stop: Notify,
}

impl Admin {
    /// The API of `node`, over the data folder `folder`.
    pub fn new(node: Node, folder: Folder, info: StartInfo, stored: Stored) -> Arc<Self> {
        let secs = |s: u64| i64::try_from(s).unwrap_or(i64::MAX);
        Arc::new(Self {
            node,
            folder,
            info,
            token: Mutex::new(TokenFile::default()),
            limits: Mutex::new(Limits {
                per_source: Window::new(
                    adm::ADMIN_WRONG_PER_SOURCE,
                    secs(adm::ADMIN_WRONG_SOURCE_SECS),
                ),
                global: Window::new(adm::ADMIN_WRONG_GLOBAL, secs(adm::ADMIN_WRONG_GLOBAL_SECS)),
                locked_until_ms: i64::MIN,
                rate: Window::new(adm::ADMIN_RATE, secs(adm::ADMIN_RATE_SECS)),
            }),
            stored: Mutex::new(stored),
            network: std::sync::OnceLock::new(),
            logs: crate::logs::global(),
            draining: AtomicBool::new(false),
            restart: AtomicBool::new(false),
            stop: Notify::new(),
        })
    }

    /// Hands over the running LAN discovery and UPnP (once, at start). Without them (the tests'
    /// in-process servers) `status` reports UPnP off and no LAN port, and `lanDiscovery` only
    /// changes the setting.
    pub fn attach(&self, network: Network) {
        let _ = self.network.set(network);
    }

    /// The `lan_discovery` setting as it stands.
    pub fn lan_discovery(&self) -> bool {
        Self::lock(&self.stored).lan_discovery
    }

    /// Whether the server drains (every request answers 503 `SHUTTING_DOWN`).
    pub fn draining(&self) -> bool {
        self.draining.load(Ordering::SeqCst)
    }

    /// The drain begins (SERVER.md §8, the stop route and the signals alike): requests answer
    /// 503 from now on and every lobby ends with the ended notice. Idempotent.
    pub fn begin_drain(&self) {
        if !self.draining.swap(true, Ordering::SeqCst) {
            self.node.lobby.drain();
        }
    }

    /// Resolves once `POST stop` or `POST restart` asked for the drain.
    pub async fn stop_requested(&self) {
        self.stop.notified().await;
    }

    /// Whether the drain was asked by `POST restart`.
    pub fn restart_requested(&self) -> bool {
        self.restart.load(Ordering::SeqCst)
    }

    fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
        m.lock().unwrap_or_else(|p| p.into_inner())
    }
}

// ---- answers -----------------------------------------------------------------------------------

/// A refusal of §6.
struct Refusal {
    code: AdminCode,
    status: Option<StatusCode>,
    message: &'static str,
    field: Option<&'static str>,
    retry_after: Option<u64>,
}

impl Refusal {
    fn new(code: AdminCode, message: &'static str) -> Self {
        Self {
            code,
            status: None,
            message,
            field: None,
            retry_after: None,
        }
    }

    /// 400 `REQUEST_INVALID {field}`: a rule.
    fn rule(field: &'static str, message: &'static str) -> Self {
        let mut r = Self::new(AdminCode::RequestInvalid, message);
        r.status = Some(StatusCode::BAD_REQUEST);
        r.field = Some(field);
        r
    }

    /// 422 `REQUEST_INVALID`: the body is not the route's JSON.
    fn shape() -> Self {
        Self::new(
            AdminCode::RequestInvalid,
            "the request body is not this route's JSON",
        )
    }

    fn storage() -> Self {
        Self::new(AdminCode::RegistryError, "the server's storage failed")
    }

    fn profile() -> Self {
        Self::new(AdminCode::ProfileNotFound, "no player has that gamertag")
    }

    fn report() -> Self {
        Self::new(AdminCode::ReportNotFound, "no such report")
    }

    fn retry(mut self, secs: u64) -> Self {
        self.retry_after = Some(secs.max(1));
        self
    }
}

impl From<fi_registry::StoreError> for Refusal {
    fn from(e: fi_registry::StoreError) -> Self {
        tracing::error!(error = %e, "registry store failed");
        Self::storage()
    }
}

impl IntoResponse for Refusal {
    fn into_response(self) -> Response {
        let status = self.status.unwrap_or_else(|| {
            StatusCode::from_u16(self.code.status()).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR)
        });
        let body = adm::AdminError {
            error: adm::AdminErrorBody {
                code: self.code.code().into(),
                message: self.message.into(),
                field: self.field.map(str::to_owned),
            },
        };
        let mut r = (status, Json(body)).into_response();
        if let Some(s) = self.retry_after
            && let Ok(v) = HeaderValue::from_str(&s.to_string())
        {
            r.headers_mut().insert(header::RETRY_AFTER, v);
        }
        r
    }
}

type Answer = Result<Response, Refusal>;

fn json<T: Serialize>(status: StatusCode, body: &T) -> Response {
    (status, Json(body)).into_response()
}

fn no_content() -> Response {
    StatusCode::NO_CONTENT.into_response()
}

/// One audit line per management action (ADMIN_API.md §5): never the token, a PIN or a text.
fn audit(action: &str, target: &str) {
    tracing::info!(action, target, via = "api", "admin action");
}

/// The whole body up to `limit` bytes: 413 over it, 400 when it did not arrive in time.
async fn read_body(body: Body, limit: usize) -> Result<axum::body::Bytes, Refusal> {
    axum::body::to_bytes(body, limit).await.map_err(|e| {
        if fi_lobby::serve::is_body_timeout(&e) {
            Refusal::rule("body", "the request body did not arrive in time")
        } else {
            Refusal::new(AdminCode::TooLarge, "the request is too large")
        }
    })
}

async fn parse<T: DeserializeOwned>(body: Body, limit: usize) -> Result<T, Refusal> {
    let bytes = read_body(body, limit).await?;
    serde_json::from_slice(&bytes).map_err(|_| Refusal::shape())
}

fn secs(ms: i64) -> u64 {
    u64::try_from(ms.max(0) / 1000).unwrap_or(0)
}

// ---- the router and its gates ------------------------------------------------------------------

/// `/admin/v1` (ADMIN_API.md §4) behind its auth and limits; every answer `no-store`.
pub fn router(admin: Arc<Admin>) -> Router {
    Router::new()
        .route(r::STATUS, get(status))
        .route(r::VERSION, get(version))
        .route(r::PLAYERS, get(players))
        .route(r::PLAYER_KICK, post(kick))
        .route(r::PLAYER_RESET_PIN, post(reset_pin))
        .route(r::BANS, get(bans))
        .route(r::BAN, put(ban_put).delete(ban_delete))
        .route(r::REPORTS, get(reports))
        .route(r::REPORT, axum::routing::delete(report_delete))
        .route(r::REPORT_CLOSE, post(report_close))
        .route(r::SETTINGS, get(settings_get).patch(settings_patch))
        .route(
            r::PRIVACY,
            get(privacy_get).put(privacy_put).delete(privacy_delete),
        )
        .route(r::LOGS, get(logs))
        .route(r::BACKUPS, get(backups_list).post(backup_make))
        .route(r::BACKUP, get(backup_get))
        .route(r::RESTART, post(restart))
        .route(r::STOP, post(stop))
        .layer(middleware::from_fn_with_state(admin.clone(), gate))
        .layer(middleware::map_response(no_store))
        .with_state(admin)
}

async fn no_store(mut r: Response) -> Response {
    r.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    r
}

/// Every request while the server drains: 503 `SHUTTING_DOWN` with `Retry-After: 5` (SERVER.md
/// §8; the seat envelope, the same code on every surface).
pub async fn drain_gate(State(admin): State<Arc<Admin>>, request: Request, next: Next) -> Response {
    if admin.draining() {
        let mut r = Refusal::new(AdminCode::ShuttingDown, "the server is stopping")
            .retry(adm::SHUTTING_DOWN_RETRY_SECS)
            .into_response();
        r.headers_mut()
            .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
        return r;
    }
    next.run(request).await
}

/// `Authorization: Bearer <token>`: the token's bytes, or `None` when missing or not a bearer.
fn bearer(headers: &HeaderMap) -> Option<&[u8]> {
    headers
        .get(header::AUTHORIZATION)?
        .to_str()
        .ok()?
        .strip_prefix("Bearer ")
        .map(|t| t.trim().as_bytes())
}

/// §1 and §2: the `Origin` refusal, the global lockout, the per-source limit, the token and the
/// right token's rate, in that order.
async fn gate(State(admin): State<Arc<Admin>>, request: Request, next: Next) -> Response {
    match admit(&admin, &request) {
        Ok(()) => next.run(request).await,
        Err(r) => r.into_response(),
    }
}

fn admit(admin: &Admin, request: &Request) -> Result<(), Refusal> {
    if request.headers().contains_key(header::ORIGIN) {
        return Err(Refusal::new(
            AdminCode::AdminOrigin,
            "the management API is not for browser pages",
        ));
    }
    let peer = request
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map_or(IpAddr::V4(Ipv4Addr::UNSPECIFIED), |c| c.0.ip());
    let source = admin.node.lobby.source_hash(peer, request.headers());
    let now = admin.node.lobby.now();
    {
        let mut l = Admin::lock(&admin.limits);
        if now < l.locked_until_ms {
            let wait = u64::try_from((l.locked_until_ms - now + SPAN - 1) / SPAN).unwrap_or(1);
            return Err(Refusal::new(
                AdminCode::AdminLocked,
                "too many wrong management tokens: the management API is locked for a while",
            )
            .retry(wait));
        }
        if let Some(wait) = l.per_source.exceeded(&source, now) {
            return Err(
                Refusal::new(AdminCode::RateLimited, "too many wrong management tokens")
                    .retry(wait),
            );
        }
    }
    let expected = Admin::lock(&admin.token).current(&admin.folder.admin_token());
    let right = match (bearer(request.headers()), expected.as_deref()) {
        (Some(g), Some(e)) => fi_auth::ct_eq(g, e),
        _ => false,
    };
    let mut l = Admin::lock(&admin.limits);
    if !right {
        l.per_source.hit(&source, now);
        l.global.hit("*", now);
        if l.global.count("*", now) >= adm::ADMIN_WRONG_GLOBAL {
            let lock_ms = i64::try_from(adm::ADMIN_LOCK_SECS).unwrap_or(900) * SPAN;
            l.locked_until_ms = now + lock_ms;
            tracing::warn!("management API locked: too many wrong tokens in an hour");
        }
        tracing::info!("management request refused: wrong token");
        return Err(Refusal::new(
            AdminCode::AdminToken,
            "the management token is missing or wrong",
        ));
    }
    l.rate.take("*", now).map_err(|wait| {
        Refusal::new(AdminCode::RateLimited, "too many management requests").retry(wait)
    })
}

// ---- status, version, players --------------------------------------------------------------------

fn file_bytes(path: &std::path::Path) -> u64 {
    let wal = {
        let mut p = path.as_os_str().to_owned();
        p.push("-wal");
        std::path::PathBuf::from(p)
    };
    [path.to_path_buf(), wal]
        .iter()
        .filter_map(|p| std::fs::metadata(p).ok())
        .map(|m| m.len())
        .sum()
}

/// `PRAGMA user_version` of a database, read only.
fn user_version(path: &std::path::Path) -> i64 {
    rusqlite::Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
        .and_then(|c| c.query_row("PRAGMA user_version", [], |r| r.get(0)))
        .unwrap_or(0)
}

async fn status(State(admin): State<Arc<Admin>>) -> Answer {
    let lobby = &admin.node.lobby;
    let counts = lobby.seat_counts();
    let registry_schema = lobby.registry().schema_version()?;
    let info = &admin.info;
    let body = adm::AdminStatus {
        version: crate::VERSION.into(),
        protocol: fi_protocol::seat::PROTOCOL,
        boot_id: lobby.epoch(),
        started_at: info.started_at,
        name: lobby.name(),
        games: lobby.settings().games.clone(),
        games_refused: info.games_refused.clone(),
        ports: adm::AdminPorts {
            http: info.http,
            udp: info.udp,
            lan: admin.network.get().and_then(|n| n.lan.port()),
        },
        capacity: counts.total,
        seated: counts.seated,
        queued: counts.queued,
        lobbies: lobby.lobby_counts(),
        upnp: match admin.network.get() {
            Some(n) => n.upnp.status(),
            None => crate::upnp::Upnp::off(info.http).status(),
        },
        data: adm::AdminData {
            registry_bytes: file_bytes(&admin.folder.registry()),
            // Every game store file and its WAL (`game.sqlite`, `game-fh3.sqlite`).
            game_bytes: admin
                .folder
                .game_stores()
                .iter()
                .map(|(_, p)| file_bytes(p))
                .sum(),
            registry_schema,
            game_schema: user_version(&admin.folder.game()),
            game_soft_limit_bytes: u64::try_from(crate::game::storefront::game_soft_limit())
                .unwrap_or(GAME_SOFT_LIMIT_BYTES),
        },
        last_backup_at: crate::backup::list(&admin.folder)
            .first()
            .map(|b| b.created_at),
    };
    Ok(json(StatusCode::OK, &body))
}

/// The build's commit (`FI_BUILD_COMMIT` at compile time), else `unknown`.
pub const COMMIT: &str = match option_env!("FI_BUILD_COMMIT") {
    Some(c) => c,
    None => "unknown",
};

/// The build's target (`FI_BUILD_TARGET` at compile time), else `<arch>-<os>`.
pub fn target() -> String {
    option_env!("FI_BUILD_TARGET").map_or_else(
        || format!("{}-{}", std::env::consts::ARCH, std::env::consts::OS),
        str::to_owned,
    )
}

async fn version() -> Response {
    json(
        StatusCode::OK,
        &adm::AdminVersion {
            version: crate::VERSION.into(),
            protocol: fi_protocol::seat::PROTOCOL,
            commit: COMMIT.into(),
            target: target(),
        },
    )
}

async fn players(State(admin): State<Arc<Admin>>) -> Answer {
    let lobby = &admin.node.lobby;
    let held = lobby.holdings();
    let mut out: Vec<(usize, String, adm::AdminPlayer)> = Vec::with_capacity(held.len());
    {
        let reg = lobby.registry();
        for h in held {
            let Some(p) = reg.profile(&h.key)?.filter(|p| !p.needs_name()) else {
                continue;
            };
            let rank = adm::PLAYER_STATES
                .iter()
                .position(|s| *s == h.state)
                .unwrap_or(usize::MAX);
            out.push((
                rank,
                h.key,
                adm::AdminPlayer {
                    gamertag: p.gamertag,
                    state: h.state.into(),
                    game: h.game,
                    lobby_id: h.lobby_id,
                    since: secs(h.since_ms),
                },
            ));
        }
    }
    out.sort_by(|a, b| (a.0, &a.1).cmp(&(b.0, &b.1)));
    Ok(json(
        StatusCode::OK,
        &adm::AdminPlayers {
            players: out.into_iter().map(|(_, _, p)| p).collect(),
        },
    ))
}

// ---- kick, reset-pin, bans ------------------------------------------------------------------------

/// The live, named profile `gamertag` (any case), else 404 `PROFILE_NOT_FOUND`.
fn named(admin: &Admin, gamertag: &str) -> Result<fi_registry::Profile, Refusal> {
    admin
        .node
        .lobby
        .registry()
        .named(gamertag)?
        .ok_or_else(Refusal::profile)
}

async fn kick(State(admin): State<Arc<Admin>>, Path(gamertag): Path<String>) -> Answer {
    let p = named(&admin, &gamertag)?;
    if admin.node.lobby.admin_kick(&p.key)? {
        audit("kick", &p.key);
    }
    Ok(no_content())
}

async fn reset_pin(State(admin): State<Arc<Admin>>, Path(gamertag): Path<String>) -> Answer {
    let p = named(&admin, &gamertag)?;
    if admin.node.lobby.registry().has_account(&p.key)? {
        return Err(Refusal::rule(
            "gamertag",
            "this player signs in at the Identity Provider and has no PIN here",
        ));
    }
    let dir = admin.folder.dir.clone();
    let made = tokio::task::spawn_blocking(move || {
        crate::manage::peppers(&dir).and_then(|pp| crate::manage::mint_pin(&pp))
    })
    .await
    .map_err(|_| Refusal::storage())?;
    let (pin, stored) = made.map_err(|e| {
        tracing::error!(cause = ?e, "a new PIN could not be made");
        Refusal::storage()
    })?;
    crate::manage::store_pin(&mut admin.node.lobby.registry(), &p.key, &stored)?;
    admin.node.lobby.admin_end_name(&p.key, false);
    audit("reset-pin", &p.key);
    Ok(json(
        StatusCode::OK,
        &adm::ResetPinAnswer {
            gamertag: p.gamertag,
            pin,
        },
    ))
}

async fn bans(State(admin): State<Arc<Admin>>) -> Answer {
    let rows = admin.node.lobby.registry().bans()?;
    Ok(json(
        StatusCode::OK,
        &adm::AdminBans {
            bans: rows
                .into_iter()
                .map(|b| adm::AdminBan {
                    gamertag: b.gamertag,
                    since: secs(b.since_ms),
                    with_ip_hash: b.with_ip_hash,
                })
                .collect(),
        },
    ))
}

async fn ban_put(
    State(admin): State<Arc<Admin>>,
    Path(gamertag): Path<String>,
    raw: Body,
) -> Answer {
    let b: adm::BanPut = parse(raw, adm::ADMIN_BODY_MAX).await?;
    let p = named(&admin, &gamertag)?;
    let now = admin.node.lobby.now();
    {
        let mut reg = admin.node.lobby.registry();
        if crate::manage::ban(&mut reg, &p.gamertag, b.with_ip_hash, now)?.is_none() {
            return Err(Refusal::profile());
        }
        if !b.with_ip_hash {
            reg.lift_ip_ban(&p.gamertag)?;
        }
    }
    admin.node.lobby.admin_end_name(&p.key, true);
    audit(
        if b.with_ip_hash {
            "ban --with-ip-hash"
        } else {
            "ban"
        },
        &p.key,
    );
    Ok(no_content())
}

async fn ban_delete(State(admin): State<Arc<Admin>>, Path(gamertag): Path<String>) -> Answer {
    let p = named(&admin, &gamertag)?;
    let was = p.banned;
    admin.node.lobby.registry().unban(&p.gamertag)?;
    if was {
        audit("unban", &p.key);
    }
    Ok(no_content())
}

// ---- reports ------------------------------------------------------------------------------------

async fn reports(
    State(admin): State<Arc<Admin>>,
    Query(q): Query<HashMap<String, String>>,
) -> Answer {
    let state = q.get("state").map_or("open", String::as_str);
    if !adm::REPORT_FILTERS.contains(&state) {
        return Err(Refusal::rule("state", "state is open, closed or all"));
    }
    let list = admin
        .node
        .lobby
        .registry()
        .reports(state)?
        .unwrap_or_default();
    Ok(json(StatusCode::OK, &adm::AdminReports { reports: list }))
}

fn report_id(id: &str) -> Result<i64, Refusal> {
    id.parse::<i64>()
        .ok()
        .filter(|i| *i > 0)
        .ok_or_else(Refusal::report)
}

fn report_refusal(e: fi_registry::report::ReportError) -> Refusal {
    match e {
        fi_registry::report::ReportError::NotFound => Refusal::report(),
        other => {
            tracing::error!(error = %other, "report store failed");
            Refusal::storage()
        }
    }
}

async fn report_close(
    State(admin): State<Arc<Admin>>,
    Path(id): Path<String>,
    raw: Body,
) -> Answer {
    let b: adm::ReportClose = parse(raw, adm::ADMIN_BODY_MAX).await?;
    let id = report_id(&id)?;
    if !crate::manage::outcome_ok(&b.outcome) {
        return Err(Refusal::rule(
            "outcome",
            "outcome is actioned, dismissed or duplicate",
        ));
    }
    let now = admin.node.lobby.now();
    admin
        .node
        .lobby
        .registry()
        .report_close(id, &b.outcome, now)
        .map_err(report_refusal)?;
    audit("report close", &id.to_string());
    Ok(no_content())
}

async fn report_delete(State(admin): State<Arc<Admin>>, Path(id): Path<String>) -> Answer {
    let id = report_id(&id)?;
    admin
        .node
        .lobby
        .registry()
        .report_delete(id)
        .map_err(report_refusal)?;
    audit("report delete", &id.to_string());
    Ok(no_content())
}

// ---- settings -----------------------------------------------------------------------------------

fn current_settings(admin: &Admin) -> adm::AdminSettings {
    let stored = Admin::lock(&admin.stored).clone();
    adm::AdminSettings {
        name: admin.node.lobby.name(),
        capacity: admin.node.lobby.seat_counts().total,
        lan_discovery: stored.lan_discovery,
    }
}

async fn settings_get(State(admin): State<Arc<Admin>>) -> Response {
    json(StatusCode::OK, &current_settings(&admin))
}

/// What a valid patch changes.
#[derive(Default)]
struct Patch {
    name: Option<String>,
    capacity: Option<u32>,
    lan_discovery: Option<bool>,
}

fn read_patch(v: serde_json::Value) -> Result<Patch, Refusal> {
    let serde_json::Value::Object(map) = v else {
        return Err(Refusal::shape());
    };
    let mut p = Patch::default();
    for (k, v) in map {
        match (k.as_str(), v) {
            ("name", serde_json::Value::Null) => {
                return Err(Refusal::rule("name", "name cannot be cleared"));
            }
            ("name", serde_json::Value::String(n)) => {
                if !crate::settings::name_ok(&n) {
                    return Err(Refusal::rule(
                        "name",
                        "name is 1-48 characters, no control characters, no outer spaces",
                    ));
                }
                p.name = Some(n);
            }
            ("capacity", serde_json::Value::Null) => {
                return Err(Refusal::rule("capacity", "capacity cannot be cleared"));
            }
            ("capacity", serde_json::Value::Number(n)) => {
                let c = n
                    .as_u64()
                    .and_then(|c| u32::try_from(c).ok())
                    .filter(|c| (1..=fi_protocol::seat::CAPACITY_MAX).contains(c))
                    .ok_or_else(|| Refusal::rule("capacity", "capacity is 1-1000"))?;
                p.capacity = Some(c);
            }
            ("lanDiscovery", serde_json::Value::Bool(b)) => p.lan_discovery = Some(b),
            ("lanDiscovery", serde_json::Value::Null) => {
                return Err(Refusal::rule(
                    "lanDiscovery",
                    "lanDiscovery cannot be cleared",
                ));
            }
            _ => return Err(Refusal::shape()),
        }
    }
    Ok(p)
}

async fn settings_patch(State(admin): State<Arc<Admin>>, headers: HeaderMap, raw: Body) -> Answer {
    if let Some(ct) = headers.get(header::CONTENT_TYPE) {
        let ct = ct.to_str().unwrap_or("");
        let media = ct.split(';').next().unwrap_or("").trim();
        if !media.eq_ignore_ascii_case("application/json")
            && !media.eq_ignore_ascii_case("application/merge-patch+json")
        {
            return Err(Refusal::shape());
        }
    }
    let v: serde_json::Value = parse(raw, adm::ADMIN_BODY_MAX).await?;
    let p = read_patch(v)?;
    // Written to server.toml first, then applied (a failed write changes nothing).
    {
        let mut stored = Admin::lock(&admin.stored);
        let path = admin.folder.server_toml();
        let mut toml = ServerToml::read(&path)
            .map_err(|_| Refusal::storage())?
            .unwrap_or_default();
        if let Some(n) = &p.name {
            toml.values.insert("name".into(), Value::Text(n.clone()));
        }
        if let Some(c) = p.capacity {
            toml.values
                .insert("capacity".into(), Value::Int(i64::from(c)));
        }
        if let Some(l) = p.lan_discovery {
            toml.values.insert("lan_discovery".into(), Value::Bool(l));
        }
        crate::data::write_private(&path, &toml.render()).map_err(|_| Refusal::storage())?;
        if let Some(l) = p.lan_discovery {
            stored.lan_discovery = l;
        }
    }
    if let Some(n) = &p.name {
        admin.node.lobby.set_name(n);
        audit("settings", "name");
    }
    if let Some(c) = p.capacity {
        admin.node.lobby.set_capacity(c);
        audit("settings", "capacity");
    }
    if let Some(l) = p.lan_discovery {
        // Live (SERVER.md §11): the socket opens or closes now.
        if let Some(n) = admin.network.get() {
            n.lan.set(l);
        }
        audit("settings", "lanDiscovery");
    }
    Ok(json(StatusCode::OK, &current_settings(&admin)))
}

// ---- privacy ------------------------------------------------------------------------------------

async fn privacy_get(State(admin): State<Arc<Admin>>) -> Response {
    let p = admin.node.lobby.privacy();
    let custom = p.version != Policy::default().version;
    json(
        StatusCode::OK,
        &adm::AdminPrivacy {
            text: p.text.clone(),
            version: p.version.clone(),
            custom,
        },
    )
}

async fn privacy_put(State(admin): State<Arc<Admin>>, raw: Body) -> Answer {
    let b: adm::PrivacyPut = parse(raw, adm::ADMIN_PRIVACY_BODY_MAX).await?;
    if b.text.is_empty() || b.text.len() > adm::ADMIN_PRIVACY_MAX || b.text.contains('\0') {
        return Err(Refusal::rule(
            "text",
            "the text is 1 byte to 64 KiB of UTF-8 with no NUL",
        ));
    }
    let policy = Policy::new(b.text);
    if policy.version == admin.node.lobby.privacy().version {
        return Ok(json(
            StatusCode::OK,
            &adm::PrivacyVersion {
                version: policy.version,
            },
        ));
    }
    crate::data::write_private(&admin.folder.privacy(), &policy.text)
        .map_err(|_| Refusal::storage())?;
    let version = policy.version.clone();
    admin.node.lobby.set_privacy(policy);
    audit("privacy", "privacy");
    Ok(json(StatusCode::OK, &adm::PrivacyVersion { version }))
}

async fn privacy_delete(State(admin): State<Arc<Admin>>) -> Answer {
    match std::fs::remove_file(admin.folder.privacy()) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(_) => return Err(Refusal::storage()),
    }
    let policy = Policy::default();
    let version = policy.version.clone();
    if admin.node.lobby.privacy().version != version {
        admin.node.lobby.set_privacy(policy);
        audit("privacy reset", "privacy");
    }
    Ok(json(StatusCode::OK, &adm::PrivacyVersion { version }))
}

// ---- restart, stop ------------------------------------------------------------------------------

/// 202 first, then the drain: every request from now on is 503 `SHUTTING_DOWN`; the serve loop
/// is told a moment later so this answer leaves first.
fn ask_stop(admin: &Arc<Admin>, restart: bool, action: &str) -> Response {
    if restart {
        admin.restart.store(true, Ordering::SeqCst);
    }
    admin.begin_drain();
    audit(action, "server");
    let a = admin.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(100)).await;
        a.stop.notify_one();
    });
    json(StatusCode::ACCEPTED, &adm::Draining { draining: true })
}

async fn restart(State(admin): State<Arc<Admin>>) -> Response {
    ask_stop(&admin, true, "restart")
}

async fn stop(State(admin): State<Arc<Admin>>) -> Response {
    ask_stop(&admin, false, "stop")
}

// ---- logs and backups (area S8) ----------------------------------------------------------------

/// `GET /admin/v1/logs?since=<cursor>&wait=<s>` (§5).
async fn logs(State(admin): State<Arc<Admin>>, Query(q): Query<HashMap<String, String>>) -> Answer {
    let wait = match q.get("wait") {
        None => adm::ADMIN_LOG_WAIT_SECS,
        Some(w) => w
            .parse::<u64>()
            .ok()
            .filter(|w| *w <= adm::ADMIN_LOG_WAIT_SECS)
            .ok_or_else(|| Refusal::rule("wait", "wait is 0 to 25 seconds"))?,
    };
    let bad = || Refusal::rule("since", "since is a cursor this API gave");
    let answer = match q.get("since") {
        None => admin.logs.read(None).map_err(|_| bad())?,
        Some(c) => admin
            .logs
            .poll(c, Duration::from_secs(wait))
            .await
            .map_err(|_| bad())?,
    };
    Ok(json(StatusCode::OK, &answer))
}

fn backup_dto(i: crate::backup::Info) -> adm::AdminBackup {
    adm::AdminBackup {
        id: i.id,
        bytes: i.bytes,
        created_at: i.created_at,
        automatic: i.automatic,
    }
}

/// `POST /admin/v1/backups` (§4.8): one archive in `<data>/backups/`, as `backup <file>`.
async fn backup_make(State(admin): State<Arc<Admin>>) -> Answer {
    let Some(running) = crate::backup::Running::take(&admin.folder) else {
        return Err(Refusal::new(
            AdminCode::BackupRunning,
            "a backup is already running",
        ));
    };
    let folder = admin.folder.clone();
    let now = admin.node.lobby.now();
    let made = tokio::task::spawn_blocking(move || {
        let _held = running;
        crate::backup::create_managed(&folder, now, false)
    })
    .await;
    match made {
        Ok(Ok(info)) => {
            audit("backup", &info.id);
            Ok(json(StatusCode::CREATED, &backup_dto(info)))
        }
        Ok(Err(e)) => {
            tracing::error!(reason = %e, "backup failed");
            Err(Refusal::storage())
        }
        Err(_) => Err(Refusal::storage()),
    }
}

/// `GET /admin/v1/backups`: the archives, newest first.
async fn backups_list(State(admin): State<Arc<Admin>>) -> Answer {
    let backups = crate::backup::list(&admin.folder)
        .into_iter()
        .map(backup_dto)
        .collect();
    Ok(json(StatusCode::OK, &adm::AdminBackups { backups }))
}

/// `GET /admin/v1/backups/{id}`: the archive, streamed.
async fn backup_get(State(admin): State<Arc<Admin>>, Path(id): Path<String>) -> Answer {
    let missing = || Refusal::new(AdminCode::BackupNotFound, "no such backup");
    let path = crate::backup::path_of(&admin.folder, &id).ok_or_else(missing)?;
    let file = tokio::fs::File::open(&path).await.map_err(|_| missing())?;
    let len = file.metadata().await.map_or(0, |m| m.len());
    let body = Body::from_stream(tokio_util::io::ReaderStream::new(file));
    let mut r = Response::new(body);
    let h = r.headers_mut();
    h.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/zip"),
    );
    if let Ok(v) = HeaderValue::from_str(&len.to_string()) {
        h.insert(header::CONTENT_LENGTH, v);
    }
    if let Ok(v) = HeaderValue::from_str(&format!("attachment; filename=\"{id}.zip\"")) {
        h.insert(header::CONTENT_DISPOSITION, v);
    }
    Ok(r)
}
