//! Regression tests of the seat API's security review: the client address, a late accept, the
//! heartbeat's checks, and a restart signing every presence out. Synthetic names only.

mod common;

use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{Method, Request, StatusCode};
use common::*;
use fi_lobby::clock::FakeClock;
use fi_lobby::config::{ClientAddress, Settings, client_address_mode};
use fi_lobby::{App, router};
use fi_registry::Registry;
use serde_json::{Value, json};
use std::net::SocketAddr;
use std::sync::Arc;
use tower::ServiceExt;

fn code(v: &Value) -> Option<&str> {
    v["error"]["code"].as_str()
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

async fn sign_in_via(app: &App, peer: &str, cf: &str) -> StatusCode {
    let mut req = Request::builder()
        .method(Method::POST)
        .uri("/seat/v1/presence")
        .header("content-type", "application/json")
        .header("cf-connecting-ip", cf)
        .body(Body::from(identity("Alpha").to_string()))
        .unwrap();
    let addr: SocketAddr = format!("{peer}:40000").parse().unwrap();
    req.extensions_mut().insert(ConnectInfo(addr));
    router(app.clone()).oneshot(req).await.unwrap().status()
}

#[tokio::test]
async fn cf_connecting_ip_is_believed_only_from_a_loopback_peer() {
    let settings = Settings {
        client_address: ClientAddress::Cf,
        ..settings()
    };
    let app = App::new(
        Registry::open_in_memory().unwrap(),
        keys(),
        settings,
        Arc::new(FakeClock::new(T0)),
    );
    // A direct peer cannot pick its address with the header: 30 sign-ins per minute (§13). Through
    // cloudflared (a loopback peer) each visitor is its own address.
    for (peer, last) in [
        ("203.0.113.7", StatusCode::TOO_MANY_REQUESTS),
        ("127.0.0.1", StatusCode::OK),
    ] {
        for i in 0..30 {
            let cf = format!("192.0.2.{}", i + 1);
            assert_eq!(sign_in_via(&app, peer, &cf).await, StatusCode::OK);
        }
        assert_eq!(sign_in_via(&app, peer, "192.0.2.99").await, last);
    }
}

// ---- #11 a late accept leaves the guest's own lobby alone --------------------------------------

#[tokio::test]
async fn a_late_accept_does_not_end_the_guests_own_lobby() {
    let t = T::new();
    let host = t.player("Hoster", 1).await;
    let guest = t.player("Visitor", 2).await;
    t.befriend("Hoster", "Visitor");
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
    // The launcher signs in again.
    let (s, v) = t.sign_in("Rider", "198.51.100.1").await;
    assert_eq!(s, StatusCode::OK, "{v}");
    drop(t);
    let _ = std::fs::remove_dir_all(&dir);
}
