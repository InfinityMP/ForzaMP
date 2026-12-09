//! Drivatars of every player of the server (OD-254 M2 S6; DESIGN.md §5.3 "Drivatars of other
//! players"): production's multi-player expectations (`saves-tests` `drivatars.rs` and the
//! drivatar case of `friends.rs`, over Postgres) re-pointed at `game.sqlite` through the router,
//! every owner's progression and garage synced the way the game does it (OnlineProfile.UpdateAll
//! and UpdateAllTables), and the replies compared byte for byte with the bytes recorded from production's fi-surfaces
//! builders. Not ported: profile modes and their baselines (OD-130, OD-142), modded sessions, CR-S59
//! paints and account states (none comes back, DESIGN.md §5.3). A banned owner's drivatar is
//! hidden through the registry's banned list. Synthetic names only.

mod common;

use axum::http::{Method, StatusCode};
use common::*;
use fi_node::game::drivatars::{DEFAULT_WRISTBAND, cars_for, decode_model};
use rusqlite::{OptionalExtension, params};
use serde_json::{Value as Json, json};

const DRIVATAR: &str = "Forza.WebServices.Drivatar";
const PROFILE: &str = "Forza.WebServices.OnlineProfile";
const SAVE: &str = "SaveDrivatarInformation";
const RACE: &str = "GetDrivatarInformationForRace";
const CACHE: &str = "GetDrivatarsForCache";

/// A SaveDrivatarInformation (production's test model): trained when its times are above 0.
fn model(trained: bool, segments: usize) -> Json {
    let base = |t: f64| {
        json!({"timeRatioMean": 1.03, "timeRatioVariance": 0.0, "timeRatioTime": t,
               "cornerCuttingMean": 0.0, "cornerCuttingTime": 0.0, "goingWideMean": 0.0,
               "goingWideTime": 0.0, "goingOffMean": 0.0, "goingOffTime": 0.0})
    };
    let t = if trained { 14.0 } else { 0.0 };
    json!({
        "info": {"base": base(t), "sideswipeMean": 0.2, "sideswipeTime": t, "lastUpdateTime": 95.0,
                 "lineSelectorCar": 1.0, "lineSelectorOffLine": 1.0, "racingLineOffsetMean": 0.4},
        "curveTypes": if trained { json!([{"base": base(3.0), "curveTypeId": 2}]) } else { json!([]) },
        "segmentInformation": (0..segments)
            .map(|i| json!({"base": base(t / 2.0), "localSegmentId": i, "trackId": 31}))
            .collect::<Vec<_>>(),
    })
}

/// The `wristbandLevel` of a caller without synced XP: this binary's game data holds no built-in
/// table, so it is the default (`builtin_drivatars.rs` covers the shipped values). A real
/// player's wristbandLevel is its XP total, the caller's own too when known.
const WRISTBAND: u32 = DEFAULT_WRISTBAND;

async fn results(c: &Client, key: &str, method: &str, params: &Json) -> Json {
    rpc(c, key, method, params)
        .await
        .unwrap_or_else(|e| panic!("{method}: Xls {e}"))
}

/// A synced career: `xp` (both places the game reports it) at difficulty `ai`.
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

/// The garage as the game syncs it: `(carId, numRaces)` rows with their `id`.
async fn garage(c: &Client, cars: &[(i64, i64)]) {
    let rows: Vec<Json> = cars
        .iter()
        .enumerate()
        .map(|(i, (car, races))| json!({"id": i + 1, "carId": car, "numRaces": races}))
        .collect();
    results(
        c,
        PROFILE,
        "UpdateAllTables",
        &json!({"transactionId": 1, "garageCars": rows}),
    )
    .await;
}

async fn upload(c: &Client, trained: bool, segments: usize) {
    let r = results(c, DRIVATAR, SAVE, &model(trained, segments)).await;
    assert_eq!(r, json!({}), "SaveDrivatarInformation has no _Results");
}

/// A player whose drivatar is served: synced, a garage, a trained upload.
async fn driver(run: &Run, name: &str, cars: &[(i64, i64)], xp: u64, ai: u64) -> Client {
    let p = run.player(name).await;
    career(&p, xp, ai).await;
    garage(&p, cars).await;
    upload(&p, true, 2).await;
    p
}

async fn race(c: &Client, params: Json) -> Json {
    results(c, DRIVATAR, RACE, &params).await
}

