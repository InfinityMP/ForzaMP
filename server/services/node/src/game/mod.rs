//! The game plane (SERVER.md §9; DESIGN.md §5.3): the hook sends each of the game's online
//! requests to `{gameBase}/{original host}/{original path}` with `X-Fi-Session` and `X-Fi-Game`,
//! and this fallback answers it as production's `fi_surfaces::game::proxy::serve` does, over the
//! game store of the session's game ([`fi_store::Store`]: `game.sqlite` for FH2 and FM5,
//! `game-fh3.sqlite` for FH3) keyed by the game session's XUID.
//!
//! **Copied, not linked (B3a debt).** `fi-surfaces` links SQL and a TLS stack; the pure
//! modules were copied into OD-253's `fi-world` with a header naming their source (`target`,
//! `stubs`, `gamerpic`, `forza`; parts of `storefront`), the reply
//! builders unchanged (the private golden tests compare their bytes with fi-surfaces'), and moved
//! here with `fi-world`'s deletion (OD-254 M1). The stored halves run on the game store.
//!
//! **Checks, in order:** the seat's ([`fi_lobby::App::game_caller`]: `X-Fi-Session` a live,
//! seated game session of the `X-Fi-Game` game, else the seat envelope); `X-Fh2-Original-Url`
//! present, http(s), agreeing with the rewritten `{host}/{path}`, else 400 `REQUEST.INVALID
//! {field: "X-Fh2-Original-Url"}`; `X-Fh2-Request-Id` a UUID or a decimal counter, else 400; the
//! body's limit from the headers ([`body_limit`]: a Forza RPC this server does not serve is 404
//! `GAME.NOT_SERVED`), a larger body 413 before anything parses it; a write naming another XUID
//! in its path or query is 403 `GAME.FOREIGN_XUID {host}` (the caller is the session's XUID only).
//!
//! **Dispatch:** (1) the free-roam hosts, answered in process by the lobby hub
//! ([`fi_lobby::App::game_freeroam`]); (2) a Forza RPC ([`rpc`]); (3) the Xbox Live JSON hosts
//! ([`live`]); (4) [`stubs`]; else 404 `GAME.NOT_SERVED`. The Horizon games (`GameRules` proxy
//! [`fi_domain::game::Proxy::Horizon`]: FH2, FH3) answer (2) over their own schema, tables and
//! allowlist ([`data::GameData`]); a game whose `GameRules` name FM5's proxy
//! ([`fi_domain::game::Proxy::Fm5`]) takes [`fm5`]'s own allowlist after the free-roam hosts
//! instead of (2)-(4). The seat refuses a session of a game this server has no game data for.
//!
//! Store work runs off the async threads on the store's own threads: [`GamePlane::write`] queues a
//! job on the writer (one `BEGIN IMMEDIATE` transaction), [`GamePlane::read`] on a read-only
//! connection (one snapshot); [`rpc::reads`] says which RPCs only read. Logs carry ids only
//! (codes, XUIDs, counts), never a key, an address or a body.

pub mod data;
pub mod drivatars;
pub mod dropped;
pub mod errors;
pub mod fh3;
pub mod fm5;
pub mod forza;
pub mod freeroam;
pub mod gamerpic;
pub mod live;
pub mod liveries;
pub mod local;
pub mod opaque;
pub mod rpc;
pub mod social;
pub mod storefront;
pub mod stubs;
pub mod target;

use crate::Node;
use axum::extract::{ConnectInfo, Request, State};
use axum::http::{HeaderMap, Method, StatusCode, header};
use axum::response::{IntoResponse, Response};
use errors::ApiError;
use fi_lobby::game::GameCaller;
use fi_protocol::{ErrorCode, headers};
use fi_store::{Db, Store};
use forza::Lang;
use serde_json::json;
use std::collections::{BTreeMap, HashMap};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// The ceiling of every proxied body.
pub const MAX_BODY: usize = 8 * 1024 * 1024;

/// The body limit of the JSON, gamerpic, stub and free-roam hosts.
pub const JSON_BODY: usize = 64 * 1024;

/// The body limit of the free-roam hosts (LOBBY_API.md §8).
pub const FREE_ROAM_BODY: usize = fi_protocol::registry::FREEROAM_BODY_MAX_BYTES;

