//! DTOs of the management API `/admin/v1` (docs/contracts/ADMIN_API.md, CR-S160, CR-S164; OD-254):
//! the launcher's server pages. Mirror: `packages/contracts/src/admin.ts`. Routes:
//! [`crate::routes::admin`].
//!
//! Errors are the seat envelope `{"error": {code, message, field?, reason?}}` with the bare codes
//! of [`AdminCode`]. No answer ever carries an IP address, a PIN hash, a token, a key or a
//! filesystem path; the one PIN an answer carries ([`ResetPinAnswer`]) is redacted in `Debug`.
//! `logs` and `backups` (M2 S8): [`AdminLogs`], [`AdminBackup`].

use crate::seat::Report;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Random bytes of the management token (§1).
pub const ADMIN_TOKEN_BYTES: usize = 32;
/// Characters of the token: base64url of [`ADMIN_TOKEN_BYTES`] without padding.
pub const ADMIN_TOKEN_LEN: usize = 43;
/// Wrong tokens per source before 429 (§2), per [`ADMIN_WRONG_SOURCE_SECS`].
pub const ADMIN_WRONG_PER_SOURCE: u32 = 10;
/// The per-source window (seconds).
pub const ADMIN_WRONG_SOURCE_SECS: u64 = 600;
/// Wrong tokens from all sources before the global lockout, per [`ADMIN_WRONG_GLOBAL_SECS`].
pub const ADMIN_WRONG_GLOBAL: u32 = 100;
/// The global window (seconds).
pub const ADMIN_WRONG_GLOBAL_SECS: u64 = 3_600;
/// How long the global lockout lasts (seconds).
pub const ADMIN_LOCK_SECS: u64 = 900;
/// Requests with the right token per [`ADMIN_RATE_SECS`] (one bucket per server).
pub const ADMIN_RATE: u32 = 120;
/// The right-token window (seconds).
pub const ADMIN_RATE_SECS: u64 = 60;
/// Every request body (bytes) but `PUT privacy`'s.
pub const ADMIN_BODY_MAX: usize = 16_384;
/// `PUT /admin/v1/privacy`'s body (bytes, 80 KiB).
pub const ADMIN_PRIVACY_BODY_MAX: usize = 81_920;
/// The privacy text (bytes, §4.6).
pub const ADMIN_PRIVACY_MAX: usize = 65_536;
/// Lines kept by the log ring (§5; area S8).
pub const ADMIN_LOG_RING: usize = 5_000;
/// The log long-poll's longest wait (seconds; area S8).
pub const ADMIN_LOG_WAIT_SECS: u64 = 25;
/// Archives kept per kind (§4.8; area S8).
pub const BACKUPS_KEPT: usize = 7;
/// `Retry-After` of `SHUTTING_DOWN` (seconds).
pub const SHUTTING_DOWN_RETRY_SECS: u64 = 5;
/// `name` setting length in characters (§4.7).
pub const SETTING_NAME_MAX: usize = 48;

/// `AdminPlayer.state` values, in the list's order (§4.2).
pub const PLAYER_STATES: [&str; 3] = ["playing", "queued", "online"];
/// `POST reports/{id}/close` `outcome` values (§4.5).
pub const REPORT_OUTCOMES: [&str; 3] = ["actioned", "dismissed", "duplicate"];
/// `GET reports?state=` values (default `open`).
pub const REPORT_FILTERS: [&str; 3] = ["open", "closed", "all"];
/// `gamesRefused[].reason` values (§4.1).
pub const REFUSED_REASONS: [&str; 4] = [
    "title_mismatch",
    "no_folder",
    "build_failed",
    "not_served_by_build",
];
/// `status.upnp.mappings[].state` values (SERVER.md §7.1).
pub const UPNP_STATES: [&str; 3] = ["mapped", "failed", "off"];
/// `status.upnp.mappings[].reason` (and `status.upnp.error`) values (SERVER.md §7.1); a client
/// treats an unknown one as `refused`.
pub const UPNP_REASONS: [&str; 7] = [
    "pending",
    "no_gateway",
    "timeout",
    "refused",
    "conflict",
    "no_external_address",
    "bad_answer",
];
/// `status.upnp.mappings[].purpose` of the game port (TCP and UDP `port`); M2 adds `link`.
pub const UPNP_PURPOSE_GAME: &str = "game";

