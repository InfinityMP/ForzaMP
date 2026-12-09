//! OD-253 B1b regression tests of the B1 security review (docs/server/REVIEW_LOG.md, "OD-253 B1
//! security review"), carried to the seat API (SEAT_API.md §9.2): every lock answers 429
//! `RATE_LIMITED` + `Retry-After`, the client address, registrations reserved before Argon2, and a
//! restart signing every presence out. Synthetic names only.

mod common;

use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{Method, Request, StatusCode};
use common::*;
use fi_lobby::clock::FakeClock;
use fi_lobby::config::{ClientAddress, Settings, client_address_mode};
use fi_lobby::{App, router};
use fi_registry::Registry;
use http_body_util::BodyExt;
use serde_json::{Value, json};
use std::net::SocketAddr;
use std::sync::Arc;
use tower::ServiceExt;

async fn verify(t: &T, name: &str, pin: &str, ip: &str) -> (StatusCode, Value) {
    t.call(
        Method::POST,
        "/seat/v1/presence",
        None,
        ip,
        Some(json!({"name": name, "pin": pin})),
    )
    .await
}

fn code(v: &Value) -> Option<&str> {
    v["error"]["code"].as_str()
}

// ---- #1 concurrent verifies and the PIN locks --------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn thirty_concurrent_wrong_verifies_run_at_most_the_pair_lock_count_of_argon2() {
    let t = Arc::new(T::new());
    t.register("Rider", 1, "198.51.100.9").await;
    let mut jobs = Vec::new();
    for _ in 0..30 {
        let t = t.clone();
        jobs.push(tokio::spawn(async move {
            verify(&t, "Rider", "111112", "203.0.113.5").await
        }));
    }
    let mut wrong = 0;
    for j in jobs {
        let (s, v) = j.await.unwrap();
        match code(&v) {
            Some("PIN_WRONG") => wrong += 1,
            Some("RATE_LIMITED") => assert_eq!(s, StatusCode::TOO_MANY_REQUESTS),
            other => panic!("{s} {other:?}"),
        }
    }
    let lock = fi_protocol::registry::LOCK_AFTER_FAILURES;
    assert!(wrong <= lock, "{wrong} Argon2 runs past the pair lock");
    assert_eq!(
        t.app.verify_runs(),
        wrong,
        "the global cap counts wrong-PIN Argon2 runs only (SEAT review I1: the owner's correct sign-in is released)"
    );
    // The owner, from its known address, is not locked out by the pair lock of another address.
    let (s, v) = verify(&t, "Rider", PIN, "198.51.100.9").await;
    assert_eq!(s, StatusCode::OK, "{v}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_name_backoff_window_lets_exactly_one_unknown_address_through() {
    let t = Arc::new(T::new());
    t.register("Rider", 1, "198.51.100.9").await;
    // 21 wrong PINs in the hour (from many addresses) start the name's backoff.
    {
        let mut r = t.app.registry();
        for i in 0..21 {
            r.verify_wrong("rider", &format!("h{i}"), T0).unwrap();
        }
    }
    t.advance(61);
    let mut jobs = Vec::new();
    for i in 0..10 {
        let t = t.clone();
        jobs.push(tokio::spawn(async move {
            verify(&t, "Rider", "111112", &format!("203.0.113.{}", 10 + i)).await
        }));
    }
    let mut wrong = 0;
    let mut name_locked = 0;
    for j in jobs {
        let (s, v) = j.await.unwrap();
        match code(&v) {
            Some("PIN_WRONG") => wrong += 1,
            Some("RATE_LIMITED") => {
                assert_eq!(s, StatusCode::TOO_MANY_REQUESTS);
                name_locked += 1;
            }
            other => panic!("{other:?}"),
        }
    }
    assert_eq!((wrong, name_locked), (1, 9));
}

// ---- #2 / #14 the client address ---------------------------------------------------------------

#[test]
fn the_client_address_mode_defaults_to_peer_and_peer_refuses_a_loopback_bind() {
    let lo: SocketAddr = "127.0.0.1:8140".parse().unwrap();
    let any: SocketAddr = "0.0.0.0:8140".parse().unwrap();
    // A standalone node trusts no header by default (SEAT_API.md §1).
    assert_eq!(
        client_address_mode(None, &any).unwrap(),
        ClientAddress::Peer
    );
    assert!(client_address_mode(None, &lo).is_err());
    assert!(client_address_mode(Some("peer"), &lo).is_err());
    assert!(client_address_mode(Some("yes"), &any).is_err());
    assert_eq!(
        client_address_mode(Some("peer"), &any).unwrap(),
        ClientAddress::Peer
    );
    assert_eq!(
        client_address_mode(Some("cf"), &lo).unwrap(),
        ClientAddress::Cf
    );
}

