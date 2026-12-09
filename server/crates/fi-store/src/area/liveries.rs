//! The liveries area (S4; [`super`]): its part of game v1 ([`V1`]), its purge and its store
//! methods (the design blobs by SHA-256, the per-player byte quota, the 512-livery cap).

use super::Area;
use rusqlite::{Connection, OptionalExtension, params};

/// The area.
pub const AREA: Area = Area {
    name: "liveries",
    v1: V1,
    purge,
};

/// The area's tables and indexes in game v1 (editable in place until S9 freezes v1).
pub const V1: &str = r#"
-- liveries (S4): ids minted at random (62 bits, SERVER.md §9 "Livery ids"), never reused: a
-- removed or capped livery keeps its row with `hidden_at` set and its design dropped. `fact_id`
-- answers a replayed CreateVersionedLivery with the id it minted. A design is one `livery_blob`
-- row by SHA-256, shared by every draft and livery naming it, with the `fi_peerdata` rules
-- version it passed (`validator_version`, DESIGN.md §5.5).

CREATE TABLE livery_blob (
    sha256 BLOB PRIMARY KEY CHECK (length(sha256) = 32),
    size INTEGER NOT NULL CHECK (size = length(data)),
    data BLOB NOT NULL,
    validator_version INTEGER NOT NULL,
    created_at INTEGER NOT NULL
) STRICT;

CREATE TABLE game_livery (
    id INTEGER PRIMARY KEY,
    xuid INTEGER NOT NULL,
    name TEXT NOT NULL,
    car_id INTEGER NOT NULL,
    number_of_layers INTEGER NOT NULL,
    blob_sha256 BLOB,
    session_id BLOB,
    fact_id BLOB UNIQUE,
    created_at INTEGER NOT NULL,
    hidden_at INTEGER,
    CHECK ((hidden_at IS NULL) = (blob_sha256 IS NOT NULL))
) STRICT;
CREATE INDEX game_livery_player ON game_livery (xuid, created_at);
CREATE INDEX game_livery_blob ON game_livery (blob_sha256);

CREATE TABLE game_livery_draft (
    xuid INTEGER NOT NULL,
    name TEXT NOT NULL,
    car_id INTEGER NOT NULL,
    number_of_layers INTEGER NOT NULL,
    blob_sha256 BLOB NOT NULL,
    session_id BLOB,
    updated_at INTEGER NOT NULL,
    PRIMARY KEY (xuid, name, car_id)
) STRICT;
CREATE INDEX game_livery_draft_blob ON game_livery_draft (blob_sha256);

CREATE TABLE game_livery_thumbnail (
    livery_id INTEGER PRIMARY KEY REFERENCES game_livery (id) ON DELETE CASCADE,
    size INTEGER NOT NULL CHECK (size = length(data)),
    format TEXT NOT NULL,
    data BLOB NOT NULL,
    validator_version INTEGER NOT NULL,
    created_at INTEGER NOT NULL
) STRICT;
"#;

/// The per-player tables and their XUID column (`game_livery_thumbnail` goes with its livery by
/// `ON DELETE CASCADE`).
pub const PLAYER_TABLES: &[(&str, &str)] =
    &[("game_livery", "xuid"), ("game_livery_draft", "xuid")];

/// Versioned liveries one player keeps visible (DESIGN.md §7.6; production keeps the newest per
/// profile, `fi_db::liveries::MAX_PER_PROFILE`): past it the oldest one no shared file names is
/// taken off (its row kept, its design dropped), as production drops its oldest.
pub const MAX_PER_PLAYER: i64 = 512;

/// Drafts (pending copies) one player keeps, the newest (production's `MAX_DRAFTS`).
pub const MAX_DRAFTS: i64 = 5;

/// The design bytes one player's drafts and liveries may name, each blob once (production's
/// `DEFAULT_ACCOUNT_BYTES`, 25 MiB: 50 designs of the largest size).
pub const MAX_PLAYER_BYTES: i64 = 25 * 1024 * 1024;

/// The player's liveries and drafts, then (when it had any) every design blob no row names any
/// more (not counted).
fn purge(conn: &Connection, xuid: i64) -> rusqlite::Result<u64> {
    let n = super::delete_by(conn, xuid, PLAYER_TABLES)?;
    if n == 0 {
        return Ok(0);
    }
    conn.execute(
        "DELETE FROM livery_blob WHERE sha256 NOT IN (
             SELECT blob_sha256 FROM game_livery WHERE blob_sha256 IS NOT NULL
             UNION SELECT blob_sha256 FROM game_livery_draft)",
        [],
    )?;
    Ok(n)
}

/// Drops each of `shas` that no draft or livery names any more. The blobs dropped.
pub fn release(conn: &Connection, shas: &[Vec<u8>]) -> rusqlite::Result<u64> {
    let mut n = 0u64;
    for sha in shas {
        n += conn.execute(
            "DELETE FROM livery_blob WHERE sha256 = ?1
                AND NOT EXISTS (SELECT 1 FROM game_livery WHERE blob_sha256 = ?1)
                AND NOT EXISTS (SELECT 1 FROM game_livery_draft WHERE blob_sha256 = ?1)",
            params![sha],
        )? as u64;
    }
    Ok(n)
}

