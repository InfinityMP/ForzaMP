//! Forza Horizon 3's game data (S-FH3-1): the schema extractor reads FH3's (VC14) static type
//! initializer order as it reads FH2's and FM5's (VC11), `gamedata build --game fh3` writes the
//! schema, FH3's catalog (S-FH3-4: from its game database, its career races in `CareerRaces`
//! and its track names in a keyed stringtable) and the published tables, no other FH2
//! install-derived file, only from an install whose AppxManifest names FH3, and an opt-in run
//! over a real FH3 Mount (`FI_REAL_FH3_DIR`, skipped when unset) pins the extracted schema's
//! and catalog's counts.

use fi_gamedata_build::schema::schema;
use fi_gamedata_build::{Game, Options, build};
use fi_gamedata_build_tests::{self as fx, Init};
use serde_json::Value;
use std::path::Path;

fn fh3(game_dir: &Path, out: &Path) -> Options {
    Options {
        game: Game::Fh3,
        game_dir: game_dir.into(),
        out: out.into(),
        packs: None,
        pt_br: None,
    }
}

#[test]
fn both_initializer_orders_give_the_same_schema() {
    let vc11 = schema(&fx::exe_with(Init::Vc11), "x.exe").unwrap();
    let vc14 = schema(&fx::exe_with(Init::Vc14), "x.exe").unwrap();
    assert_ne!(fx::exe_with(Init::Vc11), fx::exe_with(Init::Vc14));
    assert_eq!(vc11, vc14, "the same registrations in either order");
    let s: Value = serde_json::from_str(&vc14).unwrap();
    assert_eq!(s["types"].as_object().unwrap().len(), 4);
    assert_eq!(s["unresolved_registrations"].as_array().unwrap().len(), 1);
    assert_eq!(
        s["services"]["Forza.WebServices.User"]["methods"]["GetThing"]["params"],
        "ForzaUserGetThing_Parameters"
    );
    // The FH2 fixture keeps its schema (byte-identical to what it was).
    assert_eq!(schema(&fx::exe(), "x.exe").unwrap(), vc11);
}

