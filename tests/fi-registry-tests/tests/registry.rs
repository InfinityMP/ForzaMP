//! fi-registry: ip_hash, players and XUIDs, bans and resets, friends, reports, self delete,
//! persistence and the migration away from PIN profiles. Synthetic names only.

mod common;

use common::{ISSUER, T0, credential, reg_with, sign_in, uid};
use fi_protocol::registry::{GAMES, REGISTRY_FLOOR};
use fi_registry::report::ReportError;
use fi_registry::secrets::IpHashKey;
use fi_registry::{Registry, Relation, SignInError};
use std::net::IpAddr;
use std::path::PathBuf;
use std::time::{Duration, Instant};

const DAY: i64 = 86_400_000;

fn folder(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("fi-registry-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn ip_hash_is_keyed_and_prefix_bound() {
    let k = IpHashKey::new([1; 32]);
    let other = IpHashKey::new([2; 32]);
    let v4: IpAddr = "198.51.100.7".parse().unwrap();
    let h = fi_registry::ip_hash(&k, v4);
    assert_eq!(h.len(), 64);
    assert!(h.bytes().all(|b| b.is_ascii_hexdigit()));
    assert_eq!(h, fi_registry::ip_hash(&k, v4));
    assert_ne!(h, fi_registry::ip_hash(&other, v4));
    assert_ne!(h, fi_registry::ip_hash(&k, "198.51.100.8".parse().unwrap()));
    let mapped: IpAddr = "::ffff:198.51.100.7".parse().unwrap();
    assert_eq!(h, fi_registry::ip_hash(&k, mapped));
    let a: IpAddr = "2001:db8:1234:1::1".parse().unwrap();
    let b: IpAddr = "2001:db8:1234:ffff::9".parse().unwrap();
    let c: IpAddr = "2001:db8:1235::1".parse().unwrap();
    assert_eq!(
        fi_registry::ip_hash(&k, a),
        fi_registry::ip_hash(&k, b),
        "same /48"
    );
    assert_ne!(fi_registry::ip_hash(&k, a), fi_registry::ip_hash(&k, c));
    assert_eq!(format!("{k:?}"), "IpHashKey(***)");
}

#[test]
fn key_files_parse_and_must_be_private() {
    assert!(IpHashKey::parse(&[3; 32]).is_ok());
    // 32 bytes of 0x03 as base64, with the line end an editor leaves.
    assert!(IpHashKey::parse(b"AwMDAwMDAwMDAwMDAwMDAwMDAwMDAwMDAwMDAwMDAwM=\n").is_ok());
    assert!(IpHashKey::parse(b"short").is_err());
    let dir = folder("key");
    let f = dir.join("ip-hash.key");
    std::fs::write(&f, [9u8; 32]).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert!(IpHashKey::from_file(&f).is_err(), "0644 is refused");
        std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o600)).unwrap();
    }
    assert!(IpHashKey::from_file(&f).is_ok());
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_player_has_stable_ids_per_game() {
    let mut r = Registry::open_in_memory().unwrap();
    let p = sign_in(&mut r, "Rider7", "ip-a", T0);
    assert_eq!((p.key.as_str(), p.gamertag.as_str()), ("rider7", "Rider7"));
    assert_eq!(p.ids.len(), GAMES.len());
    for (g, id) in GAMES.iter().zip(&p.ids) {
        assert_eq!(id.game, *g);
        assert!(id.xuid >= REGISTRY_FLOOR);
        assert!(
            id.profile_id.len() == 36 && id.profile_id.as_bytes()[14] == b'4',
            "{}",
            id.profile_id
        );
    }
    assert_ne!(p.ids[0].xuid, p.ids[1].xuid);
    let q = sign_in(&mut r, "Pal", "ip-b", T0);
    assert!(q.ids.iter().all(|i| {
        p.ids
            .iter()
            .all(|j| i.xuid != j.xuid && i.profile_id != j.profile_id)
    }));
    let by_xuid = r.profile_by_xuid(p.ids[1].xuid).unwrap().unwrap();
    assert_eq!(by_xuid.key, "rider7");
    // The same account later: the same ids, and the case the provider has now.
    let again = r
        .account_sign_in(ISSUER, &uid("rider7"), "RIDER7", "ip-c", T0 + 1)
        .unwrap();
    assert_eq!(again.profile.ids, p.ids);
    assert!(again.erased.is_empty());
    assert_eq!(
        r.profile_by_name("rider7").unwrap().unwrap().gamertag,
        "RIDER7"
    );
    assert!(r.profile_by_name("Newbie").unwrap().is_none());
}