async fn cache(c: &Client, n: i32) -> Json {
    results(c, DRIVATAR, CACHE, &json!({"numberOfDrivatars": n})).await
}

fn race_params(bucket: i64, n: i32) -> Json {
    json!({"bucketId": bucket, "numberOfDrivatars": n, "skillSelection": 1,
           "cachedDrivatars": [], "cachedDrivatarsNewCars": []})
}

fn xuids(infos: &Json) -> Vec<u64> {
    infos
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["Xuid"].as_u64().unwrap())
        .collect()
}

/// The stored row of `c`: its model's bytes, whether it is trained, the uploads it took.
fn stored(run: &Run, c: &Client) -> Option<(Vec<u8>, bool, i64)> {
    run.db()
        .query_row(
            "SELECT model, trained, saves FROM game_drivatar WHERE xuid = ?1",
            params![i64::try_from(c.xuid).unwrap()],
            |r| Ok((r.get(0)?, r.get::<_, i64>(1)? == 1, r.get(2)?)),
        )
        .optional()
        .unwrap()
}

/// `a` and `b` become friends through the seat API (a request each way).
async fn befriend(run: &Run, a: &Client, b: &Client) {
    for (from, to) in [(a, b), (b, a)] {
        let t = seat(
            &run.router,
            Method::POST,
            "/seat/v1/presence",
            None,
            json!({"name": from.tag, "pin": PIN}),
        )
        .await;
        assert_eq!(t.status, StatusCode::OK, "{:?}", t.json());
        let token = t.json()["token"].as_str().unwrap().to_owned();
        let r = seat(
            &run.router,
            Method::POST,
            "/seat/v1/friends",
            Some(&token),
            json!({"name": to.tag}),
        )
        .await;
        assert_eq!(r.status, StatusCode::OK, "{:?}", r.json());
    }
}

#[tokio::test]
async fn an_upload_is_stored_once_with_its_fact() {
    let run = start().await;
    let p = run.app.clone();
    let id = next_id();
    let first = model(true, 3);
    let a = rpc_with(&p, DRIVATAR, SAVE, &first, &p.key, &id, None).await;
    assert_eq!(outcome(&a, DRIVATAR, SAVE), Ok(json!({})));
    let (bytes, trained, saves) = stored(&run, &p).unwrap();
    let m = decode_model(fi_xtsw::Schema::fh2(), &bytes).unwrap();
    assert_eq!(
        (m.segments.as_array().unwrap().len(), trained, saves),
        (3, true, 1)
    );
    // Production's checked model, byte for byte (the stored encoding other games receive).
    assert_eq!(bytes.clone(), fxb("drivatars.1"));
    assert_eq!(format!("{:?}", trained), fxd("drivatars.2"));
    // The same request id again, even with another body: answered the same, nothing written.
    let again = rpc_with(&p, DRIVATAR, SAVE, &model(false, 0), &p.key, &id, None).await;
    assert_eq!((again.status, &again.body), (a.status, &a.body));
    assert_eq!(stored(&run, &p), Some((bytes, true, 1)));
    let facts: i64 = run
        .db()
        .query_row("SELECT count(*) FROM fact", [], |r| r.get(0))
        .unwrap();
    assert_eq!(facts, 1);
    // A new request id replaces the drivatar (here with an untrained one).
    upload(&p, false, 0).await;
    let (bytes, trained, saves) = stored(&run, &p).unwrap();
    assert_eq!(
        (
            decode_model(fi_xtsw::Schema::fh2(), &bytes)
                .unwrap()
                .segments,
            trained,
            saves
        ),
        (json!([]), false, 2)
    );
    // Over the game's capacities: the first 20 curves and 200 segments are kept.
    let mut big = model(true, 230);
    big["curveTypes"] = Json::Array(
        (0..25)
            .map(|i| json!({"base": {"timeRatioTime": 1.0}, "curveTypeId": i}))
            .collect(),
    );
    results(&p, DRIVATAR, SAVE, &big).await;
    let (bytes, _, saves) = stored(&run, &p).unwrap();
    let m = decode_model(fi_xtsw::Schema::fh2(), &bytes).unwrap();
    assert_eq!(
        (
            m.curves.as_array().unwrap().len(),
            m.segments.as_array().unwrap().len(),
            saves
        ),
        (20, 200, 3)
    );
}

