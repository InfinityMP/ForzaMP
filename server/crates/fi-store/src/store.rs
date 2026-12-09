//! [`Store`]: `game.sqlite` behind one writer thread and a pool of read-only connections
//! (DESIGN.md §7.4).
//!
//! - **One writer.** A dedicated thread owns the only read-write connection and runs the jobs
//!   [`Store::write`] queues, one at a time, each inside one `BEGIN IMMEDIATE` transaction: the
//!   job's `Ok` commits, its `Err` (or a panic) rolls back. Two writes never interleave, so the
//!   invariants row locks guarded in production (one board row per key, one leader per club,
//!   counters) are plain code inside one job.
//! - **Readers.** [`READERS`] threads each own a read-only connection (`query_only`) and run the
//!   jobs [`Store::read`] queues, each inside one read transaction (one WAL snapshot), so a long
//!   board read never blocks a write and the reverse. A write statement in a read job fails
//!   (`SQLITE_READONLY`): the caller chose the wrong side.
//! - **Nothing that waits runs inside a job.** Decoding, validation, decompression and hashing
//!   happen before the job is queued; a job only runs SQL and builds its answer. "Now" is an
//!   argument of every store method (tests control the clock).
//!
//! Dropping the last [`Store`] lets the queued jobs finish, then closes the connections.

use crate::area::AREAS;
use crate::schema;
use crate::{Error, OpenError};
use rusqlite::{Connection, OpenFlags, OptionalExtension, Savepoint, params};
use std::fs;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, mpsc};
use std::thread::JoinHandle;
use std::time::Duration;

/// How long a statement waits for a lock held by another connection (a reader during a
/// checkpoint, the owner's CLI in another process, a backup).
pub const BUSY_TIMEOUT: Duration = Duration::from_secs(5);
/// The WAL size SQLite truncates back to after a checkpoint.
pub const WAL_LIMIT_BYTES: i64 = 64 * 1024 * 1024;
/// The read-only connections (and their threads).
pub const READERS: usize = 4;
/// How long the stop's `wal_checkpoint(TRUNCATE)` waits for a reader or another process
/// ([`Store::checkpoint_truncate_blocking`]); past it the WAL is left for the next start.
pub const STOP_CHECKPOINT_WAIT: Duration = Duration::from_millis(250);

type Job = Box<dyn FnOnce(&mut Db) + Send>;

/// A connection handed to a job: the writer's inside its `BEGIN IMMEDIATE` transaction, or a
/// reader's inside its read transaction. The game plane's queries run on [`Db::conn`]; a group
/// of statements that must succeed or fail together inside a larger job uses [`Db::savepoint`]
/// (a nested transaction would fail).
pub struct Db {
    conn: Connection,
    writer: bool,
}

fn sql_xuid(xuid: u64) -> i64 {
    i64::try_from(xuid).unwrap_or(i64::MAX)
}

impl Db {
    /// The connection.
    pub fn conn(&self) -> &Connection {
        &self.conn
    }

