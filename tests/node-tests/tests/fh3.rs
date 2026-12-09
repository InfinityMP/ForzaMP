//! Forza Horizon 3 on the game plane (S-FH3-1): served only with its game data folder (built by
//! `gamedata build --game fh3` from a synthetic Mount: FH3's initializer order, no game byte),
//! seated through the seat API, over the Horizon dispatch with FH3's own allowlist (its boot
//! stubs since S-FH3-2), so no FH2 handler answers an FH3 session. Synthetic names only.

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
use serde_json::json;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

const HOST: &str = "gameservices.fh3.forzamotorsport.net";
const PATH: &str = "/Services.FH3Release/o.xtsw";

fn keys() -> Keys {
    use base64::Engine;
    let b64 = |b: &[u8]| base64::engine::general_purpose::STANDARD.encode(b);
    Keys {
        peppers: Peppers::single([7; 32]),
        ip_key: IpHashKey::new([9; 32]),
        grant: SigningKeys::parse("G", &format!("g1:{}", b64(&[0x42; 32]))).unwrap(),
    }
}

/// A synthetic FH3 game data folder under `root` (the builder's output from a synthetic Mount).
fn fh3_data(root: &Path) -> PathBuf {
    let mount = fi_gamedata_build_tests::fh3_install(&root.join("mount"));
    let out = root.join("gamedata-fh3");
    fi_gamedata_build::build(&fi_gamedata_build::Options {
        game: fi_gamedata_build::Game::Fh3,
        game_dir: mount,
        out: out.clone(),
        packs: None,
        pt_br: None,
    })
    .unwrap();
    out
}

struct Srv {
    _dir: tempfile::TempDir,
    node: Node,
    router: axum::Router,
}

/// A server whose seat admits `lobby_games` and whose game plane has the folders of
/// `plane_games` (FH2's: the tree's game data; FH3's: a synthetic build).
fn server(lobby_games: &[&str], plane_games: &[&str]) -> Srv {
    let dir = tempfile::tempdir().unwrap();
    let clock = Arc::new(FakeClock::new(now_ms()));
    let settings = Settings {
        games: lobby_games.iter().map(|g| (*g).to_owned()).collect(),
        ..Settings::default()
    };
    let lobby = fi_lobby::App::new(Registry::open_in_memory().unwrap(), keys(), settings, clock);
    let fh3 = fh3_data(dir.path());
    let gamedata: BTreeMap<String, PathBuf> = plane_games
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
    Srv {
        _dir: dir,
        node,
        router,
    }
}

/// `POST /seat/v1/sessions` of `name` for `game` (the name registered and consented first).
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

/// The session key of a seated `name` for `game`.
async fn seated(router: &axum::Router, name: &str, game: &str) -> String {
    registered(router, name).await;
    let a = open_session(router, name, game).await;
    assert_eq!(a.status, StatusCode::CREATED, "{:?}", a.json());
    a.json()["sessionKey"].as_str().unwrap().to_owned()
}

/// A Forza RPC of the FH3 session `key` (an empty body: only the routing is under test).
async fn fh3_rpc(router: &axum::Router, key: &str, class: &str, method: &str) -> Answer {
    let req = Request::builder()
        .method("POST")
        .uri(format!("/{HOST}{PATH}"))
        .header("x-fi-session", key)
        .header("x-fi-game", "fh3")
        .header("x-fh2-original-url", format!("https://{HOST}{PATH}"))
        .header("x-fh2-request-id", next_id())
        .header("x-classname", class_header(class))
        .header("x-method", method)
        .header("content-type", "bin/xtsw")
        .body(Body::empty())
        .unwrap();
    send(router, req).await
}