/// What another player's game receives was checked on the way in: extreme numbers clamped,
/// segments on unknown tracks or with ids out of range and curves of unknown types dropped.
#[tokio::test]
async fn an_upload_is_checked_before_others_receive_it() {
    let run = start().await;
    let viewer = run.app.clone();
    let cars = cars_for(fi_gamedb::Catalog::fh2(), 17);
    let p = run.player(MATE_TAG).await;
    career(&p, 8_000, 2).await;
    garage(&p, &[(cars[1], 2)]).await;
    let mut up = model(true, 2);
    up["info"]["temperamentMean"] = json!(3.0e38);
    up["info"]["sideswipeTime"] = json!(-50.0);
    up["info"]["base"]["timeRatioVariance"] = json!(-1.0);
    up["info"]["lineSelectorCar"] = json!(-3.0e38);
    up["segmentInformation"].as_array_mut().unwrap().extend([
        json!({"base": {"timeRatioTime": 1.0}, "localSegmentId": 4, "trackId": 99_999}),
        json!({"base": {"timeRatioTime": 1.0}, "localSegmentId": -4, "trackId": 31}),
        json!({"base": {"timeRatioTime": 1.0}, "localSegmentId": 10_000, "trackId": 31}),
    ]);
    up["curveTypes"].as_array_mut().unwrap().extend([
        json!({"base": {"timeRatioTime": 1.0}, "curveTypeId": 256}),
        json!({"base": {"timeRatioTime": 1.0}, "curveTypeId": -1}),
    ]);
    results(&p, DRIVATAR, SAVE, &up).await;
    let (bytes, trained, _) = stored(&run, &p).unwrap();
    assert!(trained);
    let m = decode_model(fi_xtsw::Schema::fh2(), &bytes).unwrap();
    assert_eq!(
        (
            m.segments.as_array().unwrap().len(),
            m.curves.as_array().unwrap().len()
        ),
        (2, 1)
    );
    let r = race(&viewer, race_params(17, 16)).await;
    let info = &r["drivatarInfos"][0];
    assert_eq!(info["Xuid"], json!(p.xuid));
    let ui = &info["UserInfo"];
    assert_eq!(
        (
            &ui["temperamentMean"],
            &ui["sideswipeTime"],
            &ui["base"]["timeRatioVariance"],
            &ui["lineSelectorCar"]
        ),
        (&json!(10.0), &json!(0.0), &json!(0.0), &json!(-100.0))
    );
    assert_eq!(info["Segments"].as_array().unwrap().len(), 2);
    assert_eq!(info["Curves"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn a_race_serves_trained_drivatars_with_their_owners_progression() {
    let run = start().await;
    let bucket_cars = cars_for(fi_gamedb::Catalog::fh2(), 17);
    let (a_car, b_car) = (bucket_cars[1], bucket_cars[2]);
    let viewer = run.app.clone();
    // Most-raced car of the bucket: b_car.
    let a = driver(&run, "Arda", &[(a_car, 2), (b_car, 9)], 64_000, 3).await;
    // No car of bucket 17 in the garage: the game's pick (BUG-0003), never the bucket's hero car.
    let other_bucket = cars_for(fi_gamedb::Catalog::fh2(), 11)[0];
    let e = driver(&run, "Emre", &[(other_bucket, 30)], 9_000, 1).await;
    // Untrained, never synced, a career of zero XP: left out.
    let untrained = run.player("Unta").await;
    career(&untrained, 64_000, 3).await;
    garage(&untrained, &[(a_car, 1)]).await;
    upload(&untrained, false, 2).await;
    let unsynced = run.player("Unsy").await;
    garage(&unsynced, &[(a_car, 1)]).await;
    upload(&unsynced, true, 2).await;
    let zero = run.player("Zero").await;
    career(&zero, 0, 3).await;
    garage(&zero, &[(a_car, 1)]).await;
    upload(&zero, true, 2).await;

    let r = race(&viewer, race_params(17, 16)).await;
    // Most recently trained first: e, then a.
    assert_eq!(xuids(&r["drivatarInfos"]), [e.xuid, a.xuid]);
    let info = &r["drivatarInfos"][1];
    assert_eq!(info["GamerTag"], "Arda");
    assert_eq!(
        (
            &info["CarId"],
            &info["BucketId"],
            &info["LiveryId"],
            &info["TuneId"]
        ),
        (&json!(b_car), &json!(17), &json!(0), &json!(0))
    );
    // The caller's difficulty (skillSelection 1), the owner's XP total as wristbandLevel.
    assert_eq!(
        (
            &info["UserSkillLevel"],
            &info["wristbandLevel"],
            &info["IsFriend"]
        ),
        (&json!(1), &json!(64_000), &json!(false))
    );
    assert_eq!(info["Segments"].as_array().unwrap().len(), 2);
    assert_eq!(info["Curves"].as_array().unwrap().len(), 1);
    assert_eq!(info["UserInfo"]["sideswipeTime"], 14.0);
    let info = &r["drivatarInfos"][0];
    assert_eq!(
        (
            &info["CarId"],
            &info["BucketId"],
            &info["UserSkillLevel"],
            &info["wristbandLevel"]
        ),
        (&json!(-1), &json!(0), &json!(1), &json!(9_000))
    );
    assert!(fi_xtsw::valid_datetime(r["currentTime"].as_str().unwrap()));
    // The caller has no drivatar and no XP: the minimal playerData, at the race's wristband.
    let pd = &r["playerData"];
    assert_eq!(
        (
            &pd["GamerTag"],
            &pd["Xuid"],
            &pd["UserSkillLevel"],
            &pd["CarId"],
            &pd["wristbandLevel"]
        ),
        (
            &json!(ME_TAG),
            &json!(viewer.xuid),
            &json!(1),
            &json!(0),
            &json!(WRISTBAND)
        )
    );
    assert_eq!(pd["Segments"], json!([]));
    // A selection beyond the game's difficulties: others at the highest, playerData as sent.
    let mut hard = race_params(17, 16);
    hard["skillSelection"] = json!(9);
    let r = race(&viewer, hard).await;
    assert_eq!(
        (
            &r["drivatarInfos"][0]["UserSkillLevel"],
            &r["drivatarInfos"][1]["UserSkillLevel"],
            &r["playerData"]["UserSkillLevel"]
        ),
        (&json!(7), &json!(7), &json!(9))
    );
    // "Any" bucket (the game sends 0): the most-raced bucketed car, BucketId 0.
    let r = race(&viewer, race_params(0, 16)).await;
    assert_eq!(xuids(&r["drivatarInfos"]), [e.xuid, a.xuid]);
    assert_eq!(
        (
            &r["drivatarInfos"][0]["CarId"],
            &r["drivatarInfos"][0]["BucketId"]
        ),
        (&json!(other_bucket), &json!(0))
    );
    assert_eq!(r["drivatarInfos"][1]["CarId"], json!(b_car));
    // A bucket the catalog does not know: both, each with the game's pick (never a made-up car).
    let r = race(&viewer, race_params(9_999, 16)).await;
    assert_eq!(xuids(&r["drivatarInfos"]), [e.xuid, a.xuid]);
    for i in r["drivatarInfos"].as_array().unwrap() {
        assert_eq!((&i["CarId"], &i["BucketId"]), (&json!(-1), &json!(0)));
    }
    // numberOfDrivatars bounds the grid.
    let r = race(&viewer, race_params(17, 1)).await;
    assert_eq!(xuids(&r["drivatarInfos"]), [e.xuid]);
    let r = race(&viewer, race_params(17, 0)).await;
    assert_eq!(r["drivatarInfos"], json!([]));
    // The owner's own grid: its drivatar is playerData (trained or not), never one of the others.
    let r = race(&a, race_params(17, 16)).await;
    assert_eq!(xuids(&r["drivatarInfos"]), [e.xuid]);
    let pd = &r["playerData"];
    assert_eq!(
        (
            &pd["Xuid"],
            &pd["CarId"],
            &pd["BucketId"],
            &pd["UserSkillLevel"],
            &pd["wristbandLevel"]
        ),
        (
            &json!(a.xuid),
            &json!(0),
            &json!(17),
            &json!(1),
            &json!(64_000)
        )
    );
    assert_eq!(pd["Segments"].as_array().unwrap().len(), 2);
    let r = race(&untrained, race_params(17, 16)).await;
    assert_eq!(r["playerData"]["Xuid"], json!(untrained.xuid));
    assert_eq!(r["playerData"]["UserInfo"]["sideswipeTime"], 0.0);
    assert_eq!(r["playerData"]["Segments"].as_array().unwrap().len(), 2);
    assert_eq!(r["playerData"]["wristbandLevel"], json!(64_000));
    // An owner with XP and no difficulty synced is served: the owner's difficulty is not used.
    let no_assists = run.player("Noas").await;
    results(
        &no_assists,
        PROFILE,
        "UpdateAll",
        &json!({"compareStats": [{"wristbandLevel": 777}], "playerRaceHistory": [{"xp": 777}]}),
    )
    .await;
    garage(&no_assists, &[(a_car, 5)]).await;
    upload(&no_assists, true, 1).await;
    let r = race(&viewer, race_params(17, 16)).await;
    assert_eq!(
        xuids(&r["drivatarInfos"]),
        [no_assists.xuid, e.xuid, a.xuid]
    );
    assert_eq!(
        (
            &r["drivatarInfos"][0]["wristbandLevel"],
            &r["drivatarInfos"][0]["UserSkillLevel"]
        ),
        (&json!(777), &json!(1))
    );
}

/// BUG-0003 (2026-10-31): an S1 race of bucket 12 with eleven drivatars. Owners with a car of
/// the bucket bring it; the others carry the game's pick (`-1`, `BucketId` 0): never one car for
/// the whole grid.
#[tokio::test]
async fn a_bucket_race_never_puts_every_drivatar_in_the_same_car() {
    let run = start().await;
    let bucket = cars_for(fi_gamedb::Catalog::fh2(), 12);
    let (diablo, ctr2, f40, f50) = (325, 1515, 340, 342);
    assert_eq!(bucket[0], diablo, "the bucket's first hero car");
    let viewer = run.app.clone();
    let other = cars_for(fi_gamedb::Catalog::fh2(), 17)[1];
    let mut real = Vec::new();
    for (n, car) in [ctr2, f40, f50].into_iter().enumerate() {
        // The most-raced car of the bucket counts, whatever else the garage races more.
        real.push(
            driver(
                &run,
                &format!("Real{n}"),
                &[(car, 5), (other, 50)],
                20_000,
                2,
            )
            .await,
        );
    }
    let mut picked = Vec::new();
    for n in 0..8 {
        // Garages without a car of bucket 12 (one empty).
        let garage: Vec<(i64, i64)> = if n == 0 { Vec::new() } else { vec![(other, 9)] };
        picked.push(driver(&run, &format!("Pick{n}"), &garage, 20_000, 2).await);
    }
    let r = race(&viewer, race_params(12, 11)).await;
    let infos = r["drivatarInfos"].as_array().unwrap();
    assert_eq!(infos.len(), 11);
    let car_of = |p: &Client| {
        let i = infos.iter().find(|i| i["Xuid"] == json!(p.xuid)).unwrap();
        (
            i["CarId"].as_i64().unwrap(),
            i["BucketId"].as_i64().unwrap(),
        )
    };
    for (p, car) in real.iter().zip([ctr2, f40, f50]) {
        assert_eq!(car_of(p), (car, 12), "the owner's real car of the bucket");
    }
    for p in &picked {
        assert_eq!(car_of(p), (-1, 0), "the game's pick");
    }
    let cars: std::collections::HashSet<i64> =
        infos.iter().map(|i| i["CarId"].as_i64().unwrap()).collect();
    assert!(cars.len() > 1 && !cars.contains(&diablo), "{cars:?}");
}

#[tokio::test]
async fn cached_drivatars_come_again_only_with_a_new_car() {
    let run = start().await;
    let cars = cars_for(fi_gamedb::Catalog::fh2(), 17);
    let viewer = run.app.clone();
    let a = driver(&run, "Ana", &[(cars[1], 3)], 5_000, 2).await;
    let b = driver(&run, "Bea", &[(cars[2], 3)], 5_000, 2).await;
    let c = driver(&run, "Cid", &[(cars[3], 3)], 5_000, 2).await;
    let mut params = race_params(17, 16);
    params["cachedDrivatars"] = json!([a.xuid, b.xuid, 2_535_199_999_999_999u64]);
    params["cachedDrivatarsNewCars"] = json!([b.xuid]);
    let r = race(&viewer, params).await;
    assert_eq!(xuids(&r["drivatarInfos"]), [c.xuid, b.xuid]);
}

/// Without the built-in drivatars' table (this binary's game data has none; OD-254 built-in
/// drivatars, `builtin_drivatars.rs`), a race or the cache answers the real players only.
#[tokio::test]
async fn only_real_drivatars_are_served() {
    let run = start().await;
    let cars = cars_for(fi_gamedb::Catalog::fh2(), 17);
    let viewer = run.app.clone();
    career(&viewer, 50_000, 2).await;
    garage(&viewer, &[(cars[1], 3)]).await;
    upload(&viewer, true, 2).await;
    let real = driver(&run, MATE_TAG, &[(cars[2], 3)], 5_000, 2).await;
    let r = race(&viewer, race_params(17, 16)).await;
    assert_eq!(xuids(&r["drivatarInfos"]), [real.xuid]);
    let r = cache(&viewer, 120).await;
    assert_eq!(xuids(&r["drivatarInfos"]), [real.xuid]);
}

#[tokio::test]
async fn the_cache_takes_any_bucket_and_never_the_caller() {
    let run = start().await;
    let cars = cars_for(fi_gamedb::Catalog::fh2(), 17);
    let other = cars_for(fi_gamedb::Catalog::fh2(), 11)[1];
    let a = driver(&run, "Ana", &[(cars[1], 3), (other, 8)], 12_000, 4).await;
    let b = driver(&run, "Bea", &[(cars[2], 1)], 3_000, 0).await;
    // Untrained: never cached.
    let u = run.player("Uli").await;
    career(&u, 3_000, 0).await;
    garage(&u, &[(cars[2], 1)]).await;
    upload(&u, false, 1).await;
    // At the caller's own difficulty (a races at 4, u at 0), each with its owner's XP total.
    let r = cache(&a, 120).await;
    assert_eq!(xuids(&r["drivatarInfos"]), [b.xuid]);
    assert_eq!(r["drivatarInfos"][0]["UserSkillLevel"], json!(4));
    let r = cache(&u, 120).await;
    assert_eq!(xuids(&r["drivatarInfos"]), [b.xuid, a.xuid]);
    let info = &r["drivatarInfos"][1];
    assert_eq!(
        (
            &info["CarId"],
            &info["BucketId"],
            &info["UserSkillLevel"],
            &info["wristbandLevel"]
        ),
        (&json!(other), &json!(0), &json!(0), &json!(12_000))
    );
    // A caller that never synced a difficulty: the game's default, 1.
    let fresh = run.app.clone();
    let r = cache(&fresh, 120).await;
    assert_eq!(
        r["drivatarInfos"]
            .as_array()
            .unwrap()
            .iter()
            .map(|i| i["UserSkillLevel"].as_i64().unwrap())
            .collect::<Vec<_>>(),
        [1, 1]
    );
    assert_eq!(xuids(&cache(&u, 1).await["drivatarInfos"]), [b.xuid]);
    assert_eq!(cache(&u, 0).await["drivatarInfos"], json!([]));
    assert_eq!(cache(&u, -5).await["drivatarInfos"], json!([]));
}

/// The friends of the registry come first with `IsFriend` (production's `friends.rs`
/// `drivatars_bring_friends_first_with_is_friend`): the friend trained first, so the stranger is
/// the more recent, and the friend still leads. A banned friend is hidden; an unban brings it
/// back, still a friend.
#[tokio::test]
async fn drivatars_bring_friends_first_with_is_friend() {
    let run = start().await;
    let car = cars_for(fi_gamedb::Catalog::fh2(), 17)[1];
    let me = run.app.clone();
    let friend = driver(&run, "Frida", &[(car, 3)], 5_000, 2).await;
    let stranger = driver(&run, "Stan", &[(car, 3)], 5_000, 2).await;
    let banned = driver(&run, "Bann", &[(car, 3)], 5_000, 2).await;
    let race_all = race_params(17, 64);
    let infos = |r: &Json| r["drivatarInfos"].as_array().unwrap().clone();
    let flag = |list: &[Json], x: u64| {
        list.iter()
            .find(|i| i["Xuid"].as_u64() == Some(x))
            .map(|i| i["IsFriend"].clone())
    };
    // Without friends: nobody is a friend.
    let list = infos(&race(&me, race_all.clone()).await);
    assert!(list.iter().all(|i| i["IsFriend"] == false));
    assert!(flag(&list, friend.xuid).is_some() && flag(&list, stranger.xuid).is_some());
    befriend(&run, &me, &friend).await;
    befriend(&run, &me, &banned).await;
    run.node
        .lobby
        .registry()
        .ban("Bann", false, now_ms())
        .unwrap()
        .unwrap();
    for (method, params) in [
        (RACE, race_all.clone()),
        (CACHE, json!({"numberOfDrivatars": 200})),
    ] {
        let list = infos(&results(&me, DRIVATAR, method, &params).await);
        assert_eq!(list[0]["Xuid"], friend.xuid, "{method}: the friend first");
        assert_eq!(list[0]["IsFriend"], true, "{method}");
        assert_eq!(list[0]["GamerTag"], "Frida");
        assert_eq!(flag(&list, stranger.xuid), Some(json!(false)), "{method}");
        assert_eq!(flag(&list, banned.xuid), None, "{method}: banned, hidden");
        assert_eq!(
            list.iter().filter(|i| i["IsFriend"] == true).count(),
            1,
            "{method}"
        );
    }
    assert!(run.node.lobby.registry().unban("Bann").unwrap());
    let list = infos(&race(&me, race_all.clone()).await);
    assert_eq!(flag(&list, banned.xuid), Some(json!(true)), "unbanned");
    // The friend sees the caller's drivatar first too, once it has one.
    career(&me, 1_000, 1).await;
    upload(&me, true, 1).await;
    let list = infos(&race(&friend, race_all).await);
    assert_eq!(
        (&list[0]["Xuid"], &list[0]["IsFriend"]),
        (&json!(me.xuid), &json!(true))
    );
}

/// A self delete purges the player's drivatar: nobody's grid brings it again.
#[tokio::test]
async fn a_deleted_players_drivatar_is_gone_for_everyone() {
    let run = start().await;
    let car = cars_for(fi_gamedb::Catalog::fh2(), 17)[1];
    let gone = driver(&run, "Gone", &[(car, 3)], 5_000, 2).await;
    let kept = driver(&run, "Kept", &[(car, 3)], 5_000, 2).await;
    let r = race(&run.app, race_params(17, 16)).await;
    assert_eq!(xuids(&r["drivatarInfos"]), [kept.xuid, gone.xuid]);
    let d = seat(
        &run.router,
        Method::DELETE,
        "/seat/v1/profiles/Gone",
        None,
        json!({"pin": PIN}),
    )
    .await;
    assert_eq!(d.status, StatusCode::NO_CONTENT, "{:?}", d.json());
    assert_eq!(stored(&run, &gone), None);
    let r = race(&run.app, race_params(17, 16)).await;
    assert_eq!(xuids(&r["drivatarInfos"]), [kept.xuid]);
}

/// The replies equal production's builders' bytes: the cache exactly, the race with its
/// `currentTime` (the clock of each server) taken from ours.
#[tokio::test]
async fn replies_equal_productions_bytes() {
    let run = start().await;
    let me = run.app.clone();
    career(&me, 2_500, 3).await;
    upload(&me, false, 1).await;
    let bucket = cars_for(fi_gamedb::Catalog::fh2(), 17);
    let friend = driver(&run, "Frida", &[(bucket[1], 3)], 5_000, 2).await;
    let _other = driver(
        &run,
        "Otto",
        &[(cars_for(fi_gamedb::Catalog::fh2(), 11)[0], 30)],
        9_000,
        1,
    )
    .await;
    befriend(&run, &me, &friend).await;
    let ours = rpc_raw(&me, DRIVATAR, CACHE, &json!({"numberOfDrivatars": 200})).await;
    // The owners' XP as `wristbandLevel`, as production serves it.
    let levels: Vec<(i64, i64)> = [2_500, 5_000, 9_000]
        .into_iter()
        .map(|xp| (xp, xp))
        .collect();
    let want = retimed_numbers(&fxb("drivatars.3"), DRIVATAR, CACHE, &levels);
    assert_eq!(as_recorded(&ours.body), want, "GetDrivatarsForCache");
    // A race of bucket 17: the friend with its car, the other with the game's pick; playerData
    // the caller's own untrained drivatar at its XP total.
    let ours = rpc_raw(&me, DRIVATAR, RACE, &race_params(17, 16)).await;
    let decoded = outcome(&ours, DRIVATAR, RACE).unwrap();
    // The race carries the server's own clock: both sides are moved to one fixed instant.
    let fixed_time =
        fi_node::game::forza::game_time(fi_domain::UnixMs::from_millis(1_794_000_000_123));
    let moved = retimed(
        &ours.body,
        DRIVATAR,
        RACE,
        decoded["currentTime"].as_str().unwrap(),
        fixed_time.as_str().unwrap(),
    );
    let want = retimed_numbers(&fxb("drivatars.4"), DRIVATAR, RACE, &levels);
    assert_eq!(as_recorded(&moved), want, "GetDrivatarInformationForRace");
}
