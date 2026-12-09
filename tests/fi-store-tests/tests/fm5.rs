//! The fm5 area of `game.sqlite` (OD-254 M2 S7): the table's CHECKs and the purge of the rows
//! kept from before FM5's leaderboards were dropped (owner, 2026-12-04), on one file shared by
//! several synthetic careers.

use fi_store::{Db, Error, Store};
use rusqlite::params;

const A: i64 = 2_535_200_000_000_101;
const B: i64 = 2_535_200_000_000_202;

/// The tests' error: a store failure (its path-free cause, shown when a test fails).
#[derive(Debug)]
#[allow(dead_code)]
struct E(String);

impl From<Error> for E {
    fn from(e: Error) -> Self {
        E(e.cause())
    }
}

impl From<rusqlite::Error> for E {
    fn from(e: rusqlite::Error) -> Self {
        E(Error::Sqlite(e).cause())
    }
}

fn store() -> (tempfile::TempDir, Store) {
    let dir = tempfile::tempdir().unwrap();
    let s = Store::open(&dir.path().join("game.sqlite")).unwrap();
    (dir, s)
}

/// Inserts one stored best of `xuid` (`score_type` 0 a time, 1 a drift score) on track `track`.
fn insert(s: &Store, xuid: i64, score_type: i64, track: i64, score: f64) {
    s.write_blocking(move |db: &mut Db| -> Result<usize, E> {
        Ok(db.conn().execute(
            "INSERT INTO fm5_score (xuid, score_type, scoreboard_type, game_scoreboard_id,
                 track_id, car_id, car_class_id, car_drive_type_id, score, is_clean, score_id,
                 data, submitted_at)
             VALUES (?1, ?2, 3, -1, ?3, 1426, 1, 2, ?4, 1, randomblob(16), '{}', 0)",
            params![xuid, score_type, track, score],
        )?)
    })
    .unwrap();
}

/// The rows `xuid` keeps.
fn rows(s: &Store, xuid: i64) -> i64 {
    s.read_blocking(move |db: &mut Db| -> Result<i64, E> {
        Ok(db.conn().query_row(
            "SELECT count(*) FROM fm5_score WHERE xuid = ?1",
            params![xuid],
            |r| r.get(0),
        )?)
    })
    .unwrap()
}

#[test]
fn the_table_refuses_what_the_game_never_sends() {
    let (_d, s) = store();
    let insert = |sql_score_type: i64, score: f64, data: &'static str, id_len: usize| {
        s.write_blocking(move |db: &mut Db| -> Result<usize, E> {
            Ok(db.conn().execute(
                "INSERT INTO fm5_score (xuid, score_type, scoreboard_type, game_scoreboard_id,
                     track_id, car_id, car_class_id, car_drive_type_id, score, is_clean, score_id,
                     data, submitted_at)
                 VALUES (?1, ?2, 3, -1, 222, 1426, 1, 2, ?3, 0, zeroblob(?5), ?4, 0)",
                params![A, sql_score_type, score, data, id_len as i64],
            )?)
        })
    };
    assert!(insert(0, 41.0, "{}", 16).is_ok());
    assert!(insert(2, 41.0, "{}", 16).is_err(), "an unknown type");
    assert!(insert(1, -1.0, "{}", 16).is_err(), "a negative score");
    assert!(insert(1, 1e39, "{}", 16).is_err(), "beyond f32");
    assert!(insert(1, 5.0, "[]", 16).is_err(), "data not an object");
    assert!(insert(1, 5.0, "{}", 8).is_err(), "a short score id");
    // A time of 0 (other key: the drift row of the same key is free).
    assert!(
        s.write_blocking(|db: &mut Db| -> Result<usize, E> {
            Ok(db.conn().execute(
                "INSERT INTO fm5_score (xuid, score_type, scoreboard_type, game_scoreboard_id,
                     track_id, car_id, car_class_id, car_drive_type_id, score, is_clean, score_id,
                     data, submitted_at)
                 VALUES (?1, 0, 3, -1, 223, 1426, 1, 2, 0.0, 0, zeroblob(16), '{}', 0)",
                params![A],
            )?)
        })
        .is_err(),
        "a zero time"
    );
}

#[test]
fn a_purge_takes_one_careers_scores() {
    let (_d, s) = store();
    insert(&s, A, 0, 222, 40.0);
    insert(&s, A, 1, 222, 900.0);
    insert(&s, B, 0, 222, 41.0);
    let n = s.purge_players_blocking(&[A as u64]).unwrap();
    assert_eq!(n, 2);
    assert_eq!(rows(&s, A), 0);
    assert_eq!(rows(&s, B), 1);
    assert_eq!(
        s.purge_players_blocking(&[A as u64]).unwrap(),
        0,
        "idempotent"
    );
}
