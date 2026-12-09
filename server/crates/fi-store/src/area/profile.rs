//! The profile area (S1; [`super`]): its part of game v1 ([`V1`]) and its purge.

use super::Area;
use rusqlite::Connection;

/// The area.
pub const AREA: Area = Area {
    name: "profile",
    v1: V1,
    purge,
};

/// The area's tables and indexes in game v1 (editable in place until S9 freezes v1).
pub const V1: &str = r#"
-- profile (S1): the profile sync the game posts, the reconcile ring, XP events, the position.

CREATE TABLE game_logon (
    xuid INTEGER PRIMARY KEY,
    career_level INTEGER NOT NULL DEFAULT 0,
    badge_id INTEGER NOT NULL DEFAULT 0,
    player_title_id INTEGER NOT NULL DEFAULT 0,
    title_version INTEGER,
    tables_tran_id INTEGER,
    last_session_id BLOB,
    first_logon_at INTEGER,
    last_logon_at INTEGER,
    updated_at INTEGER NOT NULL
) STRICT;

CREATE TABLE game_profile (
    xuid INTEGER PRIMARY KEY,
    data TEXT NOT NULL CHECK (json_valid(data)),
    updated_at INTEGER NOT NULL,
    row_version INTEGER NOT NULL DEFAULT 1
) STRICT;

CREATE TABLE game_profile_table (
    xuid INTEGER NOT NULL,
    name TEXT NOT NULL,
    data TEXT NOT NULL CHECK (json_valid(data)),
    updated_at INTEGER NOT NULL,
    PRIMARY KEY (xuid, name)
) STRICT;

-- The kept replies of the reconcilable methods, a ring per player.
CREATE TABLE game_transaction (
    xuid INTEGER NOT NULL,
    slot INTEGER NOT NULL,
    transaction_id BLOB NOT NULL,
    method TEXT NOT NULL,
    reply BLOB NOT NULL,
    session_id BLOB,
    created_at INTEGER NOT NULL,
    PRIMARY KEY (xuid, slot),
    UNIQUE (xuid, transaction_id)
) STRICT;

CREATE TABLE game_xp (
    event_id BLOB PRIMARY KEY,
    xuid INTEGER NOT NULL,
    xp REAL NOT NULL,
    at INTEGER NOT NULL
) STRICT, WITHOUT ROWID;
CREATE INDEX game_xp_player ON game_xp (xuid, at);

CREATE TABLE player_position (
    xuid INTEGER PRIMARY KEY,
    cell INTEGER NOT NULL,
    x INTEGER NOT NULL,
    y INTEGER NOT NULL,
    heading INTEGER,
    car INTEGER,
    session_id BLOB NOT NULL,
    last_event_id BLOB NOT NULL,
    updated_at INTEGER NOT NULL
) STRICT;
"#;

/// The per-player tables and their XUID column.
pub const PLAYER_TABLES: &[(&str, &str)] = &[
    ("game_logon", "xuid"),
    ("game_profile", "xuid"),
    ("game_profile_table", "xuid"),
    ("game_transaction", "xuid"),
    ("game_xp", "xuid"),
    ("player_position", "xuid"),
];

fn purge(conn: &Connection, xuid: i64) -> rusqlite::Result<u64> {
    super::delete_by(conn, xuid, PLAYER_TABLES)
}