async fn register_via(app: &App, peer: &str, cf: &str, name: &str) -> StatusCode {
    let mut req = Request::builder()
        .method(Method::POST)
        .uri("/seat/v1/profiles")
        .header("content-type", "application/json")
        .header("cf-connecting-ip", cf)
        .body(Body::from(
            serde_json::to_vec(&json!({"name": name})).unwrap(),
        ))
        .unwrap();
    let addr: SocketAddr = format!("{peer}:40000").parse().unwrap();
    req.extensions_mut().insert(ConnectInfo(addr));
    let res = router(app.clone()).oneshot(req).await.unwrap();
    let s = res.status();
    let _ = res.into_body().collect().await;
    s
}

#[tokio::test]
async fn cf_connecting_ip_is_believed_only_from_a_loopback_peer() {
    let settings = Settings {
        client_address: ClientAddress::Cf,
        ..Settings::default()
    };
    let app = App::new(
        Registry::open_in_memory().unwrap(),
        keys(),
        settings,
        Arc::new(FakeClock::new(T0)),
    );
    // A direct peer cannot pick its address with the header: 5 per peer per hour (§13).
    for (i, name) in ["Alpha", "Bravo", "Charlie", "Delta", "Echo"]
        .iter()
        .enumerate()
    {
        let cf = format!("192.0.2.{}", i + 1);
        assert_eq!(
            register_via(&app, "203.0.113.7", &cf, name).await,
            StatusCode::CREATED
        );
    }
    assert_eq!(
        register_via(&app, "203.0.113.7", "192.0.2.99", "Fanny").await,
        StatusCode::TOO_MANY_REQUESTS
    );
    // Through cloudflared (loopback peer) each visitor is its own address.
    for (i, name) in ["Foxtrot", "Golf", "Hotel", "India", "Juliet", "Kilo"]
        .iter()
        .enumerate()
    {
        let cf = format!("198.51.100.{}", i + 1);
        assert_eq!(
            register_via(&app, "127.0.0.1", &cf, name).await,
            StatusCode::CREATED
        );
    }
}

// ---- #3 a refused sign-in costs nothing global ------------------------------------------------

#[tokio::test]
async fn a_refused_sign_in_spends_no_argon2_run() {
    let t = T::new();
    t.register("Rider", 1, "198.51.100.1").await;
    // Spend `presence` for this address (30 per minute, §13).
    let mut limited = false;
    for i in 0..31 {
        let (s, e) = verify(&t, &format!("Ghost{i}"), "111112", "198.51.100.1").await;
        if code(&e) == Some("RATE_LIMITED") {
            assert!(s == StatusCode::TOO_MANY_REQUESTS);
            limited = true;
        }
    }
    assert!(limited);
    let runs = t.app.verify_runs();
    let (_, e) = verify(&t, "Rider", PIN, "198.51.100.1").await;
    assert_eq!(code(&e), Some("RATE_LIMITED"));
    assert_eq!(
        t.app.verify_runs(),
        runs,
        "a refused sign-in costs nothing global"
    );
    // Another address signs in.
    let (s, e) = verify(&t, "Rider", PIN, "198.51.100.2").await;
    assert_eq!(s, StatusCode::OK, "{e}");
}

#[tokio::test]
async fn every_pin_lock_is_429_with_retry_after_and_a_correct_pin_resets_the_pair() {
    let t = T::new();
    t.register("Rider", 1, "198.51.100.9").await;
    for _ in 0..5 {
        let (s, e) = verify(&t, "Rider", "111112", "203.0.113.5").await;
        assert_eq!((s.as_u16(), code(&e)), (401, Some("PIN_WRONG")));
    }
    let req = Request::builder()
        .method(Method::POST)
        .uri("/seat/v1/presence")
        .header("content-type", "application/json")
        .body(Body::from(
            serde_json::to_vec(&json!({"name": "Rider", "pin": PIN})).unwrap(),
        ))
        .unwrap();
    let mut req = req;
    req.extensions_mut().insert(ConnectInfo(
        "203.0.113.5:4000".parse::<SocketAddr>().unwrap(),
    ));
    let res = t.router.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::TOO_MANY_REQUESTS, "the pair lock");
    let retry: u64 = res.headers()["retry-after"]
        .to_str()
        .unwrap()
        .parse()
        .unwrap();
    assert!((899..=900).contains(&retry), "15 min: {retry}");
    let body: Value =
        serde_json::from_slice(&res.into_body().collect().await.unwrap().to_bytes()).unwrap();
    assert_eq!(code(&body), Some("RATE_LIMITED"));
    assert!(body["error"]["message"].is_string() && body["error"].get("attemptsLeft").is_none());
    // The pair lock is the pair's only: the known address signs in.
    let (s, _) = verify(&t, "Rider", PIN, "198.51.100.9").await;
    assert_eq!(s, StatusCode::OK);
    // A self delete goes through the same gate: locked here too.
    let (s, e) = t
        .call(
            Method::DELETE,
            "/seat/v1/profiles/Rider",
            None,
            "203.0.113.5",
            Some(json!({"pin": PIN})),
        )
        .await;
    assert_eq!((s.as_u16(), code(&e)), (429, Some("RATE_LIMITED")));
    // Past the lock, the right PIN from that address works and resets the pair.
    t.advance(901);
    let (s, _) = verify(&t, "Rider", PIN, "203.0.113.5").await;
    assert_eq!(s, StatusCode::OK);
}

