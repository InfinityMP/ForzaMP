//! Forza Horizon 3's drivatars and sharing on the game plane (OD-254 FH3, S-FH3-5): FH2's
//! drivatar handlers answer FH3 over FH3's schema, catalog and store file (FH3's model without
//! curves and segments, its race request's `allowedCars`, `xuidsToExclude`,
//! `fetchCarsForCachedDrivatars`, `useCacheOnly`, the record's `WristbandLevel`); FH3's versioned
//! liveries and vinyl groups are kept as sent but never handed out (their format has no validator:
//! `fi_node::game::opaque`), the Storefront's listings over FH3's store never name one, hostile
//! uploads are refused within bounds, and nothing of one game reaches the other. The compare stats
//! are dropped (owner, 2026-12-04): they answer an empty success.
//!
//! The FH3 schema here is FH2's (the tree's game data) with FH3's wire differences of these
//! methods applied, in its own game data folder with the synthetic catalog
//! (`fi_gamedata_build_tests::fh3_catalog_json`); this binary loads no other FH3 schema.
//! Synthetic names, XUIDs, ids and bytes only.

mod common;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use common::*;
use fi_auth::keys::SigningKeys;
use fi_gamedata_build_tests::FH3_CARS;
use fi_lobby::clock::FakeClock;
use fi_lobby::config::{Keys, Settings};
use fi_node::Node;
use fi_node::game::GamePlane;
use fi_peerdata_tests::{container, design};
use fi_registry::Registry;
use fi_registry::secrets::{IpHashKey, Peppers};
use fi_xtsw::{Envelope, Schema, decode_results, encode_params, parse_envelope};
use rusqlite::Connection;
use serde_json::{Value as Json, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

const HOST: &str = "gameservices.fh3.forzamotorsport.net";
const PATH: &str = "/Services.FH3Release/o.xtsw";
const DRIVATAR: &str = "Forza.WebServices.Drivatar";
const PROFILE: &str = "Forza.WebServices.OnlineProfile";
const CV: &str = "Forza.WebServices.ContentVersioning";
const SF: &str = "Forza.WebServices.Storefront";
const SL: &str = "Forza.WebServices.StorefrontLivery";
const FH3_STORE: &str = "game-fh3.sqlite";

fn keys() -> Keys {
    use base64::Engine;
    let b64 = |b: &[u8]| base64::engine::general_purpose::STANDARD.encode(b);
    Keys {
        peppers: Peppers::single([7; 32]),
        ip_key: IpHashKey::new([9; 32]),
        grant: SigningKeys::parse("G", &format!("g1:{}", b64(&[0x42; 32]))).unwrap(),
    }
}

fn field(name: &str, kind: &str) -> Json {
    json!({ "name": name, "kind": kind })
}

fn array(name: &str, elem: &str) -> Json {
    json!({ "name": name, "kind": "array", "elem": { "kind": elem } })
}

fn blob(name: &str, max: usize) -> Json {
    json!({ "name": name, "kind": "blob", "max_len": max })
}

fn params_of(fields: Vec<Json>) -> Json {
    json!({ "kind": "struct", "fields": fields })
}

/// FH2's schema with FH3's wire differences of the methods under test (A-game-plane's schema
/// diff of these rows).
fn fh3_schema() -> Json {
    let text = std::fs::read_to_string(data_dir().join(fi_xtsw::FH2_SCHEMA_FILE)).unwrap();
    let mut s: Json = serde_json::from_str(&text).unwrap();
    let types = &mut s["types"];
    // Club ids are guids everywhere.
    for (_, t) in types.as_object_mut().unwrap().iter_mut() {
        for f in t["fields"].as_array_mut().into_iter().flatten() {
            if f["name"] == "clubId" && f["kind"] == "i32" {
                f["kind"] = "guid".into();
            }
        }
    }
    // The drivatar record: `WristbandLevel` and four appended fields.
    let rec = types["DrivatarRacingInfo"]["fields"]
        .as_array_mut()
        .unwrap();
    for f in rec.iter_mut() {
        if f["name"] == "wristbandLevel" {
            f["name"] = "WristbandLevel".into();
        }
    }
    rec.extend([
        field("TotalCredits", "u64"),
        field("TotalXP", "u64"),
        field("TotalSkills", "u64"),
        json!({ "name": "UserData", "kind": "struct", "type": "UserData" }),
    ]);
    // The model without its curves and segments.
    types["ForzaWebServicesDrivatarSaveDrivatarInformation_Parameters"]["fields"]
        .as_array_mut()
        .unwrap()
        .retain(|f| f["name"] == "info");
    // The race request.
    types["ForzaWebServicesDrivatarGetDrivatarInformationForRace_Parameters"] = params_of(vec![
        field("callingPlayerXuid", "u64"),
        field("numberOfDrivatars", "i32"),
        field("skillSelection", "i32"),
        array("cachedDrivatars", "u64"),
        field("fetchCarsForCachedDrivatars", "bool"),
        array("xuidsToExclude", "u64"),
        array("allowedCars", "i32"),
        field("useCacheOnly", "bool"),
    ]);
    types["ForzaWebServicesDrivatarUpdateHiredStatus_Parameters"] =
        params_of(vec![field("xuid", "u64"), field("status", "i32")]);
    // ContentVersioning: the blobs travel in the create, two deletes.
    types["ForzaContentVersioningCreateVersionedLivery_Parameters"] = params_of(vec![
        field("fileName", "string"),
        field("carId", "i32"),
        field("numberOfLayers", "i16"),
        field("isLocked", "bool"),
        blob("thumbnailData", 409_600),
        blob("liveryData", 1_048_576),
    ]);
    types["ForzaContentVersioningCreateVersionedLayerGroup_Parameters"] = params_of(vec![
        field("fileName", "string"),
        field("numberOfLayers", "i16"),
        field("isLocked", "bool"),
        blob("thumbnail", 409_600),
        blob("data", 1_048_576),
    ]);
    types["ForzaContentVersioningDeleteVersionedLivery_Parameters"] =
        params_of(vec![field("versionedLiveryId", "i64")]);
    types["ForzaContentVersioningDeleteVersionedLayerGroup_Parameters"] =
        params_of(vec![field("versionedLayerGroupId", "i64")]);
    // The Storefront's new methods.
    types["ForzaStorefrontIncrementDownloads_Parameters"] = params_of(vec![field("fileId", "i32")]);
    types["ForzaStorefrontBatchIncrementDownloads_Parameters"] =
        params_of(vec![field("fileCount", "i32"), array("fileIds", "i32")]);
    types["ForzaStorefrontIncrementUsageByXuids_Parameters"] =
        params_of(vec![field("fileType", "i32"), array("xuids", "u64")]);
    types["ForzaStorefrontGetShowroomStats_Parameters"] = params_of(vec![field("xuid", "u64")]);
    types["ForzaShowroomStats"] = params_of(vec![
        field("NumberSharedLiveries", "u32"),
        field("IsFollowedByCaller", "bool"),
    ]);
    types["ForzaStorefrontGetShowroomStats_Results"] = params_of(vec![
        json!({ "name": "showroomStats", "kind": "struct", "type": "ForzaShowroomStats" }),
    ]);
    types["ForzaStorefrontGetFollowedCreators_Parameters"] =
        params_of(vec![field("maxResults", "u32")]);
    types["ForzaStorefrontGetFollowedCreators_Results"] = params_of(vec![json!({
        "name": "followedCreators", "kind": "array",
        "elem": { "kind": "struct", "type": "UserData" } })]);
    let services = &mut s["services"];
    let add = |services: &mut Json, class: &str, method: &str, params: &str, results: Json| {
        services[class]["methods"][method] = json!({ "params": params, "results": results });
    };
    add(
        services,
        DRIVATAR,
        "UpdateHiredStatus",
        "ForzaWebServicesDrivatarUpdateHiredStatus_Parameters",
        Json::Null,
    );
    for (m, ty) in [
        (
            "DeleteVersionedLivery",
            "ForzaContentVersioningDeleteVersionedLivery_Parameters",
        ),
        (
            "DeleteVersionedLayerGroup",
            "ForzaContentVersioningDeleteVersionedLayerGroup_Parameters",
        ),
    ] {
        add(services, CV, m, ty, Json::Null);
    }
    for m in [
        "IncrementDownloads",
        "BatchIncrementDownloads",
        "IncrementUsageByXuids",
    ] {
        add(
            services,
            SF,
            m,
            &format!("ForzaStorefront{m}_Parameters"),
            Json::Null,
        );
    }
    for m in ["GetShowroomStats", "GetFollowedCreators"] {
        add(
            services,
            SF,
            m,
            &format!("ForzaStorefront{m}_Parameters"),
            json!(format!("ForzaStorefront{m}_Results")),
        );
    }
    s
}

fn schema() -> Schema {
    Schema::from_json(&fh3_schema().to_string()).unwrap()
}

/// A synthetic FH3 Storefront keywords table (`fi_node::game::fh3::KEYWORDS_FILE`'s shape).
const KEYWORDS: &str =
    r#"{"keywords": [["SYNTH SHAPE", 0], ["SYNTH STYLE", 1], ["SYNTH OTHER", 1]]}"#;

/// FH3's game data folder under `root`: the schema, the published settings table, the synthetic
/// catalog and keywords table, and the manifest.
fn fh3_data(root: &Path) -> PathBuf {
    let dir = root.join("gamedata-fh3");
    std::fs::create_dir_all(dir.join("fh3")).unwrap();
    let text = fh3_schema().to_string();
    std::fs::write(dir.join(fi_xtsw::FH3_SCHEMA_FILE), &text).unwrap();
    let settings = fi_node::game::fh3::GAME_SETTINGS_FILE;
    let (_, table) = fi_gamedata_build::TABLES
        .iter()
        .find(|(n, _)| *n == settings)
        .unwrap();
    std::fs::write(dir.join(settings), table).unwrap();
    let catalog = fi_gamedata_build_tests::fh3_catalog_json();
    std::fs::write(dir.join(fi_node::game::fh3::CATALOG_FILE), &catalog).unwrap();
    std::fs::write(dir.join(fi_node::game::fh3::KEYWORDS_FILE), KEYWORDS).unwrap();
    let manifest = json!({
        "format": fi_gamedata::FORMAT,
        "files": {
            fi_xtsw::FH3_SCHEMA_FILE: fi_gamedata::hex(&fi_auth::sha256(text.as_bytes())),
            settings: fi_gamedata::hex(&fi_auth::sha256(table)),
            fi_node::game::fh3::CATALOG_FILE: fi_gamedata::hex(&fi_auth::sha256(catalog.as_bytes())),
            fi_node::game::fh3::KEYWORDS_FILE: fi_gamedata::hex(&fi_auth::sha256(KEYWORDS.as_bytes())),
        },
    });
    std::fs::write(dir.join(fi_gamedata::MANIFEST), manifest.to_string()).unwrap();
    dir
}

struct Srv {
    dir: tempfile::TempDir,
    router: axum::Router,
    _game: Arc<GamePlane>,
}

impl Srv {
    fn store(&self, file: &str) -> Connection {
        Connection::open(self.dir.path().join(file)).unwrap()
    }
}

/// A server serving FH2 (the tree's game data) and FH3 (the schema above).
fn server() -> Srv {
    let dir = tempfile::tempdir().unwrap();
    let clock = Arc::new(FakeClock::new(now_ms()));
    let settings = Settings {
        games: vec!["fh2".into(), "fh3".into()],
        ..Settings::default()
    };
    let lobby = fi_lobby::App::new(Registry::open_in_memory().unwrap(), keys(), settings, clock);
    let gamedata: BTreeMap<String, PathBuf> = [
        ("fh2".to_owned(), data_dir()),
        ("fh3".to_owned(), fh3_data(dir.path())),
    ]
    .into();
    let game = GamePlane::open(&dir.path().join("game.sqlite"), &gamedata).unwrap();
    let game = Arc::new(game);
    let node = Node {
        lobby,
        game: game.clone(),
    };
    let router = router_of(&node);
    Srv {
        dir,
        router,
        _game: game,
    }
}

/// `name`'s FH3 game session (the name registered and seated by `player_on`'s FH2 session
/// first): its key and XUID.
async fn fh3_session(router: &axum::Router, name: &str) -> (String, u64) {
    let req = Request::builder()
        .method("POST")
        .uri("/seat/v1/sessions")
        .header("content-type", "application/json")
        .header("x-fi-game", "fh3")
        .body(Body::from(json!({"name": name, "pin": PIN}).to_string()))
        .unwrap();
    let a = send(router, req).await;
    assert_eq!(a.status, StatusCode::CREATED, "{:?}", a.json());
    let j = a.json();
    (
        j["sessionKey"].as_str().unwrap().to_owned(),
        j["xuid"].as_str().unwrap().parse().unwrap(),
    )
}

/// `name`'s FH2 game session again (a name holds one game session at a time).
async fn fh2_session(router: &axum::Router, name: &str) -> Client {
    let req = Request::builder()
        .method("POST")
        .uri("/seat/v1/sessions")
        .header("content-type", "application/json")
        .header("x-fi-game", "fh2")
        .body(Body::from(json!({"name": name, "pin": PIN}).to_string()))
        .unwrap();
    let a = send(router, req).await;
    assert_eq!(a.status, StatusCode::CREATED, "{:?}", a.json());
    let j = a.json();
    Client {
        router: router.clone(),
        key: j["sessionKey"].as_str().unwrap().to_owned(),
        xuid: j["xuid"].as_str().unwrap().parse().unwrap(),
        tag: name.to_owned(),
    }
}

/// One Forza RPC of the FH3 session `key` with `body` as sent.
async fn fh3_bytes(
    router: &axum::Router,
    key: &str,
    class: &str,
    method: &str,
    body: Vec<u8>,
) -> Answer {
    let req = Request::builder()
        .method("POST")
        .uri(format!("/{HOST}{PATH}"))
        .header("x-fi-session", key)
        .header("x-fi-game", "fh3")
        .header("x-fh2-original-url", format!("https://{HOST}{PATH}"))
        .header("x-fh2-request-id", next_id())
        .header("x-fh2-lang", "en-US")
        .header("x-classname", class_header(class))
        .header("x-method", method)
        .header("content-type", "bin/xtsw")
        .body(Body::from(body))
        .unwrap();
    send(router, req).await
}

/// One Forza RPC of the FH3 session `key`, encoded with the FH3 schema: the raw answer.
async fn fh3_raw(router: &axum::Router, key: &str, class: &str, method: &str, p: &Json) -> Answer {
    let body = encode_params(&schema(), class, method, p).unwrap();
    fh3_bytes(router, key, class, method, body).await
}

/// An FH3 Forza RPC: `Ok(results JSON)` (`{}` for a method without results) or `Err(Xls code)`.
async fn fh3(
    router: &axum::Router,
    key: &str,
    class: &str,
    method: &str,
    p: &Json,
) -> Result<Json, u32> {
    let a = fh3_raw(router, key, class, method, p).await;
    assert_eq!(
        a.status,
        StatusCode::OK,
        "{class}.{method}: {}",
        String::from_utf8_lossy(&a.body)
    );
    match parse_envelope(&a.body).unwrap() {
        Envelope::Ok { results } => Ok(decode_results(&schema(), class, method, results)
            .unwrap()
            .into_json()),
        Envelope::Error { code, .. } => Err(code),
    }
}

fn count(c: &Connection, sql: &str) -> i64 {
    c.query_row(sql, [], |r| r.get(0)).unwrap()
}

/// A trained FH3 drivatar model (no curves or segments: FH3's schema has none).
fn model() -> Json {
    json!({"info": {"base": {"timeRatioMean": 1.0, "timeRatioTime": 30.0}, "blockingTime": 5.0}})
}

/// A synced FH3 career at XP `xp`, a garage of `car` and a trained upload.
async fn fh3_driver(r: &axum::Router, key: &str, xp: u64, car: i64) {
    fh3(
        r,
        key,
        PROFILE,
        "UpdateAll",
        &json!({
            "compareStats": [{"wristbandLevel": xp}],
            "playerRaceHistory": [{"xp": xp}],
            "assists": [{"aiDiff": 3}],
        }),
    )
    .await
    .unwrap();
    fh3(
        r,
        key,
        PROFILE,
        "UpdateAllTables",
        &json!({"transactionId": 1, "garageCars": [{"id": 1, "carId": car, "numRaces": 9}]}),
    )
    .await
    .unwrap();
    assert_eq!(
        fh3(r, key, DRIVATAR, "SaveDrivatarInformation", &model()).await,
        Ok(json!({}))
    );
}

fn tags(reply: &Json) -> Vec<String> {
    reply["drivatarInfos"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| d["GamerTag"].as_str().unwrap().to_owned())
        .collect()
}

#[tokio::test]
async fn fh3s_drivatars_answer_through_fh2s_handlers() {
    let srv = server();
    let r = &srv.router;
    player_on(r, ME_TAG).await;
    player_on(r, MATE_TAG).await;
    let (me, _) = fh3_session(r, ME_TAG).await;
    let (mate, mate_x) = fh3_session(r, MATE_TAG).await;
    let car = FH3_CARS[0];
    fh3_driver(r, &mate, 7_000, car).await;

    // The cache: the mate's drivatar, its XP total in FH3's `WristbandLevel`.
    let cache = fh3(
        r,
        &me,
        DRIVATAR,
        "GetDrivatarsForCache",
        &json!({"numberOfDrivatars": 20}),
    )
    .await
    .unwrap();
    let d = &cache["drivatarInfos"][0];
    assert_eq!(d["GamerTag"], MATE_TAG);
    assert_eq!(d["Xuid"], mate_x);
    assert_eq!(d["WristbandLevel"], 7_000);
    assert_eq!(d["UserInfo"]["base"]["timeRatioTime"], 30.0);
    assert_eq!(d["Curves"], json!([]));
    // The race: FH3's allowed cars (the mate brings its garage car), its exclusions, its
    // cache-only flag; `playerData` carries the caller's level in `WristbandLevel`.
    let race = |extra: Json| {
        let mut p = json!({"callingPlayerXuid": 1, "numberOfDrivatars": 8, "skillSelection": 2,
            "allowedCars": [car]});
        for (k, v) in extra.as_object().unwrap() {
            p[k] = v.clone();
        }
        p
    };
    let got = fh3(
        r,
        &me,
        DRIVATAR,
        "GetDrivatarInformationForRace",
        &race(json!({})),
    )
    .await
    .unwrap();
    assert_eq!(tags(&got), [MATE_TAG]);
    assert_eq!(got["drivatarInfos"][0]["CarId"], car);
    assert_eq!(got["drivatarInfos"][0]["UserSkillLevel"], 2);
    assert!(got["playerData"]["WristbandLevel"].as_u64().unwrap() > 0);
    let other = FH3_CARS[1];
    let got = fh3(
        r,
        &me,
        DRIVATAR,
        "GetDrivatarInformationForRace",
        &race(json!({"allowedCars": [other]})),
    )
    .await
    .unwrap();
    assert_eq!(
        got["drivatarInfos"][0]["CarId"],
        fi_store::area::drivatars::GAME_PICKS_CAR,
        "a garage without an allowed car: the game's pick"
    );
    for extra in [
        json!({"xuidsToExclude": [mate_x]}),
        json!({"cachedDrivatars": [mate_x]}),
        json!({"useCacheOnly": true}),
    ] {
        let got = fh3(
            r,
            &me,
            DRIVATAR,
            "GetDrivatarInformationForRace",
            &race(extra.clone()),
        )
        .await
        .unwrap();
        assert!(tags(&got).is_empty(), "{extra}");
    }
    let got = fh3(
        r,
        &me,
        DRIVATAR,
        "GetDrivatarInformationForRace",
        &race(json!({"cachedDrivatars": [mate_x], "fetchCarsForCachedDrivatars": true})),
    )
    .await
    .unwrap();
    assert_eq!(
        tags(&got),
        [MATE_TAG],
        "cached drivatars whose cars are asked again"
    );
    // A long exclusion list never pushes a cached drivatar out of the skip list.
    let many: Vec<u64> = (0..3_000u64).map(|i| 9_000_000 + i).collect();
    let got = fh3(
        r,
        &me,
        DRIVATAR,
        "GetDrivatarInformationForRace",
        &race(json!({"xuidsToExclude": many, "cachedDrivatars": [mate_x]})),
    )
    .await
    .unwrap();
    assert!(tags(&got).is_empty(), "the cached mate stays skipped");
    // Allowed cars of which the catalog holds none: no other player's drivatar (never the
    // game's pick for everyone).
    let got = fh3(
        r,
        &me,
        DRIVATAR,
        "GetDrivatarInformationForRace",
        &race(json!({"allowedCars": [999_999, -4]})),
    )
    .await
    .unwrap();
    assert!(
        tags(&got).is_empty(),
        "no drivatar outside the allowed cars"
    );
    assert_eq!(
        fh3(
            r,
            &me,
            DRIVATAR,
            "UpdateHiredStatus",
            &json!({"xuid": mate_x, "status": 1})
        )
        .await,
        Ok(json!({}))
    );
    // Each game's drivatars in its own store file.
    let (fh3_db, fh2_db) = (srv.store(FH3_STORE), srv.store("game.sqlite"));
    assert_eq!(count(&fh3_db, "SELECT count(*) FROM game_drivatar"), 1);
    assert_eq!(count(&fh2_db, "SELECT count(*) FROM game_drivatar"), 0);
    // An unserved drivatar method stays 404.
    let a = fh3_raw(
        r,
        &me,
        DRIVATAR,
        "GetDrivatarInformationForTrack",
        &json!({}),
    )
    .await;
    assert_eq!(a.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn fh3s_liveries_and_groups_are_kept_but_never_served_and_listings_stay_empty() {
    let srv = server();
    let r = &srv.router;
    player_on(r, ME_TAG).await;
    player_on(r, MATE_TAG).await;
    let (me, me_x) = fh3_session(r, ME_TAG).await;
    let (mate, _) = fh3_session(r, MATE_TAG).await;
    let car = FH3_CARS[0];
    // Even a design FH2's validator passes is not served when FH3 sends it.
    let bytes = container(&design(3));
    assert!(fi_peerdata::livery_design(&bytes).is_ok());
    let livery = fh3(
        r,
        &me,
        CV,
        "CreateVersionedLivery",
        &json!({"fileName": "Stripes", "carId": car, "numberOfLayers": 3,
            "thumbnailData": hex(&[1; 64]), "liveryData": hex(&bytes)}),
    )
    .await
    .unwrap()["versionedLiveryId"]
        .as_i64()
        .unwrap();
    assert!(livery > 0);
    let group = fh3(
        r,
        &me,
        CV,
        "CreateVersionedLayerGroup",
        &json!({"fileName": "Logo", "numberOfLayers": 2, "data": hex(&[7; 300])}),
    )
    .await
    .unwrap()["versionedLayerGroupId"]
        .as_i64()
        .unwrap();
    assert!(group > 0);
    let db = srv.store(FH3_STORE);
    assert_eq!(
        count(
            &db,
            &format!(
                "SELECT count(*) FROM game_livery l JOIN livery_blob b ON b.sha256 = l.blob_sha256
                  WHERE l.id = {livery} AND b.validator_version = 0 AND b.size = {}",
                bytes.len()
            )
        ),
        1,
        "kept as sent, unchecked"
    );
    assert_eq!(
        count(&db, "SELECT count(*) FROM game_livery_thumbnail"),
        0,
        "its thumbnail is not kept"
    );
    assert_eq!(
        count(
            &db,
            &format!(
                "SELECT count(*) FROM game_layer_group WHERE id = {group}
                  AND validator_version = 0 AND thumbnail IS NULL"
            )
        ),
        1
    );
    // Retrieved by nobody, the owner included.
    for key in [&me, &mate] {
        assert_eq!(
            fh3(
                r,
                key,
                CV,
                "RetrieveVersionedLiveryById",
                &json!({"versionedLiveryId": livery})
            )
            .await,
            Err(1)
        );
        assert_eq!(
            fh3(
                r,
                key,
                CV,
                "RetrieveVersionedLayerGroupById",
                &json!({"versionedLayerGroupId": group})
            )
            .await,
            Err(1)
        );
    }
    // Every listing over FH3's store is empty, the owner's too.
    for key in [&me, &mate] {
        for m in [
            "SearchLiveryFiles",
            "SearchLayerGroupFiles",
            "SearchTuningFiles",
        ] {
            let got = fh3(
                r,
                key,
                SF,
                m,
                &json!({"searchParameters": {}, "maxFiles": 50}),
            )
            .await
            .unwrap();
            assert_eq!(got["searchResults"], json!([]), "{m}");
        }
        let got = fh3(
            r,
            key,
            SF,
            "GetCuratedContent",
            &json!({"curationParameters": {"ContentType": 2}, "maxContentResults": 20}),
        )
        .await
        .unwrap();
        assert_eq!(got["curatedContent"], json!([]));
        let got = fh3(
            r,
            key,
            SF,
            "GetMyFileList",
            &json!({"fileType": 2, "maxFiles": 0}),
        )
        .await
        .unwrap();
        assert_eq!(got["files"], json!([]));
        let got = fh3(
            r,
            key,
            SF,
            "GetFileDataIfShared",
            &json!({"versionedItemId": livery, "fileType": 2}),
        )
        .await
        .unwrap();
        assert_eq!(got["found"], false);
        let got = fh3(
            r,
            key,
            SF,
            "GetFileHeavyWeightData",
            &json!({"fileCount": 2, "fileIds": [1, 2]}),
        )
        .await
        .unwrap();
        assert_eq!(got["fileData"], json!([]));
    }
    // Marks, follows, edits and counters: acknowledged, on nothing.
    for (m, p) in [
        ("IncrementLikes", json!({"fileId": 1})),
        ("ReportContent", json!({"fileId": 1})),
        (
            "ToggleFollowedCreator",
            json!({"creatorXuid": me_x, "followCreator": true}),
        ),
        ("AddFavoriteUser", json!({"favoriteXuid": me_x})),
        ("RemoveFavoriteUser", json!({"notSoFavoriteXuid": me_x})),
        ("IncrementDownloads", json!({"fileId": 1})),
        (
            "BatchIncrementDownloads",
            json!({"fileCount": 1, "fileIds": [1]}),
        ),
        (
            "IncrementUsageByXuids",
            json!({"fileType": 2, "xuids": [me_x]}),
        ),
        ("SynchronizeSharedFiles", json!({})),
    ] {
        assert!(fh3(r, &mate, SF, m, &p).await.is_ok(), "{m}");
    }
    assert_eq!(
        fh3(
            r,
            &mate,
            SF,
            "GetFollowedCreators",
            &json!({"maxResults": 10})
        )
        .await
        .unwrap()["followedCreators"],
        json!([])
    );
    let stats = fh3(r, &mate, SF, "GetShowroomStats", &json!({"xuid": me_x}))
        .await
        .unwrap();
    assert_eq!(stats["showroomStats"]["NumberSharedLiveries"], 0);
    for m in ["GetLiveriesForDrivatar", "GetFeaturedLiveriesForRandomCars"] {
        assert!(fh3(r, &mate, SF, m, &json!({})).await.is_ok(), "{m}");
    }
    assert_eq!(count(&db, "SELECT count(*) FROM storefront_file"), 0);
    // No share, no tune: 404.
    for (class, m) in [
        (SL, "Create"),
        ("Forza.WebServices.StorefrontLayerGroup", "Create"),
        ("Forza.WebServices.StorefrontTuning", "Create"),
        ("Forza.WebServices.StorefrontPhoto", "Create"),
        (CV, "CreateVersionedTune"),
        (CV, "RetrieveVersionedTuneById"),
        (CV, "AddReferenceToVersionedLivery"),
    ] {
        let a = fh3_raw(r, &me, class, m, &json!({})).await;
        assert_eq!(a.status, StatusCode::NOT_FOUND, "{class}.{m}");
    }
    // The keywords: FH3's own table (S-FH3-8), ids = position + 1, `maxKeywordResults` honoured.
    let all = fh3(r, &me, SF, "GetFileKeywords", &json!({"fileType": 0}))
        .await
        .unwrap();
    assert_eq!(
        all["keywords"],
        json!([
            {"Keyword": "SYNTH SHAPE", "KeywordId": 1, "Bucket": 0},
            {"Keyword": "SYNTH STYLE", "KeywordId": 2, "Bucket": 1},
            {"Keyword": "SYNTH OTHER", "KeywordId": 3, "Bucket": 1},
        ])
    );
    let two = fh3(
        r,
        &me,
        SF,
        "GetFileKeywords",
        &json!({"fileType": 1, "maxKeywordResults": 2}),
    )
    .await
    .unwrap();
    assert_eq!(two["keywords"].as_array().unwrap().len(), 2);
    // Delete: another player's id changes nothing; the owner's own goes.
    for key in [&mate, &me] {
        fh3(
            r,
            key,
            CV,
            "DeleteVersionedLivery",
            &json!({"versionedLiveryId": livery}),
        )
        .await
        .unwrap();
        fh3(
            r,
            key,
            CV,
            "DeleteVersionedLayerGroup",
            &json!({"versionedLayerGroupId": group}),
        )
        .await
        .unwrap();
        let visible = count(
            &db,
            &format!("SELECT count(*) FROM game_livery WHERE id = {livery} AND hidden_at IS NULL"),
        );
        assert_eq!(visible, i64::from(key == &mate));
    }
    assert_eq!(count(&db, "SELECT count(*) FROM livery_blob"), 0);
    assert_eq!(count(&db, "SELECT count(*) FROM game_layer_group"), 0);
}

#[tokio::test]
async fn hostile_fh3_uploads_are_refused_within_bounds() {
    let srv = server();
    let r = &srv.router;
    player_on(r, ME_TAG).await;
    let (me, _) = fh3_session(r, ME_TAG).await;
    let car = FH3_CARS[0];
    let started = Instant::now();
    // One byte past each cap, and nothing: Xls error 1, nothing kept.
    for (m, data_field, cap) in [
        (
            "CreateVersionedLivery",
            "liveryData",
            fi_peerdata::MAX_LIVERY,
        ),
        (
            "CreateVersionedLayerGroup",
            "data",
            fi_peerdata::content::MAX_LAYER_GROUP,
        ),
    ] {
        for size in [cap + 1, 0] {
            let mut p = json!({"fileName": "x", "carId": car, "numberOfLayers": 1});
            p[data_field] = json!(hex(&vec![0xAB; size]));
            assert_eq!(fh3(r, &me, CV, m, &p).await, Err(1), "{m} of {size} bytes");
        }
        // At the cap: kept.
        let mut p = json!({"fileName": "x", "carId": car, "numberOfLayers": -5});
        p[data_field] = json!(hex(&vec![0xCD; cap]));
        assert!(fh3(r, &me, CV, m, &p).await.is_ok(), "{m} at the cap");
    }
    // A body past the plane's cap is refused before it is decoded.
    let a = fh3_bytes(r, &me, CV, "CreateVersionedLivery", vec![0; (1 << 20) + 1]).await;
    assert_eq!(a.status, StatusCode::PAYLOAD_TOO_LARGE);
    // A truncated body does not decode.
    let a = fh3_bytes(r, &me, CV, "CreateVersionedLivery", vec![0, 0, 0, 9, 1]).await;
    assert_eq!(a.status, StatusCode::BAD_REQUEST);
    assert!(started.elapsed() < Duration::from_secs(30));
    let db = srv.store(FH3_STORE);
    assert_eq!(count(&db, "SELECT count(*) FROM game_livery"), 1);
    assert_eq!(count(&db, "SELECT count(*) FROM game_layer_group"), 1);
    assert_eq!(
        count(&db, "SELECT min(number_of_layers) FROM game_layer_group"),
        0,
        "a negative layer count is kept as 0"
    );
}

#[tokio::test]
async fn fh3_content_never_reaches_fh2_and_fh2s_never_reaches_fh3() {
    let srv = server();
    let r = &srv.router;
    let fh2_me = player_on(r, ME_TAG).await;
    let fh2_mate = player_on(r, MATE_TAG).await;
    // FH2: the mate shares a design and trains a drivatar.
    let up = json!({"name": "d", "carId": CAR, "numberOfLayers": 2,
        "data": hex(&container(&design(2)))});
    rpc(&fh2_mate, PROFILE, "UpdateLivery", &up).await.unwrap();
    let fh2_livery = rpc(
        &fh2_mate,
        CV,
        "CreateVersionedLivery",
        &json!({"name": "d", "carId": CAR}),
    )
    .await
    .unwrap()["versionedLiveryId"]
        .as_i64()
        .unwrap();
    let file = rpc(
        &fh2_mate,
        SL,
        "Create",
        &json!({"fileHeader": {"Title": "Mine", "Description": "x", "Type": 2},
            "liveryDescription": {"base": {"VersionedLiveryId": fh2_livery}},
            "previewData": hex(&[3; 4])}),
    )
    .await
    .unwrap()["contentFileId"]
        .as_i64()
        .unwrap();
    rpc(
        &fh2_mate,
        PROFILE,
        "UpdateAll",
        &json!({"compareStats": [{"wristbandLevel": 9_000}]}),
    )
    .await
    .unwrap();
    rpc(
        &fh2_mate,
        DRIVATAR,
        "SaveDrivatarInformation",
        &json!({"info": {"base": {"timeRatioTime": 30.0}}}),
    )
    .await
    .unwrap();
    let fh2_search = json!({"searchParameters": {}, "maxFiles": 50});
    let listed = rpc(&fh2_me, SF, "SearchLiveryFiles", &fh2_search)
        .await
        .unwrap();
    assert_eq!(
        listed["searchResults"][0]["Id"], file,
        "FH2 lists its own players' files"
    );
    let (me, _) = fh3_session(r, ME_TAG).await;
    let (mate, _) = fh3_session(r, MATE_TAG).await;
    // FH3 sees none of it: no file, no design, no drivatar.
    let got = fh3(r, &me, SF, "SearchLiveryFiles", &fh2_search)
        .await
        .unwrap();
    assert_eq!(got["searchResults"], json!([]));
    assert_eq!(
        fh3(
            r,
            &me,
            CV,
            "RetrieveVersionedLiveryById",
            &json!({"versionedLiveryId": fh2_livery})
        )
        .await,
        Err(1)
    );
    let cache = fh3(
        r,
        &me,
        DRIVATAR,
        "GetDrivatarsForCache",
        &json!({"numberOfDrivatars": 20}),
    )
    .await
    .unwrap();
    assert_eq!(cache["drivatarInfos"], json!([]));
    // FH3: the mate uploads a design and trains a drivatar; FH2 sees none of it.
    let fh3_livery = fh3(
        r,
        &mate,
        CV,
        "CreateVersionedLivery",
        &json!({"fileName": "d", "carId": FH3_CARS[0], "numberOfLayers": 2,
            "liveryData": hex(&container(&design(2)))}),
    )
    .await
    .unwrap()["versionedLiveryId"]
        .as_i64()
        .unwrap();
    fh3_driver(r, &mate, 7_000, FH3_CARS[0]).await;
    let fh2_me = fh2_session(r, ME_TAG).await;
    assert_eq!(
        rpc(
            &fh2_me,
            CV,
            "RetrieveVersionedLiveryById",
            &json!({"versionedLiveryId": fh3_livery})
        )
        .await,
        Err(1)
    );
    let listed = rpc(&fh2_me, SF, "SearchLiveryFiles", &fh2_search)
        .await
        .unwrap();
    assert_eq!(listed["searchResults"].as_array().unwrap().len(), 1);
    let cache = rpc(
        &fh2_me,
        DRIVATAR,
        "GetDrivatarsForCache",
        &json!({"numberOfDrivatars": 20}),
    )
    .await
    .unwrap();
    let names: Vec<&str> = cache["drivatarInfos"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|d| d["GamerTag"].as_str())
        .collect();
    assert_eq!(names, [MATE_TAG], "FH2's cache holds the FH2 drivatar only");
    // Each game's rows in its own file.
    let (fh2_db, fh3_db) = (srv.store("game.sqlite"), srv.store(FH3_STORE));
    assert_eq!(count(&fh2_db, "SELECT count(*) FROM game_livery"), 1);
    assert_eq!(count(&fh3_db, "SELECT count(*) FROM game_livery"), 1);
    assert_eq!(count(&fh3_db, "SELECT count(*) FROM storefront_file"), 0);
    assert_eq!(
        count(
            &fh2_db,
            &format!("SELECT count(*) FROM game_livery WHERE id = {fh3_livery}")
        ),
        0
    );
}

#[test]
fn the_skip_list_keeps_cached_drivatars_first_and_reads_exclusions_bounded() {
    use fi_node::game::drivatars::skipped;
    use fi_store::area::drivatars::MAX_SKIPPED;
    let excluded: Vec<u64> = (0..5_000u64).map(|i| 1_000 + i).collect();
    let cached: Vec<u64> = (0..10u64).map(|i| 50 + i).collect();
    let got = skipped(&json!({"cachedDrivatars": cached, "xuidsToExclude": excluded}));
    assert_eq!(got.len(), MAX_SKIPPED);
    assert_eq!(&got[..10], &(50..60).collect::<Vec<i64>>()[..]);
    assert_eq!(got[10], 1_000);
    // FH2's request (no exclusions): unchanged.
    let fh2 = skipped(&json!({"cachedDrivatars": [1, 2, 3], "cachedDrivatarsNewCars": [2]}));
    assert_eq!(fh2, [1, 3]);
}

#[tokio::test]
async fn fh3s_compare_stats_are_dropped_and_its_tables_stay_in_its_own_file() {
    let srv = server();
    let r = &srv.router;
    let me2 = player_on(r, ME_TAG).await;
    rpc(
        &me2,
        PROFILE,
        "UpdateAllTables",
        &json!({"transactionId": 1, "bucketedCompareStats": [{"Id": 12, "distanceDriven": 7}]}),
    )
    .await
    .unwrap();
    let (me, me_x) = fh3_session(r, ME_TAG).await;
    fh3(
        r,
        &me,
        PROFILE,
        "UpdateAllTables",
        &json!({"transactionId": 2, "bucketedCompareStats": [
            {"Id": 12, "distanceDriven": 500, "topSpeed": 88.5}, {"Id": 3, "distanceDriven": 1}]}),
    )
    .await
    .unwrap();
    // The compare stats are dropped (owner, 2026-12-04): an empty success over the stored rows.
    let ask = json!({"bucketId": 12, "numUsers": 10, "xuids": [me_x]});
    let got = fh3(
        r,
        &me,
        "Forza.WebServices.User",
        "GetCompareStatsByBucket",
        &ask,
    )
    .await
    .unwrap();
    assert_eq!(got["bucketedCompareStats"], json!([]));
    // Each game's table in its own file.
    let sql = "SELECT count(*) FROM game_profile_table WHERE name = 'bucketedCompareStats'";
    assert_eq!(count(&srv.store(FH3_STORE), sql), 1);
    assert_eq!(count(&srv.store("game.sqlite"), sql), 1);
}
