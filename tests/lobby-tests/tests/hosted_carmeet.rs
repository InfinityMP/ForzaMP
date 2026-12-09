//! OD-253 B1d (CR-S130, WINDOWS W2B lobby bridge): car meet sessions in a hosted lobby
//! (`POST /vm/v1/lobbies/{lobbyId}/game-sessions`, MATCHMAKING_API.md §3.8 ported) and a seat's
//! own transport through `POST /vm/v1/seat/renew {transport}`, both directions.

mod common;

use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{Method, Request, StatusCode};
use common::*;
use fi_lobby::config::Settings;
use fi_lobby::{App, router};
use fi_registry::Registry;
use http_body_util::BodyExt;
use serde_json::{Value, json};
use std::net::SocketAddr;
use std::sync::Arc;
use tower::ServiceExt;

const HOST_IP: &str = "203.0.113.5";
const GUEST_IP: &str = "198.51.100.2";

fn with_relay() -> T {
    let clock = Arc::new(fi_lobby::clock::FakeClock::new(T0));
    let relays = json!([{"publicKey": b64(&[0x5a; 32]),
        "endpoint": "relay-a.example:3478/5101", "name": "A"}])
    .to_string();
    let settings = Settings {
        relays: fi_lobby::relays::parse(&relays).unwrap(),
        ..Settings::default()
    };
    let app = App::new(
        Registry::open_in_memory().unwrap(),
        keys(),
        settings,
        clock.clone(),
    );
    T {
        router: router(app.clone()),
        app,
        clock,
        devices: Default::default(),
    }
}