// ---- #11 a late accept leaves the guest's own lobby alone --------------------------------------

#[tokio::test]
async fn a_late_accept_does_not_end_the_guests_own_lobby() {
    let t = T::new();
    let host = t.player("Hoster", 1).await;
    let guest = t.player("Visitor", 2).await;
    t.befriend(("Hoster", &host), ("Visitor", &guest)).await;
    t.host(&host, LOBBY_A).await;
    let (s, r) = t
        .post(
            &format!("/vm/v1/lobbies/{LOBBY_A}/requests"),
            &guest,
            json!({}),
        )
        .await;
    assert_eq!(s, StatusCode::ACCEPTED, "{r}");
    let rid = r["requestId"].as_str().unwrap().to_owned();
    // The guest moves on and hosts its own lobby.
    t.host(&guest, LOBBY_B).await;
    let (s, e) = t
        .post(
            &format!("/vm/v1/requests/{rid}"),
            &host,
            json!({"accept": true}),
        )
        .await;
    assert_eq!(
        (s.as_u16(), e["code"].as_str()),
        (409, Some("LOBBY.REQUEST_EXPIRED")),
        "{e}"
    );
    let (s, l) = t.get(&format!("/vm/v1/lobbies/{LOBBY_B}"), &guest).await;
    assert_eq!(s, StatusCode::OK, "{l}");
    let (_, seat) = t.get("/vm/v1/seat", &guest).await;
    assert_eq!(seat["seat"]["state"], "hosting");
}

// ---- #13 heartbeat validation ------------------------------------------------------------------

#[tokio::test]
async fn the_heartbeat_checks_name_activity_and_port() {
    let t = T::new();
    let host = t.player("Hoster", 1).await;
    t.host(&host, LOBBY_A).await;
    for (body, field) in [
        (json!({"peers": [], "name": "Sunday\u{7}drive"}), "name"),
        (json!({"peers": [], "activity": "drag"}), "activity"),
        (json!({"peers": [], "endpoint": {"port": 0}}), "endpoint"),
    ] {
        let (s, e) = t
            .call(
                Method::PUT,
                &format!("/vm/v1/lobbies/{LOBBY_A}"),
                Some(&host),
                "198.51.100.1",
                Some(body),
            )
            .await;
        assert_eq!(
            (s.as_u16(), e["details"]["field"].as_str()),
            (400, Some(field))
        );
    }
    let (s, _) = t
        .call(
            Method::PUT,
            &format!("/vm/v1/lobbies/{LOBBY_A}"),
            Some(&host),
            "198.51.100.1",
            Some(json!({"peers": [], "activity": "carmeet"})),
        )
        .await;
    assert_eq!(s, StatusCode::OK);
}

// ---- a restart signs every presence out (SEAT_API.md §4) --------------------------------------

#[tokio::test]
async fn a_new_boot_id_forgets_every_presence() {
    let dir = std::env::temp_dir().join(format!("fi-lobby-boot-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("registry.sqlite");
    let t = T::with_registry(Registry::open(&path).unwrap());
    let token = t.player("Rider", 1).await;
    let old = t.app.epoch();
    drop(t);
    let t = T::with_registry(Registry::open(&path).unwrap());
    assert_ne!(t.app.epoch(), old);
    let (s, e) = t.get("/seat/v1/friends", &token).await;
    assert_eq!((s.as_u16(), code(&e)), (401, Some("PRESENCE_NOT_FOUND")));
    // The launcher signs in again with its saved PIN; consent survived the restart.
    let (s, v) = verify(&t, "Rider", PIN, "198.51.100.1").await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(v["privacyAccepted"], true);
    drop(t); // Windows deletes no open file
    std::fs::remove_dir_all(&dir).unwrap();
}

// ---- #7 registrations are reserved before Argon2 -----------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn eight_concurrent_registrations_from_one_address_get_exactly_five() {
    let t = Arc::new(T::new());
    let mut jobs = Vec::new();
    for name in [
        "Alpha", "Bravo", "Charlie", "Delta", "Echo", "Foxtrot", "Golf", "Hotel",
    ] {
        let t = t.clone();
        jobs.push(tokio::spawn(async move {
            t.call(
                Method::POST,
                "/seat/v1/profiles",
                None,
                "203.0.113.20",
                Some(json!({"name": name})),
            )
            .await
            .0
        }));
    }
    let mut created = 0;
    for j in jobs {
        match j.await.unwrap() {
            StatusCode::CREATED => created += 1,
            StatusCode::TOO_MANY_REQUESTS => {}
            s => panic!("{s}"),
        }
    }
    assert_eq!(created, 5);
}
