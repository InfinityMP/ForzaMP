//! Forza Horizon 3's boot on the game plane (OD-254 FH3, S-FH3-2): the boot path's stub methods
//! answered over FH3's own schema, FH3's own stubbed hosts (`inventory.xboxlive.com`, the
//! `fh3.rtep.msgamestudios.com` telemetry), which an FH2 session keeps refusing, and the game
//! server directory's FH3 paths (`/deployments`, `/xplatqosservers`) with FH3's session profile.
//!
//! The FH3 schema here is hand-written (a few made-up shapes of the methods under test, no game
//! byte) in its own game data folder; this binary loads no other FH3 schema (the process keeps the
//! first one). Synthetic names only.

mod common;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use common::*;
use fi_auth::keys::SigningKeys;
use fi_lobby::clock::FakeClock;
use fi_lobby::config::{Keys, Settings};
use fi_node::Node;
use fi_node::game::GamePlane;
use fi_registry::Registry;
use fi_registry::secrets::{IpHashKey, Peppers};
use fi_xtsw::{Envelope, Schema, decode_results, encode_params, parse_envelope};
use serde_json::{Value as Json, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

const HOST: &str = "gameservices.fh3.forzamotorsport.net";
const PATH: &str = "/Services.FH3Release/o.xtsw";
const FH3_SCID: &str = "19020100-9575-4c2b-9916-3d664ce1dfab";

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

/// A hand-written FH3 schema: the boot stubs' classes with made-up minimal shapes, one method of
/// FH2's wire FH3 serves through FH2's reply (`User.GetPermissionsTable`, S-FH3-3), one FH2
/// serves that FH3 does not (`User.GetEconomySettings`: FH3's `GameSettings.GetGameSettings`
/// replaced it) and one of a dropped surface (`Scoreboard.DownloadFile`: the ghosts, an empty
/// success).
fn fh3_schema() -> Json {
    let class = |name: &str, methods: Json| {
        let assembly = if name.starts_with("Xls.") {
            "Xls.WebServices"
        } else {
            "Forza.WebServices"
        };
        json!({ "className": format!("{name}, {assembly}"), "methods": methods })
    };
    let m = |params: Option<&str>, results: &str| json!({ "params": params, "results": results });
    let st = |fields: Vec<Json>| json!({ "kind": "struct", "fields": fields });
    json!({
        "services": {
            "Xls.WebServices.Utils": class("Xls.WebServices.Utils", json!({
                "KeepAlive": m(None, "UtilsKeepAlive_Results"),
                "GetSilverPermissionFlags": m(None, "UtilsGetSilverPermissionFlags_Results"),
            })),
            "Forza.WebServices.GameSettings": class("Forza.WebServices.GameSettings", json!({
                "GetMinOSVersion": m(None, "GetMinOSVersion_Results"),
            })),
            "Forza.WebServices.User": class("Forza.WebServices.User", json!({
                "CheckUserForMPBan": m(Some("CheckUserForMPBan_Parameters"), "CheckUserForMPBan_Results"),
                "GetPermissionsTable": m(None, "GetPermissionsTable_Results"),
                "GetEconomySettings": m(None, "GetPermissionsTable_Results"),
            })),
            "Forza.WebServices.Scoreboard": class("Forza.WebServices.Scoreboard", json!({
                "DownloadFile": m(None, "GetPermissionsTable_Results"),
            })),
            "Forza.WebServices.TimedPromotion": class("Forza.WebServices.TimedPromotion", json!({
                "GetTimedPromotionData": m(Some("GetTimedPromotionData_Parameters"), "GetTimedPromotionData_Results"),
                "GetCurrentPromotionDiscountData": m(Some("GetDiscount_Parameters"), "GetDiscount_Results"),
            })),
            "Forza.WebServices.AutoShow": class("Forza.WebServices.AutoShow", json!({
                "GetTrendingCars": m(Some("GetTrendingCars_Parameters"), "GetTrendingCars_Results"),
            })),
        },
        "types": {
            "UtilsKeepAlive_Results": st(vec![field("nextPollSeconds", "i32"), field("systemTimeUTC", "datetime")]),
            "UtilsGetSilverPermissionFlags_Results": st(vec![field("flags", "u64")]),
            "OSVersion": st(vec![field("major", "u16"), field("minor", "u16")]),
            "GetMinOSVersion_Results": st(vec![json!({ "name": "osVersionData", "kind": "struct", "type": "OSVersion" })]),
            "CheckUserForMPBan_Parameters": st(vec![field("xuid", "u64")]),
            "CheckUserForMPBan_Results": st(vec![field("isMPBanned", "bool")]),
            "GetPermissionsTable_Results": st(vec![field("userFlags", "i32")]),
            "Promotion": st(vec![field("id", "i32"), field("startTime", "datetime")]),
            "GetTimedPromotionData_Parameters": st(vec![field("maxTimedPromotions", "u32")]),
            "GetTimedPromotionData_Results": st(vec![json!({ "name": "timedPromotionData", "kind": "array",
                "elem": { "kind": "struct", "type": "Promotion" } })]),
            "GetDiscount_Parameters": st(vec![field("timedPromotionId", "i32")]),
            "GetDiscount_Results": st(vec![json!({ "name": "discountData", "kind": "struct", "type": "Promotion" })]),
            "GetTrendingCars_Parameters": st(vec![field("maxResults", "i32")]),
            "GetTrendingCars_Results": st(vec![json!({ "name": "carIds", "kind": "array", "elem": { "kind": "i32" } })]),
        },
    })
}

/// FH3's game data folder under `root`: its manifest, the hand-written schema, the published
/// settings table and a synthetic catalog.
fn fh3_data(root: &Path) -> PathBuf {
    let dir = root.join("gamedata-fh3");
    std::fs::create_dir_all(dir.join("fh3")).unwrap();
    let text = fh3_schema().to_string();
    std::fs::write(dir.join(fi_xtsw::FH3_SCHEMA_FILE), &text).unwrap();
    // FH3's published GetGameSettings table, as the builder copies it.
    let settings = fi_node::game::fh3::GAME_SETTINGS_FILE;
    let (_, table) = fi_gamedata_build::TABLES
        .iter()
        .find(|(n, _)| *n == settings)
        .unwrap();
    std::fs::write(dir.join(settings), table).unwrap();
    let catalog = fi_gamedata_build_tests::fh3_catalog_json();
    std::fs::write(dir.join(fi_node::game::fh3::CATALOG_FILE), &catalog).unwrap();
    let manifest = json!({
        "format": fi_gamedata::FORMAT,
        "files": {
            fi_xtsw::FH3_SCHEMA_FILE: fi_gamedata::hex(&fi_auth::sha256(text.as_bytes())),
            settings: fi_gamedata::hex(&fi_auth::sha256(table)),
            fi_node::game::fh3::CATALOG_FILE: fi_gamedata::hex(&fi_auth::sha256(catalog.as_bytes())),
        },
    });
    std::fs::write(dir.join(fi_gamedata::MANIFEST), manifest.to_string()).unwrap();
    dir
}

fn schema() -> Schema {
    Schema::from_json(&fh3_schema().to_string()).unwrap()
}

struct Srv {
    _dir: tempfile::TempDir,
    router: axum::Router,
}

/// A server whose seat admits `games` and whose game plane has their folders (FH2's: the tree's
/// game data; FH3's: the hand-written one).
fn server(games: &[&str]) -> Srv {
    let dir = tempfile::tempdir().unwrap();
    let clock = Arc::new(FakeClock::new(now_ms()));
    let settings = Settings {
        games: games.iter().map(|g| (*g).to_owned()).collect(),
        ..Settings::default()
    };
    let lobby = fi_lobby::App::new(Registry::open_in_memory().unwrap(), keys(), settings, clock);
    let fh3 = fh3_data(dir.path());
    let gamedata: BTreeMap<String, PathBuf> = games
        .iter()
        .map(|g| {
            let d = if *g == "fh3" { fh3.clone() } else { data_dir() };
            ((*g).to_owned(), d)
        })
        .collect();
    let game = GamePlane::open(&dir.path().join("game.sqlite"), &gamedata).unwrap();
    let node = Node {
        lobby,
        game: Arc::new(game),
    };
    let router = router_of(&node);
    Srv { _dir: dir, router }
}

async fn open_session(router: &axum::Router, name: &str, game: &str) -> Answer {
    let req = Request::builder()
        .method("POST")
        .uri("/seat/v1/sessions")
        .header("content-type", "application/json")
        .header("x-fi-game", game)
        .body(Body::from(json!({"name": name, "pin": PIN}).to_string()))
        .unwrap();
    send(router, req).await
}

async fn registered(router: &axum::Router, name: &str) {
    use axum::http::Method;
    let a = seat(
        router,
        Method::POST,
        "/seat/v1/profiles",
        None,
        json!({"name": name, "pin": PIN}),
    )
    .await;
    assert!(a.status.is_success(), "{:?}", a.json());
    let a = seat(
        router,
        Method::POST,
        "/seat/v1/presence",
        None,
        json!({"name": name, "pin": PIN}),
    )
    .await;
    let token = a.json()["token"].as_str().unwrap().to_owned();
    let version = Settings::default().privacy.version.clone();
    let p = seat(
        router,
        Method::PUT,
        "/seat/v1/privacy",
        Some(&token),
        json!({"accepted": true, "version": version}),
    )
    .await;
    assert_eq!(p.status, StatusCode::NO_CONTENT, "{:?}", p.json());
}

/// The session key of a seated `name` for `game` (registered first when `register`).
async fn seated(router: &axum::Router, name: &str, game: &str, register: bool) -> String {
    if register {
        registered(router, name).await;
    }
    let a = open_session(router, name, game).await;
    assert_eq!(a.status, StatusCode::CREATED, "{:?}", a.json());
    a.json()["sessionKey"].as_str().unwrap().to_owned()
}

/// One Forza RPC of the FH3 session `key`, its parameters encoded with FH3's schema.
async fn fh3_rpc(
    router: &axum::Router,
    key: &str,
    class: &str,
    method: &str,
    params: &Json,
    lang: &str,
) -> Answer {
    let body = encode_params(&schema(), class, method, params).unwrap();
    let req = Request::builder()
        .method("POST")
        .uri(format!("/{HOST}{PATH}"))
        .header("x-fi-session", key)
        .header("x-fi-game", "fh3")
        .header("x-fh2-original-url", format!("https://{HOST}{PATH}"))
        .header("x-fh2-request-id", next_id())
        .header("x-fh2-lang", lang)
        .header("x-classname", class_header(class))
        .header("x-method", method)
        .header("content-type", "bin/xtsw")
        .body(Body::from(body))
        .unwrap();
    send(router, req).await
}

/// One JSON host request of the session `key` of `game` (`GET` without a body).
async fn host_req(
    router: &axum::Router,
    key: &str,
    game: &str,
    host: &str,
    path: &str,
    body: Option<Json>,
) -> Answer {
    let b = Request::builder()
        .uri(format!("/{host}{path}"))
        .header("x-fi-session", key)
        .header("x-fi-game", game)
        .header("x-fh2-original-url", format!("https://{host}{path}"))
        .header("x-fh2-request-id", next_id());
    let req = match body {
        Some(j) => b
            .method("POST")
            .header("content-type", "application/json")
            .body(Body::from(j.to_string())),
        None => b.method("GET").body(Body::empty()),
    };
    send(router, req.unwrap()).await
}

/// One request of the session `key` of `game` with `method` and the raw `body` (its length
/// declared).
async fn raw_req(
    router: &axum::Router,
    key: &str,
    game: &str,
    method: &str,
    host: &str,
    path: &str,
    body: Vec<u8>,
) -> Answer {
    let req = Request::builder()
        .method(method)
        .uri(format!("/{host}{path}"))
        .header("x-fi-session", key)
        .header("x-fi-game", game)
        .header("x-fh2-original-url", format!("https://{host}{path}"))
        .header("x-fh2-request-id", next_id())
        .header("content-type", "application/json")
        .header("content-length", body.len())
        .body(Body::from(body))
        .unwrap();
    send(router, req).await
}

fn results(a: &Answer, class: &str, method: &str) -> Json {
    assert_eq!(
        a.status,
        StatusCode::OK,
        "{class}.{method}: {}",
        String::from_utf8_lossy(&a.body)
    );
    match parse_envelope(&a.body).unwrap() {
        Envelope::Ok { results } => decode_results(&schema(), class, method, results)
            .unwrap()
            .into_json(),
        Envelope::Error { code, .. } => panic!("{class}.{method}: Xls error {code}"),
    }
}

#[tokio::test]
async fn the_boot_stub_methods_answer_over_fh3s_schema() {
    let srv = server(&["fh2", "fh3"]);
    let key = seated(&srv.router, ME_TAG, "fh3", true).await;
    let promotion = json!({"id": 0, "startTime": fi_xtsw::DEFAULT_DATETIME});
    let cases = [
        (
            "Xls.WebServices.Utils",
            "GetSilverPermissionFlags",
            json!({}),
            json!({"flags": 0}),
        ),
        (
            "Forza.WebServices.GameSettings",
            "GetMinOSVersion",
            json!({}),
            json!({"osVersionData": {"major": 0, "minor": 0}}),
        ),
        (
            "Forza.WebServices.User",
            "CheckUserForMPBan",
            json!({"xuid": 2_535_200_000_000_202u64}),
            json!({"isMPBanned": false}),
        ),
        (
            "Forza.WebServices.TimedPromotion",
            "GetTimedPromotionData",
            json!({"maxTimedPromotions": 4}),
            json!({"timedPromotionData": []}),
        ),
        (
            "Forza.WebServices.TimedPromotion",
            "GetCurrentPromotionDiscountData",
            json!({"timedPromotionId": 7}),
            json!({"discountData": promotion}),
        ),
        (
            "Forza.WebServices.AutoShow",
            "GetTrendingCars",
            json!({"maxResults": 10}),
            json!({"carIds": []}),
        ),
    ];
    // No text in any of them: the same answer in en and pt-BR.
    for lang in ["en", "pt-BR"] {
        for (class, method, params, expected) in &cases {
            let a = fh3_rpc(&srv.router, &key, class, method, params, lang).await;
            assert_eq!(&results(&a, class, method), expected, "{class}.{method}");
        }
        // KeepAlive: the next poll and the server's clock, a datetime the game parses.
        let (class, method) = ("Xls.WebServices.Utils", "KeepAlive");
        let r = results(
            &fh3_rpc(&srv.router, &key, class, method, &json!({}), lang).await,
            class,
            method,
        );
        assert_eq!(r["nextPollSeconds"], 60);
        let t = r["systemTimeUTC"].as_str().unwrap();
        assert!(fi_xtsw::valid_datetime(t), "{t}");
        assert!(t.starts_with("20") && t != fi_xtsw::DEFAULT_DATETIME, "{t}");
    }
    // FH2's reply over FH3's schema since S-FH3-3 (the PermissionsLoader waits on it).
    let (class, method) = ("Forza.WebServices.User", "GetPermissionsTable");
    let a = fh3_rpc(&srv.router, &key, class, method, &json!({}), "en").await;
    assert_eq!(results(&a, class, method), json!({"userFlags": 0}));
    // A dropped surface (the ghosts, owner 2026-12-04): an ok envelope with nothing in it.
    let (class, method) = ("Forza.WebServices.Scoreboard", "DownloadFile");
    let a = fh3_rpc(&srv.router, &key, class, method, &json!({}), "en").await;
    assert_eq!(results(&a, class, method), json!({"userFlags": 0}));
    // In FH3's schema but not in its allowlist (FH2 serves it): 404 before the body is read.
    let a = fh3_rpc(
        &srv.router,
        &key,
        "Forza.WebServices.User",
        "GetEconomySettings",
        &json!({}),
        "en",
    )
    .await;
    assert_eq!(a.status, 404);
    assert_eq!(a.json()["code"], "GAME.NOT_SERVED");
    assert_eq!(a.json()["details"]["method"], "GetEconomySettings");
}

#[tokio::test]
async fn fh3s_stub_hosts_answer_and_an_fh2_session_keeps_refusing_them() {
    let srv = server(&["fh2", "fh3"]);
    let fh3 = seated(&srv.router, ME_TAG, "fh3", true).await;
    let fh2 = seated(&srv.router, MATE_TAG, "fh2", true).await;
    let inventory = ("inventory.xboxlive.com", "/users/me/inventory");
    let rtep = (
        "fh3.rtep.msgamestudios.com",
        "/tenants/fh3/routes/game/00000000-0000-0000-0000-000000000001",
    );
    let a = host_req(&srv.router, &fh3, "fh3", inventory.0, inventory.1, None).await;
    assert_eq!(a.status, 200, "{}", String::from_utf8_lossy(&a.body));
    assert_eq!(
        a.json(),
        json!({"items": [], "pagingInfo": {"continuationToken": null, "totalItems": 0}})
    );
    let events = json!({"events": [{"name": "Heartbeat"}]});
    let a = host_req(
        &srv.router,
        &fh3,
        "fh3",
        rtep.0,
        rtep.1,
        Some(events.clone()),
    )
    .await;
    assert_eq!(a.status, 200, "{}", String::from_utf8_lossy(&a.body));
    assert_eq!(a.json(), json!({}));
    // A telemetry batch past the JSON hosts' 64 KiB: read and dropped, 200; past 1 MiB: 413.
    let big = vec![b' '; 300 * 1024];
    let a = raw_req(&srv.router, &fh3, "fh3", "POST", rtep.0, rtep.1, big).await;
    assert_eq!(a.status, 200, "{}", String::from_utf8_lossy(&a.body));
    assert_eq!(a.json(), json!({}));
    let huge = vec![b' '; (1 << 20) + 1];
    let a = raw_req(&srv.router, &fh3, "fh3", "POST", rtep.0, rtep.1, huge).await;
    assert_eq!(a.status, 413);
    // The inventory stub keeps the JSON hosts' 64 KiB.
    let a = raw_req(
        &srv.router,
        &fh3,
        "fh3",
        "POST",
        inventory.0,
        inventory.1,
        vec![b' '; 65 * 1024],
    )
    .await;
    assert_eq!(a.status, 413);
    // An FH2 session: neither host is FH2's.
    for (host, path) in [inventory, rtep] {
        let a = host_req(&srv.router, &fh2, "fh2", host, path, Some(events.clone())).await;
        assert_eq!(a.status, 404, "{host}");
        assert_eq!(a.json()["code"], "GAME.NOT_SERVED", "{host}");
        assert_eq!(a.json()["details"]["host"], host);
    }
    // The shared stubs answer both games.
    for (key, game) in [(&fh3, "fh3"), (&fh2, "fh2")] {
        let a = host_req(
            &srv.router,
            key,
            game,
            "achievements.xboxlive.com",
            "/users/me",
            None,
        )
        .await;
        assert_eq!(a.status, 200, "{game}");
    }
}

#[tokio::test]
async fn the_directory_answers_fh3s_paths_with_fh3s_profile() {
    let srv = server(&["fh2", "fh3"]);
    let fh3 = seated(&srv.router, ME_TAG, "fh3", true).await;
    let ds = "gameserverds.xboxlive.com";
    let body = json!({"locale": "en-us", "maxVariants": 10, "publisherOnly": false});
    let a = host_req(
        &srv.router,
        &fh3,
        "fh3",
        ds,
        "/titles/4CE1DFAB/deployments",
        Some(body.clone()),
    )
    .await;
    assert_eq!(a.status, 200, "{}", String::from_utf8_lossy(&a.body));
    // FH3's directory client reads a root array of deployments (G10).
    let v = a.json();
    assert_eq!(v[0]["DeploymentName"], "Release_DD540000.Infinity");
    assert_eq!(v[0]["DeploymentId"], "00000000-0000-0000-0000-00000000f303");
    assert_eq!(v[0]["Tags"][0]["name"], "DeployedAt");
    let a = host_req(&srv.router, &fh3, "fh3", ds, "/xplatqosservers", None).await;
    assert_eq!(a.status, 200);
    assert_eq!(
        a.json()["qosServers"][0]["targetLocation"],
        "North Central US"
    );
    // FH3's profile declares only its own paths: FH2's `/variants` and `/qosservers` are 404.
    for path in ["/titles/4CE1DFAB/variants", "/qosservers"] {
        let a = host_req(&srv.router, &fh3, "fh3", ds, path, Some(json!({}))).await;
        assert_eq!(a.status, 404, "{path}");
        assert_eq!(a.json()["code"], "GAME.NOT_SERVED", "{path}");
    }
    // The sessions listing in FH3's service config, a seatless caller included; another one 404.
    let sd = "sessiondirectory.xboxlive.com";
    let listing = format!("/serviceconfigs/{FH3_SCID}/sessiontemplates/GameSession/sessions");
    let a = host_req(&srv.router, &fh3, "fh3", sd, &listing, None).await;
    assert_eq!(a.status, 200, "{}", String::from_utf8_lossy(&a.body));
    assert_eq!(a.json(), json!({"results": []}));
    let other = "/serviceconfigs/788f0100-a4bc-46c3-b19b-d1001a96545b/sessiontemplates/GameSession/sessions";
    let a = host_req(&srv.router, &fh3, "fh3", sd, other, None).await;
    assert_eq!(a.status, 404);
    assert_eq!(a.json()["code"], "GAME.NOT_SERVED");
    // An unknown directory path: 404 as before.
    let a = host_req(&srv.router, &fh3, "fh3", ds, "/titles/4CE1DFAB/other", None).await;
    assert_eq!(a.status, 404);
    // FH2's directory is unchanged: its own variant on `/variants`.
    registered(&srv.router, MATE_TAG).await;
    let fh2 = seated(&srv.router, MATE_TAG, "fh2", false).await;
    let a = host_req(
        &srv.router,
        &fh2,
        "fh2",
        ds,
        "/titles/1A96545B/variants",
        Some(json!({})),
    )
    .await;
    assert_eq!(a.status, 200);
    assert_eq!(a.json()["variants"][0]["name"], "Release_6CC152FD.FreeRoam");
    let a = host_req(&srv.router, &fh2, "fh2", ds, "/qosservers", None).await;
    assert_eq!(a.status, 200);
    // FH3's paths stay 404 for FH2, as before.
    for path in ["/titles/1A96545B/deployments", "/xplatqosservers"] {
        let a = host_req(&srv.router, &fh2, "fh2", ds, path, Some(json!({}))).await;
        assert_eq!(a.status, 404, "{path}");
        assert_eq!(a.json()["code"], "GAME.NOT_SERVED", "{path}");
    }
}

/// A seatless caller's session write of `template` for `game`, its constants' `hopperId`.
async fn seatless_write(
    srv: &Srv,
    key: &str,
    game: &str,
    scid: &str,
    template: &str,
    hopper: i64,
) -> Answer {
    let path = format!(
        "/serviceconfigs/{scid}/sessiontemplates/{template}/sessions/ticket-{}",
        next_id()
    );
    let body = json!({"constants": {"custom": {"hopperId": hopper, "gameServerPlatform": {}}}});
    raw_req(
        &srv.router,
        key,
        game,
        "PUT",
        "sessiondirectory.xboxlive.com",
        &path,
        body.to_string().into_bytes(),
    )
    .await
}

#[tokio::test]
async fn ticket_sessions_follow_each_games_profile() {
    let srv = server(&["fh2", "fh3"]);
    let fh3 = seated(&srv.router, ME_TAG, "fh3", true).await;
    let fh2 = seated(&srv.router, MATE_TAG, "fh2", true).await;
    let fh2_scid = "788f0100-a4bc-46c3-b19b-d1001a96545b";
    let has_server = |a: &Answer| !a.json()["servers"]["gameServerPlatform"].is_null();
    // FH2, exactly as before: a `_qos` ticket session is written seatless, a car meet one
    // (hopperId 3) without a server, another hopper's with one; another template is 503 seatless.
    let a = seatless_write(&srv, &fh2, "fh2", fh2_scid, "defaultTemplate_qos", 3).await;
    assert_eq!(a.status, 201, "{}", String::from_utf8_lossy(&a.body));
    assert!(!has_server(&a));
    let a = seatless_write(&srv, &fh2, "fh2", fh2_scid, "carmeet_qos", 1).await;
    assert_eq!(a.status, 201);
    assert!(has_server(&a));
    for template in ["GameSession", "defaultTemplate"] {
        let a = seatless_write(&srv, &fh2, "fh2", fh2_scid, template, 3).await;
        assert_eq!(a.status, 503, "{template}");
    }
    // FH3 (inferred): a `GameSession` (or `_qos`) write is a ticket session, written seatless,
    // a car meet one without a server; its co-op template is not a ticket (503 seatless).
    let a = seatless_write(&srv, &fh3, "fh3", FH3_SCID, "GameSession", 3).await;
    assert_eq!(a.status, 201, "{}", String::from_utf8_lossy(&a.body));
    assert!(!has_server(&a));
    let a = seatless_write(&srv, &fh3, "fh3", FH3_SCID, "GameSession", 1).await;
    assert_eq!(a.status, 201);
    assert!(has_server(&a));
    let a = seatless_write(&srv, &fh3, "fh3", FH3_SCID, "x_qos", 3).await;
    assert_eq!(a.status, 201);
    assert!(!has_server(&a));
    let a = seatless_write(&srv, &fh3, "fh3", FH3_SCID, "CareerCoopSession", 1).await;
    assert_eq!(a.status, 503);
    // FH3's SmartMatch is on (CR-S185): `momatch` is served, any hopper name; a ticket without its
    // session reference is a 400, no longer a 404 `GAME.NOT_SERVED`.
    let a = host_req(
        &srv.router,
        &fh3,
        "fh3",
        "momatch.xboxlive.com",
        &format!("/serviceconfigs/{FH3_SCID}/hoppers/FreeRoam_qos"),
        Some(json!({})),
    )
    .await;
    assert_eq!(a.status, 400, "{}", String::from_utf8_lossy(&a.body));
    assert_ne!(a.json()["code"], "GAME.NOT_SERVED");
}

#[tokio::test]
async fn a_served_game_answers_game_mismatch_for_another_games_key() {
    // Both served: an FH2 key with `X-Fi-Game: fh3` (and the reverse) is 409 GAME_MISMATCH, as
    // before; only a game the server does not serve at all is GAME_NOT_SERVED (the header first).
    let srv = server(&["fh2", "fh3"]);
    let fh2 = seated(&srv.router, ME_TAG, "fh2", true).await;
    let fh3 = seated(&srv.router, MATE_TAG, "fh3", true).await;
    for (key, game) in [(&fh2, "fh3"), (&fh3, "fh2")] {
        let a = host_req(
            &srv.router,
            key,
            game,
            "achievements.xboxlive.com",
            "/users/me",
            None,
        )
        .await;
        assert_eq!(a.status, 409, "{game}");
        assert_eq!(a.json()["error"]["code"], "GAME_MISMATCH", "{game}");
    }
}

#[tokio::test]
async fn fh3s_routes_are_409_when_fh3_is_not_served() {
    let srv = server(&["fh2"]);
    registered(&srv.router, ME_TAG).await;
    let a = open_session(&srv.router, ME_TAG, "fh3").await;
    assert_eq!(a.status, 409, "{:?}", a.json());
    assert_eq!(a.json()["error"]["code"], "GAME_NOT_SERVED");
    // An FH2 session's key with `X-Fi-Game: fh3` on each new route: 409 GAME_NOT_SERVED (the
    // header is checked before the key, SEAT_API §1).
    let fh2 = seated(&srv.router, ME_TAG, "fh2", false).await;
    for (host, path, body) in [
        ("inventory.xboxlive.com", "/users/me/inventory", None),
        (
            "fh3.rtep.msgamestudios.com",
            "/tenants/fh3/routes/game/1",
            Some(json!({})),
        ),
        (
            "gameserverds.xboxlive.com",
            "/titles/4CE1DFAB/deployments",
            Some(json!({})),
        ),
        ("gameserverds.xboxlive.com", "/xplatqosservers", None),
    ] {
        let a = host_req(&srv.router, &fh2, "fh3", host, path, body).await;
        assert_eq!(a.status, 409, "{host}{path}");
        assert_eq!(a.json()["error"]["code"], "GAME_NOT_SERVED", "{host}{path}");
    }
}
