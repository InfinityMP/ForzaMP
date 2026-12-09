//! The store's areas (OD-254 M2): each one owns one file, `area/<area>.rs`: its part of game v1
//! (`V1`, the area's `CREATE TABLE` / `CREATE INDEX` statements), the purge of a player's rows,
//! and the area's store methods as the area grows. An M2 area agent edits only its own file;
//! adding an area adds one line to [`AREAS`] and one `mod` line here.
//!
//! | Area | Owner | Tables |
//! | --- | --- | --- |
//! | [`core`] | S1 | `fact`, `game_player`, `game_retired`, `gold_snapshot` |
//! | [`profile`] | S1 | `game_logon`, `game_profile`, `game_profile_table`, `game_transaction`, `game_xp`, `player_position` |
//! | [`boards`] | S3 | `game_score` |
//! | [`ghosts`] | S3 | `ghost_blob`, `game_ghost` |
//! | [`liveries`] | S4 | `livery_blob`, `game_livery`, `game_livery_draft`, `game_livery_thumbnail` |
//! | [`storefront`] | S4 | `game_car_setup`, `game_tune`, `game_layer_group`, `game_layer_group_draft`, `storefront_file`, `storefront_follow`, `storefront_mark` |
//! | [`clubs`] | S5 | `game_club`, `game_club_member`, `game_club_history`, `game_club_invite`, `game_club_notice`, `game_club_request`, `game_club_setting` |
//! | [`inbox`] | S5 | `game_notification` |
//! | [`drivatars`] | S6 | `game_drivatar` |
//! | [`fm5`] | S7 | `fm5_score` |
//!
//! **Rules for an area's `V1`.** Plain `CREATE TABLE` / `CREATE INDEX` statements, `STRICT`
//! tables, XUIDs as `INTEGER` (the XUID's bits as a signed 64-bit integer), times as Unix
//! milliseconds, blobs keyed by SHA-256 (DESIGN.md §7.5). A foreign key never crosses areas (each
//! area is applied, and purged, on its own); a table's name starts with the area's usual prefix.
//! Every per-player table is purged by its area's `purge`, which [`crate::Db::purge_player`] runs
//! for every area in [`AREAS`] order. Game v1 is frozen (S9): a change is a migration in
//! `schema::MIGRATIONS`, never an edit of a `V1`.

pub mod boards;
pub mod clubs;
pub mod core;
pub mod drivatars;
pub mod fm5;
pub mod ghosts;
pub mod inbox;
pub mod liveries;
pub mod profile;
pub mod storefront;

use rusqlite::{Connection, params};

/// One area: its name, its part of game v1 and its purge.
pub struct Area {
    /// The area's name (its file is `area/<name>.rs`).
    pub name: &'static str,
    /// Its tables and indexes in game v1.
    pub v1: &'static str,
    /// Deletes every row of the XUID (`xuid` as SQLite stores it) the area keeps; the rows
    /// deleted. Runs inside the purge's transaction; idempotent.
    pub purge: fn(&Connection, i64) -> rusqlite::Result<u64>,
}

/// Every area, in the order game v1 creates them and a purge visits them.
pub const AREAS: &[Area] = &[
    core::AREA,
    profile::AREA,
    boards::AREA,
    ghosts::AREA,
    liveries::AREA,
    storefront::AREA,
    clubs::AREA,
    inbox::AREA,
    drivatars::AREA,
    fm5::AREA,
];

/// `DELETE FROM <table> WHERE <column> = xuid` for each pair; the rows deleted.
pub(crate) fn delete_by(
    conn: &Connection,
    xuid: i64,
    tables: &[(&str, &str)],
) -> rusqlite::Result<u64> {
    let mut n = 0u64;
    for (table, column) in tables {
        n += conn.execute(
            &format!("DELETE FROM {table} WHERE {column} = ?1"),
            params![xuid],
        )? as u64;
    }
    Ok(n)
}