/// The bare codes of ADMIN_API.md §6.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AdminCode {
    /// 401: the token is missing, malformed or wrong.
    AdminToken,
    /// 503 + `Retry-After`: the global lockout.
    AdminLocked,
    /// 403: a request with an `Origin` header.
    AdminOrigin,
    /// 429 + `Retry-After`.
    RateLimited,
    /// 422 (shape) or 400 (a rule, with `field`).
    RequestInvalid,
    /// 413: a body over its cap.
    TooLarge,
    /// 404: kick, reset-pin, bans.
    ProfileNotFound,
    /// 404: reports.
    ReportNotFound,
    /// 404: a backup download (area S8).
    BackupNotFound,
    /// 409: a second backup (area S8).
    BackupRunning,
    /// 503 + `Retry-After: 5`: while draining.
    ShuttingDown,
    /// 500: a storage failure (no detail).
    RegistryError,
}

impl AdminCode {
    /// Every code, in the contract's order.
    pub const ALL: [AdminCode; 12] = [
        Self::AdminToken,
        Self::AdminLocked,
        Self::AdminOrigin,
        Self::RateLimited,
        Self::RequestInvalid,
        Self::TooLarge,
        Self::ProfileNotFound,
        Self::ReportNotFound,
        Self::BackupNotFound,
        Self::BackupRunning,
        Self::ShuttingDown,
        Self::RegistryError,
    ];

    /// The wire code.
    pub fn code(self) -> &'static str {
        match self {
            Self::AdminToken => "ADMIN_TOKEN",
            Self::AdminLocked => "ADMIN_LOCKED",
            Self::AdminOrigin => "ADMIN_ORIGIN",
            Self::RateLimited => "RATE_LIMITED",
            Self::RequestInvalid => "REQUEST_INVALID",
            Self::TooLarge => "TOO_LARGE",
            Self::ProfileNotFound => "PROFILE_NOT_FOUND",
            Self::ReportNotFound => "REPORT_NOT_FOUND",
            Self::BackupNotFound => "BACKUP_NOT_FOUND",
            Self::BackupRunning => "BACKUP_RUNNING",
            Self::ShuttingDown => "SHUTTING_DOWN",
            Self::RegistryError => "REGISTRY_ERROR",
        }
    }

    /// The HTTP status (`REQUEST_INVALID` is 400 for a rule, with `field`).
    pub fn status(self) -> u16 {
        match self {
            Self::AdminToken => 401,
            Self::AdminLocked | Self::ShuttingDown => 503,
            Self::AdminOrigin => 403,
            Self::RateLimited => 429,
            Self::RequestInvalid => 422,
            Self::TooLarge => 413,
            Self::ProfileNotFound | Self::ReportNotFound | Self::BackupNotFound => 404,
            Self::BackupRunning => 409,
            Self::RegistryError => 500,
        }
    }

    /// The code of a wire string.
    pub fn parse(code: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|c| c.code() == code)
    }
}

/// The error body.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AdminErrorBody {
    /// An [`AdminCode`].
    pub code: String,
    /// English; never a token, PIN, hash, address or path.
    pub message: String,
    /// `REQUEST_INVALID` (400): the field named.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub field: Option<String>,
}

/// `{"error": AdminErrorBody}`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AdminError {
    /// The body.
    pub error: AdminErrorBody,
}

/// `status.gamesRefused[]`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GameRefused {
    /// A game id (SERVER.md §4.1).
    pub game: String,
    /// One of [`REFUSED_REASONS`].
    pub reason: String,
}

/// `status.ports`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AdminPorts {
    /// The TCP port.
    pub http: u16,
    /// The UDP port.
    pub udp: u16,
    /// `lan_discovery_port`, or `null` when LAN discovery is off (or its port was busy).
    pub lan: Option<u16>,
}

/// `status.upnp.mapped`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpnpMapped {
    /// TCP `port` is forwarded.
    pub tcp: bool,
    /// UDP `port` is forwarded.
    pub udp: bool,
}

/// `status.upnp` (SERVER.md §7.1).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AdminUpnp {
    /// The `upnp` setting.
    pub enabled: bool,
    /// `true` while that mapping of `port` is live.
    pub mapped: UpnpMapped,
    /// The gateway's external address (GetExternalIPAddress), IP text, or `null`.
    pub external_address: Option<String>,
    /// The reason of the first failed mapping (one of [`UPNP_REASONS`]), or `null`.
    pub error: Option<String>,
    /// The gateway's LAN address, IP text, or `null` when none answered.
    pub gateway: Option<String>,
    /// `externalAddress` is not reachable from the internet (private, shared 100.64/10,
    /// link-local, loopback or unspecified).
    pub cgnat: bool,
    /// One entry per mapping.
    pub mappings: Vec<UpnpMapping>,
}

