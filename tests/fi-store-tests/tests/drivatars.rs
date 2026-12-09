//! The drivatars area of `game.sqlite` (OD-254 M2 S6; `fi_store::area::drivatars`): production's
//! `fi-db-tests` `pg_drivatars.rs` re-pointed at SQLite. An upload replaces the player's drivatar
//! (the model CHECK refuses an empty or oversized one); only trained drivatars whose owner has an
//! XP total are candidates, with the owner's most-raced car of the asked ones or the game's pick;
//! the viewer, skipped, hidden (banned) and purged players are left out; friends first, then the most recently
//! trained, within the limit and the byte budget; the caller's own drivatar, XP and difficulty;
//! and the bounded window at 3,000 drivatars with full garages and models. Not ported: profile modes,
//! their baselines (OD-142) and account states (DESIGN.md §5.3; bans are the registry's, passed
//! in as `hidden`).
//! Synthetic XUIDs, names and opaque model bytes only.

use fi_store::area::drivatars::{
    self, Candidate, GAME_PICKS_CAR, MAX_MODEL_BYTES, Own, SCAN, Upload, Wanted,
};
use fi_store::{Db, Error, Store};
use rusqlite::params;
use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};

/// The tests' error: a store failure (its path-free cause).
#[derive(Debug, PartialEq)]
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

/// `SQLITE_CONSTRAINT_CHECK`.
const CHECK: &str = "sqlite:275";

/// The test clock: every write is a millisecond later than the previous one.
static NOW: AtomicI64 = AtomicI64::new(1_792_000_000_000);
static NEXT: AtomicU64 = AtomicU64::new(2_535_300_000_000_001);

fn tick() -> i64 {
    NOW.fetch_add(1, Ordering::Relaxed)
}

struct T {
    _dir: tempfile::TempDir,
    s: Store,
}

fn store() -> T {
    let dir = tempfile::tempdir().unwrap();
    let s = Store::open(&dir.path().join("game.sqlite")).unwrap();
    T { _dir: dir, s }
}

/// The stored model of `segments` segments: opaque bytes here (the game plane encodes it), sized
/// as the game's encoding (124 bytes plus 44 per segment) and marked with the count.
fn model(segments: usize) -> Vec<u8> {
    vec![u8::try_from(segments % 256).unwrap(); 124 + 44 * segments]
}

fn upload(trained: bool, segments: usize) -> Upload {
    Upload {
        model: model(segments),
        trained,
    }
}

impl T {
    fn exec(&self, sql: &'static str, p: Vec<rusqlite::types::Value>) {
        self.s
            .write_blocking(move |db: &mut Db| -> Result<(), E> {
                db.conn().execute(sql, rusqlite::params_from_iter(p))?;
                Ok(())
            })
            .unwrap();
    }

    /// A player the game plane served (named in `game_player`).
    fn player(&self) -> (i64, String) {
        let x = NEXT.fetch_add(1, Ordering::Relaxed);
        let name = format!("D{}", x % 100_000);
        let n = name.clone();
        self.s
            .write_blocking(move |db: &mut Db| db.upsert_player(x, &n, tick()))
            .unwrap();
        (i64::try_from(x).unwrap(), name)
    }

    /// Online profile sections merged over the stored ones, as UpdateAll stores them.
    fn profile(&self, x: i64, sections: &str) {
        self.exec(
            "INSERT INTO game_profile (xuid, data, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT (xuid) DO UPDATE SET data = json_patch(data, excluded.data)",
            vec![x.into(), sections.to_owned().into(), tick().into()],
        );
    }