#[test]
fn bans_resets_and_retired_ids() {
    let mut r = reg_with(&["Rider", "Pal"]);
    sign_in(&mut r, "Rider", "ip-r", T0);
    assert!(r.ban("RIDER", true, T0).unwrap().unwrap().banned);
    let refused = |r: &mut Registry, name: &str, ip: &str| {
        matches!(
            r.account_sign_in(ISSUER, &uid(name), name, ip, T0),
            Err(SignInError::Banned)
        )
    };
    assert!(refused(&mut r, "Rider", "ip-other"));
    assert!(refused(&mut r, "Fresh", "ip-r"));
    assert!(refused(&mut r, "Pal", "ip-r"));
    // Another gamertag at the provider lifts nothing.
    assert!(matches!(
        r.account_sign_in(ISSUER, &uid("rider"), "Renamed", "ip-other", T0),
        Err(SignInError::Banned)
    ));
    assert!(r.unban("rider").unwrap());
    assert!(!r.ip_banned("ip-r").unwrap());
    sign_in(&mut r, "Rider", "ip-r", T0);
    r.set_account_friends("rider", ISSUER, &[uid("pal")], T0)
        .unwrap();
    let old = r.reset("rider", T0).unwrap().unwrap();
    assert!(r.profile("rider").unwrap().is_none());
    assert!(
        r.friends("pal").unwrap().is_empty(),
        "edges go with the name"
    );
    for id in &old.ids {
        assert!(r.is_retired(id.xuid).unwrap());
    }
    let again = sign_in(&mut r, "Rider", "ip-z", T0);
    assert!(again.ids.iter().all(|i| {
        old.ids
            .iter()
            .all(|o| o.xuid != i.xuid && o.profile_id != i.profile_id)
    }));
    assert!(r.ban("nobody", false, T0).unwrap().is_none());
}

#[test]
fn friends_are_the_ones_the_provider_named() {
    let mut r = reg_with(&["Ann", "Bob", "Cid"]);
    let set = |r: &mut Registry, uids: &[String], at: i64| {
        r.set_account_friends("bob", ISSUER, uids, at).unwrap()
    };
    // A friend who never played here, and themself, are left out.
    let all = [uid("ann"), uid("cid"), uid("bob"), "u-elsewhere".into()];
    assert!(set(&mut r, &all, T0));
    assert!(!set(&mut r, &all, T0 + 1), "nothing changed");
    assert_eq!(r.relation("ann", "bob").unwrap(), Relation::Friends);
    assert_eq!(r.relation("ann", "cid").unwrap(), Relation::None);
    assert_eq!(r.relation("ann", "ann").unwrap(), Relation::SelfName);
    let list: Vec<_> = r.friends("bob").unwrap();
    let names: Vec<_> = list
        .iter()
        .map(|f| (f.other.gamertag.as_str(), f.since_ms))
        .collect();
    assert_eq!(names, [("Ann", T0), ("Cid", T0)]);
    assert!(set(&mut r, &[uid("cid")], T0 + 2));
    assert!(!r.are_friends("ann", "bob").unwrap());
    assert!(r.friends("ann").unwrap().is_empty());
    assert_eq!(
        r.friends("cid").unwrap()[0].since_ms,
        T0,
        "a kept one is kept"
    );
}

