//! `game.sqlite` (OD-254 M1, M2 S1): created 0600 with game v1's header and fingerprint, reopened
//! as is, a newer schema, a foreign file or an earlier pre-release v1 refused before anything
//! writes, rows of two players never colliding, facts written once, and a player's purge (every
//! area) leaving the other player's rows.

use fi_store::{Db, Error, OpenError, Store, area, schema};
use rusqlite::{Connection, params};

const A: i64 = 2_535_200_000_000_101;
const B: i64 = 2_535_200_000_000_202;

/// The tests' error: a store failure or a refusal of the job itself.
#[derive(Debug)]
enum E {
    Store(String),
    Refused,
}

impl From<Error> for E {
    fn from(e: Error) -> Self {
        E::Store(e.cause())
    }
}

impl From<rusqlite::Error> for E {
    fn from(e: rusqlite::Error) -> Self {
        E::Store(Error::Sqlite(e).cause())
    }
}

fn header(path: &std::path::Path) -> (i32, u32) {
    let c = Connection::open(path).unwrap();
    let app = c
        .pragma_query_value(None, "application_id", |r| r.get(0))
        .unwrap();
    let v = c
        .pragma_query_value(None, "user_version", |r| r.get(0))
        .unwrap();
    (app, v)
}

fn store() -> (tempfile::TempDir, Store) {
    let dir = tempfile::tempdir().unwrap();
    let s = Store::open(&dir.path().join("game.sqlite")).unwrap();
    (dir, s)
}

fn exec(s: &Store, sql: &'static str, x: i64) {
    s.write_blocking(move |db: &mut Db| -> Result<(), E> {
        db.conn().execute(sql, params![x])?;
        Ok(())
    })
    .unwrap();
}

fn count(s: &Store, sql: &str) -> i64 {
    let sql = sql.to_owned();
    s.read_blocking(move |db: &mut Db| -> Result<i64, E> {
        Ok(db.conn().query_row(&sql, [], |r| r.get(0))?)
    })
    .unwrap()
}

#[test]
fn a_new_file_is_game_v1_and_private() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("game.sqlite");
    drop(Store::open(&path).unwrap());
    assert_eq!(header(&path), (schema::APPLICATION_ID, 1));
    assert_eq!(schema::GAME_SCHEMA, 1);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }
    let c = Connection::open(&path).unwrap();
    let fp: String = c
        .query_row(
            "SELECT value FROM store_meta WHERE key = ?1",
            params![schema::V1_FINGERPRINT_KEY],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(fp, schema::v1_fingerprint());
    drop(c);
    // Reopened as it is: WAL, foreign keys on the writer, the readers read only.
    let s = Store::open(&path).unwrap();
    let (mode, fk, sync) = s
        .write_blocking(|db: &mut Db| -> Result<(String, i64, i64), E> {
            let c = db.conn();
            Ok((
                c.pragma_query_value(None, "journal_mode", |r| r.get(0))?,
                c.pragma_query_value(None, "foreign_keys", |r| r.get(0))?,
                c.pragma_query_value(None, "synchronous", |r| r.get(0))?,
            ))
        })
        .unwrap();
    assert_eq!((mode.as_str(), fk, sync), ("wal", 1, 1));
    assert!(
        s.read_blocking(|db: &mut Db| -> Result<bool, E> {
            Ok(!db.is_writer()
                && db
                    .conn()
                    .pragma_query_value(None, "query_only", |r| r.get::<_, i64>(0))?
                    == 1)
        })
        .unwrap()
    );
}