    /// A savepoint inside the job's transaction: dropped without `commit`, it rolls back to where
    /// it started (as a `rusqlite::Transaction` would).
    pub fn savepoint(&mut self) -> rusqlite::Result<Savepoint<'_>> {
        self.conn.savepoint()
    }

    /// Whether this is the writer's connection (`false`: a read-only one).
    pub fn is_writer(&self) -> bool {
        self.writer
    }

    /// Records an idempotency fact (`target::fact_id`); `false` when it was already recorded.
    pub fn record_fact(&self, id: &[u8; 16], now_ms: i64) -> Result<bool, Error> {
        Ok(self.conn.execute(
            "INSERT INTO fact (id, at) VALUES (?1, ?2) ON CONFLICT (id) DO NOTHING",
            params![id.as_slice(), now_ms],
        )? == 1)
    }

    /// Deletes the facts recorded before `before_ms`. Returns the rows deleted.
    pub fn expire_facts(&self, before_ms: i64) -> Result<u64, Error> {
        Ok(self
            .conn
            .execute("DELETE FROM fact WHERE at < ?1", params![before_ms])? as u64)
    }

    /// Records `gamertag` as the registered case of `xuid` (one player's answers name another).
    pub fn upsert_player(&self, xuid: u64, gamertag: &str, now_ms: i64) -> Result<(), Error> {
        self.conn.execute(
            "INSERT INTO game_player (xuid, gamertag, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT (xuid) DO UPDATE SET gamertag = excluded.gamertag,
                 updated_at = excluded.updated_at
             WHERE game_player.gamertag IS NOT excluded.gamertag",
            params![sql_xuid(xuid), gamertag, now_ms],
        )?;
        Ok(())
    }

    /// The registered case of `xuid`, when the game plane has served that player.
    pub fn player_name(&self, xuid: u64) -> Result<Option<String>, Error> {
        Ok(self
            .conn
            .query_row(
                "SELECT gamertag FROM game_player WHERE xuid = ?1",
                params![sql_xuid(xuid)],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// Deletes every row of player `xuid` (self delete, `admin reset`; DESIGN.md §5.1, §7.3):
    /// every area's purge ([`AREAS`]) inside this job's transaction. Idempotent. A club it led
    /// passes to its longest member, a club left empty is deleted; blobs no row uses any more are
    /// dropped. The XUID is then kept in `game_retired` ([`Db::is_retired`]), so a write of that
    /// player queued after the purge refuses instead of filling the rows again. Returns the
    /// player's rows deleted (the `game_retired` row not counted).
    pub fn purge_player(&mut self, xuid: u64) -> Result<u64, Error> {
        let x = sql_xuid(xuid);
        let sp = self.conn.savepoint()?;
        let mut n = 0u64;
        for area in AREAS {
            n += (area.purge)(&sp, x)?;
        }
        sp.execute(
            "INSERT INTO game_retired (xuid) VALUES (?1) ON CONFLICT (xuid) DO NOTHING",
            params![x],
        )?;
        sp.commit()?;
        Ok(n)
    }

    /// Whether player `xuid` was purged ([`Db::purge_player`]): its XUID is retired for good
    /// (the registry never hands it out again), so the game plane refuses its writes.
    pub fn is_retired(&self, xuid: u64) -> Result<bool, Error> {
        Ok(self.conn.query_row(
            "SELECT EXISTS (SELECT 1 FROM game_retired WHERE xuid = ?1)",
            params![sql_xuid(xuid)],
            |r| r.get(0),
        )?)
    }
}

/// The game store: a handle on the writer thread and the readers. Cheap to clone.
#[derive(Clone)]
pub struct Store {
    inner: Arc<Inner>,
}

struct Inner {
    path: PathBuf,
    writer: Option<mpsc::Sender<Job>>,
    readers: Option<mpsc::Sender<Job>>,
    threads: Vec<JoinHandle<()>>,
}

impl Drop for Inner {
    fn drop(&mut self) {
        // Closing the queues lets the queued jobs finish; then each thread closes its connection.
        self.writer.take();
        self.readers.take();
        let me = std::thread::current().id();
        for t in self.threads.drain(..) {
            if t.thread().id() != me {
                let _ = t.join();
            }
        }
    }
}

/// Creates `path` empty with mode 0600 when it does not exist (the folder is the caller's).
fn create_private(path: &Path) -> std::io::Result<()> {
    let mut o = fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    match o.open(path) {
        Ok(_) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(()),
        Err(e) => Err(e),
    }
}

/// The schema version of an opened file: `0` for an empty one (no application id, no table),
/// or why it is not a game store this build can open.
fn check_header(conn: &Connection) -> Result<u32, OpenError> {
    let app: i32 = conn.pragma_query_value(None, "application_id", |r| r.get(0))?;
    let version: u32 = conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
    if app == 0 && version == 0 {
        let tables: i64 = conn.query_row("SELECT count(*) FROM sqlite_master", [], |r| r.get(0))?;
        return if tables == 0 {
            Ok(0)
        } else {
            Err(OpenError::NotGameStore)
        };
    }
    if app != schema::APPLICATION_ID {
        return Err(OpenError::NotGameStore);
    }
    if version > schema::GAME_SCHEMA {
        return Err(OpenError::NewerSchema { found: version });
    }
    Ok(version)
}

/// A file at version 1 made by a build whose v1 differs (before the freeze, S9): refused.
fn check_fingerprint(conn: &Connection) -> Result<(), OpenError> {
    let has_meta: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'store_meta')",
        [],
        |r| r.get(0),
    )?;
    let found: Option<String> = if has_meta {
        conn.query_row(
            "SELECT value FROM store_meta WHERE key = ?1",
            params![schema::V1_FINGERPRINT_KEY],
            |r| r.get(0),
        )
        .optional()?
    } else {
        None
    };
    if found.as_deref() == Some(schema::v1_fingerprint().as_str()) {
        Ok(())
    } else {
        Err(OpenError::PreReleaseSchema)
    }
}

