//! The inbox area (S5; [`super`]): its part of game v1 ([`V1`]) and its purge.

use super::Area;
use rusqlite::{Connection, params};

/// The area.
pub const AREA: Area = Area {
    name: "inbox",
    v1: V1,
    purge,
};

/// The area's tables and indexes in game v1 (editable in place until S9 freezes v1).
pub const V1: &str = r#"
-- inbox (S5): each player's notifications (club notices, invites, messages, rival times).

CREATE TABLE game_notification (
    id INTEGER PRIMARY KEY,
    xuid INTEGER NOT NULL,
    type INTEGER NOT NULL,
    struct TEXT NOT NULL,
    params TEXT NOT NULL CHECK (json_valid(params)),
    sent_at INTEGER NOT NULL,
    read INTEGER NOT NULL DEFAULT 0,
    cleared INTEGER NOT NULL DEFAULT 0,
    cleared_by TEXT,
    dedup_key TEXT,
    sender_xuid INTEGER,
    source_id BLOB UNIQUE,
    UNIQUE (xuid, dedup_key)
) STRICT;
CREATE INDEX game_notification_player ON game_notification (xuid, id);
CREATE INDEX game_notification_sender ON game_notification (sender_xuid, type, sent_at);

-- When each player's inbox was last synced (the rivals sync, at most every 25 s).
CREATE TABLE game_inbox (
    xuid INTEGER PRIMARY KEY,
    synced_at INTEGER NOT NULL
) STRICT;
"#;

/// The per-player tables and their XUID column.
pub const PLAYER_TABLES: &[(&str, &str)] = &[
    ("game_notification", "xuid"),
    ("game_notification", "sender_xuid"),
    ("game_inbox", "xuid"),
];

/// `ClubMemberRemoveRecommendation`: its parameters name the recommended member.
pub const REMOVE_RECOMMENDATION: i64 = 0x0702;

/// The player's inbox, the notifications that carry its identity in other inboxes (production's
/// `sender_id` rows), and the removal recommendations naming it (production's erasure).
fn purge(conn: &Connection, xuid: i64) -> rusqlite::Result<u64> {
    let n = conn.execute(
        "DELETE FROM game_notification WHERE type = ?1
           AND json_extract(params, '$.recommendedForRemovalXuid') = ?2",
        params![REMOVE_RECOMMENDATION, xuid],
    )? as u64;
    Ok(n + super::delete_by(conn, xuid, PLAYER_TABLES)?)
}