/// The free-roam hosts.
pub const FREE_ROAM_HOSTS: [&str; 5] = [
    "gameserverds.xboxlive.com",
    "gameserverms.xboxlive.com",
    "sessiondirectory.xboxlive.com",
    "momatch.xboxlive.com",
    "smartmatch.xboxlive.com",
];

/// The games this build's game plane serves (SERVER.md §4.1).
pub const SERVED_GAMES: [&str; 3] = ["fh2", "fm5", "fh3"];

/// Milliseconds since the Unix epoch, from the system clock.
pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

/// The game stores and the players they have named, opened once per process: one
/// [`fi_store::Store`] per game store file (`GameRules::store_files`: `game.sqlite` for FH2 and
/// FM5, `game-fh3.sqlite` for FH3), every one opened whatever games are served, so each file is
/// purged, checkpointed, expired and backed up alike; a session's rows go to its game's file
/// (`GameRules::store`).
pub struct GamePlane {
    /// `(file name, store)`, `game.sqlite` first.
    stores: Vec<(&'static str, Store)>,
    /// The games whose game data this process checked (a subset of [`SERVED_GAMES`]).
    games: Vec<String>,
    /// (store file, XUID) → gamertag already written to that file's `game_player` in this process
    /// (a write per change only).
    named: Mutex<HashMap<(&'static str, u64), String>>,
}

/// Checks the FH2 game data in `dir` (the level curve, economy settings, xtsw schema, catalog,
/// livery shapes) and makes
/// it the process's game data directory (`fi_gamedata::init`: the first call wins).
pub fn check_game_data(dir: &Path) -> Result<(), String> {
    let d = fi_gamedata::init(dir).map_err(|e| e.to_string())?;
    d.verify().map_err(|e| e.to_string())?;
    let err = |e: &fi_gamedata::Error| e.to_string();
    fi_gamedb::rules::LEVEL_CURVE.load().map_err(err)?;
    forza::ECONOMY_SETTINGS.load().map_err(err)?;
    fi_xtsw::Schema::try_fh2().map_err(err)?;
    fi_gamedb::Catalog::try_fh2().map_err(err)?;
    if !d.names().any(|n| n == fi_peerdata::LIVERY_SHAPES_FILE) {
        return Err(format!(
            "{} is missing (the livery validation needs it)",
            fi_peerdata::LIVERY_SHAPES_FILE
        ));
    }
    Ok(())
}

impl GamePlane {
    /// Opens `game.sqlite` at `db` and every other game store file beside it (`game-fh3.sqlite`),
    /// and checks the game data of each served game (`gamedata`:
    /// game id → its game data folder; FH2's becomes the process's game data directory, FM5's
    /// and FH3's schemas are read from their own, [`fm5::load_schema`], [`data::load_fh3`]). A
    /// game id outside [`SERVED_GAMES`] is an error. No game at all is a plane that serves none
    /// (SERVER.md §4.2, M1b: every game request is 409 `GAME_NOT_SERVED`). The error text names
    /// no path.
    pub fn open(db: &Path, gamedata: &BTreeMap<String, PathBuf>) -> Result<GamePlane, String> {
        if let Some(other) = gamedata
            .keys()
            .find(|g| !SERVED_GAMES.contains(&g.as_str()))
        {
            return Err(format!(
                "the game plane does not serve {other} in this build"
            ));
        }
        if let Some(fh2) = gamedata.get("fh2") {
            check_game_data(fh2).map_err(|e| format!("fh2 game data: {e}"))?;
        }
        if let Some(dir) = gamedata.get("fm5") {
            fm5::load_schema(dir).map_err(|e| format!("fm5 game data: {e}"))?;
        }
        if let Some(dir) = gamedata.get("fh3") {
            data::load_fh3(dir).map_err(|e| format!("fh3 game data: {e}"))?;
        }
        let mut stores = Vec::new();
        for file in fi_domain::GameRules::store_files() {
            let path = if file == fi_domain::game::GAME_STORE {
                db.to_path_buf()
            } else {
                db.with_file_name(file)
            };
            let store = Store::open(&path).map_err(|e| {
                tracing::error!(
                    file,
                    reason = e.reason(),
                    cause = e.cause().as_deref().unwrap_or(""),
                    "a game store is unusable"
                );
                if file == fi_domain::game::GAME_STORE {
                    e.to_string()
                } else {
                    format!("{file}: {e}")
                }
            })?;
            stores.push((file, store));
        }
        Ok(GamePlane {
            stores,
            games: gamedata.keys().cloned().collect(),
            named: Mutex::new(HashMap::new()),
        })
    }

    /// The stop's checkpoint: each store's WAL folded into its file and emptied
    /// (`fi_store::Store::checkpoint_truncate_blocking`, once nothing waits on the writer); a
    /// failure is logged.
    pub fn checkpoint(&self) {
        for (file, store) in &self.stores {
            if let Err(e) = store.checkpoint_truncate_blocking() {
                tracing::warn!(file, cause = e.cause(), "game store checkpoint failed");
            }
        }
    }

    /// Whether this process serves `game`'s game plane (its game data was checked at open).
    pub fn serves(&self, game: &str) -> bool {
        self.games.iter().any(|g| g == game)
    }

    /// The shared game store, `game.sqlite` (the owner's tools, tests).
    pub fn game_store(&self) -> &Store {
        &self.stores[0].1
    }

    /// Every game store with its file name, `game.sqlite` first (the periodic tasks, tests).
    pub fn stores(&self) -> impl Iterator<Item = (&'static str, &Store)> {
        self.stores.iter().map(|(f, s)| (*f, s))
    }

    /// The file and store of `game`'s rows (`GameRules::store`).
    fn lane(&self, game: &str) -> (&'static str, &Store) {
        let file = fi_domain::GameRules::of(game).store;
        self.stores
            .iter()
            .find(|(f, _)| *f == file)
            .map_or((self.stores[0].0, &self.stores[0].1), |(f, s)| (*f, s))
    }

    /// The store of `game`'s rows (`GameRules::store`).
    pub fn store_of(&self, game: &str) -> &Store {
        self.lane(game).1
    }

    fn forget(&self, xuids: &[u64]) {
        if let Ok(mut named) = self.named.lock() {
            named.retain(|(_, x), _| !xuids.contains(x));
        }
    }

    /// Deletes every game row of each XUID in every store file (self delete, `admin reset`;
    /// DESIGN.md §5.1, §7.3), one write job per XUID and file. Idempotent. Returns the rows
    /// deleted; a failure is logged and left for the purge at the next start
    /// ([`GamePlane::purge_retired`]).
    pub async fn purge_players(&self, xuids: &[u64]) -> Result<u64, String> {
        self.forget(xuids);
        let mut n = 0;
        for (file, store) in &self.stores {
            n += store.purge_players(xuids).await.map_err(|e| {
                tracing::error!(
                    file,
                    cause = e.cause(),
                    "a player's game rows were not purged"
                );
                e.cause()
            })?;
        }
        if n > 0 {
            tracing::info!(players = xuids.len(), rows = n, "game rows purged");
        }
        Ok(n)
    }

    /// The purge of every retired XUID (the registry's `retired_id`), at start: a delete whose
    /// game rows a crash or a failure left behind is finished before anyone is served (DESIGN.md
    /// §7.3). Idempotent; the rows deleted.
    pub fn purge_retired(&self, retired: &[u64]) -> Result<u64, String> {
        self.forget(retired);
        let mut n = 0;
        for (_, store) in &self.stores {
            n += store
                .purge_players_blocking(retired)
                .map_err(|e| e.cause())?;
        }
        if n > 0 {
            tracing::info!(rows = n, "game rows of retired players purged at start");
        }
        Ok(n)
    }

    /// Runs `f` on the writer of `game`'s store: one `BEGIN IMMEDIATE` transaction, committed
    /// when `f` answers `Ok`, rolled back on `Err`. A write on behalf of a player goes through
    /// [`GamePlane::write_for`] instead.
    pub async fn write<T: Send + 'static>(
        &self,
        game: &str,
        f: impl FnOnce(&mut Db) -> Result<T, ApiError> + Send + 'static,
    ) -> Result<T, ApiError> {
        self.store_of(game).write(f).await
    }

    /// [`GamePlane::write`] on behalf of player `xuid`: refused (503, nothing written) inside
    /// the job when the player was purged (`fi_store::Db::is_retired`). A request that passed
    /// the seat check before a self delete or an `admin reset` and queued its write behind the
    /// purge so never fills the player's rows again (DESIGN.md §7.3).
    pub async fn write_for<T: Send + 'static>(
        &self,
        game: &str,
        xuid: u64,
        f: impl FnOnce(&mut Db) -> Result<T, ApiError> + Send + 'static,
    ) -> Result<T, ApiError> {
        self.store_of(game)
            .write(move |db: &mut Db| {
                if db.is_retired(xuid)? {
                    tracing::info!(xuid, "a write of a purged player refused");
                    return Err(ApiError::unavailable());
                }
                f(db)
            })
            .await
    }