/// Runs `f` inside `begin` … `COMMIT` (its `Ok`) or `ROLLBACK` (its `Err`).
fn in_transaction<T, E: From<Error>>(
    db: &mut Db,
    begin: &str,
    f: impl FnOnce(&mut Db) -> Result<T, E>,
) -> Result<T, E> {
    if let Err(e) = db.conn.execute_batch(begin) {
        return Err(E::from(Error::Sqlite(e)));
    }
    let out = f(db);
    let end = if out.is_ok() { "COMMIT" } else { "ROLLBACK" };
    match db.conn.execute_batch(end) {
        Ok(()) => out,
        Err(e) => {
            if !db.conn.is_autocommit() {
                let _ = db.conn.execute_batch("ROLLBACK");
            }
            match out {
                Ok(_) => Err(E::from(Error::Sqlite(e))),
                Err(original) => Err(original),
            }
        }
    }
}

/// Runs one job; a panic is contained (logged) and any transaction it left open rolled back.
fn run(db: &mut Db, job: Job) {
    if catch_unwind(AssertUnwindSafe(|| job(db))).is_err() {
        tracing::error!(writer = db.writer, "a game store job panicked");
    }
    if !db.conn.is_autocommit() {
        let _ = db.conn.execute_batch("ROLLBACK");
    }
}

fn spawn(name: String, f: impl FnOnce() + Send + 'static) -> Result<JoinHandle<()>, OpenError> {
    std::thread::Builder::new()
        .name(name)
        .spawn(f)
        .map_err(OpenError::from)
}

impl Store {
    /// Opens `game.sqlite` at `path`: created 0600 when missing; an empty file gets game v1; a
    /// file of another application, of a newer schema or of an earlier pre-release v1 is refused
    /// before anything opens it for writing. Pending migrations run, each in one transaction.
    /// Then the writer thread and [`READERS`] reader threads start.
    pub fn open(path: &Path) -> Result<Store, OpenError> {
        create_private(path)?;
        {
            // Read only first: no hot-journal rollback or WAL file for a file that is refused.
            let ro = Connection::open_with_flags(
                path,
                OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
            )?;
            if check_header(&ro)? >= 1 {
                check_fingerprint(&ro)?;
            }
            ro.close().map_err(|(_, e)| OpenError::from(e))?;
        }
        let mut conn = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        conn.busy_timeout(BUSY_TIMEOUT)?;
        let version = check_header(&conn)?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        conn.pragma_update(None, "foreign_keys", true)?;
        conn.pragma_update(None, "journal_size_limit", WAL_LIMIT_BYTES)?;
        if version == 0 {
            conn.pragma_update(None, "application_id", schema::APPLICATION_ID)?;
        }
        for (i, m) in schema::MIGRATIONS.iter().enumerate().skip(version as usize) {
            let tx = conn.transaction()?;
            for sql in m() {
                tx.execute_batch(sql)?;
            }
            if i == 0 {
                tx.execute(
                    "INSERT INTO store_meta (key, value) VALUES (?1, ?2)",
                    params![schema::V1_FINGERPRINT_KEY, schema::v1_fingerprint()],
                )?;
            }
            tx.pragma_update(None, "user_version", i as u32 + 1)?;
            tx.commit()?;
            tracing::info!(version = i + 1, "game store schema applied");
        }
        let mut readers = Vec::with_capacity(READERS);
        for _ in 0..READERS {
            let r = Connection::open_with_flags(
                path,
                OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
            )?;
            r.busy_timeout(BUSY_TIMEOUT)?;
            r.pragma_update(None, "query_only", true)?;
            readers.push(r);
        }

        let mut threads = Vec::with_capacity(READERS + 1);
        let (wtx, wrx) = mpsc::channel::<Job>();
        let mut writer = Db { conn, writer: true };
        threads.push(spawn("fi-store-writer".into(), move || {
            while let Ok(job) = wrx.recv() {
                run(&mut writer, job);
            }
        })?);
        let (rtx, rrx) = mpsc::channel::<Job>();
        let rrx = Arc::new(Mutex::new(rrx));
        for (i, conn) in readers.into_iter().enumerate() {
            let rrx = rrx.clone();
            let mut db = Db {
                conn,
                writer: false,
            };
            threads.push(spawn(format!("fi-store-reader-{i}"), move || {
                loop {
                    let job = match rrx.lock() {
                        Ok(rx) => rx.recv(),
                        Err(_) => return,
                    };
                    match job {
                        Ok(job) => run(&mut db, job),
                        Err(_) => return,
                    }
                }
            })?);
        }
        Ok(Store {
            inner: Arc::new(Inner {
                path: path.to_path_buf(),
                writer: Some(wtx),
                readers: Some(rtx),
                threads,
            }),
        })
    }

