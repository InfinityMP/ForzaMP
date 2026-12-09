//! The fm5 area (S7; [`super`]): Forza Motorsport 5's career scores, one best per player and key
//! (production's `fi_db::fm5`, translated to SQLite). FM5's leaderboards are dropped (owner,
//! 2026-12-04): no row is written or read any more (`GetBestScores` answers the game's own reset,
//! [`Best`]); the rows stored before stay in the store files, purged with their player.

use super::Area;
use rusqlite::Connection;

/// The area.
pub const AREA: Area = Area {
    name: "fm5",
    v1: V1,
    purge,
};

/// The area's tables and indexes in game v1 (editable in place until S9 freezes v1).
pub const V1: &str = r#"
-- fm5 (S7): Forza Motorsport 5's career scores, one best per player, type and key (production's
-- fm5_score keyed by XUID; its logon and profile rows are the profile area's).

CREATE TABLE fm5_score (
    xuid INTEGER NOT NULL,
    -- SubmitScore's `type`: 0 time (lower is better), 1 drift (higher is better).
    score_type INTEGER NOT NULL CHECK (score_type IN (0, 1)),
    scoreboard_type INTEGER NOT NULL CHECK (scoreboard_type BETWEEN -2147483648 AND 2147483647),
    -- -1 for a private race (OD-206 "Scores verified").
    game_scoreboard_id INTEGER NOT NULL CHECK (game_scoreboard_id BETWEEN -2147483648 AND 2147483647),
    track_id INTEGER NOT NULL CHECK (track_id BETWEEN -32768 AND 32767),
    car_id INTEGER NOT NULL CHECK (car_id BETWEEN -32768 AND 32767),
    car_class_id INTEGER NOT NULL CHECK (car_class_id BETWEEN 0 AND 255),
    car_drive_type_id INTEGER NOT NULL CHECK (car_drive_type_id BETWEEN 0 AND 255),
    -- The wire's f32, finite and not negative; a time of 0 would be a best no dirty time could
    -- lower (response spec §11.2).
    score REAL NOT NULL CHECK (score >= 0 AND score <= 3.4028234663852886e38
                               AND (score_type <> 0 OR score > 0)),
    is_clean INTEGER NOT NULL CHECK (is_clean IN (0, 1)),
    -- The SubmitScore request that set the row (the wire's scoreId).
    score_id BLOB NOT NULL CHECK (length(score_id) = 16),
    -- The submitted ScoreboardScoreData (a few hundred bytes; no names or XUIDs; at most 4 KiB).
    data TEXT NOT NULL CHECK (json_valid(data) AND json_type(data) = 'object' AND length(data) <= 4096),
    submitted_at INTEGER NOT NULL,
    PRIMARY KEY (xuid, score_type, scoreboard_type, game_scoreboard_id, track_id, car_id,
                 car_class_id, car_drive_type_id)
) STRICT;
"#;

/// The per-player tables and their XUID column.
pub const PLAYER_TABLES: &[(&str, &str)] = &[("fm5_score", "xuid")];

fn purge(conn: &Connection, xuid: i64) -> rusqlite::Result<u64> {
    super::delete_by(conn, xuid, PLAYER_TABLES)
}

/// A stored best: its score and whether it was clean.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Best {
    /// The score.
    pub score: f32,
    /// `isClean`.
    pub is_clean: bool,
}
