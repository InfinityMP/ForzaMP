//! The `forzamp-server` process (docs/contracts/SERVER.md, CR-S155; OD-254): the one `ready` line
//! on standard output (§6), the exit codes (§13) and the fixed ports (§2). Mirror:
//! `packages/contracts/src/server.ts`.

use serde::{Deserialize, Serialize};

/// The default TCP and UDP port (§2).
pub const PORT_DEFAULT: u16 = 8140;
/// The LAN discovery port (§11).
pub const LAN_DISCOVERY_PORT: u16 = 8141;
/// `ready.event`.
pub const READY_EVENT: &str = "ready";

/// Exit 0: stopped (stop route, signal, console close).
pub const EXIT_STOPPED: i32 = 0;
/// Exit 1: an admin command's target does not exist (§10).
pub const EXIT_NOT_FOUND: i32 = 1;
/// Exit 2: bad arguments.
pub const EXIT_BAD_ARGUMENTS: i32 = 2;
/// Exit 3: the TCP or UDP port is busy.
pub const EXIT_PORT_BUSY: i32 = 3;
/// Exit 4: the data folder is unusable.
pub const EXIT_DATA_UNUSABLE: i32 = 4;
// Exit 5 is retired (M1b, §13) and never reused: a refused game is skipped and the server starts
// with the others, or with none (§4.2).
/// Exit 70: internal error.
pub const EXIT_INTERNAL: i32 = 70;

/// The `ready` line (§6), exactly one line of JSON, the only thing ever written to standard
/// output by the `host` role.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Ready {
    /// Always [`READY_EVENT`].
    pub event: String,
    /// The server's own process id.
    pub pid: u32,
    /// The bound TCP port, a bare integer (never an address).
    pub http: u16,
    /// The bound UDP port, a bare integer.
    pub udp: u16,
    /// The absolute data folder.
    pub data_dir: String,
    /// The release.
    pub version: String,
    /// `status.protocol`.
    pub protocol: u32,
    /// `status.games` (may be empty, §4.2).
    pub games: Vec<String>,
    /// M1b: `status.hostKey` (§3.1).
    pub host_key: String,
    /// Present (`true`) only when `--name` was given but ignored because `server.toml` already
    /// existed (ADMIN_API.md §3 clarification 4): the name in `server.toml` wins.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name_ignored: Option<bool>,
}

/// The LAN discovery query (§11): exactly this many bytes, [`LAN_QUERY_MAGIC`], the version
/// [`LAN_QUERY_VERSION`], then 16 random nonce bytes.
pub const LAN_QUERY_LEN: usize = 21;
/// The query's first four bytes, ASCII `FIDQ`.
pub const LAN_QUERY_MAGIC: [u8; 4] = *b"FIDQ";
/// The query's version byte.
pub const LAN_QUERY_VERSION: u8 = 1;
/// The answer's `v`.
pub const LAN_ANSWER_VERSION: u32 = 1;
/// The largest answer datagram (bytes).
pub const LAN_ANSWER_MAX: usize = 1_200;
/// Answers per second to one source address at most.
pub const LAN_PER_SOURCE_PER_SEC: u32 = 2;
/// Answers per second in all at most.
pub const LAN_TOTAL_PER_SEC: u32 = 20;

/// The LAN discovery answer (§11), one UTF-8 JSON object in one datagram of at most
/// [`LAN_ANSWER_MAX`] bytes. Fields are only added within `v` 1; clients ignore unknown ones.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LanAnswer {
    /// [`LAN_ANSWER_VERSION`].
    pub v: u32,
    /// The query's 16 nonce bytes as 32 lower-case hex.
    pub nonce: String,
    /// The `name` setting.
    pub name: String,
    /// `status.hostKey` (§3.1).
    pub host_key: String,
    /// The bound TCP `port`.
    pub http_port: u16,
    /// `http://<address>:<httpPort>`, the server's own IPv4 address on the interface the answer
    /// leaves by; never `0.0.0.0`.
    pub base_url: String,
    /// `status.udpPort`.
    pub udp_port: u16,
    /// `status.games` (may be empty).
    pub games: Vec<String>,
    /// `status.seated`.
    pub players: u32,
    /// `status.seatsTotal`.
    pub capacity: u32,
    /// `status.queued`.
    pub queued: u32,
    /// `players >= capacity`.
    pub full: bool,
    /// The release; dropped (second) when a long `name` would pass [`LAN_ANSWER_MAX`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// `status.protocol`.
    pub protocol: u32,
    /// `status.features`; dropped first when a long `name` would pass [`LAN_ANSWER_MAX`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub features: Option<Vec<String>>,
}