#[test]
fn an_fh3_build_holds_its_schema_its_catalog_and_the_published_tables_only() {
    let tmp = tempfile::tempdir().unwrap();
    let mount = fx::fh3_install(&tmp.path().join("game"));
    let out = tmp.path().join("out");
    let built = build(&fh3(&mount, &out)).unwrap();
    assert!(built.rebuilt);
    assert_eq!(built.files.len(), 15, "{:?}", built.files);
    assert!(built.files.iter().any(|f| f == "fh3/xtsw-schema.json"));
    assert!(built.files.iter().any(|f| f == "fh3/catalog.json"));
    // FH3's published GetGameSettings table (S-FH3-3), copied as every published table.
    assert!(built.files.iter().any(|f| f == "fh3/game-settings.json"));
    for other in [
        "fh2/xtsw-schema.json",
        "fh2/catalog.json",
        "fh2/parts.json",
        "fh2/livery-shapes.json",
        "fh2/packs.json",
        "fm5/xtsw-schema.json",
    ] {
        assert!(!out.join(other).exists(), "{other}");
    }
    assert_eq!(
        std::fs::read_to_string(out.join("fh3/xtsw-schema.json")).unwrap(),
        schema(&fx::exe_with(Init::Vc14), fi_gamedata_build::EXECUTABLE).unwrap()
    );
    let inputs: Value =
        serde_json::from_slice(&std::fs::read(out.join(".inputs.json")).unwrap()).unwrap();
    assert_eq!(inputs["game"], "fh3");
    let read: Vec<&str> = inputs["inputs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        read,
        [
            fi_gamedata_build::EXECUTABLE,
            "media/stripped/gamedbRC.slt",
            "media/stripped/stringtables/EN.zip"
        ]
    );
    // The catalog: FH2's shape; circuits' laps from the online events only (not CareerRaces),
    // names from the keyed stringtable (a 64-bit reference's low 32 bits).
    let c: Value =
        serde_json::from_slice(&std::fs::read(out.join("fh3/catalog.json")).unwrap()).unwrap();
    assert_eq!(c["cars"].as_array().unwrap().len(), 12);
    assert_eq!(c["classes"].as_array().unwrap().len(), 4);
    let track = |id: i64| {
        c["tracks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["id"] == id)
            .unwrap()
            .clone()
    };
    assert_eq!(track(10)["names"]["en"], "Synthetic Coast Circuit");
    assert_eq!(track(10)["circuitLaps"], 3);
    assert_eq!(track(11)["names"]["en"], "Synthetic Ridge Sprint");
    assert!(track(11).get("circuitLaps").is_none(), "career races only");
    assert_eq!(track(11)["crossCountry"], true);
    assert_eq!(track(12)["circuitLaps"], 2);
    assert_eq!(track(13)["circuitLaps"], 6);
    assert!(
        track(14)["names"].as_object().unwrap().is_empty(),
        "an empty text"
    );
    assert!(track(14).get("circuitLaps").is_none());
    // The server reads it (the folder check, then FH3's game data, as `forzamp-server` does).
    fi_gamedata::Dir::open(&out).unwrap().verify().unwrap();
    fi_node::game::data::load_fh3(&out).unwrap();
    // The server's folder check accepts it.
    fi_gamedata::Dir::open(&out).unwrap().verify().unwrap();
    // Unchanged inputs: nothing rebuilt.
    assert!(!build(&fh3(&mount, &out)).unwrap().rebuilt);
}

#[test]
fn fh3_is_built_only_from_an_install_that_names_fh3() {
    let tmp = tempfile::tempdir().unwrap();
    let mount = fx::fh3_install(&tmp.path().join("game"));
    // FH3's install is not FH2's or FM5's.
    for game in [Game::Fh2, Game::Fm5] {
        let e = build(&Options {
            game,
            ..fh3(&mount, &tmp.path().join(format!("o-{}", game.id())))
        })
        .unwrap_err();
        assert!(e.problem.contains(fx::FH3_TITLE), "{e}");
    }
    // Another game's title, or none: FH3 is refused (strict, as FM5).
    std::fs::write(mount.join("AppxManifest.xml"), r#"<x TitleId="1A96545B"/>"#).unwrap();
    let e = build(&fh3(&mount, &tmp.path().join("o1"))).unwrap_err();
    assert!(
        e.problem.contains("1A96545B") && e.problem.contains("fh3"),
        "{e}"
    );
    std::fs::remove_file(mount.join("AppxManifest.xml")).unwrap();
    let e = build(&fh3(&mount, &tmp.path().join("o2"))).unwrap_err();
    assert!(e.problem.contains("fh3's title"), "{e}");
    assert!(!tmp.path().join("o2").join("manifest.json").exists());
    // --pt-br and --packs are FH2's.
    fx::fh3_install(&mount);
    let mut o = fh3(&mount, &tmp.path().join("o3"));
    o.packs = Some(tmp.path().join("packs"));
    assert!(build(&o).unwrap_err().problem.contains("fh2 only"));
    let mut o = fh3(&mount, &tmp.path().join("o4"));
    o.pt_br = Some(fi_gamedata_build::PtBr::Install);
    assert!(build(&o).unwrap_err().problem.contains("fh2 only"));
}

/// Opt-in: `FI_REAL_FH3_DIR` is a real FH3 `Mount` folder (read only; nothing of it is kept).
#[test]
fn a_real_fh3_executable_gives_its_known_schema() {
    let Some(dir) = std::env::var("FI_REAL_FH3_DIR")
        .ok()
        .filter(|v| !v.is_empty())
    else {
        eprintln!("FI_REAL_FH3_DIR unset: skipped");
        return;
    };
    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path().join("out");
    build(&fh3(Path::new(&dir), &out)).unwrap();
    let s: Value =
        serde_json::from_slice(&std::fs::read(out.join("fh3/xtsw-schema.json")).unwrap()).unwrap();
    let services = s["services"].as_object().unwrap();
    let methods: usize = services
        .values()
        .map(|v| v["methods"].as_object().unwrap().len())
        .sum();
    let counts = (
        s["types"].as_object().unwrap().len(),
        services.len(),
        methods,
        s["unresolved_registrations"].as_array().unwrap().len(),
        s["unmatched_stubs"].as_array().unwrap().len(),
    );
    assert_eq!(
        counts,
        (679, 35, 215, 7, 0),
        "types, classes, methods, unresolved, unmatched"
    );
    assert!(s["services"]["Forza.WebServices.User"]["methods"]["Logon"].is_object());
    // A stub naming a verb and one method, without type cells, is a method without types
    // (`Club.LeaveClub` as FH2's; `Storefront.IncrementUsage`); Reconcile keeps its types.
    for (class, method) in [
        ("Xls.WebServices.Club", "LeaveClub"),
        ("Forza.WebServices.Storefront", "IncrementUsage"),
    ] {
        let m = &s["services"][class]["methods"][method];
        assert!(
            m["source"].as_str().unwrap().starts_with("stub "),
            "{method}"
        );
        assert!(m["params"].is_null() && m["results"].is_null(), "{method}");
    }
    let reconcile = &s["services"]["Xls.WebServices.Transaction"]["methods"]["Reconcile"];
    assert_eq!(reconcile["params"], "TransactionReconcile_Parameters");
    // With `FI_GAMEDATA_GOLDEN_DIR` holding `fh3/xtsw-schema.json` (extract_schema.py's output
    // of the same executable), the two are byte-equal.
    if let Ok(golden) = std::env::var("FI_GAMEDATA_GOLDEN_DIR") {
        let want = std::path::Path::new(&golden).join("fh3/xtsw-schema.json");
        if let Ok(want) = std::fs::read(want) {
            let ours = std::fs::read(out.join("fh3/xtsw-schema.json")).unwrap();
            assert!(want == ours, "fh3/xtsw-schema.json differs from {golden}");
            eprintln!("fh3/xtsw-schema.json byte-equal to {golden}");
        }
    }
    // The catalog of the real database: every car, class and track; most tracks named, the
    // circuits' laps from its career races and online events.
    let c: Value =
        serde_json::from_slice(&std::fs::read(out.join("fh3/catalog.json")).unwrap()).unwrap();
    let tracks = c["tracks"].as_array().unwrap();
    let named = tracks
        .iter()
        .filter(|t| t["names"]["en"].as_str().is_some_and(|n| !n.is_empty()))
        .count();
    let circuits = tracks
        .iter()
        .filter(|t| t.get("circuitLaps").is_some())
        .count();
    eprintln!(
        "real FH3 catalog: {} tracks, {named} named, {circuits} circuits",
        tracks.len()
    );
    assert_eq!(
        (
            c["cars"].as_array().unwrap().len(),
            c["classes"].as_array().unwrap().len(),
            tracks.len()
        ),
        (542, 8, 204),
        "cars, classes, tracks"
    );
    assert!(
        named * 10 >= tracks.len() * 9,
        "{named} of {} named",
        tracks.len()
    );
    assert!(circuits > 0);
}

/// The published table of `name` (`fi_gamedata_build::TABLES`).
fn table(name: &str) -> &'static [u8] {
    fi_gamedata_build::TABLES
        .iter()
        .find(|(n, _)| *n == name)
        .map(|(_, b)| *b)
        .unwrap_or_else(|| panic!("{name} is not a published table"))
}

/// FH3's Storefront keywords (S-FH3-8) are hand-picked: a byte copy of FH2's published list,
/// copied into every build like the other published tables.
#[test]
fn fh3s_keywords_are_fh2s_published_list() {
    let fh3 = table("fh3/storefront-keywords.json");
    assert!(fh3 == table("fh2/storefront-keywords.json"));
    let list: Value = serde_json::from_slice(fh3).unwrap();
    assert_eq!(list["keywords"].as_array().unwrap().len(), 46);
}

/// Opt-in: `FI_REAL_FH3_DIR` (a real FH3 `Mount`, read only): every text of FH3's keywords table
/// is one of the install's own English `Storefront.str` texts (`media/stripped/stringtables/
/// EN.zip`, a keyed table). Nothing of the install is kept or printed.
#[test]
fn every_fh3_keyword_is_a_text_of_the_installs_storefront_table() {
    let Some(dir) = std::env::var("FI_REAL_FH3_DIR")
        .ok()
        .filter(|v| !v.is_empty())
    else {
        eprintln!("FI_REAL_FH3_DIR unset: skipped");
        return;
    };
    let zip = std::fs::read(Path::new(&dir).join("media/stripped/stringtables/EN.zip")).unwrap();
    let str_table = fi_gamedata_build::zip::read_member(&zip, "Storefront.str").unwrap();
    let texts = fi_gamedata_build::fh2::keyed(&str_table).unwrap();
    let texts: std::collections::HashSet<&str> = texts.values().map(String::as_str).collect();
    let list: Value = serde_json::from_slice(table("fh3/storefront-keywords.json")).unwrap();
    let keywords = list["keywords"].as_array().unwrap();
    let missing: Vec<usize> = keywords
        .iter()
        .enumerate()
        .filter(|(_, k)| !texts.contains(k[0].as_str().unwrap()))
        .map(|(i, _)| i + 1)
        .collect();
    assert!(
        missing.is_empty(),
        "keyword ids not in Storefront.str: {missing:?}"
    );
    eprintln!(
        "real FH3 Storefront.str: {} texts, all {} keywords among them",
        texts.len(),
        keywords.len()
    );
}