    /// Runs `f` on a read-only connection of `game`'s store, in one snapshot. A write statement
    /// in `f` fails.
    pub async fn read<T: Send + 'static>(
        &self,
        game: &str,
        f: impl FnOnce(&mut Db) -> Result<T, ApiError> + Send + 'static,
    ) -> Result<T, ApiError> {
        self.store_of(game).read(f).await
    }

    /// Records the caller's registered gamertag for other players' answers (once per change).
    async fn name(&self, caller: &GameCaller) -> Result<(), ApiError> {
        let file = self.lane(&caller.game).0;
        let known = self
            .named
            .lock()
            .ok()
            .is_some_and(|n| n.get(&(file, caller.xuid)) == Some(&caller.gamertag));
        if known {
            return Ok(());
        }
        let (xuid, tag) = (caller.xuid, caller.gamertag.clone());
        self.write_for(&caller.game, xuid, move |s| {
            Ok(s.upsert_player(xuid, &tag, now_ms())?)
        })
        .await?;
        if let Ok(mut n) = self.named.lock() {
            n.insert((file, caller.xuid), caller.gamertag.clone());
        }
        Ok(())
    }
}

/// The purge of every XUID the registry retired ([`GamePlane::purge_retired`]), at start: the
/// second half of a delete a crash interrupted (the registry row goes first). Idempotent.
pub fn finish_erasures(registry: &fi_registry::Registry, plane: &GamePlane) -> Result<u64, String> {
    let retired = registry
        .retired_xuids()
        .map_err(|_| "the registry's retired ids cannot be read".to_owned())?;
    plane
        .purge_retired(&retired)
        .map_err(|cause| format!("the purge of retired players failed ({cause})"))
}

