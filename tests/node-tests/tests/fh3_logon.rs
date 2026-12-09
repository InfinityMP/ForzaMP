//! Forza Horizon 3's Logon, card and profile on the game plane (OD-254 FH3, S-FH3-3): FH2's
//! handlers answer FH3 over FH3's own schema (UserData's `clubId` a guid, three appended fields,
//! the Logon reply's new fields), the boot path's methods with FH2's wire are in FH3's allowlist,
//! `GameSettings.GetGameSettings` answers the game's own defaults, and every FH3 write lands in
//! `game-fh3.sqlite` only.
//!
//! The FH3 schema here is a hand-written subset (the methods under test, with the field names and
//! kinds the handlers read and write, nothing else) in its own game data folder; this binary loads
//! no other FH3 schema (the process keeps the first one). Synthetic names, XUIDs and ids only.

mod common;

use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use common::*;
use fi_auth::keys::SigningKeys;
use fi_lobby::clock::FakeClock;
use fi_lobby::config::{Keys, Settings};
use fi_node::Node;
use fi_node::game::GamePlane;
use fi_registry::Registry;
use fi_registry::secrets::{IpHashKey, Peppers};
use fi_xtsw::{Envelope, Schema, decode_results, encode_params, parse_envelope};
use rusqlite::Connection;
use serde_json::{Value as Json, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

const HOST: &str = "gameservices.fh3.forzamotorsport.net";
const PATH: &str = "/Services.FH3Release/o.xtsw";
const NIL: &str = "00000000-0000-0000-0000-000000000000";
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

fn f(name: &str, kind: &str) -> Json {
    json!({ "name": name, "kind": kind })
}

fn st(name: &str, ty: &str) -> Json {
    json!({ "name": name, "kind": "struct", "type": ty })
}

fn arr(name: &str, elem: &str, max: u32) -> Json {
    json!({ "name": name, "kind": "array", "elem": { "kind": elem }, "max_count": max })
}

fn arr_of(name: &str, ty: &str, max: u32) -> Json {
    json!({ "name": name, "kind": "array", "elem": { "kind": "struct", "type": ty }, "max_count": max })
}

/// The FH3 subset: UserData with its guid `clubId` and three appended fields, the Logon in its
/// FH3 shape (no `gameCarIds`, `SecurityId`, nine categories, the new lists), the card, the
/// profile syncs, Reconcile, the boot path's methods with FH2's wire, GetGameSettings, one method
/// FH3 does not serve (`User.GetEconomySettings`: FH3's `GameSettings.GetGameSettings` replaced
/// it) and one of a dropped surface (`Scoreboard.DownloadFile`: the ghosts, an empty success).
fn fh3_schema() -> Json {
    let class = |name: &str, methods: Json| {
        let assembly = if name.starts_with("Xls.") {
            "Xls.WebServices"
        } else {
            "Forza.WebServices"
        };
        json!({ "className": format!("{name}, {assembly}"), "methods": methods })
    };
    let m = |params: Option<&str>, results: Option<&str>| json!({ "params": params, "results": results });
    let s = |fields: Vec<Json>| json!({ "kind": "struct", "fields": fields });
    let services = json!({
        "Forza.WebServices.User": class("Forza.WebServices.User", json!({
            "Logon": m(Some("Logon_Parameters"), Some("Logon_Results")),
            "SetPlayerCardInfo": m(Some("SetPlayerCardInfo_Parameters"), None),
            "GetPermissionsTable": m(None, Some("GetPermissionsTable_Results")),
            "GetEconomySettings": m(None, Some("GetPayout_Results")),
            "RetrieveOnlineCredits": m(None, Some("RetrieveOnlineCredits_Results")),
            "GetOwnedProducts": m(None, Some("GetOwnedProducts_Results")),
        })),
        "Xls.WebServices.User": class("Xls.WebServices.User", json!({
            "GetUserData": m(None, Some("GetUserData_Results")),
            "GetUserDatas": m(Some("GetUserDatas_Parameters"), Some("GetUserDatas_Results")),
            "SetFriends": m(Some("SetFriends_Parameters"), None),
        })),
        "Forza.WebServices.OnlineProfile": class("Forza.WebServices.OnlineProfile", json!({
            "UpdateAll": m(Some("UpdateAll_Parameters"), None),
            "UpdateAllTables": m(Some("UpdateAllTables_Parameters"), None),
        })),
        "Xls.WebServices.Transaction": class("Xls.WebServices.Transaction", json!({
            "Reconcile": m(Some("Reconcile_Parameters"), Some("Reconcile_Results")),
        })),
        "Forza.WebServices.DailyCreditBonus": class("Forza.WebServices.DailyCreditBonus", json!({
            "GetPayout": m(None, Some("GetPayout_Results")),
        })),
        "Forza.WebServices.GameplayLog": class("Forza.WebServices.GameplayLog", json!({
            "Write": m(Some("Write_Parameters"), None),
        })),
        "Forza.WebServices.Hopper": class("Forza.WebServices.Hopper", json!({
            "GetPlayerSkills": m(Some("GetPlayerSkills_Parameters"), Some("GetPlayerSkills_Results")),
        })),
        "Xls.WebServices.Notifications": class("Xls.WebServices.Notifications", json!({
            "StartNewSession": m(None, Some("StartNewSession_Results")),
            "GetCategories": m(None, Some("GetCategories_Results")),
            "GetThumbnail": m(Some("GetThumbnail_Parameters"), Some("GetThumbnail_Results")),
        })),
        "Forza.WebServices.GameSettings": class("Forza.WebServices.GameSettings", json!({
            "GetGameSettings": m(None, Some("GetGameSettings_Results")),
        })),
        "Forza.WebServices.Scoreboard": class("Forza.WebServices.Scoreboard", json!({
            "DownloadFile": m(None, Some("GetPayout_Results")),
        })),
    });
    let types0 = json!({
            "UserData": s(vec![
                f("qwXuid", "u64"), f("wzGamerTag", "string"), f("flags", "u8"),
                f("clubId", "guid"), f("clubTag", "string"), f("clubTopTierCount", "i32"),
                f("roleInClub", "i32"), f("acceptsClubInvites", "bool"),
                f("currentCareerLevel", "u32"), f("currentBadgeId", "u16"),
                f("currentPlayerTitleId", "u16"), f("currentDriverModelId", "i32"),
                f("region", "i16"), f("licensePlate", "string"),
            ]),
            "Checkpoint": s(vec![f("profileId", "blob"), f("transactionCount", "i32")]),
            "LogonData": s(vec![
                f("xuid", "u64"), f("gamerTag", "string"), f("region", "i32"),
                st("clientProfile", "Checkpoint"), f("titleVersion", "i32"),
                f("currentCareerLevel", "u32"), f("currentBadgeId", "u16"),
                f("currentPlayerTitleId", "u16"), arr("friendXuids", "u64", 1100),
            ]),
            "Logon_Parameters": s(vec![st("loginData", "LogonData")]),
            "Permission": s(vec![
                f("methodId", "i32"), f("tier", "i32"), f("isEnabled", "bool"), f("access", "i32"),
            ]),
            "Category": s(vec![
                f("type", "i32"), f("name", "string"), f("description", "string"),
                f("backgroundImageFileId", "i32"),
            ]),
            "LogConfig": s(vec![f("Enabled", "bool"), f("FlushInterval", "u32"), f("Throttle", "blob")]),
            "PushTag": s(vec![f("tag", "string")]),
            "LogonResponse": s(vec![
                f("isProfileValid", "bool"), f("lastOnlineProfileUpdateAllTablesTranId", "i32"),
                arr_of("permissions", "Permission", 256), f("featureAreasBanMask", "u32"),
                f("userFlags", "u8"), f("upsellOfferId", "i64"), f("upsellText", "string"),
                arr("vipOfferIds", "i64", 16), st("userData", "UserData"), f("SecurityId", "guid"),
                f("notificationNonce", "i16"), f("notificationPollIntervalSeconds", "i32"),
                f("defaultFriendsPollIntervalSeconds", "u32"),
                f("maxFriendsPollIntervalSeconds", "u32"),
                arr_of("notificationCategories", "Category", 9), st("gameplayLogConfig", "LogConfig"),
                f("defaultTimeoutMs", "i32"), f("defaultContentTimeoutMs", "i32"),
                f("defaultInGameTimeoutMs", "i32"), arr("featuredUserEntries", "u32", 10),
                arr_of("pushNotificationTags", "PushTag", 20),
            ]),
    });
    let types1 = json!({
            "Logon_Results": s(vec![st("responseData", "LogonResponse")]),
            "SetPlayerCardInfo_Parameters": s(vec![
                f("currentCareerLevel", "u32"), f("currentBadgeId", "u16"),
                f("currentPlayerTitleId", "u16"),
            ]),
            "GetPermissionsTable_Results": s(vec![
                arr_of("permissions", "Permission", 256), f("featureAreasBanMask", "u32"),
                f("userFlags", "u8"),
            ]),
            "RetrieveOnlineCredits_Results": s(vec![f("credit", "i32")]),
            "GetOwnedProducts_Results": s(vec![arr("ownedProducts", "i32", 64)]),
            "GetUserData_Results": s(vec![st("userData", "UserData")]),
            "GetUserDatas_Parameters": s(vec![arr("xuids", "u64", 1100), f("numberOfUsers", "i32")]),
            "GetUserDatas_Results": s(vec![arr_of("userDatas", "UserData", 1100)]),
            "SetFriends_Parameters": s(vec![arr("xuids", "u64", 1100)]),
            "Options": s(vec![f("aiAggression", "i32"), f("audioQuality", "i32")]),
    });
    let types2 = json!({
            "UpdateAll_Parameters": s(vec![arr_of("assists", "Options", 4)]),
            "Car": s(vec![f("id", "i32"), f("vin", "string"), f("topSpeed", "f32")]),
            "UpdateAllTables_Parameters": s(vec![
                f("transactionId", "i32"), arr_of("garageCars", "Car", 64),
                arr("deleteGarageCars", "i32", 64),
            ]),
            "Reconcile_Parameters": s(vec![f("transactionId", "guid")]),
            "Reconcile_Results": s(vec![f("WebRequestPayload", "blob"), f("cbMaxAvailable", "u32")]),
            "Payout": s(vec![f("amount", "i32"), f("HopperPayout", "i32")]),
            "GetPayout_Results": s(vec![st("dailyPayout", "Payout")]),
            "Write_Parameters": s(vec![f("data", "blob")]),
            "SkillRequest": s(vec![f("xuid", "u64"), f("currentTeamIndex", "i32")]),
            "Skill": s(vec![f("xuid", "u64"), f("skillLevel", "i32"), f("teamIndexRecommendation", "i32")]),
            "GetPlayerSkills_Parameters": s(vec![arr_of("playerSkillRequests", "SkillRequest", 16)]),
            "GetPlayerSkills_Results": s(vec![
                arr_of("playerSkillData", "Skill", 16), f("playerLevelToTarget", "i32"),
            ]),
            "StartNewSession_Results": s(vec![f("nonce", "i16"), f("nextRetrieveSeconds", "i32")]),
            "GetCategories_Results": s(vec![arr_of("results", "Category", 9)]),
            "GetThumbnail_Parameters": s(vec![f("fileId", "i32")]),
            "GetThumbnail_Results": s(vec![f("data", "blob"), f("thumbnailSize", "i32")]),
    });
    let types3 = json!({
            "Economy": s(vec![
                f("TokensEnabled", "bool"), f("CreditDestinationBonus", "u64"),
                f("TombolaPrizeScale", "f32"), f("SubmitXpFrequencyMs", "u64"),
                f("XpPerKmOnline", "u64"), f("XpPerKmOffline", "u64"), f("CreditPerKm", "u64"),
                f("BaseFanAmount", "u64"), f("FansPerKm", "u64"),
                arr_of("makeDiscounts", "Payout", 100),
            ]),
            "Telemetry": s(vec![f("PlayerHeartbeatIntervalInSeconds", "i32"), f("CellPriority", "u16")]),
            "Multiplayer": s(vec![
                f("RoundTripTimeThreshold", "i32"), f("KillHardwareOnChatFailure", "bool"),
                f("PlayerThrottlePercentage", "i32"),
            ]),
            "Settings": s(vec![
                st("EconomyFeatureSettings", "Economy"), st("MultiplayerFeatureSettings", "Multiplayer"),
                st("TelemetryFeatureSettings", "Telemetry"),
            ]),
            "GetGameSettings_Results": s(vec![st("gameSettings", "Settings")]),
    });
    let mut types = serde_json::Map::new();
    for chunk in [types0, types1, types2, types3] {
        if let Json::Object(m) = chunk {
            types.extend(m);
        }
    }
    json!({ "services": services, "types": types })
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
    dir: tempfile::TempDir,
    router: axum::Router,
}

impl Srv {
    fn fh2_store(&self) -> Connection {
        Connection::open(self.dir.path().join("game.sqlite")).unwrap()
    }

    fn fh3_store(&self) -> Connection {
        Connection::open(self.dir.path().join(FH3_STORE)).unwrap()
    }
}

/// A server serving FH2 (the tree's game data) and FH3 (the hand-written subset).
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
    let node = Node {
        lobby,
        game: Arc::new(game),
    };
    let router = router_of(&node);
    Srv { dir, router }
}

