//! fi-registry: PIN hashing and the equal-work verify, ip_hash, names and XUIDs, the (name,
//! ip_hash) lock, the name backoff, the global hour, bans and resets, friends, persistence.
//! Synthetic names only (REGISTRY_API.md; OD-253 B1).

use fi_protocol::registry::{GAMES, REGISTRY_FLOOR};
use fi_registry::pin::{self, StoredPin};
use fi_registry::secrets::{IpHashKey, Peppers};
use fi_registry::{
    FriendError, FriendState, LockScope, RegisterError, Registry, Relation, VerifyRefusal,
};
use std::net::IpAddr;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

const T0: i64 = 1_795_000_000_000;
const MIN: i64 = 60_000;

fn peppers() -> Peppers {
    Peppers::single([7; 32])
}

/// One hash reused by tests that need many names (Argon2 is slow on purpose).
fn stored() -> StoredPin {
    static S: OnceLock<StoredPin> = OnceLock::new();
    S.get_or_init(|| pin::hash(&peppers(), "482913").unwrap())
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
fn pins_are_peppered_argon2id_and_never_stored_plain() {
    let p = peppers();
    let s = pin::hash(&p, "482913").unwrap();
    assert!(
        s.phc.starts_with("$argon2id$v=19$m=19456,t=2,p=1$"),
        "{}",
        s.phc
    );
    assert!(!s.phc.contains("482913"));
    assert!(!format!("{s:?}").contains("argon2"));
    assert!(pin::verify(&p, "482913", &s));
    assert!(!pin::verify(&p, "482914", &s));
    // Another pepper never matches: a stolen database alone is not enough.
    assert!(!pin::verify(&Peppers::single([8; 32]), "482913", &s));
    // A ring keeps the old pepper valid and asks for a re-hash.
    let ring = Peppers::ring(vec![(2, [8; 32]), (1, [7; 32])]).unwrap();
    assert!(pin::verify(&ring, "482913", &s));
    assert!(pin::needs_rehash(&ring, s.pepper_id));
    assert!(!format!("{ring:?}").contains('7'));
    assert!(!pin::verify_unknown(&p, "482913"));
}

#[test]
fn unknown_names_spend_the_same_argon2_work() {
    let p = peppers();
    let s = pin::hash(&p, "482913").unwrap();
    let time = |f: &dyn Fn()| {
        let mut v: Vec<Duration> = (0..5)
            .map(|_| {
                let t = Instant::now();
                f();
                t.elapsed()
            })
            .collect();
        v.sort();
        v[2]
    };
    let wrong = time(&|| assert!(!pin::verify(&p, "111112", &s)));
    let unknown = time(&|| assert!(!pin::verify_unknown(&p, "111112")));
    let ratio = unknown.as_secs_f64() / wrong.as_secs_f64();
    assert!(
        (0.5..2.0).contains(&ratio),
        "wrong {wrong:?} unknown {unknown:?}"
    );
    // And it is real Argon2 work, not a no-op.
    assert!(unknown > Duration::from_millis(2), "{unknown:?}");
}

#[test]
fn minted_pins_pass_the_rule() {
    for _ in 0..200 {
        let p = pin::mint().unwrap();
        assert_eq!(fi_protocol::registry::pin_rule(&p), None, "{p}");
    }
}

#[test]
fn ip_hash_is_keyed_and_prefix_bound() {
    let k = IpHashKey::new([1; 32]);
    let other = IpHashKey::new([2; 32]);
    let v4: IpAddr = "198.51.100.7".parse().unwrap();
    let h = fi_registry::ip_hash(&k, v4);
    assert_eq!(h.len(), 64);
    assert!(h.bytes().all(|b| b.is_ascii_hexdigit()));
    assert!(!h.contains("198"));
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
    let b64 = fi_registry_b64(&[3; 32]);
    assert!(IpHashKey::parse(b64.as_bytes()).is_ok());
    assert!(IpHashKey::parse(b"short").is_err());
    let ring = format!(
        "2:{},1:{}",
        fi_registry_b64(&[4; 32]),
        fi_registry_b64(&[5; 32])
    );
    let p = Peppers::parse(ring.as_bytes()).unwrap();
    assert_eq!(p.current().0, 2);
    assert!(Peppers::parse(b"0:AAAA").is_err());
    let dir = std::env::temp_dir().join(format!("fi-registry-tests-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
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

fn fi_registry_b64(bytes: &[u8]) -> String {
    // Standard base64 without a dependency: 32 bytes only.
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(char::from(A[((n >> (18 - 6 * i)) & 63) as usize]));
            } else {
                out.push('=');
            }
        }
    }
    out
}

#[test]
fn registration_mints_stable_ids_per_game() {
    let mut r = Registry::open_in_memory().unwrap();
    let p = r.register("Rider7", &stored(), "ip-a", T0).unwrap();
    assert_eq!(p.key, "rider7");
    assert_eq!(p.gamertag, "Rider7");
    assert_eq!(p.ids.len(), GAMES.len());
    for (g, id) in GAMES.iter().zip(&p.ids) {
        assert_eq!(id.game, *g);
        assert!(id.xuid >= REGISTRY_FLOOR);
        assert!(uuid_like(&id.profile_id), "{}", id.profile_id);
    }
    assert_ne!(p.ids[0].xuid, p.ids[1].xuid);
    let q = r.register("Pal", &stored(), "ip-b", T0).unwrap();
    assert!(q.ids.iter().all(|i| {
        p.ids
            .iter()
            .all(|j| i.xuid != j.xuid && i.profile_id != j.profile_id)
    }));
    assert_eq!(
        r.profile_by_xuid(p.ids[1].xuid).unwrap().unwrap().key,
        "rider7"
    );
    // Case-insensitive uniqueness; reserved names; the 15-character rule.
    assert!(matches!(
        r.register("RIDER7", &stored(), "ip-c", T0),
        Err(RegisterError::Taken)
    ));
    assert!(matches!(
        r.check_new("rider7", None),
        Err(RegisterError::Taken)
    ));
    assert!(matches!(
        r.check_new("Admin", None),
        Err(RegisterError::Reserved)
    ));
    assert!(matches!(
        r.check_new("Official", Some("482913")),
        Err(RegisterError::Reserved)
    ));
    assert!(matches!(
        r.check_new(&"a".repeat(16), None),
        Err(RegisterError::NameInvalid("length"))
    ));
    assert!(matches!(
        r.check_new("7up", None),
        Err(RegisterError::NameInvalid("first_letter"))
    ));
    assert!(matches!(
        r.check_new("Good", Some("12345")),
        Err(RegisterError::PinInvalid)
    ));
    // SEAT_API.md §3.2: an incoming (restore) PIN is any 6 digits; the run rule is mint-only.
    assert!(r.check_new("Good", Some("123456")).is_ok());
    assert!(r.check_new("Good", Some("777777")).is_ok());
    assert!(r.check_new(&"a".repeat(15), None).is_ok());
    r.set_extra_reserved(vec!["Sponsor".into()]);
    assert!(matches!(
        r.check_new("sponsor", None),
        Err(RegisterError::Reserved)
    ));
    assert_eq!(r.named("RIDER7").unwrap().unwrap().gamertag, "Rider7");
    assert!(r.is_reserved("guest"));
    assert!(r.named("Newbie").unwrap().is_none());
}

fn uuid_like(s: &str) -> bool {
    s.len() == 36 && s.as_bytes()[14] == b'4'
}

#[test]
fn five_wrong_pins_lock_the_pair_only_and_locks_double() {
    let mut r = reg_with(&["Rider"]);
    let mut left = Vec::new();
    for i in 0..5 {
        r.verify_gate("Rider", "ip-x", None, T0 + i).unwrap();
        left.push(r.verify_wrong("rider", "ip-x", T0 + i).unwrap());
    }
    assert_eq!(left, [4, 3, 2, 1, 0]);
    match r.verify_gate("rider", "ip-x", None, T0 + 10) {
        Err(VerifyRefusal::Locked {
            retry_after_secs,
            scope,
        }) => {
            assert_eq!(scope, LockScope::Pair);
            assert!(
                (899..=900).contains(&retry_after_secs),
                "{retry_after_secs}"
            );
        }
        other => panic!("{other:?}"),
    }
    // The owner from another address is never refused by the pair lock.
    assert!(r.verify_gate("Rider", "ip-home", None, T0 + 10).is_ok());
    // After 15 minutes, five more lock for 30.
    let t1 = T0 + 15 * MIN + 1000;
    for i in 0..5 {
        r.verify_gate("Rider", "ip-x", None, t1 + i).unwrap();
        r.verify_wrong("rider", "ip-x", t1 + i).unwrap();
    }
    match r.verify_gate("rider", "ip-x", None, t1 + 10) {
        Err(VerifyRefusal::Locked {
            retry_after_secs, ..
        }) => assert!((1799..=1800).contains(&retry_after_secs)),
        other => panic!("{other:?}"),
    }
    // Persisted: a fresh check later still sees it; a correct PIN from the pair resets it.
    let t2 = t1 + 31 * MIN;
    r.verify_gate("Rider", "ip-x", None, t2).unwrap();
    r.verify_ok("rider", "ip-x", t2).unwrap();
    for i in 0..4 {
        assert_eq!(
            r.verify_wrong("rider", "ip-x", t2 + i).unwrap(),
            4 - u32::try_from(i).unwrap()
        );
    }
}

#[test]
fn the_name_backoff_spares_known_addresses() {
    let mut r = reg_with(&["Rider"]);
    r.verify_ok("rider", "ip-home", T0).unwrap();
    assert_eq!(r.known_ip_hashes("rider").unwrap(), ["ip-home", "ip-a"]);
    // 21 wrong PINs from 21 addresses (no pair reaches 5) put the name in backoff.
    for i in 0..21 {
        r.verify_wrong("rider", &format!("ip-{i}"), T0 + i).unwrap();
    }
    match r.verify_gate("Rider", "ip-new", None, T0 + 100) {
        Err(VerifyRefusal::Locked {
            scope: LockScope::Name,
            retry_after_secs,
        }) => {
            assert!(retry_after_secs <= 60);
        }
        other => panic!("{other:?}"),
    }
    assert!(
        r.verify_gate("Rider", "ip-home", None, T0 + 100).is_ok(),
        "known is exempt"
    );
    // One attempt per window, the window doubling: 60 s, then 120 s.
    let t = T0 + 61_000;
    assert!(r.verify_gate("Rider", "ip-new", None, t).is_ok());
    r.verify_wrong("rider", "ip-new", t).unwrap();
    match r.verify_gate("Rider", "ip-new2", None, t + 61_000) {
        Err(VerifyRefusal::Locked {
            scope: LockScope::Name,
            retry_after_secs,
        }) => {
            assert!((58..=60).contains(&retry_after_secs), "{retry_after_secs}");
        }
        other => panic!("{other:?}"),
    }
    // 24 h without a wrong PIN ends it; the owner's unlock does too.
    assert!(
        r.verify_gate("Rider", "ip-new", None, t + 86_400_001)
            .is_ok()
    );
    assert!(r.unlock("rider").unwrap());
    assert!(r.verify_gate("Rider", "ip-new", None, t + 1).is_ok());
}

#[test]
fn the_global_hour_admits_known_addresses_only() {
    let r = reg_with(&["Rider"]);
    assert!(matches!(
        r.verify_gate("Rider", "ip-x", Some(600), T0),
        Err(VerifyRefusal::Locked {
            scope: LockScope::Global,
            retry_after_secs: 600
        })
    ));
    assert!(r.verify_gate("Rider", "ip-a", Some(600), T0).is_ok());
    assert!(matches!(
        r.verify_gate("Nobody", "ip-a", None, T0),
        Err(VerifyRefusal::Unknown)
    ));
}

#[test]
fn bans_resets_and_retired_ids() {
    let mut r = reg_with(&["Rider", "Pal"]);
    r.verify_ok("rider", "ip-r", T0).unwrap();
    assert!(r.ban("RIDER", true, T0).unwrap().unwrap().banned);
    assert!(matches!(
        r.verify_gate("Rider", "ip-other", None, T0),
        Err(VerifyRefusal::Banned)
    ));
    assert!(r.ip_banned("ip-r").unwrap());
    assert!(matches!(
        r.register("Fresh", &stored(), "ip-r", T0),
        Err(RegisterError::Banned)
    ));
    assert!(matches!(
        r.verify_gate("Pal", "ip-r", None, T0),
        Err(VerifyRefusal::Banned)
    ));
    assert!(r.unban("rider").unwrap());
    assert!(!r.ip_banned("ip-r").unwrap());
    assert!(r.verify_gate("Rider", "ip-r", None, T0).is_ok());
    r.friend_add("rider", "Pal", T0).unwrap();
    r.friend_add("pal", "Rider", T0).unwrap();
    let old = r.reset("rider", T0).unwrap().unwrap();
    assert!(r.profile("rider").unwrap().is_none());
    assert!(
        r.friends("pal").unwrap().is_empty(),
        "edges go with the name"
    );
    for id in &old.ids {
        assert!(r.is_retired(id.xuid).unwrap());
    }
    let again = r.register("Rider", &stored(), "ip-z", T0).unwrap();
    assert!(again.ids.iter().all(|i| {
        old.ids
            .iter()
            .all(|o| o.xuid != i.xuid && o.profile_id != i.profile_id)
    }));
    assert!(r.ban("nobody", false, T0).unwrap().is_none());
}

#[test]
fn friends_request_accept_and_remove_from_either_side() {
    let mut r = reg_with(&["Ann", "Bob", "Cid"]);
    let a = r.friend_add("ann", "BOB", T0).unwrap();
    assert_eq!(a.state, FriendState::Outgoing);
    assert_eq!(r.relation("ann", "bob").unwrap(), Relation::Outgoing);
    assert_eq!(r.relation("bob", "ann").unwrap(), Relation::Incoming);
    assert!(matches!(
        r.friend_add("ann", "bob", T0),
        Err(FriendError::Pending)
    ));
    assert!(matches!(
        r.friend_add("ann", "ann", T0),
        Err(FriendError::SelfName)
    ));
    assert!(matches!(
        r.friend_add("ann", "nobody", T0),
        Err(FriendError::Unknown)
    ));
    let b = r.friend_add("bob", "Ann", T0 + 1).unwrap();
    assert_eq!(b.state, FriendState::Accepted);
    assert!(r.are_friends("ann", "bob").unwrap());
    assert!(matches!(
        r.friend_add("ann", "bob", T0),
        Err(FriendError::Exists)
    ));
    let list = r.friends("bob").unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(
        (list[0].other.gamertag.as_str(), list[0].state),
        ("Ann", FriendState::Accepted)
    );
    r.friend_add("cid", "ann", T0).unwrap();
    let states: Vec<_> = r.friends("ann").unwrap().iter().map(|f| f.state).collect();
    assert_eq!(states, [FriendState::Accepted, FriendState::Incoming]);
    // Either side removes; idempotent.
    assert_eq!(r.friend_remove("bob", "ann").unwrap(), Relation::Friends);
    assert_eq!(r.friend_remove("ann", "bob").unwrap(), Relation::None);
    assert_eq!(
        r.friend_remove("ann", "cid").unwrap(),
        Relation::Incoming,
        "decline"
    );
    assert!(r.friends("ann").unwrap().is_empty());
    // A banned name is unknown to friend requests.
    r.ban("cid", false, T0).unwrap();
    assert!(matches!(
        r.friend_add("ann", "cid", T0),
        Err(FriendError::Unknown)
    ));
}

#[test]
fn outgoing_requests_are_capped() {
    let names: Vec<String> = (0..52).map(|i| format!("N{i}")).collect();
    let refs: Vec<&str> = names.iter().map(String::as_str).collect();
    let mut r = reg_with(&refs);
    for n in &names[1..51] {
        r.friend_add("n0", n, T0).unwrap();
    }
    assert!(matches!(
        r.friend_add("n0", "N51", T0),
        Err(FriendError::Limit {
            limit: "outgoing",
            max: 50
        })
    ));
}

#[test]
fn the_registry_file_persists_and_migrates() {
    let dir = std::env::temp_dir().join(format!("fi-registry-file-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("registry.sqlite");
    {
        let mut r = Registry::open(&path).unwrap();
        assert_eq!(
            r.schema_version().unwrap(),
            6,
            "v2 pin_handout (B1b), v3 shared XUIDs (B1k), v4 consent and reports (CR-S152), v5 game sessions (CR-S157), v6 provider accounts"
        );
        r.register("Keeper", &stored(), "ip-a", T0).unwrap();
        for i in 0..5 {
            r.verify_wrong("keeper", "ip-x", T0 + i).unwrap();
        }
    }
    let r = Registry::open(&path).unwrap();
    assert_eq!(r.count().unwrap(), 1);
    assert!(
        matches!(
            r.verify_gate("Keeper", "ip-x", None, T0 + 10),
            Err(VerifyRefusal::Locked {
                scope: LockScope::Pair,
                ..
            })
        ),
        "the lock survives a restart"
    );
    drop(r);
    std::fs::remove_dir_all(&dir).unwrap();
}

/// The periodic checkpoint never waits (PASSIVE; M2 review): a reader of another connection on
/// an old snapshot (a backup, the owner's CLI) does not hold the registry's lock for the busy
/// timeout. The stop's TRUNCATE waits only `STOP_CHECKPOINT_WAIT`, and empties the WAL once
/// nobody reads.
#[test]
fn a_checkpoint_never_waits_for_another_reader() {
    let dir = std::env::temp_dir().join(format!("fi-registry-ckpt-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("registry.sqlite");
    let mut r = Registry::open(&path).unwrap();
    r.register("Keeper", &stored(), "ip-a", T0).unwrap();
    // Another connection holds a snapshot from before the next write.
    let other = rusqlite::Connection::open(&path).unwrap();
    other.execute_batch("BEGIN").unwrap();
    let _: i64 = other
        .query_row("SELECT count(*) FROM sqlite_master", [], |row| row.get(0))
        .unwrap();
    r.register("Other", &stored(), "ip-b", T0 + 1).unwrap();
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