    /// A synced career: `xp` (both places the game reports it) at difficulty `ai`.
    fn career(&self, x: i64, xp: u64, ai: u64) {
        self.profile(
            x,
            &format!(
                r#"{{"compareStats": [{{"wristbandLevel": {xp}, "carsInGarage": 3}}],
                    "playerRaceHistory": [{{"xp": {xp}, "level": 5}}],
                    "assists": [{{"aiDiff": {ai}, "metaDiff": 1}}]}}"#
            ),
        );
    }

    /// The game's career level from a Logon (OD-131).
    fn logon(&self, x: i64, level: i64) {
        self.exec(
            "INSERT INTO game_logon (xuid, career_level, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT (xuid) DO UPDATE SET career_level = excluded.career_level",
            vec![x.into(), level.into(), tick().into()],
        );
    }

    /// The garage table as it is stored, raw.
    fn garage_raw(&self, x: i64, rows: String) {
        self.exec(
            "INSERT INTO game_profile_table (xuid, name, data, updated_at)
             VALUES (?1, 'garageCars', ?2, ?3)
             ON CONFLICT (xuid, name) DO UPDATE SET data = excluded.data",
            vec![x.into(), rows.into(), tick().into()],
        );
    }

    /// The garage as UpdateAllTables stores it: `(carId, numRaces)` rows keyed by their `id`.
    fn garage(&self, x: i64, cars: &[(i64, i64)]) {
        let rows: Vec<String> = cars
            .iter()
            .enumerate()
            .map(|(i, (car, races))| {
                let id = i + 1;
                format!(r#""{id}": {{"id": {id}, "carId": {car}, "numRaces": {races}}}"#)
            })
            .collect();
        self.garage_raw(x, format!("{{{}}}", rows.join(", ")));
    }

    fn save(&self, x: i64, up: &Upload) -> Result<(), E> {
        let up = up.clone();
        let event = uuid_bytes(tick());
        self.s.write_blocking(move |db: &mut Db| -> Result<(), E> {
            drivatars::save(db.conn(), x, &up, &event, Some(&event), tick())?;
            Ok(())
        })
    }

    /// A complete drivatar owner: synced career, a garage, a trained drivatar.
    fn driver(&self, cars: &[(i64, i64)]) -> (i64, String) {
        let p = self.player();
        self.career(p.0, 50_000, 2);
        self.garage(p.0, cars);
        self.save(p.0, &upload(true, 2)).unwrap();
        p
    }

    fn stored(&self, x: i64) -> Option<(Vec<u8>, bool, i64)> {
        self.s
            .read_blocking(move |db: &mut Db| -> Result<_, E> {
                Ok(drivatars::drivatar(db.conn(), x)?)
            })
            .unwrap()
    }

    /// The candidates, read on a read-only connection (as the game plane does).
    fn candidates(&self, w: W) -> Vec<Candidate> {
        self.s
            .read_blocking(move |db: &mut Db| -> Result<_, E> {
                Ok(drivatars::candidates(
                    db.conn(),
                    &Wanted {
                        viewer: w.viewer,
                        friends: &w.friends,
                        cars: &w.cars,
                        skip: &w.skip,
                        hidden: &w.hidden,
                        limit: w.limit,
                        budget: w.budget,
                        overhead: 64,
                    },
                )?)
            })
            .unwrap()
    }

    fn own(&self, x: i64) -> Own {
        self.s
            .read_blocking(move |db: &mut Db| -> Result<_, E> { Ok(drivatars::own(db.conn(), x)?) })
            .unwrap()
    }
}

/// A made-up 16-byte id (a fact id) from `n`.
fn uuid_bytes(n: i64) -> [u8; 16] {
    let mut b = [0u8; 16];
    b[..8].copy_from_slice(&n.to_be_bytes());
    b[8] = 0x5a;
    b
}

/// A [`Wanted`] the test owns.
#[derive(Clone)]
struct W {
    viewer: i64,
    friends: Vec<i64>,
    cars: Vec<i64>,
    skip: Vec<i64>,
    hidden: Vec<i64>,
    limit: usize,
    budget: usize,
}

fn wanted(viewer: i64, cars: &[i64]) -> W {
    W {
        viewer,
        friends: Vec::new(),
        cars: cars.to_vec(),
        skip: Vec::new(),
        hidden: Vec::new(),
        limit: 64,
        budget: 1 << 20,
    }
}

fn owners(list: &[Candidate]) -> Vec<i64> {
    list.iter().map(|c| c.xuid).collect()
}