/// `status.upnp.mappings[]` (SERVER.md §7.1).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpnpMapping {
    /// [`UPNP_PURPOSE_GAME`]; unknown values: ignore.
    pub purpose: String,
    /// `tcp` or `udp`.
    pub protocol: String,
    /// The port mapped on this host.
    pub internal_port: u16,
    /// `upnp.externalAddress` while mapped, else `null`.
    pub external_address: Option<String>,
    /// The router's port (= `internalPort`), or `null`.
    pub external_port: Option<u16>,
    /// The granted lease, 0 = permanent; `null` unless mapped.
    pub lease_secs: Option<u32>,
    /// Unix seconds of the next renewal, or `null`.
    pub renew_at: Option<u64>,
    /// One of [`UPNP_STATES`].
    pub state: String,
    /// With `failed`: one of [`UPNP_REASONS`]; else `null`.
    pub reason: Option<String>,
}

/// `status.data`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AdminData {
    /// `registry.sqlite` and its WAL.
    pub registry_bytes: u64,
    /// Every game store file (`game.sqlite`, `game-fh3.sqlite`) and its WAL.
    pub game_bytes: u64,
    /// The registry's `user_version`.
    pub registry_schema: i64,
    /// The game store's `user_version`.
    pub game_schema: i64,
    /// The game store's soft limit (DESIGN §7.6).
    pub game_soft_limit_bytes: u64,
}

/// `GET /admin/v1/status` (§4.1).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AdminStatus {
    /// The release.
    pub version: String,
    /// `status.protocol`.
    pub protocol: u32,
    /// The boot id (`run.json`, `/seat/v1/status`).
    pub boot_id: String,
    /// Unix seconds.
    pub started_at: u64,
    /// The `name` setting.
    pub name: String,
    /// The games served.
    pub games: Vec<String>,
    /// The games not served, and why.
    pub games_refused: Vec<GameRefused>,
    /// The ports.
    pub ports: AdminPorts,
    /// The `capacity` setting.
    pub capacity: u32,
    /// Seated game sessions.
    pub seated: u32,
    /// Queued game sessions.
    pub queued: u32,
    /// `"<game>-<kind>"` → open lobbies (SEAT_API.md §8).
    pub lobbies: BTreeMap<String, u32>,
    /// UPnP.
    pub upnp: AdminUpnp,
    /// The stores.
    pub data: AdminData,
    /// The newest backup (Unix seconds), or `null`.
    pub last_backup_at: Option<u64>,
}

/// `GET /admin/v1/version`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AdminVersion {
    /// The release.
    pub version: String,
    /// `status.protocol`.
    pub protocol: u32,
    /// The source commit of the build, or `unknown`.
    pub commit: String,
    /// The build's target.
    pub target: String,
}

/// One entry of `GET /admin/v1/players` (§4.2).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AdminPlayer {
    /// The registered case.
    pub gamertag: String,
    /// One of [`PLAYER_STATES`].
    pub state: String,
    /// `playing` and `queued`: the session's game.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub game: Option<String>,
    /// `playing` with a lobby seat: the lobby.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lobby_id: Option<String>,
    /// When that state began (Unix seconds).
    pub since: u64,
}

/// `GET /admin/v1/players`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AdminPlayers {
    /// Playing, queued, online, then by name.
    pub players: Vec<AdminPlayer>,
}

/// `POST /admin/v1/players/{gamertag}/reset-pin` → 200 (`no-store`; the only time it is shown).
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResetPinAnswer {
    /// The registered case.
    pub gamertag: String,
    /// The new PIN.
    pub pin: String,
}

impl std::fmt::Debug for ResetPinAnswer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ResetPinAnswer")
            .field("gamertag", &self.gamertag)
            .field("pin", &"[REDACTED]")
            .finish()
    }
}

/// One ban.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AdminBan {
    /// The registered case.
    pub gamertag: String,
    /// When banned (Unix seconds; 0 for a ban older than this record).
    pub since: u64,
    /// The name's last keyed IP hash is banned too.
    pub with_ip_hash: bool,
}

/// `GET /admin/v1/bans`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AdminBans {
    /// By name.
    pub bans: Vec<AdminBan>,
}

/// `PUT /admin/v1/bans/{gamertag}` body.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BanPut {
    /// Also ban the name's last keyed IP hash.
    pub with_ip_hash: bool,
}

/// `GET /admin/v1/reports`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AdminReports {
    /// Oldest first (SEAT_API.md §7's `Report`).
    pub reports: Vec<Report>,
}

/// `POST /admin/v1/reports/{id}/close` body.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ReportClose {
    /// One of [`REPORT_OUTCOMES`].
    pub outcome: String,
}