#[test]
fn self_delete_erases_only_the_asking_account_and_retires_its_ids() {
    let mut r = reg_with(&["Rider", "Pal", "Third"]);
    r.set_account_friends("rider", ISSUER, &[uid("pal")], T0)
        .unwrap();
    let me = r.profile("rider").unwrap().unwrap();
    r.report_file(&me, "Pal", "harassment", "", T0).unwrap();
    let about_me = r.profile("third").unwrap().unwrap();
    r.report_file(&about_me, "Rider", "other", "x", T0).unwrap();
    assert!(r.self_delete("rider", "idp:other", T0).unwrap().is_none());
    assert!(r.profile("rider").unwrap().is_some());
    r.ban("rider", false, T0).unwrap();
    let held = credential(&r, "rider");
    let gone = r.self_delete("rider", &held, T0 + 9).unwrap().unwrap();
    assert!(r.profile("rider").unwrap().is_none());
    for g in &gone.ids {
        assert!(r.is_retired(g.xuid).unwrap(), "{}", g.game);
    }
    assert!(!r.are_friends("pal", "rider").unwrap());
    let all = r.reports("all").unwrap().unwrap();
    assert_eq!(all.len(), 1, "the reports it filed go; one about it stays");
    assert_eq!(all[0].reported, "Rider");
}

#[test]
fn reports_one_open_per_holder_sweep_after_90_days() {
    let mut r = reg_with(&["Rider", "Pal"]);
    let me = r.profile("rider").unwrap().unwrap();
    assert!(matches!(
        r.report_file(&me, "rider", "hate", "", T0),
        Err(ReportError::SelfName)
    ));
    assert!(matches!(
        r.report_file(&me, "Pal", "spam", "", T0),
        Err(ReportError::Invalid)
    ));
    assert!(matches!(
        r.report_file(&me, "Nobody", "hate", "", T0),
        Err(ReportError::Unknown)
    ));
    let rep = r
        .report_file(&me, " pal ", "threats", "line\u{7}one\nline two   ", T0)
        .unwrap();
    assert_eq!(
        (rep.reporter.as_str(), rep.reported.as_str()),
        ("Rider", "Pal")
    );
    assert_eq!(rep.details, "line one\nline two");
    assert_eq!(rep.status, "open");
    assert!(rep.closed.is_none() && rep.outcome.is_none());
    let long = "é".repeat(600);
    assert!(matches!(
        r.report_file(&me, "Pal", "hate", &long, T0),
        Err(ReportError::Active)
    ));
    assert_eq!(r.report_open(&me).unwrap().unwrap().id, rep.id);
    r.report_close(rep.id, "warned", T0 + 1).unwrap();
    assert!(
        r.report_open(&me).unwrap().is_none(),
        "a closed report frees the reporter"
    );
    let second = r.report_file(&me, "Pal", "hate", &long, T0 + 2).unwrap();
    assert_eq!(second.details.chars().count(), 500);
    assert!(second.id > rep.id);
    r.report_withdraw(&me).unwrap();
    assert!(matches!(r.report_withdraw(&me), Err(ReportError::NotFound)));
    assert_eq!(r.reports("closed").unwrap().unwrap().len(), 1);
    assert!(r.reports("bogus").unwrap().is_none());
    assert_eq!(r.report_sweep(T0 + 89 * DAY).unwrap(), 0);
    assert_eq!(r.report_sweep(T0 + 90 * DAY + 1).unwrap(), 1);
    assert!(matches!(
        r.report_delete(rep.id),
        Err(ReportError::NotFound)
    ));
}

#[test]
fn a_later_holder_of_a_name_inherits_no_report() {
    let mut r = reg_with(&["Rider", "Pal"]);
    let me = r.profile("rider").unwrap().unwrap();
    r.report_file(&me, "Pal", "hate", "", T0).unwrap();
    // The owner resets the reporter: its filed reports go too.
    r.reset("Rider", T0).unwrap();
    assert!(r.reports("all").unwrap().unwrap().is_empty());
    let pal = r.profile("pal").unwrap().unwrap();
    let later = sign_in(&mut r, "Rider", "ip", T0 + 5);
    let rep = r.report_file(&pal, "Rider", "other", "", T0 + 6).unwrap();
    assert_eq!(
        rep.reported_created,
        u64::try_from((T0 + 5) / 1000).unwrap()
    );
    assert!(r.report_open(&later).unwrap().is_none());
}

