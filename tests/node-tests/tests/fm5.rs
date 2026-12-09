//! Forza Motorsport 5's game plane for every player of the server (OD-254 M2 S7; DESIGN.md §5.3
//! row "FM5"; GAME_PLATFORM.md §3a "Forza Motorsport 5", "Career and scores (M7)"). Ports of
//! OD-253's `world-tests/tests/fm5.rs` (production's bytes) and `matchmaking-tests/tests/fm5.rs` (each game keeps to its own table, FM5 served only
//! when configured), on one `game.sqlite` with several seated FM5 careers. The byte comparisons with
//! production's fm5 surface (`fi_surfaces::game::proxy::fm5::answer`; its pure replies and by-name
//! fallbacks) use the bytes recorded from it (`fixtures/golden.txt`). The leaderboards are dropped
//! (owner, 2026-12-04): scores are acknowledged and never kept, GetBestScores is always the game's
//! reset. Synthetic names and XUIDs only.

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
use serde_json::{Value as Json, json};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

const HOST: &str = "gameservices.fm5.forzamotorsport.net";
const PATH: &str = "/Services.FM5Release/o.xtsw";
const USER: &str = "Forza.WebServices.User";
const PROFILE: &str = "Forza.WebServices.OnlineProfile";
const SCORES: &str = "Forza.WebServices.Scoreboard";
const CHECKPOINT: &str = "lastOnlineProfileUpdateAllTablesTranId";

fn keys() -> Keys {
    use base64::Engine;
    let b64 = |b: &[u8]| base64::engine::general_purpose::STANDARD.encode(b);
    Keys {
        peppers: Peppers::single([7; 32]),
        ip_key: IpHashKey::new([9; 32]),
        grant: SigningKeys::parse("G", &format!("g1:{}", b64(&[0x42; 32]))).unwrap(),
    }
}

/// A server serving `games` (the lobby's `games` and the game plane's folders), with nobody
/// seated yet. Every game reads the tree's game data folder.
struct Srv {
    dir: tempfile::TempDir,
    node: Node,
    router: axum::Router,
}

fn server(lobby_games: &[&str], plane_games: &[&str]) -> Srv {
    let dir = tempfile::tempdir().unwrap();
    let clock = Arc::new(FakeClock::new(now_ms()));
    let settings = Settings {
        games: lobby_games.iter().map(|g| (*g).to_owned()).collect(),
        ..Settings::default()
    };
    let lobby = fi_lobby::App::new(Registry::open_in_memory().unwrap(), keys(), settings, clock);
    let gamedata: BTreeMap<String, PathBuf> = plane_games
        .iter()
        .map(|g| ((*g).to_owned(), data_dir()))
        .collect();
    let game = GamePlane::open(&dir.path().join("game.sqlite"), &gamedata).unwrap();
    let node = Node {
        lobby,
        game: Arc::new(game),
    };
    let router = router_of(&node);
    Srv { dir, node, router }
}

/// FH2 and FM5 served.
fn both() -> Srv {
    server(&["fh2", "fm5"], &["fh2", "fm5"])
}

impl Srv {
    fn db(&self) -> rusqlite::Connection {
        rusqlite::Connection::open(self.dir.path().join("game.sqlite")).unwrap()
    }
}

/// A `POST /seat/v1/sessions` of `name` for `game`.
async fn open_session(router: &axum::Router, name: &str, game: &str) -> Answer {
    let req = Request::builder()
        .method(Method::POST)
        .uri("/seat/v1/sessions")
        .header("content-type", "application/json")
        .header("x-fi-game", game)
        .body(Body::from(json!({"name": name, "pin": PIN}).to_string()))
        .unwrap();
    send(router, req).await
}

