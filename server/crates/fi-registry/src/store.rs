//! `registry.sqlite`: the schema, names and ids, locks and backoff, bans, friends, owner operations.

use crate::name_key;
use crate::pin::StoredPin;
use fi_protocol::registry::{
    self as reg, BACKOFF_FIRST_SECS, BACKOFF_MAX_SECS, GAMES, KNOWN_IP_HASHES, LOCK_AFTER_FAILURES,
    LOCK_FIRST_SECS, LOCK_MAX_SECS, NAME_FAILURES_PER_HOUR, REGISTRY_FLOOR,
};
use fi_protocol::seat::{FRIENDS_MAX, PENDING_OUT_MAX};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use std::path::Path;

const HOUR_MS: i64 = 3_600_000;
const DAY_MS: i64 = 86_400_000;
/// Wrong-PIN instants kept per name (enough to answer "past 20 in a rolling hour").
const FAIL_TIMES_KEPT: usize = 64;

/// The schema, one entry per `user_version` (never edited once released; append only).
const MIGRATIONS: &[&str] = &[
    r#"
CREATE TABLE profile (
    name_key TEXT PRIMARY KEY,
    gamertag TEXT NOT NULL,
    pin_hash TEXT NOT NULL,
    pepper_id INTEGER NOT NULL,
    ip_hash TEXT,
    known_ip_hashes TEXT NOT NULL DEFAULT '[]',
    banned INTEGER NOT NULL DEFAULT 0,
    fail_times TEXT NOT NULL DEFAULT '[]',
    backoff_last_wrong_ms INTEGER,
    backoff_window_secs INTEGER NOT NULL DEFAULT 0,
    backoff_next_ms INTEGER NOT NULL DEFAULT 0,
    seeded INTEGER NOT NULL DEFAULT 0,
    created_ms INTEGER NOT NULL,
    last_seen_ms INTEGER NOT NULL
) STRICT;
CREATE TABLE profile_game (
    name_key TEXT NOT NULL REFERENCES profile(name_key) ON DELETE CASCADE,
    game TEXT NOT NULL,
    xuid INTEGER NOT NULL UNIQUE,
    profile_id TEXT NOT NULL UNIQUE,
    PRIMARY KEY (name_key, game)
) STRICT;
CREATE TABLE pin_lock (
    name_key TEXT NOT NULL REFERENCES profile(name_key) ON DELETE CASCADE,
    ip_hash TEXT NOT NULL,
    failures INTEGER NOT NULL,
    locks INTEGER NOT NULL,
    locked_until_ms INTEGER NOT NULL,
    PRIMARY KEY (name_key, ip_hash)
) STRICT;
CREATE TABLE friend_edge (
    lo TEXT NOT NULL REFERENCES profile(name_key) ON DELETE CASCADE,
    hi TEXT NOT NULL REFERENCES profile(name_key) ON DELETE CASCADE,
    since_ms INTEGER NOT NULL,
    PRIMARY KEY (lo, hi),
    CHECK (lo < hi)
) STRICT;
CREATE INDEX friend_edge_hi ON friend_edge (hi);
CREATE TABLE friend_request (
    from_key TEXT NOT NULL REFERENCES profile(name_key) ON DELETE CASCADE,
    to_key TEXT NOT NULL REFERENCES profile(name_key) ON DELETE CASCADE,
    since_ms INTEGER NOT NULL,
    PRIMARY KEY (from_key, to_key)
) STRICT;
CREATE INDEX friend_request_to ON friend_request (to_key);
CREATE TABLE banned_ip_hash (
    ip_hash TEXT PRIMARY KEY,
    at_ms INTEGER NOT NULL
) STRICT;
CREATE TABLE retired_id (
    xuid INTEGER PRIMARY KEY,
    profile_id TEXT NOT NULL UNIQUE,
    at_ms INTEGER NOT NULL
) STRICT;
CREATE TABLE counter (
    name TEXT PRIMARY KEY,
    value INTEGER NOT NULL
) STRICT;
"#,
    r#"
CREATE TABLE pin_handout (
    xuid INTEGER PRIMARY KEY,
    pin_sealed BLOB NOT NULL,
    viewed_at INTEGER
) STRICT;
"#,
    // v3 (CR-S146): one name may hold the same XUID and profile id in both games (production's
    // one-XUID accounts); unique per game, and per name in code (seed, mint).
    r#"
CREATE TABLE profile_game_v3 (
    name_key TEXT NOT NULL REFERENCES profile(name_key) ON DELETE CASCADE,
    game TEXT NOT NULL,
    xuid INTEGER NOT NULL,
    profile_id TEXT NOT NULL,
    PRIMARY KEY (name_key, game),
    UNIQUE (game, xuid),
    UNIQUE (game, profile_id)
) STRICT;
INSERT INTO profile_game_v3 (name_key, game, xuid, profile_id)
    SELECT name_key, game, xuid, profile_id FROM profile_game;
DROP TABLE profile_game;
ALTER TABLE profile_game_v3 RENAME TO profile_game;
CREATE INDEX profile_game_xuid ON profile_game (xuid);
CREATE INDEX profile_game_profile_id ON profile_game (profile_id);
CREATE TABLE retired_id_v3 (
    xuid INTEGER NOT NULL,
    profile_id TEXT NOT NULL,
    at_ms INTEGER NOT NULL,
    PRIMARY KEY (xuid, profile_id)
) STRICT;
INSERT INTO retired_id_v3 (xuid, profile_id, at_ms) SELECT xuid, profile_id, at_ms FROM retired_id;
DROP TABLE retired_id;
ALTER TABLE retired_id_v3 RENAME TO retired_id;
CREATE INDEX retired_id_profile_id ON retired_id (profile_id);
"#,
    // v4 (CR-S152, SEAT_API.md): consent and abuse reports; no existing row changes.
    r#"
ALTER TABLE profile ADD COLUMN privacy_version TEXT;
ALTER TABLE profile ADD COLUMN privacy_at_ms INTEGER;
CREATE TABLE report (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    reporter_key TEXT NOT NULL,
    reporter_created_ms INTEGER NOT NULL,
    reporter_name TEXT NOT NULL,
    reported_key TEXT NOT NULL,
    reported_name TEXT NOT NULL,
    reported_created_ms INTEGER NOT NULL,
    reason TEXT NOT NULL CHECK (reason IN ('harassment','hate','sexual','threats','disruption','other')),
    details TEXT NOT NULL,
    created_ms INTEGER NOT NULL,
    status TEXT NOT NULL CHECK (status IN ('open','closed')),
    closed_ms INTEGER,
    outcome TEXT
) STRICT;
CREATE UNIQUE INDEX report_one_open ON report (reporter_key, reporter_created_ms) WHERE status = 'open';
CREATE INDEX report_created ON report (created_ms);
"#,
    // v5 (OD-254 M1, CR-S157, SEAT_API.md v1.5 §10.4): game session keys, kept as SHA-256 hashes
    // with a sliding 24 h life, so a server restart keeps the game signed in to its data server.
    // A profile delete removes its sessions (cascade).
    r#"
CREATE TABLE game_session (
    id TEXT PRIMARY KEY CHECK (length(id) = 32),
    key_sha256 BLOB NOT NULL UNIQUE CHECK (length(key_sha256) = 32),
    name_key TEXT NOT NULL REFERENCES profile (name_key) ON DELETE CASCADE,
    game TEXT NOT NULL,
    pin_hash TEXT NOT NULL,
    created_ms INTEGER NOT NULL,
    last_used_ms INTEGER NOT NULL
) STRICT;
CREATE INDEX game_session_name ON game_session (name_key);
CREATE INDEX game_session_used ON game_session (last_used_ms);
"#,
    // v6: the account at an Identity Provider a row belongs to; both NULL for a PIN profile.
    r#"
ALTER TABLE profile ADD COLUMN issuer TEXT;
ALTER TABLE profile ADD COLUMN uid TEXT;
CREATE UNIQUE INDEX profile_account ON profile (issuer, uid) WHERE uid IS NOT NULL;
"#,
];

/// The schema version this build writes (`user_version`).
pub const SCHEMA_VERSION: i64 = MIGRATIONS.len() as i64;

/// A database failure (the message never carries a value).
#[derive(Debug, thiserror::Error)]
#[error("registry store: {0}")]
pub struct StoreError(#[from] pub(crate) rusqlite::Error);

/// One game's ids of a name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GameId {
    /// One of `GAMES`.
    pub game: String,
    /// The XUID.
    pub xuid: u64,
    /// UUIDv4.
    pub profile_id: String,
}

