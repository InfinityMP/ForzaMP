//! FH2's built-in drivatars (OD-254 built-in drivatars): the builder writes the models of a
//! synthetic DefaultCache.bin as `fh2/drivatars-builtin.json` with each record's skill and
//! shipped `wristbandLevel` (never a shipped name or XUID), and without the file writes no table
//! and warns. No game byte.

use fi_gamedata_build::drivatars::{SOURCE, TABLE, table};
use fi_gamedata_build::{Game, Options, build, compute, read_install};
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

fn json(dir: &Path, name: &str) -> Value {
    serde_json::from_slice(&std::fs::read(dir.join(name)).unwrap()).unwrap()
}

#[test]
fn without_the_cache_no_table_is_written_and_the_build_warns() {
    let tmp = tempfile::tempdir().unwrap();
    let mount = fx::install(&tmp.path().join("game"), 40, false);
    let install = read_install(&opts(&mount, &tmp.path().join("out"))).unwrap();
    let (files, warnings) = compute(Game::Fh2, &install).unwrap();
    assert!(files.iter().all(|(n, _)| n != TABLE));
    assert!(
        warnings
            .iter()
            .any(|w| w.contains("DefaultCache.bin is missing"))
    );
    let out = tmp.path().join("out");
    let built = build(&opts(&mount, &out)).unwrap();
    assert!(!out.join(TABLE).exists());
    assert!(!built.files.iter().any(|n| n == TABLE));
    assert!(!built.inputs.iter().any(|i| i.name == SOURCE));
}

#[test]
fn a_synthetic_cache_becomes_the_table_with_models_only() {
    let tmp = tempfile::tempdir().unwrap();
    let mount = fx::install(&tmp.path().join("game"), 40, false);
    let mut records = fx::shipped(125);
    records[3].segments = vec![(7, 31), (8, 31)];
    records[3].curves = vec![2];
    // Left out: a NaN, and a Segments count beyond the capacity.
    records.push(fx::Shipped {
        nan: true,
        ..fx::Shipped::default()
    });
    records.push(fx::Shipped {
        segment_count: Some(201),
        ..fx::Shipped::default()
    });
    fx::put_default_cache(&mount, &records);
    let out = tmp.path().join("out");
    let built = build(&opts(&mount, &out)).unwrap();
    assert!(built.files.iter().any(|n| n == TABLE));
    assert!(built.inputs.iter().any(|i| i.name == SOURCE));
    assert_eq!(built.warnings.len(), 1, "{:?}", built.warnings);
    assert!(built.warnings[0].contains("2 built-in drivatars left out"));
    // Listed and checked like every other file.
    assert_eq!(fi_gamedata::Dir::open(&out).unwrap().verify().unwrap(), 19);
    let text = std::fs::read_to_string(out.join(TABLE)).unwrap();
    // Never a shipped name or XUID.
    assert!(!text.contains(fx::SHIPPED_TAG));
    for i in 0..records.len() as u64 {
        assert!(!text.contains(&(fx::SHIPPED_XUID + i).to_string()));
    }
    assert!(!text.contains("GamerTag") && !text.contains("Xuid"));
    let t = json(&out, TABLE);
    assert_eq!(t["version"], 4);
    let list = t["drivatars"].as_array().unwrap();
    assert_eq!(list.len(), 125);
    let keys = |v: &Value| {
        let mut k: Vec<String> = v.as_object().unwrap().keys().cloned().collect();
        k.sort();
        k
    };
    assert_eq!(
        keys(&list[0]),
        [
            "curveTypes",
            "info",
            "segmentInformation",
            "skill",
            "wristbandLevel"
        ]
    );
    assert_eq!(list[0]["info"].as_object().unwrap().len(), 21);
    assert_eq!(list[0]["info"]["base"].as_object().unwrap().len(), 9);
    for (i, d) in list.iter().enumerate() {
        assert_eq!(d["skill"], (i % 5) as i64);
        // The shipped wristbandLevel, unchanged.
        assert_eq!(d["wristbandLevel"], fx::shipped_wristband(i));
        assert_eq!(
            d["info"]["base"]["timeRatioMean"].as_f64().unwrap() as f32,
            i as f32 / 1000.0
        );
        assert_eq!(d["info"]["temperamentMean"], 0.5);
    }
    assert_eq!(
        list[3]["segmentInformation"],
        serde_json::json!([
            {"base": base(1.25, 0.0), "localSegmentId": 7, "trackId": 31},
            {"base": base(1.25, 0.0), "localSegmentId": 8, "trackId": 31},
        ])
    );
    assert_eq!(
        list[3]["curveTypes"],
        serde_json::json!([{"base": base(0.0, 3.0), "curveTypeId": 2}])
    );
    // The cache gone: the next build removes the stale table.
    std::fs::remove_file(mount.join(SOURCE)).unwrap();
    let again = build(&opts(&mount, &out)).unwrap();
    assert!(again.rebuilt);
    assert!(!out.join(TABLE).exists());
    assert_eq!(fi_gamedata::Dir::open(&out).unwrap().verify().unwrap(), 18);
}

fn base(time_ratio: f64, time_ratio_time: f64) -> Value {
    serde_json::json!({"timeRatioMean": time_ratio, "timeRatioVariance": 0.0,
        "timeRatioTime": time_ratio_time, "cornerCuttingMean": 0.0, "cornerCuttingTime": 0.0,
        "goingWideMean": 0.0, "goingWideTime": 0.0, "goingOffMean": 0.0, "goingOffTime": 0.0})
}

#[test]
fn a_malformed_cache_gives_no_table() {
    assert!(table(&[]).is_err());
    let mut v3 = fx::default_cache(&fx::shipped(2));
    v3[0] = 3;
    assert!(table(&v3).unwrap_err().contains("version 3"));
    let short = fx::default_cache(&fx::shipped(2));
    assert!(table(&short[..short.len() - 100]).is_err());
    // The last record may come without its 8 trailing bytes.
    let t = table(&short[..short.len() - 8]).unwrap();
    assert_eq!((t.written, t.skipped), (2, 0));
    let mut many = fx::default_cache(&[]);
    many[4..8].copy_from_slice(&5000u32.to_le_bytes());
    assert!(table(&many).is_err());
    // A malformed cache never fails the build: a warning, no table.
    let tmp = tempfile::tempdir().unwrap();
    let mount = fx::install(&tmp.path().join("game"), 40, false);
    std::fs::create_dir_all(mount.join("media/drivatarglobalcache")).unwrap();
    std::fs::write(mount.join(SOURCE), &v3).unwrap();
    let out = tmp.path().join("out");
    let built = build(&opts(&mount, &out)).unwrap();
    assert!(!out.join(TABLE).exists());
    assert!(
        built
            .warnings
            .iter()
            .any(|w| w.contains("no built-in drivatars"))
    );
}