#[test]
fn every_area_is_in_v1_and_owns_its_tables() {
    let (_d, s) = store();
    let names: Vec<&str> = area::AREAS.iter().map(|a| a.name).collect();
    assert_eq!(
        names,
        [
            "core",
            "profile",
            "boards",
            "ghosts",
            "liveries",
            "storefront",
            "clubs",
            "inbox",
            "drivatars",
            "fm5"
        ]
    );
    // Every table of game v1 comes from exactly one area's file (or is the store's own).
    let tables: Vec<String> = s
        .read_blocking(|db: &mut Db| -> Result<Vec<String>, E> {
            let mut st = db
                .conn()
                .prepare("SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name")?;
            Ok(st
                .query_map([], |r| r.get(0))?
                .collect::<Result<Vec<String>, _>>()?)
        })
        .unwrap();
    for t in &tables {
        let owners = area::AREAS
            .iter()
            .filter(|a| a.v1.contains(&format!("CREATE TABLE {t} (")))
            .count();
        assert_eq!(
            owners,
            usize::from(t != "store_meta"),
            "{t} must be created by one area"
        );
    }
    // 34 in S1, plus S5's game_club_limit and game_inbox, and the review's game_retired.
    assert_eq!(tables.len(), 37, "{tables:?}");
}

#[test]
fn an_empty_file_made_by_the_caller_is_initialised_in_place() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("game.sqlite");
    std::fs::write(&path, b"").unwrap();
    drop(Store::open(&path).unwrap());
    assert_eq!(header(&path), (schema::APPLICATION_ID, 1));
}

#[test]
fn a_newer_schema_and_a_foreign_file_are_refused() {
    let dir = tempfile::tempdir().unwrap();
    let newer = dir.path().join("newer.sqlite");
    drop(Store::open(&newer).unwrap());
    Connection::open(&newer)
        .unwrap()
        .pragma_update(None, "user_version", 2)
        .unwrap();
    match Store::open(&newer) {
        Err(OpenError::NewerSchema { found: 2 }) => {}
        other => panic!("{:?}", other.err()),
    }
    let e = Store::open(&newer).err().unwrap();
    assert!(e.to_string().contains("schema 2"), "{e}");

    let other = dir.path().join("other.sqlite");
    Connection::open(&other)
        .unwrap()
        .execute_batch("CREATE TABLE t (x INTEGER)")
        .unwrap();
    assert!(matches!(Store::open(&other), Err(OpenError::NotGameStore)));
    let app = dir.path().join("app.sqlite");
    let c = Connection::open(&app).unwrap();
    c.pragma_update(None, "application_id", 0x1234).unwrap();
    c.execute_batch("CREATE TABLE t (x INTEGER)").unwrap();
    drop(c);
    assert!(matches!(Store::open(&app), Err(OpenError::NotGameStore)));
    let junk = dir.path().join("junk.sqlite");
    std::fs::write(&junk, vec![0x5a; 4096]).unwrap();
    assert!(matches!(Store::open(&junk), Err(OpenError::NotGameStore)));
}

#[test]
fn an_earlier_pre_release_v1_is_refused_untouched() {
    let dir = tempfile::tempdir().unwrap();
    // A file as an earlier v1 build made it: changed fingerprint.
    let changed = dir.path().join("changed.sqlite");
    drop(Store::open(&changed).unwrap());
    Connection::open(&changed)
        .unwrap()
        .execute("UPDATE store_meta SET value = '0000000000000000'", [])
        .unwrap();
    let e = Store::open(&changed).err().unwrap();
    assert!(matches!(e, OpenError::PreReleaseSchema), "{e:?}");
    assert_eq!(e.reason(), "pre_release_schema");
    assert!(e.to_string().contains("registry.sqlite is kept"), "{e}");
    // An M1 file: game v1's header, no store_meta. Refused, nothing written.
    let m1 = dir.path().join("m1.sqlite");
    let c = Connection::open(&m1).unwrap();
    c.pragma_update(None, "application_id", schema::APPLICATION_ID)
        .unwrap();
    c.execute_batch("CREATE TABLE fact (id BLOB PRIMARY KEY, at INTEGER NOT NULL)")
        .unwrap();
    c.pragma_update(None, "user_version", 1).unwrap();
    drop(c);
    let before = std::fs::read(&m1).unwrap();
    assert!(matches!(Store::open(&m1), Err(OpenError::PreReleaseSchema)));
    assert_eq!(std::fs::read(&m1).unwrap(), before);
    assert!(!dir.path().join("m1.sqlite-wal").exists());
}

