//! SEAT_API.md v1.5 §5.3, §14-§16 (CR-S154, CR-S158, CR-S159; OD-254 S12): the roster with the
//! caller's own seat, including a seat the game's own matchmaking placed (§15.6), the lobby
//! routes under `/seat/v1` and the invites. Official Lobbies are opened by a signed test agent, as
//! the M1 engine agent child does.

mod common;

use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{Method, Request, StatusCode};
use common::{T, T0, b64, keys};
use ed25519_dalek::{Signer, SigningKey};
use fi_lobby::clock::{Clock, FakeClock};
use fi_lobby::config::Settings;
use fi_lobby::routes::agent::{agent_message, parse_agents};
use fi_lobby::{App, router};
use fi_protocol::seat as st;
use fi_registry::Registry;
use http_body_util::BodyExt;
use serde_json::{Value, json};
use std::net::SocketAddr;
use std::sync::Arc;
use tower::ServiceExt;

const SCID: &str = "00000000-0000-0000-0000-0000000000aa";
const VM: &str = "local-mac";
const OFFICIAL: &str = "7f1c1d0e-0000-4000-8000-0000000000f1";
const ENGINE: &str = "203.0.113.7:5200";

fn agent_key() -> SigningKey {
    SigningKey::from_bytes(&[0x33; 32])
}

/// A service with one trusted agent (Official Lobbies with an engine endpoint).
fn agent_t() -> T {
    agent_t_with(common::settings())
}

