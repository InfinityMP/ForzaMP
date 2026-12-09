//! fi-registry for SEAT_API.md (CR-S148..S152): the v3 → v4 migration keeps every row, consent,
//! self delete (ids retired, handout and filed reports gone, only the checked row), reports (one
//! open, 90-day sweep, a later holder of a name inherits nothing), friend caps and accept, and the
//! name rule at 15/16 characters. Synthetic names only.

use fi_protocol::seat::{FRIENDS_MAX, PENDING_OUT_MAX};
use fi_registry::pin::{self, StoredPin};
use fi_registry::report::ReportError;
use fi_registry::secrets::Peppers;
use fi_registry::{FriendError, FriendState, RegisterError, Registry, Relation};
use std::sync::OnceLock;

const T0: i64 = 1_795_000_000_000;
const DAY: i64 = 86_400_000;

fn stored() -> StoredPin {
    static S: OnceLock<StoredPin> = OnceLock::new();
    S.get_or_init(|| pin::hash(&Peppers::single([7; 32]), "482913").unwrap())
        .clone()
}

fn reg_with(names: &[&str]) -> Registry {
    let mut r = Registry::open_in_memory().unwrap();
    for n in names {
        r.register(n, &stored(), "ip-a", T0).unwrap();
    }
    r
}

