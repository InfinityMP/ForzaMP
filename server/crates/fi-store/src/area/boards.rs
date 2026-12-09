//! The boards area (S3; [`super`]): every player's best per board key (production's
//! `fi_db::scores`, translated to SQLite). The leaderboards are dropped (owner, 2026-12-04): no
//! row is written or read any more; the rows stored before stay in the store files, counted,
//! purged with their player (DESIGN.md §7.3), backed up and wiped as every area's.

use super::Area;
use rusqlite::Connection;

/// The area.
pub const AREA: Area = Area {
    name: "boards",
    v1: V1,
    purge,
};

/// The area's tables and indexes in game v1 (editable in place until S9 freezes v1).
pub const V1: &str = r#"
-- boards (S3): each player's best per board key (production's game_score, keyed by XUID).

CREATE TABLE game_score (
    xuid INTEGER NOT NULL,
    scoreboard_type INTEGER NOT NULL,
    score_type INTEGER NOT NULL,
    game_scoreboard_id INTEGER NOT NULL,
    -- i16 on the wire; -1 for boards without a track (speed traps and zones, skills).
    track_id INTEGER NOT NULL CHECK (track_id BETWEEN -32768 AND 32767),
    score REAL NOT NULL CHECK (score > 0 AND score <= 1e9),
    -- The SubmitScore fact that set the row (the wire's scoreId).
    score_id BLOB NOT NULL UNIQUE CHECK (length(score_id) = 16),
    car_id INTEGER NOT NULL CHECK (car_id BETWEEN -32768 AND 32767),
    car_class_id INTEGER NOT NULL CHECK (car_class_id BETWEEN 0 AND 255),
    car_pi REAL NOT NULL,
    is_clean INTEGER NOT NULL,
    used_stm INTEGER NOT NULL,
    used_tcs INTEGER NOT NULL,
    used_abs INTEGER NOT NULL,
    used_auto_brake INTEGER NOT NULL,
    used_auto_shifting INTEGER NOT NULL,
    used_clutch INTEGER NOT NULL,
    -- The submitted ScoreboardScoreData (a few hundred bytes; at most 4 KiB).
    data TEXT NOT NULL CHECK (json_valid(data) AND json_type(data) = 'object' AND length(data) <= 4096),
    submitted_at INTEGER NOT NULL,
    PRIMARY KEY (xuid, scoreboard_type, score_type, game_scoreboard_id, track_id)
) STRICT;
-- A route board (any event on a track) and an event board (trackless boards name their event).
CREATE INDEX game_score_track ON game_score (scoreboard_type, score_type, track_id, score);
CREATE INDEX game_score_event ON game_score (scoreboard_type, score_type, game_scoreboard_id, score);
"#;

/// The per-player tables and their XUID column.
pub const PLAYER_TABLES: &[(&str, &str)] = &[("game_score", "xuid")];

fn purge(conn: &Connection, xuid: i64) -> rusqlite::Result<u64> {
    super::delete_by(conn, xuid, PLAYER_TABLES)
}