#[test]
fn two_players_rows_never_collide() {
    let (_d, s) = store();
    let r = s.write_blocking(|db: &mut Db| -> Result<(), E> {
        let c = db.conn();
        for (x, level) in [(A, 10), (B, 20)] {
            c.execute(
                "INSERT INTO game_logon (xuid, career_level, updated_at) VALUES (?1, ?2, 0)",
                params![x, level],
            )?;
            c.execute(
                "INSERT INTO game_profile (xuid, data, updated_at) VALUES (?1, '{}', 0)",
                params![x],
            )?;
            c.execute(
                "INSERT INTO game_profile_table (xuid, name, data, updated_at)
                 VALUES (?1, 'Cars', '{}', 0)",
                params![x],
            )?;
            c.execute(
                "INSERT INTO game_livery_draft (xuid, name, car_id, number_of_layers, blob_sha256,
                     updated_at) VALUES (?1, 'paint', 461, 3, zeroblob(32), 0)",
                params![x],
            )?;
            c.execute(
                "INSERT INTO game_score (xuid, scoreboard_type, score_type, game_scoreboard_id,
                     track_id, score, score_id, car_id, car_class_id, car_pi, is_clean, used_stm,
                     used_tcs, used_abs, used_auto_brake, used_auto_shifting, used_clutch, data,
                     submitted_at)
                 VALUES (?1, 1, 1, -1, 574, 80.0, ?2, 461, 4, 0.7, 1, 0, 0, 0, 0, 0, 0, '{}', 0)",
                params![x, [x.to_be_bytes(), x.to_be_bytes()].concat()],
            )?;
            c.execute(
                "INSERT INTO game_transaction (xuid, slot, transaction_id, method, reply, created_at)
                 VALUES (?1, 0, X'01', 'm', X'00', 0)",
                params![x],
            )?;
        }
        Ok(())
    });
    r.unwrap();
    let levels: Vec<(i64, i64)> = s
        .read_blocking(|db: &mut Db| -> Result<Vec<(i64, i64)>, E> {
            let mut st = db
                .conn()
                .prepare("SELECT xuid, career_level FROM game_logon ORDER BY xuid")?;
            Ok(st
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<Result<_, _>>()?)
        })
        .unwrap();
    assert_eq!(levels, [(A, 10), (B, 20)]);
    // The same key twice for one player is refused (and rolled back).
    let again = s.write_blocking(|db: &mut Db| -> Result<(), E> {
        db.conn().execute(
            "INSERT INTO game_logon (xuid, updated_at) VALUES (?1, 0)",
            params![A],
        )?;
        Ok(())
    });
    assert!(matches!(again, Err(E::Store(_))));
    assert_eq!(count(&s, "SELECT count(*) FROM game_logon"), 2);
}

#[test]
fn facts_are_written_once_and_expire() {
    let (_d, s) = store();
    let r = s.write_blocking(|db: &mut Db| -> Result<(bool, bool, bool, u64, bool), E> {
        Ok((
            db.record_fact(&[1; 16], 10)?,
            db.record_fact(&[1; 16], 11)?,
            db.record_fact(&[2; 16], 20)?,
            db.expire_facts(15)?,
            db.record_fact(&[1; 16], 30)?,
        ))
    });
    assert_eq!(r.unwrap(), (true, false, true, 1, true));
}