/// A registered name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Profile {
    /// ASCII lower case of the name.
    pub key: String,
    /// The registered case.
    pub gamertag: String,
    /// Banned by the owner.
    pub banned: bool,
    /// One per game of `GAMES`, in that order.
    pub ids: Vec<GameId>,
    /// Imported by the seed (§7).
    pub seeded: bool,
    /// Registered or imported at (Unix ms).
    pub created_ms: i64,
    /// The privacy policy version accepted (SEAT_API.md §6.2), if any.
    pub privacy_version: Option<String>,
}

/// One row of [`Registry::bans`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BanRow {
    /// The registered case.
    pub gamertag: String,
    /// When banned (Unix ms); 0 for a ban recorded before the instant was kept.
    pub since_ms: i64,
    /// The name's last ip_hash is banned too.
    pub with_ip_hash: bool,
}

/// The key of a profile imported without a name.
pub fn nameless_key(fh2_xuid: u64) -> String {
    format!("~{fh2_xuid}")
}

impl Profile {
    /// Imported without a name (a reserved one) and not yet named at R1's PIN card.
    pub fn needs_name(&self) -> bool {
        self.gamertag.is_empty()
    }

    /// The ids of `game`.
    pub fn game(&self, game: &str) -> Option<&GameId> {
        self.ids.iter().find(|g| g.game == game)
    }

    /// The `profiles` of the seat answers (SEAT_API.md §2.2).
    pub fn vm_profiles(&self) -> Vec<reg::VmProfile> {
        self.ids
            .iter()
            .map(|g| reg::VmProfile {
                game: g.game.clone(),
                profile_id: g.profile_id.clone(),
                xuid: g.xuid.to_string(),
            })
            .collect()
    }
}

/// Why a registration is refused (in the contract's order after the buckets).
#[derive(Debug, thiserror::Error)]
pub enum RegisterError {
    /// The ip_hash is banned.
    #[error("banned")]
    Banned,
    /// 400 `NAME_INVALID` (the name rule).
    #[error("name invalid")]
    NameInvalid(&'static str),
    /// 400 `NAME_INVALID` (a restore's `pin` is not 6 digits).
    #[error("pin invalid")]
    PinInvalid,
    /// 403 `NAME_RESERVED`.
    #[error("name reserved")]
    Reserved,
    /// 409 `NAME_REGISTERED`.
    #[error("name taken")]
    Taken,
    /// The store failed.
    #[error(transparent)]
    Store(#[from] StoreError),
}

impl From<rusqlite::Error> for RegisterError {
    fn from(e: rusqlite::Error) -> Self {
        Self::Store(StoreError(e))
    }
}

/// Which lock of the PIN gate refused (SEAT_API.md §9.2; every one is 429 on the wire).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LockScope {
    /// The (name, ip_hash) pair.
    Pair,
    /// The name's backoff for addresses it does not know.
    Name,
    /// The VM-wide "known addresses only" hour.
    Global,
}

impl LockScope {
    /// Its name (tests, diagnostics).
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pair => "pair",
            Self::Name => "name",
            Self::Global => "global",
        }
    }
}

/// Why a verify stops before the PIN is checked.
#[derive(Debug, thiserror::Error)]
pub enum VerifyRefusal {
    /// The ip_hash or the name is banned (403).
    #[error("banned")]
    Banned,
    /// Nobody holds the name (404 `PROFILE_NOT_FOUND`; counted like a wrong PIN).
    #[error("unknown name")]
    Unknown,
    /// The profile has no name yet (found by no seat route, SEAT_API.md §2.3).
    #[error("name required")]
    NameRequired,
    /// 429 `RATE_LIMITED` (§9.2).
    #[error("locked")]
    Locked {
        /// Seconds until a try is allowed.
        retry_after_secs: u64,
        /// Which lock.
        scope: LockScope,
    },
    /// The store failed.
    #[error(transparent)]
    Store(#[from] StoreError),
}

impl From<rusqlite::Error> for VerifyRefusal {
    fn from(e: rusqlite::Error) -> Self {
        Self::Store(StoreError(e))
    }
}

/// Why [`Registry::set_imported_name`] refused.
#[derive(Debug, thiserror::Error)]
pub enum ClaimNameError {
    /// No profile holds the XUID.
    #[error("unknown profile")]
    Unknown,
    /// The profile already has a name.
    #[error("already named")]
    AlreadyNamed,
    /// 422 `REGISTRY.NAME_INVALID {rule}`.
    #[error("name invalid")]
    Invalid(&'static str),
    /// 409 `REGISTRY.NAME_RESERVED`.
    #[error("name reserved")]
    Reserved,
    /// 409 `REGISTRY.NAME_TAKEN`.
    #[error("name taken")]
    Taken,
    /// The store failed.
    #[error(transparent)]
    Store(#[from] StoreError),
}

impl From<rusqlite::Error> for ClaimNameError {
    fn from(e: rusqlite::Error) -> Self {
        Self::Store(StoreError(e))
    }
}

/// A verify attempt reserved by [`Registry::verify_begin`].
#[derive(Clone)]
pub struct Attempt {
    /// The name.
    pub profile: Profile,
    /// Its stored hash, to verify off the lock.
    pub stored: StoredPin,
    /// Wrong PINs left before the pair's next lock (already counted; tests).
    pub attempts_left: u32,
    /// When the attempt was reserved (Unix ms).
    pub at_ms: i64,
}

impl std::fmt::Debug for Attempt {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Attempt")
            .field("name", &self.profile.key)
            .field("attempts_left", &self.attempts_left)
            .finish_non_exhaustive()
    }
}

/// A friend row's state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FriendState {
    /// Both sides.
    Accepted,
    /// The other side asked.
    Incoming,
    /// The caller asked.
    Outgoing,
}

impl FriendState {
    /// The wire value.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Accepted => "accepted",
            Self::Incoming => "incoming",
            Self::Outgoing => "outgoing",
        }
    }
}

/// How two names relate (`LobbyMember.friend`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Relation {
    /// The same name.
    SelfName,
    /// Accepted friends.
    Friends,
    /// The first asked the second.
    Outgoing,
    /// The second asked the first.
    Incoming,
    /// Nothing.
    None,
}

impl Relation {
    /// The wire value.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::SelfName => "self",
            Self::Friends => "friends",
            Self::Outgoing => "outgoing",
            Self::Incoming => "incoming",
            Self::None => "none",
        }
    }
}

/// One row of a friend list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FriendRow {
    /// The other name.
    pub other: Profile,
    /// Its state relative to the caller.
    pub state: FriendState,
    /// When the edge or request was created (Unix ms).
    pub since_ms: i64,
}

/// What `POST /seat/v1/friends` did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FriendAdded {
    /// The other name.
    pub other: Profile,
    /// `Outgoing` (a new request, `pending`) or `Accepted` (the reverse request was pending).
    pub state: FriendState,
    /// When.
    pub since_ms: i64,
}

/// Why a friend request or accept is refused (SEAT_API.md §5.2).
#[derive(Debug, thiserror::Error)]
pub enum FriendError {
    /// 404 `FRIEND_UNKNOWN` (no such live name, a nameless or a banned profile).
    #[error("unknown")]
    Unknown,
    /// 400 `FRIEND_SELF`.
    #[error("self")]
    SelfName,
    /// 409 `FRIEND_EXISTS`.
    #[error("exists")]
    Exists,
    /// 409 `FRIEND_PENDING` (already asked).
    #[error("pending")]
    Pending,
    /// 404 `REQUEST_NOT_FOUND` (accept without a pending request).
    #[error("no request")]
    RequestNotFound,
    /// 409 `FRIEND_LIMIT`.
    #[error("limit")]
    Limit {
        /// `friends` | `outgoing`.
        limit: &'static str,
        /// The cap.
        max: usize,
    },
    /// The store failed.
    #[error(transparent)]
    Store(#[from] StoreError),
}

impl From<rusqlite::Error> for FriendError {
    fn from(e: rusqlite::Error) -> Self {
        Self::Store(StoreError(e))
    }
}

/// The registry: one SQLite connection (the service holds it behind one mutex).
pub struct Registry {
    pub(crate) conn: Connection,
    extra_reserved: Vec<String>,
}

impl std::fmt::Debug for Registry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Registry").finish_non_exhaustive()
    }
}

struct Backoff {
    fail_times: Vec<i64>,
    last_wrong_ms: Option<i64>,
    window_secs: i64,
    next_ms: i64,
    known: Vec<String>,
}

impl Backoff {
    fn active(&self, now: i64) -> bool {
        self.last_wrong_ms.is_some_and(|t| now < t + DAY_MS)
    }
}

fn json_list<T: serde::de::DeserializeOwned>(text: &str) -> Vec<T> {
    serde_json::from_str(text).unwrap_or_default()
}

fn to_json<T: serde::Serialize>(v: &T) -> String {
    serde_json::to_string(v).unwrap_or_else(|_| "[]".to_owned())
}

fn xuid_sql(x: u64) -> i64 {
    i64::try_from(x).unwrap_or(i64::MAX)
}

