//! The core area (S1; [`super`]): its part of game v1 ([`V1`]) and its purge.

use super::Area;
use rusqlite::Connection;

/// The area.
pub const AREA: Area = Area {
    name: "core",
    v1: V1,
    purge,
};

/// The area's tables and indexes in game v1 (editable in place until S9 freezes v1).
pub const V1: &str = r#"
-- core (S1): idempotency facts, the players the game plane has served, the purged players,
-- gold snapshots.

-- Idempotency of the game's posts: target::fact_id (UUIDv5 in the game session's namespace).
CREATE TABLE fact (
    id BLOB PRIMARY KEY CHECK (length(id) = 16),
    at INTEGER NOT NULL
) STRICT, WITHOUT ROWID;
CREATE INDEX fact_at ON fact (at);

-- The players the game plane has served: the registered case of each XUID's gamertag, so one
-- player's answers can name another (boards, storefront, profile settings).
CREATE TABLE game_player (
    xuid INTEGER PRIMARY KEY,
    gamertag TEXT NOT NULL,
    updated_at INTEGER NOT NULL
) STRICT;

-- The purged players (Db::purge_player): a retired XUID never comes back (the registry never
-- hands it out again), and the game plane refuses its writes, so a request queued behind the purge
-- never fills the player's rows again. Kept by every purge (it is the purge's own record).
CREATE TABLE game_retired (
    xuid INTEGER PRIMARY KEY
) STRICT;

CREATE TABLE gold_snapshot (
    name TEXT PRIMARY KEY,
    built_at INTEGER NOT NULL,
    payload TEXT NOT NULL CHECK (json_valid(payload))
) STRICT;
"#;

/// The per-player tables and their XUID column.
pub const PLAYER_TABLES: &[(&str, &str)] = &[("game_player", "xuid")];

/// The XUID columns a purge keeps on purpose: `game_retired` is the purge's own record.
pub const KEPT_XUID_COLUMNS: &[(&str, &str)] = &[("game_retired", "xuid")];

fn purge(conn: &Connection, xuid: i64) -> rusqlite::Result<u64> {
    super::delete_by(conn, xuid, PLAYER_TABLES)
}
