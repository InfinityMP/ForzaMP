//! The seed import from a synthetic export (REGISTRY_API.md §2.1, §2.2, §7): names cut to 15,
//! `Name2` on a clash (the oldest keeps the name), reserved names, ids kept, FM5 minted, the floor
//! refusal writes nothing, friend edges, PINs only to the sink. Synthetic names and XUIDs only.

use fi_registry::pin;
use fi_registry::secrets::Peppers;
use fi_registry::seed::{self, PinSink, SeedError, SeedExport};
use fi_registry::{Registry, Relation};
use serde_json::json;

const NOW: i64 = 1_795_000_000_000;

#[derive(Default)]
struct Sink(Vec<(u64, String, String)>);

impl PinSink for Sink {
    fn minted(&mut self, xuid: u64, gamertag: &str, pin: &str) -> Result<(), String> {
        self.0.push((xuid, gamertag.to_owned(), pin.to_owned()));
        Ok(())
    }
}

fn export() -> SeedExport {
    serde_json::from_value(json!({
        "version": 1,
        "profiles": [
            {"accountId": "acc-3", "gamertag": "SyntheticRacer2026", "createdAtMs": 3000,
             "fh2Xuid": "2533270000000003"},
            {"accountId": "acc-1", "gamertag": "SyntheticRacer2025", "createdAtMs": 1000,
             "fh2Xuid": "2533270000000001", "fh2ProfileId": "0b6f4f0e-6b52-4a77-9a5b-5c1f0b0e8f11",
             "fm5Xuid": "2533270000000101"},
            {"accountId": "acc-2", "gamertag": "Shorty", "createdAtMs": 2000,
             "fh2Xuid": "2533270000000002"},
            {"accountId": "acc-4", "gamertag": "Admin", "createdAtMs": 4000,
             "fh2Xuid": "2533270000000004"},
            {"accountId": "acc-5", "gamertag": "bad_name", "createdAtMs": 5000,
             "fh2Xuid": "2533270000000005"}
        ],
        "friendships": [
            {"a": "acc-1", "b": "acc-2"},
            {"a": "acc-2", "b": "acc-3"},
            {"a": "acc-1", "b": "acc-5"},
            {"a": "acc-1", "b": "acc-1"}
        ]
    }))
    .unwrap()
}

#[test]
fn a_synthetic_export_imports_with_the_clash_rule() {
    let peppers = Peppers::single([7; 32]);
    let mut r = Registry::open_in_memory().unwrap();
    let mut sink = Sink::default();
    let report = seed::import(&mut r, &export(), &peppers, &mut sink, NOW).unwrap();
    assert_eq!(report.imported, 4);
    assert_eq!(report.skipped, vec![("acc-5".to_owned(), "name")]);
    // acc-1 is the oldest: it keeps the cut name; acc-3 gets the lowest free NameN inside 15 characters.
    let first = r.profile_by_name("SyntheticRacer2").unwrap().unwrap();
    assert_eq!(first.gamertag, "SyntheticRacer2");
    assert_eq!(first.ids[0].xuid, 2_533_270_000_000_001);
    assert_eq!(
        first.ids[0].profile_id,
        "0b6f4f0e-6b52-4a77-9a5b-5c1f0b0e8f11"
    );
    assert_eq!(first.ids[1].xuid, 2_533_270_000_000_101, "FM5 kept");
    assert!(first.seeded);
    let second = r.profile_by_xuid(2_533_270_000_000_003).unwrap().unwrap();
    // "SyntheticRacer" + "2" is the taken cut name itself, so the lowest free is 3.
    assert_eq!(second.gamertag, "SyntheticRacer3");
    assert_eq!(second.gamertag.len(), 15);
    assert!(
        second.ids[1].xuid >= fi_protocol::registry::REGISTRY_FLOOR,
        "FM5 minted"
    );
    // A reserved production name is refused, never renamed (owner 2026-11-20): no gamertag.
    let nameless = r.profile_by_xuid(2_533_270_000_000_004).unwrap().unwrap();
    assert_eq!(nameless.gamertag, "");
    assert!(nameless.needs_name());
    assert_eq!(report.nameless, ["acc-4"]);
    assert!(r.profile_by_name("Admin2").unwrap().is_none());
    assert!(!first.needs_name());
    // Long names over 15 keep the Name2 rule.
    let mut renamed = report.renamed.clone();
    renamed.sort();
    assert_eq!(renamed, ["acc-1", "acc-3"]);
    // Edges between imported accounts only.
    assert_eq!((report.edges, report.edges_skipped), (2, 2));
    assert_eq!(r.relation(&first.key, "shorty").unwrap(), Relation::Friends);
    assert_eq!(
        r.relation(&second.key, "shorty").unwrap(),
        Relation::Friends
    );
    // One valid PIN per name, only in the sink; it verifies against the stored hash.
    assert_eq!(sink.0.len(), 4);
    for (xuid, name, plain) in sink.0.iter().filter(|(_, n, _)| !n.is_empty()) {
        assert_eq!(fi_protocol::registry::pin_rule(plain), None);
        let (p, stored) = r.verify_gate(name, "ip-a", None, NOW).unwrap();
        assert_eq!(p.ids[0].xuid, *xuid);
        assert!(pin::verify(&peppers, plain, &stored));
        assert!(!format!("{report:?}").contains(plain.as_str()));
    }
}