/// Makes a self delete purge the profile's game rows after the registry erased it (DESIGN.md
/// §7.3); [`crate::router`] wires it, so every router of a node does.
pub fn purge_on_erase(node: &Node) {
    let plane = node.game.clone();
    node.lobby
        .on_profile_erased(Arc::new(move |xuids: Vec<u64>| {
            let plane = plane.clone();
            let purge: std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>> =
                Box::pin(async move {
                    let _ = plane.purge_players(&xuids).await;
                });
            purge
        }));
}

/// One proxied request, checked.
pub struct GameRequest<'a> {
    /// The caller.
    pub caller: &'a GameCaller,
    /// The HTTP method.
    pub method: &'a Method,
    /// The original host, lower case.
    pub host: &'a str,
    /// The original path, percent-decoded.
    pub path: &'a str,
    /// The original path as sent.
    pub raw_path: &'a str,
    /// The original query.
    pub query: Option<&'a str>,
    /// The request's headers.
    pub headers: &'a HeaderMap,
    /// The body (within its limit).
    pub body: &'a [u8],
    /// `X-Fh2-Request-Id` as sent.
    pub request_id: &'a str,
    /// `X-Fh2-Lang`.
    pub lang: Lang,
}

/// 404 `GAME.NOT_SERVED {host, class?, method?}`.
pub fn not_served(host: &str, class: Option<&str>, method: Option<&str>) -> ApiError {
    let clip = |s: &str| s.chars().take(128).collect::<String>();
    let mut details = json!({ "host": clip(host) });
    if let Some(c) = class {
        details["class"] = clip(c).into();
    }
    if let Some(m) = method {
        details["method"] = clip(m).into();
    }
    ApiError::new(
        ErrorCode::GameNotServed,
        "this server does not serve that request",
    )
    .with_details(details)
}

/// The body limit of a Horizon game's request (`data`: its game's) from its headers, or its
/// refusal before the body is read.
pub fn body_limit(
    data: &data::GameData,
    host: &str,
    class: Option<&str>,
    method: Option<&str>,
) -> Result<usize, ApiError> {
    if FREE_ROAM_HOSTS.contains(&host) {
        return Ok(FREE_ROAM_BODY);
    }
    if let Some(stub) = stubs::own(data.stubs, host) {
        return Ok(stub.body_limit);
    }
    match (class, method) {
        (Some(class), Some(method)) => rpc::lookup(data, class, method)
            .map(|r| rpc::body_cap(r.key, r.method))
            .ok_or_else(|| not_served(host, Some(rpc::class_key(class)), Some(method))),
        _ if live::HOSTS.contains(&host) || stubs::for_host(data.stubs, host).is_some() => {
            Ok(JSON_BODY)
        }
        _ => Err(not_served(host, None, None)),
    }
}

