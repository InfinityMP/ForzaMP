//! OD-253 B1k/B1l (CR-S146): production gives an account one XUID for every game; the seed keeps
//! it, so one name holds the same XUID (and profile id) in FH2 and FM5. A duplicate across two
//! accounts still refuses the import. `reset` retires the shared pair once and deletes the
//! name's `pin_handout` row. Synthetic ids only.

use fi_registry::Registry;
use fi_registry::handout::{HandoutKey, HandoutSink};
use fi_registry::secrets::Peppers;
use fi_registry::seed::{self, SeedError, SeedExport};
use serde_json::{Value, json};

const NOW: i64 = 1_795_000_000_000;
const SHARED: u64 = 2_533_270_000_000_011;
const PID: &str = "0b6f4f0e-6b52-4a77-9a5b-5c1f0b0e8f21";

fn export(profiles: Value) -> SeedExport {
    serde_json::from_value(json!({"version": 1, "profiles": profiles, "friendships": []})).unwrap()
}

fn import(r: &mut Registry, e: &SeedExport) -> Result<HandoutSink, SeedError> {
    let mut sink = HandoutSink::new(HandoutKey::new([0x44; 32]));
    seed::import(r, e, &Peppers::single([7; 32]), &mut sink, NOW).map(|_| sink)
}

#[test]
fn one_account_may_share_its_xuid_and_profile_id_across_games() {
    let mut r = Registry::open_in_memory().unwrap();
    assert_eq!(r.schema_version().unwrap(), fi_registry::SCHEMA_VERSION);
    let e = export(json!([
        {"accountId": "a1", "gamertag": "SyntheticShare", "createdAtMs": 1,
         "fh2Xuid": SHARED.to_string(), "fh2ProfileId": PID,
         "fm5Xuid": SHARED.to_string(), "fm5ProfileId": PID},
        {"accountId": "a2", "gamertag": "SyntheticSplit", "createdAtMs": 2,
         "fh2Xuid": "2533270000000012", "fm5Xuid": "2533270000000013"}
    ]));
    let sink = import(&mut r, &e).unwrap();
    r.put_handouts(sink.rows()).unwrap();
    let p = r.profile_by_xuid(SHARED).unwrap().unwrap();
    assert_eq!(p.gamertag, "SyntheticShare");
    let fh2 = p.game("fh2").unwrap();
    let fm5 = p.game("fm5").unwrap();
    assert_eq!((fh2.xuid, fm5.xuid), (SHARED, SHARED));
    assert_eq!(
        (fh2.profile_id.as_str(), fm5.profile_id.as_str()),
        (PID, PID)
    );
    assert_eq!(
        r.profile_by_xuid(2_533_270_000_000_013)
            .unwrap()
            .unwrap()
            .gamertag,
        "SyntheticSplit"
    );
    // A registration never takes the shared ids (minted ids stay distinct per game).
    let fresh = r
        .register(
            "FreshOne",
            &fi_registry::pin::hash(&Peppers::single([7; 32]), "482913").unwrap(),
            "ip",
            NOW,
        )
        .unwrap();
    assert_ne!(
        fresh.game("fh2").unwrap().xuid,
        fresh.game("fm5").unwrap().xuid
    );
    // Reset retires the shared pair once and deletes the handout row in the same transaction.
    assert!(r.handout(SHARED).unwrap().is_some());
    r.reset("SyntheticShare", NOW + 1).unwrap().unwrap();
    assert!(r.profile_by_xuid(SHARED).unwrap().is_none());
    assert!(r.is_retired(SHARED).unwrap());
    assert!(r.handout(SHARED).unwrap().is_none());
    assert!(r.handout(2_533_270_000_000_012).unwrap().is_some());
}

#[test]
fn a_duplicate_across_accounts_still_refuses_the_whole_import() {
    for (second, why) in [
        (
            json!({"accountId": "a2", "gamertag": "SyntheticTwo", "createdAtMs": 2,
                "fh2Xuid": SHARED.to_string()}),
            "same FH2 xuid",
        ),
        (
            json!({"accountId": "a2", "gamertag": "SyntheticTwo", "createdAtMs": 2,
                "fh2Xuid": "2533270000000022", "fm5Xuid": SHARED.to_string()}),
            "another account's xuid as FM5",
        ),
        (
            json!({"accountId": "a2", "gamertag": "SyntheticTwo", "createdAtMs": 2,
                "fh2Xuid": "2533270000000022", "fh2ProfileId": PID}),
            "another account's profile id",
        ),
    ] {
        let mut r = Registry::open_in_memory().unwrap();
        let e = export(json!([
            {"accountId": "a1", "gamertag": "SyntheticOne", "createdAtMs": 1,
             "fh2Xuid": SHARED.to_string(), "fh2ProfileId": PID,
             "fm5Xuid": SHARED.to_string()},
            second
        ]));
        assert!(
            matches!(import(&mut r, &e), Err(SeedError::DuplicateId(_))),
            "{why}"
        );
        assert!(
            r.profile_by_xuid(SHARED).unwrap().is_none(),
            "{why}: nothing written"
        );
    }
}

#[test]
fn a_v3_registry_file_reopens_with_its_rows() {
    let dir = std::env::temp_dir().join(format!("fi-registry-v3-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("registry.sqlite");
    let _ = std::fs::remove_file(&path);
    {
        let mut r = Registry::open(&path).unwrap();
        r.register(
            "OldName",
            &fi_registry::pin::hash(&Peppers::single([7; 32]), "482913").unwrap(),
            "ip",
            NOW,
        )
        .unwrap();
    }
    let r = Registry::open(&path).unwrap();
    assert_eq!(r.schema_version().unwrap(), fi_registry::SCHEMA_VERSION);
    assert!(r.profile_by_name("OldName").unwrap().is_some());
    let _ = std::fs::remove_dir_all(&dir);
}
