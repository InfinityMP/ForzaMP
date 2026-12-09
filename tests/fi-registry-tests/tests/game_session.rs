//! fi-registry schema v5 (CR-S157, SEAT_API.md v1.5 §10.4): game session keys stored as hashes,
//! the take-over of a name's older session, the once-a-minute touch, deletes by name and by
//! profile (cascade), the 24 h sweep, and the read-only schema check of a file. Synthetic names.

use fi_registry::game_session::{StoredSession, TOUCH_EVERY_MS};
use fi_registry::pin::{self, StoredPin};
use fi_registry::secrets::Peppers;
use fi_registry::{Registry, SCHEMA_VERSION};
use std::sync::OnceLock;

const T0: i64 = 1_795_000_000_000;

fn stored() -> StoredPin {
    static S: OnceLock<StoredPin> = OnceLock::new();
    S.get_or_init(|| pin::hash(&Peppers::single([7; 32]), "482913").unwrap())
        .clone()
}

fn session(id: char, name: &str, at: i64) -> StoredSession {
    StoredSession {
        id: id.to_string().repeat(32),
        name_key: name.to_owned(),
        game: "fh2".into(),
        pin_hash: stored().phc,
        created_ms: at,
        last_used_ms: at,
    }
}

#[test]
fn sessions_are_found_by_key_hash_and_the_newest_create_wins() {
    let mut r = Registry::open_in_memory().unwrap();
    assert_eq!(SCHEMA_VERSION, 5);
    r.register("Ann", &stored(), "ip-a", T0).unwrap();
    r.register("Bob", &stored(), "ip-b", T0).unwrap();
    let ka = [1u8; 32];
    assert!(
        r.session_insert(&session('a', "ann", T0), &ka)
            .unwrap()
            .is_empty()
    );
    assert!(
        r.session_insert(&session('b', "bob", T0), &[2; 32])
            .unwrap()
            .is_empty()
    );
    let found = r.session_by_key(&ka).unwrap().unwrap();
    assert_eq!(
        (found.id.as_str(), found.name_key.as_str()),
        ("a".repeat(32).as_str(), "ann")
    );
    assert!(r.session_by_key(&[9; 32]).unwrap().is_none());
    // A second create of the name ends the first (answers its id), the key with it.
    let ended = r
        .session_insert(&session('c', "ann", T0 + 1), &[3; 32])
        .unwrap();
    assert_eq!(ended, vec!["a".repeat(32)]);
    assert!(r.session_by_key(&ka).unwrap().is_none());
    assert_eq!(r.session_count().unwrap(), 2);
    // The key itself is never stored: only its 32-byte hash.
    let k = [3u8; 32];
    assert_eq!(r.session_by_key(&k).unwrap().unwrap().id, "c".repeat(32));
}

#[test]
fn touch_delete_cascade_and_sweep() {
    let mut r = Registry::open_in_memory().unwrap();
    r.register("Ann", &stored(), "ip-a", T0).unwrap();
    r.register("Bob", &stored(), "ip-b", T0).unwrap();
    r.session_insert(&session('a', "ann", T0), &[1; 32])
        .unwrap();
    r.session_insert(&session('b', "bob", T0), &[2; 32])
        .unwrap();
    // Written at most once a minute.
    r.session_touch(&"a".repeat(32), T0 + 1_000).unwrap();
    assert_eq!(
        r.session_by_key(&[1; 32]).unwrap().unwrap().last_used_ms,
        T0
    );
    r.session_touch(&"a".repeat(32), T0 + TOUCH_EVERY_MS)
        .unwrap();
    assert_eq!(
        r.session_by_key(&[1; 32]).unwrap().unwrap().last_used_ms,
        T0 + TOUCH_EVERY_MS
    );
    // The 24 h sweep removes Bob's (unused since T0), keeps Ann's.
    assert_eq!(r.session_sweep(T0 + 1).unwrap(), 1);
    assert!(r.session_by_key(&[2; 32]).unwrap().is_none());
    // A reset deletes the profile, and its sessions with it (cascade).
    r.reset("Ann", T0 + 2).unwrap();
    assert_eq!(r.session_count().unwrap(), 0);
    r.register("Cid", &stored(), "ip-c", T0).unwrap();
    r.session_insert(&session('d', "cid", T0), &[4; 32])
        .unwrap();
    assert_eq!(r.session_delete_name("cid").unwrap(), vec!["d".repeat(32)]);
    r.session_delete(&"x".repeat(32)).unwrap();
}

#[test]
fn a_file_reports_its_schema_without_being_written() {
    let dir = std::env::temp_dir().join(format!("fi-registry-v5-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("registry.sqlite");
    drop(Registry::open(&path).unwrap());
    assert_eq!(Registry::file_schema(&path).unwrap(), SCHEMA_VERSION);
    let empty = dir.join("empty.sqlite");
    std::fs::write(&empty, b"").unwrap();
    assert_eq!(Registry::file_schema(&empty).unwrap(), 0);
    let _ = std::fs::remove_dir_all(&dir);
}