#[test]
fn an_upload_replaces_the_players_drivatar() {
    let t = store();
    let (p, _) = t.player();
    assert_eq!(t.stored(p), None);
    t.save(p, &upload(false, 0)).unwrap();
    assert_eq!(t.stored(p), Some((model(0), false, 1)));
    let second = upload(true, 200);
    t.save(p, &second).unwrap();
    assert_eq!(t.stored(p), Some((second.model.clone(), true, 2)));
    // An empty model, or one over the column's ceiling: the model CHECK.
    for bytes in [0, MAX_MODEL_BYTES + 1] {
        let bad = Upload {
            model: vec![1; bytes],
            trained: true,
        };
        assert_eq!(t.save(p, &bad), Err(E(CHECK.into())), "{bytes} bytes");
    }
    let (q, _) = t.player();
    t.save(
        q,
        &Upload {
            model: vec![1; MAX_MODEL_BYTES],
            trained: true,
        },
    )
    .unwrap();
    // Nothing of the refused uploads landed.
    assert_eq!(t.stored(p), Some((second.model, true, 2)));
    // A save on a read-only connection fails (the game plane runs it on the writer).
    let up = upload(true, 1);
    let e =
        t.s.read_blocking(move |db: &mut Db| -> Result<(), E> {
            drivatars::save(db.conn(), p, &up, &[3; 16], None, tick())?;
            Ok(())
        })
        .unwrap_err();
    let code: i64 = e.0.trim_start_matches("sqlite:").parse().unwrap();
    assert_eq!(code & 0xff, 8, "SQLITE_READONLY: {e:?}");
}

#[test]
fn only_trained_drivatars_with_a_derived_progression_are_candidates() {
    let t = store();
    let (viewer, _) = t.player();
    let cars = [289, 461, 1304];
    let (good, good_name) = t.driver(&[(461, 4)]);
    // Untrained: stored, never a candidate.
    let (untrained, _) = t.player();
    t.career(untrained, 50_000, 2);
    t.garage(untrained, &[(461, 4)]);
    t.save(untrained, &upload(false, 2)).unwrap();
    // Never synced: no online profile, no Logon.
    let (unsynced, _) = t.player();
    t.garage(unsynced, &[(461, 4)]);
    t.save(unsynced, &upload(true, 2)).unwrap();
    // Synced with zero XP (a new career).
    let (zero, _) = t.player();
    t.career(zero, 0, 2);
    t.garage(zero, &[(461, 4)]);
    t.save(zero, &upload(true, 2)).unwrap();
    // XP without a difficulty (the section never sent): the owner's difficulty is not needed.
    let (no_skill, _) = t.player();
    t.profile(
        no_skill,
        r#"{"compareStats": [{"wristbandLevel": 900}], "assists": []}"#,
    );
    t.garage(no_skill, &[(461, 4)]);
    t.save(no_skill, &upload(true, 2)).unwrap();
    // A player with no drivatar at all.
    let (none, _) = t.player();
    t.career(none, 50_000, 2);
    t.garage(none, &[(461, 4)]);
    // A drivatar whose owner the game plane never named (no game_player row): left out.
    let nameless = 2_535_399_999_999_001_i64;
    t.career(nameless, 50_000, 2);
    t.save(nameless, &upload(true, 2)).unwrap();

    let got = t.candidates(wanted(viewer, &cars));
    assert_eq!(owners(&got), [no_skill, good]);
    let c = &got[1];
    assert_eq!(
        (c.xuid, c.name.as_str(), c.friend, c.car_id),
        (good, good_name.as_str(), false, 461)
    );
    assert_eq!((c.wristband, got[0].wristband), (50_000, 900));
    assert_eq!(c.model, model(2));

    // The XP of the race history when compareStats has none; the XP is the latest sync's,
    // capped at u32::MAX.
    t.profile(
        zero,
        r#"{"compareStats": [{"wristbandLevel": 0}], "playerRaceHistory": [{"xp": 1234}]}"#,
    );
    t.profile(
        good,
        r#"{"compareStats": [{"wristbandLevel": 7000000000}]}"#,
    );
    let got = t.candidates(wanted(viewer, &cars));
    let by = |x: i64| got.iter().find(|c| c.xuid == x).map(|c| c.wristband);
    assert_eq!(by(zero), Some(1234));
    assert_eq!(by(good), Some(u32::MAX));
    // The Logon's career level when the profile has no XP (OD-131).
    t.logon(unsynced, 977);
    let got = t.candidates(wanted(viewer, &cars));
    assert_eq!(
        got.iter().find(|c| c.xuid == unsynced).map(|c| c.wristband),
        Some(977)
    );
    // The latest upload decides: training lost (a new model) leaves it out again.
    t.save(good, &upload(false, 0)).unwrap();
    t.save(no_skill, &upload(false, 0)).unwrap();
    t.save(unsynced, &upload(false, 0)).unwrap();
    assert_eq!(owners(&t.candidates(wanted(viewer, &cars))), [zero]);
}