/// `GET /admin/v1/settings` (§4.7); `PATCH` takes a JSON merge patch of it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AdminSettings {
    /// 1-48 characters.
    pub name: String,
    /// 1-1000.
    pub capacity: u32,
    /// LAN discovery (SERVER.md §11), live.
    pub lan_discovery: bool,
}

/// `GET /admin/v1/privacy`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AdminPrivacy {
    /// The Markdown served at `GET /privacy`.
    pub text: String,
    /// Lower-case hex SHA-256 of its bytes.
    pub version: String,
    /// `false` for the built-in text.
    pub custom: bool,
}

/// `PUT /admin/v1/privacy` body.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PrivacyPut {
    /// Markdown, 1 byte to [`ADMIN_PRIVACY_MAX`], UTF-8, no NUL.
    pub text: String,
}

/// `PUT` / `DELETE /admin/v1/privacy` → 200.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PrivacyVersion {
    /// The version now served.
    pub version: String,
}

/// `POST /admin/v1/restart` and `stop` → 202.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Draining {
    /// Always `true`.
    pub draining: bool,
}

/// One line of the log ring (§5).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LogLine {
    /// Increasing per boot, from 1.
    pub id: u64,
    /// Unix milliseconds.
    pub at: i64,
    /// `error`, `warn`, `info` or `debug`.
    pub level: String,
    /// A stable English event text (never an interpolated value).
    pub message: String,
    /// String, number or boolean values; never a PIN, token, key, secret, password or address.
    pub fields: serde_json::Map<String, serde_json::Value>,
}

/// `GET /admin/v1/logs?since=&wait=` (§5).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AdminLogs {
    /// Opaque: pass it back as `since`.
    pub cursor: String,
    /// Oldest first.
    pub lines: Vec<LogLine>,
    /// The cursor was of another boot or older than the ring: `lines` starts at the oldest held.
    pub dropped: bool,
}

/// One archive of `<data>/backups/` (§4.8).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AdminBackup {
    /// 1-64 of `[A-Za-z0-9-]`, e.g. `20261123T140000Z-manual`.
    pub id: String,
    /// The archive's size.
    pub bytes: u64,
    /// Unix seconds.
    pub created_at: u64,
    /// Made by the daily task (`-auto`), not by `POST` or the CLI.
    pub automatic: bool,
}

/// `GET /admin/v1/backups`, newest first.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AdminBackups {
    /// The archives.
    pub backups: Vec<AdminBackup>,
}

/// `CheckBind.state` values (SERVER.md §10 "`check` in detail").
pub const CHECK_BIND_STATES: [&str; 4] = ["ok", "in_use", "denied", "error"];

/// One local bind of `forzamp-server check` (SERVER.md §10): tried, then released at once.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CheckBind {
    /// The port tried.
    pub port: u16,
    /// One of [`CHECK_BIND_STATES`].
    pub state: String,
    /// A short English line unless `ok`; else `null`.
    pub message: Option<String>,
}

/// `check.binds`: TCP and UDP `port` on the bind address, and LAN discovery's UDP port.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CheckBinds {
    /// TCP `port`.
    pub tcp: CheckBind,
    /// UDP `port`.
    pub udp: CheckBind,
    /// UDP `lan_discovery_port` (address reuse, as the server binds it); `null` when LAN
    /// discovery is off.
    pub lan: Option<CheckBind>,
}

/// `forzamp-server check --json` (SERVER.md §10 "`check` in detail", §7.1): the local facts of
/// one data folder. A CLI answer on the server's own machine: it carries the data folder's path,
/// never a token or key.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CheckReport {
    /// A server holds this folder's `server.lock`.
    pub running: bool,
    /// The data folder (absolute when it exists).
    pub data_dir: String,
    /// The data folder exists (`false`: the defaults were used and nothing was created).
    pub data_exists: bool,
    /// `port` as `host` would resolve it (flags, `server.toml`, default).
    pub port: u16,
    /// The bind address as `host` would resolve it, IP text.
    pub bind: String,
    /// Running: the server's process id from `run.json`, or `null`.
    pub pid: Option<u32>,
    /// Running: `status.ports` of the running server; else `null`.
    pub ports: Option<AdminPorts>,
    /// Not running: the binds tried; else `null`.
    pub binds: Option<CheckBinds>,
    /// The §7.1 object: the running server's own, or this check's (mapped, then removed);
    /// `null` when running and its status could not be read.
    pub upnp: Option<AdminUpnp>,
    /// Running: why its status could not be read (a short English line), else `null`.
    pub status_error: Option<String>,
}
