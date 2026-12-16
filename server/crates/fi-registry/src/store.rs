//! `registry.sqlite`: the schema, the players and their ids, bans, friends, owner operations.

use crate::name_key;
use fi_protocol::registry::{self as reg, GAMES, REGISTRY_FLOOR};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use std::path::Path;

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
    // v7: every account lives at the Identity Provider. The profiles that signed in with a PIN go,
    // as a self delete does (their XUIDs are retired, so the game stores purge their rows at the
    // start), and with them everything a PIN needed. Friends are asked for at the provider.
    r#"
INSERT OR IGNORE INTO retired_id (xuid, profile_id, at_ms)
    SELECT g.xuid, g.profile_id, CAST(strftime('%s', 'now') AS INTEGER) * 1000
    FROM profile_game g JOIN profile p ON p.name_key = g.name_key WHERE p.uid IS NULL;
DELETE FROM report WHERE EXISTS (SELECT 1 FROM profile p
    WHERE p.name_key = reporter_key AND p.created_ms = reporter_created_ms AND p.uid IS NULL);
DELETE FROM profile WHERE uid IS NULL;
DROP TABLE pin_lock;
DROP TABLE pin_handout;
DROP TABLE friend_request;
ALTER TABLE profile RENAME COLUMN pin_hash TO credential;
ALTER TABLE profile DROP COLUMN pepper_id;
ALTER TABLE profile DROP COLUMN known_ip_hashes;
ALTER TABLE profile DROP COLUMN fail_times;
ALTER TABLE profile DROP COLUMN backoff_last_wrong_ms;
ALTER TABLE profile DROP COLUMN backoff_window_secs;
ALTER TABLE profile DROP COLUMN backoff_next_ms;
ALTER TABLE profile DROP COLUMN seeded;
ALTER TABLE profile DROP COLUMN privacy_version;
ALTER TABLE profile DROP COLUMN privacy_at_ms;
ALTER TABLE game_session RENAME COLUMN pin_hash TO credential;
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

/// A player of this server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Profile {
    /// ASCII lower case of the name.
    pub key: String,
    /// The gamertag as the Identity Provider has it.
    pub gamertag: String,
    /// Banned by the owner.
    pub banned: bool,
    /// One per game of `GAMES`, in that order.
    pub ids: Vec<GameId>,
    /// First signed in here at (Unix ms).
    pub created_ms: i64,
}

/// One row of [`Registry::bans`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BanRow {
    /// The gamertag's case.
    pub gamertag: String,
    /// When banned (Unix ms); 0 for a ban recorded before the instant was kept.
    pub since_ms: i64,
    /// The name's last ip_hash is banned too.
    pub with_ip_hash: bool,
}

impl Profile {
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

/// Why a sign-in is refused.
#[derive(Debug, thiserror::Error)]
pub enum SignInError {
    /// The account or the ip_hash is banned here.
    #[error("banned")]
    Banned,
    /// The store failed.
    #[error(transparent)]
    Store(#[from] StoreError),
}

impl From<rusqlite::Error> for SignInError {
    fn from(e: rusqlite::Error) -> Self {
        Self::Store(StoreError(e))
    }
}

/// How two names relate (`LobbyMember.friend`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Relation {
    /// The same name.
    SelfName,
    /// Accepted friends.
    Friends,
    /// Nothing.
    None,
}

impl Relation {
    /// The wire value.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::SelfName => "self",
            Self::Friends => "friends",
            Self::None => "none",
        }
    }
}

/// One row of a friend list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FriendRow {
    /// The other name.
    pub other: Profile,
    /// When this server first saw the friendship (Unix ms).
    pub since_ms: i64,
}

/// The registry: one SQLite connection (the service holds it behind one mutex).
pub struct Registry {
    pub(crate) conn: Connection,
}

impl std::fmt::Debug for Registry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Registry").finish_non_exhaustive()
    }
}

fn xuid_sql(x: u64) -> i64 {
    i64::try_from(x).unwrap_or(i64::MAX)
}

impl Registry {
    /// Opens (creating and migrating) `registry.sqlite` at `path`.
    pub fn open(path: &Path) -> Result<Self, StoreError> {
        Self::init(Connection::open(path)?)
    }

    /// An in-memory registry (tests).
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
        Ok(Self { conn })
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

    // ---- lookups ------------------------------------------------------------------------------