/// The design bytes the player's drafts and visible liveries name, each blob once.
pub fn player_bytes(conn: &Connection, xuid: i64) -> rusqlite::Result<i64> {
    conn.query_row(
        "SELECT coalesce(sum(b.size), 0) FROM livery_blob b WHERE b.sha256 IN (
             SELECT blob_sha256 FROM game_livery WHERE xuid = ?1 AND blob_sha256 IS NOT NULL
             UNION SELECT blob_sha256 FROM game_livery_draft WHERE xuid = ?1)",
        params![xuid],
        |r| r.get(0),
    )
}

/// Whether one of the player's drafts or visible liveries already names `sha`.
pub fn player_names(conn: &Connection, xuid: i64, sha: &[u8]) -> rusqlite::Result<bool> {
    Ok(conn
        .query_row(
            "SELECT 1 FROM game_livery WHERE xuid = ?1 AND blob_sha256 = ?2
             UNION ALL SELECT 1 FROM game_livery_draft WHERE xuid = ?1 AND blob_sha256 = ?2
             LIMIT 1",
            params![xuid, sha],
            |_| Ok(()),
        )
        .optional()?
        .is_some())
}

/// Keeps `data` as the blob `sha` (once; an existing blob keeps its row) checked with rules
/// `validator_version`.
pub fn keep_blob(
    conn: &Connection,
    sha: &[u8],
    data: &[u8],
    validator_version: u32,
    now_ms: i64,
) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO livery_blob (sha256, size, data, validator_version, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT (sha256) DO UPDATE SET validator_version = excluded.validator_version
         WHERE livery_blob.validator_version < excluded.validator_version",
        params![
            sha,
            i64::try_from(data.len()).unwrap_or(i64::MAX),
            data,
            validator_version,
            now_ms
        ],
    )?;
    Ok(())
}

/// Takes livery `id` off: `hidden_at` set, its design and thumbnail dropped, its blob released
/// when nothing else names it. Whether it was visible.
pub fn take_off(conn: &Connection, id: i64, now_ms: i64) -> rusqlite::Result<bool> {
    let sha: Option<Option<Vec<u8>>> = conn
        .query_row(
            "SELECT blob_sha256 FROM game_livery WHERE id = ?1 AND hidden_at IS NULL",
            params![id],
            |r| r.get(0),
        )
        .optional()?;
    let Some(sha) = sha else {
        return Ok(false);
    };
    conn.execute(
        "UPDATE game_livery SET hidden_at = ?2, blob_sha256 = NULL WHERE id = ?1",
        params![id, now_ms],
    )?;
    conn.execute(
        "DELETE FROM game_livery_thumbnail WHERE livery_id = ?1",
        params![id],
    )?;
    release(conn, &sha.into_iter().collect::<Vec<_>>())?;
    Ok(true)
}

/// Keeps the player's newest [`MAX_DRAFTS`] drafts and releases the blobs of the others. The
/// drafts dropped.
pub fn prune_drafts(conn: &Connection, xuid: i64) -> rusqlite::Result<u64> {
    let mut stmt = conn.prepare(
        "SELECT name, car_id, blob_sha256 FROM game_livery_draft WHERE xuid = ?1
          ORDER BY updated_at DESC, name, car_id LIMIT -1 OFFSET ?2",
    )?;
    let old: Vec<(String, i64, Vec<u8>)> = stmt
        .query_map(params![xuid, MAX_DRAFTS], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })?
        .collect::<Result<_, _>>()?;
    for (name, car, _) in &old {
        conn.execute(
            "DELETE FROM game_livery_draft WHERE xuid = ?1 AND name = ?2 AND car_id = ?3",
            params![xuid, name, car],
        )?;
    }
    let shas: Vec<Vec<u8>> = old.into_iter().map(|(_, _, s)| s).collect();
    release(conn, &shas)?;
    Ok(shas.len() as u64)
}

/// Takes off the player's oldest visible liveries past [`MAX_PER_PLAYER`] that no storefront
/// file shares ([`take_off`]). The liveries taken off.
pub fn cap_liveries(conn: &Connection, xuid: i64, now_ms: i64) -> rusqlite::Result<u64> {
    let mut stmt = conn.prepare(
        "SELECT l.id FROM game_livery l WHERE l.xuid = ?1 AND l.hidden_at IS NULL
            AND NOT EXISTS (SELECT 1 FROM storefront_file f WHERE f.livery_id = l.id)
          ORDER BY l.created_at DESC, l.id DESC LIMIT -1 OFFSET ?2",
    )?;
    let shared: i64 = conn.query_row(
        "SELECT count(*) FROM game_livery l WHERE l.xuid = ?1 AND l.hidden_at IS NULL
            AND EXISTS (SELECT 1 FROM storefront_file f WHERE f.livery_id = l.id)",
        params![xuid],
        |r| r.get(0),
    )?;
    let keep = (MAX_PER_PLAYER - shared).max(0);
    let old: Vec<i64> = stmt
        .query_map(params![xuid, keep], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    let mut n = 0u64;
    for id in old {
        n += u64::from(take_off(conn, id, now_ms)?);
    }
    Ok(n)
}