/// Hosty hosts LOBBY_A from HOST_IP; Guesty (friend) is accepted. Answers the tokens and the
/// guest's xuid and grant id.
async fn seated(t: &T) -> (String, String, String, String) {
    let host = t.player("Hosty", 1).await;
    let guest = t.player("Guesty", 2).await;
    t.befriend(("Hosty", &host), ("Guesty", &guest)).await;
    let (s, v) = t
        .call(
            Method::POST,
            "/vm/v1/lobbies",
            Some(&host),
            HOST_IP,
            Some(json!({"lobbyId": LOBBY_A, "seats": 4, "endpoint": {"port": 5101}})),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{v}");
    let (_, r) = t
        .post(
            &format!("/vm/v1/lobbies/{LOBBY_A}/requests"),
            &guest,
            json!({}),
        )
        .await;
    let rid = r["requestId"].as_str().unwrap().to_owned();
    t.post(
        &format!("/vm/v1/requests/{rid}"),
        &host,
        json!({"accept": true}),
    )
    .await;
    let grant = t.events_of(&guest, "join_answer").await[0]["data"]["grant"].clone();
    let xuid = t
        .get(&format!("/vm/v1/lobbies/{LOBBY_A}/members"), &host)
        .await
        .1["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["gamertag"] == "Guesty")
        .unwrap()["xuid"]
        .as_str()
        .unwrap()
        .to_owned();
    (host, guest, xuid, grant["id"].as_str().unwrap().to_owned())
}

fn host_xuid(v: &Value) -> String {
    v["items"][0]["xuid"].as_str().unwrap().to_owned()
}

async fn forward_get(t: &T, token: &str, path: &str) -> (StatusCode, Value) {
    let mut req = Request::builder()
        .method(Method::GET)
        .uri(format!("/vm/v1/freeroam/sessiondirectory{path}"))
        .header("authorization", format!("Bearer {token}"))
        .body(Body::empty())
        .unwrap();
    req.extensions_mut().insert(ConnectInfo(
        format!("{GUEST_IP}:40000").parse::<SocketAddr>().unwrap(),
    ));
    let res = t.router.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

#[tokio::test]
async fn the_host_starts_a_car_meet_session_its_seated_guest_can_read() {
    let t = T::new();
    let (host, guest, gx, _) = seated(&t).await;
    // The guest's game must be seated for its read: the host's heartbeat lists it.
    t.call(
        Method::PUT,
        &format!("/vm/v1/lobbies/{LOBBY_A}"),
        Some(&host),
        HOST_IP,
        Some(json!({"peers": [gx]})),
    )
    .await;
    let members = t
        .get(&format!("/vm/v1/lobbies/{LOBBY_A}/members"), &host)
        .await
        .1;
    let hx = host_xuid(&members);
    let path = format!("/vm/v1/lobbies/{LOBBY_A}/game-sessions");
    let (s, g) = t
        .post(&path, &host, json!({"kind": "freeroam", "xuids": [gx, hx]}))
        .await;
    assert_eq!(s, StatusCode::CREATED, "{g}");
    assert_eq!(g["kind"], "freeroam");
    assert_eq!(g["templateName"], "defaulttemplate");
    assert_eq!(g["scid"], "788f0100-a4bc-46c3-b19b-d1001a96545b");
    let name = g["name"].as_str().unwrap();
    assert_eq!(name.len(), 63);
    assert!(name.starts_with(&format!("fh2inf-invite-{}-", LOBBY_A.replace('-', ""))));
    assert!(g.get("world").is_none());
    assert_eq!(g["members"], json!([gx, hx]));
    // The guest (an invited member and the starter) reads it: itself, inactive and unreserved.
    let session = format!(
        "/serviceconfigs/{}/sessiontemplates/{}/sessions/{name}",
        g["scid"].as_str().unwrap(),
        g["templateName"].as_str().unwrap()
    );
    let (s, d) = forward_get(&t, &guest, &session).await;
    assert_eq!(s, StatusCode::OK, "{d}");
    assert_eq!(d["membersInfo"]["count"], 2);
    let me = &d["members"]["0"];
    assert_eq!(me["constants"]["system"]["xuid"], gx.as_str());
    assert_eq!(me["properties"]["system"]["active"], false);
    // A second session ends the first (one live invite session per lobby).
    let (s, g2) = t
        .post(&path, &host, json!({"kind": "freeroam", "xuids": [hx]}))
        .await;
    assert_eq!(s, StatusCode::CREATED);
    assert_ne!(g2["name"], g["name"]);
    let (s, _) = forward_get(&t, &guest, &session).await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    // Refusals: a guest is not the host; bad kind and xuids; another lobby.
    let (s, e) = t
        .post(&path, &guest, json!({"kind": "freeroam", "xuids": [gx]}))
        .await;
    assert_eq!(
        (s.as_u16(), e["code"].as_str()),
        (403, Some("LOBBY.NOT_HOST"))
    );
    for (body, field) in [
        (json!({"kind": "roadtrip", "xuids": [hx]}), "kind"),
        (json!({"kind": "freeroam", "xuids": []}), "xuids"),
        (json!({"kind": "freeroam", "xuids": [hx, hx]}), "xuids"),
        (json!({"kind": "freeroam", "xuids": ["007"]}), "xuids"),
        (
            json!({"kind": "freeroam", "xuids": ["2533270000000999"]}),
            "xuids",
        ),
    ] {
        let (s, e) = t.post(&path, &host, body.clone()).await;
        assert_eq!(
            (s.as_u16(), e["details"]["field"].as_str()),
            (400, Some(field)),
            "{body}"
        );
    }
    let (s, e) = t
        .post(
            &format!("/vm/v1/lobbies/{LOBBY_B}/game-sessions"),
            &host,
            json!({"kind": "freeroam", "xuids": [hx]}),
        )
        .await;
    assert_eq!(
        (s.as_u16(), e["code"].as_str()),
        (404, Some("LOBBY.NOT_FOUND"))
    );
}

async fn renew(t: &T, token: &str, body: Option<Value>) -> (StatusCode, Value) {
    t.call(
        Method::POST,
        "/vm/v1/seat/renew",
        Some(token),
        GUEST_IP,
        body,
    )
    .await
}

fn punch(v: &Value) -> Value {
    v["items"][0].clone()
}

#[tokio::test]
async fn a_seat_moves_to_the_relay_and_back_and_its_grants_follow() {
    let t = with_relay();
    let (host, guest, _, gid) = seated(&t).await;
    // The lobby is direct (not asked, not symmetric) but names its relay.
    let (_, v) = renew(&t, &guest, None).await;
    assert_eq!(v["seat"]["transport"], "direct");
    // A hint for the direct path.
    let hint = json!({"grantId": gid, "revision": 1, "endpoint": {"port": 40001}});
    let (s, _) = t
        .call(
            Method::POST,
            "/vm/v1/seat/network",
            Some(&guest),
            GUEST_IP,
            Some(hint),
        )
        .await;
    assert_eq!(s, StatusCode::OK);
    assert!(punch(&t.get("/vm/v1/punches", &host).await.1)["candidates"].is_object());
    // direct → relay: seat, punch and the transport the claims ride all say relay; the hint goes.
    let (s, v) = renew(&t, &guest, Some(json!({"transport": "relay"}))).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["seat"]["transport"], "relay");
    let p = punch(&t.get("/vm/v1/punches", &host).await.1);
    assert_eq!(p["transport"], "relay");
    assert!(p.get("candidates").is_none(), "{p}");
    // The claims are unchanged in shape: still the relay, role host on the punch.
    let claims: Value = serde_json::from_slice(
        &fi_auth::b64::std_decode(p["relay"]["claims"].as_str().unwrap()).unwrap(),
    )
    .unwrap();
    assert_eq!(claims["relay"]["addr"], "relay-a.example");
    assert_eq!(claims["role"], "host");
    // A plain renew keeps it.
    assert_eq!(
        renew(&t, &guest, None).await.1["seat"]["transport"],
        "relay"
    );
    assert_eq!(
        renew(&t, &guest, Some(json!({}))).await.1["seat"]["transport"],
        "relay"
    );
    // relay → direct.
    let (_, v) = renew(&t, &guest, Some(json!({"transport": "direct"}))).await;
    assert_eq!(v["seat"]["transport"], "direct");
    assert_eq!(
        punch(&t.get("/vm/v1/punches", &host).await.1)["transport"],
        "direct"
    );
    // The hint was dropped on the change: a higher revision is needed again (the old one is
    // accepted as new).
    let (s, _) = t
        .call(
            Method::POST,
            "/vm/v1/seat/network",
            Some(&guest),
            GUEST_IP,
            Some(json!({"grantId": gid, "revision": 1, "endpoint": {"port": 40009}})),
        )
        .await;
    assert_eq!(s, StatusCode::OK);
    // Refusals: another value; extra fields.
    for b in [
        json!({"transport": "tcp"}),
        json!({"transport": "relay", "x": 1}),
    ] {
        let (s, e) = renew(&t, &guest, Some(b.clone())).await;
        assert_eq!(s, StatusCode::BAD_REQUEST, "{b} {e}");
    }
}

#[tokio::test]
async fn relay_without_a_relay_is_409_no_relay() {
    let t = T::new();
    let (_, guest, _, _) = seated(&t).await;
    let (s, e) = renew(&t, &guest, Some(json!({"transport": "relay"}))).await;
    assert_eq!(
        (s.as_u16(), e["code"].as_str()),
        (409, Some("LOBBY.NO_RELAY"))
    );
    let (s, v) = renew(&t, &guest, Some(json!({"transport": "direct"}))).await;
    assert_eq!(
        (s, v["seat"]["transport"].clone()),
        (StatusCode::OK, json!("direct"))
    );
}