#[test]
fn a_xuid_at_the_floor_refuses_the_whole_import() {
    let mut e = export();
    e.profiles[2].fh2_xuid = fi_protocol::registry::REGISTRY_FLOOR.to_string();
    let mut r = Registry::open_in_memory().unwrap();
    let mut sink = Sink::default();
    let err = seed::import(&mut r, &e, &Peppers::single([7; 32]), &mut sink, NOW).unwrap_err();
    assert!(
        matches!(err, SeedError::XuidAboveFloor(ref a) if a == "acc-2"),
        "{err:?}"
    );
    assert_eq!(r.count().unwrap(), 0);
    assert!(sink.0.is_empty());
}

#[test]
fn duplicate_or_used_ids_refuse_the_whole_import() {
    let mut e = export();
    e.profiles[0].fh2_xuid = e.profiles[1].fh2_xuid.clone();
    let mut r = Registry::open_in_memory().unwrap();
    let err = seed::import(
        &mut r,
        &e,
        &Peppers::single([7; 32]),
        &mut Sink::default(),
        NOW,
    )
    .unwrap_err();
    assert!(matches!(err, SeedError::DuplicateId(_)), "{err:?}");
    // An id already on the VM (a second run) refuses too, and writes nothing more.
    let mut r = Registry::open_in_memory().unwrap();
    seed::import(
        &mut r,
        &export(),
        &Peppers::single([7; 32]),
        &mut Sink::default(),
        NOW,
    )
    .unwrap();
    let before = r.count().unwrap();
    let err = seed::import(
        &mut r,
        &export(),
        &Peppers::single([7; 32]),
        &mut Sink::default(),
        NOW,
    )
    .unwrap_err();
    assert!(matches!(err, SeedError::DuplicateId(_)), "{err:?}");
    assert_eq!(r.count().unwrap(), before);
    // Unknown fields and other versions are refused.
    assert!(
        serde_json::from_value::<SeedExport>(json!({"version": 1, "profiles": [], "pins": []}))
            .is_err()
    );
    let mut v2 = export();
    v2.version = 2;
    assert!(matches!(
        seed::import(
            &mut Registry::open_in_memory().unwrap(),
            &v2,
            &Peppers::single([7; 32]),
            &mut Sink::default(),
            NOW
        ),
        Err(SeedError::Version)
    ));
}

fn reserved_export() -> SeedExport {
    serde_json::from_value(json!({
        "version": 1,
        "profiles": [
            {"accountId": "r1", "gamertag": "Admin", "createdAtMs": 1, "fh2Xuid": "2533270000000011"},
            {"accountId": "r2", "gamertag": "OFFICIAL", "createdAtMs": 2, "fh2Xuid": "2533270000000012"},
            {"accountId": "r3", "gamertag": "lobby", "createdAtMs": 3, "fh2Xuid": "2533270000000013"},
            {"accountId": "n1", "gamertag": "Synthetic", "createdAtMs": 4, "fh2Xuid": "2533270000000014"}
        ],
        "friendships": [{"a": "r1", "b": "n1"}]
    }))
    .unwrap()
}