async fn registered(router: &axum::Router, name: &str) {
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

/// A seated `name`'s game session of `game`: its key and XUID.
async fn seated(router: &axum::Router, name: &str, game: &str) -> (String, u64) {
    let req = Request::builder()
        .method("POST")
        .uri("/seat/v1/sessions")
        .header("content-type", "application/json")
        .header("x-fi-game", game)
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

/// One Forza RPC of the FH3 session `key`, its parameters encoded with FH3's schema (with an
/// `X-TransactionId` when `transaction`).
async fn fh3_rpc_with(
    router: &axum::Router,
    key: &str,
    class: &str,
    method: &str,
    params: &Json,
    lang: &str,
    transaction: Option<&str>,
) -> Answer {
    let body = encode_params(&schema(), class, method, params).unwrap();
    let mut b = Request::builder()
        .method("POST")
        .uri(format!("/{HOST}{PATH}"))
        .header("x-fi-session", key)
        .header("x-fi-game", "fh3")
        .header("x-fh2-original-url", format!("https://{HOST}{PATH}"))
        .header("x-fh2-request-id", next_id())
        .header("x-fh2-lang", lang)
        .header("x-classname", class_header(class))
        .header("x-method", method)
        .header("content-type", "bin/xtsw");
    if let Some(t) = transaction {
        b = b.header("x-transactionid", t);
    }
    send(router, b.body(Body::from(body)).unwrap()).await
}

async fn fh3_rpc(
    router: &axum::Router,
    key: &str,
    class: &str,
    method: &str,
    params: &Json,
) -> Json {
    let a = fh3_rpc_with(router, key, class, method, params, "en", None).await;
    results(&a, class, method)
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

/// A synthetic FH3 `loginData`: the session's XUID, a made-up card and checkpoint.
fn login(xuid: u64, level: u32, count: i32) -> Json {
    json!({ "loginData": {
        "xuid": xuid, "gamerTag": ME_TAG, "region": 3,
        "clientProfile": { "profileId": "00112233445566778899aabbccddeeff0011223344556677",
            "transactionCount": count },
        "titleVersion": 125, "currentCareerLevel": level, "currentBadgeId": 12,
        "currentPlayerTitleId": 34, "friendXuids": [MATE],
    }})
}

/// Puts `xuid` in a synthetic Car Club of `id` in the store `c`.
fn in_club(c: &Connection, xuid: u64, id: i64, tag: &str) {
    c.execute(
        "INSERT INTO game_club (id, tag, name, privacy, created_at) VALUES (?1, ?2, ?2, 0, 0)",
        rusqlite::params![id, tag],
    )
    .unwrap();
    c.execute(
        "INSERT INTO game_club_member (xuid, club_id, role, joined_at) VALUES (?1, ?2, 1, 0)",
        rusqlite::params![xuid as i64, id],
    )
    .unwrap();
}

const USER: &str = "Forza.WebServices.User";
const XLS_USER: &str = "Xls.WebServices.User";

#[tokio::test]
async fn the_logon_round_trips_over_fh3s_schema_and_shows_no_club() {
    let srv = server();
    registered(&srv.router, ME_TAG).await;
    let (key, xuid) = seated(&srv.router, ME_TAG, "fh3").await;
    for lang in ["en", "pt-BR"] {
        let a = fh3_rpc_with(
            &srv.router,
            &key,
            USER,
            "Logon",
            &login(xuid, 41, 9),
            lang,
            None,
        )
        .await;
        let r = &results(&a, USER, "Logon")["responseData"];
        assert_eq!(r["isProfileValid"], true);
        // No tables synced yet: the client's own count is echoed.
        assert_eq!(r["lastOnlineProfileUpdateAllTablesTranId"], 9);
        let permissions = r["permissions"].as_array().unwrap();
        assert_eq!(permissions.len(), 256);
        assert!(
            permissions
                .iter()
                .all(|p| p["isEnabled"] == true && p["access"] == 0)
        );
        // The card echoed, no club (the nil guid), FH3's three fields and the new reply fields
        // at their defaults.
        let u = &r["userData"];
        assert_eq!(u["qwXuid"], xuid);
        assert_eq!(u["wzGamerTag"], ME_TAG);
        assert_eq!(u["clubId"], NIL);
        assert_eq!(u["clubTag"], "");
        assert_eq!(u["currentCareerLevel"], 41);
        assert_eq!(u["currentBadgeId"], 12);
        assert_eq!(u["currentPlayerTitleId"], 34);
        assert_eq!(u["currentDriverModelId"], 0);
        assert_eq!(u["region"], 0);
        assert_eq!(u["licensePlate"], "");
        assert_eq!(r["SecurityId"], NIL);
        assert_eq!(r["featuredUserEntries"], json!([]));
        assert_eq!(r["pushNotificationTags"], json!([]));
        let categories = r["notificationCategories"].as_array().unwrap();
        assert!(!categories.is_empty() && categories.len() <= 9);
        let news = categories.iter().find(|c| c["type"] == 1).unwrap();
        let expected = if lang == "en" { "News" } else { "Notícias" };
        assert_eq!(news["name"], expected, "{lang}");
    }
    // Club rows kept from before the Car Clubs were dropped are not read: no club in Logon or
    // GetUserData.
    in_club(&srv.fh3_store(), xuid, 42, "SYN");
    let a = fh3_rpc_with(
        &srv.router,
        &key,
        USER,
        "Logon",
        &login(xuid, 41, 9),
        "en",
        None,
    )
    .await;
    let u = results(&a, USER, "Logon")["responseData"]["userData"].clone();
    assert_eq!(u["clubId"], NIL);
    assert_eq!(u["clubTag"], "");
    assert_eq!(u["roleInClub"], 0);
    assert_eq!(u["acceptsClubInvites"], true);
    let g = fh3_rpc(&srv.router, &key, XLS_USER, "GetUserData", &json!({})).await;
    assert_eq!(g["userData"], u);
}

#[tokio::test]
async fn every_new_fh3_method_answers() {
    let srv = server();
    registered(&srv.router, ME_TAG).await;
    registered(&srv.router, MATE_TAG).await;
    let (mate_key, mate) = seated(&srv.router, MATE_TAG, "fh3").await;
    fh3_rpc(&srv.router, &mate_key, USER, "Logon", &login(mate, 7, 1)).await;
    let (key, xuid) = seated(&srv.router, ME_TAG, "fh3").await;
    fh3_rpc(&srv.router, &key, USER, "Logon", &login(xuid, 41, 9)).await;
    // The card.
    let card = json!({"currentCareerLevel": 42, "currentBadgeId": 5, "currentPlayerTitleId": 6});
    assert_eq!(
        fh3_rpc(&srv.router, &key, USER, "SetPlayerCardInfo", &card).await,
        json!({})
    );
    let own = fh3_rpc(&srv.router, &key, XLS_USER, "GetUserData", &json!({})).await;
    assert_eq!(own["userData"]["currentCareerLevel"], 42);
    // Other players' UserData: the caller's own, a player's last card, a XUID never served.
    let stranger = 2_535_200_000_009_999u64;
    let many = fh3_rpc(
        &srv.router,
        &key,
        XLS_USER,
        "GetUserDatas",
        &json!({"xuids": [xuid, mate, stranger], "numberOfUsers": 3}),
    )
    .await;
    let list = many["userDatas"].as_array().unwrap();
    assert_eq!(list.len(), 3);
    assert_eq!(list[0], own["userData"]);
    assert_eq!(list[1]["qwXuid"], mate);
    assert_eq!(list[1]["wzGamerTag"], MATE_TAG);
    assert_eq!(list[1]["currentCareerLevel"], 7);
    assert_eq!(list[1]["clubId"], NIL);
    assert_eq!(list[2]["qwXuid"], stranger);
    assert!(!list[2]["wzGamerTag"].as_str().unwrap().is_empty());
    // `numberOfUsers` caps the answer.
    let one = fh3_rpc(
        &srv.router,
        &key,
        XLS_USER,
        "GetUserDatas",
        &json!({"xuids": [mate, stranger], "numberOfUsers": 1}),
    )
    .await;
    assert_eq!(one["userDatas"].as_array().unwrap().len(), 1);
    // The profile syncs, stored as sent: the next Logon answers the tables' checkpoint.
    let profile = json!({"assists": [{"aiAggression": 2, "audioQuality": 1}]});
    let p = "Forza.WebServices.OnlineProfile";
    assert_eq!(
        fh3_rpc(&srv.router, &key, p, "UpdateAll", &profile).await,
        json!({})
    );
    let tables = json!({"transactionId": 17, "garageCars": [{"id": 3, "vin": "SYNTH0001", "topSpeed": 80.5}]});
    assert_eq!(
        fh3_rpc(&srv.router, &key, p, "UpdateAllTables", &tables).await,
        json!({})
    );
    let again = fh3_rpc(&srv.router, &key, USER, "Logon", &login(xuid, 42, 9)).await;
    assert_eq!(
        again["responseData"]["lastOnlineProfileUpdateAllTablesTranId"],
        17
    );
    // The boot path's methods with FH2's wire, FH2's replies.
    let permissions = fh3_rpc(&srv.router, &key, USER, "GetPermissionsTable", &json!({})).await;
    assert_eq!(permissions["permissions"].as_array().unwrap().len(), 256);
    assert_eq!(
        fh3_rpc(&srv.router, &key, USER, "GetOwnedProducts", &json!({})).await,
        json!({"ownedProducts": []})
    );
    let payout = fh3_rpc(
        &srv.router,
        &key,
        "Forza.WebServices.DailyCreditBonus",
        "GetPayout",
        &json!({}),
    )
    .await;
    assert_eq!(
        payout,
        json!({"dailyPayout": {"amount": 0, "HopperPayout": 0}})
    );
    assert_eq!(
        fh3_rpc(
            &srv.router,
            &key,
            "Forza.WebServices.GameplayLog",
            "Write",
            &json!({"data": "00ff"})
        )
        .await,
        json!({})
    );
    let skills = fh3_rpc(
        &srv.router,
        &key,
        "Forza.WebServices.Hopper",
        "GetPlayerSkills",
        &json!({"playerSkillRequests": [{"xuid": mate, "currentTeamIndex": 1}]}),
    )
    .await;
    assert_eq!(
        skills,
        json!({"playerSkillData": [{"xuid": mate, "skillLevel": 25, "teamIndexRecommendation": 1}],
            "playerLevelToTarget": 0})
    );
    assert_eq!(
        fh3_rpc(
            &srv.router,
            &key,
            XLS_USER,
            "SetFriends",
            &json!({"xuids": [mate]})
        )
        .await,
        json!({})
    );
    let n = "Xls.WebServices.Notifications";
    assert_eq!(
        fh3_rpc(&srv.router, &key, n, "StartNewSession", &json!({})).await,
        json!({"nonce": 1, "nextRetrieveSeconds": 300})
    );
    assert_eq!(
        fh3_rpc(&srv.router, &key, n, "GetCategories", &json!({})).await,
        json!({"results": []})
    );
    assert_eq!(
        fh3_rpc(&srv.router, &key, n, "GetThumbnail", &json!({"fileId": 4})).await,
        json!({"data": "", "thumbnailSize": 0})
    );
    // GetGameSettings: the game's own defaults, never zeros where a zero changes the game.
    let gs = fh3_rpc(
        &srv.router,
        &key,
        "Forza.WebServices.GameSettings",
        "GetGameSettings",
        &json!({}),
    )
    .await;
    let e = &gs["gameSettings"]["EconomyFeatureSettings"];
    assert_eq!(e["TokensEnabled"], false);
    assert_eq!(e["CreditDestinationBonus"], 30000);
    assert_eq!(e["XpPerKmOnline"], 640);
    assert_eq!(e["XpPerKmOffline"], 750);
    assert_eq!(e["CreditPerKm"], 930);
    assert_eq!(e["BaseFanAmount"], 20000);
    assert_eq!(e["FansPerKm"], 586);
    assert_eq!(e["SubmitXpFrequencyMs"], 300_000);
    assert_eq!(e["TombolaPrizeScale"], 1.0);
    assert_eq!(e["makeDiscounts"], json!([]));
    assert_eq!(
        gs["gameSettings"]["TelemetryFeatureSettings"]["PlayerHeartbeatIntervalInSeconds"],
        60
    );
    assert_eq!(
        gs["gameSettings"]["MultiplayerFeatureSettings"]["KillHardwareOnChatFailure"],
        false
    );
    // A reconcilable method's transaction is kept and Reconcile hands the reply back.
    let t = "6f1c2b3a-0000-4000-8000-00000000c0de";
    let a = fh3_rpc_with(
        &srv.router,
        &key,
        USER,
        "RetrieveOnlineCredits",
        &json!({}),
        "en",
        Some(t),
    )
    .await;
    assert_eq!(
        results(&a, USER, "RetrieveOnlineCredits"),
        json!({"credit": 0})
    );
    let r = fh3_rpc(
        &srv.router,
        &key,
        "Xls.WebServices.Transaction",
        "Reconcile",
        &json!({"transactionId": t}),
    )
    .await;
    assert_eq!(r["WebRequestPayload"], fi_xtsw::hex(&a.body));
    assert_eq!(r["cbMaxAvailable"], a.body.len());
    // A dropped surface (the ghosts, owner 2026-12-04): an ok envelope with nothing in it.
    let a = fh3_rpc_with(
        &srv.router,
        &key,
        "Forza.WebServices.Scoreboard",
        "DownloadFile",
        &json!({}),
        "en",
        None,
    )
    .await;
    assert_eq!(
        results(&a, "Forza.WebServices.Scoreboard", "DownloadFile"),
        json!({"dailyPayout": {"amount": 0, "HopperPayout": 0}})
    );
    // A method in FH3's schema that is not in its allowlist: 404 before the body is read.
    let a = fh3_rpc_with(
        &srv.router,
        &key,
        USER,
        "GetEconomySettings",
        &json!({}),
        "en",
        None,
    )
    .await;
    assert_eq!(a.status, 404);
    assert_eq!(a.json()["code"], "GAME.NOT_SERVED");
    assert_eq!(a.json()["details"]["method"], "GetEconomySettings");
}

/// The rows of `table` in the store `c`, by XUID.
fn xuids(c: &Connection, table: &str) -> Vec<u64> {
    let mut st = c
        .prepare(&format!("SELECT DISTINCT xuid FROM {table} ORDER BY xuid"))
        .unwrap();
    st.query_map([], |r| r.get::<_, i64>(0))
        .unwrap()
        .map(|x| x.unwrap() as u64)
        .collect()
}

#[tokio::test]
async fn fh3_writes_land_in_game_fh3_sqlite_only() {
    let srv = server();
    registered(&srv.router, ME_TAG).await;
    registered(&srv.router, MATE_TAG).await;
    // One name in both games: its FH2 Logon (FH2's schema and file) first, then FH3's.
    let (fh2_key, fh2_xuid) = seated(&srv.router, ME_TAG, "fh2").await;
    let fh2 = Client {
        router: srv.router.clone(),
        key: fh2_key,
        xuid: fh2_xuid,
        tag: ME_TAG.to_owned(),
    };
    let fh2_login = json!({"loginData": {"xuid": fh2_xuid, "gamerTag": ME_TAG, "currentCareerLevel": 5,
        "currentBadgeId": 1, "currentPlayerTitleId": 2, "titleVersion": 60,
        "clientProfile": {"transactionCount": 3}}});
    rpc(&fh2, "Forza.WebServices.User", "Logon", &fh2_login)
        .await
        .unwrap();
    let (key, xuid) = seated(&srv.router, ME_TAG, "fh3").await;
    assert_ne!(xuid, fh2_xuid);
    let (mate_key, mate) = seated(&srv.router, MATE_TAG, "fh3").await;
    for (k, x, level) in [(&key, xuid, 41), (&mate_key, mate, 7)] {
        fh3_rpc(&srv.router, k, USER, "Logon", &login(x, level, 9)).await;
    }
    let card = json!({"currentCareerLevel": 43, "currentBadgeId": 5, "currentPlayerTitleId": 6});
    fh3_rpc(&srv.router, &key, USER, "SetPlayerCardInfo", &card).await;
    let p = "Forza.WebServices.OnlineProfile";
    fh3_rpc(
        &srv.router,
        &key,
        p,
        "UpdateAll",
        &json!({"assists": [{"aiAggression": 1}]}),
    )
    .await;
    let tables = json!({"transactionId": 4, "garageCars": [{"id": 1, "vin": "SYNTH0002"}]});
    fh3_rpc(&srv.router, &key, p, "UpdateAllTables", &tables).await;
    let t = "6f1c2b3a-0000-4000-8000-00000000beef";
    fh3_rpc_with(
        &srv.router,
        &key,
        USER,
        "RetrieveOnlineCredits",
        &json!({}),
        "en",
        Some(t),
    )
    .await;
    // Every FH3 row in FH3's file; FH2's file holds the FH2 Logon only.
    let (fh2_db, fh3_db) = (srv.fh2_store(), srv.fh3_store());
    assert_eq!(xuids(&fh3_db, "game_logon"), {
        let mut v = vec![xuid, mate];
        v.sort();
        v
    });
    assert_eq!(xuids(&fh3_db, "game_profile"), [xuid]);
    assert_eq!(xuids(&fh3_db, "game_profile_table"), [xuid]);
    assert_eq!(xuids(&fh3_db, "game_transaction"), [xuid]);
    assert_eq!(xuids(&fh2_db, "game_logon"), [fh2_xuid]);
    for table in ["game_profile", "game_profile_table", "game_transaction"] {
        assert!(xuids(&fh2_db, table).is_empty(), "{table}");
    }
    // Each game keeps its own card.
    let level = |c: &Connection, x: u64| -> i64 {
        c.query_row(
            "SELECT career_level FROM game_logon WHERE xuid = ?1",
            [x as i64],
            |r| r.get(0),
        )
        .unwrap()
    };
    assert_eq!(level(&fh2_db, fh2_xuid), 5);
    assert_eq!(level(&fh3_db, xuid), 43);
    let tran: i64 = fh3_db
        .query_row(
            "SELECT tables_tran_id FROM game_logon WHERE xuid = ?1",
            [xuid as i64],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(tran, 4);
}