fn header_text<'h>(headers: &'h HeaderMap, name: &str) -> Option<&'h str> {
    headers
        .get(name)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|v| !v.is_empty())
}

/// The XUIDs a request's path (`xuid(N)`) and query (`xuid=N`) name.
fn named_xuids(path: &str, query: Option<&str>) -> Vec<u64> {
    let mut out = Vec::new();
    let mut rest = path;
    while let Some(i) = rest.find("xuid(") {
        rest = &rest[i + 5..];
        if let Some(end) = rest.find(')')
            && let Ok(x) = rest[..end].parse()
        {
            out.push(x);
        }
    }
    for kv in query.unwrap_or("").split('&') {
        if let Some((k, v)) = kv.split_once('=')
            && k.eq_ignore_ascii_case("xuid")
            && let Ok(x) = String::from_utf8_lossy(&target::percent_decode(v)).parse()
        {
            out.push(x);
        }
    }
    out
}

/// The fallback that answers `/{host}/{path}`.
pub async fn serve(State(node): State<Node>, request: Request) -> Response {
    if target::split_rewritten(request.uri().path()).is_none() {
        return StatusCode::NOT_FOUND.into_response();
    }
    let started = std::time::Instant::now();
    let label = request_label(&request);
    let (response, xuid, refusal) = match node.lobby.game_caller(request.headers()) {
        Ok(caller) => match proxy(&node, &caller, request).await {
            Ok(r) => (r, caller.xuid, None),
            Err(e) => {
                let code = e.code.code();
                (e.into_response(), caller.xuid, Some(code))
            }
        },
        Err(e) => (e.into_response(), 0, Some("seat")),
    };
    log_answer(&label, xuid, &response, refusal, started.elapsed());
    response
}

/// What a request's log line names it by: `Class.Method` of a Forza RPC (the class's last
/// segment, from `X-ClassName` and `X-Method`), else the original host of `/{host}/{path}` (never
/// the path, the query or a body). Clipped to 128 characters.
pub fn request_label(request: &Request) -> String {
    let h = |name: &str| header_text(request.headers(), name);
    let text = match (h("x-classname"), h("x-method")) {
        (Some(class), Some(method)) => {
            let key = rpc::class_key(class);
            format!("{}.{method}", key.rsplit('.').next().unwrap_or(key))
        }
        _ => target::split_rewritten(request.uri().path())
            .map(|(host, _)| host.to_ascii_lowercase())
            .unwrap_or_default(),
    };
    text.chars().take(128).collect()
}

/// The one log line of a game-plane request (through the server's one emit point,
/// [`crate::logs`], so `GET /admin/v1/logs` shows it): its label, the HTTP status, the xtsw
/// header's status and code when the answer is an envelope, the refusal's code, the duration and
/// the caller's XUID (0 before the seat check passed). At `info` for an HTTP error, an Xls error or
/// a non-zero code, else at `debug`. Never a body, a key or an address.
pub fn log_answer(
    label: &str,
    xuid: u64,
    response: &Response,
    refusal: Option<&'static str>,
    took: std::time::Duration,
) {
    let status = response.status().as_u16();
    let xtsw = response.extensions().get::<rpc::XtswAnswer>().copied();
    let ms = u64::try_from(took.as_millis()).unwrap_or(u64::MAX);
    let (xtsw_status, xtsw_code) =
        xtsw.map_or((-1, -1), |a| (i64::from(a.status), i64::from(a.code)));
    let refusal = refusal.unwrap_or("");
    let failed = status >= 400 || xtsw.is_some_and(|a| a.status != 0 || a.code != 0);
    if failed {
        tracing::info!(
            rpc = label,
            status,
            xtsw_status,
            xtsw_code,
            refusal,
            ms,
            xuid,
            "game request"
        );
    } else {
        tracing::debug!(
            rpc = label,
            status,
            xtsw_status,
            xtsw_code,
            ms,
            xuid,
            "game request"
        );
    }
}

