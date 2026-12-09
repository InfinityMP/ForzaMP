//! CR-S177 (REGISTRY_API.md §2.2): a build that knows `fh3` mints the missing ids of every name
//! once, at open, above every allocated id, without touching a stored row. The pre-change file is
//! simulated by opening a registry file, registering synthetic names and deleting their `fh3` rows
//! with rusqlite (the schema is unchanged by this CR, so that is exactly an old file).

use fi_protocol::registry::GAMES;
use fi_registry::Registry;
use fi_registry::pin::{self, StoredPin};
use fi_registry::secrets::Peppers;
use rusqlite::Connection;
use std::path::PathBuf;
use std::sync::OnceLock;

const T0: i64 = 1_795_000_000_000;

fn stored() -> StoredPin {
    static S: OnceLock<StoredPin> = OnceLock::new();
    S.get_or_init(|| pin::hash(&Peppers::single([7; 32]), "482913").unwrap())
        .clone()
}

type Row = (String, String, i64, String);

fn rows(path: &PathBuf, only: Option<&str>) -> Vec<Row> {
    let c = Connection::open(path).unwrap();
    let mut s = c
        .prepare(
            "SELECT name_key, game, xuid, profile_id FROM profile_game ORDER BY name_key, game",
        )
        .unwrap();
    s.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
        .unwrap()
        .map(Result::unwrap)
        .filter(|r: &Row| only.is_none_or(|g| r.1 == g))
        .collect()
}

fn counter(path: &PathBuf) -> Option<i64> {
    let c = Connection::open(path).unwrap();
    c.query_row("SELECT value FROM counter WHERE name = 'xuid'", [], |r| {
        r.get(0)
    })
    .ok()
}

/// A file as the build before fh3 left it: three names, only `fh2` and `fm5` rows, and a gap in the
/// XUIDs (the counter is behind the highest stored XUID, as after a hand edit).
fn old_file(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("fi-registry-fh3-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("registry.sqlite");
    {
        let mut r = Registry::open(&path).unwrap();
        for n in ["Cedric", "Alma", "Bruno"] {
            r.register(n, &stored(), "ip-a", T0).unwrap();
        }
    }
    let c = Connection::open(&path).unwrap();
    c.execute("DELETE FROM profile_game WHERE game = 'fh3'", [])
        .unwrap();
    // A gap: one stored XUID far above the counter, one retired XUID above it too.
    c.execute(
        "UPDATE profile_game SET xuid = 2535200000000900 WHERE name_key = 'alma' AND game = 'fm5'",
        [],
    )
    .unwrap();
    c.execute(
        "INSERT INTO retired_id (xuid, profile_id, at_ms) VALUES (2535200000000950, 'retired-pid', 1)",
        [],
    )
    .unwrap();
    assert!(rows(&path, Some("fh3")).is_empty());
    path
}

#[test]
fn games_are_fh2_fm5_fh3() {
    assert_eq!(GAMES, ["fh2", "fm5", "fh3"]);
}

#[test]
fn an_old_file_keeps_its_fh2_and_fm5_rows_byte_for_byte() {
    let path = old_file("keep");
    let before = rows(&path, None);
    assert_eq!(before.len(), 6);
    drop(Registry::open(&path).unwrap());
    let after = rows(&path, None);
    let old: Vec<Row> = after.iter().filter(|r| r.1 != "fh3").cloned().collect();
    assert_eq!(old, before);
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn every_name_gets_an_fh3_id_above_the_highest_allocated_one() {
    let path = old_file("above");
    let all_before = rows(&path, None);
    let highest = all_before
        .iter()
        .map(|r| r.2)
        .max()
        .unwrap()
        .max(2535200000000950);
    drop(Registry::open(&path).unwrap());
    let fh3 = rows(&path, Some("fh3"));
    assert_eq!(
        fh3.iter().map(|r| r.0.as_str()).collect::<Vec<_>>(),
        ["alma", "bruno", "cedric"]
    );
    let xuids: Vec<i64> = fh3.iter().map(|r| r.2).collect();
    assert!(xuids.iter().all(|x| *x > highest), "{xuids:?} vs {highest}");
    // In name_key order, consecutive, distinct.
    assert_eq!(xuids, [highest + 1, highest + 2, highest + 3]);
    let pids: std::collections::HashSet<_> = fh3.iter().map(|r| r.3.clone()).collect();
    assert_eq!(pids.len(), 3);
    assert!(!pids.contains("retired-pid"));
    for p in &pids {
        assert_eq!((p.len(), p.matches('-').count()), (36, 4));
    }
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn a_second_open_changes_nothing() {
    let path = old_file("again");
    drop(Registry::open(&path).unwrap());
    let table = rows(&path, None);
    let ctr = counter(&path);
    drop(Registry::open(&path).unwrap());
    drop(Registry::open(&path).unwrap());
    assert_eq!(rows(&path, None), table);
    assert_eq!(counter(&path), ctr);
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn schema_version_is_unchanged_by_the_backfill() {
    let path = old_file("version");
    let v = |p: &PathBuf| -> i64 {
        Connection::open(p)
            .unwrap()
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap()
    };
    let before = v(&path);
    drop(Registry::open(&path).unwrap());
    assert_eq!(v(&path), before);
    assert_eq!(before, fi_registry::SCHEMA_VERSION);
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn a_new_registration_gets_all_three_games_in_one_go() {
    let mut r = Registry::open_in_memory().unwrap();
    let p = r.register("Dora", &stored(), "ip-a", T0).unwrap();
    assert_eq!(p.ids.len(), 3);
    let games: Vec<&str> = p.ids.iter().map(|i| i.game.as_str()).collect();
    assert_eq!(games, ["fh2", "fm5", "fh3"]);
    let xuids: std::collections::HashSet<_> = p.ids.iter().map(|i| i.xuid).collect();
    assert_eq!(xuids.len(), 3);
    let q = r.register("Edu", &stored(), "ip-a", T0).unwrap();
    assert!(q.ids.iter().all(|i| i.xuid > p.ids[2].xuid));
}

/// Two processes opening one unminted file at once (IMMEDIATE mint): both open, the ids are minted
/// once, the counter moves once.
#[test]
fn two_opens_at_once_mint_once_and_neither_fails() {
    let path = old_file("race");
    let barrier = std::sync::Arc::new(std::sync::Barrier::new(8));
    let handles: Vec<_> = (0..8)
        .map(|_| {
            let (path, barrier) = (path.clone(), barrier.clone());
            std::thread::spawn(move || {
                barrier.wait();
                Registry::open(&path).map(drop).is_ok()
            })
        })
        .collect();
    assert!(handles.into_iter().all(|h| h.join().unwrap()));
    let fh3 = rows(&path, Some("fh3"));
    assert_eq!(fh3.len(), 3, "one fh3 id per name: {fh3:?}");
    let once = (rows(&path, None), counter(&path));
    drop(Registry::open(&path).unwrap());
    assert_eq!((rows(&path, None), counter(&path)), once);
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}
