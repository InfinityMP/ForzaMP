//! The management API `/admin/v1` (ADMIN_API.md, CR-S160, CR-S164; OD-254 M2 S2), in process: a
//! real data folder (keys, `admin-token`, `server.toml`) under a temporary directory, the router
//! `forzamp-server` serves (`fi_node::serve_router`), a fake clock for the limits, and synthetic
//! players registered and seated through the seat API. Every route, the auth failures, the
//! per-source and global lockouts, the right-token rate, reset-pin shown once, kick ending the
//! game session, settings written back, the privacy text served at once, and stop draining.

mod common;

use axum::Router;
use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{Method, Request, StatusCode};
use common::{Answer, Client, MATE_TAG, ME_TAG, PIN, data_dir, now_ms, player_on, rpc_raw};
use fi_lobby::clock::FakeClock;
use fi_lobby::config::{Keys, Settings};
use fi_node::Node;
use fi_node::admin_api::{Admin, StartInfo, Stored};
use fi_node::data::{self, Folder};
use fi_node::game::GamePlane;
use fi_node::settings::ServerToml;
use fi_registry::Registry;
use fi_registry::secrets::{IpHashKey, Peppers};
use http_body_util::BodyExt;
use serde_json::{Value as Json, json};
use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use tower::ServiceExt;

const LAN: &str = "192.168.1.20:40000";
const USER: &str = "Forza.WebServices.User";

struct Srv {
    _dir: tempfile::TempDir,
    folder: Folder,
    clock: Arc<FakeClock>,
    node: Node,
    admin: Arc<Admin>,
    router: Router,
    token: String,
}

fn keys(folder: &Folder) -> Keys {
    let grant = std::fs::read_to_string(folder.key("grant-signing.key")).unwrap();
    Keys {
        peppers: Peppers::from_file(&folder.key("pin-pepper.key")).unwrap(),
        ip_key: IpHashKey::from_file(&folder.key("ip-hash.key")).unwrap(),
        grant: fi_auth::keys::SigningKeys::parse("keys/grant-signing.key", grant.trim()).unwrap(),
    }
}

async fn srv() -> Srv {
    let dir = tempfile::tempdir().unwrap();
    let folder = data::open(Some(dir.path())).unwrap();
    let made = data::ensure_keys(&folder).unwrap();
    let token = made.token.expect("a first start makes the token");
    data::write_private(&folder.server_toml(), &ServerToml::default().render()).unwrap();
    let clock = Arc::new(FakeClock::new(now_ms()));
    let lobby = fi_lobby::App::new(
        Registry::open(&folder.registry()).unwrap(),
        keys(&folder),
        Settings::default(),
        clock.clone(),
    );
    let gamedata: BTreeMap<String, PathBuf> = [("fh2".to_owned(), data_dir())].into();
    let game = GamePlane::open(&folder.game(), &gamedata).unwrap();
    let node = Node {
        lobby,
        game: Arc::new(game),
    };
    let admin = Admin::new(
        node.clone(),
        folder.clone(),
        StartInfo {
            started_at: 1_795_430_400,
            http: 8140,
            udp: 8140,
            games_refused: vec![fi_protocol::admin::GameRefused {
                game: "fm5".into(),
                reason: "not_served_by_build".into(),
            }],
        },
        Stored {
            lan_discovery: true,
        },
    );
    let router = fi_node::serve_router(node.clone(), admin.clone());
    Srv {
        _dir: dir,
        folder,
        clock,
        node,
        admin,
        router,
        token,
    }
}

async fn send_from(router: &Router, peer: &str, mut req: Request<Body>) -> Answer {
    let addr: SocketAddr = peer.parse().unwrap();
    req.extensions_mut().insert(ConnectInfo(addr));
    let r = router.clone().oneshot(req).await.unwrap();
    let status = r.status();
    let headers = r.headers().clone();
    let body = r.into_body().collect().await.unwrap().to_bytes().to_vec();
    Answer {
        status,
        headers,
        body,
    }
}

fn req(method: Method, path: &str, token: Option<&str>, body: Option<&Json>) -> Request<Body> {
    let mut b = Request::builder().method(method).uri(path);
    if let Some(t) = token {
        b = b.header("authorization", format!("Bearer {t}"));
    }
    match body {
        Some(j) => b
            .header("content-type", "application/json")
            .body(Body::from(j.to_string()))
            .unwrap(),
        None => b.body(Body::empty()).unwrap(),
    }
}

