//! The game's built-in drivatars (OD-254 built-in drivatars, owner 2026-11-24): after the real
//! players' drivatars, a race and the free-roam cache are filled with the models of the game's
//! own offline AI, under generated names and reserved XUIDs, each with its shipped
//! `wristbandLevel` unchanged (a car value the game shows as the name tag's level); the cache
//! starts with a floor of each shipped skill, a race in a car comes near the bucket's wristband.
//! The game data folder of this test binary is the tree's `gamedata/` plus the table the builder
//! writes from a synthetic DefaultCache.bin (no game byte): 125 models as the game ships them
//! (skill `i % 5`, 25 distinct wristbands `fx::shipped_wristband(i)`, record 3 with segments and
//! a curve), then one on a track the catalog does not list, which is dropped.

mod common;

use common::*;
use fi_gamedata_build_tests as fx;
use fi_node::game::drivatars::{
    BUILTIN_XUID_BASE, BUILTIN_XUIDS, CACHE_PER_SKILL, DEFAULT_WRISTBAND, MAX_FOR_CACHE,
    bucket_wristband, builtin_gamertag, builtin_xuid, builtins, cars_for, default_wristband,
    is_builtin_xuid, pick_builtins, wristbands,
};
use serde_json::{Value as Json, json};
use std::collections::HashSet;
use std::sync::OnceLock;

const DRIVATAR: &str = "Forza.WebServices.Drivatar";
const PROFILE: &str = "Forza.WebServices.OnlineProfile";
const RACE: &str = "GetDrivatarInformationForRace";
const CACHE: &str = "GetDrivatarsForCache";

/// The valid models of the synthetic table.
const VALID: usize = 125;

/// The process's game data: the tree's folder and the built-in table, chosen before any
/// `start()` (`fi_gamedata::init`: the first call wins).
fn setup() {
    static DIR: OnceLock<std::path::PathBuf> = OnceLock::new();
    let dir = DIR.get_or_init(|| {
        let dir = tempfile::tempdir().unwrap().keep();
        for (name, bytes) in fx::tree(&data_dir()) {
            if name == "manifest.json" {
                continue;
            }
            let path = dir.join(&name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, bytes).unwrap();
        }
        let mut records = fx::shipped(VALID);
        records[3].segments = vec![(7, 31), (8, 31)];
        records[3].curves = vec![2];
        records.push(fx::Shipped {
            segments: vec![(1, 999_999)],
            ..fx::Shipped::default()
        });
        let t = fi_gamedata_build::drivatars::table(&fx::default_cache(&records)).unwrap();
        assert_eq!(t.written, VALID + 1);
        std::fs::write(dir.join(fi_gamedata_build::drivatars::TABLE), t.json).unwrap();
        let listed = fi_gamedata_build::scan(&dir).unwrap();
        std::fs::write(
            dir.join("manifest.json"),
            fi_gamedata_build::render_manifest(&listed),
        )
        .unwrap();
        dir
    });
    fi_gamedata::init(dir).unwrap();
}

async fn results(c: &Client, key: &str, method: &str, params: &Json) -> Json {
    rpc(c, key, method, params)
        .await
        .unwrap_or_else(|e| panic!("{method}: Xls {e}"))
}

async fn career(c: &Client, xp: u64, ai: u64) {
    results(
        c,
        PROFILE,
        "UpdateAll",
        &json!({
            "compareStats": [{"wristbandLevel": xp, "carsInGarage": 2}],
            "playerRaceHistory": [{"xp": xp, "level": 6, "numRaces": 40}],
            "assists": [{"aiDiff": ai, "metaDiff": 1}],
        }),
    )
    .await;
}

async fn driver(run: &Run, name: &str, car: i64) -> Client {
    let p = run.player(name).await;
    career(&p, 5_000, 2).await;
    results(
        &p,
        PROFILE,
        "UpdateAllTables",
        &json!({"transactionId": 1, "garageCars": [{"id": 1, "carId": car, "numRaces": 3}]}),
    )
    .await;
    let base = json!({"timeRatioMean": 1.03, "timeRatioVariance": 0.0, "timeRatioTime": 14.0,
        "cornerCuttingMean": 0.0, "cornerCuttingTime": 0.0, "goingWideMean": 0.0,
        "goingWideTime": 0.0, "goingOffMean": 0.0, "goingOffTime": 0.0});
    let model = json!({"info": {"base": base}, "curveTypes": [], "segmentInformation": []});
    results(&p, DRIVATAR, "SaveDrivatarInformation", &model).await;
    p
}