#[test]
fn names_and_a_purge_touch_one_player_only() {
    let (_d, s) = store();
    s.write_blocking(|db: &mut Db| -> Result<(), E> {
        db.upsert_player(A as u64, "Alpha Tester", 1)?;
        db.upsert_player(B as u64, "Beta Tester", 1)?;
        db.upsert_player(A as u64, "ALPHA Tester", 2)?;
        let c = db.conn();
        for x in [A, B] {
            c.execute(
                "INSERT INTO game_logon (xuid, updated_at) VALUES (?1, 0)",
                params![x],
            )?;
            c.execute(
                "INSERT INTO game_livery (id, xuid, name, car_id, number_of_layers, blob_sha256,
                     created_at) VALUES (?1, ?2, 'p', 461, 1, zeroblob(32), 0)",
                params![x % 1000, x],
            )?;
            c.execute(
                "INSERT INTO storefront_file (id, xuid, kind, livery_id, file_type, car_id, title,
                     description, keyword_one, keyword_two, created_at, preview_token)
                 VALUES (?1, ?2, 'livery', ?1, 1, 461, 't', 'd', 0, 0, 0, ?3)",
                params![x % 1000, x, x.to_be_bytes().to_vec()],
            )?;
        }
        // B marks and follows A's file and A; A marks B's.
        c.execute_batch(&format!(
            "INSERT INTO storefront_mark (xuid, file_id, kind, created_at) VALUES ({B}, {a}, 'like', 0);
             INSERT INTO storefront_mark (xuid, file_id, kind, created_at) VALUES ({A}, {b}, 'like', 0);
             INSERT INTO storefront_follow (xuid, creator_xuid, created_at) VALUES ({B}, {A}, 0);
             INSERT INTO game_club (id, tag, name, privacy, created_at) VALUES (1, 'TAG', 'n', 0, 0);
             INSERT INTO game_club_member (xuid, club_id, role, joined_at) VALUES ({A}, 1, 1, 0);
             INSERT INTO game_club_member (xuid, club_id, role, joined_at) VALUES ({B}, 1, 3, 5);
             INSERT INTO game_club (id, tag, name, privacy, created_at) VALUES (2, 'TWO', 'm', 0, 0);
             INSERT INTO game_club_invite (club_id, xuid, sender_xuid, created_at) VALUES (2, {B}, {A}, 0);",
            a = A % 1000,
            b = B % 1000
        ))?;
        Ok(())
    })
    .unwrap();
    let name = |s: &Store, x: i64| {
        s.read_blocking(move |db: &mut Db| -> Result<Option<String>, E> {
            Ok(db.player_name(x as u64)?)
        })
        .unwrap()
    };
    assert_eq!(name(&s, A).as_deref(), Some("ALPHA Tester"));
    assert!(s.purge_players_blocking(&[A as u64]).unwrap() > 0);
    assert_eq!(
        s.purge_players_blocking(&[A as u64]).unwrap(),
        0,
        "idempotent"
    );
    assert_eq!(name(&s, A), None);
    assert!(name(&s, B).is_some());
    assert_eq!(count(&s, "SELECT count(*) FROM game_logon"), 1);
    assert_eq!(count(&s, "SELECT count(*) FROM game_livery"), 1);
    assert_eq!(count(&s, "SELECT count(*) FROM storefront_file"), 1);
    // B's mark on A's file and B's follow of A went with A; nothing of A's is left.
    assert_eq!(count(&s, "SELECT count(*) FROM storefront_mark"), 0);
    assert_eq!(count(&s, "SELECT count(*) FROM storefront_follow"), 0);
    assert_eq!(count(&s, "SELECT count(*) FROM game_club_invite"), 0);
    assert_eq!(
        count(
            &s,
            &format!("SELECT role FROM game_club_member WHERE xuid = {B}")
        ),
        1,
        "the club passes to B"
    );
    s.purge_players_blocking(&[B as u64]).unwrap();
    assert_eq!(
        count(&s, "SELECT count(*) FROM game_club WHERE id = 1"),
        0,
        "an empty club goes"
    );
    s.checkpoint_blocking().unwrap();
}

