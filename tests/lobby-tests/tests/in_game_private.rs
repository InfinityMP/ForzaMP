//! SEAT_API.md v1.5 §15.7 (CR-S174; OD-254 "Lobbies through the game only"): a private lobby the
//! game itself creates. The server sees the game's own private session create on the game plane
//! (`App::game_freeroam`, the `X-Fi-Session` key of a seated game session) and, before it answers,
//! promotes an empty open spare into a private lobby led by the caller; the members read the
//! session, FM5's `DELETE …/members/me` and FH2's association teardown end the seat. Synthetic
//! names and requests only; Official Lobbies are opened by a signed test agent, as the M1 engine
//! agent child does.

mod common;

use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{HeaderMap, HeaderValue, Method, Request, StatusCode};
use axum::response::IntoResponse;
use common::{T, T0, b64, keys};
use ed25519_dalek::{Signer, SigningKey};
use fi_lobby::clock::{Clock, FakeClock};
use fi_lobby::config::Settings;
use fi_lobby::freeroam::doc;
use fi_lobby::routes::agent::{agent_message, parse_agents};
use fi_lobby::{App, router};
use fi_protocol::seat as st;
use fi_registry::Registry;
use http_body_util::BodyExt;
use serde_json::{Value, json};
use std::net::SocketAddr;
use std::sync::Arc;
use tower::ServiceExt;

const VM: &str = "local-mac";
const ENGINE: &str = "203.0.113.7:5200";
/// FH2 accepts any service config (FM5_LOBBIES.md §3).
const FH2_SCID: &str = "788f0100-a4bc-46c3-b19b-d1001a96545b";
const FH3_SCID: &str = "19020100-9575-4c2b-9916-3d664ce1dfab";
const FM5_SCID: &str = "a72e0e3d-ce31-4ae0-89b8-741c625ab197";
const OPEN: &str = "7f1c1d0e-0000-4000-8000-0000000001f1";
const SPARE: &str = "7f1c1d0e-0000-4000-8000-0000000001f2";
const RACE: &str = "7f1c1d0e-0000-4000-8000-0000000001f5";
/// The game names its private session with a fresh GUID (WORLDS_OFFICIAL.md §12.8a), case kept.
const SESSION: &str = "6A1F0C2E-7B1D-4F3A-9C2E-0D5B7E1A2C3F";

fn agent_key() -> SigningKey {
    SigningKey::from_bytes(&[0x33; 32])
}