fn race_params(n: i32, skill: i64) -> Json {
    bucket_params(17, n, skill)
}

fn bucket_params(bucket: i64, n: i32, skill: i64) -> Json {
    json!({"bucketId": bucket, "numberOfDrivatars": n, "skillSelection": skill,
           "cachedDrivatars": [], "cachedDrivatarsNewCars": []})
}

/// The synthetic table's k-th lowest wristband.
fn nth_wristband(k: usize) -> u64 {
    u64::from(fx::shipped_wristband(k * 5))
}

fn wristband(i: &Json) -> u64 {
    i["wristbandLevel"].as_u64().unwrap()
}

fn infos(r: &Json) -> &Vec<Json> {
    r["drivatarInfos"].as_array().unwrap()
}

fn xuid(i: &Json) -> u64 {
    i["Xuid"].as_u64().unwrap()
}

/// The table position of a built-in's reply entry: built-ins carry `Xuid` 0, so it is found by
/// its generated name (distinct for every index).
fn index(i: &Json) -> usize {
    let tag = i["GamerTag"].as_str().unwrap();
    (0..VALID)
        .find(|n| builtin_gamertag(*n) == tag)
        .unwrap_or_else(|| panic!("{tag} is no built-in name"))
}

/// Every built-in as the game must see it: a generated name (never a shipped one), Xuid 0, the game's car pick, no paint, no tune, not a friend, at `skill`, its model and its
/// shipped `wristbandLevel` unchanged.
fn assert_builtin(i: &Json, skill: i64) {
    assert_eq!(
        xuid(i),
        0,
        "built-ins go out with Xuid 0 (offline name path)"
    );
    let n = index(i);
    let tag = i["GamerTag"].as_str().unwrap();
    assert_eq!(tag, builtin_gamertag(n));
    assert!(!tag.contains(fx::SHIPPED_TAG) && tag.chars().count() <= 15);
    assert_eq!(
        (
            &i["CarId"],
            &i["BucketId"],
            &i["LiveryId"],
            &i["TuneId"],
            &i["IsFriend"],
            &i["UserSkillLevel"]
        ),
        (
            &json!(-1),
            &json!(0),
            &json!(0),
            &json!(0),
            &json!(false),
            &json!(skill)
        )
    );
    assert_eq!(
        i["UserInfo"]["base"]["timeRatioMean"].as_f64().unwrap() as f32,
        n as f32 / 1000.0
    );
    let segments = i["Segments"].as_array().unwrap().len();
    assert_eq!(segments, if n == 3 { 2 } else { 0 });
    assert_eq!(wristband(i), u64::from(fx::shipped_wristband(n)));
}

#[tokio::test]
async fn the_table_loads_its_valid_models() {
    setup();
    let _run = start().await;
    let b = builtins();
    assert_eq!(b.len(), VALID);
    assert!(b.iter().all(|m| m.index < VALID));
    assert_eq!(b[3].model.segments.as_array().unwrap().len(), 2);
    assert_eq!(b[3].model.curves.as_array().unwrap().len(), 1);
    assert!(
        b.iter()
            .all(|m| m.wristband == fx::shipped_wristband(m.index))
    );
    let w = wristbands(b);
    assert_eq!(w.len(), 25);
    assert!(w.windows(2).all(|p| p[0] < p[1]));
}