async fn proxy(node: &Node, caller: &GameCaller, request: Request) -> Result<Response, ApiError> {
    let peer = request
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|c| c.0.ip());
    let (parts, body) = request.into_parts();
    let path = parts.uri.path().to_owned();
    let (seg_host, seg_path) = target::split_rewritten(&path)
        .ok_or_else(|| ApiError::invalid("X-Fh2-Original-Url", "the path is not /{host}/{path}"))?;
    let original = header_text(&parts.headers, headers::FH2_ORIGINAL_URL)
        .and_then(target::parse_original)
        .filter(|o| target::agrees(seg_host, seg_path, o))
        .ok_or_else(|| {
            ApiError::invalid(
                "X-Fh2-Original-Url",
                "an http(s) URL whose host and path are the request's {host}/{path}",
            )
        })?;
    let request_id = header_text(&parts.headers, headers::FH2_REQUEST_ID)
        .and_then(target::request_id)
        .ok_or_else(|| {
            ApiError::invalid(
                "X-Fh2-Request-Id",
                "a request id is required: a UUID or a decimal counter of 1 to 20 digits",
            )
        })?
        .to_owned();
    if !node.game.serves(&caller.game) {
        return Err(not_served(&original.host, None, None));
    }
    let class = header_text(&parts.headers, "x-classname");
    let method = header_text(&parts.headers, "x-method");
    // The session's game picks the table (GAME_PLATFORM.md "Per-game behaviour").
    let is_fm5 = fi_domain::GameRules::of(&caller.game).proxy == fi_domain::game::Proxy::Fm5;
    let limit = if is_fm5 {
        fm5::body_limit(&original.host, class, method)
    } else {
        body_limit(
            data::GameData::of(&caller.game)?,
            &original.host,
            class,
            method,
        )
    }?
    .min(MAX_BODY);
    let declared = parts
        .headers
        .get(header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse::<u64>().ok());
    if declared.is_some_and(|n| n > limit as u64) {
        return Err(ApiError::too_large());
    }
    let decoded = String::from_utf8(target::percent_decode(&original.path))
        .unwrap_or_else(|_| original.path.clone());
    let foreign = !matches!(parts.method, Method::GET | Method::HEAD)
        && named_xuids(&decoded, original.query.as_deref())
            .iter()
            .any(|x| *x != caller.xuid);
    let refuse_foreign = || {
        ApiError::new(
            ErrorCode::GameForeignXuid,
            "only the session's player writes",
        )
        .with_details(json!({ "host": original.host }))
    };
    // A discarded stub's body (telemetry) is read and dropped frame by frame, never held.
    if !is_fm5
        && let Some(stub) = stubs::own(data::GameData::of(&caller.game)?.stubs, &original.host)
            .filter(|s| s.discard)
    {
        stubs::drain(body, limit).await?;
        if foreign {
            return Err(refuse_foreign());
        }
        return Ok(live::json_response(
            &serde_json::from_str(stub.answer).unwrap_or_default(),
        ));
    }
    let body = axum::body::to_bytes(body, limit)
        .await
        .map_err(|_| ApiError::too_large())?;
    if foreign {
        return Err(refuse_foreign());
    }
    let lang = Lang::from_header(header_text(&parts.headers, headers::FH2_LANG));
    let req = GameRequest {
        caller,
        method: &parts.method,
        host: &original.host,
        path: &decoded,
        raw_path: &original.path,
        query: original.query.as_deref(),
        headers: &parts.headers,
        body: &body,
        request_id: &request_id,
        lang,
    };
    if FREE_ROAM_HOSTS.contains(&req.host) {
        let ip =
            peer.map(|p| fi_lobby::config::client_ip(node.lobby.settings(), p, &parts.headers));
        return Ok(freeroam::answer(node, &req, ip));
    }
    node.game.name(caller).await?;
    if is_fm5 {
        return fm5::answer(node, &req, class, method).await;
    }
    if let (Some(class), Some(method)) = (class, method) {
        return rpc::answer(node, &req, class, method).await;
    }
    if let Some(r) = live::answer(node, &req).await? {
        return Ok(r);
    }
    if let Some(stub) = stubs::for_host(data::GameData::of(&caller.game)?.stubs, req.host) {
        return Ok(live::json_response(
            &serde_json::from_str(stub).unwrap_or_default(),
        ));
    }
    Err(not_served(req.host, None, None))
}