fn agent_t_with(settings: Settings) -> T {
    let clock = Arc::new(FakeClock::new(T0));
    let hosts = json!([{"vmId": VM, "publicKey": b64(agent_key().verifying_key().as_bytes()),
        "endpoint": ENGINE, "name": "Official", "maxWorlds": 4}])
    .to_string();
    let settings = Settings {
        agents: parse_agents(&hosts).unwrap(),
        ..settings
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

/// One call of the trusted agent.
async fn agent(t: &T, method: Method, path: &str, body: Value) -> (StatusCode, Value) {
    let bytes = serde_json::to_vec(&body).unwrap();
    let secs = (t.clock.now_ms() / 1000).to_string();
    let sig = b64(&agent_key()
        .sign(&agent_message(method.as_str(), path, &secs, &bytes))
        .to_bytes());
    let mut req = Request::builder()
        .method(method)
        .uri(path)
        .header("fi-world-agent", format!("v1 {VM} {secs} {sig}"))
        .header("content-type", "application/json")
        .body(Body::from(bytes))
        .unwrap();
    req.extensions_mut().insert(ConnectInfo(
        "203.0.113.7:40000".parse::<SocketAddr>().unwrap(),
    ));
    let res = t.router.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

async fn open_official(t: &T, id: &str, activity: &str) {
    let (s, v) = agent(
        t,
        Method::PUT,
        &format!("/vm/v1/agent/lobbies/{id}"),
        json!({"game": "fh2", "activity": activity, "maxPlayers": 8}),
    )
    .await;
    assert!(s == StatusCode::CREATED || s == StatusCode::OK, "{s} {v}");
}

async fn announce(t: &T, id: &str, peers: &[&str]) -> (StatusCode, Value) {
    agent(
        t,
        Method::POST,
        &format!("/vm/v1/agent/lobbies/{id}/announce"),
        json!({"peers": peers}),
    )
    .await
}

/// One free-roam request of `token` as the game plane sends it (the hub's in-process handlers).
async fn fwd(
    t: &T,
    token: &str,
    method: Method,
    host: &str,
    path: &str,
    body: Value,
) -> StatusCode {
    let mut req = Request::builder()
        .method(method)
        .uri(format!("/vm/v1/freeroam/{host}{path}"))
        .header("authorization", format!("Bearer {token}"))
        .body(Body::from(serde_json::to_vec(&body).unwrap()))
        .unwrap();
    req.extensions_mut().insert(ConnectInfo(
        "198.51.100.9:40000".parse::<SocketAddr>().unwrap(),
    ));
    t.router.clone().oneshot(req).await.unwrap().status()
}

/// The game's "go online": its FreeRoam ticket session, then the ticket (§15.6).
async fn go_online(t: &T, token: &str, name: &str) {
    let s = fwd(
        t,
        token,
        Method::PUT,
        "sessiondirectory",
        &format!("/serviceconfigs/{SCID}/sessiontemplates/defaultTemplate_qos/sessions/{name}"),
        json!({"properties": {"system": {"matchmaking": {"targetSessionConstants":
            {"custom": {"k": 1}}}}}}),
    )
    .await;
    assert_eq!(s, StatusCode::CREATED);
    let s = fwd(
        t,
        token,
        Method::POST,
        "momatch",
        &format!("/serviceconfigs/{SCID}/hoppers/FreeRoam_qos"),
        json!({"ticketSessionRef": {"scid": SCID, "templateName": "defaultTemplate_qos",
            "name": name}, "ticketAttributes": {}}),
    )
    .await;
    assert_eq!(s, StatusCode::OK);
}

/// A request with exactly these headers (no harness defaults).
async fn raw(t: &T, method: Method, path: &str, headers: &[(&str, &str)]) -> (StatusCode, Value) {
    let mut b = Request::builder().method(method).uri(path);
    for (k, v) in headers {
        b = b.header(*k, *v);
    }
    let mut req = b.body(Body::empty()).unwrap();
    req.extensions_mut().insert(ConnectInfo(
        "198.51.100.1:40000".parse::<SocketAddr>().unwrap(),
    ));
    let res = t.router.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

fn roster(v: &Value) -> fi_protocol::seat::LobbyRoster {
    serde_json::from_value(v.clone()).unwrap_or_else(|e| panic!("{e}: {v}"))
}

/// §5.3 + §15.4 + §15.6: the seat the game's own matchmaking placed is on the roster with what
/// the hook needs, the same grant the engine admits; the roster long-poll wakes at placement.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_roster_carries_the_seat_the_games_matchmaking_placed() {
    let t = Arc::new(agent_t());
    open_official(&t, OFFICIAL, "freeroam").await;
    let me = t.register("Rider", 1, "198.51.100.1").await;
    let rider = me["token"].as_str().unwrap().to_owned();
    let rider_xuid = me["xuid"].as_str().unwrap().to_owned();
    let v = t.get("/seat/v1/lobby", &rider).await.1;
    let r = roster(&v);
    assert!(!r.in_lobby && r.seat.is_none() && r.ended.is_none(), "{v}");
    // Placement wakes a held roster poll.
    let poll = {
        let (t, rider) = (t.clone(), rider.clone());
        let c = r.cursor;
        tokio::spawn(async move { t.get(&format!("/seat/v1/lobby?since={c}"), &rider).await })
    };
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    assert!(!poll.is_finished());
    go_online(&t, &rider, "tk").await;
    let (s, v) = tokio::time::timeout(std::time::Duration::from_secs(5), poll)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(s, StatusCode::OK);
    let r = roster(&v);
    assert!(r.in_lobby, "{v}");
    assert_eq!(r.lobby_id.as_deref(), Some(OFFICIAL));
    assert_eq!(
        (r.kind.as_deref(), r.activity.as_deref(), r.capacity),
        (Some("open"), Some("freeroam"), Some(8))
    );
    assert!(r.name.is_none() && r.leader.is_none());
    let seat = r.seat.clone().expect("the caller's seat");
    assert_eq!(
        (
            seat.lobby_id.as_str(),
            seat.game.as_str(),
            seat.kind.as_str()
        ),
        (OFFICIAL, "fh2", "open")
    );
    assert_eq!(
        (seat.activity.as_str(), seat.state.as_str()),
        ("freeroam", "reserved")
    );
    assert_eq!(
        seat.host_xuid,
        lobby_engine::core::fiup::official_host_tag(VM).to_string()
    );
    assert_eq!(
        fi_auth::b64::std_decode(&seat.udp_key).map(|k| k.len()),
        Some(32)
    );
    assert!(
        seat.udp_endpoint.ends_with(":8140"),
        "{}",
        seat.udp_endpoint
    );
    assert!(seat.expires_at.unwrap() > T0 / 1000);
    assert!(
        !format!("{seat:?}").contains(&seat.udp_key),
        "Debug redacts udpKey"
    );
    // The grant and key are the ones the engine gets on the agent's admission push.
    let (_, a) = announce(&t, OFFICIAL, &[]).await;
    let punch = &a["punches"][0];
    assert_eq!(punch["grantId"], seat.grant_id.as_str());
    assert_eq!(punch["relay"]["udpProof"]["key"], seat.udp_key.as_str());
    // The roster carries the player itself, with its fh2 xuid (CR-S176).
    assert_eq!(
        v["players"],
        json!([{"gamertag": "Rider", "xuid": rider_xuid, "isYou": true,
            "friendState": "none"}])
    );
    // Once the engine lists the player, the seat is seated and has no expiry.
    let (s, _) = announce(&t, OFFICIAL, &[&rider_xuid]).await;
    assert_eq!(s, StatusCode::OK);
    let r = roster(&t.get("/seat/v1/lobby", &rider).await.1);
    let seat = r.seat.unwrap();
    assert_eq!(seat.state, "seated");
    assert!(seat.expires_at.is_none());
}

/// M1-LIVE finding 1: a reservation that expires unused ends (`ended.reason: expired`), and the
/// game's next "go online" places the player again with a new grant and key: the roster always
/// carries the newest one.
#[tokio::test]
async fn the_roster_follows_the_newest_grant_after_a_reservation_expiry() {
    let t = agent_t();
    open_official(&t, OFFICIAL, "freeroam").await;
    let rider = t.player("Rider", 1).await;
    go_online(&t, &rider, "tk").await;
    let first = roster(&t.get("/seat/v1/lobby", &rider).await.1)
        .seat
        .unwrap();
    let expires = first.expires_at.unwrap();
    // Keep the lobby alive (45 s TTL) and the presence (90 s) while the reservation runs out.
    let mut now = T0 / 1000;
    while now <= expires {
        t.advance(20);
        now += 20;
        announce(&t, OFFICIAL, &[]).await;
        t.get("/seat/v1/friends", &rider).await;
    }
    let v = t.get("/seat/v1/lobby", &rider).await.1;
    let r = roster(&v);
    assert!(!r.in_lobby && r.seat.is_none(), "{v}");
    let ended = r.ended.expect("the expired seat");
    assert_eq!(
        (ended.lobby_id.as_str(), ended.reason.as_str()),
        (OFFICIAL, "expired")
    );
    go_online(&t, &rider, "tk2").await;
    let second = roster(&t.get("/seat/v1/lobby", &rider).await.1)
        .seat
        .unwrap();
    assert_eq!(second.lobby_id, OFFICIAL);
    assert_ne!(second.grant_id, first.grant_id, "a new grant");
    assert_ne!(second.udp_key, first.udp_key, "a new key");
    let (_, a) = announce(&t, OFFICIAL, &[]).await;
    let ids: Vec<&str> = a["punches"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["grantId"].as_str().unwrap())
        .collect();
    assert_eq!(
        ids,
        [second.grant_id.as_str()],
        "the engine admits only the newest"
    );
    // `ended` is gone once a seat is held again.
    assert!(
        roster(&t.get("/seat/v1/lobby", &rider).await.1)
            .ended
            .is_none()
    );
}

/// §1: the roster is game-scoped (400 `GAME_REQUIRED`, 400 `GAME_INVALID`, 409
/// `GAME_NOT_SERVED`), and needs the presence (401).
#[tokio::test]
async fn the_roster_needs_the_game_header() {
    let t = agent_t();
    let rider = t.player("Rider", 1).await;
    let bearer = format!("Bearer {rider}");
    let (s, v) = raw(
        &t,
        Method::GET,
        "/seat/v1/lobby",
        &[("authorization", &bearer)],
    )
    .await;
    assert_eq!(
        (s, v["error"]["code"].as_str()),
        (StatusCode::BAD_REQUEST, Some("GAME_REQUIRED"))
    );
    let (s, v) = raw(
        &t,
        Method::GET,
        "/seat/v1/lobby",
        &[("authorization", &bearer), ("x-fi-game", "gta5")],
    )
    .await;
    assert_eq!(
        (s, v["error"]["code"].as_str()),
        (StatusCode::BAD_REQUEST, Some("GAME_INVALID"))
    );
    let (s, v) = raw(
        &t,
        Method::GET,
        "/seat/v1/lobby",
        &[("authorization", &bearer), ("x-fi-game", "fh3")],
    )
    .await;
    assert_eq!(
        (s, v["error"]["code"].as_str()),
        (StatusCode::CONFLICT, Some("GAME_NOT_SERVED"))
    );
    let (s, v) = raw(&t, Method::GET, "/seat/v1/lobby", &[("x-fi-game", "fh2")]).await;
    assert_eq!(
        (s, v["error"]["code"].as_str()),
        (StatusCode::UNAUTHORIZED, Some("PRESENCE_NOT_FOUND"))
    );
    let (s, v) = raw(
        &t,
        Method::GET,
        "/seat/v1/lobby",
        &[("authorization", &bearer), ("x-fi-game", "fh2")],
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v.get("seat"), None);
}

// ---- increments 2-4: lobby routes and invites ---------------------------------------------------

const SPARE: &str = "7f1c1d0e-0000-4000-8000-0000000000f2";
const CARMEET: &str = "7f1c1d0e-0000-4000-8000-0000000000f3";

async fn open_sized(t: &T, id: &str, activity: &str, seats: u32) {
    let (s, v) = agent(
        t,
        Method::PUT,
        &format!("/vm/v1/agent/lobbies/{id}"),
        json!({"game": "fh2", "activity": activity, "maxPlayers": seats}),
    )
    .await;
    assert!(s == StatusCode::CREATED || s == StatusCode::OK, "{s} {v}");
}

/// A signed-in player with a seated fh2 game session.
#[derive(Clone)]
struct P {
    token: String,
    session: String,
    key: String,
    xuid: String,
}

async fn seated(t: &T, name: &str, device: u8) -> P {
    let ip = format!("198.51.100.{device}");
    let me = t.register(name, device, &ip).await;
    let token = me["token"].as_str().unwrap().to_owned();
    let xuid = me["xuid"].as_str().unwrap().to_owned();
    let (s, v) = t
        .call(
            Method::POST,
            "/seat/v1/sessions",
            None,
            &ip,
            Some(common::identity(name)),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{v}");
    P {
        token,
        session: format!(
            "{} {}",
            v["sessionId"].as_str().unwrap(),
            v["sessionKey"].as_str().unwrap()
        ),
        key: name.to_lowercase(),
        xuid,
    }
}

/// Advances `secs` in 20 s steps, keeping the lobbies announced (each with the players the engine
/// lists: their seats seated, never released), the presences and the game sessions heard.
async fn keep_peers(t: &T, lobbies: &[(&str, Vec<&P>)], players: &[&P], secs: i64) {
    let mut left = secs;
    while left > 0 {
        let step = left.min(20);
        t.advance(step);
        left -= step;
        for (l, peers) in lobbies {
            let xuids: Vec<&str> = peers.iter().map(|p| p.xuid.as_str()).collect();
            announce(t, l, &xuids).await;
        }
        for p in players {
            t.get("/seat/v1/friends", &p.token).await;
            let (id, key) = p.session.split_once(' ').unwrap();
            let (s, _) = raw(
                t,
                Method::GET,
                &format!("/seat/v1/sessions/{id}"),
                &[
                    ("authorization", &format!("Bearer {key}")),
                    ("x-fi-game", "fh2"),
                ],
            )
            .await;
            assert_eq!(s, StatusCode::OK);
        }
    }
}

fn code(v: &Value) -> &str {
    v["error"]["code"].as_str().unwrap_or("")
}

/// §15.1, §15.2: the open list, joining an open lobby (idempotent), and its refusals.
#[tokio::test]
async fn open_lobbies_are_listed_and_joined() {
    let t = agent_t_with(Settings {
        games: vec!["fh2".into(), "fm5".into()],
        ..common::settings()
    });
    open_sized(&t, CARMEET, "carmeet", 8).await;
    open_sized(&t, OFFICIAL, "freeroam", 2).await;
    let a = seated(&t, "Alpha", 1).await;
    let (s, v) = t.get("/seat/v1/lobbies", &a.token).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let list: st::LobbyList = serde_json::from_value(v.clone()).unwrap();
    let ids: Vec<(&str, &str)> = list
        .lobbies
        .iter()
        .map(|l| (l.lobby_id.as_str(), l.activity.as_str()))
        .collect();
    assert_eq!(
        ids,
        [(OFFICIAL, "freeroam"), (CARMEET, "carmeet")],
        "by activity"
    );
    assert_eq!(list.lobbies[0].kind, "open");
    assert!(list.lobbies[0].leader.is_none() && list.lobbies[0].who_can_join.is_none());
    // A name without a seated game session gets no seat.
    let lone = t.player("Lone", 9).await;
    let (s, v) = t
        .post(
            &format!("/seat/v1/lobbies/{OFFICIAL}/join"),
            &lone,
            json!({}),
        )
        .await;
    assert_eq!((s, code(&v)), (StatusCode::CONFLICT, "SESSION_REQUIRED"));
    let (s, v) = t
        .post(
            "/seat/v1/lobbies/7f1c1d0e-0000-4000-8000-00000000dead/join",
            &a.token,
            json!({}),
        )
        .await;
    assert_eq!((s, code(&v)), (StatusCode::NOT_FOUND, "LOBBY_NOT_FOUND"));
    let bearer = format!("Bearer {}", a.token);
    let (s, v) = raw(
        &t,
        Method::POST,
        &format!("/seat/v1/lobbies/{OFFICIAL}/join"),
        &[("authorization", &bearer), ("x-fi-game", "fm5")],
    )
    .await;
    assert_eq!((s, code(&v)), (StatusCode::CONFLICT, "GAME_MISMATCH"));
    let (s, v) = t
        .post(
            &format!("/seat/v1/lobbies/{OFFICIAL}/join"),
            &a.token,
            json!({}),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let seat: st::SeatAnswer = serde_json::from_value(v).unwrap();
    assert_eq!(
        (seat.seat.state.as_str(), seat.seat.kind.as_str()),
        ("reserved", "open")
    );
    let held = seat.seat.expires_at.unwrap() - t.clock.now_ms() / 1000;
    assert_eq!(held, st::SEAT_HOLD_SECS as i64, "§15.4: 120 s to connect");
    let (_, again) = t
        .post(
            &format!("/seat/v1/lobbies/{OFFICIAL}/join"),
            &a.token,
            json!({}),
        )
        .await;
    assert_eq!(
        again["seat"]["grantId"],
        seat.seat.grant_id.as_str(),
        "idempotent"
    );
    // The engine admits that grant; the roster carries it.
    let (_, ann) = announce(&t, OFFICIAL, &[]).await;
    assert_eq!(ann["punches"][0]["grantId"], seat.seat.grant_id.as_str());
    assert_eq!(ann["private"], false);
    let b = seated(&t, "Bravo", 2).await;
    t.post(
        &format!("/seat/v1/lobbies/{OFFICIAL}/join"),
        &b.token,
        json!({}),
    )
    .await;
    let c = seated(&t, "Charlie", 3).await;
    let (s, v) = t
        .post(
            &format!("/seat/v1/lobbies/{OFFICIAL}/join"),
            &c.token,
            json!({}),
        )
        .await;
    assert_eq!((s, code(&v)), (StatusCode::CONFLICT, "LOBBY_FULL"));
    let v = t.get("/seat/v1/lobbies", &c.token).await.1;
    assert_eq!(v["lobbies"][0]["players"], 2, "full lobbies stay listed");
    // Leave (idempotent), and a new seat ends the old one.
    let (s, _) = t.delete("/seat/v1/lobby", &b.token).await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    let (s, _) = t.delete("/seat/v1/lobby", &b.token).await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    let r = roster(&t.get("/seat/v1/lobby", &b.token).await.1);
    assert_eq!(r.ended.unwrap().reason, "left");
    t.post(
        &format!("/seat/v1/lobbies/{CARMEET}/join"),
        &a.token,
        json!({}),
    )
    .await;
    let r = roster(&t.get("/seat/v1/lobby", &a.token).await.1);
    assert_eq!(r.lobby_id.as_deref(), Some(CARMEET));
    // Ending the game session ends the lobby seat.
    let (id, key) = a.session.split_once(' ').unwrap();
    let (s, _) = raw(
        &t,
        Method::DELETE,
        &format!("/seat/v1/sessions/{id}"),
        &[
            ("authorization", &format!("Bearer {key}")),
            ("x-fi-game", "fh2"),
        ],
    )
    .await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    let r = roster(&t.get("/seat/v1/lobby", &a.token).await.1);
    assert!(!r.in_lobby);
    assert_eq!(r.ended.unwrap().reason, "left");
}

/// §14, §15.3, §15.5, §16.4: a private lobby on an engine spare, asks, the leader's answer,
/// `whoCanJoin`, kick and bar, and the leader change.
#[tokio::test]
async fn private_lobby_ask_accept_kick_and_leader_change() {
    let t = agent_t();
    open_sized(&t, OFFICIAL, "freeroam", 8).await;
    let lead = seated(&t, "Leader", 1).await;
    let pal = seated(&t, "Pal", 2).await;
    let other = seated(&t, "Other", 3).await;
    let late = seated(&t, "Late", 4).await;
    t.befriend("Leader", "Pal");
    t.befriend("Leader", "Late");
    // A create needs a seated game session.
    let lone = t.player("Lone", 9).await;
    let (s, v) = t.post("/seat/v1/lobbies", &lone, json!({})).await;
    assert_eq!((s, code(&v)), (StatusCode::CONFLICT, "SESSION_REQUIRED"));
    let (s, v) = t
        .post(
            "/seat/v1/lobbies",
            &lead.token,
            json!({"name": "x".repeat(33)}),
        )
        .await;
    assert_eq!((s, code(&v)), (StatusCode::BAD_REQUEST, "REQUEST_INVALID"));
    let (s, v) = t
        .post("/seat/v1/lobbies", &lead.token, json!({"capacity": 13}))
        .await;
    assert_eq!((s, code(&v)), (StatusCode::BAD_REQUEST, "REQUEST_INVALID"));
    let (s, v) = t
        .post("/seat/v1/lobbies", &lead.token, json!({"mode": "x"}))
        .await;
    assert_eq!(
        (s, code(&v)),
        (StatusCode::UNPROCESSABLE_ENTITY, "REQUEST_INVALID")
    );
    let (s, v) = t
        .post(
            "/seat/v1/lobbies",
            &lead.token,
            json!({"name": "Sunday", "capacity": 3}),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{v}");
    let made: st::LobbyCreated = serde_json::from_value(v).unwrap();
    let id = made.lobby.lobby_id.clone();
    assert_eq!(id, OFFICIAL, "the spare is promoted");
    assert_eq!(
        (
            made.lobby.kind.as_str(),
            made.lobby.leader.as_deref(),
            made.lobby.capacity
        ),
        ("private", Some("Leader"), 3)
    );
    assert_eq!(made.lobby.who_can_join.as_deref(), Some("friends"));
    assert_eq!(made.seat.lobby_id, id);
    // CR-S166: the roster shows the current `whoCanJoin` of a private lobby.
    let r = roster(&t.get("/seat/v1/lobby", &lead.token).await.1);
    assert_eq!(r.who_can_join.as_deref(), Some("friends"));
    // The agent hears it is private (it keeps another spare); the open list hides it.
    let (_, ann) = announce(&t, OFFICIAL, &[]).await;
    assert_eq!(ann["private"], true);
    assert_eq!(
        t.get("/seat/v1/lobbies", &pal.token).await.1["lobbies"],
        json!([])
    );
    let (_, status) = t
        .call(Method::GET, "/seat/v1/status", None, "198.51.100.1", None)
        .await;
    assert_eq!(status["lobbies"], json!({"fh2-private": 1}));
    // No empty spare yet, below the ceiling: 503 (the placement opens the next one).
    let (s, v) = t.post("/seat/v1/lobbies", &other.token, json!({})).await;
    assert_eq!(
        (s, code(&v)),
        (StatusCode::SERVICE_UNAVAILABLE, "SERVICE_UNAVAILABLE")
    );
    // At the agent's ceiling (maxWorlds 4, both kinds): 409 LOBBY_LIMIT.
    for (i, a) in ["carmeet", "roadtrip", "carmeet"].into_iter().enumerate() {
        open_sized(&t, &format!("7f1c1d0e-0000-4000-8000-0000000001a{i}"), a, 8).await;
    }
    let (s, v) = t.post("/seat/v1/lobbies", &other.token, json!({})).await;
    assert_eq!((s, code(&v)), (StatusCode::CONFLICT, "LOBBY_LIMIT"));
    // The leader's friend sees it as joinable by request; a stranger does not.
    let l = t.get("/seat/v1/friends", &pal.token).await.1;
    assert_eq!(
        l["friends"][0]["lobby"],
        json!({"lobbyId": id, "game": "fh2", "kind": "private", "activity": "freeroam",
            "joinable": "request"})
    );
    let join = format!("/seat/v1/lobbies/{id}/join");
    let (s, v) = t.post(&join, &lead.token, json!({})).await;
    assert_eq!((s, code(&v)), (StatusCode::CONFLICT, "OWN_LOBBY"));
    let (s, v) = t.post(&join, &other.token, json!({})).await;
    assert_eq!((s, code(&v)), (StatusCode::FORBIDDEN, "FRIENDS_ONLY"));
    // Pal asks (202), asks again (409), the leader's inbox lists it.
    let (s, v) = t.post(&join, &pal.token, json!({})).await;
    assert_eq!(s, StatusCode::ACCEPTED, "{v}");
    let ask: st::JoinAsked = serde_json::from_value(v).unwrap();
    assert_eq!(
        (ask.request.from.as_str(), ask.request.lobby_id.as_str()),
        ("Pal", id.as_str())
    );
    let ttl = ask.request.expires_at - ask.request.generated_at;
    assert_eq!(ttl, st::REQUEST_TTL_SECS as i64);
    let (s, v) = t.post(&join, &pal.token, json!({})).await;
    assert_eq!((s, code(&v)), (StatusCode::CONFLICT, "REQUEST_OPEN"));
    let inbox: st::InviteInbox =
        serde_json::from_value(t.get("/seat/v1/invites", &lead.token).await.1).unwrap();
    assert_eq!(inbox.requests.len(), 1);
    assert_eq!(inbox.requests[0].request_id, ask.request.request_id);
    // Only the leader answers; an unknown id is gone.
    let answer = format!("/seat/v1/lobby/requests/{}", ask.request.request_id);
    let (s, v) = t.post(&answer, &pal.token, json!({"allow": true})).await;
    assert_eq!((s, code(&v)), (StatusCode::FORBIDDEN, "NOT_LEADER"));
    let (s, v) = t
        .post(
            "/seat/v1/lobby/requests/nope",
            &lead.token,
            json!({"allow": true}),
        )
        .await;
    assert_eq!((s, code(&v)), (StatusCode::NOT_FOUND, "REQUEST_GONE"));
    let (s, _) = t.post(&answer, &lead.token, json!({"allow": true})).await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    let inbox: st::InviteInbox =
        serde_json::from_value(t.get("/seat/v1/invites", &pal.token).await.1).unwrap();
    assert_eq!(inbox.incoming.len(), 1);
    let allowed = &inbox.incoming[0];
    assert_eq!(
        (allowed.kind.as_str(), allowed.from.as_str()),
        ("allowed", "Leader")
    );
    assert_eq!(
        allowed.expires_at - allowed.generated_at,
        st::ALLOWED_TTL_SECS as i64
    );
    // Pal's join now takes the seat.
    let (s, v) = t.post(&join, &pal.token, json!({})).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let (s, v) = t.post(&join, &pal.token, json!({})).await;
    assert_eq!((s, code(&v)), (StatusCode::CONFLICT, "IN_LOBBY"));
    let r = roster(&t.get("/seat/v1/lobby", &pal.token).await.1);
    assert_eq!(
        (r.kind.as_deref(), r.leader.as_deref()),
        (Some("private"), Some("Leader"))
    );
    assert_eq!(r.name.as_deref(), Some("Sunday"));
    let names: Vec<&str> = r.players.iter().map(|p| p.gamertag.as_str()).collect();
    assert_eq!(names, ["Leader", "Pal"]);
    // PATCH: leader only; `invited` refuses new asks.
    let (s, v) = t
        .call(
            Method::PATCH,
            "/seat/v1/lobby",
            Some(&pal.token),
            "198.51.100.2",
            Some(json!({"whoCanJoin": "invited"})),
        )
        .await;
    assert_eq!((s, code(&v)), (StatusCode::FORBIDDEN, "NOT_LEADER"));
    let (s, v) = t
        .call(
            Method::PATCH,
            "/seat/v1/lobby",
            Some(&lead.token),
            "198.51.100.1",
            Some(json!({"whoCanJoin": "invited", "name": "Monday"})),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["lobby"]["whoCanJoin"], "invited");
    assert_eq!(v["lobby"]["name"], "Monday");
    let r = roster(&t.get("/seat/v1/lobby", &lead.token).await.1);
    assert_eq!(r.who_can_join.as_deref(), Some("invited"));
    let r = roster(&t.get("/seat/v1/lobby", &pal.token).await.1);
    assert_eq!(
        r.who_can_join.as_deref(),
        Some("invited"),
        "every member sees it"
    );
    let (s, v) = t.post(&join, &late.token, json!({})).await;
    assert_eq!((s, code(&v)), (StatusCode::FORBIDDEN, "INVITE_ONLY"));
    t.call(
        Method::PATCH,
        "/seat/v1/lobby",
        Some(&lead.token),
        "198.51.100.1",
        Some(json!({"whoCanJoin": "friends"})),
    )
    .await;
    // Kick: leader only, a member only; the kicked player is barred.
    let (s, v) = t.delete("/seat/v1/lobby/players/Leader", &pal.token).await;
    assert_eq!((s, code(&v)), (StatusCode::FORBIDDEN, "NOT_LEADER"));
    let (s, v) = t.delete("/seat/v1/lobby/players/Other", &lead.token).await;
    assert_eq!((s, code(&v)), (StatusCode::NOT_FOUND, "LOBBY_NOT_FOUND"));
    let (s, _) = t.delete("/seat/v1/lobby/players/pal", &lead.token).await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    let r = roster(&t.get("/seat/v1/lobby", &pal.token).await.1);
    assert!(!r.in_lobby);
    let e = r.ended.unwrap();
    assert_eq!(
        (e.reason.as_str(), e.by.as_deref()),
        ("kicked", Some("leader"))
    );
    let (_, ann) = announce(&t, OFFICIAL, &[]).await;
    assert!(
        ann["punches"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p["kicked"] == true),
        "the engine drops the kicked grant: {ann}"
    );
    let (s, v) = t.post(&join, &pal.token, json!({})).await;
    assert_eq!((s, code(&v)), (StatusCode::FORBIDDEN, "BARRED"));
    // Late asks and is let in; then the leader leaves: Late leads.
    let (_, v) = t.post(&join, &late.token, json!({})).await;
    let rid = v["request"]["requestId"].as_str().unwrap().to_owned();
    t.post(
        &format!("/seat/v1/lobby/requests/{rid}"),
        &lead.token,
        json!({"allow": true}),
    )
    .await;
    let (s, _) = t.post(&join, &late.token, json!({})).await;
    assert_eq!(s, StatusCode::OK);
    let (s, _) = t.delete("/seat/v1/lobby", &lead.token).await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    let r = roster(&t.get("/seat/v1/lobby", &late.token).await.1);
    assert_eq!(r.leader.as_deref(), Some("Late"));
    assert_eq!(r.players.len(), 1);
    // The last member leaving ends the lobby (the agent then closes its world).
    t.delete("/seat/v1/lobby", &late.token).await;
    assert_eq!(announce(&t, OFFICIAL, &[]).await.0, StatusCode::NOT_FOUND);
}

/// §16: invites, the inbox long-poll, accept and decline, and their codes.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn invites_into_a_private_lobby() {
    let t = Arc::new(agent_t());
    open_sized(&t, OFFICIAL, "freeroam", 8).await;
    open_sized(&t, SPARE, "freeroam", 8).await;
    let lead = seated(&t, "Leader", 1).await;
    let pal = seated(&t, "Pal", 2).await;
    let stranger = seated(&t, "Stranger", 3).await;
    let gone = seated(&t, "Gone", 4).await;
    t.befriend("Leader", "Pal");
    t.befriend("Leader", "Gone");
    // No seat yet: NO_LOBBY.
    let (s, v) = t
        .post("/seat/v1/invites", &lead.token, json!({"name": "Pal"}))
        .await;
    assert_eq!((s, code(&v)), (StatusCode::CONFLICT, "NO_LOBBY"));
    let (_, made) = t
        .post(
            "/seat/v1/lobbies",
            &lead.token,
            json!({"whoCanJoin": "invited",
        "capacity": 3}),
        )
        .await;
    let id = made["lobby"]["lobbyId"].as_str().unwrap().to_owned();
    let (s, v) = t
        .post("/seat/v1/invites", &lead.token, json!({"name": "Stranger"}))
        .await;
    assert_eq!((s, code(&v)), (StatusCode::NOT_FOUND, "NOT_FRIEND"));
    let (s, v) = t
        .post("/seat/v1/invites", &lead.token, json!({"name": "Nobody"}))
        .await;
    assert_eq!((s, code(&v)), (StatusCode::NOT_FOUND, "NOT_FRIEND"));
    // A friend who is not here is invited all the same, and the sender's launcher tells them
    // elsewhere; so is one who never played here. Neither takes a place (3: the leader, and two).
    t.delete("/seat/v1/presence", &gone.token).await;
    t.befriend("Leader", "Newcomer");
    let mut away = Vec::new();
    for name in ["gone", "newcomer"] {
        let (s, v) = t
            .post("/seat/v1/invites", &lead.token, json!({"name": name}))
            .await;
        assert_eq!(
            (s, &v["invite"]["away"]),
            (StatusCode::CREATED, &json!(true))
        );
        let i: st::Invite = serde_json::from_value(v["invite"].clone()).unwrap();
        assert_eq!(
            i.expires_at - i.generated_at,
            st::INVITE_WAITING_TTL_SECS as i64
        );
        away.push(i);
    }
    assert_eq!(away[1].to, "Newcomer");
    // Whoever has a profile here is a friend by the account, whatever the name: no longer friends,
    // no invite.
    let uids = [fi_test_identity::uid("Pal"), fi_test_identity::uid("Gone")];
    let app = &t.app;
    app.registry()
        .set_account_friends("leader", fi_test_identity::ISSUER, &uids[..1], app.now())
        .unwrap();
    let (s, v) = t
        .post("/seat/v1/invites", &lead.token, json!({"name": "Gone"}))
        .await;
    assert_eq!((s, code(&v)), (StatusCode::NOT_FOUND, "NOT_FRIEND"));
    // They come, and find it; nobody else can take it. The sender takes the other one back.
    let newcomer = seated(&t, "Newcomer", 7).await;
    let (_, v) = t.get("/seat/v1/invites", &newcomer.token).await;
    assert_eq!(v["incoming"][0]["inviteId"], away[1].invite_id.as_str());
    assert!(v["incoming"][0].get("away").is_none());
    let accept = format!("/seat/v1/invites/{}/accept", away[1].invite_id);
    let (s, _) = t.post(&accept, &stranger.token, json!({})).await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    let (s, v) = t.post(&accept, &newcomer.token, json!({})).await;
    assert_eq!((s, &v["seat"]["lobbyId"]), (StatusCode::OK, &json!(id)));
    t.delete("/seat/v1/lobby", &newcomer.token).await;
    let back = format!("/seat/v1/invites/{}/decline", away[0].invite_id);
    t.post(&back, &lead.token, json!({})).await;
    assert_eq!(
        t.get("/seat/v1/invites", &lead.token).await.1["sent"],
        json!([])
    );
    // Pal's inbox long-poll wakes on the invite.
    let poll = {
        let (t, tok) = (t.clone(), pal.token.clone());
        let c = t.get("/seat/v1/invites", &tok).await.1["cursor"]
            .as_u64()
            .unwrap();
        tokio::spawn(async move { t.get(&format!("/seat/v1/invites?since={c}"), &tok).await })
    };
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    assert!(!poll.is_finished());
    let (s, v) = t
        .post("/seat/v1/invites", &lead.token, json!({"name": "pal"}))
        .await;
    assert_eq!(s, StatusCode::CREATED, "{v}");
    let invite: st::InviteAnswer = serde_json::from_value(v).unwrap();
    let inv = invite.invite;
    assert_eq!(
        (
            inv.from.as_str(),
            inv.to.as_str(),
            inv.kind.as_str(),
            inv.lobby_kind.as_str()
        ),
        ("Leader", "Pal", "invite", "private")
    );
    assert_eq!(
        inv.expires_at - inv.generated_at,
        st::INVITE_TTL_SECS as i64
    );
    let (s, v) = tokio::time::timeout(std::time::Duration::from_secs(5), poll)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(s, StatusCode::OK);
    assert_eq!(v["incoming"][0]["inviteId"], inv.invite_id.as_str());
    // The same invite again: 200, the same id; the sender's `sent` lists it.
    let (s, v) = t
        .post("/seat/v1/invites", &lead.token, json!({"name": "Pal"}))
        .await;
    assert_eq!(
        (s, v["invite"]["inviteId"].as_str()),
        (StatusCode::OK, Some(inv.invite_id.as_str()))
    );
    assert_eq!(
        t.get("/seat/v1/invites", &lead.token).await.1["sent"][0]["to"],
        "Pal"
    );
    // Accept: a session is needed; unknown ids are not found; then the seat.
    let lone = t.player("Lone", 9).await;
    let (s, v) = t
        .post(
            &format!("/seat/v1/invites/{}/accept", inv.invite_id),
            &lone,
            json!({}),
        )
        .await;
    assert_eq!((s, code(&v)), (StatusCode::CONFLICT, "SESSION_REQUIRED"));
    let (s, v) = t
        .post(
            &format!("/seat/v1/invites/{}/accept", inv.invite_id),
            &stranger.token,
            json!({}),
        )
        .await;
    assert_eq!((s, code(&v)), (StatusCode::NOT_FOUND, "INVITE_NOT_FOUND"));
    let (s, v) = t
        .post(
            &format!("/seat/v1/invites/{}/accept", inv.invite_id),
            &pal.token,
            json!({}),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["seat"]["lobbyId"], id.as_str());
    // A member is IN_LOBBY; invites count against capacity (3: Leader, Pal, one invite).
    let (s, v) = t
        .post("/seat/v1/invites", &lead.token, json!({"name": "Pal"}))
        .await;
    assert_eq!((s, code(&v)), (StatusCode::CONFLICT, "IN_LOBBY"));
    let extra = seated(&t, "Extra", 5).await;
    let more = seated(&t, "More", 6).await;
    t.befriend("Leader", "Extra");
    t.befriend("Leader", "More");
    let (s, v) = t
        .post("/seat/v1/invites", &lead.token, json!({"name": "Extra"}))
        .await;
    assert_eq!(s, StatusCode::CREATED, "{v}");
    let extra_id = v["invite"]["inviteId"].as_str().unwrap().to_owned();
    let (s, v) = t
        .post("/seat/v1/invites", &lead.token, json!({"name": "More"}))
        .await;
    assert_eq!((s, code(&v)), (StatusCode::CONFLICT, "LOBBY_FULL"));
    // Only the leader invites into a private lobby.
    let (s, v) = t
        .post("/seat/v1/invites", &pal.token, json!({"name": "Leader"}))
        .await;
    assert_eq!((s, code(&v)), (StatusCode::FORBIDDEN, "NOT_LEADER"));
    // Decline: gone from both inboxes; idempotent.
    let (s, _) = t
        .post(
            &format!("/seat/v1/invites/{extra_id}/decline"),
            &extra.token,
            json!({}),
        )
        .await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    let (s, _) = t
        .post(
            &format!("/seat/v1/invites/{extra_id}/decline"),
            &extra.token,
            json!({}),
        )
        .await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    assert_eq!(
        t.get("/seat/v1/invites", &lead.token).await.1["sent"],
        json!([])
    );
    // An invite past its 120 s: INVITE_EXPIRED at accept (§16.3), even after the sweeps ran; it
    // left both inboxes and holds no place any more.
    let (_, v) = t
        .post("/seat/v1/invites", &lead.token, json!({"name": "More"}))
        .await;
    let more_id = v["invite"]["inviteId"].as_str().unwrap().to_owned();
    // The leader and Pal are in the engine's lobby (seated, no hold to run out).
    let other = if id == OFFICIAL { SPARE } else { OFFICIAL };
    let lobbies = [(id.as_str(), vec![&lead, &pal]), (other, Vec::new())];
    keep_peers(&t, &lobbies, &[&lead, &pal, &more], 140).await;
    let accept_more = |id: String| {
        let t = t.clone();
        let token = more.token.clone();
        async move {
            t.post(&format!("/seat/v1/invites/{id}/accept"), &token, json!({}))
                .await
        }
    };
    let (s, v) = accept_more(more_id.clone()).await;
    assert_eq!(
        (s, code(&v)),
        (StatusCode::CONFLICT, "INVITE_EXPIRED"),
        "{v}"
    );
    assert_eq!(
        t.get("/seat/v1/invites", &more.token).await.1["incoming"],
        json!([])
    );
    assert_eq!(
        t.get("/seat/v1/invites", &lead.token).await.1["sent"],
        json!([])
    );
    let (s, v) = t
        .post("/seat/v1/invites", &lead.token, json!({"name": "More"}))
        .await;
    assert_eq!(
        s,
        StatusCode::CREATED,
        "the expired one holds no place: {v}"
    );
    assert_ne!(v["invite"]["inviteId"].as_str(), Some(more_id.as_str()));
    // Long after: forgotten, INVITE_NOT_FOUND.
    keep_peers(&t, &lobbies, &[&lead, &pal, &more], 660).await;
    let (s, v) = accept_more(more_id).await;
    assert_eq!(
        (s, code(&v)),
        (StatusCode::NOT_FOUND, "INVITE_NOT_FOUND"),
        "{v}"
    );
}

/// §16.4's refusals: `whoCanJoin` changed (NOT_ALLOWED), the asker moved on (REQUEST_ELSEWHERE),
/// eight open asks (REQUEST_LIMIT) and eight pending invites (PENDING_LIMIT).
#[tokio::test]
async fn ask_and_invite_limits() {
    let t = agent_t();
    open_sized(&t, OFFICIAL, "freeroam", 12).await;
    open_sized(&t, SPARE, "freeroam", 12).await;
    let lead = seated(&t, "Leader", 1).await;
    let mut pals = Vec::new();
    for i in 0..9u8 {
        let name = format!("Pal{i}");
        let p = seated(&t, &name, 10 + i).await;
        t.befriend("Leader", &name);
        pals.push(p);
    }
    let (_, made) = t.post("/seat/v1/lobbies", &lead.token, json!({})).await;
    let id = made["lobby"]["lobbyId"].as_str().unwrap().to_owned();
    let join = format!("/seat/v1/lobbies/{id}/join");
    let mut asks = Vec::new();
    for p in &pals[..8] {
        let (s, v) = t.post(&join, &p.token, json!({})).await;
        assert_eq!(s, StatusCode::ACCEPTED, "{v}");
        asks.push(v["request"]["requestId"].as_str().unwrap().to_owned());
    }
    let (s, v) = t.post(&join, &pals[8].token, json!({})).await;
    assert_eq!((s, code(&v)), (StatusCode::CONFLICT, "REQUEST_LIMIT"));
    // Pal1 joins an open lobby meanwhile: its ask is elsewhere (the row stays).
    t.post(
        &format!("/seat/v1/lobbies/{SPARE}/join"),
        &pals[1].token,
        json!({}),
    )
    .await;
    let (s, v) = t
        .post(
            &format!("/seat/v1/lobby/requests/{}", asks[1]),
            &lead.token,
            json!({"allow": true}),
        )
        .await;
    assert_eq!((s, code(&v)), (StatusCode::CONFLICT, "REQUEST_ELSEWHERE"));
    // whoCanJoin turned to `invited`: an allow is refused.
    t.call(
        Method::PATCH,
        "/seat/v1/lobby",
        Some(&lead.token),
        "198.51.100.1",
        Some(json!({"whoCanJoin": "invited"})),
    )
    .await;
    let (s, v) = t
        .post(
            &format!("/seat/v1/lobby/requests/{}", asks[0]),
            &lead.token,
            json!({"allow": true}),
        )
        .await;
    assert_eq!((s, code(&v)), (StatusCode::CONFLICT, "NOT_ALLOWED"));
    // Declined: the ask goes.
    let (s, _) = t
        .post(
            &format!("/seat/v1/lobby/requests/{}", asks[0]),
            &lead.token,
            json!({"allow": false}),
        )
        .await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    let inbox = t.get("/seat/v1/invites", &lead.token).await.1;
    assert_eq!(inbox["requests"].as_array().unwrap().len(), 7);
    // Eight pending invites at most.
    for p in &pals[..8] {
        let name = format!("Pal{}", pals.iter().position(|x| x.key == p.key).unwrap());
        if name == "Pal1" {
            continue;
        }
        let (s, v) = t
            .post("/seat/v1/invites", &lead.token, json!({"name": name}))
            .await;
        assert_eq!(s, StatusCode::CREATED, "{name}: {v}");
    }
    let (s, v) = t
        .post("/seat/v1/invites", &lead.token, json!({"name": "Pal8"}))
        .await;
    assert_eq!(s, StatusCode::CREATED, "the eighth: {v}");
    let (s, v) = t
        .post("/seat/v1/invites", &lead.token, json!({"name": "Pal1"}))
        .await;
    assert_eq!((s, code(&v)), (StatusCode::CONFLICT, "PENDING_LIMIT"));
    // Expired invites (kept for their INVITE_EXPIRED answer) count toward neither the limit nor
    // the capacity.
    let mut everyone: Vec<&P> = pals.iter().collect();
    everyone.push(&lead);
    let other = if id == OFFICIAL { SPARE } else { OFFICIAL };
    let lobbies = [(id.as_str(), vec![&lead]), (other, Vec::new())];
    keep_peers(&t, &lobbies, &everyone, 140).await;
    let (s, v) = t
        .post("/seat/v1/invites", &lead.token, json!({"name": "Pal1"}))
        .await;
    assert_eq!(s, StatusCode::CREATED, "{v}");
}

/// CR-S166: an operator's kick shows `ended.by: "operator"`, a leader's kick `"leader"`, and any
/// other end (left, lobby_ended) carries no `by`; the open lobby's roster has no `whoCanJoin`.
#[tokio::test]
async fn ended_by_tells_an_operator_kick_from_a_leaders() {
    let t = agent_t();
    open_sized(&t, OFFICIAL, "freeroam", 8).await;
    let a = seated(&t, "Opa", 1).await;
    let b = seated(&t, "Opb", 2).await;
    let (s, v) = t
        .post(
            &format!("/seat/v1/lobbies/{OFFICIAL}/join"),
            &a.token,
            json!({}),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let (s, _) = t
        .post(
            &format!("/seat/v1/lobbies/{OFFICIAL}/join"),
            &b.token,
            json!({}),
        )
        .await;
    assert_eq!(s, StatusCode::OK);
    let r = roster(&t.get("/seat/v1/lobby", &a.token).await.1);
    assert!(
        r.in_lobby && r.who_can_join.is_none(),
        "open lobby: no whoCanJoin"
    );
    assert!(t.app.admin_kick("opa").unwrap());
    let r = roster(&t.get("/seat/v1/lobby", &a.token).await.1);
    let e = r.ended.unwrap();
    assert_eq!(
        (e.reason.as_str(), e.by.as_deref()),
        ("kicked", Some("operator"))
    );
    let v = t.get("/seat/v1/lobby", &a.token).await.1;
    assert_eq!(v["ended"]["by"], "operator");
    // The other member leaves: no `by`.
    t.delete("/seat/v1/lobby", &b.token).await;
    let v = t.get("/seat/v1/lobby", &b.token).await.1;
    assert_eq!(v["ended"]["reason"], "left");
    assert!(v["ended"].get("by").is_none(), "{v}");
}

/// `PUT /seat/v1/sessions/{id}/activity` as `p` (its session key), with `game` as `X-Fi-Game`:
/// the status, the body and `Retry-After`.
async fn report(t: &T, p: &P, game: &str, body: Value) -> (StatusCode, Value, Option<String>) {
    let (id, key) = p.session.split_once(' ').unwrap();
    let mut req = Request::builder()
        .method(Method::PUT)
        .uri(format!("/seat/v1/sessions/{id}/activity"))
        .header("authorization", format!("Bearer {key}"))
        .header("x-fi-game", game)
        .header("content-type", "application/json")
        .body(Body::from(serde_json::to_vec(&body).unwrap()))
        .unwrap();
    req.extensions_mut().insert(ConnectInfo(
        "198.51.100.9:40000".parse::<SocketAddr>().unwrap(),
    ));
    let res = t.router.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let retry = res
        .headers()
        .get("retry-after")
        .map(|v| v.to_str().unwrap().to_owned());
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    let v = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes).unwrap()
    };
    (status, v, retry)
}

/// The friend entry of `name` in `token`'s friends list, and the list's cursor.
async fn friend_row(t: &T, token: &str, name: &str) -> (Value, u64) {
    let (s, v) = t.get("/seat/v1/friends", token).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let row = v["friends"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["name"] == name)
        .cloned()
        .unwrap_or_else(|| panic!("{name} is not in the list: {v}"));
    (row, v["cursor"].as_u64().unwrap())
}

fn at(ms: i64) -> String {
    fi_protocol::instant::format_unix_ms(ms).unwrap()
}

/// SEAT_API.md §5.1 `playing`, §10.6 (CR-S173): what each friend is doing. The launcher's report
/// (memory only, one change per 2 s, the same mode a no-op), the lobby winning (open → its
/// activity, private → `private`), `lobby.game`, the refusals, and a lapse clearing the report.
#[tokio::test]
async fn friends_show_what_each_friend_is_doing() {
    const ROAD: &str = "7f1c1d0e-0000-4000-8000-0000000000f4";
    let t = agent_t();
    open_sized(&t, OFFICIAL, "freeroam", 8).await;
    open_sized(&t, ROAD, "roadtrip", 8).await;
    let ann = seated(&t, "Ann", 1).await;
    let bob = seated(&t, "Bob", 2).await;
    t.player("Cid", 3).await;
    let eve = seated(&t, "Eve", 4).await;
    t.befriend("Ann", "Bob");
    t.befriend("Ann", "Cid");

    // Seated, nothing reported: the game and when Bob started playing, no mode.
    let (row, c0) = friend_row(&t, &ann.token, "Bob").await;
    assert_eq!(row["state"], "playing");
    assert_eq!(row["playing"], json!({"game": "fh2", "since": at(T0)}));
    assert!(row.get("lobby").is_none());
    // Online without a session: no `playing`.
    let (row, _) = friend_row(&t, &ann.token, "Cid").await;
    assert_eq!(row["state"], "online");
    assert!(row.get("playing").is_none(), "{row}");

    // The refusals: the session as the heartbeat, then the body, then the mode.
    let (s, v, _) = report(&t, &bob, "fm5", json!({"mode": "solo"})).await;
    assert_eq!((s, code(&v)), (StatusCode::CONFLICT, "GAME_MISMATCH"));
    let wrong = P {
        session: format!(
            "{} {}",
            bob.session.split_once(' ').unwrap().0,
            "0".repeat(64)
        ),
        ..bob.clone()
    };
    let (s, v, _) = report(&t, &wrong, "fh2", json!({"mode": "solo"})).await;
    assert_eq!((s, code(&v)), (StatusCode::NOT_FOUND, "SESSION_NOT_FOUND"));
    let (s, v, _) = report(&t, &bob, "fh2", json!({"mode": "solo", "x": 1})).await;
    assert_eq!(
        (s, code(&v)),
        (StatusCode::UNPROCESSABLE_ENTITY, "REQUEST_INVALID")
    );
    let (s, v, _) = report(&t, &bob, "fh2", json!({"mode": "flying"})).await;
    assert_eq!((s, code(&v)), (StatusCode::BAD_REQUEST, "REQUEST_INVALID"));
    assert_eq!(v["error"]["message"], "invalid request: mode");
    assert_eq!(
        friend_row(&t, &ann.token, "Bob").await.1,
        c0,
        "nothing moved"
    );

    // A report: stored, the cursor moves, `since` is the report.
    t.advance(1);
    let (s, _, _) = report(&t, &bob, "fh2", json!({"mode": "solo"})).await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    let (row, c1) = friend_row(&t, &ann.token, "Bob").await;
    assert!(c1 > c0);
    assert_eq!(
        row["playing"],
        json!({"game": "fh2", "mode": "solo", "since": at(T0 + 1000)})
    );
    // The same mode again: a no-op 204 (no cursor move, no limit).
    let (s, _, _) = report(&t, &bob, "fh2", json!({"mode": "solo"})).await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    assert_eq!(friend_row(&t, &ann.token, "Bob").await.1, c1);
    // Another mode within 2 s: 429 with Retry-After; after 2 s it is taken.
    let (s, v, retry) = report(&t, &bob, "fh2", json!({"mode": "menus"})).await;
    assert_eq!(
        (s, code(&v)),
        (StatusCode::TOO_MANY_REQUESTS, "RATE_LIMITED")
    );
    assert_eq!(retry.as_deref(), Some("2"));
    t.advance(2);
    let (s, _, _) = report(&t, &bob, "fh2", json!({"mode": "menus"})).await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    let (row, _) = friend_row(&t, &ann.token, "Bob").await;
    assert_eq!(row["playing"]["mode"], "menus");

    // An open lobby wins with its activity; the ref carries the game.
    t.advance(1);
    let (s, v) = t
        .post(
            &format!("/seat/v1/lobbies/{ROAD}/join"),
            &bob.token,
            json!({}),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let (row, _) = friend_row(&t, &ann.token, "Bob").await;
    assert_eq!(
        row["playing"],
        json!({"game": "fh2", "mode": "roadtrip", "since": at(T0 + 4000)})
    );
    assert_eq!(
        row["lobby"],
        json!({"lobbyId": ROAD, "game": "fh2", "kind": "open", "activity": "roadtrip",
            "joinable": "open"})
    );
    // Leaving the lobby shows the last report again, with its own `since`.
    let (s, _) = t.delete("/seat/v1/lobby", &bob.token).await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    let (row, _) = friend_row(&t, &ann.token, "Bob").await;
    assert_eq!(
        row["playing"],
        json!({"game": "fh2", "mode": "menus", "since": at(T0 + 3000)})
    );
    // A private lobby: `private`, and Ann (the leader's friend) may ask.
    t.advance(1);
    let (s, v) = t.post("/seat/v1/lobbies", &bob.token, json!({})).await;
    assert_eq!(s, StatusCode::CREATED, "{v}");
    let (row, _) = friend_row(&t, &ann.token, "Bob").await;
    assert_eq!(
        row["playing"],
        json!({"game": "fh2", "mode": "private", "since": at(T0 + 5000)})
    );
    assert_eq!(row["lobby"]["joinable"], "request");
    // Eve is nobody's friend: her list shows nothing of Bob's.
    let (_, v) = t.get("/seat/v1/friends", &eve.token).await;
    assert_eq!(v["friends"], json!([]));
    // The roster carries no `playing` (gamertags and friend states only).
    let (_, r) = t.get("/seat/v1/lobby", &bob.token).await;
    assert!(r["players"][0].get("playing").is_none(), "{r}");

    // Bob leaves and goes silent: past 60 s his seat lapses (not playing, the report gone); his
    // next heartbeat seats him again without a mode.
    let (s, _) = t.delete("/seat/v1/lobby", &bob.token).await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    for _ in 0..4 {
        t.advance(16);
        t.get("/seat/v1/friends", &bob.token).await;
        t.get("/seat/v1/friends", &ann.token).await;
    }
    let (row, _) = friend_row(&t, &ann.token, "Bob").await;
    assert_eq!(row["state"], "online", "{row}");
    assert!(row.get("playing").is_none(), "{row}");
    let (id, key) = bob.session.split_once(' ').unwrap();
    let (s, _) = raw(
        &t,
        Method::GET,
        &format!("/seat/v1/sessions/{id}"),
        &[
            ("authorization", &format!("Bearer {key}")),
            ("x-fi-game", "fh2"),
        ],
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    let (row, _) = friend_row(&t, &ann.token, "Bob").await;
    assert_eq!(row["state"], "playing");
    assert_eq!(
        row["playing"],
        json!({"game": "fh2", "since": at(T0 + 5000 + 64_000)})
    );
}