    fn load(conn: &Connection, key: &str) -> Result<Option<Profile>, rusqlite::Error> {
        let row = conn
            .query_row(
                "SELECT gamertag, banned, created_ms FROM profile WHERE name_key = ?1",
                params![key],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, i64>(1)? != 0,
                        r.get::<_, i64>(2)?,
                    ))
                },
            )
            .optional()?;
        let Some((gamertag, banned, created_ms)) = row else {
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
            created_ms,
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

    /// Players kept (diagnostics, tests).
    pub fn count(&self) -> Result<u64, StoreError> {
        let n: i64 = self
            .conn
            .query_row("SELECT COUNT(*) FROM profile", [], |r| r.get(0))?;
        Ok(u64::try_from(n).unwrap_or(0))
    }

    /// What the presences and game sessions of `key` are bound to (SEAT_API.md §4.2): its account;
    /// `None` when the name is gone.
    pub fn credential(&self, key: &str) -> Result<Option<String>, StoreError> {
        Ok(self
            .conn
            .query_row(
                "SELECT credential FROM profile WHERE name_key = ?1",
                params![key],
                |r| r.get(0),
            )
            .optional()?)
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

    // ---- new players --------------------------------------------------------------------------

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

    /// A new row for the account (`issuer`, `uid`), with one XUID and profile id per game.
    pub(crate) fn insert_profile(
        &mut self,
        gamertag: &str,
        (issuer, uid): (&str, &str),
        credential: &str,
        ip_hash: &str,
        now: i64,
    ) -> Result<Profile, StoreError> {
        let key = name_key(gamertag);
        let tx = self.conn.transaction()?;
        tx.execute(
            "INSERT INTO profile (name_key, gamertag, issuer, uid, credential, ip_hash, created_ms,
                last_seen_ms) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7)",
            params![key, gamertag, issuer, uid, credential, ip_hash, now],
        )?;
        for game in GAMES {
            let xuid = Self::next_xuid(&tx)?;
            let pid = Self::fresh_profile_id(&tx)?;
            tx.execute(
                "INSERT INTO profile_game (name_key, game, xuid, profile_id) VALUES (?1, ?2, ?3, ?4)",
                params![key, game, xuid_sql(xuid), pid],
            )?;
        }
        tx.commit()?;
        Self::load(&self.conn, &key)?.ok_or(StoreError(rusqlite::Error::QueryReturnedNoRows))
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

    /// `fi-lobby reset <gamertag>`: deletes the name like a self delete (SEAT_API.md §11).
    pub fn reset(&mut self, gamertag: &str, now: i64) -> Result<Option<Profile>, StoreError> {
        let key = name_key(gamertag);
        let Some(profile) = Self::load(&self.conn, &key)? else {
            return Ok(None);
        };
        self.erase(profile, None, now)
    }

    /// `DELETE /seat/v1/profiles/{name}`: erases the name only while its row still has `credential`
    /// (the account that asked). Answers the removed name, `None` when the row moved.
    pub fn self_delete(
        &mut self,
        key: &str,
        credential: &str,
        now: i64,
    ) -> Result<Option<Profile>, StoreError> {
        let Some(profile) = Self::load(&self.conn, key)? else {
            return Ok(None);
        };
        self.erase(profile, Some(credential), now)
    }

    /// One transaction: retires the name's (xuid, profile id) pairs, deletes the reports it filed,
    /// then the profile (cascading its ids, sessions and friendships). With `only`, nothing happens
    /// unless the row still has that credential.
    pub(crate) fn erase(
        &mut self,
        profile: Profile,
        only: Option<&str>,
        now: i64,
    ) -> Result<Option<Profile>, StoreError> {
        let key = profile.key.clone();
        let tx = self.conn.transaction()?;
        if let Some(c) = only {
            let same: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM profile WHERE name_key = ?1 AND credential = ?2)",
                params![key, c],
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
        crate::report::delete_filed(&tx, &key, profile.created_ms)?;
        tx.execute("DELETE FROM profile WHERE name_key = ?1", params![key])?;
        tx.commit()?;
        Ok(Some(profile))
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
        Ok(Relation::None)
    }

    /// Whether `a` and `b` are accepted friends.
    pub fn are_friends(&self, a: &str, b: &str) -> Result<bool, StoreError> {
        Ok(self.relation(a, b)? == Relation::Friends)
    }

    /// The friends' keys of `key`.
    pub fn friend_keys(&self, key: &str) -> Result<Vec<String>, StoreError> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT CASE WHEN lo = ?1 THEN hi ELSE lo END FROM friend_edge WHERE lo = ?1 OR hi = ?1",
        )?;
        Ok(stmt
            .query_map(params![key], |r| r.get(0))?
            .collect::<Result<_, _>>()?)
    }

    /// `GET /seat/v1/friends`: the friends by name key.
    pub fn friends(&self, key: &str) -> Result<Vec<FriendRow>, StoreError> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT CASE WHEN lo = ?1 THEN hi ELSE lo END AS other, since_ms FROM friend_edge
             WHERE lo = ?1 OR hi = ?1 ORDER BY other",
        )?;
        let rows: Vec<(String, i64)> = stmt
            .query_map(params![key], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<_, _>>()?;
        let mut out = Vec::with_capacity(rows.len());
        for (k, since_ms) in rows {
            if let Some(other) = Self::load(&self.conn, &k)? {
                out.push(FriendRow { other, since_ms });
            }
        }
        Ok(out)
    }
}

impl Registry {
    /// The connection, for the sibling modules that keep their own tables (`report`).
    pub(crate) fn conn(&self) -> &Connection {
        &self.conn
    }

    /// The connection, mutable (a sibling module's own transaction).
    pub(crate) fn conn_mut(&mut self) -> &mut Connection {
        &mut self.conn
    }
}