impl Srv {
    async fn call(&self, method: Method, path: &str, body: Option<Json>) -> Answer {
        self.call_from(LAN, method, path, Some(&self.token.clone()), body)
            .await
    }

    async fn call_from(
        &self,
        peer: &str,
        method: Method,
        path: &str,
        token: Option<&str>,
        body: Option<Json>,
    ) -> Answer {
        send_from(&self.router, peer, req(method, path, token, body.as_ref())).await
    }

    async fn get(&self, path: &str) -> Json {
        let a = self.call(Method::GET, path, None).await;
        assert_eq!(a.status, StatusCode::OK, "{path}: {:?}", a.json());
        a.json()
    }

    async fn seat(&self, method: Method, path: &str, token: Option<&str>, body: Json) -> Answer {
        let mut b = Request::builder()
            .method(method)
            .uri(path)
            .header("content-type", "application/json")
            .header("x-fi-game", "fh2");
        if let Some(t) = token {
            b = b.header("authorization", format!("Bearer {t}"));
        }
        send_from(
            &self.router,
            LAN,
            b.body(Body::from(body.to_string())).unwrap(),
        )
        .await
    }

    async fn presence(&self, name: &str, pin: &str) -> Answer {
        self.seat(
            Method::POST,
            "/seat/v1/presence",
            None,
            json!({"name": name, "pin": pin}),
        )
        .await
    }
}

fn code(a: &Answer) -> String {
    a.json()["error"]["code"].as_str().unwrap_or("").to_owned()
}

fn no_store(a: &Answer) -> bool {
    a.headers.get("cache-control").and_then(|v| v.to_str().ok()) == Some("no-store")
}

async fn game_status(c: &Client) -> u16 {
    rpc_raw(c, USER, "GetPermissionsTable", &json!({}))
        .await
        .status
        .as_u16()
}

#[tokio::test]
async fn every_read_route_answers_with_the_token_and_no_store() {
    let s = srv().await;
    let _a = player_on(&s.router, ME_TAG).await;
    for path in [
        "/admin/v1/status",
        "/admin/v1/version",
        "/admin/v1/players",
        "/admin/v1/bans",
        "/admin/v1/reports",
        "/admin/v1/settings",
        "/admin/v1/privacy",
    ] {
        let a = s.call(Method::GET, path, None).await;
        assert_eq!(a.status, StatusCode::OK, "{path}");
        assert!(no_store(&a), "{path}: no-store");
        assert!(a.headers.get("access-control-allow-origin").is_none());
        let text = String::from_utf8_lossy(&a.body).to_string();
        let dir = s.folder.dir.to_string_lossy().to_string();
        assert!(!text.contains(&dir), "{path} named the data folder");
        assert!(!text.contains(&s.token), "{path} carried the token");
        assert!(!text.contains("192.168."), "{path} carried an address");
        assert!(!text.contains("$argon2"), "{path} carried a PIN hash");
    }
    let st = s.get("/admin/v1/status").await;
    assert_eq!(st["version"], fi_node::VERSION);
    assert_eq!(st["protocol"], fi_protocol::seat::PROTOCOL);
    assert_eq!(st["bootId"], s.node.lobby.epoch());
    assert_eq!(st["startedAt"], 1_795_430_400);
    assert_eq!(st["name"], "ForzaMP");
    assert_eq!(st["games"], json!(["fh2"]));
    assert_eq!(
        st["gamesRefused"],
        json!([{"game": "fm5", "reason": "not_served_by_build"}])
    );
    assert_eq!(st["ports"], json!({"http": 8140, "udp": 8140, "lan": null}));
    assert_eq!(
        (&st["capacity"], &st["seated"], &st["queued"]),
        (&json!(16), &json!(1), &json!(0))
    );
    // M1b: no directory listing, no outside probe; UPnP off without a running network.
    assert!(st.get("listing").is_none() && st.get("reachable").is_none());
    assert_eq!(st["upnp"]["mapped"], json!({"tcp": false, "udp": false}));
    assert_eq!(st["upnp"]["enabled"], false);
    assert_eq!(st["upnp"]["gateway"], Json::Null);
    assert_eq!(st["upnp"]["cgnat"], false);
    assert_eq!(st["upnp"]["mappings"][0]["state"], "off");
    assert_eq!(st["upnp"]["mappings"][1]["protocol"], "udp");
    assert_eq!(st["lastBackupAt"], Json::Null);
    assert_eq!(st["data"]["registrySchema"], fi_registry::SCHEMA_VERSION);
    assert!(st["data"]["registryBytes"].as_u64().unwrap() > 0);
    assert_eq!(st["data"]["gameSoftLimitBytes"], 4_u64 << 30);
    let v = s.get("/admin/v1/version").await;
    assert_eq!(v["version"], fi_node::VERSION);
    assert!(v["commit"].is_string() && v["target"].is_string());
    // The seat status is the same server.
    let a = s
        .seat(Method::GET, "/seat/v1/status", None, json!({}))
        .await;
    assert_eq!(a.json()["bootId"], st["bootId"]);
}