#[test]
fn a_shared_ghost_recording_goes_with_its_last_ghost() {
    let (_d, s) = store();
    s.write_blocking(|db: &mut Db| -> Result<(), E> {
        let c = db.conn();
        c.execute(
            "INSERT INTO ghost_blob (sha256, size, data, validator_version, created_at)
             VALUES (?1, 1, X'00', 5, 0)",
            params![vec![7u8; 32]],
        )?;
        for (x, file) in [(A, 1), (B, 2)] {
            c.execute(
                "INSERT INTO game_ghost (xuid, scoreboard_type, score_type, game_scoreboard_id,
                     track_id, file_id, score_id, score, car_id, blob_sha256, size, event_id,
                     recorded_at)
                 VALUES (?1, 1, 1, -1, 574, ?2, ?3, 80.0, 461, ?4, 1, X'01', 0)",
                params![
                    x,
                    file,
                    [x.to_be_bytes(), x.to_be_bytes()].concat(),
                    vec![7u8; 32]
                ],
            )?;
        }
        Ok(())
    })
    .unwrap();
    assert_eq!(s.purge_players_blocking(&[A as u64]).unwrap(), 1);
    assert_eq!(
        count(&s, "SELECT count(*) FROM ghost_blob"),
        1,
        "B still uses it"
    );
    assert_eq!(s.purge_players_blocking(&[B as u64]).unwrap(), 1);
    assert_eq!(count(&s, "SELECT count(*) FROM ghost_blob"), 0);
}

// ---- the writer thread and the read pool (DESIGN.md §7.4) -----------------------------------

#[test]
fn a_write_commits_on_ok_and_rolls_back_on_err_or_panic() {
    let (_d, s) = store();
    exec(
        &s,
        "INSERT INTO game_player (xuid, gamertag, updated_at) VALUES (?1, 'Kept', 0)",
        A,
    );
    let refused = s.write_blocking(|db: &mut Db| -> Result<(), E> {
        db.conn().execute(
            "INSERT INTO game_player (xuid, gamertag, updated_at) VALUES (?1, 'Gone', 0)",
            params![B],
        )?;
        Err(E::Refused)
    });
    assert!(matches!(refused, Err(E::Refused)));
    assert_eq!(count(&s, "SELECT count(*) FROM game_player"), 1);
    // A panicking job rolls back, answers Gone, and the writer keeps serving.
    let panicked = s.write_blocking(|db: &mut Db| -> Result<(), E> {
        db.conn()
            .execute(
                "INSERT INTO game_player (xuid, gamertag, updated_at) VALUES (?1, 'Gone', 0)",
                params![B],
            )
            .unwrap();
        panic!("a synthetic failure");
    });
    assert!(matches!(panicked, Err(E::Store(ref c)) if c == "store:gone"));
    assert_eq!(count(&s, "SELECT count(*) FROM game_player"), 1);
    exec(
        &s,
        "INSERT INTO game_player (xuid, gamertag, updated_at) VALUES (?1, 'Later', 0)",
        B,
    );
    assert_eq!(count(&s, "SELECT count(*) FROM game_player"), 2);
    // A savepoint inside a job rolls back alone.
    let n = s
        .write_blocking(|db: &mut Db| -> Result<i64, E> {
            {
                let sp = db.savepoint()?;
                sp.execute("DELETE FROM game_player", [])?;
                // Dropped without commit.
            }
            Ok(db
                .conn()
                .query_row("SELECT count(*) FROM game_player", [], |r| r.get(0))?)
        })
        .unwrap();
    assert_eq!(n, 2);
}

#[test]
fn a_read_job_cannot_write() {
    let (_d, s) = store();
    let r = s.read_blocking(|db: &mut Db| -> Result<(), E> {
        db.conn().execute(
            "INSERT INTO game_player (xuid, gamertag, updated_at) VALUES (1, 'x', 0)",
            [],
        )?;
        Ok(())
    });
    assert!(matches!(r, Err(E::Store(_))), "{r:?}");
    assert_eq!(count(&s, "SELECT count(*) FROM game_player"), 0);
}

