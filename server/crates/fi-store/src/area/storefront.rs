//! The storefront area (S4; [`super`]): its part of game v1 ([`V1`]), its purge, and the size of
//! `game.sqlite` the per-server soft limit compares ([`game_bytes`], DESIGN.md §7.6).

use super::Area;
use rusqlite::{Connection, params};

/// The area.
pub const AREA: Area = Area {
    name: "storefront",
    v1: V1,
    purge,
};

/// The area's tables and indexes in game v1 (editable in place until S9 freezes v1).
pub const V1: &str = r#"
-- storefront (S4): car setups and vinyl groups (the libraries), versioned tunes and vinyl groups,
-- every player's shared files (each with its creator's XUID), follows and marks. Every upload
-- other players' games read records the `fi_peerdata` rules version it passed
-- (`validator_version`; a preview or thumbnail `*_version`, NULL when it did not pass: it is
-- then never shown to another player; DESIGN.md §5.5). Versioned ids are minted at random (62
-- bits) and never reused; `fact_id` answers a replayed create with the id it minted.

CREATE TABLE game_car_setup (
    xuid INTEGER NOT NULL,
    car_id INTEGER NOT NULL,
    name TEXT NOT NULL,
    binary_version INTEGER NOT NULL,
    installed_parts TEXT NOT NULL CHECK (json_valid(installed_parts)),
    tuning TEXT NOT NULL CHECK (json_valid(tuning)),
    validator_version INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    PRIMARY KEY (xuid, car_id, name)
) STRICT;

CREATE TABLE game_tune (
    id INTEGER PRIMARY KEY,
    xuid INTEGER NOT NULL,
    car_id INTEGER NOT NULL,
    name TEXT NOT NULL,
    binary_version INTEGER NOT NULL,
    installed_parts TEXT NOT NULL CHECK (json_valid(installed_parts)),
    tuning TEXT NOT NULL CHECK (json_valid(tuning)),
    validator_version INTEGER NOT NULL,
    fact_id BLOB UNIQUE,
    hidden_at INTEGER,
    created_at INTEGER NOT NULL
) STRICT;
CREATE INDEX game_tune_player ON game_tune (xuid, created_at);

CREATE TABLE game_layer_group (
    id INTEGER PRIMARY KEY,
    xuid INTEGER NOT NULL,
    name TEXT NOT NULL,
    number_of_layers INTEGER NOT NULL,
    data BLOB NOT NULL,
    validator_version INTEGER NOT NULL,
    thumbnail BLOB,
    thumbnail_version INTEGER,
    fact_id BLOB UNIQUE,
    hidden_at INTEGER,
    created_at INTEGER NOT NULL
) STRICT;
CREATE INDEX game_layer_group_player ON game_layer_group (xuid, created_at);

CREATE TABLE game_layer_group_draft (
    xuid INTEGER NOT NULL,
    name TEXT NOT NULL,
    number_of_layers INTEGER NOT NULL,
    data BLOB NOT NULL,
    validator_version INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    PRIMARY KEY (xuid, name)
) STRICT;

CREATE TABLE storefront_file (
    id INTEGER PRIMARY KEY,
    xuid INTEGER NOT NULL,
    kind TEXT NOT NULL CHECK (kind IN ('livery', 'group', 'tune')),
    livery_id INTEGER UNIQUE,
    group_id INTEGER UNIQUE,
    tune_id INTEGER UNIQUE,
    file_type INTEGER NOT NULL,
    car_id INTEGER NOT NULL,
    title TEXT NOT NULL,
    description TEXT NOT NULL,
    keyword_one INTEGER NOT NULL,
    keyword_two INTEGER NOT NULL,
    layers INTEGER NOT NULL DEFAULT 0,
    meta TEXT NOT NULL DEFAULT '{}' CHECK (json_valid(meta)),
    preview BLOB,
    preview_version INTEGER,
    downloads INTEGER NOT NULL DEFAULT 0,
    likes INTEGER NOT NULL DEFAULT 0,
    uses INTEGER NOT NULL DEFAULT 0,
    views INTEGER NOT NULL DEFAULT 0,
    strikes INTEGER NOT NULL DEFAULT 0,
    removed_at INTEGER,
    created_at INTEGER NOT NULL,
    preview_token BLOB NOT NULL UNIQUE
) STRICT;
CREATE INDEX storefront_file_player ON storefront_file (xuid);
CREATE INDEX storefront_file_listing ON storefront_file (kind, created_at);

CREATE TABLE storefront_follow (
    xuid INTEGER NOT NULL,
    creator_xuid INTEGER NOT NULL,
    created_at INTEGER NOT NULL,
    PRIMARY KEY (xuid, creator_xuid)
) STRICT, WITHOUT ROWID;
CREATE INDEX storefront_follow_creator ON storefront_follow (creator_xuid);

CREATE TABLE storefront_mark (
    xuid INTEGER NOT NULL,
    file_id INTEGER NOT NULL,
    kind TEXT NOT NULL CHECK (kind IN ('download', 'like', 'use', 'view', 'report')),
    created_at INTEGER NOT NULL,
    PRIMARY KEY (xuid, file_id, kind)
) STRICT, WITHOUT ROWID;
CREATE INDEX storefront_mark_file ON storefront_mark (file_id);
"#;

/// The per-player tables and their XUID column.
pub const PLAYER_TABLES: &[(&str, &str)] = &[
    ("storefront_mark", "xuid"),
    ("storefront_file", "xuid"),
    ("storefront_follow", "xuid"),
    ("storefront_follow", "creator_xuid"),
    ("game_car_setup", "xuid"),
    ("game_tune", "xuid"),
    ("game_layer_group", "xuid"),
    ("game_layer_group_draft", "xuid"),
];

/// Other players' marks on the player's files, then the player's own rows.
fn purge(conn: &Connection, xuid: i64) -> rusqlite::Result<u64> {
    let marks = conn.execute(
        "DELETE FROM storefront_mark WHERE file_id IN (
             SELECT id FROM storefront_file WHERE xuid = ?1)",
        params![xuid],
    )? as u64;
    Ok(marks + super::delete_by(conn, xuid, PLAYER_TABLES)?)
}

/// The bytes `game.sqlite` holds (`page_count × page_size`, the WAL not counted): what the
/// per-server soft limit compares (DESIGN.md §7.6). Two pragmas, no table read.
pub fn game_bytes(conn: &Connection) -> rusqlite::Result<i64> {
    let pages: i64 = conn.query_row("PRAGMA page_count", [], |r| r.get(0))?;
    let size: i64 = conn.query_row("PRAGMA page_size", [], |r| r.get(0))?;
    Ok(pages.saturating_mul(size))
}
