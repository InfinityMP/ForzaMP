//! SEAT_API.md v1.5 §10 (CR-S157, OD-254 M1): game sessions with a real capacity and a queue,
//! the `X-Fi-Game` rules, the take-over, a lapsed seat (`SESSION_LAPSED`), dead keys, the game
//! plane's caller (`fi_lobby::App::game_caller`) and stored keys surviving a restart. Synthetic
//! names only.

mod common;

use axum::http::{HeaderMap, HeaderValue, Method, StatusCode};
use common::*;
use fi_lobby::config::Settings;
use fi_protocol::seat::SeatCode;
use fi_registry::Registry;
use serde_json::{Value, json};

fn code(v: &Value) -> Option<&str> {
    v["error"]["code"].as_str()
}

/// A session create for `name` from `ip`.
async fn create(t: &T, name: &str, ip: &str) -> (StatusCode, Value) {
    t.call(
        Method::POST,
        "/seat/v1/sessions",
        None,
        ip,
        Some(json!({"name": name, "pin": PIN})),
    )
    .await
}

fn game_headers(key: &str, game: Option<&str>) -> HeaderMap {
    let mut h = HeaderMap::new();
    h.insert("x-fi-session", HeaderValue::from_str(key).unwrap());
    if let Some(g) = game {
        h.insert("x-fi-game", HeaderValue::from_str(g).unwrap());
    }
    h
}

fn caller_code(t: &T, key: &str, game: Option<&str>) -> Option<(u16, &'static str)> {
    match t.app.game_caller(&game_headers(key, game)) {
        Ok(_) => None,
        Err(e) => Some((e.status.unwrap_or(e.code.status()), e.code.code())),
    }
}

fn with_capacity(capacity: u32) -> T {
    T::with(
        Registry::open_in_memory().unwrap(),
        Settings {
            capacity,
            ..Settings::default()
        },
    )
}

#[tokio::test]
async fn the_game_header_is_required_checked_and_served() {
    let t = T::new();
    t.player("Ann", 1).await;
    let ip = "198.51.100.1";
    for (game, status, want) in [
        (None, 400, "GAME_REQUIRED"),
        (Some("gta"), 400, "GAME_INVALID"),
        (Some("FH2"), 400, "GAME_INVALID"),
        (Some("fm5"), 409, "GAME_NOT_SERVED"),
        (Some("fh3"), 409, "GAME_NOT_SERVED"),
    ] {
        let mut req = axum::http::Request::builder()
            .method(Method::POST)
            .uri("/seat/v1/sessions")
            .header("content-type", "application/json");
        if let Some(g) = game {
            req = req.header("x-fi-game", g);
        }
        let mut req = req
            .body(axum::body::Body::from(
                json!({"name": "Ann", "pin": PIN}).to_string(),
            ))
            .unwrap();
        req.extensions_mut().insert(axum::extract::ConnectInfo(
            format!("{ip}:40000")
                .parse::<std::net::SocketAddr>()
                .unwrap(),
        ));
        let r = tower::ServiceExt::oneshot(t.router.clone(), req)
            .await
            .unwrap();
        let s = r.status().as_u16();
        let b = http_body_util::BodyExt::collect(r.into_body())
            .await
            .unwrap()
            .to_bytes();
        let v: Value = serde_json::from_slice(&b).unwrap();
        assert_eq!((s, code(&v)), (status, Some(want)), "{game:?}");
    }
    // The heartbeat names the session's game; another one is 409 GAME_MISMATCH.
    let (s, v) = create(&t, "Ann", ip).await;
    assert_eq!(s, StatusCode::CREATED, "{v}");
    let key = v["sessionKey"].as_str().unwrap().to_owned();
    assert_eq!(caller_code(&t, &key, None), Some((400, "GAME_REQUIRED")));
    assert_eq!(
        caller_code(&t, &key, Some("fm5")),
        Some((409, "GAME_NOT_SERVED"))
    );
    assert!(caller_code(&t, &key, Some("fh2")).is_none());
    assert_eq!(
        caller_code(&t, "00", Some("fh2")),
        Some((401, "SESSION_NOT_FOUND"))
    );
}