#[test]
fn a_long_read_keeps_its_snapshot_and_never_blocks_a_write() {
    let (_d, s) = store();
    let (started_tx, started_rx) = std::sync::mpsc::channel::<()>();
    let (go_tx, go_rx) = std::sync::mpsc::channel::<()>();
    let reader = {
        let s = s.clone();
        std::thread::spawn(move || {
            s.read_blocking(move |db: &mut Db| -> Result<(i64, i64), E> {
                let c = db.conn();
                let before: i64 =
                    c.query_row("SELECT count(*) FROM game_player", [], |r| r.get(0))?;
                started_tx.send(()).unwrap();
                // Hold the snapshot until the write below has committed.
                go_rx.recv().unwrap();
                let after: i64 =
                    c.query_row("SELECT count(*) FROM game_player", [], |r| r.get(0))?;
                Ok((before, after))
            })
            .unwrap()
        })
    };
    started_rx.recv().unwrap();
    let t = std::time::Instant::now();
    exec(
        &s,
        "INSERT INTO game_player (xuid, gamertag, updated_at) VALUES (?1, 'New', 0)",
        A,
    );
    assert!(
        t.elapsed() < std::time::Duration::from_secs(1),
        "the write waited"
    );
    // A fresh read sees the write at once; the open one still sees its snapshot.
    assert_eq!(count(&s, "SELECT count(*) FROM game_player"), 1);
    go_tx.send(()).unwrap();
    assert_eq!(reader.join().unwrap(), (0, 0));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_reads_during_writes_never_see_busy() {
    let (_d, s) = store();
    const WRITERS: i64 = 8;
    const WRITES: i64 = 150;
    const READERS: usize = 8;
    let mut tasks = Vec::new();
    for w in 0..WRITERS {
        let s = s.clone();
        tasks.push(tokio::spawn(async move {
            for i in 0..WRITES {
                let x = A + w;
                s.write(move |db: &mut Db| -> Result<(), E> {
                    let c = db.conn();
                    c.execute(
                        "INSERT INTO game_xp (event_id, xuid, xp, at) VALUES (?1, ?2, 1.0, ?3)",
                        params![[(w * WRITES + i).to_be_bytes(), [0; 8]].concat(), x, i],
                    )?;
                    c.execute(
                        "INSERT INTO game_logon (xuid, career_level, updated_at) VALUES (?1, 1, ?2)
                         ON CONFLICT (xuid) DO UPDATE SET career_level = career_level + 1",
                        params![x, i],
                    )?;
                    Ok(())
                })
                .await
                .unwrap();
            }
        }));
    }
    let mut reads = Vec::new();
    for _ in 0..READERS {
        let s = s.clone();
        reads.push(tokio::spawn(async move {
            let mut last = 0i64;
            for _ in 0..200 {
                // One snapshot: the XP rows and the levels always agree.
                let (rows, levels) = s
                    .read(|db: &mut Db| -> Result<(i64, i64), E> {
                        let c = db.conn();
                        Ok((
                            c.query_row("SELECT count(*) FROM game_xp", [], |r| r.get(0))?,
                            c.query_row(
                                "SELECT coalesce(sum(career_level), 0) FROM game_logon",
                                [],
                                |r| r.get(0),
                            )?,
                        ))
                    })
                    .await
                    .unwrap();
                assert_eq!(rows, levels, "one snapshot per read job");
                assert!(rows >= last, "a later read never sees fewer rows");
                last = rows;
            }
        }));
    }
    for t in tasks.into_iter().chain(reads) {
        t.await.unwrap();
    }
    assert_eq!(count(&s, "SELECT count(*) FROM game_xp"), WRITERS * WRITES);
}

#[test]
fn a_second_writer_on_the_same_file_waits_its_turn() {
    // The owner's CLI (`admin reset`) opens game.sqlite while the server runs: the two writers
    // take turns through SQLite's lock (busy timeout), neither sees SQLITE_BUSY.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("game.sqlite");
    let server = Store::open(&path).unwrap();
    let cli = Store::open(&path).unwrap();
    let hold = {
        let p = path.clone();
        std::thread::spawn(move || {
            let mut c = Connection::open(&p).unwrap();
            let tx = c
                .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
                .unwrap();
            tx.execute(
                "INSERT INTO game_player (xuid, gamertag, updated_at) VALUES (9, 'Lock', 0)",
                [],
            )
            .unwrap();
            std::thread::sleep(std::time::Duration::from_millis(300));
            tx.commit().unwrap();
        })
    };
    std::thread::sleep(std::time::Duration::from_millis(50));
    let mut joins = Vec::new();
    for (k, st) in [server.clone(), cli.clone()].into_iter().enumerate() {
        joins.push(std::thread::spawn(move || {
            for i in 0..50i64 {
                let x = 1_000 * (k as i64 + 1) + i;
                st.write_blocking(move |db: &mut Db| -> Result<(), E> {
                    db.upsert_player(x as u64, "Turn", i)?;
                    Ok(())
                })
                .unwrap();
            }
        }));
    }
    for j in joins {
        j.join().unwrap();
    }
    hold.join().unwrap();
    assert_eq!(count(&server, "SELECT count(*) FROM game_player"), 101);
    assert_eq!(cli.purge_players_blocking(&[9]).unwrap(), 1);
    assert_eq!(count(&server, "SELECT count(*) FROM game_player"), 100);
}

// ---- review fixes (OD-254 M2 review, docs/server/od254/m2/REVIEW.md) --------------------------

/// The value a column of STRICT type `ty` gets in [`every_xuid_column_is_purged`]'s rows.
fn filler(ty: &str, col: &str, xuid: i64) -> rusqlite::types::Value {
    use rusqlite::types::Value;
    if col == "xuid" || col.ends_with("_xuid") {
        return Value::Integer(xuid);
    }
    match ty.to_ascii_uppercase().as_str() {
        "INTEGER" | "INT" => Value::Integer(1),
        "REAL" => Value::Real(1.0),
        "TEXT" => Value::Text("{}".to_owned()),
        "BLOB" => Value::Blob(vec![1; 32]),
        _ => Value::Integer(1),
    }
}

/// Finding 11: every column naming a player (`xuid`, `*_xuid`) of every table of game v1 is
/// emptied by a purge of that player. One row per table is written straight into the file (CHECK
/// and foreign key rules off, so any table takes a row whatever its shape), with the player's XUID
/// in every such column; after `purge_player` no row names it, except the purge's own record
/// (`area::core::KEPT_XUID_COLUMNS`). A new per-player table its area does not purge fails here.
#[test]
fn every_xuid_column_is_purged() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("game.sqlite");
    let s = Store::open(&path).unwrap();
    let c = Connection::open(&path).unwrap();
    c.execute_batch("PRAGMA foreign_keys = OFF; PRAGMA ignore_check_constraints = ON;")
        .unwrap();
    let tables: Vec<String> = {
        let mut st = c
            .prepare(
                "SELECT name FROM sqlite_master WHERE type = 'table'
                  AND name NOT LIKE 'sqlite_%' ORDER BY name",
            )
            .unwrap();
        st.query_map([], |r| r.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    };
    let mut columns: Vec<(String, String)> = Vec::new();
    for t in &tables {
        let cols: Vec<(String, String)> = {
            let mut st = c.prepare(&format!("PRAGMA table_info({t})")).unwrap();
            st.query_map([], |r| Ok((r.get::<_, String>(1)?, r.get::<_, String>(2)?)))
                .unwrap()
                .collect::<Result<_, _>>()
                .unwrap()
        };
        let named: Vec<&(String, String)> = cols
            .iter()
            .filter(|(n, _)| n == "xuid" || n.ends_with("_xuid"))
            .collect();
        if named.is_empty() {
            continue;
        }
        for (n, _) in &named {
            columns.push((t.clone(), n.clone()));
        }
        let list: Vec<&str> = cols.iter().map(|(n, _)| n.as_str()).collect();
        let marks: Vec<String> = (1..=cols.len()).map(|i| format!("?{i}")).collect();
        let values: Vec<rusqlite::types::Value> =
            cols.iter().map(|(n, ty)| filler(ty, n, A)).collect();
        c.execute(
            &format!(
                "INSERT INTO {t} ({}) VALUES ({})",
                list.join(", "),
                marks.join(", ")
            ),
            rusqlite::params_from_iter(values),
        )
        .unwrap_or_else(|e| panic!("a row of {t}: {e}"));
    }
    drop(c);
    assert!(columns.len() >= 20, "{columns:?}");
    s.purge_players_blocking(&[A as u64]).unwrap();
    let kept = area::core::KEPT_XUID_COLUMNS;
    let c = Connection::open(&path).unwrap();
    for (t, col) in &columns {
        let left: i64 = c
            .query_row(
                &format!("SELECT count(*) FROM {t} WHERE {col} = ?1"),
                params![A],
                |r| r.get(0),
            )
            .unwrap();
        let keep = kept.iter().any(|(kt, kc)| kt == t && kc == col);
        assert_eq!(
            left,
            i64::from(keep),
            "{t}.{col}: a purge must delete every row naming the player"
        );
    }
}

/// Finding 10: a purged XUID is kept in `game_retired`, so the game plane can refuse a write of
/// that player queued behind the purge; another player is not retired.
#[test]
fn a_purge_retires_the_xuid() {
    let (_d, s) = store();
    exec(
        &s,
        "INSERT INTO game_player (xuid, gamertag, updated_at) VALUES (?1, 'A', 0)",
        A,
    );
    let retired = |s: &Store, x: i64| {
        s.read_blocking(move |db: &mut Db| -> Result<bool, E> { Ok(db.is_retired(x as u64)?) })
            .unwrap()
    };
    assert!(!retired(&s, A));
    s.purge_players_blocking(&[A as u64]).unwrap();
    assert!(retired(&s, A));
    assert!(!retired(&s, B));
    assert_eq!(
        s.purge_players_blocking(&[A as u64]).unwrap(),
        0,
        "idempotent"
    );
}

/// Finding 4: the periodic checkpoint (PASSIVE, on a connection of its own) never makes the
/// writer wait, even with a reader on an old snapshot; the stop's TRUNCATE empties the WAL once
/// nothing reads.
#[test]
fn a_checkpoint_never_makes_the_writer_wait() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("game.sqlite");
    let s = Store::open(&path).unwrap();
    exec(
        &s,
        "INSERT INTO game_player (xuid, gamertag, updated_at) VALUES (?1, 'A', 0)",
        A,
    );
    let (started_tx, started_rx) = std::sync::mpsc::channel::<()>();
    let reader = {
        let s = s.clone();
        std::thread::spawn(move || {
            s.read_blocking(move |db: &mut Db| -> Result<i64, E> {
                let n: i64 = db
                    .conn()
                    .query_row("SELECT count(*) FROM game_player", [], |r| r.get(0))?;
                started_tx.send(()).unwrap();
                // An old snapshot held while the checkpoint runs.
                std::thread::sleep(std::time::Duration::from_millis(1500));
                Ok(n)
            })
            .unwrap()
        })
    };
    started_rx.recv().unwrap();
    // Frames past the reader's snapshot.
    exec(
        &s,
        "INSERT INTO game_player (xuid, gamertag, updated_at) VALUES (?1, 'B', 0)",
        B,
    );
    let checkpoint = {
        let s = s.clone();
        std::thread::spawn(move || s.checkpoint_blocking().unwrap())
    };
    std::thread::sleep(std::time::Duration::from_millis(50));
    let t = std::time::Instant::now();
    exec(
        &s,
        "UPDATE game_player SET updated_at = 1 WHERE xuid = ?1",
        A,
    );
    assert!(
        t.elapsed() < std::time::Duration::from_millis(500),
        "the write waited {:?} behind the checkpoint",
        t.elapsed()
    );
    let t = std::time::Instant::now();
    checkpoint.join().unwrap();
    assert!(
        t.elapsed() < std::time::Duration::from_millis(500),
        "PASSIVE never waits"
    );
    assert_eq!(reader.join().unwrap(), 1);
    assert!(
        s.checkpoint_truncate_blocking().unwrap(),
        "nothing reads now"
    );
    let wal = std::fs::metadata(dir.path().join("game.sqlite-wal")).map_or(0, |m| m.len());
    assert_eq!(wal, 0, "the stop's checkpoint empties the WAL");
    assert_eq!(count(&s, "SELECT count(*) FROM game_player"), 2);
}