#[tokio::test]
async fn a_race_on_an_empty_server_is_filled_with_built_ins_at_their_shipped_wristband() {
    setup();
    let run = start().await;
    let me = run.app.clone();
    career(&me, 64_000, 2).await;
    let r = results(&me, DRIVATAR, RACE, &race_params(11, 2)).await;
    // The caller's own XP total (64,000) is its wristband, whatever the bucket.
    assert_eq!(wristband(&r["playerData"]), 64_000);
    let list = infos(&r);
    assert_eq!(list.len(), 11);
    let mut names = HashSet::new();
    for i in list {
        assert_builtin(i, 2);
        // Only the asked skill's own models: 25 of them, so all 11.
        assert_eq!(index(i) % 5, 2);
        assert!(names.insert(i["GamerTag"].as_str().unwrap().to_owned()));
    }
    // A skill beyond the shipped ones (0..=4): any shipped skill, served at the asked 7.
    let r = results(&me, DRIVATAR, RACE, &race_params(30, 7)).await;
    let list = infos(&r);
    assert_eq!(list.len(), 30);
    for i in list {
        assert_builtin(i, 7);
    }
    let skills: HashSet<usize> = list.iter().map(|i| index(i) % 5).collect();
    assert!(skills.len() > 1, "{skills:?}");
    // One skill holds 25 models: a grid of skill 1 gets those only.
    let r = results(&me, DRIVATAR, RACE, &race_params(40, 1)).await;
    assert_eq!(infos(&r).len(), 25);
    // A grid above MAX_FOR_RACE (any skill) is clamped.
    let r = results(&me, DRIVATAR, RACE, &race_params(500, 9)).await;
    assert_eq!(infos(&r).len(), fi_node::game::drivatars::MAX_FOR_RACE);
    // A bucket beyond the 25 values: still its own XP.
    let r = results(&me, DRIVATAR, RACE, &bucket_params(9_999, 3, 1)).await;
    assert_eq!(wristband(&r["playerData"]), 64_000);
}

#[tokio::test]
async fn a_race_in_a_car_takes_built_ins_nearest_its_buckets_wristband() {
    setup();
    let run = start().await;
    // No skill filter (skillSelection 9) and five seats: the window is the 40 nearest
    // (8 values of 5 models each), so every one is within 4 steps of the 17th value.
    for _ in 0..8 {
        let r = results(&run.app, DRIVATAR, RACE, &bucket_params(17, 5, 9)).await;
        assert_eq!(infos(&r).len(), 5);
        for i in infos(&r) {
            assert_builtin(i, 7);
            assert!(wristband(i).abs_diff(nth_wristband(17)) <= 40_000, "{i}");
        }
    }
    // The same through the picker: near the lowest value, the 40 lowest-valued models only.
    let pool = builtins();
    let skip: HashSet<i64> = HashSet::new();
    let taken: HashSet<String> = HashSet::new();
    for seed in 0..20 {
        let picked = pick_builtins(
            pool,
            None,
            Some(fx::shipped_wristband(0)),
            10,
            &skip,
            &taken,
            seed,
        );
        assert_eq!(picked.len(), 10);
        assert!(
            picked
                .iter()
                .all(|b| u64::from(b.wristband) <= nth_wristband(7))
        );
        // With a skill: only that skill's, whatever the window.
        let picked = pick_builtins(
            pool,
            Some(3),
            Some(fx::shipped_wristband(0)),
            10,
            &skip,
            &taken,
            seed,
        );
        assert!(picked.iter().all(|b| b.skill == 3));
    }
    // Bucket 0 (Free Roam, car meets): no near filter, the skill's whole range, and the
    // caller's wristband the shipped one nearest the default.
    let r = results(&run.app, DRIVATAR, RACE, &bucket_params(0, 25, 2)).await;
    assert_eq!(infos(&r).len(), 25);
    let seen: HashSet<u64> = infos(&r).iter().map(wristband).collect();
    assert_eq!(seen.len(), 25);
    assert_eq!(
        wristband(&r["playerData"]),
        u64::from(default_wristband(pool))
    );
    assert_eq!(default_wristband(pool), DEFAULT_WRISTBAND);
}

#[tokio::test]
async fn a_player_without_xp_meets_built_ins_at_their_shipped_wristband() {
    setup();
    let run = start().await;
    let r = results(&run.app, DRIVATAR, RACE, &race_params(16, 0)).await;
    assert_eq!(infos(&r).len(), 16);
    for i in infos(&r) {
        assert_builtin(i, 0);
    }
}