/// A JSON host request of the FH3 session `key`.
async fn fh3_get(router: &axum::Router, key: &str, host: &str, path: &str) -> Answer {
    let req = Request::builder()
        .method("GET")
        .uri(format!("/{host}{path}"))
        .header("x-fi-session", key)
        .header("x-fi-game", "fh3")
        .header("x-fh2-original-url", format!("https://{host}{path}"))
        .header("x-fh2-request-id", next_id())
        .body(Body::empty())
        .unwrap();
    send(router, req).await
}

#[tokio::test]
async fn fh3_is_served_only_with_its_game_data() {
    // FH2 only: the seat refuses an FH3 session.
    let srv = server(&["fh2"], &["fh2"]);
    assert!(!srv.node.game.serves("fh3"));
    registered(&srv.router, ME_TAG).await;
    let a = open_session(&srv.router, ME_TAG, "fh3").await;
    assert_eq!(a.status, 409, "{:?}", a.json());
    assert_eq!(a.json()["error"]["code"], "GAME_NOT_SERVED");
    // A seat that admits FH3 over a game plane without its data: the plane refuses.
    let srv = server(&["fh2", "fh3"], &["fh2"]);
    let key = seated(&srv.router, ME_TAG, "fh3").await;
    let a = fh3_get(&srv.router, &key, "achievements.xboxlive.com", "/users/me").await;
    assert_eq!(a.status, 404);
    assert_eq!(a.json()["code"], "GAME.NOT_SERVED");
    // FH2 and FH3 served: an FH3 session is seated and its Xbox Live stubs answer.
    let srv = server(&["fh2", "fh3"], &["fh2", "fh3"]);
    assert!(srv.node.game.serves("fh3") && srv.node.game.serves("fh2"));
    let key = seated(&srv.router, ME_TAG, "fh3").await;
    let a = fh3_get(&srv.router, &key, "achievements.xboxlive.com", "/users/me").await;
    assert_eq!(a.status, 200, "{}", String::from_utf8_lossy(&a.body));
    // FH3 alone is a server.
    let srv = server(&["fh3"], &["fh3"]);
    assert!(srv.node.game.serves("fh3") && !srv.node.game.serves("fh2"));
    seated(&srv.router, ME_TAG, "fh3").await;
    // An FH3 folder without FH3's schema (FH2's tree): refused, naming the file, not the folder.
    let dir = tempfile::tempdir().unwrap();
    let only: BTreeMap<String, PathBuf> = [("fh3".to_owned(), data_dir())].into();
    let e = GamePlane::open(&dir.path().join("game.sqlite"), &only)
        .err()
        .expect("a folder without FH3's schema is refused");
    assert!(e.contains("fh3/xtsw-schema.json"), "{e}");
    assert!(!e.contains(&*data_dir().to_string_lossy()), "{e}");
    // An unknown game: refused at open.
    let other: BTreeMap<String, PathBuf> = [("fh4".to_owned(), data_dir())].into();
    assert!(GamePlane::open(&dir.path().join("game.sqlite"), &other).is_err());
}

