//! The builder on the synthetic install: what it writes, the manifest the server accepts, the
//! values Python's rules give, and the refusals (named files, nothing outside --out).

use fi_gamedata_build::{Game, Options, PtBr, build, files};
use fi_gamedata_build_tests as fx;
use serde_json::Value;
use std::path::Path;

fn opts(game_dir: &Path, out: &Path) -> Options {
    Options {
        game: Game::Fh2,
        game_dir: game_dir.into(),
        out: out.into(),
        packs: None,
        pt_br: None,
    }
}

fn with_pt_br(game_dir: &Path, out: &Path) -> Options {
    Options {
        pt_br: Some(PtBr::Install),
        ..opts(game_dir, out)
    }
}

fn json(dir: &Path, name: &str) -> Value {
    serde_json::from_slice(&std::fs::read(dir.join(name)).unwrap()).unwrap()
}

#[test]
fn a_synthetic_install_builds_a_directory_the_server_accepts() {
    let tmp = tempfile::tempdir().unwrap();
    fx::install(&tmp.path().join("game"), 600, true);
    let out = tmp.path().join("out");
    let built = build(&with_pt_br(&tmp.path().join("game"), &out)).unwrap();
    // 5 built, 10 published tables (fh3/game-settings.json since S-FH3-3,
    // fh3/storefront-keywords.json since S-FH3-8).
    assert_eq!(built.files.len(), 15);
    assert_eq!(built.inputs.len(), 4);
    let dir = fi_gamedata::Dir::open(&out).unwrap();
    assert_eq!(dir.verify().unwrap(), 15);
    for (name, bytes) in fi_gamedata_build::TABLES {
        assert!(std::fs::read(out.join(name)).unwrap() == bytes, "{name}");
    }
    assert_eq!(
        std::fs::read_to_string(out.join("fh2/packs.json")).unwrap(),
        "{\n \"cars\": []\n}\n"
    );
    let inputs = json(&out, ".inputs.json");
    assert_eq!(inputs["game"], "fh2");
    assert_eq!(
        inputs["inputs"][3]["name"],
        "media/stripped/stringtables/br.zip"
    );
    assert!(built.rebuilt);
    assert_eq!(inputs["builder"], fi_gamedata_build::BUILDER);
    assert_eq!(inputs["tables"], fi_gamedata_build::tables_sha256());
    // Same inputs: nothing is written.
    let again = build(&with_pt_br(&tmp.path().join("game"), &out)).unwrap();
    assert!(!again.rebuilt);
    assert_eq!(again.manifest_sha256, built.manifest_sha256);
    // A file changed in the folder, or a changed input: rebuilt, to the same or new bytes.
    std::fs::write(out.join("fh2/economy.json"), b"{}").unwrap();
    let fixed = build(&with_pt_br(&tmp.path().join("game"), &out)).unwrap();
    assert!(fixed.rebuilt);
    assert_eq!(fixed.manifest_sha256, built.manifest_sha256);
    // Without --pt-br (as build.py without it): br.zip is not read and no pt-BR name is written.
    let changed = build(&opts(&tmp.path().join("game"), &out)).unwrap();
    assert!(changed.rebuilt);
    assert_ne!(changed.manifest_sha256, built.manifest_sha256);
    assert_eq!(changed.inputs.len(), 3);
    let c = std::fs::read_to_string(out.join("fh2/catalog.json")).unwrap();
    assert!(!c.contains("pt-BR"));
    // --pt-br <zip> of the same file equals bare --pt-br in the files (only the record differs).
    let (bare, explicit) = (tmp.path().join("bare"), tmp.path().join("explicit"));
    build(&with_pt_br(&tmp.path().join("game"), &bare)).unwrap();
    let mut o = opts(&tmp.path().join("game"), &explicit);
    o.pt_br = Some(PtBr::Zip(fx::br_zip(&tmp.path().join("game"))));
    build(&o).unwrap();
    for name in ["fh2/catalog.json", "manifest.json"] {
        let (b, x) = (
            std::fs::read(bare.join(name)),
            std::fs::read(explicit.join(name)),
        );
        assert_eq!(b.unwrap(), x.unwrap(), "{name}");
    }
    // Bare --pt-br without the install's br.zip names it.
    std::fs::remove_file(fx::br_zip(&tmp.path().join("game"))).unwrap();
    let e = build(&with_pt_br(&tmp.path().join("game"), &out)).unwrap_err();
    assert!(
        e.file.ends_with("br.zip") && e.problem == "is missing",
        "{e}"
    );
}