#[tokio::test]
async fn real_drivatars_come_first_then_built_ins_up_to_the_asked_count() {
    setup();
    let run = start().await;
    let car = cars_for(fi_gamedb::Catalog::fh2(), 17)[1];
    let real = driver(&run, "Rhea", car).await;
    let other = driver(&run, "Otto", car).await;
    let r = results(&run.app, DRIVATAR, RACE, &race_params(8, 1)).await;
    let list = infos(&r);
    assert_eq!(list.len(), 8);
    let first: HashSet<u64> = list[..2].iter().map(xuid).collect();
    assert_eq!(first, HashSet::from([real.xuid, other.xuid]));
    // A real player's wristbandLevel is its XP total (`driver` plays at 5,000).
    for i in &list[..2] {
        assert_eq!(wristband(i), 5_000);
    }
    for i in &list[2..] {
        assert_builtin(i, 1);
    }
    // Asked fewer than the real ones: no built-in.
    let r = results(&run.app, DRIVATAR, RACE, &race_params(1, 1)).await;
    assert_eq!(infos(&r).len(), 1);
    assert_ne!(xuid(&infos(&r)[0]), 0);
}

#[tokio::test]
async fn built_ins_carry_xuid_zero_with_a_generated_name() {
    setup();
    let run = start().await;
    let r = results(&run.app, DRIVATAR, RACE, &race_params(10, 1)).await;
    assert_eq!(infos(&r).len(), 10);
    for i in infos(&r) {
        assert_eq!(xuid(i), 0);
        assert_builtin(i, 1);
    }
    // The game cannot name them in cachedDrivatars (XUID 0), and the old reserved XUIDs it may
    // still hold from an earlier reply exclude nothing: a full grid is still served.
    let old: Vec<u64> = (0..VALID)
        .filter(|i| i % 5 == 1)
        .map(|i| u64::try_from(builtin_xuid(i)).unwrap())
        .collect();
    let mut params = race_params(3, 1);
    params["cachedDrivatars"] = json!(old);
    let r = results(&run.app, DRIVATAR, RACE, &params).await;
    assert_eq!(infos(&r).len(), 3);
}

/// The cache's floor: [`CACHE_PER_SKILL`] of skill 0, then of 1, ... 4, each at its own skill.
fn assert_floor(list: &[Json]) {
    for (k, i) in list.iter().take(5 * CACHE_PER_SKILL).enumerate() {
        let skill = k / CACHE_PER_SKILL;
        assert_eq!(index(i) % 5, skill, "entry {k}");
        assert_builtin(i, skill as i64);
    }
}

#[tokio::test]
async fn the_cache_of_an_empty_server_is_the_built_ins() {
    setup();
    let run = start().await;
    let me = run.app.clone();
    career(&me, 9_000, 3).await;
    // The game asks 120.
    let r = results(&me, DRIVATAR, CACHE, &json!({"numberOfDrivatars": 120})).await;
    let list = infos(&r);
    assert_eq!(list.len(), 120);
    assert_floor(list);
    // The fill after the floor: built-ins at their own skill too.
    for i in &list[5 * CACHE_PER_SKILL..] {
        assert_builtin(i, (index(i) % 5) as i64);
    }
    let distinct: HashSet<&str> = list
        .iter()
        .map(|i| i["GamerTag"].as_str().unwrap())
        .collect();
    assert_eq!(distinct.len(), 120);
    // Asked more: never above what the game holds.
    let r = results(&me, DRIVATAR, CACHE, &json!({"numberOfDrivatars": 200})).await;
    assert_eq!(infos(&r).len(), MAX_FOR_CACHE);
    // Asked fewer than the floor: the floor cut, lowest skills first.
    let r = results(&me, DRIVATAR, CACHE, &json!({"numberOfDrivatars": 30})).await;
    let list = infos(&r);
    assert_eq!(list.len(), 30);
    assert_floor(list);
    // A real drivatar comes right after the floor, at the caller's difficulty.
    let real = driver(&run, "Cora", cars_for(fi_gamedb::Catalog::fh2(), 17)[2]).await;
    let r = results(&me, DRIVATAR, CACHE, &json!({"numberOfDrivatars": 120})).await;
    let list = infos(&r);
    assert_eq!(list.len(), 120);
    assert_floor(list);
    let at = 5 * CACHE_PER_SKILL;
    assert_eq!(xuid(&list[at]), real.xuid);
    assert_eq!(list[at]["UserSkillLevel"], json!(3));
    assert_eq!(wristband(&list[at]), 5_000, "a real player's XP total");
    assert!(
        list[..at]
            .iter()
            .chain(&list[at + 1..])
            .all(|i| xuid(i) == 0)
    );
    assert_eq!(
        results(&me, DRIVATAR, CACHE, &json!({"numberOfDrivatars": 0})).await["drivatarInfos"],
        json!([])
    );
}

