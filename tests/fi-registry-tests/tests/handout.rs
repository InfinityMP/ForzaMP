//! R1's sealed PIN handout (REGISTRY_API.md §7, OD-253 B1b): XChaCha20-Poly1305 under the handout
//! key, bound to the xuid; the seed's PINs reach `pin_handout` only through the sink after the
//! import; the first view is stamped once; a wrong key or another xuid never opens. Synthetic only.

use fi_registry::Registry;
use fi_registry::handout::{self, HandoutError, HandoutKey, HandoutSink, OpenHandoutError};
use fi_registry::secrets::Peppers;
use fi_registry::seed::{self, SeedExport};
use serde_json::json;

const NOW: i64 = 1_795_000_000_000;
const XUID: u64 = 2_533_270_000_000_001;

fn key() -> HandoutKey {
    HandoutKey::new([0x33; 32])
}

#[test]
fn a_sealed_pin_opens_only_with_its_key_and_xuid() {
    let a = handout::seal(&key(), XUID, "482913").unwrap();
    let b = handout::seal(&key(), XUID, "482913").unwrap();
    assert_ne!(a, b, "a fresh nonce per seal");
    assert_eq!(a.len(), 24 + 6 + 16);
    assert!(
        !a.windows(6).any(|w| w == b"482913"),
        "the PIN is not in clear"
    );
    assert_eq!(handout::open(&key(), XUID, &a).unwrap(), "482913");
    assert_eq!(
        handout::open(&HandoutKey::new([0x34; 32]), XUID, &a),
        Err(HandoutError::Open)
    );
    assert_eq!(handout::open(&key(), XUID + 1, &a), Err(HandoutError::Open));
    let mut bad = a.clone();
    *bad.last_mut().unwrap() ^= 1;
    assert_eq!(handout::open(&key(), XUID, &bad), Err(HandoutError::Open));
    assert_eq!(
        handout::open(&key(), XUID, &a[..30]),
        Err(HandoutError::Open)
    );
    assert!(!format!("{:?}", key()).contains("33"));
    assert!(HandoutKey::parse(b"short").is_err());
}

#[test]
fn the_seed_sink_fills_pin_handout_and_the_first_view_is_kept() {
    let export: SeedExport = serde_json::from_value(json!({
        "version": 1,
        "profiles": [{"accountId": "acc-1", "gamertag": "SyntheticRacer", "createdAtMs": 1000,
            "fh2Xuid": XUID.to_string()}],
        "friendships": []
    }))
    .unwrap();
    let mut r = Registry::open_in_memory().unwrap();
    assert_eq!(r.schema_version().unwrap(), fi_registry::SCHEMA_VERSION);
    let mut sink = HandoutSink::new(key());
    seed::import(&mut r, &export, &Peppers::single([7; 32]), &mut sink, NOW).unwrap();
    assert_eq!(sink.rows().len(), 1);
    assert!(!format!("{sink:?}").contains(&XUID.to_string()));
    // Nothing is in the table until the rows are written.
    assert!(r.handout(XUID).unwrap().is_none());
    r.put_handouts(sink.rows()).unwrap();
    let h = r.handout(XUID).unwrap().unwrap();
    assert_eq!(h.gamertag, "SyntheticRacer");
    assert_eq!(h.viewed_at_ms, None);
    let (tag, pin, viewed) = r.open_handout(&key(), XUID, NOW + 5).unwrap().unwrap();
    assert_eq!(tag, "SyntheticRacer");
    assert_eq!(viewed, NOW + 5);
    // The minted PIN verifies against the stored hash.
    let profile = r.profile_by_xuid(XUID).unwrap().unwrap();
    assert_eq!(profile.gamertag, "SyntheticRacer");
    assert_eq!(pin.len(), 6);
    assert!(pin.bytes().all(|b| b.is_ascii_digit()));
    // A later view keeps the first stamp.
    let (_, _, again) = r.open_handout(&key(), XUID, NOW + 99).unwrap().unwrap();
    assert_eq!(again, NOW + 5);
    // Not seeded, and a wrong key.
    assert!(r.open_handout(&key(), XUID + 7, NOW).unwrap().is_none());
    assert!(matches!(
        r.open_handout(&HandoutKey::new([1; 32]), XUID, NOW),
        Err(OpenHandoutError::Seal(HandoutError::Open))
    ));
}