impl Registry {
    /// Opens (creating and migrating) `registry.sqlite` at `path`.
    pub fn open(path: &Path) -> Result<Self, StoreError> {
        Self::init(Connection::open(path)?)
    }

    /// An in-memory registry (tests, the seed's dry run).
    pub fn open_in_memory() -> Result<Self, StoreError> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(conn: Connection) -> Result<Self, StoreError> {
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             PRAGMA foreign_keys = ON;
             PRAGMA busy_timeout = 5000;",
        )?;
        let version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        let current = i64::try_from(MIGRATIONS.len()).unwrap_or(i64::MAX);
        for (i, sql) in MIGRATIONS
            .iter()
            .enumerate()
            .skip(usize::try_from(version).unwrap_or(0))
        {
            let tx = conn.unchecked_transaction()?;
            tx.execute_batch(sql)?;
            tx.execute_batch(&format!("PRAGMA user_version = {}", i + 1))?;
            tx.commit()?;
        }
        let version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if version != current {
            return Err(StoreError(rusqlite::Error::InvalidQuery));
        }
        Self::mint_missing_game_ids(&conn)?;
        Ok(Self {
            conn,
            extra_reserved: Vec::new(),
        })
    }

    /// Mints the (name, game) ids a file lacks for a game of `GAMES` (REGISTRY_API.md §2.2, CR-S177:
    /// a build that knows `fh3` opening a file that holds only `fh2` and `fm5`). One transaction,
    /// names in `name_key` order, XUIDs above the counter and every stored or retired XUID, fresh
    /// profile ids. Existing rows are never touched; a second run finds nothing missing.
    ///
    /// The transaction is IMMEDIATE: it takes the write lock before it reads what is missing, so
    /// two processes opening an unminted file at once take turns (the busy timeout) and the
    /// second finds nothing to mint, instead of failing on a stale snapshot (`BUSY_SNAPSHOT`).
    fn mint_missing_game_ids(conn: &Connection) -> Result<(), rusqlite::Error> {
        let tx = Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
        let mut missing: Vec<(String, &str)> = Vec::new();
        {
            let mut keys = tx.prepare("SELECT name_key FROM profile ORDER BY name_key")?;
            let keys: Vec<String> = keys
                .query_map([], |r| r.get(0))?
                .collect::<Result<_, _>>()?;
            let mut has =
                tx.prepare("SELECT 1 FROM profile_game WHERE name_key = ?1 AND game = ?2")?;
            for key in keys {
                for game in GAMES {
                    if !has.exists(params![key, game])? {
                        missing.push((key.clone(), game));
                    }
                }
            }
        }
        if missing.is_empty() {
            return Ok(());
        }
        // Above everything allocated so far, so a new id never lands in a gap.
        let counter: i64 = tx
            .query_row("SELECT value FROM counter WHERE name = 'xuid'", [], |r| {
                r.get(0)
            })
            .optional()?
            .unwrap_or(xuid_sql(REGISTRY_FLOOR));
        let stored_max: i64 = tx.query_row(
            "SELECT MAX(
                COALESCE((SELECT MAX(xuid) FROM profile_game), 0),
                COALESCE((SELECT MAX(xuid) FROM retired_id), 0)) + 1",
            [],
            |r| r.get(0),
        )?;
        // Ids below the registry floor are imports; only ids at or above it move the counter.
        let base = counter.max(stored_max.max(xuid_sql(REGISTRY_FLOOR)));
        tx.execute(
            "INSERT INTO counter (name, value) VALUES ('xuid', ?1)
             ON CONFLICT (name) DO UPDATE SET value = excluded.value",
            params![base],
        )?;
        for (key, game) in missing {
            let xuid = Self::next_xuid(&tx)?;
            let pid = Self::fresh_profile_id(&tx)?;
            tx.execute(
                "INSERT INTO profile_game (name_key, game, xuid, profile_id) VALUES (?1, ?2, ?3, ?4)",
                params![key, game, xuid_sql(xuid), pid],
            )?;
        }
        tx.commit()
    }

    /// The periodic checkpoint, `PRAGMA wal_checkpoint(PASSIVE)`: it never waits (no busy
    /// handler), so the registry's lock is held only for the copy; what a reader of another
    /// connection (a backup, the owner's CLI) still needs is left for the next run.
    pub fn checkpoint(&self) -> Result<(), StoreError> {
        Ok(self
            .conn
            .query_row("PRAGMA wal_checkpoint(PASSIVE)", [], |_| Ok(()))?)
    }

    /// How long [`Registry::checkpoint_truncate`] waits for another connection.
    pub const STOP_CHECKPOINT_WAIT: std::time::Duration = std::time::Duration::from_millis(250);

    /// The stop's checkpoint, `PRAGMA wal_checkpoint(TRUNCATE)`: the WAL folded into the file and
    /// emptied, once nothing waits on the registry; it waits at most
    /// [`Registry::STOP_CHECKPOINT_WAIT`] for another connection (then the WAL is left for the
    /// next start).
    pub fn checkpoint_truncate(&self) -> Result<(), StoreError> {
        self.conn.busy_timeout(Self::STOP_CHECKPOINT_WAIT)?;
        let r = self
            .conn
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()));
        self.conn.busy_timeout(std::time::Duration::from_secs(5))?;
        Ok(r?)
    }

    /// The schema version (`user_version`).
    pub fn schema_version(&self) -> Result<i64, StoreError> {
        Ok(self
            .conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))?)
    }

    /// Names the owner reserved on the VM (config), besides `RESERVED_NAMES`.
    pub fn set_extra_reserved(&mut self, names: Vec<String>) {
        self.extra_reserved = names.iter().map(|n| name_key(n)).collect();
    }

    /// The keys of every reserved name (`RESERVED_NAMES` and the owner's).
    pub fn reserved_keys(&self) -> Vec<String> {
        let mut out: Vec<String> = reg::RESERVED_NAMES
            .iter()
            .map(|s| (*s).to_owned())
            .collect();
        out.extend(self.extra_reserved.iter().cloned());
        out
    }

    /// Whether `name` is reserved.
    pub fn is_reserved(&self, name: &str) -> bool {
        reg::is_reserved(name) || self.extra_reserved.contains(&name_key(name))
    }

    // ---- lookups ------------------------------------------------------------------------------

    fn load(conn: &Connection, key: &str) -> Result<Option<Profile>, rusqlite::Error> {
        let row = conn
            .query_row(
                "SELECT gamertag, banned, seeded, created_ms, privacy_version FROM profile
                 WHERE name_key = ?1",
                params![key],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, i64>(1)? != 0,
                        r.get::<_, i64>(2)? != 0,
                        r.get::<_, i64>(3)?,
                        r.get::<_, Option<String>>(4)?,
                    ))
                },
            )
            .optional()?;
        let Some((gamertag, banned, seeded, created_ms, privacy_version)) = row else {
            return Ok(None);
        };
        let mut stmt = conn.prepare_cached(
            "SELECT game, xuid, profile_id FROM profile_game WHERE name_key = ?1",
        )?;
        let mut ids: Vec<GameId> = stmt
            .query_map(params![key], |r| {
                Ok(GameId {
                    game: r.get(0)?,
                    xuid: u64::try_from(r.get::<_, i64>(1)?).unwrap_or(0),
                    profile_id: r.get(2)?,
                })
            })?
            .collect::<Result<_, _>>()?;
        ids.sort_by_key(|g| {
            GAMES
                .iter()
                .position(|x| *x == g.game)
                .unwrap_or(usize::MAX)
        });
        Ok(Some(Profile {
            key: key.to_owned(),
            gamertag,
            banned,
            ids,
            seeded,
            created_ms,
            privacy_version,
        }))
    }

    /// The name with key `key`.
    pub fn profile(&self, key: &str) -> Result<Option<Profile>, StoreError> {
        Ok(Self::load(&self.conn, key)?)
    }

    /// The name `name` (any case).
    pub fn profile_by_name(&self, name: &str) -> Result<Option<Profile>, StoreError> {
        self.profile(&name_key(name))
    }

    /// The name holding `xuid` (any game).
    pub fn profile_by_xuid(&self, xuid: u64) -> Result<Option<Profile>, StoreError> {
        let key: Option<String> = self
            .conn
            .query_row(
                // One name holds a XUID (both games may share it, CR-S146).
                "SELECT name_key FROM profile_game WHERE xuid = ?1 LIMIT 1",
                params![xuid_sql(xuid)],
                |r| r.get(0),
            )
            .optional()?;
        match key {
            Some(k) => self.profile(&k),
            None => Ok(None),
        }
    }

    /// Names registered (diagnostics, tests).
    pub fn count(&self) -> Result<u64, StoreError> {
        let n: i64 = self
            .conn
            .query_row("SELECT COUNT(*) FROM profile", [], |r| r.get(0))?;
        Ok(u64::try_from(n).unwrap_or(0))
    }

    /// The live, named profile `name` (any case): what every seat route finds by name. A
    /// nameless import (§2.3) is found by none, whatever key is asked.
    pub fn named(&self, name: &str) -> Result<Option<Profile>, StoreError> {
        Ok(self.profile_by_name(name)?.filter(|p| !p.needs_name()))
    }

    /// The current PIN hash of `key` (presences and seat sessions are bound to it, SEAT_API.md
    /// §4.2); `None` when the name is gone.
    pub fn pin_hash(&self, key: &str) -> Result<Option<String>, StoreError> {
        Ok(self
            .conn
            .query_row(
                "SELECT pin_hash FROM profile WHERE name_key = ?1",
                params![key],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// `PUT /seat/v1/privacy`: stores the accepted `version` (or, `None`, withdraws). Answers
    /// whether the profile exists.
    pub fn set_privacy(
        &mut self,
        key: &str,
        version: Option<&str>,
        now: i64,
    ) -> Result<bool, StoreError> {
        let n = self.conn.execute(
            "UPDATE profile SET privacy_version = ?2, privacy_at_ms = ?3 WHERE name_key = ?1",
            params![key, version, version.map(|_| now)],
        )?;
        Ok(n == 1)
    }

    /// Whether `ip_hash` is banned.
    pub fn ip_banned(&self, ip_hash: &str) -> Result<bool, StoreError> {
        Ok(self
            .conn
            .query_row(
                "SELECT 1 FROM banned_ip_hash WHERE ip_hash = ?1",
                params![ip_hash],
                |_| Ok(()),
            )
            .optional()?
            .is_some())
    }

    // ---- registration -------------------------------------------------------------------------

    /// The checks of a registration that need no hash, in SEAT_API.md §3.2's order (name rule, a
    /// restore's `pin` format, reserved, taken), so the service hashes only a registration that
    /// can succeed. An incoming PIN is any 6 digits: the repeated/run rule is for minting only.
    pub fn check_new(&self, gamertag: &str, pin: Option<&str>) -> Result<(), RegisterError> {
        if let Some(rule) = reg::name_rule(gamertag) {
            return Err(RegisterError::NameInvalid(rule));
        }
        if pin.is_some_and(|p| !fi_protocol::seat::pin_format_ok(p)) {
            return Err(RegisterError::PinInvalid);
        }
        if self.is_reserved(gamertag) {
            return Err(RegisterError::Reserved);
        }
        if self.profile_by_name(gamertag)?.is_some() {
            return Err(RegisterError::Taken);
        }
        Ok(())
    }

    fn next_xuid(tx: &Transaction<'_>) -> Result<u64, rusqlite::Error> {
        let mut next: i64 = tx
            .query_row("SELECT value FROM counter WHERE name = 'xuid'", [], |r| {
                r.get(0)
            })
            .optional()?
            .unwrap_or(xuid_sql(REGISTRY_FLOOR));
        loop {
            let used: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM profile_game WHERE xuid = ?1)
                        OR EXISTS(SELECT 1 FROM retired_id WHERE xuid = ?1)",
                params![next],
                |r| r.get(0),
            )?;
            if !used {
                break;
            }
            next += 1;
        }
        tx.execute(
            "INSERT INTO counter (name, value) VALUES ('xuid', ?1)
             ON CONFLICT (name) DO UPDATE SET value = excluded.value",
            params![next + 1],
        )?;
        Ok(u64::try_from(next).unwrap_or(0))
    }

    fn fresh_profile_id(tx: &Transaction<'_>) -> Result<String, rusqlite::Error> {
        loop {
            let id = uuid::Uuid::new_v4().to_string();
            let used: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM profile_game WHERE profile_id = ?1)
                    OR EXISTS(SELECT 1 FROM retired_id WHERE profile_id = ?1)",
                params![id],
                |r| r.get(0),
            )?;
            if !used {
                return Ok(id);
            }
        }
    }

    /// Registers `gamertag` with the hashed PIN from `ip_hash`; mints one XUID and profile id per
    /// game. Re-checks the rules (a concurrent registration of the same key loses with `Taken`).
    pub fn register(
        &mut self,
        gamertag: &str,
        stored: &StoredPin,
        ip_hash: &str,
        now: i64,
    ) -> Result<Profile, RegisterError> {
        if self.ip_banned(ip_hash)? {
            return Err(RegisterError::Banned);
        }
        if let Some(rule) = reg::name_rule(gamertag) {
            return Err(RegisterError::NameInvalid(rule));
        }
        if self.is_reserved(gamertag) {
            return Err(RegisterError::Reserved);
        }
        self.insert_profile(gamertag, stored, ip_hash, now)
    }

    /// A new row for `gamertag`, whose rules the caller checked; `Taken` when there is one.
    pub(crate) fn insert_profile(
        &mut self,
        gamertag: &str,
        stored: &StoredPin,
        ip_hash: &str,
        now: i64,
    ) -> Result<Profile, RegisterError> {
        let key = name_key(gamertag);
        let tx = self.conn.transaction()?;
        let inserted = tx.execute(
            "INSERT INTO profile (name_key, gamertag, pin_hash, pepper_id, ip_hash, known_ip_hashes,
                created_ms, last_seen_ms)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7) ON CONFLICT (name_key) DO NOTHING",
            params![
                key,
                gamertag,
                stored.phc,
                i64::from(stored.pepper_id),
                ip_hash,
                to_json(&vec![ip_hash.to_owned()]),
                now
            ],
        )?;
        if inserted == 0 {
            return Err(RegisterError::Taken);
        }
        for game in GAMES {
            let xuid = Self::next_xuid(&tx)?;
            let pid = Self::fresh_profile_id(&tx)?;
            tx.execute(
                "INSERT INTO profile_game (name_key, game, xuid, profile_id) VALUES (?1, ?2, ?3, ?4)",
                params![key, game, xuid_sql(xuid), pid],
            )?;
        }
        tx.commit()?;
        Ok(
            Self::load(&self.conn, &key)?
                .ok_or(StoreError(rusqlite::Error::QueryReturnedNoRows))?,
        )
    }

    /// Inserts an imported name with given ids (the seed, §7); `None` ids are minted.
    pub(crate) fn insert_imported(
        tx: &Transaction<'_>,
        gamertag: &str,
        fh2_xuid: u64,
        stored: &StoredPin,
        ids: &[(&str, Option<u64>, Option<String>)],
        now: i64,
    ) -> Result<String, rusqlite::Error> {
        // An empty gamertag is a nameless import (a reserved name, REGISTRY_API.md §2.1): its key
        // is `~<fh2 xuid>`, which no valid name (letters and digits) can equal.
        let key = if gamertag.is_empty() {
            nameless_key(fh2_xuid)
        } else {
            name_key(gamertag)
        };
        tx.execute(
            "INSERT INTO profile (name_key, gamertag, pin_hash, pepper_id, seeded, created_ms,
                last_seen_ms) VALUES (?1, ?2, ?3, ?4, 1, ?5, ?5)",
            params![key, gamertag, stored.phc, i64::from(stored.pepper_id), now],
        )?;
        for game in GAMES {
            let given = ids.iter().find(|(g, _, _)| *g == game);
            let xuid = match given.and_then(|(_, x, _)| *x) {
                Some(x) => x,
                None => Self::next_xuid(tx)?,
            };
            let pid = match given.and_then(|(_, _, p)| p.clone()) {
                Some(p) => p,
                None => Self::fresh_profile_id(tx)?,
            };
            tx.execute(
                "INSERT INTO profile_game (name_key, game, xuid, profile_id) VALUES (?1, ?2, ?3, ?4)",
                params![key, game, xuid_sql(xuid), pid],
            )?;
        }
        Ok(key)
    }

    pub(crate) fn transaction(&mut self) -> Result<Transaction<'_>, StoreError> {
        Ok(self.conn.transaction()?)
    }

    // ---- verify -------------------------------------------------------------------------------

    fn backoff(conn: &Connection, key: &str) -> Result<Option<Backoff>, rusqlite::Error> {
        conn.query_row(
            "SELECT fail_times, backoff_last_wrong_ms, backoff_window_secs, backoff_next_ms,
                known_ip_hashes FROM profile WHERE name_key = ?1",
            params![key],
            |r| {
                Ok(Backoff {
                    fail_times: json_list(&r.get::<_, String>(0)?),
                    last_wrong_ms: r.get(1)?,
                    window_secs: r.get(2)?,
                    next_ms: r.get(3)?,
                    known: json_list(&r.get::<_, String>(4)?),
                })
            },
        )
        .optional()
    }

    /// The gates of a verify (or a PIN change) before the PIN is checked, in the contract's order
    /// after the buckets: ip_hash ban → name lookup → the global "known addresses only" hour
    /// (`global_retry_secs` is `Some` while it holds) → the (name, ip_hash) lock → the name's
    /// backoff → the name's ban. Answers the stored hash to verify off the lock.
    pub fn verify_gate(
        &self,
        gamertag: &str,
        ip_hash: &str,
        global_retry_secs: Option<u64>,
        now: i64,
    ) -> Result<(Profile, StoredPin), VerifyRefusal> {
        self.gate(gamertag, ip_hash, global_retry_secs, false, now)
    }

    /// [`Self::verify_gate`] and its order; `erasure` (a self delete, SEAT_API.md §3.3) skips
    /// both bans: a banned name and a banned ip_hash may still erase the name.
    fn gate(
        &self,
        gamertag: &str,
        ip_hash: &str,
        global_retry_secs: Option<u64>,
        erasure: bool,
        now: i64,
    ) -> Result<(Profile, StoredPin), VerifyRefusal> {
        if !erasure && self.ip_banned(ip_hash)? {
            return Err(VerifyRefusal::Banned);
        }
        let key = name_key(gamertag);
        let Some(profile) = Self::load(&self.conn, &key)? else {
            if let Some(retry) = global_retry_secs {
                return Err(VerifyRefusal::Locked {
                    retry_after_secs: retry,
                    scope: LockScope::Global,
                });
            }
            return Err(VerifyRefusal::Unknown);
        };
        if profile.needs_name() {
            return Err(VerifyRefusal::NameRequired);
        }
        let b = Self::backoff(&self.conn, &key)?.ok_or(VerifyRefusal::Unknown)?;
        let known = b.known.iter().any(|k| k == ip_hash);
        if let Some(retry) = global_retry_secs
            && !known
        {
            return Err(VerifyRefusal::Locked {
                retry_after_secs: retry,
                scope: LockScope::Global,
            });
        }
        let locked_until: Option<i64> = self
            .conn
            .query_row(
                "SELECT locked_until_ms FROM pin_lock WHERE name_key = ?1 AND ip_hash = ?2",
                params![key, ip_hash],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(until) = locked_until
            && until > now
        {
            return Err(VerifyRefusal::Locked {
                retry_after_secs: secs_until(until, now),
                scope: LockScope::Pair,
            });
        }
        if b.active(now) && !known && now < b.next_ms {
            return Err(VerifyRefusal::Locked {
                retry_after_secs: secs_until(b.next_ms, now),
                scope: LockScope::Name,
            });
        }
        if profile.banned && !erasure {
            return Err(VerifyRefusal::Banned);
        }
        let stored = self.stored_pin(&key)?;
        Ok((profile, stored))
    }

    /// The gates of [`Self::verify_gate`] **and the attempt reserved as a wrong PIN**, in one call
    /// under the store's lock (B1 security review #1): the pair's count, the name's rolling hour and
    /// its backoff window move before the PIN is checked, so concurrent verifies can never pass a
    /// lock that the earlier ones would have set. A correct PIN then releases the reservation with
    /// [`Self::verify_settle_ok`]; a wrong one keeps it (nothing more to record). The answer's
    /// `attempts_left` is the value for a wrong PIN.
    pub fn verify_begin(
        &mut self,
        gamertag: &str,
        ip_hash: &str,
        global_retry_secs: Option<u64>,
        now: i64,
    ) -> Result<Attempt, VerifyRefusal> {
        self.begin(gamertag, ip_hash, global_retry_secs, false, now)
    }

    /// [`Self::verify_begin`] for a self delete: the same locks and counting, no ban check.
    pub fn verify_begin_erasure(
        &mut self,
        gamertag: &str,
        ip_hash: &str,
        global_retry_secs: Option<u64>,
        now: i64,
    ) -> Result<Attempt, VerifyRefusal> {
        self.begin(gamertag, ip_hash, global_retry_secs, true, now)
    }

    fn begin(
        &mut self,
        gamertag: &str,
        ip_hash: &str,
        global_retry_secs: Option<u64>,
        erasure: bool,
        now: i64,
    ) -> Result<Attempt, VerifyRefusal> {
        let (profile, stored) = self.gate(gamertag, ip_hash, global_retry_secs, erasure, now)?;
        let attempts_left = self.verify_wrong(&profile.key, ip_hash, now)?;
        Ok(Attempt {
            profile,
            stored,
            attempts_left,
            at_ms: now,
        })
    }

    /// A correct PIN after [`Self::verify_begin`]: drops the reserved wrong-PIN instant from the
    /// name's hour, then [`Self::verify_ok`] (which clears the pair's count and lock).
    pub fn verify_settle_ok(
        &mut self,
        attempt: &Attempt,
        ip_hash: &str,
        now: i64,
    ) -> Result<Profile, StoreError> {
        let key = attempt.profile.key.clone();
        if let Some(mut b) = Self::backoff(&self.conn, &key)?
            && let Some(pos) = b.fail_times.iter().rposition(|&t| t == attempt.at_ms)
        {
            b.fail_times.remove(pos);
            self.conn.execute(
                "UPDATE profile SET fail_times = ?2 WHERE name_key = ?1",
                params![key, to_json(&b.fail_times)],
            )?;
        }
        self.verify_ok(&key, ip_hash, now)
    }

    /// An attempt whose PIN was never checked (the Argon2 work failed): drops the reserved
    /// wrong-PIN instant from the name's hour and takes one failure back from the pair's count
    /// (SEAT review I4). A lock this very attempt set stays (its count is already reset); callers
    /// take the Argon2 permit before [`Self::verify_begin`], so only a failed hash thread gets here.
    pub fn verify_abort(&mut self, attempt: &Attempt, ip_hash: &str) -> Result<(), StoreError> {
        let key = attempt.profile.key.clone();
        let tx = self.conn.transaction()?;
        if let Some(mut b) = Self::backoff(&tx, &key)?
            && let Some(pos) = b.fail_times.iter().rposition(|&t| t == attempt.at_ms)
        {
            b.fail_times.remove(pos);
            tx.execute(
                "UPDATE profile SET fail_times = ?2 WHERE name_key = ?1",
                params![key, to_json(&b.fail_times)],
            )?;
        }
        tx.execute(
            "UPDATE pin_lock SET failures = failures - 1
             WHERE name_key = ?1 AND ip_hash = ?2 AND failures > 0",
            params![key, ip_hash],
        )?;
        tx.commit()?;
        Ok(())
    }

    fn stored_pin(&self, key: &str) -> Result<StoredPin, rusqlite::Error> {
        self.conn.query_row(
            "SELECT pin_hash, pepper_id FROM profile WHERE name_key = ?1",
            params![key],
            |r| {
                Ok(StoredPin {
                    phc: r.get(0)?,
                    pepper_id: u8::try_from(r.get::<_, i64>(1)?).unwrap_or(0),
                })
            },
        )
    }

    /// Records a wrong PIN for `key` from `ip_hash`: the pair's count (5 → a lock of 15 min,
    /// doubling to 24 h) and the name's rolling hour (past 20 → the backoff). Answers
    /// `attemptsLeft` before the pair's next lock (0 when this one locked it).
    pub fn verify_wrong(&mut self, key: &str, ip_hash: &str, now: i64) -> Result<u32, StoreError> {
        let tx = self.conn.transaction()?;
        let row: Option<(i64, i64)> = tx
            .query_row(
                "SELECT failures, locks FROM pin_lock WHERE name_key = ?1 AND ip_hash = ?2",
                params![key, ip_hash],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let (mut failures, mut locks) = row.unwrap_or((0, 0));
        failures += 1;
        let mut locked_until = 0;
        let after = i64::from(LOCK_AFTER_FAILURES);
        let attempts_left = if failures >= after {
            let shift = u32::try_from(locks.clamp(0, 16)).unwrap_or(16);
            let secs = LOCK_FIRST_SECS
                .saturating_mul(1u64 << shift)
                .min(LOCK_MAX_SECS);
            locked_until = now + i64::try_from(secs).unwrap_or(i64::MAX / 2) * 1000;
            locks += 1;
            failures = 0;
            0
        } else {
            u32::try_from(after - failures).unwrap_or(0)
        };
        tx.execute(
            "INSERT INTO pin_lock (name_key, ip_hash, failures, locks, locked_until_ms)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT (name_key, ip_hash) DO UPDATE SET failures = excluded.failures,
                locks = excluded.locks, locked_until_ms = excluded.locked_until_ms",
            params![key, ip_hash, failures, locks, locked_until],
        )?;
        if let Some(mut b) = Self::backoff(&tx, key)? {
            let known = b.known.iter().any(|k| k == ip_hash);
            b.fail_times.retain(|&t| t > now - HOUR_MS);
            b.fail_times.push(now);
            if b.fail_times.len() > FAIL_TIMES_KEPT {
                let drop = b.fail_times.len() - FAIL_TIMES_KEPT;
                b.fail_times.drain(..drop);
            }
            let was_active = b.active(now);
            let past = b.fail_times.len() > NAME_FAILURES_PER_HOUR as usize;
            if was_active || past {
                if !was_active {
                    b.window_secs = i64::try_from(BACKOFF_FIRST_SECS).unwrap_or(60);
                    b.next_ms = now + b.window_secs * 1000;
                } else if !known {
                    b.window_secs = (b.window_secs.max(1) * 2).clamp(
                        i64::try_from(BACKOFF_FIRST_SECS).unwrap_or(60),
                        i64::try_from(BACKOFF_MAX_SECS).unwrap_or(3600),
                    );
                    b.next_ms = now + b.window_secs * 1000;
                }
                b.last_wrong_ms = Some(now);
            }
            tx.execute(
                "UPDATE profile SET fail_times = ?2, backoff_last_wrong_ms = ?3,
                    backoff_window_secs = ?4, backoff_next_ms = ?5 WHERE name_key = ?1",
                params![
                    key,
                    to_json(&b.fail_times),
                    b.last_wrong_ms,
                    b.window_secs,
                    b.next_ms
                ],
            )?;
        }
        tx.commit()?;
        Ok(attempts_left)
    }

    /// Records a correct PIN for `key` from `ip_hash`: clears the pair's lock, remembers the
    /// ip_hash (last, and first of the known list, at most 8), sets last seen.
    pub fn verify_ok(&mut self, key: &str, ip_hash: &str, now: i64) -> Result<Profile, StoreError> {
        let tx = self.conn.transaction()?;
        tx.execute(
            "DELETE FROM pin_lock WHERE name_key = ?1 AND ip_hash = ?2",
            params![key, ip_hash],
        )?;
        if let Some(b) = Self::backoff(&tx, key)? {
            let mut known = b.known;
            known.retain(|k| k != ip_hash);
            known.insert(0, ip_hash.to_owned());
            known.truncate(KNOWN_IP_HASHES);
            tx.execute(
                "UPDATE profile SET ip_hash = ?2, known_ip_hashes = ?3, last_seen_ms = ?4
                 WHERE name_key = ?1",
                params![key, ip_hash, to_json(&known), now],
            )?;
        }
        tx.commit()?;
        Self::load(&self.conn, key)?.ok_or(StoreError(rusqlite::Error::QueryReturnedNoRows))
    }

    /// Replaces the PIN hash of `key` only while it is still `expected` (compare-and-swap, B1
    /// security review #5): two concurrent PIN changes of one name cannot both win. Answers whether
    /// it was replaced.
    pub fn set_pin_if(
        &mut self,
        key: &str,
        expected: &StoredPin,
        stored: &StoredPin,
    ) -> Result<bool, StoreError> {
        let n = self.conn.execute(
            "UPDATE profile SET pin_hash = ?2, pepper_id = ?3
             WHERE name_key = ?1 AND pin_hash = ?4 AND pepper_id = ?5",
            params![
                key,
                stored.phc,
                i64::from(stored.pepper_id),
                expected.phc,
                i64::from(expected.pepper_id)
            ],
        )?;
        Ok(n == 1)
    }

    /// Replaces the PIN hash of `key` (PIN change, re-hash under a new pepper).
    pub fn set_pin(&mut self, key: &str, stored: &StoredPin) -> Result<(), StoreError> {
        self.conn.execute(
            "UPDATE profile SET pin_hash = ?2, pepper_id = ?3 WHERE name_key = ?1",
            params![key, stored.phc, i64::from(stored.pepper_id)],
        )?;
        Ok(())
    }

    /// The ip_hashes `key` verified from, newest first (tests, the owner's ban).
    pub fn known_ip_hashes(&self, key: &str) -> Result<Vec<String>, StoreError> {
        Ok(Self::backoff(&self.conn, key)?
            .map(|b| b.known)
            .unwrap_or_default())
    }

    // ---- owner operations (CLI on the VM, §3.7) -----------------------------------------------

    /// `fi-lobby ban <gamertag> [--with-ip-hash]`: `None` when nobody holds the name.
    pub fn ban(
        &mut self,
        gamertag: &str,
        with_ip_hash: bool,
        now: i64,
    ) -> Result<Option<Profile>, StoreError> {
        let key = name_key(gamertag);
        let tx = self.conn.transaction()?;
        // `banned` keeps the ban's instant (Unix ms, ADMIN_API.md §4.4 `since`); a ban already in
        // place keeps its first instant, and 1 is a ban recorded before the instant was kept.
        let n = tx.execute(
            "UPDATE profile SET banned = CASE WHEN banned = 0 THEN ?2 ELSE banned END
             WHERE name_key = ?1",
            params![key, now.max(2)],
        )?;
        if n == 0 {
            return Ok(None);
        }
        if with_ip_hash {
            let last: Option<String> = tx.query_row(
                "SELECT ip_hash FROM profile WHERE name_key = ?1",
                params![key],
                |r| r.get(0),
            )?;
            if let Some(h) = last {
                tx.execute(
                    "INSERT INTO banned_ip_hash (ip_hash, at_ms) VALUES (?1, ?2)
                     ON CONFLICT (ip_hash) DO NOTHING",
                    params![h, now],
                )?;
            }
        }
        tx.commit()?;
        Ok(Self::load(&self.conn, &key)?)
    }

    /// `fi-lobby unban <gamertag>`: lifts the name's ban and a ban of its last ip_hash.
    pub fn unban(&mut self, gamertag: &str) -> Result<bool, StoreError> {
        let key = name_key(gamertag);
        let tx = self.conn.transaction()?;
        let n = tx.execute(
            "UPDATE profile SET banned = 0 WHERE name_key = ?1",
            params![key],
        )?;
        tx.execute(
            "DELETE FROM banned_ip_hash WHERE ip_hash = (SELECT ip_hash FROM profile WHERE name_key = ?1)",
            params![key],
        )?;
        tx.commit()?;
        Ok(n > 0)
    }

    /// `PUT /admin/v1/bans/{gamertag} {withIpHash: false}` on a banned name: lifts the ban of
    /// its last ip_hash only (the name stays banned). Answers whether the name exists.
    pub fn lift_ip_ban(&mut self, gamertag: &str) -> Result<bool, StoreError> {
        let key = name_key(gamertag);
        let tx = self.conn.transaction()?;
        let n: i64 = tx.query_row(
            "SELECT COUNT(*) FROM profile WHERE name_key = ?1",
            params![key],
            |r| r.get(0),
        )?;
        tx.execute(
            "DELETE FROM banned_ip_hash WHERE ip_hash = (SELECT ip_hash FROM profile WHERE name_key = ?1)",
            params![key],
        )?;
        tx.commit()?;
        Ok(n > 0)
    }

    /// `GET /admin/v1/bans` (ADMIN_API.md §4.4): every banned name in key order, with when it was
    /// banned (Unix ms; 0 for a ban older than that record) and whether its last ip_hash is
    /// banned too.
    pub fn bans(&self) -> Result<Vec<BanRow>, StoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT p.gamertag, p.banned, EXISTS(SELECT 1 FROM banned_ip_hash b
                 WHERE p.ip_hash IS NOT NULL AND b.ip_hash = p.ip_hash)
             FROM profile p WHERE p.banned != 0 AND p.gamertag != '' ORDER BY p.name_key",
        )?;
        let rows = stmt
            .query_map([], |r| {
                let at: i64 = r.get(1)?;
                Ok(BanRow {
                    gamertag: r.get(0)?,
                    since_ms: if at > 1 { at } else { 0 },
                    with_ip_hash: r.get(2)?,
                })
            })?
            .collect::<Result<_, _>>()?;
        Ok(rows)
    }

    /// R1's PIN card names a profile imported without one (REGISTRY_API.md §2.1, §7): the profile
    /// holding FH2 `xuid` takes `gamertag` (same rule, reserved list and uniqueness as a
    /// registration), keeping its ids, PIN, friends and requests. Answers the named profile.
    pub fn set_imported_name(
        &mut self,
        xuid: u64,
        gamertag: &str,
    ) -> Result<Profile, ClaimNameError> {
        let Some(profile) = self.profile_by_xuid(xuid)? else {
            return Err(ClaimNameError::Unknown);
        };
        if !profile.needs_name() {
            return Err(ClaimNameError::AlreadyNamed);
        }
        if let Some(rule) = reg::name_rule(gamertag) {
            return Err(ClaimNameError::Invalid(rule));
        }
        if self.is_reserved(gamertag) {
            return Err(ClaimNameError::Reserved);
        }
        let new = name_key(gamertag);
        let old = profile.key.clone();
        let tx = self.conn.transaction()?;
        if Self::tx_name_used(&tx, &new)? {
            return Err(ClaimNameError::Taken);
        }
        tx.execute_batch("PRAGMA defer_foreign_keys = ON")?;
        tx.execute(
            "UPDATE profile SET name_key = ?2, gamertag = ?3 WHERE name_key = ?1",
            params![old, new, gamertag],
        )?;
        tx.execute(
            "UPDATE profile_game SET name_key = ?2 WHERE name_key = ?1",
            params![old, new],
        )?;
        tx.execute(
            "UPDATE pin_lock SET name_key = ?2 WHERE name_key = ?1",
            params![old, new],
        )?;
        tx.execute(
            "UPDATE friend_request SET from_key = ?2 WHERE from_key = ?1",
            params![old, new],
        )?;
        tx.execute(
            "UPDATE friend_request SET to_key = ?2 WHERE to_key = ?1",
            params![old, new],
        )?;
        let edges: Vec<(String, i64)> = {
            let mut stmt = tx.prepare(
                "SELECT CASE WHEN lo = ?1 THEN hi ELSE lo END, since_ms FROM friend_edge
                 WHERE lo = ?1 OR hi = ?1",
            )?;
            stmt.query_map(params![old], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<Result<_, _>>()?
        };
        tx.execute(
            "DELETE FROM friend_edge WHERE lo = ?1 OR hi = ?1",
            params![old],
        )?;
        for (other, since) in edges {
            let (lo, hi) = if new < other {
                (new.clone(), other)
            } else {
                (other, new.clone())
            };
            tx.execute(
                "INSERT INTO friend_edge (lo, hi, since_ms) VALUES (?1, ?2, ?3)",
                params![lo, hi, since],
            )?;
        }
        tx.commit()?;
        Self::load(&self.conn, &new)?
            .ok_or_else(|| StoreError(rusqlite::Error::QueryReturnedNoRows).into())
    }

    /// `fi-lobby reset <gamertag>`: deletes the name like a self delete (SEAT_API.md §11).
    pub fn reset(&mut self, gamertag: &str, now: i64) -> Result<Option<Profile>, StoreError> {
        let key = name_key(gamertag);
        let Some(profile) = Self::load(&self.conn, &key)? else {
            return Ok(None);
        };
        self.erase(profile, None, now)
    }

    /// `DELETE /seat/v1/profiles/{name}` after its PIN was verified against `verified` (the
    /// stored PHC string): erases the name only while its row still has that hash (not a
    /// re-registration since). Answers the removed name, `None` when the row moved.
    pub fn self_delete(
        &mut self,
        key: &str,
        verified: &str,
        now: i64,
    ) -> Result<Option<Profile>, StoreError> {
        let Some(profile) = Self::load(&self.conn, key)? else {
            return Ok(None);
        };
        self.erase(profile, Some(verified), now)
    }

    /// One transaction: retires the name's (xuid, profile id) pairs, deletes its `pin_handout`
    /// rows and the reports it filed, then the profile (cascading its ids, locks, friendships and
    /// requests). With `only_hash`, nothing happens unless the row still has that PIN hash.
    pub(crate) fn erase(
        &mut self,
        profile: Profile,
        only_hash: Option<&str>,
        now: i64,
    ) -> Result<Option<Profile>, StoreError> {
        let key = profile.key.clone();
        let tx = self.conn.transaction()?;
        if let Some(h) = only_hash {
            let same: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM profile WHERE name_key = ?1 AND pin_hash = ?2)",
                params![key, h],
                |r| r.get(0),
            )?;
            if !same {
                return Ok(None);
            }
        }
        for g in &profile.ids {
            tx.execute(
                "INSERT INTO retired_id (xuid, profile_id, at_ms) VALUES (?1, ?2, ?3)
                 ON CONFLICT DO NOTHING",
                params![xuid_sql(g.xuid), g.profile_id, now],
            )?;
        }
        // No sealed PIN outlives its name (PIN audit, CR-S146).
        for g in &profile.ids {
            tx.execute(
                "DELETE FROM pin_handout WHERE xuid = ?1",
                params![xuid_sql(g.xuid)],
            )?;
        }
        crate::report::delete_filed(&tx, &key, profile.created_ms)?;
        tx.execute("DELETE FROM profile WHERE name_key = ?1", params![key])?;
        tx.commit()?;
        Ok(Some(profile))
    }

    /// `fi-lobby reset <gamertag> --unlock`: clears the pair locks and the name's backoff only.
    pub fn unlock(&mut self, gamertag: &str) -> Result<bool, StoreError> {
        let key = name_key(gamertag);
        let tx = self.conn.transaction()?;
        tx.execute("DELETE FROM pin_lock WHERE name_key = ?1", params![key])?;
        let n = tx.execute(
            "UPDATE profile SET fail_times = '[]', backoff_last_wrong_ms = NULL,
                backoff_window_secs = 0, backoff_next_ms = 0 WHERE name_key = ?1",
            params![key],
        )?;
        tx.commit()?;
        Ok(n > 0)
    }

    /// Whether `xuid` or `profile_id` was retired.
    pub fn is_retired(&self, xuid: u64) -> Result<bool, StoreError> {
        Ok(self
            .conn
            .query_row(
                "SELECT 1 FROM retired_id WHERE xuid = ?1",
                params![xuid_sql(xuid)],
                |_| Ok(()),
            )
            .optional()?
            .is_some())
    }

    /// Every retired XUID, ascending (the game store's purge at start, DESIGN.md §7.3: a delete
    /// whose game rows a crash left behind is finished before anyone is served).
    pub fn retired_xuids(&self) -> Result<Vec<u64>, StoreError> {
        let mut st = self
            .conn
            .prepare("SELECT DISTINCT xuid FROM retired_id ORDER BY xuid")?;
        let rows = st
            .query_map([], |r| r.get::<_, i64>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows
            .into_iter()
            .filter_map(|x| u64::try_from(x).ok())
            .collect())
    }

    /// The `game` XUIDs of every banned profile, ascending: the game plane hides their scores,
    /// rivals and ghosts from everyone else (DESIGN.md §5.3, production's `VISIBLE`).
    pub fn banned_xuids(&self, game: &str) -> Result<Vec<u64>, StoreError> {
        let mut st = self.conn.prepare(
            "SELECT g.xuid FROM profile_game g JOIN profile p ON p.name_key = g.name_key
             WHERE p.banned <> 0 AND g.game = ?1 ORDER BY g.xuid",
        )?;
        let rows = st
            .query_map(params![game], |r| r.get::<_, i64>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows
            .into_iter()
            .filter_map(|x| u64::try_from(x).ok())
            .collect())
    }

    // ---- friends (§4) -------------------------------------------------------------------------

    pub(crate) fn ordered<'a>(a: &'a str, b: &'a str) -> (&'a str, &'a str) {
        if a < b { (a, b) } else { (b, a) }
    }

    /// How `a` relates to `b`.
    pub fn relation(&self, a: &str, b: &str) -> Result<Relation, StoreError> {
        if a == b {
            return Ok(Relation::SelfName);
        }
        let (lo, hi) = Self::ordered(a, b);
        let edge = self
            .conn
            .query_row(
                "SELECT 1 FROM friend_edge WHERE lo = ?1 AND hi = ?2",
                params![lo, hi],
                |_| Ok(()),
            )
            .optional()?;
        if edge.is_some() {
            return Ok(Relation::Friends);
        }
        let req = |from: &str, to: &str| -> Result<bool, rusqlite::Error> {
            Ok(self
                .conn
                .query_row(
                    "SELECT 1 FROM friend_request WHERE from_key = ?1 AND to_key = ?2",
                    params![from, to],
                    |_| Ok(()),
                )
                .optional()?
                .is_some())
        };
        if req(a, b)? {
            return Ok(Relation::Outgoing);
        }
        if req(b, a)? {
            return Ok(Relation::Incoming);
        }
        Ok(Relation::None)
    }

    /// Whether `a` and `b` are accepted friends.
    pub fn are_friends(&self, a: &str, b: &str) -> Result<bool, StoreError> {
        Ok(self.relation(a, b)? == Relation::Friends)
    }

    fn count_accepted(conn: &Connection, key: &str) -> Result<usize, rusqlite::Error> {
        let n: i64 = conn.query_row(
            "SELECT COUNT(*) FROM friend_edge WHERE lo = ?1 OR hi = ?1",
            params![key],
            |r| r.get(0),
        )?;
        Ok(usize::try_from(n).unwrap_or(usize::MAX))
    }

    /// The accepted friends' keys of `key`.
    pub fn friend_keys(&self, key: &str) -> Result<Vec<String>, StoreError> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT CASE WHEN lo = ?1 THEN hi ELSE lo END FROM friend_edge WHERE lo = ?1 OR hi = ?1",
        )?;
        Ok(stmt
            .query_map(params![key], |r| r.get(0))?
            .collect::<Result<_, _>>()?)
    }

    /// `GET /seat/v1/friends`: accepted, then incoming, then outgoing, each by name key; nameless
    /// imports are in no list.
    pub fn friends(&self, key: &str) -> Result<Vec<FriendRow>, StoreError> {
        let mut out = Vec::new();
        let mut collect = |sql: &str, state: FriendState| -> Result<(), StoreError> {
            let mut stmt = self.conn.prepare_cached(sql)?;
            let rows: Vec<(String, i64)> = stmt
                .query_map(params![key], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<Result<_, _>>()?;
            let mut rows: Vec<FriendRow> = rows
                .into_iter()
                .filter_map(|(k, since_ms)| {
                    Self::load(&self.conn, &k)
                        .ok()
                        .flatten()
                        .filter(|other| !other.needs_name())
                        .map(|other| FriendRow {
                            other,
                            state,
                            since_ms,
                        })
                })
                .collect();
            rows.sort_by(|a, b| a.other.key.cmp(&b.other.key));
            out.extend(rows);
            Ok(())
        };
        collect(
            "SELECT CASE WHEN lo = ?1 THEN hi ELSE lo END, since_ms FROM friend_edge
             WHERE lo = ?1 OR hi = ?1",
            FriendState::Accepted,
        )?;
        collect(
            "SELECT from_key, since_ms FROM friend_request WHERE to_key = ?1",
            FriendState::Incoming,
        )?;
        collect(
            "SELECT to_key, since_ms FROM friend_request WHERE from_key = ?1",
            FriendState::Outgoing,
        )?;
        Ok(out)
    }

    fn limit_of(conn: &Connection, keys: &[&str]) -> Result<Option<FriendError>, rusqlite::Error> {
        for k in keys {
            if Self::count_accepted(conn, k)? >= FRIENDS_MAX {
                return Ok(Some(FriendError::Limit {
                    limit: "friends",
                    max: FRIENDS_MAX,
                }));
            }
        }
        Ok(None)
    }

    /// Accepts `other`'s pending request to `key` in one transaction (the caps first).
    fn accept_tx(&mut self, key: &str, other: &str, now: i64) -> Result<bool, FriendError> {
        if let Some(e) = Self::limit_of(&self.conn, &[key, other])? {
            return Err(e);
        }
        let (lo, hi) = Self::ordered(key, other);
        let tx = self.conn.transaction()?;
        let n = tx.execute(
            "DELETE FROM friend_request WHERE from_key = ?2 AND to_key = ?1",
            params![key, other],
        )?;
        if n == 0 {
            return Ok(false);
        }
        tx.execute(
            "DELETE FROM friend_request WHERE from_key = ?1 AND to_key = ?2",
            params![key, other],
        )?;
        tx.execute(
            "INSERT INTO friend_edge (lo, hi, since_ms) VALUES (?1, ?2, ?3) ON CONFLICT DO NOTHING",
            params![lo, hi, now],
        )?;
        tx.commit()?;
        Ok(true)
    }

    /// `POST /seat/v1/friends {name}` (SEAT_API.md §5.2): a new request, or the acceptance of
    /// the reverse one.
    pub fn friend_add(
        &mut self,
        key: &str,
        other_name: &str,
        now: i64,
    ) -> Result<FriendAdded, FriendError> {
        let other = match self.named(other_name).map_err(|StoreError(e)| e)? {
            Some(p) if !p.banned => p,
            _ => return Err(FriendError::Unknown),
        };
        if other.key == key {
            return Err(FriendError::SelfName);
        }
        match self.relation(key, &other.key).map_err(|StoreError(e)| e)? {
            Relation::Friends => Err(FriendError::Exists),
            Relation::Outgoing => Err(FriendError::Pending),
            Relation::Incoming => {
                if !self.accept_tx(key, &other.key, now)? {
                    return Err(FriendError::RequestNotFound);
                }
                Ok(FriendAdded {
                    other,
                    state: FriendState::Accepted,
                    since_ms: now,
                })
            }
            Relation::None | Relation::SelfName => {
                if let Some(e) = Self::limit_of(&self.conn, &[key])? {
                    return Err(e);
                }
                let out: i64 = self.conn.query_row(
                    "SELECT COUNT(*) FROM friend_request WHERE from_key = ?1",
                    params![key],
                    |r| r.get(0),
                )?;
                if usize::try_from(out).unwrap_or(usize::MAX) >= PENDING_OUT_MAX {
                    return Err(FriendError::Limit {
                        limit: "outgoing",
                        max: PENDING_OUT_MAX,
                    });
                }
                self.conn.execute(
                    "INSERT INTO friend_request (from_key, to_key, since_ms) VALUES (?1, ?2, ?3)",
                    params![key, other.key, now],
                )?;
                Ok(FriendAdded {
                    other,
                    state: FriendState::Outgoing,
                    since_ms: now,
                })
            }
        }
    }

    /// `POST /seat/v1/friends/{name}/accept`: `RequestNotFound` unless `other_name` asked `key`.
    pub fn friend_accept(
        &mut self,
        key: &str,
        other_name: &str,
        now: i64,
    ) -> Result<Profile, FriendError> {
        let Some(other) = self.named(other_name).map_err(|StoreError(e)| e)? else {
            return Err(FriendError::RequestNotFound);
        };
        if self.relation(key, &other.key).map_err(|StoreError(e)| e)? != Relation::Incoming {
            return Err(FriendError::RequestNotFound);
        }
        if !self.accept_tx(key, &other.key, now)? {
            return Err(FriendError::RequestNotFound);
        }
        Ok(other)
    }

    /// `DELETE /seat/v1/friends/{name}`: decline, cancel or unfriend; answers the previous
    /// relation (`None` when nothing was there: idempotent).
    pub fn friend_remove(&mut self, key: &str, other_key: &str) -> Result<Relation, StoreError> {
        let rel = self.relation(key, other_key)?;
        let (lo, hi) = Self::ordered(key, other_key);
        let tx = self.conn.transaction()?;
        tx.execute(
            "DELETE FROM friend_edge WHERE lo = ?1 AND hi = ?2",
            params![lo, hi],
        )?;
        tx.execute(
            "DELETE FROM friend_request WHERE (from_key = ?1 AND to_key = ?2)
                OR (from_key = ?2 AND to_key = ?1)",
            params![key, other_key],
        )?;
        tx.commit()?;
        Ok(rel)
    }

    /// Adds an accepted edge (the seed).
    pub(crate) fn insert_edge(
        tx: &Transaction<'_>,
        a: &str,
        b: &str,
        now: i64,
    ) -> Result<bool, rusqlite::Error> {
        if a == b {
            return Ok(false);
        }
        let (lo, hi) = Self::ordered(a, b);
        let n = tx.execute(
            "INSERT INTO friend_edge (lo, hi, since_ms) VALUES (?1, ?2, ?3) ON CONFLICT DO NOTHING",
            params![lo, hi, now],
        )?;
        Ok(n > 0)
    }

    pub(crate) fn tx_count_accepted(
        tx: &Transaction<'_>,
        key: &str,
    ) -> Result<usize, rusqlite::Error> {
        Self::count_accepted(tx, key)
    }

    pub(crate) fn tx_name_used(tx: &Transaction<'_>, key: &str) -> Result<bool, rusqlite::Error> {
        tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM profile WHERE name_key = ?1)",
            params![key],
            |r| r.get(0),
        )
    }

    pub(crate) fn tx_xuid_used(tx: &Transaction<'_>, xuid: u64) -> Result<bool, rusqlite::Error> {
        tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM profile_game WHERE xuid = ?1)
                OR EXISTS(SELECT 1 FROM retired_id WHERE xuid = ?1)",
            params![xuid_sql(xuid)],
            |r| r.get(0),
        )
    }

    pub(crate) fn tx_pid_used(
        tx: &Transaction<'_>,
        profile_id: &str,
    ) -> Result<bool, rusqlite::Error> {
        tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM profile_game WHERE profile_id = ?1)
                OR EXISTS(SELECT 1 FROM retired_id WHERE profile_id = ?1)",
            params![profile_id],
            |r| r.get(0),
        )
    }
}

fn secs_until(until_ms: i64, now: i64) -> u64 {
    u64::try_from(((until_ms - now).max(1) + 999) / 1000).unwrap_or(1)
}

impl Registry {
    /// The connection, for the sibling modules that keep their own tables (`handout`, `report`).
    pub(crate) fn conn(&self) -> &Connection {
        &self.conn
    }

    /// The connection, mutable (a sibling module's own transaction).
    pub(crate) fn conn_mut(&mut self) -> &mut Connection {
        &mut self.conn
    }
}