#[test]
fn generated_names_are_distinct_short_and_xuids_reserved() {
    let names: HashSet<String> = (0..900).map(builtin_gamertag).collect();
    assert_eq!(names.len(), 900);
    assert!(names.iter().all(|n| (1..=15).contains(&n.chars().count())));
    assert_eq!(builtin_gamertag(7), builtin_gamertag(7));
    for i in [0, 124, 1023] {
        let x = u64::try_from(builtin_xuid(i)).unwrap();
        assert!(is_builtin_xuid(x));
        // Never an online profile's: the registry's XUID type refuses it.
        assert!(fi_domain::Xuid::new(x).is_err());
        // Below Xbox Live's 0x0009... range.
        assert!(x < 0x0009_0000_0000_0000);
    }
    assert!(!is_builtin_xuid(BUILTIN_XUID_BASE + BUILTIN_XUIDS));
    assert!(!is_builtin_xuid(ME));
}

#[test]
fn wristbands_come_from_the_shipped_values() {
    // Without built-ins: the default everywhere.
    assert_eq!(bucket_wristband(&[], 5), DEFAULT_WRISTBAND);
    assert_eq!(default_wristband(&[]), DEFAULT_WRISTBAND);
    setup();
    let pool = builtins();
    let w = wristbands(pool);
    for (bucket, k) in [
        (0, 0),
        (1, 1),
        (17, 17),
        (24, 24),
        (25, 24),
        (-3, 0),
        (i64::MAX, 24),
    ] {
        assert_eq!(bucket_wristband(pool, bucket), w[k], "bucket {bucket}");
    }
}

/// Opt-in: the install's own DefaultCache.bin (`FI_REAL_GAME_DIR`: its Mount folder; skipped
/// when unset) through the builder and the server's checks. Prints counts only: the file holds
/// real players' names and XUIDs, which neither side reads.
#[test]
fn a_real_default_cache_passes_the_checks() {
    // The process's game data first (its catalog's tracks check the segments).
    setup();
    let Some(mount) = std::env::var_os("FI_REAL_GAME_DIR").filter(|v| !v.is_empty()) else {
        eprintln!("FI_REAL_GAME_DIR unset: skipped");
        return;
    };
    let path = std::path::Path::new(&mount).join(fi_gamedata_build::drivatars::SOURCE);
    let t = fi_gamedata_build::drivatars::table(&std::fs::read(path).unwrap()).unwrap();
    let valid = fi_node::game::drivatars::parse_builtins(
        fi_xtsw::Schema::fh2(),
        fi_gamedb::Catalog::fh2(),
        &t.json,
    )
    .unwrap()
    .len();
    eprintln!(
        "built-in drivatars: {} written, {} left out by the builder, {valid} valid",
        t.written, t.skipped
    );
    assert_eq!(valid, t.written);
}

#[tokio::test]
async fn profile_settings_of_an_older_built_in_xuid_give_its_name() {
    setup();
    let run = start().await;
    let me = run.app.clone();
    career(&me, 9_000, 3).await;
    let r = results(&me, DRIVATAR, CACHE, &json!({"numberOfDrivatars": 20})).await;
    for i in infos(&r).iter().take(5) {
        let s = live(
            &me,
            "profile.xboxlive.com",
            &format!(
                "/users/xuid({})/profile/settings?settings=Gamertag",
                builtin_xuid(index(i))
            ),
            None,
        )
        .await;
        assert_eq!(s.status, 200);
        assert_eq!(
            s.json()["profileUsers"][0]["settings"][0]["value"],
            i["GamerTag"]
        );
    }
}