#[test]
fn the_catalog_follows_the_python_rules() {
    let tmp = tempfile::tempdir().unwrap();
    fx::install(&tmp.path().join("game"), 60, true);
    let out = tmp.path().join("out");
    build(&with_pt_br(&tmp.path().join("game"), &out)).unwrap();
    let text = std::fs::read_to_string(out.join("fh2/catalog.json")).unwrap();
    let c: Value = serde_json::from_str(&text).unwrap();
    let car = |id: u64| {
        c["cars"]
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["id"] == id)
            .unwrap()
            .clone()
    };
    // i = 0: TopSpeed NULL -> 0.0; BaseCost 25000.75 in an INT column -> int() truncates.
    assert_eq!(car(100)["topSpeedMps"], 0.0);
    assert_eq!(car(100)["baseCost"], 25000);
    assert_eq!(car(100)["model"], "Supra RZ");
    assert_eq!(car(100)["make"], "Aston Martin");
    // i = 1: TopSpeed 100.0 (stored as an integer in a REAL column) -> 44.704.
    assert_eq!(car(103)["topSpeedMps"], 44.704);
    assert_eq!(car(103)["model"], "Dino 246");
    assert_eq!(car(103)["make"], "Toyota");
    assert_eq!(car(106)["make"], "Mc Laren");
    assert_eq!(car(106)["model"], "DB 5");
    assert_eq!(car(109)["model"], "F 1 GTR 97 123");
    assert_eq!(car(109)["make"], "Alfa Romeo");
    assert_eq!(car(112)["model"], "XYZ");
    assert_eq!(car(115)["model"], "P 1");
    assert_eq!(car(112)["make"], "", "an unknown make is empty");
    // Python's float repr: an integral float keeps ".0" in the text.
    assert!(text.contains("\"topSpeedMps\": 0.0,"));
    let tracks = c["tracks"].as_array().unwrap();
    assert_eq!(tracks[0]["names"]["en"], "Coast Road");
    assert_eq!(tracks[0]["names"]["pt-BR"], "Estrada da Costa");
    assert_eq!(
        tracks[0]["circuitLaps"], 3,
        "ties on count go to the larger lap count"
    );
    assert_eq!(tracks[1]["names"]["pt-BR"], "Caminho \u{1F697}");
    assert_eq!(tracks[1]["crossCountry"], true);
    assert!(
        tracks[1].get("circuitLaps").unwrap() == 4,
        "one row of 4 laps; 1 lap is not a circuit"
    );
    assert_eq!(tracks[2]["names"], serde_json::json!({}));
    assert!(tracks[2].get("crossCountry").is_none());
    assert_eq!(
        tracks[3]["circuitLaps"], 6,
        "the online events win over the career's"
    );
    assert!(
        tracks[4]["names"].get("en").is_none(),
        "an empty string is no name"
    );
    assert!(tracks[4].get("circuitLaps").is_none());
    assert_eq!(c["classes"][3]["name"], "NOCLASS_R");
    assert_eq!(c["perks"][2]["cost"], 7);
    assert_eq!(c["starterCars"], serde_json::json!([100, 103, 106]));
    let b = c["buckets"].as_array().unwrap();
    assert_eq!(
        (b[0]["bucket"].clone(), b[0]["hero"].clone()),
        (Value::from(0), Value::from(true))
    );
    // ensure_ascii=False: the name is written as UTF-8.
    assert!(text.contains("Long \\\"Way\\\"\u{e9}"));
    // Parts and livery shapes.
    let parts = std::fs::read_to_string(out.join("fh2/parts.json")).unwrap();
    assert!(
        parts
            .starts_with("{\n \"partPrices\": {\n  \"0\": [],\n  \"1\": [[1,0]],\n  \"10\": [],\n")
    );
    assert!(
        parts.contains(" },\n \"source\": {\"file\": \"gamedbRC.slt\", \"sha256\": \"")
            && parts.ends_with("\"}\n}\n")
    );
    let shapes = json(&out, "fh2/livery-shapes.json");
    let ids = shapes["ids"].as_array().unwrap();
    assert_eq!(
        ids.len(),
        300 + 120 - 60,
        "the union: multiples of 10 are in both tables"
    );
}