#[test]
fn the_car_is_the_most_raced_of_the_bucket_else_the_games_pick() {
    let t = store();
    let (viewer, _) = t.player();
    let bucket = [101, 102, 103];
    // The most-raced car of the bucket, whatever else the garage holds.
    let (a, _) = t.driver(&[(102, 3), (900, 50), (103, 7), (101, 7)]);
    // Nothing of the bucket: the game's pick (BUG-0003: never one car for everyone).
    let (b, _) = t.driver(&[(900, 50)]);
    // An empty garage, and garage rows the game would never send.
    let (c, _) = t.driver(&[]);
    let (d, _) = t.player();
    t.career(d, 50_000, 2);
    t.garage_raw(
        d,
        r#"{"1": {"id": 1, "carId": "101"}, "2": {"id": 2, "carId": 1e30, "numRaces": 9},
            "3": {"id": 3, "carId": 103, "numRaces": "lots"}}"#
            .to_owned(),
    );
    t.save(d, &upload(true, 1)).unwrap();
    let car = |list: &[Candidate], x: i64| list.iter().find(|y| y.xuid == x).map(|y| y.car_id);
    let got = t.candidates(wanted(viewer, &bucket));
    assert_eq!(got.len(), 4);
    // Ties on races: the lowest car id.
    assert_eq!(car(&got, a), Some(101));
    // No car of the bucket (b), an empty garage (c): the game's pick.
    assert_eq!(car(&got, b), Some(GAME_PICKS_CAR));
    assert_eq!(car(&got, c), Some(GAME_PICKS_CAR));
    // Only a number of the bucket counts; a numRaces that is no number counts 0.
    assert_eq!(car(&got, d), Some(103));
    // The same on every request.
    let again = t.candidates(wanted(viewer, &bucket));
    assert_eq!(
        (car(&again, b), car(&again, c), car(&again, d)),
        (car(&got, b), car(&got, c), car(&got, d))
    );
    // A bucket the catalog does not list: everyone, each with the game's pick.
    let got = t.candidates(wanted(viewer, &[]));
    assert_eq!(got.len(), 4);
    assert!(got.iter().all(|x| x.car_id == GAME_PICKS_CAR));
}

#[test]
fn the_viewer_and_purged_players_are_left_out() {
    let t = store();
    let (viewer, _) = t.driver(&[(1, 1)]);
    let (kept, _) = t.driver(&[(1, 1)]);
    let (gone, _) = t.driver(&[(1, 1)]);
    let mut got = owners(&t.candidates(wanted(viewer, &[1])));
    got.sort();
    assert_eq!(got, [kept, gone]);
    // A self delete or `admin reset` purges the player's drivatar with every other row.
    let n = t.s.purge_players_blocking(&[gone as u64]).unwrap();
    assert!(n >= 4, "{n}");
    assert_eq!(t.stored(gone), None);
    assert_eq!(owners(&t.candidates(wanted(viewer, &[1]))), [kept]);
    // Each viewer sees the others, never itself.
    assert_eq!(owners(&t.candidates(wanted(kept, &[1]))), [viewer]);
    // A hidden player (banned in the registry) is never offered, whatever the skip list holds,
    // and its row is kept (an unban brings it back).
    let mut w = wanted(viewer, &[1]);
    w.skip = (0..2000).map(|n| 2_535_399_000_000_000 + n).collect();
    w.hidden = vec![kept];
    assert!(t.candidates(w).is_empty());
    assert!(t.stored(kept).is_some());
}

