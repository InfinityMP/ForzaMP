//! The ghosts area (S3; [`super`]): each player's ghost per board key and the recordings by
//! SHA-256 (production's `fi_db::scores` ghosts, translated to SQLite). The ghosts are dropped
//! (owner, 2026-12-04): no row is written or read any more; the rows stored before stay in the
//! store files, purged with their player (a recording no ghost uses goes with them).

use super::Area;
use rusqlite::Connection;

/// The area.
pub const AREA: Area = Area {
    name: "ghosts",
    v1: V1,
    purge,
};

/// The area's tables and indexes in game v1 (editable in place until S9 freezes v1).
pub const V1: &str = r#"
-- ghosts (S3): each player's ghost per board key; the recordings by SHA-256.

CREATE TABLE ghost_blob (
    sha256 BLOB PRIMARY KEY CHECK (length(sha256) = 32),
    size INTEGER NOT NULL CHECK (size BETWEEN 1 AND 256000),
    data BLOB NOT NULL CHECK (length(data) = size),
    -- The fi-peerdata rules version the recording passed (DESIGN.md §5.5).
    validator_version INTEGER NOT NULL,
    created_at INTEGER NOT NULL
) STRICT, WITHOUT ROWID;

CREATE TABLE game_ghost (
    xuid INTEGER NOT NULL,
    scoreboard_type INTEGER NOT NULL,
    score_type INTEGER NOT NULL,
    game_scoreboard_id INTEGER NOT NULL,
    track_id INTEGER NOT NULL CHECK (track_id BETWEEN -32768 AND 32767),
    -- The wire's ghostFileId (i32), kept when a later ghost of the key replaces the recording.
    file_id INTEGER NOT NULL UNIQUE CHECK (file_id BETWEEN 1 AND 2147483647),
    score_id BLOB NOT NULL UNIQUE CHECK (length(score_id) = 16),
    score REAL NOT NULL CHECK (score > 0 AND score <= 1e9),
    car_id INTEGER NOT NULL CHECK (car_id BETWEEN -32768 AND 32767),
    blob_sha256 BLOB NOT NULL REFERENCES ghost_blob (sha256),
    size INTEGER NOT NULL CHECK (size BETWEEN 1 AND 256000),
    -- The UploadFile fact that wrote the row.
    event_id BLOB NOT NULL,
    recorded_at INTEGER NOT NULL,
    PRIMARY KEY (xuid, scoreboard_type, score_type, game_scoreboard_id, track_id)
) STRICT;
CREATE INDEX game_ghost_route ON game_ghost (scoreboard_type, score_type, track_id, score);
CREATE INDEX game_ghost_blob ON game_ghost (blob_sha256);
"#;

/// The per-player tables and their XUID column.
pub const PLAYER_TABLES: &[(&str, &str)] = &[("game_ghost", "xuid")];

/// The player's ghosts, then (when it had any) every recording no ghost uses any more (not
/// counted; the purge is one transaction, so no earlier purge left an orphan behind).
fn purge(conn: &Connection, xuid: i64) -> rusqlite::Result<u64> {
    let n = super::delete_by(conn, xuid, PLAYER_TABLES)?;
    if n == 0 {
        return Ok(0);
    }
    drop_orphans(conn)?;
    Ok(n)
}

/// Deletes every recording no ghost uses; the recordings deleted.
fn drop_orphans(conn: &Connection) -> rusqlite::Result<usize> {
    conn.execute(
        "DELETE FROM ghost_blob WHERE sha256 NOT IN (SELECT blob_sha256 FROM game_ghost)",
        [],
    )
}