#[tokio::test]
async fn the_token_is_required_from_every_source_and_never_hinted() {
    let s = srv().await;
    let wrong = "A".repeat(43);
    for (peer, auth) in [
        (LAN, None),
        (LAN, Some(format!("Bearer {wrong}"))),
        (LAN, Some(format!("Basic {}", s.token))),
        (LAN, Some(format!("Bearer {}x", s.token))),
        (LAN, Some("Bearer ".into())),
        // Loopback is not trusted (a tunnel delivers from 127.0.0.1).
        ("127.0.0.1:50000", None),
        ("[::1]:50000", None),
    ] {
        let mut b = Request::builder().uri("/admin/v1/status");
        if let Some(a) = &auth {
            b = b.header("authorization", a);
        }
        let a = send_from(&s.router, peer, b.body(Body::empty()).unwrap()).await;
        assert_eq!(a.status, StatusCode::UNAUTHORIZED, "{peer} {auth:?}");
        assert_eq!(code(&a), "ADMIN_TOKEN");
        assert_eq!(
            a.json()["error"]["message"],
            "the management token is missing or wrong"
        );
        assert!(no_store(&a));
    }
    // A browser page never gets in, even with the token.
    let mut r = req(Method::GET, "/admin/v1/status", Some(&s.token), None);
    r.headers_mut()
        .insert("origin", "https://example.test".parse().unwrap());
    let a = send_from(&s.router, LAN, r).await;
    assert_eq!(
        (a.status, code(&a).as_str()),
        (StatusCode::FORBIDDEN, "ADMIN_ORIGIN")
    );
    // Playing never reads the token.
    let a = s
        .seat(Method::GET, "/seat/v1/status", None, json!({}))
        .await;
    assert_eq!(a.status, StatusCode::OK);
}

#[tokio::test]
async fn ten_wrong_tokens_from_a_source_block_that_source_for_ten_minutes() {
    let s = srv().await;
    let peer = "203.0.113.5:4000";
    for _ in 0..10 {
        let a = s
            .call_from(peer, Method::GET, "/admin/v1/status", Some("nope"), None)
            .await;
        assert_eq!(a.status, StatusCode::UNAUTHORIZED);
    }
    let token = s.token.clone();
    for t in ["nope", token.as_str()] {
        let a = s
            .call_from(peer, Method::GET, "/admin/v1/status", Some(t), None)
            .await;
        assert_eq!(
            (a.status, code(&a).as_str()),
            (StatusCode::TOO_MANY_REQUESTS, "RATE_LIMITED")
        );
        let wait: u64 = a.headers["retry-after"].to_str().unwrap().parse().unwrap();
        assert!((1..=600).contains(&wait), "{wait}");
    }
    // Another source with the token is not affected.
    let a = s
        .call_from(
            "203.0.113.6:4000",
            Method::GET,
            "/admin/v1/status",
            Some(&token),
            None,
        )
        .await;
    assert_eq!(a.status, StatusCode::OK);
    s.clock.advance_secs(601);
    let a = s
        .call_from(peer, Method::GET, "/admin/v1/status", Some(&token), None)
        .await;
    assert_eq!(a.status, StatusCode::OK);
}

#[tokio::test]
async fn a_hundred_wrong_tokens_lock_the_api_for_everyone_for_fifteen_minutes() {
    let s = srv().await;
    for n in 0..100 {
        let peer = format!("198.51.100.{}:4000", n / 10 + 1);
        let a = s
            .call_from(&peer, Method::GET, "/admin/v1/status", Some("nope"), None)
            .await;
        assert_eq!(a.status, StatusCode::UNAUTHORIZED, "try {n}");
    }
    let token = s.token.clone();
    let a = s
        .call_from(
            "198.51.100.200:4000",
            Method::GET,
            "/admin/v1/players",
            Some(&token),
            None,
        )
        .await;
    assert_eq!(
        (a.status, code(&a).as_str()),
        (StatusCode::SERVICE_UNAVAILABLE, "ADMIN_LOCKED")
    );
    let wait: u64 = a.headers["retry-after"].to_str().unwrap().parse().unwrap();
    assert!((899..=900).contains(&wait), "{wait}");
    // Playing goes on.
    let a = s
        .seat(Method::GET, "/seat/v1/status", None, json!({}))
        .await;
    assert_eq!(a.status, StatusCode::OK);
    s.clock.advance_secs(901);
    let a = s
        .call_from(
            "198.51.100.200:4000",
            Method::GET,
            "/admin/v1/players",
            Some(&token),
            None,
        )
        .await;
    assert_eq!(a.status, StatusCode::OK);
}