#[test]
fn friends_first_then_the_most_recently_trained_skip_and_limit() {
    let t = store();
    let (viewer, _) = t.player();
    let cars = [5];
    let d: Vec<i64> = (0..5).map(|_| t.driver(&[(5, 1)]).0).collect();
    // Retrained in this order: the last one is the most recent.
    for i in [3, 0, 4, 1, 2] {
        t.save(d[i], &upload(true, 1)).unwrap();
    }
    let recent = [2, 1, 4, 0, 3].map(|i| d[i]);
    assert_eq!(owners(&t.candidates(wanted(viewer, &cars))), recent);
    // At most `limit`; none at all for 0.
    let mut w = wanted(viewer, &cars);
    w.limit = 2;
    assert_eq!(owners(&t.candidates(w.clone())), recent[..2]);
    w.limit = 0;
    assert!(t.candidates(w).is_empty());
    // Skipped XUIDs (the game's cached ones) are left out.
    let mut w = wanted(viewer, &cars);
    w.skip = vec![d[2], d[0]];
    assert_eq!(owners(&t.candidates(w)), [d[1], d[4], d[3]]);
    // Friends first (each group most recent first), flagged; the limit spans both groups.
    let mut w = wanted(viewer, &cars);
    w.friends = vec![d[3], d[4]];
    let got = t.candidates(w.clone());
    assert_eq!(owners(&got), [d[4], d[3], d[2], d[1], d[0]]);
    assert_eq!(
        got.iter().map(|c| c.friend).collect::<Vec<_>>(),
        [true, true, false, false, false]
    );
    w.limit = 3;
    assert_eq!(owners(&t.candidates(w.clone())), [d[4], d[3], d[2]]);
    w.limit = 1;
    assert_eq!(owners(&t.candidates(w.clone())), [d[4]]);
    // The byte budget spans both groups too: each drivatar counts its model (124 + 44 bytes
    // here) plus the overhead; a budget for three keeps three, one byte less keeps two.
    let each = model(1).len() + 64;
    w.limit = 64;
    w.budget = 3 * each;
    assert_eq!(owners(&t.candidates(w.clone())), [d[4], d[3], d[2]]);
    w.budget = 3 * each - 1;
    assert_eq!(owners(&t.candidates(w.clone())), [d[4], d[3]]);
    w.budget = each - 1;
    assert!(t.candidates(w).is_empty());
    // A larger model stops the list where it no longer fits; nothing after it is taken instead.
    t.save(d[1], &upload(true, 150)).unwrap();
    let mut w = wanted(viewer, &cars);
    w.budget = 3 * each;
    assert!(t.candidates(w.clone()).is_empty());
    w.budget = model(150).len() + 64;
    let got = t.candidates(w.clone());
    assert_eq!(owners(&got), [d[1]]);
    assert_eq!(got[0].model, model(150));
    w.budget = model(150).len() + 64 + each;
    assert_eq!(owners(&t.candidates(w)), [d[1], d[2]]);
}