#[test]
fn the_schema_reads_registrations_stubs_and_names() {
    let s: Value =
        serde_json::from_str(&fi_gamedata_build::schema::schema(&fx::exe(), "x.exe").unwrap())
            .unwrap();
    let get = &s["services"]["Forza.WebServices.User"]["methods"]["GetThing"];
    assert!(get["source"].as_str().unwrap().starts_with("stub 0x1400"));
    assert_eq!(get["params"], "ForzaUserGetThing_Parameters");
    assert_eq!(get["results"], "ForzaUserGetThing_Results");
    let join = &s["services"]["Forza.WebServices.Club"]["methods"]["Join"];
    assert_eq!(join["source"], "name");
    let p = &s["types"]["ForzaUserGetThing_Parameters"]["fields"];
    assert_eq!(p[0]["max_chars"], 32);
    assert_eq!(p[1]["max_count"], 10);
    assert_eq!(p[1]["flags"], 2);
    assert_eq!(p[1]["elem"]["type"], "Item");
    assert_eq!(p[2]["max_len"], 512);
    assert_eq!(p[3]["kind"], "unknown_0x8");
    assert_eq!(s["unresolved_registrations"].as_array().unwrap().len(), 1);
    assert_eq!(s["types"].as_object().unwrap().len(), 4);
}

#[test]
fn a_missing_input_is_named() {
    let tmp = tempfile::tempdir().unwrap();
    let mount = fx::install(&tmp.path().join("game"), 10, false);
    std::fs::remove_file(mount.join("media/stripped/stringtables/EN.zip")).unwrap();
    let out = tmp.path().join("out");
    let e = build(&opts(&tmp.path().join("game"), &out)).unwrap_err();
    assert!(
        e.file.ends_with("EN.zip") && e.problem == "is missing",
        "{e}"
    );
    assert_eq!(
        std::fs::read_dir(&out).unwrap().count(),
        0,
        "nothing written on failure"
    );
    let e = build(&opts(&tmp.path().join("nowhere"), &out)).unwrap_err();
    assert!(e.file.ends_with("forza_durango_release_final.exe"), "{e}");
    let mount = fx::install(&tmp.path().join("game2"), 10, false);
    std::fs::write(mount.join("media/stripped/gamedbRC.slt"), b"not a database").unwrap();
    let e = files(&opts(&tmp.path().join("game2"), &out)).unwrap_err();
    assert!(
        e.file.ends_with("gamedbRC.slt") && e.problem.contains("SQLite"),
        "{e}"
    );
}

