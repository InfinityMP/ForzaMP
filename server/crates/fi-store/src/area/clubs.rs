//! The clubs area (S5; [`super`]): its part of game v1 ([`V1`]) and its purge.

use super::Area;
use rusqlite::{Connection, OptionalExtension, params};

/// The area.
pub const AREA: Area = Area {
    name: "clubs",
    v1: V1,
    purge,
};

/// The area's tables and indexes in game v1 (editable in place until S9 freezes v1).
pub const V1: &str = r#"
-- clubs (S5): Car Clubs, one club per player (game_club_member.xuid); members, history,
-- invites, notices, requests and each player's invite setting.

CREATE TABLE game_club (
    id INTEGER PRIMARY KEY,
    tag TEXT NOT NULL UNIQUE,
    name TEXT NOT NULL,
    description TEXT NOT NULL DEFAULT '',
    privacy INTEGER NOT NULL,
    region INTEGER NOT NULL DEFAULT 0,
    attitude INTEGER NOT NULL DEFAULT 0,
    interest INTEGER NOT NULL DEFAULT 0,
    created_at INTEGER NOT NULL
) STRICT;

CREATE TABLE game_club_member (
    xuid INTEGER PRIMARY KEY,
    club_id INTEGER NOT NULL REFERENCES game_club (id) ON DELETE CASCADE,
    role INTEGER NOT NULL,
    joined_at INTEGER NOT NULL,
    xp REAL NOT NULL DEFAULT 0
) STRICT;
CREATE INDEX game_club_member_club ON game_club_member (club_id);
CREATE UNIQUE INDEX game_club_member_leader ON game_club_member (club_id) WHERE role = 1;

CREATE TABLE game_club_history (
    id INTEGER PRIMARY KEY,
    xuid INTEGER NOT NULL,
    club_name TEXT NOT NULL,
    role INTEGER NOT NULL,
    action INTEGER NOT NULL,
    at INTEGER NOT NULL
) STRICT;
CREATE INDEX game_club_history_player ON game_club_history (xuid, id);

CREATE TABLE game_club_invite (
    id INTEGER PRIMARY KEY,
    club_id INTEGER NOT NULL REFERENCES game_club (id) ON DELETE CASCADE,
    xuid INTEGER NOT NULL,
    sender_xuid INTEGER NOT NULL,
    created_at INTEGER NOT NULL,
    UNIQUE (club_id, xuid)
) STRICT;
CREATE INDEX game_club_invite_player ON game_club_invite (xuid);
CREATE INDEX game_club_invite_sender ON game_club_invite (sender_xuid);

CREATE TABLE game_club_notice (
    id INTEGER PRIMARY KEY,
    club_id INTEGER NOT NULL REFERENCES game_club (id) ON DELETE CASCADE,
    xuid INTEGER NOT NULL,
    message TEXT NOT NULL,
    source_id BLOB NOT NULL UNIQUE,
    created_at INTEGER NOT NULL
) STRICT;
CREATE INDEX game_club_notice_club ON game_club_notice (club_id, id);
CREATE INDEX game_club_notice_player ON game_club_notice (xuid);

CREATE TABLE game_club_request (
    club_id INTEGER NOT NULL REFERENCES game_club (id) ON DELETE CASCADE,
    xuid INTEGER NOT NULL,
    created_at INTEGER NOT NULL,
    PRIMARY KEY (club_id, xuid)
) STRICT;
CREATE INDEX game_club_request_player ON game_club_request (xuid);

CREATE TABLE game_club_setting (
    xuid INTEGER PRIMARY KEY,
    accepts_invites INTEGER NOT NULL
) STRICT;

-- Each player's club rate limits (production's rate_limit rows): one fixed window per kind.
CREATE TABLE game_club_limit (
    xuid INTEGER NOT NULL,
    kind TEXT NOT NULL,
    window_start INTEGER NOT NULL,
    count INTEGER NOT NULL,
    PRIMARY KEY (xuid, kind)
) STRICT;
"#;

/// The per-player tables and their XUID column, after the membership.
pub const PLAYER_TABLES: &[(&str, &str)] = &[
    ("game_club_invite", "xuid"),
    ("game_club_invite", "sender_xuid"),
    ("game_club_request", "xuid"),
    ("game_club_setting", "xuid"),
    ("game_club_limit", "xuid"),
    ("game_club_history", "xuid"),
    ("game_club_notice", "xuid"),
];

/// The player's membership first (production's erasure: silent, no history, no notification): a
/// club it led passes to its oldest co-leader, else its oldest member (then the lowest XUID), as
/// a leader who leaves hands over; a club left empty is deleted (its invites, notices and requests by cascade); then the
/// player's own rows.
fn purge(conn: &Connection, xuid: i64) -> rusqlite::Result<u64> {
    let club: Option<i64> = conn
        .query_row(
            "SELECT club_id FROM game_club_member WHERE xuid = ?1",
            params![xuid],
            |r| r.get(0),
        )
        .optional()?;
    let mut n = conn.execute(
        "DELETE FROM game_club_member WHERE xuid = ?1",
        params![xuid],
    )? as u64;
    if let Some(club) = club {
        conn.execute(
            "UPDATE game_club_member SET role = 1 WHERE xuid = (
                 SELECT xuid FROM game_club_member WHERE club_id = ?1
                 ORDER BY role, joined_at, xuid LIMIT 1)
               AND NOT EXISTS (SELECT 1 FROM game_club_member WHERE club_id = ?1 AND role = 1)",
            params![club],
        )?;
        conn.execute(
            "DELETE FROM game_club WHERE id = ?1
               AND NOT EXISTS (SELECT 1 FROM game_club_member WHERE club_id = ?1)",
            params![club],
        )?;
    }
    n += super::delete_by(conn, xuid, PLAYER_TABLES)?;
    Ok(n)
}