/// Registers `name`, accepts the policy and opens its game session of `game`.
async fn seated(router: &axum::Router, name: &str, game: &str) -> Client {
    for (method, path, body) in [
        (
            Method::POST,
            "/seat/v1/profiles",
            json!({"name": name, "pin": PIN}),
        ),
        (
            Method::POST,
            "/seat/v1/presence",
            json!({"name": name, "pin": PIN}),
        ),
    ] {
        let a = seat(router, method.clone(), path, None, body).await;
        assert!(a.status.is_success(), "{path}: {:?}", a.json());
        if path.ends_with("presence") {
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
    }
    let a = open_session(router, name, game).await;
    assert_eq!(a.status, StatusCode::CREATED, "{:?}", a.json());
    let s = a.json();
    Client {
        router: router.clone(),
        key: s["sessionKey"].as_str().unwrap().to_owned(),
        xuid: s["xuid"].as_str().unwrap().parse().unwrap(),
        tag: name.to_owned(),
    }
}

/// One FM5 RPC with a raw body, sent with `game` as `X-Fi-Game`.
async fn raw_as(
    c: &Client,
    game: &str,
    key: &str,
    method: &str,
    body: Vec<u8>,
    lang: &str,
    id: &str,
) -> Answer {
    let req = Request::builder()
        .method("POST")
        .uri(format!("/{HOST}{PATH}"))
        .header("x-fi-session", &c.key)
        .header("x-fi-game", game)
        .header("x-fh2-original-url", format!("https://{HOST}{PATH}"))
        .header("x-fh2-request-id", id)
        .header("x-fh2-lang", lang)
        .header("x-classname", class_header(key))
        .header("x-method", method)
        .header("content-type", "bin/xtsw")
        .body(Body::from(body))
        .unwrap();
    send(&c.router, req).await
}

async fn raw_with(
    c: &Client,
    key: &str,
    method: &str,
    body: Vec<u8>,
    lang: &str,
    id: &str,
) -> Answer {
    raw_as(c, "fm5", key, method, body, lang, id).await
}

/// An FM5 RPC of `c` with request id `id`: `Ok(results)` or `Err(Xls code)`.
async fn call_id(
    c: &Client,
    key: &str,
    method: &str,
    params: &Json,
    id: &str,
) -> Result<Json, u32> {
    let body = encode_params(Schema::fm5(), key, method, params).unwrap();
    let a = raw_with(c, key, method, body, "en-US", id).await;
    assert_eq!(
        a.status,
        StatusCode::OK,
        "{method}: {}",
        String::from_utf8_lossy(&a.body)
    );
    match parse_envelope(&a.body).unwrap() {
        Envelope::Ok { results } => Ok(decode_results(Schema::fm5(), key, method, results)
            .unwrap()
            .into_json()),
        Envelope::Error { code, .. } => Err(code),
    }
}

async fn call(c: &Client, key: &str, method: &str, params: &Json) -> Result<Json, u32> {
    call_id(c, key, method, params, &next_id()).await
}

#[tokio::test]
async fn pure_replies_and_by_name_fallbacks_equal_productions_bytes() {
    let srv = both();
    let a = seated(&srv.router, ME_TAG, "fm5").await;
    let pure = [
        (USER, "GetPermissionsTable"),
        (USER, "GetContentAd"),
        (USER, "GetOwnedProducts"),
        (USER, "RetrieveOnlineCredits"),
        (USER, "GetForzaAssetCounts"),
        (USER, "SetPlayerCardInfo"),
        ("Forza.WebServices.Drivatar", "GetDrivatarsForCache"),
        (
            "Forza.WebServices.Drivatar",
            "GetDrivatarInformationForTrack",
        ),
        ("Forza.WebServices.Drivatar", "SaveDrivatarInformation"),
        (
            "Forza.WebServices.Drivatar",
            "GetDrivatarInformationForRace",
        ),
        ("Forza.WebServices.DailyCreditBonus", "GetPayout"),
        ("Forza.WebServices.GameplayLog", "Write"),
        ("Forza.WebServices.Storefront", "GetFileKeywords"),
        ("Forza.WebServices.Storefront", "GetMyFileList"),
        (SCORES, "GetTimeTrials"),
        (SCORES, "GetRival"),
        (SCORES, "DownloadFile"),
        (
            "Forza.WebServices.ContentVersioning",
            "CreateVersionedTuneFromStructs",
        ),
        ("Forza.WebServices.Hopper", "GetList"),
        ("Forza.WebServices.Hopper", "GetPlayerSkills"),
        (PROFILE, "UpdateLivery"),
        ("Xls.WebServices.User", "SetFriends"),
        ("Xls.WebServices.Notifications", "RetrieveForUser"),
        ("Xls.WebServices.Notifications", "StartNewSession"),
        ("Xls.WebServices.Transaction", "Reconcile"),
    ];
    let mut compared = 0;
    for lang in ["en-US", "pt-BR"] {
        for (key, method) in pure {
            // Answered by name: an empty body is what both see.
            let ours = raw_with(&a, key, method, Vec::new(), lang, &next_id()).await;
            assert_eq!(
                format!("{:?}", ours.status.as_u16()),
                fxd("fm5.1"),
                "{key}.{method}"
            );
            assert_eq!(ours.body, fxb("fm5.2"), "{key}.{method} {lang}");
            compared += 1;
        }
    }
    // The stored methods' by-name answers to a body that does not decode (SubmitScore's is a fresh
    // `scoreId` since the leaderboards were dropped, owner 2026-12-04: not compared, see
    // `fm5_scores_are_acknowledged_and_never_kept`).
    for (key, method) in [
        (SCORES, "GetBestScores"),
        (PROFILE, "UpdateAll"),
        (PROFILE, "UpdateAllTables"),
    ] {
        let junk = vec![0xff; 3];
        let ours = raw_with(&a, key, method, junk, "en-US", &next_id()).await;
        assert_eq!(ours.status, 200, "{key}.{method}");
        assert_eq!(ours.body, fxb("fm5.3"), "{key}.{method}");
        compared += 1;
    }
    assert_eq!(compared, 53);
}

#[tokio::test]
async fn the_copied_builders_encode_as_productions_shapes() {
    use fi_node::game::fm5;
    let _srv = both();
    let s = Schema::fm5();
    // The hopper names production's own session profile.
    assert_eq!(fm5::GSI_SET, "00000000-0000-0000-0000-00000000f503");
    assert_eq!(fm5::MAX_MEMBERS, 16);
    let player = fi_node::game::forza::Player {
        xuid: ME,
        gamertag: ME_TAG.into(),
        card: Default::default(),
    };
    fi_xtsw::encode_results(s, USER, "Logon2", &fm5::logon2(&player, Some(3))).unwrap();
    fi_xtsw::encode_results(
        s,
        SCORES,
        "SubmitScore",
        &fm5::submit_reply(uuid::Uuid::from_u128(5)),
    )
    .unwrap();
    // The no-best reset, by bytes, against production's fallback.
    let ours = fi_xtsw::ok_envelope(
        &fi_xtsw::encode_results(s, SCORES, "GetBestScores", &fm5::best_scores(None, None))
            .unwrap(),
    );
    assert_eq!(ours, fxb("fm5.4"));
}

fn logon_params(level: u32) -> Json {
    json!({"loginData": {"currentCareerLevel": level, "currentBadgeId": 3,
        "currentPlayerTitleId": 4, "titleVersion": 7, "clientProfile": {"transactionCount": 5}}})
}

#[tokio::test]
async fn logon2_answers_each_careers_card_and_checkpoint() {
    let srv = both();
    let a = seated(&srv.router, ME_TAG, "fm5").await;
    let b = seated(&srv.router, MATE_TAG, "fm5").await;
    assert_ne!(a.xuid, b.xuid);
    let r = call(&a, USER, "Logon2", &logon_params(12)).await.unwrap();
    let d = &r["responseData"];
    assert_eq!(d["isProfileValid"], true);
    assert_eq!(d[CHECKPOINT], 0, "no checkpoint: 0, never transactionCount");
    assert_eq!(d["userData"]["qwXuid"], a.xuid);
    assert_eq!(d["userData"]["wzGamerTag"], ME_TAG);
    assert_eq!(d["userData"]["currentCareerLevel"], 12);
    assert_eq!(d["userData"]["currentBadgeId"], 3);
    assert_eq!(d["permissions"].as_array().unwrap().len(), 256);
    let r = call(&b, USER, "Logon2", &logon_params(40)).await.unwrap();
    assert_eq!(r["responseData"]["userData"]["qwXuid"], b.xuid);
    assert_eq!(r["responseData"]["userData"]["wzGamerTag"], MATE_TAG);

    // A's UpdateAllTables stores A's rows and checkpoint; A's next Logon2 echoes it, B's does not.
    let tables = json!({"transactionId": 41, "garageCars": [{"id": 1, "carId": 1426}]});
    assert_eq!(
        call(&a, PROFILE, "UpdateAllTables", &tables).await.unwrap(),
        call(&a, PROFILE, "UpdateAll", &json!({})).await.unwrap()
    );
    let r = call(&a, USER, "Logon2", &logon_params(13)).await.unwrap();
    assert_eq!(r["responseData"][CHECKPOINT], 41);
    assert_eq!(r["responseData"]["userData"]["currentCareerLevel"], 13);
    let r = call(&b, USER, "Logon2", &logon_params(40)).await.unwrap();
    assert_eq!(r["responseData"][CHECKPOINT], 0, "B's own checkpoint");

    let conn = srv.db();
    let (level, title): (i64, Option<i64>) = conn
        .query_row(
            "SELECT career_level, title_version FROM game_logon WHERE xuid = ?1",
            [a.xuid as i64],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!((level, title), (13, Some(7)));
    let cars: String = conn
        .query_row(
            "SELECT data FROM game_profile_table WHERE name = 'garageCars' AND xuid = ?1",
            [a.xuid as i64],
            |r| r.get(0),
        )
        .unwrap();
    assert!(cars.contains("1426"), "{cars}");
    // Both careers are named for other players' answers.
    let names: i64 = conn
        .query_row(
            "SELECT count(*) FROM game_player WHERE xuid IN (?1, ?2)",
            [a.xuid as i64, b.xuid as i64],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(names, 2);
}

#[tokio::test]
async fn logon2_with_a_body_that_does_not_decode_is_400() {
    let srv = both();
    let a = seated(&srv.router, ME_TAG, "fm5").await;
    let r = raw_with(&a, USER, "Logon2", vec![0xff; 3], "en-US", &next_id()).await;
    assert_eq!(r.status, 400);
    assert_eq!(r.json()["code"], "REQUEST.INVALID");
}

fn score(score_type: i32, value: f32, clean: bool) -> Json {
    json!({"type": score_type, "data": {
        "scoreboardType": 3, "gameScoreboardId": -1, "score": value, "trackId": 222,
        "carId": 1426, "garageId": 1, "carDriveTypeId": 2, "carClassId": 1,
        "carPerformanceIndex": 0.5, "isClean": clean, "hadPenalty": !clean,
        "numberOfCarsPassed": 0, "versionedTuneId": 0}})
}

fn key() -> Json {
    json!({"scoreboardType": 3, "gameScoreboardId": -1, "trackId": 222, "carId": 1426,
        "carClassId": 1, "carDriveTypeId": 2})
}

/// GetBestScores of `c` for [`key`]: `((time, clean), (drift, clean))`.
async fn bests(c: &Client) -> ((f32, bool), (f32, bool)) {
    let b = call(c, SCORES, "GetBestScores", &key()).await.unwrap();
    let one = |v: &Json| {
        (
            v["score"].as_f64().unwrap() as f32,
            v["isClean"].as_bool().unwrap(),
        )
    };
    (one(&b["timeScore"]), one(&b["driftScore"]))
}

const NO_BEST: ((f32, bool), (f32, bool)) = ((f32::MAX, false), (0.0, false));

/// The leaderboards are dropped (owner, 2026-12-04): every SubmitScore is acknowledged with a
/// fresh `scoreId` and nothing asked for, nothing is kept, and GetBestScores always answers the
/// game's own reset, for every career.
#[tokio::test]
async fn fm5_scores_are_acknowledged_and_never_kept() {
    let srv = both();
    let a = seated(&srv.router, ME_TAG, "fm5").await;
    let b = seated(&srv.router, MATE_TAG, "fm5").await;
    let mut ids = std::collections::HashSet::new();
    for c in [&a, &b] {
        assert_eq!(bests(c).await, NO_BEST);
        for (t, v, clean) in [(0, 42.29, false), (0, 60.0, true), (1, 1_600.0, false)] {
            let r = call(c, SCORES, "SubmitScore", &score(t, v, clean))
                .await
                .unwrap();
            assert_eq!(r["uploadFiles"], false);
            let id = uuid::Uuid::parse_str(r["scoreId"].as_str().unwrap()).unwrap();
            assert!(ids.insert(id), "a fresh scoreId each time");
        }
        assert_eq!(bests(c).await, NO_BEST);
    }
    let n: i64 = srv
        .db()
        .query_row("SELECT count(*) FROM fm5_score", [], |r| r.get(0))
        .unwrap();
    assert_eq!(n, 0);
    // A body that does not decode: the same acknowledgement.
    let r = raw_with(
        &a,
        SCORES,
        "SubmitScore",
        vec![0xff; 3],
        "en-US",
        &next_id(),
    )
    .await;
    assert_eq!(r.status, 200);
    let Envelope::Ok { results } = parse_envelope(&r.body).unwrap() else {
        panic!("not an ok envelope")
    };
    let v = decode_results(Schema::fm5(), SCORES, "SubmitScore", results)
        .unwrap()
        .into_json();
    assert_eq!(v["uploadFiles"], false);
    assert!(uuid::Uuid::parse_str(v["scoreId"].as_str().unwrap()).is_ok());
    // The inbox is empty, its poll rare.
    let inbox = call(
        &a,
        "Xls.WebServices.Notifications",
        "RetrieveForUser",
        &json!({}),
    )
    .await
    .unwrap();
    assert_eq!(inbox["results"], json!([]));
    assert_eq!(inbox["nextRetrieveSeconds"], 300);
}

#[tokio::test]
async fn an_undecodable_stored_body_is_answered_by_name_and_stores_nothing() {
    let srv = both();
    let a = seated(&srv.router, ME_TAG, "fm5").await;
    let r = raw_with(
        &a,
        SCORES,
        "SubmitScore",
        vec![0xff; 4],
        "en-US",
        &next_id(),
    )
    .await;
    assert_eq!(r.status, 200);
    match parse_envelope(&r.body).unwrap() {
        Envelope::Ok { results } => {
            let v = decode_results(Schema::fm5(), SCORES, "SubmitScore", results)
                .unwrap()
                .into_json();
            assert_eq!(v["uploadFiles"], false);
        }
        Envelope::Error { code, .. } => panic!("Xls {code}"),
    }
    let r = raw_with(
        &a,
        SCORES,
        "GetBestScores",
        vec![0xff; 4],
        "en-US",
        &next_id(),
    )
    .await;
    assert_eq!(r.status, 200);
    let n: i64 = srv
        .db()
        .query_row("SELECT count(*) FROM fm5_score", [], |r| r.get(0))
        .unwrap();
    assert_eq!(n, 0);
}

#[tokio::test]
async fn each_game_keeps_to_its_own_table() {
    let srv = both();
    let m = seated(&srv.router, ME_TAG, "fm5").await;
    let h = seated(&srv.router, MATE_TAG, "fh2").await;
    // FH2's methods on an FM5 session.
    for (key, method) in [
        (USER, "Logon"),
        (SCORES, "GetRows"),
        ("Xls.WebServices.User", "GetUserData"),
        (
            "Forza.WebServices.ContentVersioning",
            "CreateVersionedLivery",
        ),
    ] {
        let a = raw_with(&m, key, method, Vec::new(), "en-US", &next_id()).await;
        assert_eq!(a.status, 404, "{key}.{method}");
        assert_eq!(a.json()["code"], "GAME.NOT_SERVED", "{key}.{method}");
    }
    // FM5's own Logon2 on an FH2 session.
    let a = raw_as(&h, "fh2", USER, "Logon2", Vec::new(), "en-US", &next_id()).await;
    assert_eq!(a.status, 404);
    assert_eq!(a.json()["code"], "GAME.NOT_SERVED");
    // A Scoreboard method of FH2's schema on an FH2 session: the dropped leaderboards' empty
    // success (owner, 2026-12-04), FM5's table never read.
    let a = raw_as(
        &h,
        "fh2",
        SCORES,
        "GetBestScores",
        Vec::new(),
        "en-US",
        &next_id(),
    )
    .await;
    assert_eq!(a.status, 200);
    assert!(matches!(parse_envelope(&a.body), Ok(Envelope::Ok { .. })));
    // An FM5 session's key sent as FH2.
    let a = raw_as(&m, "fh2", USER, "Logon2", Vec::new(), "en-US", &next_id()).await;
    assert!(a.status.is_client_error(), "{}", a.status);
    // No SmartMatch for FM5 (FH2's momatch is the lobby hub's, lobby-tests).
    let momatch = |c: &Client, game: &str| {
        Request::builder()
            .method("POST")
            .uri("/momatch.xboxlive.com/serviceconfigs/x/hoppers/y")
            .header("x-fi-session", &c.key)
            .header("x-fi-game", game)
            .header(
                "x-fh2-original-url",
                "https://momatch.xboxlive.com/serviceconfigs/x/hoppers/y",
            )
            .header("x-fh2-request-id", next_id())
            .body(Body::from("{}"))
            .unwrap()
    };
    let a = send(&srv.router, momatch(&m, "fm5")).await;
    assert_eq!(a.status, 404);
    assert_eq!(a.json()["code"], "GAME.NOT_SERVED");
    // The eds field list.
    let req = Request::builder()
        .method("GET")
        .uri("/eds.xboxlive.com/media/en-US/fields")
        .header("x-fi-session", &m.key)
        .header("x-fi-game", "fm5")
        .header(
            "x-fh2-original-url",
            "https://eds.xboxlive.com/media/en-US/fields",
        )
        .header("x-fh2-request-id", next_id())
        .body(Body::empty())
        .unwrap();
    let a = send(&srv.router, req).await;
    assert_eq!(a.status, 200);
    assert_eq!(a.json()["Fields"], "id.name.Availabilities");
}

#[tokio::test]
async fn fm5_is_served_only_with_its_game_data() {
    // FH2 only: the seat refuses an FM5 session.
    let srv = server(&["fh2"], &["fh2"]);
    assert!(!srv.node.game.serves("fm5"));
    seated(&srv.router, MATE_TAG, "fh2").await;
    let a = open_session(&srv.router, MATE_TAG, "fm5").await;
    assert_eq!(a.status, 409, "{:?}", a.json());
    assert_eq!(a.json()["error"]["code"], "GAME_NOT_SERVED");
    // A seat that would admit FM5 over a game plane without its data: the plane refuses.
    let srv = server(&["fh2", "fm5"], &["fh2"]);
    let m = seated(&srv.router, ME_TAG, "fm5").await;
    let body = encode_params(Schema::fm5(), USER, "Logon2", &logon_params(1)).unwrap();
    let a = raw_with(&m, USER, "Logon2", body, "en-US", &next_id()).await;
    assert_eq!(a.status, 404);
    assert_eq!(a.json()["code"], "GAME.NOT_SERVED");
    // FM5 alone is a server.
    let srv = server(&["fm5"], &["fm5"]);
    assert!(srv.node.game.serves("fm5") && !srv.node.game.serves("fh2"));
    let m = seated(&srv.router, ME_TAG, "fm5").await;
    let tables = json!({"transactionId": 61, "garageCars": [{"id": 1, "carId": 1426}]});
    call(&m, PROFILE, "UpdateAllTables", &tables).await.unwrap();
    let r = call(&m, USER, "Logon2", &logon_params(1)).await.unwrap();
    assert_eq!(r["responseData"][CHECKPOINT], 61);
    // No game: a plane that serves none (SERVER.md §4.2, M1b); an unknown game: refused at open.
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("game.sqlite");
    let none = GamePlane::open(&db, &BTreeMap::new()).unwrap();
    assert!(!none.serves("fh2") && !none.serves("fm5") && !none.serves("fh3"));
    drop(none);
    let unknown: BTreeMap<String, PathBuf> = [("fh4".to_owned(), data_dir())].into();
    assert!(GamePlane::open(&db, &unknown).is_err());
    // An FM5 folder without FM5's schema (a valid build of another table only): refused,
    // naming the file and not the folder.
    let empty = tempfile::tempdir().unwrap();
    let tree: Json =
        serde_json::from_slice(&std::fs::read(data_dir().join("manifest.json")).unwrap()).unwrap();
    let limits = "fh3/game-settings.json";
    std::fs::create_dir_all(empty.path().join("fh3")).unwrap();
    std::fs::copy(data_dir().join(limits), empty.path().join(limits)).unwrap();
    std::fs::write(
        empty.path().join("manifest.json"),
        json!({"format": "fi-gamedata/1", "files": {limits: tree["files"][limits]}}).to_string(),
    )
    .unwrap();
    let only: BTreeMap<String, PathBuf> = [("fm5".to_owned(), empty.path().to_path_buf())].into();
    let other = tempfile::tempdir().unwrap();
    let e = GamePlane::open(&other.path().join("game.sqlite"), &only)
        .err()
        .expect("an FM5 folder without its schema is refused");
    assert!(e.contains("fm5/xtsw-schema.json"), "{e}");
    assert!(!e.contains(&*empty.path().to_string_lossy()), "{e}");
}

#[tokio::test]
async fn a_self_delete_purges_the_fm5_careers_rows_only() {
    let srv = both();
    let a = seated(&srv.router, ME_TAG, "fm5").await;
    let b = seated(&srv.router, MATE_TAG, "fm5").await;
    for c in [&a, &b] {
        call(c, USER, "Logon2", &logon_params(5)).await.unwrap();
        call(c, PROFILE, "UpdateAll", &json!({})).await.unwrap();
        let tables = json!({"transactionId": 9, "garageCars": [{"id": 1, "carId": 1426}]});
        call(c, PROFILE, "UpdateAllTables", &tables).await.unwrap();
    }
    let rows = |x: u64| -> i64 {
        let conn = srv.db();
        ["game_profile_table", "game_logon", "game_player"]
            .iter()
            .map(|t| {
                conn.query_row(
                    &format!("SELECT count(*) FROM {t} WHERE xuid = ?1"),
                    [x as i64],
                    |r| r.get::<_, i64>(0),
                )
                .unwrap()
            })
            .sum()
    };
    assert_eq!((rows(a.xuid), rows(b.xuid)), (3, 3));
    let gone = seat(
        &srv.router,
        Method::DELETE,
        &format!("/seat/v1/profiles/{ME_TAG}"),
        None,
        json!({"pin": PIN}),
    )
    .await;
    assert_eq!(gone.status, 204, "{:?}", gone.json());
    assert_eq!((rows(a.xuid), rows(b.xuid)), (0, 3));
    let r = call(&b, USER, "Logon2", &logon_params(5)).await.unwrap();
    assert_eq!(r["responseData"][CHECKPOINT], 9);
}