/// A file of the PIN days: its PIN profiles go as a self delete does.
#[test]
fn an_old_file_loses_its_pin_profiles() {
    let dir = folder("v3");
    let path = dir.join("registry.sqlite");
    let c = rusqlite::Connection::open(&path).unwrap();
    c.execute_batch(include_str!("fixtures/schema-v3.sql"))
        .unwrap();
    c.execute_batch(
        "PRAGMA user_version = 3;
         INSERT INTO profile (name_key, gamertag, pin_hash, pepper_id, seeded, created_ms, last_seen_ms)
           VALUES ('synthone', 'SynthOne', 'h1', 1, 1, 1000, 1000),
                  ('synthtwo', 'SynthTwo', 'h2', 1, 0, 2000, 2000);
         INSERT INTO profile_game (name_key, game, xuid, profile_id) VALUES
           ('synthone', 'fh2', 2533270000000001, 'p1'), ('synthone', 'fm5', 2533270000000001, 'p1'),
           ('synthtwo', 'fh2', 2535200000000001, 'p2'), ('synthtwo', 'fm5', 2535200000000002, 'p3');
         INSERT INTO friend_edge (lo, hi, since_ms) VALUES ('synthone', 'synthtwo', 5);
         INSERT INTO pin_handout (xuid, pin_sealed) VALUES (2533270000000001, x'00');",
    )
    .unwrap();
    drop(c);
    let mut r = Registry::open(&path).unwrap();
    assert_eq!(r.schema_version().unwrap(), fi_registry::SCHEMA_VERSION);
    assert_eq!(r.count().unwrap(), 0);
    assert_eq!(
        r.retired_xuids().unwrap(),
        [2533270000000001, 2535200000000001, 2535200000000002]
    );
    let p = sign_in(&mut r, "SynthOne", "ip", T0);
    assert!(p.ids.iter().all(|g| !r.is_retired(g.xuid).unwrap()));
    drop(r);
    let r = Registry::open(&path).unwrap();
    assert_eq!(r.profile("synthone").unwrap().unwrap().ids, p.ids);
    drop(r);
    std::fs::remove_dir_all(&dir).unwrap();
}

/// The periodic checkpoint never waits (PASSIVE; M2 review): a reader of another connection on
/// an old snapshot (a backup, the owner's CLI) does not hold the registry's lock for the busy
/// timeout. The stop's TRUNCATE waits only `STOP_CHECKPOINT_WAIT`, and empties the WAL once
/// nobody reads.
#[test]
fn a_checkpoint_never_waits_for_another_reader() {
    let dir = folder("ckpt");
    let path = dir.join("registry.sqlite");
    let mut r = Registry::open(&path).unwrap();
    sign_in(&mut r, "Keeper", "ip-a", T0);
    // Another connection holds a snapshot from before the next write.
    let other = rusqlite::Connection::open(&path).unwrap();
    other.execute_batch("BEGIN").unwrap();
    let _: i64 = other
        .query_row("SELECT count(*) FROM sqlite_master", [], |row| row.get(0))
        .unwrap();
    sign_in(&mut r, "Other", "ip-b", T0 + 1);
    let t = Instant::now();
    r.checkpoint().unwrap();
    assert!(
        t.elapsed() < Duration::from_millis(500),
        "the periodic checkpoint waited {:?}",
        t.elapsed()
    );
    let t = Instant::now();
    let _ = r.checkpoint_truncate();
    assert!(
        t.elapsed() < Registry::STOP_CHECKPOINT_WAIT + Duration::from_millis(500),
        "the stop's checkpoint waited {:?}",
        t.elapsed()
    );
    other.execute_batch("COMMIT").unwrap();
    drop(other);
    r.checkpoint_truncate().unwrap();
    let wal = std::fs::metadata(dir.join("registry.sqlite-wal")).map_or(0, |m| m.len());
    assert_eq!(wal, 0, "the stop's checkpoint empties the WAL");
    assert_eq!(r.count().unwrap(), 2);
    drop(r);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn windows_count_and_shed() {
    use fi_registry::limits::Window;
    let mut w = Window::new(3, 60);
    for i in 0..3 {
        assert!(w.take("k", T0 + i).is_ok());
    }
    let wait = w.take("k", T0 + 10).unwrap_err();
    assert!((59..=60).contains(&wait), "{wait}");
    assert!(w.take("other", T0).is_ok());
    assert!(
        w.take("k", T0 + 60_001).is_ok(),
        "the oldest left the window"
    );
}