#[tokio::test]
async fn no_fh2_handler_answers_an_fh3_session() {
    let srv = server(&["fh2", "fh3"], &["fh2", "fh3"]);
    let key = seated(&srv.router, ME_TAG, "fh3").await;
    // FH2's methods the synthetic FH3 schema does not list (Logon and GetUserData are in FH3's
    // allowlist since S-FH3-3, fh3_logon.rs, but a method is answered only when the game's own
    // schema has it), and the one method it lists, which FH3's allowlist does not: every one of
    // these is 404 before its body is read.
    for (class, method) in [
        ("Forza.WebServices.User", "Logon"),
        ("Forza.WebServices.Scoreboard", "GetRows"),
        ("Xls.WebServices.User", "GetUserData"),
        ("Forza.WebServices.User", "GetThing"),
        ("Forza.WebServices.User", "Logon2"),
    ] {
        let a = fh3_rpc(&srv.router, &key, class, method).await;
        assert_eq!(a.status, 404, "{class}.{method}");
        assert_eq!(a.json()["code"], "GAME.NOT_SERVED", "{class}.{method}");
        assert_eq!(a.json()["details"]["method"], method, "{class}.{method}");
    }
    // An unknown host: 404 as for FH2 (FH3's own stubbed hosts are fh3_boot.rs').
    let a = fh3_get(
        &srv.router,
        &key,
        "temperament.services.forzamotorsport.net",
        "/x",
    )
    .await;
    assert_eq!(a.status, 404);
    // The FH3 session's key is not an FH2 session's.
    let req = Request::builder()
        .method("POST")
        .uri(format!("/{RPC_HOST}/Services.FH2Release/o.xtsw"))
        .header("x-fi-session", &key)
        .header("x-fi-game", "fh2")
        .header(
            "x-fh2-original-url",
            format!("https://{RPC_HOST}/Services.FH2Release/o.xtsw"),
        )
        .header("x-fh2-request-id", next_id())
        .header("x-classname", class_header("Forza.WebServices.User"))
        .header("x-method", "Logon")
        .body(Body::empty())
        .unwrap();
    assert!(send(&srv.router, req).await.status.is_client_error());
}

#[test]
fn games_refused_says_no_folder_for_fh3_without_one() {
    let served: BTreeMap<String, PathBuf> = [("fh2".to_owned(), data_dir())].into();
    let none = BTreeMap::new();
    let refused = fi_node::host::refused_games(&served, &none, &BTreeMap::new(), None);
    let pairs: Vec<(String, String)> = refused.into_iter().map(|g| (g.game, g.reason)).collect();
    assert_eq!(
        pairs,
        [
            ("fm5".to_owned(), "no_folder".to_owned()),
            ("fh3".to_owned(), "no_folder".to_owned())
        ]
    );
    // Given but failing its build: build_failed.
    let given: BTreeMap<String, PathBuf> = [("fh3".to_owned(), PathBuf::from("x"))].into();
    let refused = fi_node::host::refused_games(&served, &given, &BTreeMap::new(), None);
    assert!(
        refused
            .iter()
            .any(|g| g.game == "fh3" && g.reason == "build_failed")
    );
}

#[test]
fn game_dir_fh3_builds_and_serves_fh3() {
    let tmp = tempfile::tempdir().unwrap();
    let mount = fi_gamedata_build_tests::fh3_install(&tmp.path().join("mount"));
    let folder = fi_node::data::Folder {
        dir: tmp.path().join("data"),
    };
    std::fs::create_dir_all(&folder.dir).unwrap();
    let given: BTreeMap<String, PathBuf> = [("fh3".to_owned(), mount.clone())].into();
    let mut lines = Vec::new();
    let (games, keep, failed) =
        fi_node::gamedata::resolve(&folder, &given, &BTreeMap::new(), None, &mut lines);
    assert_eq!(failed, 0, "{lines:?}");
    assert!(games.contains_key("fh3"), "{games:?}");
    assert_eq!(
        keep.get("fh3").map(String::as_str),
        Some(&*mount.to_string_lossy())
    );
    assert!(
        folder
            .gamedata("fh3")
            .join("fh3/xtsw-schema.json")
            .is_file()
    );
    // FH2's install for fh3: refused for that game only.
    let fh2 = fi_gamedata_build_tests::install(&tmp.path().join("fh2"), 10, false);
    let given: BTreeMap<String, PathBuf> = [("fh3".to_owned(), fh2)].into();
    let other = fi_node::data::Folder {
        dir: tmp.path().join("data2"),
    };
    std::fs::create_dir_all(&other.dir).unwrap();
    let mut lines = Vec::new();
    let (games, _, failed) =
        fi_node::gamedata::resolve(&other, &given, &BTreeMap::new(), None, &mut lines);
    assert_eq!(failed, 1);
    assert!(!games.contains_key("fh3"));
    assert!(
        lines.iter().any(|l| l.contains("fh3 is not served")),
        "{lines:?}"
    );
}