#[test]
fn the_callers_own_drivatar_and_progression() {
    let t = store();
    let (p, _) = t.player();
    assert_eq!(t.own(p), Own::default());
    // Untrained and without XP, the caller still gets its own model back; its difficulty is
    // read on its own (any integer: the caller bounds it).
    let up = upload(false, 3);
    t.save(p, &up).unwrap();
    t.profile(
        p,
        r#"{"compareStats": [{"wristbandLevel": 0}], "assists": [{"aiDiff": 12}]}"#,
    );
    let own = t.own(p);
    assert_eq!(own.model, Some(up.model.clone()));
    assert_eq!((own.wristband, own.difficulty), (None, Some(12)));
    t.career(p, 4321, 3);
    let own = t.own(p);
    assert_eq!((own.wristband, own.difficulty), (Some(4321), Some(3)));
    // A difficulty that is no integer is none; an integral float is that integer.
    t.profile(p, r#"{"assists": [{"aiDiff": 2.5}]}"#);
    assert_eq!(t.own(p).difficulty, None);
    t.profile(p, r#"{"assists": [{"aiDiff": 4.0}]}"#);
    assert_eq!(t.own(p).difficulty, Some(4));
    t.profile(p, r#"{"assists": [{"aiDiff": 9999999999}]}"#);
    assert_eq!(t.own(p).difficulty, None, "beyond i32");
    // A player the server never saw: nothing.
    assert_eq!(t.own(2_535_399_999_999_002), Own::default());
}

/// Generates `n` trained drivatar owners, each with an XP, a 150-car garage drawn from car ids
/// 1 to 336 (a pseudo-random, poorly compressible pad per car, as real garage rows carry dozens
/// of fields) and a full model's size (9,724 bytes), trained in order, in one write job.
fn crowd(t: &T, n: i64) {
    let start = tick();
    NOW.fetch_add(n + 1, Ordering::Relaxed);
    t.s.write_blocking(move |db: &mut Db| -> Result<(), E> {
        let c = db.conn();
        let mut seed: u64 = 0x9e37_79b9_7f4a_7c15;
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        for i in 0..n {
            let x = 2_535_400_000_000_000 + i;
            c.execute(
                "INSERT INTO game_player (xuid, gamertag, updated_at) VALUES (?1, ?2, ?3)",
                params![x, format!("Pf{i}"), start],
            )?;
            c.execute(
                "INSERT INTO game_profile (xuid, data, updated_at) VALUES (?1, ?2, ?3)",
                params![
                    x,
                    format!(
                        r#"{{"compareStats": [{{"wristbandLevel": {xp}}}],
                            "playerRaceHistory": [{{"xp": {xp}, "level": 9}}],
                            "assists": [{{"aiDiff": {ai}}}]}}"#,
                        xp = 1000 + i,
                        ai = i % 8
                    ),
                    start
                ],
            )?;
            let rows: Vec<String> = (1..=150_i64)
                .map(|k| {
                    let pad: String = (0..6).map(|_| format!("{:016x}", next())).collect();
                    format!(
                        r#""{k}": {{"id": {k}, "carId": {car}, "numRaces": {races}, "pad": "{pad}"}}"#,
                        car = 1 + (k * 7919 + i * 104_729) % 336,
                        races = (k * i) % 50
                    )
                })
                .collect();
            c.execute(
                "INSERT INTO game_profile_table (xuid, name, data, updated_at)
                 VALUES (?1, 'garageCars', ?2, ?3)",
                params![x, format!("{{{}}}", rows.join(", ")), start],
            )?;
            let model: Vec<u8> = (0..9724).map(|_| (next() & 0xff) as u8).collect();
            c.execute(
                "INSERT INTO game_drivatar (xuid, model, trained, trained_at, event_id)
                 VALUES (?1, ?2, 1, ?3, ?4)",
                params![x, model, start + 1 + i, uuid_bytes(x).as_slice()],
            )?;
        }
        Ok(())
    })
    .unwrap();
}

/// The bounded work, measured: 3,000 trained drivatars with 150-car garages and full models. A
/// race (a 20-car bucket, 64 asked) and a cache (336 cars, 200 asked) each run 8 times on a
/// reader; the times are printed and each call must stay under a generous ceiling (a
/// regression guard for loaded machines and debug builds). Only the [`SCAN`] most recently
/// trained are looked at: a friend whose drivatar is older is not offered.
#[test]
fn candidates_stay_bounded_at_3000_drivatars() {
    let t = store();
    let (friend, _) = t.driver(&[(101, 3)]);
    crowd(&t, 3000);
    let (viewer, _) = t.player();
    let bucket: Vec<i64> = (101..121).collect();
    let all: Vec<i64> = (1..=336).collect();
    let mut worst = std::time::Duration::ZERO;
    for pass in ["pass 1", "pass 2"] {
        for (shape, cars, limit, budget) in [
            ("race", &bucket, 64, (512 << 10) - 600),
            ("cache", &all, 200, (1 << 20) - 16),
        ] {
            let mut times = Vec::new();
            for _ in 0..8 {
                let mut w = wanted(viewer, cars);
                w.friends = vec![friend];
                w.limit = limit;
                w.budget = budget;
                let started = std::time::Instant::now();
                let got = t.candidates(w);
                let took = started.elapsed();
                // As many full models as the budget holds (all of the same size here).
                assert_eq!(got.len(), limit.min(budget / (9724 + 64)), "{shape}");
                assert!(got.iter().all(|c| c.model.len() == 9724 && !c.friend));
                assert!(!owners(&got).contains(&friend), "beyond the window");
                // The most recently trained first.
                assert_eq!(got[0].xuid, 2_535_400_000_000_000 + 2999);
                worst = worst.max(took);
                times.push(format!("{:.1}", took.as_secs_f64() * 1000.0));
            }
            println!(
                "candidates {shape:<5} {pass}: ms per run 1-8: {}",
                times.join(" ")
            );
        }
    }
    assert!(
        worst < std::time::Duration::from_secs(5),
        "a candidates call took {worst:?} (bound: SCAN = {SCAN})"
    );
}