#[test]
fn a_v3_file_migrates_to_v4_and_keeps_every_row_without_consent() {
    let dir = std::env::temp_dir().join(format!("fi-registry-v3-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("registry.sqlite");
    {
        let c = rusqlite::Connection::open(&path).unwrap();
        c.execute_batch(include_str!("fixtures/schema-v3.sql"))
            .unwrap();
        c.execute_batch(
            "PRAGMA user_version = 3;
             INSERT INTO profile (name_key, gamertag, pin_hash, pepper_id, seeded, created_ms, last_seen_ms)
               VALUES ('synthone', 'SynthOne', 'h1', 1, 1, 1000, 1000),
                      ('synthtwo', 'SynthTwo', 'h2', 1, 0, 2000, 2000),
                      ('~2533270000000099', '', 'h3', 1, 1, 3000, 3000);
             INSERT INTO profile_game (name_key, game, xuid, profile_id) VALUES
               ('synthone', 'fh2', 2533270000000001, 'p1'), ('synthone', 'fm5', 2533270000000001, 'p1'),
               ('synthtwo', 'fh2', 2535200000000001, 'p2'), ('synthtwo', 'fm5', 2535200000000002, 'p3');
             INSERT INTO friend_edge (lo, hi, since_ms) VALUES ('synthone', 'synthtwo', 5);
             INSERT INTO pin_handout (xuid, pin_sealed) VALUES (2533270000000001, x'00');",
        )
        .unwrap();
    }
    let r = Registry::open(&path).unwrap();
    assert_eq!(r.schema_version().unwrap(), fi_registry::SCHEMA_VERSION);
    assert_eq!(r.count().unwrap(), 3);
    let one = r.profile("synthone").unwrap().unwrap();
    assert_eq!(
        one.privacy_version, None,
        "seeded profiles start without consent"
    );
    assert!(one.seeded && one.ids.len() == 3);
    assert!(r.are_friends("synthone", "synthtwo").unwrap());
    assert!(
        r.named("~2533270000000099").unwrap().is_none(),
        "nameless: found by no name"
    );
    assert_eq!(r.reports("all").unwrap().unwrap().len(), 0);
    drop(r);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn consent_is_stored_withdrawn_and_cleared_by_reregistration() {
    let mut r = reg_with(&["Rider"]);
    assert!(r.set_privacy("rider", Some("v1"), T0).unwrap());
    assert_eq!(
        r.profile("rider")
            .unwrap()
            .unwrap()
            .privacy_version
            .as_deref(),
        Some("v1")
    );
    assert!(r.set_privacy("rider", None, T0).unwrap());
    assert_eq!(r.profile("rider").unwrap().unwrap().privacy_version, None);
    assert!(!r.set_privacy("nobody", Some("v1"), T0).unwrap());
    r.set_privacy("rider", Some("v1"), T0).unwrap();
    let phc = r.pin_hash("rider").unwrap().unwrap();
    r.self_delete("rider", &phc, T0).unwrap().unwrap();
    r.register("RIDER", &stored(), "ip-b", T0 + 1).unwrap();
    assert_eq!(r.profile("rider").unwrap().unwrap().privacy_version, None);
}

#[test]
fn self_delete_erases_only_the_checked_row_and_retires_its_ids() {
    let mut r = reg_with(&["Rider", "Pal", "Third"]);
    r.friend_add("rider", "Pal", T0).unwrap();
    r.friend_add("pal", "Rider", T0).unwrap();
    r.friend_add("rider", "Third", T0).unwrap();
    let me = r.profile("rider").unwrap().unwrap();
    r.report_file(&me, "Pal", "harassment", "", T0).unwrap();
    let about_me = r.profile("third").unwrap().unwrap();
    r.report_file(&about_me, "Rider", "other", "x", T0).unwrap();
    // A hash that is not the row's erases nothing.
    assert!(
        r.self_delete("rider", "$argon2id$other", T0)
            .unwrap()
            .is_none()
    );
    assert!(r.profile("rider").unwrap().is_some());
    let phc = r.pin_hash("rider").unwrap().unwrap();
    let gone = r.self_delete("rider", &phc, T0 + 9).unwrap().unwrap();
    assert!(r.profile("rider").unwrap().is_none());
    for g in &gone.ids {
        assert!(r.is_retired(g.xuid).unwrap(), "{}", g.game);
    }
    assert!(!r.are_friends("pal", "rider").unwrap());
    assert_eq!(r.relation("third", "rider").unwrap(), Relation::None);
    let all = r.reports("all").unwrap().unwrap();
    assert_eq!(all.len(), 1, "the reports it filed go; one about it stays");
    assert_eq!(all[0].reported, "Rider");
    // The name is free at once and the new holder gets new ids.
    let again = r.register("Rider", &stored(), "ip-c", T0 + 10).unwrap();
    assert!(
        again
            .ids
            .iter()
            .all(|g| gone.ids.iter().all(|o| o.xuid != g.xuid))
    );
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
    r.report_file(&pal, "Pal", "hate", "", T0).ok();
    r.register("Rider", &stored(), "ip", T0 + 5).unwrap();
    let later = r.profile("rider").unwrap().unwrap();
    let rep = r.report_file(&pal, "Rider", "other", "", T0 + 6).unwrap();
    assert_eq!(
        rep.reported_created,
        u64::try_from((T0 + 5) / 1000).unwrap()
    );
    assert!(r.report_open(&later).unwrap().is_none());
}

#[test]
fn friend_requests_pending_accept_and_caps() {
    let mut r = reg_with(&["Ann", "Bob", "Cid"]);
    assert_eq!(
        r.friend_add("ann", "Bob", T0).unwrap().state,
        FriendState::Outgoing
    );
    assert!(matches!(
        r.friend_add("ann", "bob", T0),
        Err(FriendError::Pending)
    ));
    assert!(matches!(
        r.friend_accept("ann", "Bob", T0),
        Err(FriendError::RequestNotFound)
    ));
    assert!(matches!(
        r.friend_accept("bob", "Cid", T0),
        Err(FriendError::RequestNotFound)
    ));
    assert_eq!(r.friend_accept("bob", "ANN", T0).unwrap().gamertag, "Ann");
    assert!(r.are_friends("ann", "bob").unwrap());
    assert!(matches!(
        r.friend_add("bob", "Ann", T0),
        Err(FriendError::Exists)
    ));
    assert_eq!(
        r.friend_remove("cid", "ann").unwrap(),
        Relation::None,
        "idempotent"
    );
    // A nameless key is no name.
    assert!(matches!(
        r.friend_add("ann", "~1", T0),
        Err(FriendError::Unknown)
    ));
    assert_eq!(FRIENDS_MAX, 100);
    assert_eq!(PENDING_OUT_MAX, 50);
}

#[test]
fn a_full_friend_list_refuses_requests_and_accepts() {
    let names: Vec<String> = (0..=FRIENDS_MAX + 1).map(|i| format!("F{i}")).collect();
    let refs: Vec<&str> = names.iter().map(String::as_str).collect();
    let mut r = reg_with(&refs);
    for n in &names[1..=FRIENDS_MAX] {
        r.friend_add("f0", n, T0).unwrap();
        r.friend_accept(&n.to_ascii_lowercase(), "F0", T0).unwrap();
    }
    let last = &names[FRIENDS_MAX + 1];
    assert!(matches!(
        r.friend_add("f0", last, T0),
        Err(FriendError::Limit {
            limit: "friends",
            max: 100
        })
    ));
    r.friend_add(&last.to_ascii_lowercase(), "F0", T0).unwrap();
    assert!(matches!(
        r.friend_accept("f0", last, T0),
        Err(FriendError::Limit {
            limit: "friends",
            ..
        })
    ));
}

#[test]
fn names_are_15_letters_or_digits_and_restore_pins_any_six_digits() {
    let r = reg_with(&[]);
    assert!(r.check_new(&"a".repeat(15), None).is_ok());
    assert!(matches!(
        r.check_new(&"a".repeat(16), None),
        Err(RegisterError::NameInvalid("length"))
    ));
    assert!(matches!(
        r.check_new("a_b", None),
        Err(RegisterError::NameInvalid("charset"))
    ));
    assert!(matches!(
        r.check_new("ab-c", None),
        Err(RegisterError::NameInvalid("charset"))
    ));
    assert!(r.check_new("Ab", Some("000000")).is_ok());
    assert!(matches!(
        r.check_new("Ab", Some("1234567")),
        Err(RegisterError::PinInvalid)
    ));
    assert!(matches!(
        r.check_new("Ab", Some("12345a")),
        Err(RegisterError::PinInvalid)
    ));
}

#[test]
fn self_delete_gate_skips_bans() {
    let mut r = reg_with(&["Rider"]);
    r.ban("Rider", false, T0).unwrap();
    assert!(r.verify_begin("Rider", "ip-a", None, T0).is_err());
    let a = r.verify_begin_erasure("Rider", "ip-a", None, T0).unwrap();
    assert_eq!(a.profile.key, "rider");
}