#[test]
fn reserved_imports_get_no_name_and_claim_one_later() {
    use fi_registry::ClaimNameError;
    let peppers = Peppers::single([7; 32]);
    let mut r = Registry::open_in_memory().unwrap();
    let mut sink = Sink::default();
    let report = seed::import(&mut r, &reserved_export(), &peppers, &mut sink, NOW).unwrap();
    assert_eq!(report.imported, 4);
    assert_eq!(report.nameless, ["r1", "r2", "r3"]);
    assert!(report.renamed.is_empty());
    for x in 11..=13u64 {
        let p = r
            .profile_by_xuid(2_533_270_000_000_000 + x)
            .unwrap()
            .unwrap();
        assert!(p.needs_name() && p.gamertag.is_empty() && p.seeded);
    }
    // Nameless profiles are not reachable by any name and never show in a friends list.
    assert!(r.profile_by_name("").unwrap().is_none());
    assert_eq!(r.friends("synthetic").unwrap().len(), 0);
    // Claiming: invalid, reserved, taken, unknown, then ok keeping ids and the friendship.
    let x = 2_533_270_000_000_011;
    let claim = |r: &mut Registry, n: &str| r.set_imported_name(x, n);
    assert!(matches!(
        claim(&mut r, "9bad"),
        Err(ClaimNameError::Invalid("first_letter"))
    ));
    assert!(matches!(
        claim(&mut r, "Lobby"),
        Err(ClaimNameError::Reserved)
    ));
    assert!(matches!(
        claim(&mut r, "SYNTHETIC"),
        Err(ClaimNameError::Taken)
    ));
    assert!(matches!(
        r.set_imported_name(1, "Fresh"),
        Err(ClaimNameError::Unknown)
    ));
    let before = r.profile_by_xuid(x).unwrap().unwrap();
    let named = claim(&mut r, "Aardvark").unwrap();
    assert_eq!(named.gamertag, "Aardvark");
    assert!(!named.needs_name());
    assert_eq!(named.ids, before.ids);
    assert_eq!(
        r.relation("aardvark", "synthetic").unwrap(),
        Relation::Friends
    );
    let (p, stored) = r.verify_gate("aardvark", "ip-a", None, NOW).unwrap();
    let plain = &sink.0.iter().find(|(xu, _, _)| *xu == x).unwrap().2;
    assert!(pin::verify(&peppers, plain, &stored) && p.seeded);
    assert!(matches!(
        claim(&mut r, "Another"),
        Err(ClaimNameError::AlreadyNamed)
    ));
}

/// OD-253 seed dry run (owner 2026-11-21, "A read-only dry run now"): imports a real export into a
/// throwaway in-memory registry and prints counts only. Opt-in: `FI_OD253_SEED_EXPORT=<private
/// export.json>`; unset, it is skipped. The minted PINs are counted and dropped, never printed.
#[test]
fn a_real_export_imports_when_given() {
    let Ok(path) = std::env::var("FI_OD253_SEED_EXPORT") else {
        return;
    };
    #[derive(Default)]
    struct Count(usize);
    impl PinSink for Count {
        fn minted(&mut self, _: u64, _: &str, _: &str) -> Result<(), String> {
            self.0 += 1;
            Ok(())
        }
    }
    let bytes = std::fs::read(&path).expect("read the export");
    let export: SeedExport = serde_json::from_slice(&bytes).expect("parse the export");
    let peppers = Peppers::single([7; 32]);
    let mut r = Registry::open_in_memory().unwrap();
    let mut sink = Count::default();
    let report = seed::import(&mut r, &export, &peppers, &mut sink, NOW).expect("import");
    let mut reasons = std::collections::BTreeMap::<&str, usize>::new();
    for (_, why) in &report.skipped {
        *reasons.entry(why).or_default() += 1;
    }
    println!(
        "seed dry run: profiles {} imported {} renamed {} nameless {} skipped {:?} edges {} edges_skipped {} pins {}",
        export.profiles.len(),
        report.imported,
        report.renamed.len(),
        report.nameless.len(),
        reasons,
        report.edges,
        report.edges_skipped,
        sink.0
    );
    assert_eq!(
        report.imported + report.skipped.len(),
        export.profiles.len()
    );
    assert_eq!(sink.0, report.imported);
}
