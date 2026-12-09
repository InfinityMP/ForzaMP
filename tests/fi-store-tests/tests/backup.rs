//! The store's online backup (OD-254 M2 S8, DESIGN.md §7.6): a copy taken while writers run is one
//! consistent snapshot, the copy is a self-contained 0600 file that opens as a game store, an
//! existing destination is refused untouched, and `check_file` says why a file cannot be opened.

use fi_store::{Error, OpenError, Store, backup_file, check_file};
use rusqlite::{Connection, params};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

fn id(n: u64, half: u8) -> [u8; 16] {
    let mut b = [0u8; 16];
    b[..8].copy_from_slice(&n.to_be_bytes());
    b[8] = half;
    b
}

#[test]
fn a_backup_taken_under_writes_is_one_consistent_snapshot() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("game.sqlite")).unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let writers: Vec<_> = (0..4u64)
        .map(|w| {
            let (store, stop) = (store.clone(), stop.clone());
            std::thread::spawn(move || {
                let mut n = w << 40;
                while !stop.load(Ordering::Relaxed) {
                    n += 1;
                    // Two facts in one transaction: any snapshot holds an even number.
                    store
                        .write_blocking::<(), Error, _>(move |db| {
                            db.record_fact(&id(n, 0), 1)?;
                            db.record_fact(&id(n, 1), 1)?;
                            Ok(())
                        })
                        .unwrap();
                }
                n - (w << 40)
            })
        })
        .collect();
    std::thread::sleep(std::time::Duration::from_millis(150));
    let mut sizes = Vec::new();
    for i in 0..6 {
        let dst = dir.path().join(format!("copy{i}.sqlite"));
        backup_file(&dir.path().join("game.sqlite"), &dst).unwrap();
        let c = Connection::open(&dst).unwrap();
        let facts: i64 = c
            .query_row("SELECT count(*) FROM fact", [], |r| r.get(0))
            .unwrap();
        assert_eq!(facts % 2, 0, "copy {i} split a transaction");
        let quick: String = c.query_row("PRAGMA quick_check", [], |r| r.get(0)).unwrap();
        assert_eq!(quick, "ok");
        // A self-contained file: no WAL beside it, and it opens as a game store.
        assert!(!dir.path().join(format!("copy{i}.sqlite-wal")).exists());
        assert_eq!(check_file(&dst).unwrap(), 1);
        sizes.push(facts);
        std::thread::sleep(std::time::Duration::from_millis(30));
    }
    stop.store(true, Ordering::Relaxed);
    let written: u64 = writers.into_iter().map(|w| w.join().unwrap()).sum();
    assert!(written > 0);
    assert!(
        sizes.windows(2).all(|w| w[0] <= w[1]),
        "snapshots go forward"
    );
    assert!(*sizes.last().unwrap() as u64 <= written * 2);
    // The live store still writes after all of it.
    store
        .write_blocking::<(), Error, _>(|db| db.record_fact(&id(u64::MAX, 0), 1).map(|_| ()))
        .unwrap();
}

#[cfg(unix)]
#[test]
fn the_copy_is_private_and_an_existing_destination_is_refused_untouched() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("game.sqlite");
    let _store = Store::open(&src).unwrap();
    let dst = dir.path().join("copy.sqlite");
    backup_file(&src, &dst).unwrap();
    assert_eq!(
        std::fs::metadata(&dst).unwrap().permissions().mode() & 0o777,
        0o600
    );
    let before = std::fs::read(&dst).unwrap();
    assert!(backup_file(&src, &dst).is_err());
    assert_eq!(std::fs::read(&dst).unwrap(), before);
}

#[test]
fn check_file_says_why_a_file_cannot_be_opened() {
    let dir = tempfile::tempdir().unwrap();
    let ok = dir.path().join("ok.sqlite");
    drop(Store::open(&ok).unwrap());
    assert_eq!(check_file(&ok).unwrap(), 1);

    let newer = dir.path().join("newer.sqlite");
    std::fs::copy(&ok, &newer).unwrap();
    Connection::open(&newer)
        .unwrap()
        .pragma_update(None, "user_version", 99)
        .unwrap();
    assert!(matches!(
        check_file(&newer),
        Err(OpenError::NewerSchema { found: 99 })
    ));

    let foreign = dir.path().join("foreign.sqlite");
    let c = Connection::open(&foreign).unwrap();
    c.execute_batch("CREATE TABLE t (a)").unwrap();
    c.execute("INSERT INTO t VALUES (?1)", params![1]).unwrap();
    drop(c);
    assert!(matches!(check_file(&foreign), Err(OpenError::NotGameStore)));
}