#[test]
fn a_foreign_title_or_a_bad_out_is_refused() {
    let tmp = tempfile::tempdir().unwrap();
    let mount = fx::install(&tmp.path().join("game"), 10, false);
    std::fs::write(mount.join("AppxManifest.xml"), r#"<x TitleId="7B35D917"/>"#).unwrap();
    let e = build(&opts(&tmp.path().join("game"), &tmp.path().join("o1"))).unwrap_err();
    assert!(e.problem.contains("7B35D917"), "{e}");
    let mut fm5 = opts(&tmp.path().join("game"), &tmp.path().join("o2"));
    fm5.game = Game::Fm5;
    assert_eq!(build(&fm5).unwrap().files.len(), 11);
    std::fs::remove_file(mount.join("AppxManifest.xml")).unwrap();
    let busy = tmp.path().join("busy");
    std::fs::create_dir(&busy).unwrap();
    std::fs::write(busy.join("mine.txt"), b"keep").unwrap();
    let e = build(&opts(&tmp.path().join("game"), &busy)).unwrap_err();
    assert!(e.problem.contains("not empty"), "{e}");
    assert_eq!(std::fs::read_dir(&busy).unwrap().count(), 1);
}

#[cfg(unix)]
#[test]
fn a_link_inside_out_is_not_followed() {
    let tmp = tempfile::tempdir().unwrap();
    fx::install(&tmp.path().join("game"), 10, false);
    let out = tmp.path().join("out");
    build(&opts(&tmp.path().join("game"), &out)).unwrap();
    let elsewhere = tmp.path().join("elsewhere");
    std::fs::create_dir(&elsewhere).unwrap();
    std::fs::remove_dir_all(out.join("fh3")).unwrap();
    std::os::unix::fs::symlink(&elsewhere, out.join("fh3")).unwrap();
    let e = build(&opts(&tmp.path().join("game"), &out)).unwrap_err();
    assert!(e.file.ends_with("fh3"), "{e}");
    assert_eq!(std::fs::read_dir(&elsewhere).unwrap().count(), 0);
}

#[test]
fn arguments_parse_strictly() {
    let a =
        |v: &[&str]| fi_gamedata_build::parse_args(&v.iter().map(Into::into).collect::<Vec<_>>());
    let o = a(&["build", "--game", "fm5", "--game-dir", "g", "--out", "o"]).unwrap();
    assert_eq!((o.game, o.packs, o.pt_br), (Game::Fm5, None, None));
    let o = a(&[
        "build",
        "--pt-br",
        "--game",
        "fh2",
        "--game-dir",
        "g",
        "--out",
        "o",
    ])
    .unwrap();
    assert_eq!(o.pt_br, Some(PtBr::Install));
    let o = a(&[
        "build",
        "--game",
        "fh2",
        "--game-dir",
        "g",
        "--out",
        "o",
        "--pt-br",
    ])
    .unwrap();
    assert_eq!(o.pt_br, Some(PtBr::Install));
    let o = a(&[
        "build",
        "--game",
        "fh2",
        "--pt-br",
        "z.zip",
        "--game-dir",
        "g",
        "--out",
        "o",
    ])
    .unwrap();
    assert_eq!(o.pt_br, Some(PtBr::Zip("z.zip".into())));
    assert!(
        a(&[
            "build",
            "--pt-br",
            "--pt-br",
            "--game",
            "fh2",
            "--game-dir",
            "g",
            "--out",
            "o"
        ])
        .is_err()
    );
    let o = a(&["build", "--game", "fh3", "--game-dir", "g", "--out", "o"]).unwrap();
    assert_eq!(o.game, Game::Fh3);
    assert!(a(&["build", "--game", "fh4", "--game-dir", "g", "--out", "o"]).is_err());
    assert!(a(&["build", "--game", "fh2", "--game-dir", "g"]).is_err());
    assert!(
        a(&[
            "build",
            "--game",
            "fh2",
            "--game",
            "fh2",
            "--game-dir",
            "g",
            "--out",
            "o"
        ])
        .is_err()
    );
    assert!(a(&["serve"]).is_err());
}

#[test]
fn a_pack_game_comes_from_its_manifest_and_other_packs_are_skipped_with_a_warning() {
    let tmp = tempfile::tempdir().unwrap();
    fx::install(&tmp.path().join("game"), 30, false);
    let pk = tmp.path().join("packs");
    fx::packs(&pk);
    let out = tmp.path().join("out");
    let mut o = opts(&tmp.path().join("game"), &out);
    o.packs = Some(pk);
    let built = build(&o).unwrap();
    assert_eq!(
        built.warnings[..2],
        [
            "pack other: skipped, its mod.json games [\"fm5\"] do not include fh2",
            "pack several: skipped, its mod.json games [\"fm5\", \"fm6\"] do not include fh2",
        ]
    );
    // The synthetic install has no DefaultCache.bin (drivatars.rs).
    assert_eq!(built.warnings.len(), 3);
    assert!(built.warnings[2].ends_with("is missing: no built-in drivatars"));
    let p = json(&out, "fh2/packs.json");
    let cars: Vec<(u64, String)> = p["cars"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| {
            (
                c["id"].as_u64().unwrap(),
                c["pack"]["game"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    // Packs without `games` count (FH2 mods); `pack.game` is the id's origin label, "" unknown.
    let want = [
        (9000, "FM6"),
        (9001, "FM6"),
        (9002, "FM6"),
        (9100, ""),
        (9200, "FM5"),
    ];
    assert_eq!(cars, want.map(|(i, g)| (i, g.to_string())));
    assert_eq!(
        p["cars"][1]["make"], "M\u{e4}ke \"q\"",
        "the Commons pack's make"
    );
}