#[tokio::test]
async fn the_right_token_gets_120_requests_a_minute() {
    let s = srv().await;
    for n in 0..120 {
        let a = s.call(Method::GET, "/admin/v1/version", None).await;
        assert_eq!(a.status, StatusCode::OK, "request {n}");
    }
    let a = s.call(Method::GET, "/admin/v1/version", None).await;
    assert_eq!(
        (a.status, code(&a).as_str()),
        (StatusCode::TOO_MANY_REQUESTS, "RATE_LIMITED")
    );
    assert!(a.headers.contains_key("retry-after"));
    s.clock.advance_secs(61);
    let a = s.call(Method::GET, "/admin/v1/version", None).await;
    assert_eq!(a.status, StatusCode::OK);
}

#[tokio::test]
async fn a_rotated_token_file_takes_effect_at_the_next_request() {
    let s = srv().await;
    let old = s.token.clone();
    let new = "B".repeat(43);
    std::fs::write(s.folder.admin_token(), format!("{new}\n")).unwrap();
    // Same size: the modification time tells the change.
    let f = std::fs::File::options()
        .write(true)
        .open(s.folder.admin_token())
        .unwrap();
    f.set_modified(std::time::SystemTime::now() + std::time::Duration::from_secs(5))
        .unwrap();
    drop(f);
    let a = s
        .call_from(LAN, Method::GET, "/admin/v1/version", Some(&old), None)
        .await;
    assert_eq!(a.status, StatusCode::UNAUTHORIZED);
    let a = s
        .call_from(LAN, Method::GET, "/admin/v1/version", Some(&new), None)
        .await;
    assert_eq!(a.status, StatusCode::OK);
    // A malformed file: every token is wrong.
    std::fs::write(s.folder.admin_token(), "short\n").unwrap();
    let a = s
        .call_from(LAN, Method::GET, "/admin/v1/version", Some(&new), None)
        .await;
    assert_eq!(a.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn players_lists_playing_queued_and_online_names() {
    let s = srv().await;
    s.node.lobby.set_capacity(2);
    let _a = player_on(&s.router, ME_TAG).await;
    let _b = player_on(&s.router, MATE_TAG).await;
    // A third seated session finds no seat: queued.
    let _c = player_on(&s.router, "Third").await;
    // A presence only.
    let a = s
        .seat(
            Method::POST,
            "/seat/v1/profiles",
            None,
            json!({"name": "Watcher", "pin": PIN}),
        )
        .await;
    assert_eq!(a.status, StatusCode::CREATED);
    assert_eq!(s.presence("Watcher", PIN).await.status, StatusCode::OK);
    let p = s.get("/admin/v1/players").await;
    let rows: Vec<(String, String, Option<String>)> = p["players"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| {
            (
                r["gamertag"].as_str().unwrap().to_owned(),
                r["state"].as_str().unwrap().to_owned(),
                r["game"].as_str().map(str::to_owned),
            )
        })
        .collect();
    let fh2 = Some("fh2".to_owned());
    assert_eq!(
        rows,
        vec![
            ("Mate".into(), "playing".into(), fh2.clone()),
            ("Tester".into(), "playing".into(), fh2.clone()),
            ("Third".into(), "queued".into(), fh2),
            ("Watcher".into(), "online".into(), None),
        ]
    );
    for r in p["players"].as_array().unwrap() {
        assert!(r["since"].as_u64().unwrap() > 1_700_000_000);
        assert!(r.get("lobbyId").is_none());
    }
}

#[tokio::test]
async fn kick_ends_the_game_session_and_the_player_may_come_back() {
    let s = srv().await;
    let mut a = player_on(&s.router, ME_TAG).await;
    assert_eq!(game_status(&a).await, 200);
    let k = s
        .call(Method::POST, "/admin/v1/players/TESTER/kick", None)
        .await;
    assert_eq!(k.status, StatusCode::NO_CONTENT);
    assert!(no_store(&k));
    // The key stops working at once.
    assert_eq!(game_status(&a).await, 401);
    let st = s.get("/admin/v1/status").await;
    assert_eq!(st["seated"], 0);
    // Presences stay: the name is online, not playing.
    let p = s.get("/admin/v1/players").await;
    assert_eq!(p["players"][0]["state"], "online");
    // Nothing left to end: still 204. An unknown name: 404.
    let k = s
        .call(Method::POST, "/admin/v1/players/Tester/kick", None)
        .await;
    assert_eq!(k.status, StatusCode::NO_CONTENT);
    let k = s
        .call(Method::POST, "/admin/v1/players/Nobody/kick", None)
        .await;
    assert_eq!(
        (k.status, code(&k).as_str()),
        (StatusCode::NOT_FOUND, "PROFILE_NOT_FOUND")
    );
    // A new session at once.
    let again = s
        .seat(
            Method::POST,
            "/seat/v1/sessions",
            None,
            json!({"name": ME_TAG, "pin": PIN}),
        )
        .await;
    assert_eq!(again.status, StatusCode::CREATED);
    a.key = again.json()["sessionKey"].as_str().unwrap().to_owned();
    assert_eq!(game_status(&a).await, 200);
}

#[tokio::test]
async fn reset_pin_answers_the_new_pin_once_and_ends_the_session() {
    let s = srv().await;
    let a = player_on(&s.router, ME_TAG).await;
    let r = s
        .call(Method::POST, "/admin/v1/players/tester/reset-pin", None)
        .await;
    assert_eq!(r.status, StatusCode::OK);
    assert!(no_store(&r));
    let body = r.json();
    assert_eq!(body["gamertag"], ME_TAG);
    let pin = body["pin"].as_str().unwrap().to_owned();
    assert_eq!(pin.len(), 6);
    assert!(pin.bytes().all(|b| b.is_ascii_digit()));
    assert_eq!(body.as_object().unwrap().len(), 2);
    // The old PIN is gone, the new one signs in; the game session ended.
    assert_eq!(game_status(&a).await, 401);
    if pin != PIN {
        let old = s.presence(ME_TAG, PIN).await;
        assert_eq!(code(&old), "PIN_WRONG");
    }
    assert_eq!(s.presence(ME_TAG, &pin).await.status, StatusCode::OK);
    // No other answer ever shows it again.
    for path in [
        "/admin/v1/status",
        "/admin/v1/players",
        "/admin/v1/bans",
        "/admin/v1/reports?state=all",
        "/admin/v1/settings",
    ] {
        let a = s.call(Method::GET, path, None).await;
        assert!(!String::from_utf8_lossy(&a.body).contains(&pin), "{path}");
    }
    // A second reset mints another.
    let r2 = s
        .call(Method::POST, "/admin/v1/players/Tester/reset-pin", None)
        .await;
    assert_eq!(r2.status, StatusCode::OK);
    let r = s
        .call(Method::POST, "/admin/v1/players/Nobody/reset-pin", None)
        .await;
    assert_eq!(
        (r.status, code(&r).as_str()),
        (StatusCode::NOT_FOUND, "PROFILE_NOT_FOUND")
    );
}

#[tokio::test]
async fn a_player_of_an_identity_provider_has_no_pin_to_reset() {
    let s = srv().await;
    s.node
        .lobby
        .registry()
        .account_sign_in("https://id.example.net", "u1", ME_TAG, "ip-a", now_ms())
        .unwrap();
    let path = format!("/admin/v1/players/{ME_TAG}/reset-pin");
    let r = s.call(Method::POST, &path, None).await;
    assert_eq!(
        (r.status, code(&r).as_str()),
        (StatusCode::BAD_REQUEST, "REQUEST_INVALID")
    );
}

#[tokio::test]
async fn bans_list_put_and_delete() {
    let s = srv().await;
    let a = player_on(&s.router, ME_TAG).await;
    assert_eq!(s.get("/admin/v1/bans").await, json!({"bans": []}));
    let b = s
        .call(
            Method::PUT,
            "/admin/v1/bans/tester",
            Some(json!({"withIpHash": false})),
        )
        .await;
    assert_eq!(b.status, StatusCode::NO_CONTENT);
    let list = s.get("/admin/v1/bans").await;
    assert_eq!(list["bans"][0]["gamertag"], ME_TAG);
    assert_eq!(list["bans"][0]["withIpHash"], false);
    let since = list["bans"][0]["since"].as_u64().unwrap();
    assert!(since > 1_700_000_000);
    // Banned: no sign-in, no game.
    assert_eq!(code(&s.presence(ME_TAG, PIN).await), "BANNED");
    assert_eq!(game_status(&a).await, 401);
    // PUT on a banned name updates withIpHash and keeps since.
    s.clock.advance_secs(30);
    let b = s
        .call(
            Method::PUT,
            "/admin/v1/bans/Tester",
            Some(json!({"withIpHash": true})),
        )
        .await;
    assert_eq!(b.status, StatusCode::NO_CONTENT);
    let list = s.get("/admin/v1/bans").await;
    assert_eq!(list["bans"][0]["withIpHash"], true);
    assert_eq!(list["bans"][0]["since"].as_u64().unwrap(), since);
    let b = s
        .call(
            Method::PUT,
            "/admin/v1/bans/Tester",
            Some(json!({"withIpHash": false})),
        )
        .await;
    assert_eq!(b.status, StatusCode::NO_CONTENT);
    assert_eq!(
        s.get("/admin/v1/bans").await["bans"][0]["withIpHash"],
        false
    );
    // Shape and unknown names.
    let b = s
        .call(Method::PUT, "/admin/v1/bans/Tester", Some(json!({"x": 1})))
        .await;
    assert_eq!(
        (b.status, code(&b).as_str()),
        (StatusCode::UNPROCESSABLE_ENTITY, "REQUEST_INVALID")
    );
    let b = s
        .call(
            Method::PUT,
            "/admin/v1/bans/Nobody",
            Some(json!({"withIpHash": false})),
        )
        .await;
    assert_eq!(code(&b), "PROFILE_NOT_FOUND");
    // Unban, then DELETE on a name that is not banned is 204 too.
    for _ in 0..2 {
        let d = s.call(Method::DELETE, "/admin/v1/bans/TESTER", None).await;
        assert_eq!(d.status, StatusCode::NO_CONTENT);
    }
    assert_eq!(s.get("/admin/v1/bans").await, json!({"bans": []}));
    assert_eq!(s.presence(ME_TAG, PIN).await.status, StatusCode::OK);
    let d = s.call(Method::DELETE, "/admin/v1/bans/Nobody", None).await;
    assert_eq!(code(&d), "PROFILE_NOT_FOUND");
}

#[tokio::test]
async fn reports_are_listed_closed_with_a_fixed_outcome_and_deleted() {
    let s = srv().await;
    let _a = player_on(&s.router, ME_TAG).await;
    let _b = player_on(&s.router, MATE_TAG).await;
    let token = s.presence(ME_TAG, PIN).await.json()["token"]
        .as_str()
        .unwrap()
        .to_owned();
    let f = s
        .seat(
            Method::POST,
            "/seat/v1/reports",
            Some(&token),
            json!({"name": MATE_TAG, "reason": "other", "details": "rammed"}),
        )
        .await;
    assert_eq!(f.status, StatusCode::CREATED, "{:?}", f.json());
    let id = f.json()["report"]["id"].as_i64().unwrap();
    let open = s.get("/admin/v1/reports").await;
    assert_eq!(open["reports"].as_array().unwrap().len(), 1);
    assert_eq!(open["reports"][0]["reported"], MATE_TAG);
    assert_eq!(open["reports"][0]["status"], "open");
    let bad = s
        .call(
            Method::POST,
            &format!("/admin/v1/reports/{id}/close"),
            Some(json!({"outcome": "warned"})),
        )
        .await;
    assert_eq!(bad.status, StatusCode::BAD_REQUEST);
    assert_eq!(bad.json()["error"]["field"], "outcome");
    let c = s
        .call(
            Method::POST,
            &format!("/admin/v1/reports/{id}/close"),
            Some(json!({"outcome": "dismissed"})),
        )
        .await;
    assert_eq!(c.status, StatusCode::NO_CONTENT);
    assert_eq!(
        s.get("/admin/v1/reports?state=open").await,
        json!({"reports": []})
    );
    let closed = s.get("/admin/v1/reports?state=closed").await;
    assert_eq!(closed["reports"][0]["outcome"], "dismissed");
    // Closing a closed report replaces its outcome.
    let c = s
        .call(
            Method::POST,
            &format!("/admin/v1/reports/{id}/close"),
            Some(json!({"outcome": "actioned"})),
        )
        .await;
    assert_eq!(c.status, StatusCode::NO_CONTENT);
    assert_eq!(
        s.get("/admin/v1/reports?state=all").await["reports"][0]["outcome"],
        "actioned"
    );
    let q = s
        .call(Method::GET, "/admin/v1/reports?state=pending", None)
        .await;
    assert_eq!(
        (q.status, q.json()["error"]["field"].as_str()),
        (StatusCode::BAD_REQUEST, Some("state"))
    );
    for path in ["/admin/v1/reports/999/close", "/admin/v1/reports/abc/close"] {
        let c = s
            .call(Method::POST, path, Some(json!({"outcome": "duplicate"})))
            .await;
        assert_eq!(code(&c), "REPORT_NOT_FOUND", "{path}");
    }
    let d = s
        .call(Method::DELETE, &format!("/admin/v1/reports/{id}"), None)
        .await;
    assert_eq!(d.status, StatusCode::NO_CONTENT);
    let d = s
        .call(Method::DELETE, &format!("/admin/v1/reports/{id}"), None)
        .await;
    assert_eq!(code(&d), "REPORT_NOT_FOUND");
}

#[tokio::test]
async fn settings_apply_live_and_are_written_to_server_toml() {
    let s = srv().await;
    let _a = player_on(&s.router, ME_TAG).await;
    let _b = player_on(&s.router, MATE_TAG).await;
    assert_eq!(
        s.get("/admin/v1/settings").await,
        json!({"name": "ForzaMP", "capacity": 16, "lanDiscovery": true})
    );
    let p = s
        .call(
            Method::PATCH,
            "/admin/v1/settings",
            Some(json!({"name": "Weekend Club", "capacity": 1})),
        )
        .await;
    assert_eq!(p.status, StatusCode::OK, "{:?}", p.json());
    assert_eq!(p.json()["name"], "Weekend Club");
    assert_eq!(p.json()["capacity"], 1);
    // Live: the next status carries them; lowering capacity ends no seat.
    let st = s
        .seat(Method::GET, "/seat/v1/status", None, json!({}))
        .await
        .json();
    assert_eq!(st["name"], "Weekend Club");
    assert_eq!(st["seatsTotal"], 1);
    assert_eq!(st["seated"], 2);
    let toml = ServerToml::read(&s.folder.server_toml()).unwrap().unwrap();
    assert_eq!(toml.text("name"), Some("Weekend Club"));
    assert_eq!(toml.int("capacity"), Some(1));
    // Rules (400 with the field) and shape (422).
    for (patch, status, field) in [
        (json!({"name": null}), 400, Some("name")),
        (json!({"name": ""}), 400, Some("name")),
        (json!({"name": "x".repeat(49)}), 400, Some("name")),
        (json!({"capacity": null}), 400, Some("capacity")),
        (json!({"capacity": 0}), 400, Some("capacity")),
        (json!({"capacity": 1001}), 400, Some("capacity")),
        (json!({"capacity": "8"}), 422, None),
        (json!({"port": 9000}), 422, None),
        (json!(["name"]), 422, None),
        // The directory settings are gone (M1b).
        (json!({"beholder": "https://b.example"}), 422, None),
        (json!({"listing": false}), 422, None),
        (json!({"lanDiscovery": null}), 400, Some("lanDiscovery")),
    ] {
        let a = s
            .call(Method::PATCH, "/admin/v1/settings", Some(patch.clone()))
            .await;
        assert_eq!(a.status.as_u16(), status, "{patch}");
        assert_eq!(code(&a), "REQUEST_INVALID", "{patch}");
        assert_eq!(a.json()["error"]["field"].as_str(), field, "{patch}");
    }
    // The merge-patch media type means the same; another type is refused.
    let mut r = req(
        Method::PATCH,
        "/admin/v1/settings",
        Some(&s.token),
        Some(&json!({"capacity": 2})),
    );
    r.headers_mut().insert(
        "content-type",
        "application/merge-patch+json".parse().unwrap(),
    );
    let a = send_from(&s.router, LAN, r).await;
    assert_eq!(a.status, StatusCode::OK);
    assert_eq!(a.json()["capacity"], 2);
    let mut r = req(
        Method::PATCH,
        "/admin/v1/settings",
        Some(&s.token),
        Some(&json!({"name": "Plain"})),
    );
    r.headers_mut()
        .insert("content-type", "text/plain".parse().unwrap());
    assert_eq!(
        send_from(&s.router, LAN, r).await.status,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    // LAN discovery is live (SERVER.md §11): the setting changes at once and is written back.
    let a = s
        .call(
            Method::PATCH,
            "/admin/v1/settings",
            Some(json!({"lanDiscovery": false})),
        )
        .await;
    assert_eq!(a.status, StatusCode::OK);
    assert_eq!(a.json()["lanDiscovery"], false);
    assert_eq!(
        ServerToml::read(&s.folder.server_toml())
            .unwrap()
            .unwrap()
            .bool("lan_discovery"),
        Some(false)
    );
}

#[tokio::test]
async fn the_privacy_text_is_served_at_once_and_reset_to_the_built_in_one() {
    let s = srv().await;
    let built_in = s.get("/admin/v1/privacy").await;
    assert_eq!(built_in["custom"], false);
    let text = "# House rules\n\nWe keep your gamertag.\n";
    let p = s
        .call(
            Method::PUT,
            "/admin/v1/privacy",
            Some(json!({"text": text})),
        )
        .await;
    assert_eq!(p.status, StatusCode::OK);
    let version = p.json()["version"].as_str().unwrap().to_owned();
    assert_eq!(version, fi_auth::hex(&fi_auth::sha256(text.as_bytes())));
    assert_eq!(std::fs::read_to_string(s.folder.privacy()).unwrap(), text);
    let served = send_from(
        &s.router,
        LAN,
        Request::builder()
            .uri("/privacy")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(String::from_utf8_lossy(&served.body), text);
    let st = s
        .seat(Method::GET, "/seat/v1/status", None, json!({}))
        .await
        .json();
    assert_eq!(st["privacy"]["version"], version.as_str());
    let g = s.get("/admin/v1/privacy").await;
    assert_eq!(
        (g["custom"].clone(), g["text"].clone()),
        (json!(true), json!(text))
    );
    // The same text: the same version.
    let p = s
        .call(
            Method::PUT,
            "/admin/v1/privacy",
            Some(json!({"text": text})),
        )
        .await;
    assert_eq!(p.json()["version"], version.as_str());
    for bad in [String::new(), "a".repeat(65_537), "a\0b".into()] {
        let p = s
            .call(Method::PUT, "/admin/v1/privacy", Some(json!({"text": bad})))
            .await;
        assert_eq!(p.status, StatusCode::BAD_REQUEST);
        assert_eq!(p.json()["error"]["field"], "text");
    }
    let big = s
        .call(
            Method::PUT,
            "/admin/v1/privacy",
            Some(json!({"text": "a".repeat(90_000)})),
        )
        .await;
    assert_eq!(
        (big.status, code(&big).as_str()),
        (StatusCode::PAYLOAD_TOO_LARGE, "TOO_LARGE")
    );
    let d = s.call(Method::DELETE, "/admin/v1/privacy", None).await;
    assert_eq!(d.status, StatusCode::OK);
    assert_eq!(d.json()["version"], built_in["version"]);
    assert!(!s.folder.privacy().exists());
    assert_eq!(s.get("/admin/v1/privacy").await["custom"], false);
}

#[tokio::test]
async fn stop_answers_202_then_every_request_drains() {
    let s = srv().await;
    let a = s.call(Method::POST, "/admin/v1/stop", None).await;
    assert_eq!(a.status, StatusCode::ACCEPTED);
    assert_eq!(a.json(), json!({"draining": true}));
    assert!(s.admin.draining());
    assert!(!s.admin.restart_requested());
    for path in ["/admin/v1/status", "/seat/v1/status", "/privacy"] {
        let r = s.call(Method::GET, path, None).await;
        assert_eq!(
            (r.status, code(&r).as_str()),
            (StatusCode::SERVICE_UNAVAILABLE, "SHUTTING_DOWN"),
            "{path}"
        );
        assert_eq!(r.headers["retry-after"], "5");
    }
    // The serve loop is told to stop.
    tokio::time::timeout(std::time::Duration::from_secs(2), s.admin.stop_requested())
        .await
        .expect("the stop reached the serve loop");
}

#[tokio::test]
async fn restart_drains_and_asks_for_the_restart() {
    let s = srv().await;
    let a = s.call(Method::POST, "/admin/v1/restart", None).await;
    assert_eq!(a.status, StatusCode::ACCEPTED);
    assert!(s.admin.draining() && s.admin.restart_requested());
    tokio::time::timeout(std::time::Duration::from_secs(2), s.admin.stop_requested())
        .await
        .expect("the restart reached the serve loop");
}
