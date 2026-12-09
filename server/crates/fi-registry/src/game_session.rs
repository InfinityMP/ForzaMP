//! Game session keys (SEAT_API.md v1.5 §10.4, CR-S157; schema v5): the server keeps the SHA-256 of
//! each key with its id, name, game, the PIN hash it was made with, and when it was made and last
//! used, so a restart does not sign the game out of its data server. Seat and queue state are
//! memory (fi-lobby's hub). The key itself is never stored, logged or returned from here.

use crate::store::{Registry, StoreError};
use rusqlite::{OptionalExtension, params};

/// `last_used_ms` is written at most this often per session (SEAT_API.md §10.4).
pub const TOUCH_EVERY_MS: i64 = 60_000;

/// A stored game session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredSession {
    /// 32 lower-case hex.
    pub id: String,
    /// The name key.
    pub name_key: String,
    /// The `X-Fi-Game` id it was made for.
    pub game: String,
    /// The PIN hash (PHC string) it was made with: a changed hash ends it.
    pub pin_hash: String,
    /// Unix ms.
    pub created_ms: i64,
    /// Unix ms, at most [`TOUCH_EVERY_MS`] stale.
    pub last_used_ms: i64,
}

fn row(r: &rusqlite::Row<'_>) -> rusqlite::Result<StoredSession> {
    Ok(StoredSession {
        id: r.get(0)?,
        name_key: r.get(1)?,
        game: r.get(2)?,
        pin_hash: r.get(3)?,
        created_ms: r.get(4)?,
        last_used_ms: r.get(5)?,
    })
}

const COLUMNS: &str = "id, name_key, game, pin_hash, created_ms, last_used_ms";

impl Registry {
    /// Stores a new session and ends every other session of the same name (the take-over of
    /// §10.4: the newest create with the PIN wins). Answers the ids it ended.
    pub fn session_insert(
        &mut self,
        session: &StoredSession,
        key_sha256: &[u8; 32],
    ) -> Result<Vec<String>, StoreError> {
        let tx = self.conn.transaction()?;
        let ended: Vec<String> = {
            let mut q = tx.prepare("SELECT id FROM game_session WHERE name_key = ?1")?;
            q.query_map(params![session.name_key], |r| r.get(0))?
                .collect::<Result<_, _>>()?
        };
        tx.execute(
            "DELETE FROM game_session WHERE name_key = ?1",
            params![session.name_key],
        )?;
        tx.execute(
            "INSERT INTO game_session (id, key_sha256, name_key, game, pin_hash, created_ms,
                 last_used_ms) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                session.id,
                key_sha256.as_slice(),
                session.name_key,
                session.game,
                session.pin_hash,
                session.created_ms,
                session.last_used_ms
            ],
        )?;
        tx.commit()?;
        Ok(ended)
    }

    /// The session whose key hashes to `key_sha256`, if any (expiry is the caller's check).
    pub fn session_by_key(
        &self,
        key_sha256: &[u8; 32],
    ) -> Result<Option<StoredSession>, StoreError> {
        Ok(self
            .conn
            .query_row(
                &format!("SELECT {COLUMNS} FROM game_session WHERE key_sha256 = ?1"),
                params![key_sha256.as_slice()],
                row,
            )
            .optional()?)
    }

    /// Records a use at `now` when the stored one is [`TOUCH_EVERY_MS`] old or more.
    pub fn session_touch(&mut self, id: &str, now: i64) -> Result<(), StoreError> {
        self.conn.execute(
            "UPDATE game_session SET last_used_ms = ?2 WHERE id = ?1 AND last_used_ms <= ?3",
            params![id, now, now - TOUCH_EVERY_MS],
        )?;
        Ok(())
    }

    /// Ends one session (idempotent).
    pub fn session_delete(&mut self, id: &str) -> Result<(), StoreError> {
        self.conn
            .execute("DELETE FROM game_session WHERE id = ?1", params![id])?;
        Ok(())
    }

    /// Ends every session of a name (ban, reset, `reset-pin`, kick); answers their ids.
    pub fn session_delete_name(&mut self, name_key: &str) -> Result<Vec<String>, StoreError> {
        let tx = self.conn.transaction()?;
        let ids: Vec<String> = {
            let mut q = tx.prepare("SELECT id FROM game_session WHERE name_key = ?1")?;
            q.query_map(params![name_key], |r| r.get(0))?
                .collect::<Result<_, _>>()?
        };
        tx.execute(
            "DELETE FROM game_session WHERE name_key = ?1",
            params![name_key],
        )?;
        tx.commit()?;
        Ok(ids)
    }

    /// Deletes the sessions unused since `before` (Unix ms); answers how many.
    pub fn session_sweep(&mut self, before: i64) -> Result<usize, StoreError> {
        Ok(self.conn.execute(
            "DELETE FROM game_session WHERE last_used_ms < ?1",
            params![before],
        )?)
    }

    /// Stored sessions (diagnostics and tests; never their keys).
    pub fn session_count(&self) -> Result<u64, StoreError> {
        let n: i64 = self
            .conn
            .query_row("SELECT count(*) FROM game_session", [], |r| r.get(0))?;
        Ok(u64::try_from(n).unwrap_or(0))
    }
}

impl Registry {
    /// The `user_version` of the registry file at `path`, read without writing (SERVER.md §12:
    /// a file newer than [`crate::store::SCHEMA_VERSION`] is refused before it is opened for
    /// writing). `0` for an empty file.
    pub fn file_schema(path: &std::path::Path) -> Result<i64, StoreError> {
        let conn = rusqlite::Connection::open_with_flags(
            path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        Ok(conn.query_row("PRAGMA user_version", [], |r| r.get(0))?)
    }
}
