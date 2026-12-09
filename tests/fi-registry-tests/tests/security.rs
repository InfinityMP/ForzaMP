//! OD-253 B1b: fi-registry regressions of the B1 security review (docs/server/REVIEW_LOG.md):
//! the attempt reserved in the gate (#1), the PIN compare-and-swap (#5), the seed's PINs only
//! after the commit (#10), and limiters that fail closed instead of evicting live keys (#12).
//! Synthetic names only.

use fi_protocol::registry::LOCK_AFTER_FAILURES;
use fi_registry::limits::{MAX_KEYS, Window};
use fi_registry::pin::{self, StoredPin};
use fi_registry::secrets::Peppers;
use fi_registry::seed::{self, PinSink, SeedError, SeedExport};
use fi_registry::{LockScope, Registry, VerifyRefusal};
use serde_json::json;
use std::sync::OnceLock;

const T0: i64 = 1_795_000_000_000;

fn peppers() -> Peppers {
    Peppers::single([7; 32])
}

fn stored() -> StoredPin {
    static S: OnceLock<StoredPin> = OnceLock::new();
    S.get_or_init(|| pin::hash(&peppers(), "482913").unwrap())
        .clone()
}

fn reg() -> Registry {
    let mut r = Registry::open_in_memory().unwrap();
    r.register("Rider", &stored(), "ip-home", T0).unwrap();
    r
}

#[test]
fn the_gate_reserves_each_attempt_so_the_pair_lock_holds_before_any_pin_is_checked() {
    let mut r = reg();
    // Five attempts begun and not yet settled (concurrent Argon2 runs): the sixth is refused.
    let mut left = Vec::new();
    for _ in 0..LOCK_AFTER_FAILURES {
        left.push(
            r.verify_begin("Rider", "ip-x", None, T0)
                .unwrap()
                .attempts_left,
        );
    }
    assert_eq!(left, vec![4, 3, 2, 1, 0]);
    match r.verify_begin("Rider", "ip-x", None, T0) {
        Err(VerifyRefusal::Locked { scope, .. }) => assert_eq!(scope, LockScope::Pair),
        other => panic!("{other:?}"),
    }
    // Another address is untouched.
    let a = r.verify_begin("Rider", "ip-home", None, T0).unwrap();
    // A correct PIN releases its reservation: the name's hour loses that instant and the pair
    // resets.
    r.verify_settle_ok(&a, "ip-home", T0).unwrap();
    let again = r.verify_begin("Rider", "ip-home", None, T0).unwrap();
    assert_eq!(again.attempts_left, LOCK_AFTER_FAILURES - 1);
}

#[test]
fn a_backoff_window_admits_exactly_one_reserved_attempt_from_an_unknown_address() {
    let mut r = reg();
    for i in 0..21 {
        r.verify_wrong("rider", &format!("h{i}"), T0).unwrap();
    }
    let later = T0 + 61_000;
    let first = r.verify_begin("Rider", "ip-new-1", None, later);
    assert!(first.is_ok(), "{first:?}");
    for i in 2..6 {
        match r.verify_begin("Rider", &format!("ip-new-{i}"), None, later) {
            Err(VerifyRefusal::Locked { scope, .. }) => assert_eq!(scope, LockScope::Name),
            other => panic!("{other:?}"),
        }
    }
    // A known address is exempt from the name backoff.
    assert!(r.verify_begin("Rider", "ip-home", None, later).is_ok());
}

#[test]
fn set_pin_if_is_a_compare_and_swap() {
    let mut r = reg();
    let a = pin::hash(&peppers(), "730914").unwrap();
    let b = pin::hash(&peppers(), "730915").unwrap();
    assert!(r.set_pin_if("rider", &stored(), &a).unwrap());
    // The second change verified against the old hash: it loses.
    assert!(!r.set_pin_if("rider", &stored(), &b).unwrap());
    let (_, now) = r.verify_gate("Rider", "ip-home", None, T0).unwrap();
    assert_eq!(now, a);
}

struct Failing(usize, Vec<bool>);

impl PinSink for Failing {
    fn minted(&mut self, xuid: u64, _gamertag: &str, _pin: &str) -> Result<(), String> {
        self.0 += 1;
        self.1.push(xuid > 0);
        Err("sink down".into())
    }
}

fn export(xuid2: &str) -> SeedExport {
    serde_json::from_value(json!({
        "version": 1,
        "profiles": [
            {"accountId": "acc-1", "gamertag": "SyntheticOne", "createdAtMs": 1000,
             "fh2Xuid": "2533270000000001"},
            {"accountId": "acc-2", "gamertag": "SyntheticTwo", "createdAtMs": 2000,
             "fh2Xuid": xuid2}
        ],
        "friendships": []
    }))
    .unwrap()
}

#[test]
fn the_seed_hands_pins_out_only_after_its_commit() {
    // A refused import never reaches the sink.
    let mut r = Registry::open_in_memory().unwrap();
    let mut sink = Failing(0, Vec::new());
    let err = seed::import(
        &mut r,
        &export("2535200000000009"),
        &peppers(),
        &mut sink,
        T0,
    )
    .unwrap_err();
    assert!(matches!(err, SeedError::XuidAboveFloor(_)), "{err:?}");
    assert_eq!((sink.0, r.count().unwrap()), (0, 0));
    // A committed import calls the sink after the names exist: a sink failure is reported with
    // the names imported (the handout step re-runs; nothing was handed out for a missing name).
    let err = seed::import(
        &mut r,
        &export("2533270000000002"),
        &peppers(),
        &mut sink,
        T0,
    )
    .unwrap_err();
    assert!(matches!(err, SeedError::Sink(_)), "{err:?}");
    assert_eq!((sink.0, r.count().unwrap()), (1, 2));
}

#[test]
fn a_full_limiter_fails_closed_and_never_evicts_a_live_key() {
    let mut w = Window::new(1, 60);
    w.take("victim", T0).unwrap();
    for i in 0..MAX_KEYS - 1 {
        w.hit(&format!("k{i}"), T0);
    }
    assert_eq!(w.len(), MAX_KEYS);
    // A new key is refused while every key is live; the victim's counter survives.
    assert!(w.exceeded("newcomer", T0 + 1).is_some());
    w.hit("newcomer", T0 + 1);
    assert_eq!(w.len(), MAX_KEYS);
    assert!(w.take("victim", T0 + 2).is_err());
    // Once the window passes, expired keys are shed and new keys get in.
    assert!(w.take("newcomer", T0 + 61_000).is_ok());
    assert_eq!(w.len(), 1);
}