fn agent_t() -> T {
    let clock = Arc::new(FakeClock::new(T0));
    let hosts = json!([{"vmId": VM, "publicKey": b64(agent_key().verifying_key().as_bytes()),
        "endpoint": ENGINE, "name": "Official", "maxWorlds": 4}])
    .to_string();
    let settings = Settings {
        agents: parse_agents(&hosts).unwrap(),
        games: vec!["fh2".into(), "fm5".into(), "fh3".into()],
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

async fn open(t: &T, id: &str, game: &str, activity: &str, seats: u32) {
    let (s, v) = agent(
        t,
        Method::PUT,
        &format!("/vm/v1/agent/lobbies/{id}"),
        json!({"game": game, "activity": activity, "maxPlayers": seats}),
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

/// A request with exactly these headers and an optional JSON body.
async fn raw(
    t: &T,
    method: Method,
    path: &str,
    headers: &[(&str, &str)],
    body: Option<Value>,
) -> (StatusCode, Value) {
    let mut b = Request::builder().method(method).uri(path);
    for (k, v) in headers {
        b = b.header(*k, *v);
    }
    let body = match body {
        Some(v) => {
            b = b.header("content-type", "application/json");
            Body::from(serde_json::to_vec(&v).unwrap())
        }
        None => Body::empty(),
    };
    let mut req = b.body(body).unwrap();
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

/// A signed-in player of `game` with a seated game session of it.
#[derive(Clone)]
struct P {
    name: String,
    game: &'static str,
    token: String,
    session_id: String,
    session_key: String,
    xuid: String,
}

impl P {
    /// A `/seat/v1` call of this player with its game in `X-Fi-Game`.
    async fn seat(
        &self,
        t: &T,
        method: Method,
        path: &str,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
        let bearer = format!("Bearer {}", self.token);
        raw(
            t,
            method,
            path,
            &[("authorization", &bearer), ("x-fi-game", self.game)],
            body,
        )
        .await
    }

    async fn roster(&self, t: &T) -> st::LobbyRoster {
        let (s, v) = self.seat(t, Method::GET, "/seat/v1/lobby", None).await;
        assert_eq!(s, StatusCode::OK, "{v}");
        serde_json::from_value(v.clone()).unwrap_or_else(|e| panic!("{e}: {v}"))
    }

    /// One game-plane free-roam request as the node dispatches it (SERVER.md §9).
    async fn game(
        &self,
        t: &T,
        method: &str,
        host: &str,
        path: &str,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
        let mut headers = HeaderMap::new();
        headers.insert("x-fi-game", HeaderValue::from_static(self.game));
        headers.insert(
            fi_protocol::headers::FI_SESSION,
            HeaderValue::from_str(&self.session_key).unwrap(),
        );
        let bytes = body
            .map(|b| serde_json::to_vec(&b).unwrap())
            .unwrap_or_default();
        let response = match t.app.game_caller(&headers) {
            Err(e) => e.into_response(),
            Ok(caller) => match t
                .app
                .game_freeroam(&caller, host, method, path, &bytes, None)
            {
                Ok(r) => r,
                Err(e) => e.into_response(),
            },
        };
        let status = response.status();
        let retry = response.headers().get("retry-after").cloned();
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        let mut v = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        if let (Some(r), Value::Object(_)) = (retry, &v) {
            v["_retryAfter"] = json!(r.to_str().unwrap());
        }
        (status, v)
    }

    fn session_path(&self, scid: &str, name: &str) -> String {
        format!("/serviceconfigs/{scid}/sessionTemplates/defaultTemplate_qos/sessions/{name}")
    }
}

async fn player(t: &T, name: &str, game: &'static str, device: u8) -> P {
    let ip = format!("198.51.100.{device}");
    let me = t.register(name, device, &ip).await;
    let token = me["token"].as_str().unwrap().to_owned();
    let xuid = me["profiles"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["game"] == game)
        .unwrap_or_else(|| panic!("no {game} profile: {me}"))["xuid"]
        .as_str()
        .unwrap()
        .to_owned();
    let (s, v) = raw(
        t,
        Method::POST,
        "/seat/v1/sessions",
        &[("x-fi-game", game)],
        Some(json!({"name": name, "pin": common::PIN})),
    )
    .await;
    assert_eq!(s, StatusCode::CREATED, "{v}");
    P {
        name: name.to_owned(),
        game,
        token,
        session_id: v["sessionId"].as_str().unwrap().to_owned(),
        session_key: v["sessionKey"].as_str().unwrap().to_owned(),
        xuid,
    }
}

/// FH2's private online free roam write (WORLDS_OFFICIAL.md §12.8a, T-R2).
fn fh2_private_body() -> Value {
    json!({"constants": {"custom": {"hopperId": 2,
            "gameServerPlatform": {"maxAllowedPlayers": 12}},
        "system": {"visibility": "open"}},
        "members": {"me": {"constants": {"system": {"initialize": true}}}}})
}

/// FM5's Create Private Match write (FM5_LOBBIES.md §2 item 1, T1 #23).
fn fm5_private_body() -> Value {
    json!({"constants": {"custom": {"gameServerPlatform": {}, "hopperId": -1, "hopperName": ""}},
        "members": {"me": {"constants": {"system": {"initialize": true}}}}})
}

fn code(v: &Value) -> &str {
    v["error"]["code"].as_str().unwrap_or("")
}

/// §15.7 for FH2: the game's private create makes a private lobby led by the caller, with a new
/// seat (the old open seat ends), `gameSession` as the game named it; the game's own updates are
/// no second create; friends ask and join as into any private lobby and read the session; a
/// member's `members.me: null` and the creator's leave to Horizon Solo (the engine stops listing
/// it) leave their seats waiting; unused for 10 minutes they expire and the empty lobby closes.
#[tokio::test]
async fn fh2_in_game_private_create_makes_a_private_lobby() {
    let t = agent_t();
    open(&t, OPEN, "fh2", "freeroam", 8).await;
    let creator = player(&t, "Creator", "fh2", 1).await;
    let pal = player(&t, "Pal", "fh2", 2).await;
    let other = player(&t, "Other", "fh2", 3).await;
    t.befriend(("Creator", &creator.token), ("Pal", &pal.token))
        .await;
    // The creator was in public free roam first (an open seat).
    let (s, v) = creator
        .seat(
            &t,
            Method::POST,
            &format!("/seat/v1/lobbies/{OPEN}/join"),
            None,
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let old = creator.roster(&t).await.seat.unwrap();
    open(&t, SPARE, "fh2", "freeroam", 8).await;
    let before = creator.roster(&t).await.cursor;

    let path = creator.session_path(FH2_SCID, SESSION);
    let (s, v) = creator
        .game(
            &t,
            "PUT",
            "sessiondirectory.xboxlive.com",
            &path,
            Some(fh2_private_body()),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{v}");
    assert_eq!(
        v["servers"]["gameServerPlatform"]["properties"]["custom"]["hostName"], "203.0.113.7",
        "the session names the lobby's engine: {v}"
    );
    let r = creator.roster(&t).await;
    assert!(r.cursor > before, "the cursor moved");
    assert_eq!(r.lobby_id.as_deref(), Some(SPARE), "the oldest empty spare");
    assert_eq!(
        (
            r.kind.as_deref(),
            r.activity.as_deref(),
            r.leader.as_deref()
        ),
        (Some("private"), Some("freeroam"), Some("Creator"))
    );
    assert_eq!(r.who_can_join.as_deref(), Some("friends"));
    assert_eq!(r.capacity, Some(8), "the lobby's capacity");
    assert!(r.name.is_none());
    let seat = r.seat.clone().unwrap();
    assert_eq!(
        (seat.kind.as_str(), seat.state.as_str()),
        ("private", "reserved")
    );
    assert_ne!(
        seat.grant_id, old.grant_id,
        "a new grant: follow the newest seat"
    );
    assert_ne!(seat.udp_key, old.udp_key);
    assert_eq!(
        seat.game_session,
        Some(st::GameSessionRef {
            scid: FH2_SCID.into(),
            template_name: "defaultTemplate_qos".into(),
            name: SESSION.into(),
        }),
        "as the game named it"
    );
    // The engine runs it private and admits only the new grant there; the open lobby lost it.
    let (_, a) = announce(&t, SPARE, &[]).await;
    assert_eq!(a["private"], true, "{a}");
    assert_eq!(a["punches"][0]["grantId"], seat.grant_id.as_str());
    let (_, a) = announce(&t, OPEN, &[]).await;
    assert_eq!(a["punches"], json!([]), "{a}");
    let (_, v) = creator
        .seat(&t, Method::GET, "/seat/v1/lobbies", None)
        .await;
    let open_ids: Vec<&str> = v["lobbies"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l["lobbyId"].as_str().unwrap())
        .collect();
    assert_eq!(open_ids, [OPEN], "a private lobby is not listed");

    // The game's own updates of that session (host, active) are no second create.
    let (s, v) = creator
        .game(
            &t,
            "PUT",
            "sessiondirectory.xboxlive.com",
            &path,
            Some(json!({"properties": {"system": {"host": "me"}},
                "members": {"me": {"properties": {"system": {"active": true}}}}})),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let again = creator.roster(&t).await.seat.unwrap();
    assert_eq!(again.grant_id, seat.grant_id);
    assert_eq!(t.app.lobby_counts().get("fh2-private"), Some(&1));

    // Not in the lobby: the session does not exist for Other.
    let (s, _) = other
        .game(&t, "GET", "sessiondirectory.xboxlive.com", &path, None)
        .await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    // A friend asks, the leader allows, the friend joins: its seat names the session too.
    let (s, v) = pal
        .seat(
            &t,
            Method::POST,
            &format!("/seat/v1/lobbies/{SPARE}/join"),
            None,
        )
        .await;
    assert_eq!(s, StatusCode::ACCEPTED, "{v}");
    let rid = v["request"]["requestId"].as_str().unwrap().to_owned();
    let (s, v) = creator
        .seat(
            &t,
            Method::POST,
            &format!("/seat/v1/lobby/requests/{rid}"),
            Some(json!({"allow": true})),
        )
        .await;
    assert_eq!(s, StatusCode::NO_CONTENT, "{v}");
    let (s, v) = pal
        .seat(
            &t,
            Method::POST,
            &format!("/seat/v1/lobbies/{SPARE}/join"),
            None,
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let pal_seat: st::SeatAnswer = serde_json::from_value(v).unwrap();
    assert_eq!(pal_seat.seat.game_session, seat.game_session);
    // Others cannot ask: Other is no friend of the leader.
    let (s, v) = other
        .seat(
            &t,
            Method::POST,
            &format!("/seat/v1/lobbies/{SPARE}/join"),
            None,
        )
        .await;
    assert_eq!((s, code(&v)), (StatusCode::FORBIDDEN, "FRIENDS_ONLY"));
    // The member reads the session: added as a member, itself first, the server named.
    let (s, v) = pal
        .game(&t, "GET", "sessiondirectory.xboxlive.com", &path, None)
        .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(
        v["members"]["0"]["constants"]["system"]["xuid"],
        pal.xuid.as_str()
    );
    assert_eq!(v["membersInfo"]["count"], 2, "{v}");
    assert!(v["servers"]["gameServerPlatform"].is_object());
    // Its own entry is its own to write.
    let (s, v) = pal
        .game(
            &t,
            "PUT",
            "sessiondirectory.xboxlive.com",
            &path,
            Some(json!({"members": {"me": {"properties": {"system": {"active": true}}}}})),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    // Its leave of the session leaves its seat waiting, with a new grant and key.
    let pal_before = pal.roster(&t).await.seat.unwrap();
    let (s, _) = pal
        .game(
            &t,
            "PUT",
            "sessiondirectory.xboxlive.com",
            &path,
            Some(json!({"members": {"me": null}})),
        )
        .await;
    assert_eq!(s, StatusCode::OK);
    let r = pal.roster(&t).await;
    let waiting = r.seat.unwrap();
    assert!(r.in_lobby && waiting.state == "reserved");
    assert_ne!(waiting.grant_id, pal_before.grant_id);
    assert_ne!(waiting.udp_key, pal_before.udp_key);
    // Pal leaves for good through the overlay.
    let (s, _) = pal.seat(&t, Method::DELETE, "/seat/v1/lobby", None).await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    assert_eq!(pal.roster(&t).await.ended.unwrap().reason, "left");

    // FH2 → Horizon Solo: the engine listed the creator, then stops; the seat waits and the
    // lobby stays open, its grant on every admission push (someone is on the way in).
    let (s, _) = announce(&t, SPARE, &[&creator.xuid]).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(creator.roster(&t).await.seat.unwrap().state, "seated");
    let (s, a) = announce(&t, SPARE, &[]).await;
    assert_eq!(s, StatusCode::OK, "the lobby waits");
    let seat = creator.roster(&t).await.seat.unwrap();
    assert_eq!(seat.state, "reserved");
    assert_eq!(seat.expires_at, Some(t.clock.now_ms() / 1000 + 600));
    assert_eq!(a["punches"][0]["grantId"], seat.grant_id.as_str(), "{a}");
    wait(&t, SPARE, &[&creator], 580).await;
    assert!(creator.roster(&t).await.in_lobby);
    wait(&t, SPARE, &[&creator], 40).await;
    let (s, _) = announce(&t, SPARE, &[]).await;
    assert_eq!(s, StatusCode::NOT_FOUND, "the empty private lobby closed");
    let r = creator.roster(&t).await;
    assert!(!r.in_lobby);
    assert_eq!(r.ended.unwrap().reason, "expired");
    assert_eq!(t.app.lobby_counts().get("fh2-private"), None);
    // The session went with the lobby.
    let (s, _) = pal
        .game(&t, "GET", "sessiondirectory.xboxlive.com", &path, None)
        .await;
    assert_eq!(s, StatusCode::NOT_FOUND);
}

/// §15.7 for FM5: Create Private Match makes a private `race` lobby; the leader's invite, the
/// accept, the invitee's read and member write of the host's session, its `DELETE …/members/me`
/// (FM5's leave) ending its seat, then the host's own leave closing the empty lobby.
#[tokio::test]
async fn fm5_create_private_match_makes_a_private_race_lobby() {
    let t = agent_t();
    open(&t, RACE, "fm5", "race", 16).await;
    let host = player(&t, "Racer", "fm5", 1).await;
    let guest = player(&t, "Rookie", "fm5", 2).await;
    t.befriend(("Racer", &host.token), ("Rookie", &guest.token))
        .await;
    let path = host.session_path(FM5_SCID, SESSION);
    let (s, v) = host
        .game(
            &t,
            "PUT",
            "sessiondirectory.xboxlive.com",
            &path,
            Some(fm5_private_body()),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{v}");
    assert_eq!(v["constants"]["custom"]["hopperId"], -1);
    assert_eq!(
        v["servers"]["gameServerPlatform"]["properties"]["custom"]["hostName"], "203.0.113.7",
        "{v}"
    );
    let r = host.roster(&t).await;
    assert_eq!(
        (
            r.lobby_id.as_deref(),
            r.kind.as_deref(),
            r.activity.as_deref(),
            r.leader.as_deref()
        ),
        (Some(RACE), Some("private"), Some("race"), Some("Racer"))
    );
    assert_eq!(r.capacity, Some(16), "§14: FM5's own 16 seats (CR-S175)");
    let host_seat = r.seat.unwrap();
    assert_eq!(host_seat.game, "fm5");
    let reference = host_seat.game_session.clone().unwrap();
    assert_eq!(
        (reference.scid.as_str(), reference.name.as_str()),
        (FM5_SCID, SESSION)
    );
    let (_, a) = announce(&t, RACE, &[]).await;
    assert_eq!(a["private"], true, "{a}");

    // The leader invites; the invitee accepts and gets a seat naming the host's session.
    let (s, v) = host
        .seat(
            &t,
            Method::POST,
            "/seat/v1/invites",
            Some(json!({"name": guest.name})),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{v}");
    let invite = v["invite"]["inviteId"].as_str().unwrap().to_owned();
    assert_eq!(v["invite"]["lobbyKind"], "private");
    let (s, v) = guest
        .seat(
            &t,
            Method::POST,
            &format!("/seat/v1/invites/{invite}/accept"),
            None,
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let guest_seat: st::SeatAnswer = serde_json::from_value(v).unwrap();
    assert_eq!(guest_seat.seat.lobby_id, RACE);
    assert_eq!(guest_seat.seat.game_session, Some(reference));
    // The invitee's game reads the session GameSessionReady names, then writes its own entry.
    let (s, v) = guest
        .game(&t, "GET", "sessiondirectory.xboxlive.com", &path, None)
        .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(
        v["members"]["0"]["constants"]["system"]["xuid"],
        guest.xuid.as_str()
    );
    let (s, v) = guest
        .game(
            &t,
            "PUT",
            "sessiondirectory.xboxlive.com",
            &path,
            Some(json!({"members": {"me": {"properties": {"system": {"active": true}}}}})),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    // FM5's leave lobby.
    let (s, _) = guest
        .game(
            &t,
            "DELETE",
            "sessiondirectory.xboxlive.com",
            &format!("{path}/members/me"),
            None,
        )
        .await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    let r = guest.roster(&t).await;
    assert!(!r.in_lobby);
    assert_eq!(r.ended.unwrap().reason, "left");
    assert_eq!(host.roster(&t).await.players.len(), 1);
    // The host leaves too: the empty lobby closes.
    let (s, _) = host
        .game(
            &t,
            "DELETE",
            "sessiondirectory.xboxlive.com",
            &format!("{path}/members/me"),
            None,
        )
        .await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    let r = host.roster(&t).await;
    assert!(!r.in_lobby);
    assert_eq!(r.ended.unwrap().reason, "left");
    let (s, _) = announce(&t, RACE, &[]).await;
    assert_eq!(s, StatusCode::NOT_FOUND, "closed");
}

/// §15.7: the creator's `DELETE` of its session ends its seat and drops `gameSession` from the
/// members' seats; the leadership passes to the member seated longest.
#[tokio::test]
async fn the_creators_delete_ends_its_seat_and_the_session_reference() {
    let t = agent_t();
    open(&t, RACE, "fm5", "race", 16).await;
    let host = player(&t, "Racer", "fm5", 1).await;
    let guest = player(&t, "Rookie", "fm5", 2).await;
    t.befriend(("Racer", &host.token), ("Rookie", &guest.token))
        .await;
    let path = host.session_path(FM5_SCID, SESSION);
    let (s, _) = host
        .game(
            &t,
            "PUT",
            "sessiondirectory.xboxlive.com",
            &path,
            Some(fm5_private_body()),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED);
    let (_, v) = host
        .seat(
            &t,
            Method::POST,
            "/seat/v1/invites",
            Some(json!({"name": guest.name})),
        )
        .await;
    let invite = v["invite"]["inviteId"].as_str().unwrap().to_owned();
    let (s, _) = guest
        .seat(
            &t,
            Method::POST,
            &format!("/seat/v1/invites/{invite}/accept"),
            None,
        )
        .await;
    assert_eq!(s, StatusCode::OK);
    let (s, _) = host
        .game(&t, "DELETE", "sessiondirectory.xboxlive.com", &path, None)
        .await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    assert_eq!(host.roster(&t).await.ended.unwrap().reason, "left");
    let r = guest.roster(&t).await;
    assert_eq!(r.leader.as_deref(), Some("Rookie"), "the leadership passed");
    assert!(
        r.seat.unwrap().game_session.is_none(),
        "the session is gone"
    );
}

/// §15.7 refusals and non-creates: with no empty spare the write is the game plane's 503
/// `Retry-After: 5` and nothing is stored or changed (the next attempt is a create again);
/// writes that are not the private create (a FreeRoam ticket session, another hopper, a
/// server-made name, an existing session) make no lobby.
#[tokio::test]
async fn refusals_and_writes_that_are_no_private_create() {
    let t = agent_t();
    open(&t, OPEN, "fh2", "freeroam", 8).await;
    let a = player(&t, "Alpha", "fh2", 1).await;
    let b = player(&t, "Bravo", "fh2", 2).await;
    // Bravo holds the only spare's seat: no empty lobby is left.
    let (s, _) = b
        .seat(
            &t,
            Method::POST,
            &format!("/seat/v1/lobbies/{OPEN}/join"),
            None,
        )
        .await;
    assert_eq!(s, StatusCode::OK);
    let path = a.session_path(FH2_SCID, SESSION);
    let (s, v) = a
        .game(
            &t,
            "PUT",
            "sessiondirectory.xboxlive.com",
            &path,
            Some(fh2_private_body()),
        )
        .await;
    assert_eq!(s, StatusCode::SERVICE_UNAVAILABLE, "{v}");
    assert_eq!(v["code"], "SERVICE.UNAVAILABLE");
    assert_eq!(v["_retryAfter"], "5");
    assert!(!a.roster(&t).await.in_lobby, "no seat");
    let (s, _) = a
        .game(&t, "GET", "sessiondirectory.xboxlive.com", &path, None)
        .await;
    assert_eq!(s, StatusCode::NOT_FOUND, "nothing stored");
    // The engine opens the next spare: the game's retry creates.
    open(&t, SPARE, "fh2", "freeroam", 8).await;
    let (s, v) = a
        .game(
            &t,
            "PUT",
            "sessiondirectory.xboxlive.com",
            &path,
            Some(fh2_private_body()),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{v}");
    assert_eq!(a.roster(&t).await.lobby_id.as_deref(), Some(SPARE));

    // Not a private create: none of these makes a lobby.
    let c = player(&t, "Charlie", "fh2", 3).await;
    open(
        &t,
        "7f1c1d0e-0000-4000-8000-0000000001f9",
        "fh2",
        "freeroam",
        8,
    )
    .await;
    let mut ticket = fh2_private_body();
    ticket["properties"] = json!({"system": {"matchmaking": {"targetSessionConstants": {}}}});
    let mut other_hopper = fh2_private_body();
    other_hopper["constants"]["custom"]["hopperId"] = json!(0);
    let mut no_platform = fh2_private_body();
    no_platform["constants"]["custom"]
        .as_object_mut()
        .unwrap()
        .remove("gameServerPlatform");
    for (name, body) in [
        ("tk-ticket", ticket),
        ("tk-hopper", other_hopper),
        ("tk-platform", no_platform),
        ("fh2inf-freeroam_qos-0123", fh2_private_body()),
    ] {
        let (s, v) = c
            .game(
                &t,
                "PUT",
                "sessiondirectory.xboxlive.com",
                &c.session_path(FH2_SCID, name),
                Some(body),
            )
            .await;
        assert_eq!(s, StatusCode::CREATED, "{name}: {v}");
        assert!(!c.roster(&t).await.in_lobby, "{name} made a lobby");
    }
    // FM5's private hopper under FH2's game is no create either (FH2's is 2).
    let mut fm5_marker = fh2_private_body();
    fm5_marker["constants"]["custom"]["hopperId"] = json!(-1);
    let (s, _) = c
        .game(
            &t,
            "PUT",
            "sessiondirectory.xboxlive.com",
            &c.session_path(FH2_SCID, "tk-fm5"),
            Some(fm5_marker),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED);
    assert!(!c.roster(&t).await.in_lobby);
}

/// CR-S185: an FH3 player in its free roam lobby reads and writes sessions that carry the lobby's
/// engine address, and any SmartMatch hopper finds its own world (the lobby is the world); FH2's
/// SmartMatch still refuses an unknown hopper.
#[tokio::test]
async fn fh3_sessions_carry_its_lobbys_world_address_and_any_hopper_finds_it() {
    let t = agent_t();
    const FH3_LOBBY: &str = "7f1c1d0e-0000-4000-8000-0000000001f7";
    open(&t, FH3_LOBBY, "fh3", "freeroam", 12).await;
    let p = player(&t, "Roamer", "fh3", 1).await;
    let (s, v) = p
        .seat(
            &t,
            Method::POST,
            &format!("/seat/v1/lobbies/{FH3_LOBBY}/join"),
            None,
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let path =
        format!("/serviceconfigs/{FH3_SCID}/sessiontemplates/GameSession/sessions/{SESSION}");
    let (s, v) = p
        .game(
            &t,
            "PUT",
            "sessiondirectory.xboxlive.com",
            &path,
            Some(
                json!({"constants": {"custom": {"gameServerPlatform": {"maxAllowedPlayers": 12}}},
                "members": {"me": {"constants": {"system": {"initialize": true}}}}}),
            ),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{v}");
    assert_eq!(
        v["servers"]["gameServerPlatform"]["properties"]["custom"]["hostName"], "203.0.113.7",
        "{v}"
    );
    let (s, v) = p
        .game(&t, "GET", "sessiondirectory.xboxlive.com", &path, None)
        .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(
        v["servers"]["gameServerPlatform"]["properties"]["custom"]["hostName"],
        "203.0.113.7"
    );
    // A ticket on any hopper name is found at once, its target the caller's own world.
    let ticket = format!("/serviceconfigs/{FH3_SCID}/sessiontemplates/GameSession/sessions/tk-fh3");
    let (s, v) = p
        .game(
            &t,
            "PUT",
            "sessiondirectory.xboxlive.com",
            &ticket,
            Some(
                json!({"properties": {"system": {"matchmaking": {"targetSessionConstants": {}}}}}),
            ),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{v}");
    let (s, v) = p
        .game(
            &t,
            "POST",
            "momatch.xboxlive.com",
            &format!("/serviceconfigs/{FH3_SCID}/hoppers/AnyHopperName"),
            Some(
                json!({"ticketSessionRef": {"scid": FH3_SCID, "templateName": "GameSession",
                "name": "tk-fh3"}, "ticketAttributes": {}}),
            ),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let id = v["ticketId"].as_str().unwrap().to_owned();
    let (s, v) = p
        .game(
            &t,
            "GET",
            "momatch.xboxlive.com",
            &format!("/serviceconfigs/{FH3_SCID}/hoppers/AnyHopperName/tickets/{id}"),
            None,
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["ticketStatus"], "found", "{v}");
}

/// CR-S186 (G5): FH3's party/GameSession PUT. The first member's reply is already Active with the
/// seat's world address (no RTA event is needed to join), and the member's `connection`, `active`
/// and `subscription` are kept as sent and read back (two members: `fh3_session.rs`).
#[tokio::test]
async fn fh3_member_put_keeps_rta_fields_and_the_reply_is_active_with_the_world_address() {
    let t = agent_t();
    const FH3_LOBBY: &str = "7f1c1d0e-0000-4000-8000-0000000001f8";
    open(&t, FH3_LOBBY, "fh3", "freeroam", 12).await;
    let a = player(&t, "RoamerA", "fh3", 1).await;
    for p in [&a] {
        let (s, v) = p
            .seat(
                &t,
                Method::POST,
                &format!("/seat/v1/lobbies/{FH3_LOBBY}/join"),
                None,
            )
            .await;
        assert_eq!(s, StatusCode::OK, "{v}");
    }
    let path = format!(
        "/serviceconfigs/{FH3_SCID}/sessiontemplates/GameSession/sessions/7B2E1D3F-8C2E-4A4B-8D3F-1E6C8F2B3D4A"
    );
    let member = |connection: &str, sub: &str| {
        json!({"constants": {"custom": {"gameServerPlatform": {"maxAllowedPlayers": 12}}},
            "members": {"me": {"constants": {"system": {"initialize": true}},
                "properties": {"system": {"active": true, "connection": connection,
                    "subscription": {"id": sub, "changeTypes": ["everything"]}}}}}})
    };
    let conn_a = "00000000-0000-4000-8000-0000000000a1";
    let (s, put) = a
        .game(
            &t,
            "PUT",
            "sessiondirectory.xboxlive.com",
            &path,
            Some(member(conn_a, "sub-a")),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{put}");
    // The PUT reply itself: Active, the seat's world address.
    let custom = &put["servers"]["gameServerPlatform"]["properties"]["custom"];
    assert_eq!(custom["status"], "Active", "{put}");
    assert_eq!(custom["hostName"], "203.0.113.7", "{put}");
    assert!(
        custom["secureDeviceAddress"]
            .as_str()
            .is_some_and(|a| !a.is_empty()),
        "{put}"
    );
    let mine = |v: &serde_json::Value| v["members"]["0"]["properties"]["system"].clone();
    assert_eq!(mine(&put)["connection"], conn_a, "{put}");
    assert_eq!(mine(&put)["active"], true);
    let (s, got) = a
        .game(&t, "GET", "sessiondirectory.xboxlive.com", &path, None)
        .await;
    assert_eq!(s, StatusCode::OK, "{got}");
    assert_eq!(
        mine(&got)["subscription"],
        json!({"id": "sub-a", "changeTypes": ["everything"]}),
        "{got}"
    );
    assert_eq!(mine(&got)["connection"], conn_a);
    assert_eq!(mine(&got)["active"], true);
}

/// G6: FH3 writes its party session (`LobbySession`) before it holds a seat. A seatless caller's
/// party session is a plain document (201, no server), read back as written; its game session
/// ticket then finds an FH3 free roam world through SmartMatch, whose target session is Active
/// with that world's address.
#[tokio::test]
async fn fh3_seatless_party_session_is_plain_and_its_ticket_finds_a_world() {
    let t = agent_t();
    const FH3_LOBBY: &str = "7f1c1d0e-0000-4000-8000-0000000001f9";
    open(&t, FH3_LOBBY, "fh3", "freeroam", 12).await;
    let p = player(&t, "Partier", "fh3", 1).await;
    let party = format!(
        "/serviceconfigs/{FH3_SCID}/sessionTemplates/LobbySession/sessions/72F37C54-6320-4258-AAC4-3653C7155EA9"
    );
    let body = json!({"constants": {"system": {"visibility": "open"}},
        "members": {"me": {"constants": {"system": {"initialize": true}},
            "properties": {"system": {"active": true,
                "connection": "00000000-0000-4000-8000-0000000000c3",
                "subscription": {"id": "sub-c", "changeTypes": ["everything"]}}}}}});
    let (s, v) = p
        .game(
            &t,
            "PUT",
            "sessiondirectory.xboxlive.com",
            &party,
            Some(body),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{v}");
    assert!(v["servers"].get("gameServerPlatform").is_none(), "{v}");
    // G11: a party write carries a `nextTimer` due at once (one more read rebuilds the game's
    // party view before it decides who leads); the read itself no longer carries it.
    let due = doc::iso_ms(t.clock.now_ms() + doc::PARTY_TIMER_MS);
    assert_eq!(v["nextTimer"], due.as_str(), "{v}");
    assert_eq!(
        v["members"]["0"]["properties"]["system"]["connection"],
        "00000000-0000-4000-8000-0000000000c3"
    );
    let (s, v) = p
        .game(&t, "GET", "sessiondirectory.xboxlive.com", &party, None)
        .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(
        v["members"]["0"]["properties"]["system"]["subscription"]["id"],
        "sub-c"
    );
    assert!(v.get("nextTimer").is_none(), "{v}");
    t.advance(2);
    let (s, v) = p
        .game(&t, "GET", "sessiondirectory.xboxlive.com", &party, None)
        .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert!(v.get("nextTimer").is_none(), "{v}");
    assert!(v["servers"].get("gameServerPlatform").is_none(), "{v}");
    // FH2 has no party template: the same write without a seat is still refused.
    let fh2 = player(&t, "Roamer2", "fh2", 2).await;
    let fh2_party = "/serviceconfigs/788f0100-a4bc-46c3-b19b-d1001a96545b/sessionTemplates/LobbySession/sessions/x1";
    let (s, _) = fh2
        .game(
            &t,
            "PUT",
            "sessiondirectory.xboxlive.com",
            fh2_party,
            Some(json!({})),
        )
        .await;
    assert_eq!(s, StatusCode::SERVICE_UNAVAILABLE);
    // The game session ticket, still seatless, finds a world.
    let ticket =
        format!("/serviceconfigs/{FH3_SCID}/sessiontemplates/GameSession/sessions/tk-fh3-party");
    let (s, v) = p
        .game(
            &t,
            "PUT",
            "sessiondirectory.xboxlive.com",
            &ticket,
            Some(
                json!({"properties": {"system": {"matchmaking": {"targetSessionConstants": {}}}}}),
            ),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{v}");
    let (s, v) = p
        .game(
            &t,
            "POST",
            "momatch.xboxlive.com",
            &format!("/serviceconfigs/{FH3_SCID}/hoppers/AnyHopperName"),
            Some(
                json!({"ticketSessionRef": {"scid": FH3_SCID, "templateName": "GameSession",
                "name": "tk-fh3-party"}, "ticketAttributes": {}}),
            ),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let id = v["ticketId"].as_str().unwrap().to_owned();
    let (s, v) = p
        .game(
            &t,
            "GET",
            "momatch.xboxlive.com",
            &format!("/serviceconfigs/{FH3_SCID}/hoppers/AnyHopperName/tickets/{id}"),
            None,
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["ticketStatus"], "found", "{v}");
    let target = &v["targetSessionRef"];
    let path = format!(
        "/serviceconfigs/{}/sessiontemplates/{}/sessions/{}",
        target["scid"].as_str().unwrap(),
        target["templateName"].as_str().unwrap(),
        target["name"].as_str().unwrap()
    );
    let (s, v) = p
        .game(&t, "GET", "sessiondirectory.xboxlive.com", &path, None)
        .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let custom = &v["servers"]["gameServerPlatform"]["properties"]["custom"];
    assert_eq!(custom["status"], "Active", "{v}");
    assert_eq!(custom["hostName"], "203.0.113.7", "{v}");
}

/// G7: FH3 asks for its activity handles (`POST /handles/query`) after its party write, before it
/// holds a seat: answered with none. FH2's profile does not answer it (unchanged: refused).
#[tokio::test]
async fn fh3_handles_query_is_answered_with_none_without_a_seat() {
    let t = agent_t();
    let p = player(&t, "Querier", "fh3", 1).await;
    let query = json!({"type": "activity", "scid": FH3_SCID,
        "owners": {"xuids": ["2535200000000101"]}});
    for path in ["/handles/query", "/HANDLES/Query"] {
        let (s, v) = p
            .game(
                &t,
                "POST",
                "sessiondirectory.xboxlive.com",
                path,
                Some(query.clone()),
            )
            .await;
        assert_eq!(s, StatusCode::OK, "{v}");
        assert_eq!(v, json!({"results": []}));
    }
    // Only POST is a query.
    let (s, _) = p
        .game(
            &t,
            "GET",
            "sessiondirectory.xboxlive.com",
            "/handles/query",
            None,
        )
        .await;
    assert_eq!(s, StatusCode::SERVICE_UNAVAILABLE);
    let fh2 = player(&t, "Roamer3", "fh2", 2).await;
    let (s, _) = fh2
        .game(
            &t,
            "POST",
            "sessiondirectory.xboxlive.com",
            "/handles/query",
            Some(query),
        )
        .await;
    assert_eq!(s, StatusCode::SERVICE_UNAVAILABLE);
}

/// G9: FH3 sets its activity (`POST /handles`) to its party session before it holds a seat. The
/// handle is kept per caller; `POST /handles/query` by owner XUID returns it with its session's
/// related info, and `DELETE /handles/{id}` removes it.
#[tokio::test]
async fn fh3_activity_handle_is_set_queried_and_deleted_without_a_seat() {
    let t = agent_t();
    let p = player(&t, "Leader", "fh3", 1).await;
    let party = format!(
        "/serviceconfigs/{FH3_SCID}/sessionTemplates/LobbySession/sessions/5ba1ce20-e7eb-4a97-a0ab-e098760711d6"
    );
    let (s, v) = p
        .game(
            &t,
            "PUT",
            "sessiondirectory.xboxlive.com",
            &party,
            Some(
                json!({"constants": {"system": {"version": 1, "visibility": "open"}},
                "members": {"me": {"constants": {"system": {"initialize": true}}}}}),
            ),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{v}");
    let reference = json!({"name": "5ba1ce20-e7eb-4a97-a0ab-e098760711d6",
        "scid": FH3_SCID, "templateName": "LobbySession"});
    let (s, h) = p
        .game(
            &t,
            "POST",
            "sessiondirectory.xboxlive.com",
            "/handles",
            Some(json!({"sessionRef": reference, "type": "activity", "version": 1})),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{h}");
    let id = h["id"].as_str().unwrap().to_owned();
    assert_eq!(h["type"], "activity");
    assert_eq!(h["sessionRef"], reference);
    assert_eq!(h["ownerXuid"], p.xuid.as_str());
    assert_eq!(h["titleId"], "1954916898");
    let query = json!({"type": "activity", "scid": FH3_SCID, "owners": {"xuids": [p.xuid]}});
    let (s, v) = p
        .game(
            &t,
            "POST",
            "sessiondirectory.xboxlive.com",
            "/handles/query",
            Some(query.clone()),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let results = v["results"].as_array().unwrap();
    assert_eq!(results.len(), 1, "{v}");
    assert_eq!(results[0]["id"], id.as_str());
    assert_eq!(results[0]["relatedInfo"]["membersCount"], 1, "{v}");
    assert_eq!(results[0]["relatedInfo"]["visibility"], "open");
    // A second set replaces the first.
    let (s, h2) = p
        .game(
            &t,
            "POST",
            "sessiondirectory.xboxlive.com",
            "/handles",
            Some(json!({"sessionRef": reference, "type": "activity", "version": 1})),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED);
    let id2 = h2["id"].as_str().unwrap().to_owned();
    assert_ne!(id, id2);
    let (s, _) = p
        .game(
            &t,
            "DELETE",
            "sessiondirectory.xboxlive.com",
            &format!("/handles/{id2}"),
            None,
        )
        .await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    let (s, v) = p
        .game(
            &t,
            "POST",
            "sessiondirectory.xboxlive.com",
            "/handles/query",
            Some(query),
        )
        .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(v, json!({"results": []}));
    // A body that is no activity is refused.
    let (s, _) = p
        .game(
            &t,
            "POST",
            "sessiondirectory.xboxlive.com",
            "/handles",
            Some(json!({"type": "search", "sessionRef": reference})),
        )
        .await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
}

/// G14/G18: every FH3 session document reply carries root `changeNumber`, rising by one per revision (G18: from a
/// number): the create is 1, the host write 2, and a read echoes it; the game rebuilds its party
/// view (its leader among it) only when that number rises. A client cannot write it.
#[tokio::test]
async fn fh3_session_replies_carry_their_change_number() {
    let t = agent_t();
    let p = player(&t, "Numbered", "fh3", 1).await;
    let party = format!(
        "/serviceconfigs/{FH3_SCID}/sessionTemplates/LobbySession/sessions/d8523c17-ca09-4bd8-aef6-1e6e4f60885e"
    );
    let (s, v) = p
        .game(
            &t,
            "PUT",
            "sessiondirectory.xboxlive.com",
            &party,
            Some(
                json!({"constants": {"system": {"version": 1, "visibility": "open"}},
                "members": {"me": {"constants": {"system": {"initialize": true}}}}}),
            ),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{v}");
    let c0 = v["changeNumber"].as_i64().unwrap();
    assert!(c0 > 0, "{v}");
    let token = v["members"]["0"]["deviceToken"]
        .as_str()
        .unwrap()
        .to_owned();
    let (s, v) = p
        .game(
            &t,
            "PUT",
            "sessiondirectory.xboxlive.com",
            &party,
            Some(json!({"properties": {"system": {"host": token}}, "changeNumber": 99})),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["changeNumber"], c0 + 1, "{v}");
    assert_eq!(v["properties"]["system"]["host"], token.as_str());
    let (s, v) = p
        .game(&t, "GET", "sessiondirectory.xboxlive.com", &party, None)
        .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    // G15: the read that follows the write raises the number once (the timer's read).
    assert_eq!(v["changeNumber"], c0 + 2, "{v}");
    // Listings and handles are no session documents: no number.
    let (s, v) = p
        .game(
            &t,
            "POST",
            "sessiondirectory.xboxlive.com",
            "/handles/query",
            Some(json!({"type": "activity", "owners": {"xuids": [p.xuid]}})),
        )
        .await;
    assert_eq!(s, StatusCode::OK);
    assert!(v.get("changeNumber").is_none(), "{v}");
}

const SD: &str = "sessiondirectory.xboxlive.com";

/// G15 items 2, 4, 6, 7, 8: FH3's party, ticket and target sessions, seatless (as its game
/// writes them), with the revision numbers and timers its client needs.
#[tokio::test]
async fn fh3_party_ticket_and_target_sessions_carry_numbers_timers_and_joined() {
    let t = agent_t();
    const FH3_LOBBY: &str = "7f1c1d0e-0000-4000-8000-0000000001fa";
    open(&t, FH3_LOBBY, "fh3", "freeroam", 12).await;
    let p = player(&t, "Numbered", "fh3", 1).await;
    // Item 2: the read after a party write returns a higher number once, then the same number
    // (G18: at least n+1, never below the time).
    let party = format!(
        "/serviceconfigs/{FH3_SCID}/sessionTemplates/LobbySession/sessions/72F37C54-6320-4258-AAC4-3653C7155EA9"
    );
    let me = json!({"members": {"me": {"constants": {"system": {"initialize": true}},
        "properties": {"system": {"active": true}}}}});
    let (s, v) = p.game(&t, "PUT", SD, &party, Some(me)).await;
    assert_eq!(s, StatusCode::CREATED, "{v}");
    let n = v["changeNumber"].as_i64().unwrap();
    t.advance(1);
    let (_, first) = p.game(&t, "GET", SD, &party, None).await;
    let m = first["changeNumber"].as_i64().unwrap();
    assert!(m > n, "{first}");
    assert!(first.get("nextTimer").is_none(), "{first}");
    let (_, second) = p.game(&t, "GET", SD, &party, None).await;
    assert_eq!(second["changeNumber"], m, "{second}");

    // Item 4: the ticket session answers with a future timer until it has a result.
    let ticket =
        format!("/serviceconfigs/{FH3_SCID}/sessiontemplates/GameSession/sessions/tk-fh3-g15");
    let (s, v) = p
        .game(
            &t,
            "PUT",
            SD,
            &ticket,
            Some(
                json!({"properties": {"system": {"matchmaking": {"targetSessionConstants": {}}}}}),
            ),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{v}");
    let before = v["changeNumber"].as_i64().unwrap();
    let due = doc::iso_ms(t.clock.now_ms() + doc::TICKET_POLL_MS);
    assert_eq!(v["nextTimer"], due.as_str(), "{v}");
    t.advance(1);
    let (_, v) = p.game(&t, "GET", SD, &ticket, None).await;
    assert_eq!(
        v["nextTimer"],
        doc::iso_ms(t.clock.now_ms() + doc::TICKET_POLL_MS).as_str(),
        "{v}"
    );
    assert_eq!(v["changeNumber"], before, "{v}");
    // Item 6: the POST raises the ticket session's number; found is already in the next read, with
    // no timer.
    let (s, v) = p
        .game(
            &t,
            "POST",
            "momatch.xboxlive.com",
            &format!("/serviceconfigs/{FH3_SCID}/hoppers/AnyHopperName"),
            Some(
                json!({"ticketSessionRef": {"scid": FH3_SCID, "templateName": "GameSession",
                "name": "tk-fh3-g15"}, "ticketAttributes": {}}),
            ),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let id = v["ticketId"].as_str().unwrap().to_owned();
    let (_, found) = p.game(&t, "GET", SD, &ticket, None).await;
    assert!(found["changeNumber"].as_i64().unwrap() > before, "{found}");
    let status = &found["servers"]["matchmaking"]["properties"]["system"];
    assert_eq!(status["status"], "found", "{found}");
    assert!(found.get("nextTimer").is_none(), "{found}");
    let target = &status["targetSessionRef"];
    let path = format!(
        "/serviceconfigs/{}/sessiontemplates/{}/sessions/{}",
        target["scid"].as_str().unwrap(),
        target["templateName"].as_str().unwrap(),
        target["name"].as_str().unwrap()
    );
    let (s, v) = p
        .game(
            &t,
            "GET",
            "momatch.xboxlive.com",
            &format!("/serviceconfigs/{FH3_SCID}/hoppers/AnyHopperName/tickets/{id}"),
            None,
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{v}");

    // Item 7: the target's reserved member is Joined; no leader requirement or session type; the
    // world's address is Active.
    let (s, v) = p.game(&t, "GET", SD, &path, None).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert!(v.get("nextTimer").is_none(), "{v}");
    let mine = v["members"]
        .as_object()
        .unwrap()
        .values()
        .find(|m| m["constants"]["system"]["xuid"] == p.xuid.as_str())
        .unwrap_or_else(|| panic!("{v}"));
    assert_eq!(mine["properties"]["custom"]["Joined"], true, "{v}");
    assert!(v["properties"]["custom"].get("LeaderRequired").is_none());
    assert!(v["constants"]["custom"].get("LeaderRequired").is_none());
    assert!(
        v["properties"]["custom"]
            .get("MatchmakingResultingSessionType")
            .is_none()
    );
    let custom = &v["servers"]["gameServerPlatform"]["properties"]["custom"];
    assert_eq!(custom["status"], "Active", "{v}");
    assert_eq!(custom["hostName"], "203.0.113.7", "{v}");
    let addr = custom["secureDeviceAddress"].as_str().unwrap();
    assert_eq!(
        doc::secure_device_address(&"203.0.113.7:5200".parse().unwrap()),
        addr
    );
    let read = v["changeNumber"].as_i64().unwrap();

    // Item 8: the caller's own writes (Considering, Connecting) merge, answer 200 with the full
    // document and a higher number; Joined stays.
    let mut last = read;
    for field in ["Considering", "Connecting"] {
        let (s, v) = p
            .game(
                &t,
                "PUT",
                SD,
                &path,
                Some(json!({"members": {"me": {"properties": {
                    "system": {"active": true}, "custom": { field: true }}}}})),
            )
            .await;
        assert_eq!(s, StatusCode::OK, "{field}: {v}");
        let n = v["changeNumber"].as_i64().unwrap();
        assert!(n > last, "{field}: {v}");
        last = n;
        let mine = v["members"]
            .as_object()
            .unwrap()
            .values()
            .find(|m| m["constants"]["system"]["xuid"] == p.xuid.as_str())
            .unwrap_or_else(|| panic!("{v}"));
        assert_eq!(mine["properties"]["custom"][field], true, "{v}");
        assert_eq!(mine["properties"]["custom"]["Joined"], true, "{v}");
        assert_eq!(mine["properties"]["system"]["active"], true, "{v}");
        assert_eq!(
            v["servers"]["gameServerPlatform"]["properties"]["custom"]["status"],
            "Active"
        );
    }
}

/// G15: FH2's and FM5's ticket sessions and targets are as before: no timer, no `Joined`.
#[test]
fn only_fh3_polls_ticket_sessions_and_marks_its_target_joined() {
    const { assert!(doc::FH3_SESSION.ticket_poll && doc::FH3_SESSION.target_joined) };
    for p in [&doc::FH2_SESSION, &doc::FM5_SESSION] {
        assert!(!p.ticket_poll && !p.target_joined);
        assert!(!doc::awaits_result(
            p,
            "defaultTemplate_qos",
            "x",
            &json!({})
        ));
    }
    let fh3 = &doc::FH3_SESSION;
    assert!(doc::awaits_result(fh3, "GameSession", "tk", &json!({})));
    assert!(!doc::awaits_result(
        fh3,
        "GameSession",
        "fh2inf-freeroam-1",
        &json!({})
    ));
    assert!(!doc::awaits_result(
        fh3,
        "GameSession",
        "tk",
        &json!({"servers": {"matchmaking": {}}})
    ));
}

/// G16: an FH3 caller placed by its own in-game ticket (no seat before) wakes a held
/// `GET /seat/v1/lobby` long-poll, and the roster carries the seat the hook needs for the world's
/// association: the FH3 free roam lobby, the grant's UDP key and the server's UDP endpoint.
#[tokio::test]
async fn an_fh3_ticket_placement_wakes_the_seat_lobby_poll_with_its_seat() {
    let t = agent_t();
    const FH3_LOBBY: &str = "7f1c1d0e-0000-4000-8000-0000000001fa";
    open(&t, FH3_LOBBY, "fh3", "freeroam", 12).await;
    let p = player(&t, "Placed", "fh3", 1).await;
    let r = p.roster(&t).await;
    assert!(!r.in_lobby && r.seat.is_none());
    let since = format!("/seat/v1/lobby?since={}", r.cursor);
    let ticket = format!("/serviceconfigs/{FH3_SCID}/sessiontemplates/GameSession/sessions/tk-g16");
    let place = async {
        // Let the poll start first.
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        let (s, v) = p
            .game(
                &t,
                "PUT",
                "sessiondirectory.xboxlive.com",
                &ticket,
                Some(json!({"properties": {"system": {"matchmaking": {"targetSessionConstants": {}}}}})),
            )
            .await;
        assert_eq!(s, StatusCode::CREATED, "{v}");
        let (s, v) = p
            .game(
                &t,
                "POST",
                "momatch.xboxlive.com",
                &format!("/serviceconfigs/{FH3_SCID}/hoppers/AnyHopperName"),
                Some(
                    json!({"ticketSessionRef": {"scid": FH3_SCID, "templateName": "GameSession",
                    "name": "tk-g16"}, "ticketAttributes": {}}),
                ),
            )
            .await;
        assert_eq!(s, StatusCode::OK, "{v}");
    };
    let poll = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        p.seat(&t, Method::GET, &since, None),
    );
    let (polled, ()) = tokio::join!(poll, place);
    let (s, v) = polled.expect("the held poll wakes at placement");
    assert_eq!(s, StatusCode::OK, "{v}");
    let r: st::LobbyRoster = serde_json::from_value(v.clone()).unwrap();
    assert!(r.in_lobby, "{v}");
    assert_eq!(r.lobby_id.as_deref(), Some(FH3_LOBBY));
    let seat = r.seat.expect("the caller's seat");
    assert_eq!(
        (
            seat.lobby_id.as_str(),
            seat.game.as_str(),
            seat.activity.as_str()
        ),
        (FH3_LOBBY, "fh3", "freeroam")
    );
    assert_eq!(seat.state.as_str(), "reserved");
    assert_eq!(
        fi_auth::b64::std_decode(&seat.udp_key).map(|k| k.len()),
        Some(32)
    );
    // The server's own UDP endpoint, as FH2's placed seat (`seat_lobbies.rs`).
    assert!(
        seat.udp_endpoint.ends_with(":8140"),
        "{}",
        seat.udp_endpoint
    );
    assert!(!seat.grant_id.is_empty());
}

/// G16: FH3 asks SmartMatch under the host `smartmatch.xboxlive.com` (FH2: `momatch`). A
/// seatless FH3 caller's ticket there is answered as on `momatch`: found at once, its target an
/// FH3 free roam world. FH2's profile does not answer that host.
#[tokio::test]
async fn fh3_smartmatch_host_is_answered_as_momatch() {
    let t = agent_t();
    const FH3_LOBBY: &str = "7f1c1d0e-0000-4000-8000-0000000001fb";
    open(&t, FH3_LOBBY, "fh3", "freeroam", 12).await;
    let p = player(&t, "Matcher", "fh3", 1).await;
    let game = "/serviceconfigs/19020100-9575-4c2b-9916-3d664ce1dfab/sessionTemplates/GameSession/sessions/78b6805e-2391-4d31-8fb1-225f4d1352f5";
    let (s, v) = p
        .game(
            &t,
            "PUT",
            "sessiondirectory.xboxlive.com",
            game,
            Some(
                json!({"properties": {"system": {"matchmaking": {"targetSessionConstants": {}}}}}),
            ),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{v}");
    let body = json!({"giveUpDuration": 3600, "preserveSession": "never",
        "ticketAttributes": {"DevicePreference": 1, "IsAdvertisedSession": 0, "LobbyType": 2,
            "NewPlayer": 0, "gsiSetId": "00000000-0000-0000-0000-00000000f303"},
        "ticketSessionRef": {"name": "78b6805e-2391-4d31-8fb1-225f4d1352f5",
            "scid": FH3_SCID, "templateName": "GameSession"}});
    let hopper = format!("/serviceconfigs/{FH3_SCID}/hoppers/FreeRoam_qos");
    let (s, v) = p
        .game(
            &t,
            "POST",
            "smartmatch.xboxlive.com",
            &hopper,
            Some(body.clone()),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert!(v["ticketId"].is_string(), "{v}");
    let (s, v) = p
        .game(&t, "GET", "sessiondirectory.xboxlive.com", game, None)
        .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(
        v["servers"]["matchmaking"]["properties"]["system"]["status"], "found",
        "{v}"
    );
    // FH2 does not answer it.
    let fh2 = player(&t, "Roamer4", "fh2", 2).await;
    let (s, _) = fh2
        .game(&t, "POST", "smartmatch.xboxlive.com", &hopper, Some(body))
        .await;
    assert_ne!(s, StatusCode::OK);
}

/// Advances `secs` in 20 s steps with nobody in the engine's lobby `id`, keeping the players'
/// presences and game sessions heard.
async fn wait(t: &T, id: &str, players: &[&P], secs: i64) {
    let mut left = secs;
    while left > 0 {
        let step = left.min(20);
        t.advance(step);
        left -= step;
        announce(t, id, &[]).await;
        for p in players {
            p.heard(t).await;
        }
    }
}

impl P {
    /// The launcher's reads: its presence and its game session stay live.
    async fn heard(&self, t: &T) {
        self.seat(t, Method::GET, "/seat/v1/friends", None).await;
        let bearer = format!("Bearer {}", self.session_key);
        let (s, v) = raw(
            t,
            Method::GET,
            &format!("/seat/v1/sessions/{}", self.session_id),
            &[("authorization", &bearer), ("x-fi-game", self.game)],
            None,
        )
        .await;
        assert_eq!(s, StatusCode::OK, "{v}");
    }

    async fn create(&self, t: &T, scid: &str, name: &str, body: Value) -> (StatusCode, Value) {
        let path = self.session_path(scid, name);
        self.game(t, "PUT", SD, &path, Some(body)).await
    }

    async fn pin(&self, t: &T, pin: &str) -> (StatusCode, Value) {
        let body = Some(json!({ "pin": pin }));
        self.seat(t, Method::POST, "/seat/v1/lobby/pin", body).await
    }

    /// The PIN this player's private lobby shows it.
    async fn shown_pin(&self, t: &T) -> String {
        self.roster(t).await.pin.expect("a private lobby's PIN").0
    }
}

/// A PIN of no lobby here.
fn other_pin(pin: &str) -> String {
    format!("{:06}", (pin.parse::<u32>().unwrap() + 1) % 1_000_000)
}

/// LOBBY_API.md §3.4: a private lobby's members see its PIN, nobody else does; the PIN seats a
/// stranger without an ask, idempotently, held 10 minutes; it outlives the leader and dies with
/// the lobby.
#[tokio::test]
async fn a_pin_lets_a_stranger_into_a_private_lobby() {
    let t = agent_t();
    open(&t, OPEN, "fh2", "freeroam", 8).await;
    let leader = player(&t, "Leader", "fh2", 1).await;
    let guest = player(&t, "Visitor", "fh2", 2).await;
    let (s, v) = leader
        .create(&t, FH2_SCID, SESSION, fh2_private_body())
        .await;
    assert_eq!(s, StatusCode::CREATED, "{v}");
    let pin = leader.shown_pin(&t).await;
    assert!(st::pin_format_ok(&pin), "{pin}");
    assert!(guest.roster(&t).await.pin.is_none());

    let (s, v) = guest.pin(&t, &pin).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let answer: st::SeatAnswer = serde_json::from_value(v).unwrap();
    assert_eq!(
        (answer.seat.kind.as_str(), answer.seat.lobby_id.as_str()),
        ("private", OPEN)
    );
    assert_eq!(
        answer.seat.expires_at,
        Some(t.clock.now_ms() / 1000 + st::PIN_SEAT_HOLD_SECS as i64)
    );
    assert_eq!(guest.shown_pin(&t).await, pin, "a member sees it");
    let (s, v) = guest.pin(&t, &pin).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(v["seat"]["grantId"], answer.seat.grant_id.as_str());

    // The leader leaves: the lobby, its PIN and the guest's seat stay.
    let (s, _) = leader
        .seat(&t, Method::DELETE, "/seat/v1/lobby", None)
        .await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    let r = guest.roster(&t).await;
    assert_eq!(r.leader.as_deref(), Some("Visitor"));
    assert_eq!(r.pin.unwrap().0, pin);
    // The last one leaves: the PIN opens nothing.
    guest.seat(&t, Method::DELETE, "/seat/v1/lobby", None).await;
    let (s, v) = leader.pin(&t, &pin).await;
    assert_eq!((s, code(&v)), (StatusCode::NOT_FOUND, "PIN_UNKNOWN"));
}

/// LOBBY_API.md §3.4's refusals in order, and `lobby_pin`: ten misses lock the profile out for
/// the window, even for a good PIN; good PINs never count.
#[tokio::test]
async fn pin_refusals_and_the_miss_limit() {
    let t = agent_t();
    open(&t, OPEN, "fh2", "freeroam", 2).await;
    open(&t, RACE, "fm5", "race", 16).await;
    let leader = player(&t, "Leader", "fh2", 1).await;
    let guest = player(&t, "Visitor", "fh2", 2).await;
    let third = player(&t, "Third", "fh2", 3).await;
    let racer = player(&t, "Racer", "fm5", 4).await;
    let roamer = player(&t, "Roamer", "fh3", 5).await;
    leader
        .create(&t, FH2_SCID, SESSION, fh2_private_body())
        .await;
    let pin = leader.shown_pin(&t).await;
    for bad in ["12345", "1234567", "12345a", ""] {
        let (s, v) = guest.pin(&t, bad).await;
        assert_eq!((s, code(&v)), (StatusCode::BAD_REQUEST, "REQUEST_INVALID"));
    }
    let (s, v) = racer.pin(&t, &pin).await;
    assert_eq!((s, code(&v)), (StatusCode::CONFLICT, "GAME_MISMATCH"));
    let (s, v) = roamer.pin(&t, &pin).await;
    assert_eq!((s, code(&v)), (StatusCode::CONFLICT, "PRIVATE_NOT_SERVED"));
    let (s, v) = roamer
        .seat(&t, Method::POST, "/seat/v1/lobbies", Some(json!({})))
        .await;
    assert_eq!((s, code(&v)), (StatusCode::CONFLICT, "PRIVATE_NOT_SERVED"));
    let (s, _) = guest.pin(&t, &pin).await;
    assert_eq!(s, StatusCode::OK);
    let (s, v) = third.pin(&t, &pin).await;
    assert_eq!((s, code(&v)), (StatusCode::CONFLICT, "LOBBY_FULL"));
    let (s, _) = leader
        .seat(&t, Method::DELETE, "/seat/v1/lobby/players/Visitor", None)
        .await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    let (s, v) = guest.pin(&t, &pin).await;
    assert_eq!((s, code(&v)), (StatusCode::FORBIDDEN, "BARRED"));
    let wrong = other_pin(&pin);
    for _ in 0..st::LOBBY_PIN_MISSES {
        let (s, v) = third.pin(&t, &wrong).await;
        assert_eq!((s, code(&v)), (StatusCode::NOT_FOUND, "PIN_UNKNOWN"));
    }
    let (s, v) = third.pin(&t, &pin).await;
    assert_eq!(
        (s, code(&v)),
        (StatusCode::TOO_MANY_REQUESTS, "RATE_LIMITED")
    );
    assert!(!third.roster(&t).await.in_lobby);
}

/// LOBBY_API.md §5, §6, §7 for FH2: the waiting seat is where the player's next public ticket and
/// next private create lead, the lobby's session and leader unchanged; closing the game ends it.
#[tokio::test]
async fn a_waiting_fh2_seat_is_where_the_next_online_option_leads() {
    let t = agent_t();
    open(&t, OPEN, "fh2", "freeroam", 8).await;
    let leader = player(&t, "Leader", "fh2", 1).await;
    let guest = player(&t, "Visitor", "fh2", 2).await;
    leader
        .create(&t, FH2_SCID, SESSION, fh2_private_body())
        .await;
    // Public free roam has a spare again; the guest's options must not lead there.
    open(&t, SPARE, "fh2", "freeroam", 8).await;
    let pin = leader.shown_pin(&t).await;
    guest.pin(&t, &pin).await;
    // The guest picks private free roam in the game: the same lobby, no second one.
    let name = "0B1F0C2E-7B1D-4F3A-9C2E-0D5B7E1A2C40";
    let (s, v) = guest.create(&t, FH2_SCID, name, fh2_private_body()).await;
    assert_eq!(s, StatusCode::CREATED, "{v}");
    assert_eq!(
        v["servers"]["gameServerPlatform"]["properties"]["custom"]["hostName"], "203.0.113.7",
        "{v}"
    );
    assert_eq!(t.app.lobby_counts().get("fh2-private"), Some(&1));
    let r = guest.roster(&t).await;
    assert_eq!(
        (r.lobby_id.as_deref(), r.leader.as_deref()),
        (Some(OPEN), Some("Leader"))
    );
    assert_eq!(r.seat.unwrap().game_session.unwrap().name, SESSION);
    // In the world, to Horizon Solo, then public free roam: still the same lobby.
    announce(&t, OPEN, &[&leader.xuid, &guest.xuid]).await;
    announce(&t, OPEN, &[&leader.xuid]).await;
    assert_eq!(guest.roster(&t).await.seat.unwrap().state, "reserved");
    let (s, _) = guest
        .game(
            &t,
            "PUT",
            SD,
            &guest.session_path(FH2_SCID, "tk"),
            Some(
                json!({"properties": {"system": {"matchmaking": {"targetSessionConstants":
                {"custom": {"k": 1}}}}}}),
            ),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED);
    let (s, v) = guest
        .game(
            &t,
            "POST",
            "momatch.xboxlive.com",
            &format!("/serviceconfigs/{FH2_SCID}/hoppers/FreeRoam_qos"),
            Some(
                json!({"ticketSessionRef": {"scid": FH2_SCID, "templateName": "defaultTemplate_qos",
                "name": "tk"}, "ticketAttributes": {}}),
            ),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(guest.roster(&t).await.lobby_id.as_deref(), Some(OPEN));
    // The guest closes the game while its seat waits: the seat is free again.
    let bearer = format!("Bearer {}", guest.session_key);
    let (s, v) = raw(
        &t,
        Method::DELETE,
        &format!("/seat/v1/sessions/{}", guest.session_id),
        &[("authorization", &bearer), ("x-fi-game", "fh2")],
        None,
    )
    .await;
    assert_eq!(s, StatusCode::NO_CONTENT, "{v}");
    t.app.tick();
    assert!(!guest.roster(&t).await.in_lobby);
    assert_eq!(leader.roster(&t).await.players.len(), 1);
}

/// LOBBY_API.md §6, §7 for FM5: no public matchmaking (its spare is not listed, joined or placed
/// into), and a second Create Private Match is refused with the seat unchanged.
#[tokio::test]
async fn fm5_is_private_matches_only() {
    let t = agent_t();
    open(&t, RACE, "fm5", "race", 16).await;
    let host = player(&t, "Racer", "fm5", 1).await;
    let guest = player(&t, "Rookie", "fm5", 2).await;
    let (_, v) = host.seat(&t, Method::GET, "/seat/v1/lobbies", None).await;
    assert_eq!(v["lobbies"], json!([]), "{v}");
    let join = format!("/seat/v1/lobbies/{RACE}/join");
    let (s, v) = host.seat(&t, Method::POST, &join, None).await;
    assert_eq!((s, code(&v)), (StatusCode::NOT_FOUND, "LOBBY_NOT_FOUND"));
    let (s, _) = host.create(&t, FM5_SCID, SESSION, fm5_private_body()).await;
    assert_eq!(s, StatusCode::CREATED);
    let pin = host.shown_pin(&t).await;
    let (s, v) = guest.pin(&t, &pin).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["seat"]["gameSession"]["name"], SESSION, "{v}");
    let grant = guest.roster(&t).await.seat.unwrap().grant_id;
    let other = "0B1F0C2E-7B1D-4F3A-9C2E-0D5B7E1A2C41";
    let (s, v) = guest.create(&t, FM5_SCID, other, fm5_private_body()).await;
    assert_eq!(s, StatusCode::SERVICE_UNAVAILABLE, "{v}");
    let r = guest.roster(&t).await;
    assert_eq!(r.lobby_id.as_deref(), Some(RACE));
    assert_eq!(r.seat.unwrap().grant_id, grant, "unchanged");
}