#[tokio::test]
async fn capacity_queue_lapse_and_the_game_plane_codes() {
    let t = with_capacity(1);
    for (name, d) in [("Ann", 1), ("Bob", 2), ("Cid", 3)] {
        t.player(name, d).await;
    }
    let (s, a) = create(&t, "Ann", "198.51.100.1").await;
    assert_eq!(
        (s, a["state"].as_str()),
        (StatusCode::CREATED, Some("seated"))
    );
    let (s, b) = create(&t, "Bob", "198.51.100.2").await;
    assert_eq!(s, StatusCode::CREATED);
    assert_eq!(
        (
            b["state"].as_str(),
            b["position"].as_u64(),
            b["nextPollMs"].as_u64()
        ),
        (Some("queued"), Some(1), Some(5000))
    );
    assert!(b["sessionKey"].is_string(), "a queued create gets its key");
    let (ak, bk) = (
        a["sessionKey"].as_str().unwrap().to_owned(),
        b["sessionKey"].as_str().unwrap().to_owned(),
    );
    let bpath = format!("/seat/v1/sessions/{}", b["sessionId"].as_str().unwrap());
    assert!(caller_code(&t, &ak, Some("fh2")).is_none());
    assert_eq!(
        caller_code(&t, &bk, Some("fh2")),
        Some((409, "SESSION_QUEUED"))
    );
    let st = t
        .call(Method::GET, "/seat/v1/status", None, "198.51.100.9", None)
        .await
        .1;
    assert_eq!(
        (
            st["seatsTotal"].as_u64(),
            st["seated"].as_u64(),
            st["queued"].as_u64()
        ),
        (Some(1), Some(1), Some(1))
    );
    // Ann goes silent while Bob polls: 60 s keep her seat.
    for _ in 0..12 {
        t.advance(5);
        let (s, v) = t.get(&bpath, &bk).await;
        assert_eq!(
            (s, v["state"].as_str()),
            (StatusCode::OK, Some("queued")),
            "{v}"
        );
    }
    // Past 60 s her seat lapses: Bob, the head, takes it at his next poll.
    t.advance(5);
    let (s, v) = t.get(&bpath, &bk).await;
    assert_eq!(
        (s, v["state"].as_str()),
        (StatusCode::OK, Some("seated")),
        "{v}"
    );
    assert!(caller_code(&t, &bk, Some("fh2")).is_none());
    // Ann comes back: no seat free, so she queues as lapsed (409 SESSION_LAPSED, the key alive).
    assert_eq!(
        caller_code(&t, &ak, Some("fh2")),
        Some((409, "SESSION_LAPSED"))
    );
    let apath = format!("/seat/v1/sessions/{}", a["sessionId"].as_str().unwrap());
    let (s, v) = t.get(&apath, &ak).await;
    assert_eq!(
        (s, v["state"].as_str(), v["position"].as_u64()),
        (StatusCode::OK, Some("queued"), Some(1))
    );
    // Bob leaves: Ann is offered the seat and takes it.
    let (s, _) = t.delete(&bpath, &bk).await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    assert!(caller_code(&t, &ak, Some("fh2")).is_none(), "seated again");
    assert_eq!(
        caller_code(&t, &bk, Some("fh2")),
        Some((401, "SESSION_NOT_FOUND")),
        "a dead key is 401"
    );
    // A take-over keeps the seat: Ann's second PC gets a new key; the first is dead.
    let (s, a2) = create(&t, "Ann", "198.51.100.1").await;
    assert_eq!(
        (s, a2["state"].as_str()),
        (StatusCode::CREATED, Some("seated"))
    );
    assert_eq!(
        caller_code(&t, &ak, Some("fh2")),
        Some((401, "SESSION_NOT_FOUND"))
    );
    let ak2 = a2["sessionKey"].as_str().unwrap();
    let c = t.app.game_caller(&game_headers(ak2, Some("fh2"))).unwrap();
    assert_eq!(
        (c.gamertag.as_str(), c.game.as_str(), c.key.as_str()),
        ("Ann", "fh2", "ann")
    );
    assert_eq!(c.session_id, a2["sessionId"].as_str().unwrap());
    assert_eq!(c.xuid.to_string(), a2["xuid"].as_str().unwrap());
    // A ban ends the session for good.
    t.app.registry().ban("Ann", false, T0).unwrap();
    assert_eq!(
        caller_code(&t, ak2, Some("fh2")),
        Some((401, "SESSION_NOT_FOUND"))
    );
    let _ = SeatCode::SessionLapsed;
}

#[tokio::test]
async fn stored_keys_survive_a_restart() {
    let dir = std::env::temp_dir().join(format!("fi-lobby-sessions-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let db = dir.join("registry.sqlite");
    let t = T::with(Registry::open(&db).unwrap(), Settings::default());
    t.player("Ann", 1).await;
    let (s, a) = create(&t, "Ann", "198.51.100.1").await;
    assert_eq!(s, StatusCode::CREATED);
    let key = a["sessionKey"].as_str().unwrap().to_owned();
    let path = format!("/seat/v1/sessions/{}", a["sessionId"].as_str().unwrap());
    let boot = a["bootId"].as_str().unwrap().to_owned();
    assert_eq!(t.app.registry().session_count().unwrap(), 1);
    drop(t);
    // A new process over the same registry: the key works, idle until heard, then seated.
    let t2 = T::with(Registry::open(&db).unwrap(), Settings::default());
    let st = t2
        .call(Method::GET, "/seat/v1/status", None, "198.51.100.9", None)
        .await
        .1;
    assert_eq!(st["seated"].as_u64(), Some(0), "idle until heard");
    let c = t2
        .app
        .game_caller(&game_headers(&key, Some("fh2")))
        .unwrap();
    assert_eq!(c.gamertag, "Ann");
    let (s, v) = t2.get(&path, &key).await;
    assert_eq!(
        (s, v["state"].as_str()),
        (StatusCode::OK, Some("seated")),
        "{v}"
    );
    assert_ne!(v["bootId"].as_str().unwrap(), boot, "a new boot id");
    // 24 h without use: gone.
    t2.advance(86_401);
    assert_eq!(
        caller_code(&t2, &key, Some("fh2")),
        Some((401, "SESSION_NOT_FOUND"))
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// The game plane's free-roam hosts are answered in process by their full names (SERVER.md §9).
#[tokio::test]
async fn free_roam_hosts_answer_in_process_by_their_full_name() {
    let t = T::new();
    t.player("Ann", 1).await;
    let (s, a) = create(&t, "Ann", "198.51.100.1").await;
    assert_eq!(s, StatusCode::CREATED);
    let key = a["sessionKey"].as_str().unwrap();
    let c = t.app.game_caller(&game_headers(key, Some("fh2"))).unwrap();
    for host in ["gameserverds.xboxlive.com", "gameserverds"] {
        let r = t
            .app
            .game_freeroam(
                &c,
                host,
                "GET",
                "/xboxone/titles/1a96545b/variants",
                b"",
                None,
            )
            .unwrap();
        assert_eq!(r.status(), StatusCode::OK, "{host}");
    }
    assert!(
        t.app
            .game_freeroam(&c, "np.xboxlive.com", "GET", "/x", b"", None)
            .is_err()
    );
}