    fn queue(&self, writer: bool, job: Job) {
        let q = if writer {
            &self.inner.writer
        } else {
            &self.inner.readers
        };
        // A closed queue drops the job, and with it the reply's sender: the caller sees `Gone`.
        if let Some(q) = q {
            let _ = q.send(job);
        }
    }

    fn job<T, E, F>(writer: bool, f: F, reply: impl FnOnce(Result<T, E>) + Send + 'static) -> Job
    where
        T: Send + 'static,
        E: From<Error> + Send + 'static,
        F: FnOnce(&mut Db) -> Result<T, E> + Send + 'static,
    {
        let begin = if writer { "BEGIN IMMEDIATE" } else { "BEGIN" };
        Box::new(move |db: &mut Db| reply(in_transaction(db, begin, f)))
    }

    /// Queues `f` on the writer: one `BEGIN IMMEDIATE` transaction, committed on `Ok`, rolled
    /// back on `Err`. A gone writer (or a panicking job) answers [`Error::Gone`].
    pub async fn write<T, E, F>(&self, f: F) -> Result<T, E>
    where
        T: Send + 'static,
        E: From<Error> + Send + 'static,
        F: FnOnce(&mut Db) -> Result<T, E> + Send + 'static,
    {
        let (tx, rx) = tokio::sync::oneshot::channel();
        self.queue(
            true,
            Self::job(true, f, move |r| {
                let _ = tx.send(r);
            }),
        );
        rx.await.unwrap_or_else(|_| Err(E::from(Error::Gone)))
    }

    /// Queues `f` on a reader: one read transaction (one snapshot) on a read-only connection.
    pub async fn read<T, E, F>(&self, f: F) -> Result<T, E>
    where
        T: Send + 'static,
        E: From<Error> + Send + 'static,
        F: FnOnce(&mut Db) -> Result<T, E> + Send + 'static,
    {
        let (tx, rx) = tokio::sync::oneshot::channel();
        self.queue(
            false,
            Self::job(false, f, move |r| {
                let _ = tx.send(r);
            }),
        );
        rx.await.unwrap_or_else(|_| Err(E::from(Error::Gone)))
    }

    /// As [`Store::write`], waiting on the calling thread (start, the owner's CLI, tests).
    pub fn write_blocking<T, E, F>(&self, f: F) -> Result<T, E>
    where
        T: Send + 'static,
        E: From<Error> + Send + 'static,
        F: FnOnce(&mut Db) -> Result<T, E> + Send + 'static,
    {
        let (tx, rx) = mpsc::sync_channel(1);
        self.queue(
            true,
            Self::job(true, f, move |r| {
                let _ = tx.send(r);
            }),
        );
        rx.recv().unwrap_or_else(|_| Err(E::from(Error::Gone)))
    }

    /// As [`Store::read`], waiting on the calling thread.
    pub fn read_blocking<T, E, F>(&self, f: F) -> Result<T, E>
    where
        T: Send + 'static,
        E: From<Error> + Send + 'static,
        F: FnOnce(&mut Db) -> Result<T, E> + Send + 'static,
    {
        let (tx, rx) = mpsc::sync_channel(1);
        self.queue(
            false,
            Self::job(false, f, move |r| {
                let _ = tx.send(r);
            }),
        );
        rx.recv().unwrap_or_else(|_| Err(E::from(Error::Gone)))
    }

    /// Purges each XUID ([`Db::purge_player`]), one write job per XUID; the rows deleted in all.
    pub fn purge_players_blocking(&self, xuids: &[u64]) -> Result<u64, Error> {
        let mut n = 0;
        for &x in xuids {
            n += self.write_blocking(move |db| db.purge_player(x))?;
        }
        Ok(n)
    }

    /// As [`Store::purge_players_blocking`], without blocking the caller's thread.
    pub async fn purge_players(&self, xuids: &[u64]) -> Result<u64, Error> {
        let mut n = 0;
        for &x in xuids {
            n += self.write(move |db| db.purge_player(x)).await?;
        }
        Ok(n)
    }

    /// The periodic checkpoint: `PRAGMA wal_checkpoint(PASSIVE)` on a connection of its own,
    /// outside the writer's queue. PASSIVE never waits (no busy handler): it folds what no reader
    /// still needs and leaves the rest for the next run, so neither the writer nor a reader ever
    /// waits on it. Answers whether every frame of the WAL was folded.
    pub fn checkpoint_blocking(&self) -> Result<bool, Error> {
        self.checkpoint_with("PASSIVE", Duration::ZERO)
    }

    /// The stop's checkpoint: `PRAGMA wal_checkpoint(TRUNCATE)` on a connection of its own, the
    /// WAL folded into the file and emptied. Only for a clean stop, when no game request waits on
    /// the writer: it waits at most [`STOP_CHECKPOINT_WAIT`] for a reader or another process
    /// (then the WAL is simply left for the next start). Answers whether it was emptied.
    pub fn checkpoint_truncate_blocking(&self) -> Result<bool, Error> {
        self.checkpoint_with("TRUNCATE", STOP_CHECKPOINT_WAIT)
    }

    fn checkpoint_with(&self, mode: &'static str, wait: Duration) -> Result<bool, Error> {
        let c = Connection::open_with_flags(
            &self.inner.path,
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        c.busy_timeout(wait)?;
        // (busy, frames in the WAL, frames folded); -1 frames: not in WAL mode.
        let (busy, log, folded): (i64, i64, i64) =
            c.query_row(&format!("PRAGMA wal_checkpoint({mode})"), [], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })?;
        c.close().map_err(|(_, e)| Error::Sqlite(e))?;
        Ok(busy == 0 && log == folded)
    }
}

/// Header and fingerprint checks of a game store file, read only (a restore checks the file it
/// extracted before the server ever opens it): its `user_version`, or why this build cannot open
/// it ([`OpenError`]). A file with no schema yet is version 0.
pub fn check_file(path: &Path) -> Result<u32, OpenError> {
    let ro = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    let version = check_header(&ro)?;
    if version >= 1 {
        check_fingerprint(&ro)?;
    }
    Ok(version)
}

/// A consistent copy of the SQLite file `src` into the new file `dst` (SQLite's online backup,
/// DESIGN.md §7.6): one read transaction on its own read-only connection copies every page in one
/// step, so writers keep working (WAL) and the copy is one snapshot. `dst` must not exist; it is
/// created 0600, checked with `PRAGMA quick_check` and synced before this returns; on any failure
/// it is removed. Works for `game.sqlite` and `registry.sqlite` alike, from any thread.
pub fn backup_file(src: &Path, dst: &Path) -> Result<(), Error> {
    // An existing destination is refused before anything is touched (and never removed).
    create_exclusive(dst)?;
    let done = (|| -> Result<(), Error> {
        let from = Connection::open_with_flags(
            src,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        from.busy_timeout(BUSY_TIMEOUT)?;
        let mut to = Connection::open_with_flags(
            dst,
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        to.busy_timeout(BUSY_TIMEOUT)?;
        {
            use rusqlite::backup::StepResult;
            let b = rusqlite::backup::Backup::new(&from, &mut to)?;
            // -1: every page in one step, one snapshot of the source; a busy or locked source
            // is retried for as long as the busy timeout.
            let deadline = std::time::Instant::now() + BUSY_TIMEOUT;
            loop {
                match b.step(-1)? {
                    StepResult::Done => break,
                    StepResult::More => {}
                    _ if std::time::Instant::now() < deadline => {
                        std::thread::sleep(Duration::from_millis(25));
                    }
                    _ => {
                        return Err(Error::Sqlite(rusqlite::Error::SqliteFailure(
                            rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_BUSY),
                            None,
                        )));
                    }
                }
            }
        }
        let check: String = to.query_row("PRAGMA quick_check", [], |r| r.get(0))?;
        if check != "ok" {
            return Err(Error::Sqlite(rusqlite::Error::SqliteFailure(
                rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_CORRUPT),
                None,
            )));
        }
        // The copy is a self-contained file: no WAL beside it.
        to.pragma_update(None, "journal_mode", "DELETE")?;
        to.close().map_err(|(_, e)| Error::Sqlite(e))?;
        // Windows flushes only a handle opened for writing.
        fs::OpenOptions::new().write(true).open(dst)?.sync_all()?;
        Ok(())
    })();
    if done.is_err() {
        let _ = fs::remove_file(dst);
    }
    done
}

fn create_exclusive(path: &Path) -> std::io::Result<()> {
    let mut o = fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    o.open(path).map(|_| ())
}
