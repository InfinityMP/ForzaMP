//! The free-roam store (LOBBY_API.md §8, §7.1; MATCHMAKING_API.md §4a): today's MPSD,
//! SmartMatch and game-server answers over fi-lobby's memory, the caller's lobby as its world,
//! the seatless gate, the §7.1 placement into an Official Lobby, and the store's bounds.

mod common;

use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{Method, Request, StatusCode};
use common::{LOBBY_A, T, T0, b64, keys};
use ed25519_dalek::{Signer, SigningKey};
use fi_lobby::clock::{Clock, FakeClock};
use fi_lobby::config::Settings;
use fi_lobby::freeroam::doc;
use fi_lobby::routes::agent::{agent_message, parse_agents};
use fi_lobby::{App, router};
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

/// A service with one trusted agent (for Official Lobbies with an engine endpoint).
fn agent_t() -> T {
    let clock = Arc::new(FakeClock::new(T0));
    let hosts = json!([{"vmId": VM, "publicKey": b64(agent_key().verifying_key().as_bytes()),
        "endpoint": ENGINE, "name": "Official", "maxWorlds": 3}])
    .to_string();
    let settings = Settings {
        agents: parse_agents(&hosts).unwrap(),
        ..common::settings()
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

async fn open_official_as(t: &T, id: &str, activity: &str) {
    let (s, v) = agent(
        t,
        Method::PUT,
        &format!("/vm/v1/agent/lobbies/{id}"),
        json!({"game": "fh2", "activity": activity, "maxPlayers": 8}),
    )
    .await;
    assert_eq!(s, StatusCode::CREATED, "{v}");
}

async fn open_official(t: &T, id: &str) {
    open_official_as(t, id, "freeroam").await;
}

struct Answer {
    status: StatusCode,
    etag: Option<String>,
    retry_after: Option<String>,
    body: Value,
}

/// One forward `ANY /vm/v1/freeroam/{host}{path}` from `ip`.
async fn fwd(
    t: &T,
    token: &str,
    ip: &str,
    method: Method,
    host: &str,
    path: &str,
    body: Option<Value>,
) -> Answer {
    let bytes = body
        .map(|b| serde_json::to_vec(&b).unwrap())
        .unwrap_or_default();
    let mut req = Request::builder()
        .method(method)
        .uri(format!("/vm/v1/freeroam/{host}{path}"))
        .header("authorization", format!("Bearer {token}"))
        .body(Body::from(bytes))
        .unwrap();
    req.extensions_mut().insert(ConnectInfo(
        format!("{ip}:40000").parse::<SocketAddr>().unwrap(),
    ));
    let res = t.router.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let header = |n: &str| {
        res.headers()
            .get(n)
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned)
    };
    let (etag, retry_after) = (header("etag"), header("retry-after"));
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    let body = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes).unwrap()
    };
    Answer {
        status,
        etag,
        retry_after,
        body,
    }
}

fn session_path(template: &str, name: &str) -> String {
    format!("/serviceconfigs/{SCID}/sessiontemplates/{template}/sessions/{name}")
}

fn address_of(d: &Value) -> String {
    let a = d["servers"]["gameServerPlatform"]["properties"]["custom"]["secureDeviceAddress"]
        .as_str()
        .unwrap();
    String::from_utf8(fi_auth::b64::std_decode(a).unwrap()).unwrap()
}

fn game_session() -> Value {
    json!({"constants": {"custom": {"gameServerPlatform": {"maxAllowedPlayers": 12}}},
        "members": {"me": {"properties": {"system": {"active": true}}}}})
}

/// The game's FreeRoam ticket session (written before the ticket) and the ticket itself.
async fn ticket(t: &T, token: &str, ip: &str, name: &str) -> Answer {
    let w = fwd(
        t,
        token,
        ip,
        Method::PUT,
        "sessiondirectory",
        &session_path("defaultTemplate_qos", name),
        Some(
            json!({"properties": {"system": {"matchmaking": {"targetSessionConstants":
            {"custom": {"k": 1}}}}}}),
        ),
    )
    .await;
    assert_eq!(w.status, StatusCode::CREATED, "{}", w.body);
    fwd(
        t,
        token,
        ip,
        Method::POST,
        "momatch",
        &format!("/serviceconfigs/{SCID}/hoppers/FreeRoam_qos"),
        Some(
            json!({"ticketSessionRef": {"scid": SCID, "templateName": "defaultTemplate_qos",
            "name": name}, "ticketAttributes": {}}),
        ),
    )
    .await
}

/// `guest` joins `host`'s lobby LOBBY_A by its code, the host accepts.
async fn seat_by_code(t: &T, host: &str, guest: &str, code: &str) {
    let (s, r) = t
        .post("/vm/v1/lobbies/requests", guest, json!({"code": code}))
        .await;
    assert_eq!(s, StatusCode::ACCEPTED, "{r}");
    let rid = r["requestId"].as_str().unwrap();
    let (s, v) = t
        .post(
            &format!("/vm/v1/requests/{rid}"),
            host,
            json!({"accept": true}),
        )
        .await;
    assert_eq!(s, StatusCode::NO_CONTENT, "{v}");
}

#[tokio::test]
async fn a_seatless_caller_gets_503_except_the_placement_requests() {
    let t = T::new();
    let p = t.player("Rider", 1).await;
    let ip = "198.51.100.1";
    // No world: a game session's write, a cluster, a FreeRoam ticket.
    for (m, host, path) in [
        (
            Method::PUT,
            "sessiondirectory",
            session_path("defaultTemplate", "abc"),
        ),
        (
            Method::POST,
            "gameserverms",
            "/titles/1/clusters".to_owned(),
        ),
    ] {
        let a = fwd(&t, &p, ip, m, host, &path, Some(game_session())).await;
        assert_eq!(a.status, StatusCode::SERVICE_UNAVAILABLE, "{path}");
        assert_eq!(a.retry_after.as_deref(), Some("5"));
        assert_eq!(a.body["code"], "SERVICE.UNAVAILABLE");
    }
    // The stateless directory, the listing and the game's ticket session are served.
    let v = fwd(
        &t,
        &p,
        ip,
        Method::POST,
        "gameserverds",
        "/titles/1/variants",
        None,
    )
    .await;
    assert_eq!(v.status, StatusCode::OK);
    assert_eq!(v.body["gsiSets"][0]["maxAllowedPlayers"], "12");
    assert_eq!(v.etag.as_deref(), Some("\"1\""));
    let q = fwd(&t, &p, ip, Method::GET, "gameserverds", "/qosservers", None).await;
    assert_eq!(q.body["qosServers"][0]["serverFqdn"], "qos.fh2net.local");
    let l = fwd(
        &t,
        &p,
        ip,
        Method::GET,
        "sessiondirectory",
        &format!("/serviceconfigs/{SCID}/sessiontemplates/t/sessions"),
        None,
    )
    .await;
    assert_eq!(l.body, json!({"results": []}));
    // No Official Lobby to place in: the ticket is today's 503.
    let a = ticket(&t, &p, ip, "tk1").await;
    assert_eq!(a.status, StatusCode::SERVICE_UNAVAILABLE, "{}", a.body);
    assert_eq!(a.retry_after.as_deref(), Some("5"));
}

#[tokio::test]
async fn the_host_writes_its_sessions_with_its_own_engine_as_server() {
    let t = T::new();
    let host = t.player("Hostess", 1).await;
    let other = t.player("Rival", 2).await;
    t.host(&host, LOBBY_A).await;
    let ip = "198.51.100.1";
    let path = session_path("defaultTemplate", "S1");
    let w = fwd(
        &t,
        &host,
        ip,
        Method::PUT,
        "sessiondirectory",
        &path,
        Some(game_session()),
    )
    .await;
    assert_eq!(w.status, StatusCode::CREATED, "{}", w.body);
    assert_eq!(w.etag.as_deref(), Some("\"1\""));
    assert_eq!(address_of(&w.body), "fh2inf:127.0.0.1:5101");
    assert_eq!(w.body["contractVersion"], 105);
    assert_eq!(w.body["membersInfo"]["count"], 1);
    assert_eq!(w.body["members"]["0"]["gamertag"], "Hostess");
    assert_eq!(
        w.body["members"]["0"]["deviceToken"]
            .as_str()
            .unwrap()
            .len(),
        32
    );
    // The next write merges: 200 and the next revision; the server's fields stay the server's.
    let w2 = fwd(
        &t,
        &host,
        ip,
        Method::POST,
        "sessiondirectory",
        &path,
        Some(json!({"servers": {"gameServerPlatform": {"evil": 1}}, "properties": {"custom": {"k": 2}}})),
    )
    .await;
    assert_eq!(
        (w2.status, w2.etag.as_deref()),
        (StatusCode::OK, Some("\"2\""))
    );
    assert_eq!(address_of(&w2.body), "fh2inf:127.0.0.1:5101");
    assert_eq!(w2.body["properties"]["custom"]["k"], 2);
    let r = fwd(&t, &host, ip, Method::GET, "sessiondirectory", &path, None).await;
    assert_eq!(
        (r.status, r.body["properties"]["custom"]["k"].clone()),
        (StatusCode::OK, json!(2))
    );
    // Owner-only: another player's live session does not exist for it.
    t.host(&other, common::LOBBY_B).await;
    let o = fwd(
        &t,
        &other,
        "198.51.100.2",
        Method::GET,
        "sessiondirectory",
        &path,
        None,
    )
    .await;
    assert_eq!(
        (o.status, o.body.clone()),
        (StatusCode::NOT_FOUND, json!({}))
    );
    let o = fwd(
        &t,
        &other,
        "198.51.100.2",
        Method::DELETE,
        "sessiondirectory",
        &path,
        None,
    )
    .await;
    assert_eq!(
        (o.status, o.body.clone()),
        (StatusCode::NOT_FOUND, json!({}))
    );
    let o = fwd(
        &t,
        &other,
        "198.51.100.2",
        Method::PUT,
        "sessiondirectory",
        &path,
        Some(game_session()),
    )
    .await;
    assert_eq!(o.status, StatusCode::NOT_FOUND);
    // Refusals: not an object, over 128 KiB, a malformed key, another path.
    let bad = fwd(
        &t,
        &host,
        ip,
        Method::PUT,
        "sessiondirectory",
        &path,
        Some(json!([1])),
    )
    .await;
    assert_eq!(
        (bad.status, bad.body["details"]["field"].clone()),
        (StatusCode::BAD_REQUEST, json!("body"))
    );
    let big = fwd(
        &t,
        &host,
        ip,
        Method::PUT,
        "sessiondirectory",
        &path,
        Some(json!({"properties": {"custom": {"x": "y".repeat(130 << 10)}}})),
    )
    .await;
    assert_eq!(big.status, StatusCode::PAYLOAD_TOO_LARGE);
    let key = fwd(
        &t,
        &host,
        ip,
        Method::GET,
        "sessiondirectory",
        &session_path("defaultTemplate", "a%20b"),
        None,
    )
    .await;
    assert_eq!(key.status, StatusCode::BAD_REQUEST);
    let ns = fwd(
        &t,
        &host,
        ip,
        Method::GET,
        "sessiondirectory",
        "/elsewhere",
        None,
    )
    .await;
    assert_eq!(
        (
            ns.status,
            ns.body["code"].clone(),
            ns.body["details"]["host"].clone()
        ),
        (
            StatusCode::NOT_FOUND,
            json!("GAME.NOT_SERVED"),
            json!("sessiondirectory.xboxlive.com")
        )
    );
    // DELETE ends it; a cluster names the host's engine.
    let d = fwd(
        &t,
        &host,
        ip,
        Method::DELETE,
        "sessiondirectory",
        &path,
        None,
    )
    .await;
    assert_eq!(d.status, StatusCode::NO_CONTENT);
    let r = fwd(&t, &host, ip, Method::GET, "sessiondirectory", &path, None).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    let c = fwd(
        &t,
        &host,
        ip,
        Method::POST,
        "gameserverms",
        "/titles/1/clusters",
        Some(json!({"sessionId": "x/S1"})),
    )
    .await;
    assert_eq!(
        (c.status, c.body["hostName"].clone()),
        (StatusCode::OK, json!("127.0.0.1"))
    );
    assert_eq!(c.body["fulfillmentState"], "Fulfilled");
}

#[tokio::test]
async fn a_freeroam_ticket_is_found_at_once_with_a_target_of_the_callers_own() {
    let t = T::new();
    let host = t.player("Hostess", 1).await;
    t.host(&host, LOBBY_A).await;
    let ip = "198.51.100.1";
    let a = ticket(&t, &host, ip, "tk1").await;
    assert_eq!(a.status, StatusCode::OK, "{}", a.body);
    assert_eq!(a.body["waitTime"], 0);
    let id = a.body["ticketId"].as_str().unwrap();
    let hopper = format!("/serviceconfigs/{SCID}/hoppers/FreeRoam_qos");
    let d = fwd(
        &t,
        &host,
        ip,
        Method::GET,
        "momatch",
        &format!("{hopper}/tickets/{id}"),
        None,
    )
    .await;
    assert_eq!(d.body["ticketStatus"], "found");
    let target = d.body["targetSessionRef"]["name"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(target.starts_with("fh2inf-freeroam_qos-") && target.len() == 20 + 32);
    // The ticket session says found; the target has the caller reserved and its engine as server.
    let ts = fwd(
        &t,
        &host,
        ip,
        Method::GET,
        "sessiondirectory",
        &session_path("defaultTemplate_qos", "tk1"),
        None,
    )
    .await;
    assert_eq!(
        ts.body["servers"]["matchmaking"]["properties"]["system"]["status"],
        "found"
    );
    let tg = fwd(
        &t,
        &host,
        ip,
        Method::GET,
        "sessiondirectory",
        &session_path("defaultTemplate_qos", &target),
        None,
    )
    .await;
    assert_eq!(tg.status, StatusCode::OK);
    assert_eq!(tg.body["members"]["0"]["reserved"], true);
    assert_eq!(tg.body["constants"]["custom"]["k"], 1);
    assert_eq!(tg.body["constants"]["system"]["maxMembersCount"], 12);
    assert_eq!(address_of(&tg.body), "fh2inf:127.0.0.1:5101");
    let st = fwd(
        &t,
        &host,
        ip,
        Method::GET,
        "momatch",
        &format!("{hopper}/stats"),
        None,
    )
    .await;
    assert_eq!(
        st.body,
        json!({"name": "FreeRoam_qos", "waitTime": 0, "population": 1})
    );
    let del = fwd(
        &t,
        &host,
        ip,
        Method::DELETE,
        "momatch",
        &format!("{hopper}/tickets/{id}"),
        None,
    )
    .await;
    assert_eq!(del.status, StatusCode::NO_CONTENT);
    let gone = fwd(
        &t,
        &host,
        ip,
        Method::GET,
        "momatch",
        &format!("{hopper}/tickets/{id}"),
        None,
    )
    .await;
    assert_eq!(
        (gone.status, gone.body.clone()),
        (StatusCode::NOT_FOUND, json!({}))
    );
    // Car meet without its Location, another hopper: not served.
    for h in ["CarMeet_qos", "Showdown_qos"] {
        let a = fwd(
            &t,
            &host,
            ip,
            Method::POST,
            "momatch",
            &format!("/serviceconfigs/{SCID}/hoppers/{h}"),
            Some(
                json!({"ticketSessionRef": {"templateName": "defaultTemplate_qos", "name": "tk1"}}),
            ),
        )
        .await;
        assert_eq!(
            a.body["details"],
            json!({"host": "momatch.xboxlive.com", "hopper": h})
        );
    }
    // A ticket without its session reference; a session that is not the caller's.
    let a = fwd(
        &t,
        &host,
        ip,
        Method::POST,
        "momatch",
        &hopper,
        Some(json!({})),
    )
    .await;
    assert_eq!(a.body["details"]["field"], "ticketSessionRef");
    let a = fwd(
        &t,
        &host,
        ip,
        Method::POST,
        "momatch",
        &hopper,
        Some(json!({"ticketSessionRef": {"templateName": "defaultTemplate_qos", "name": "nope"}})),
    )
    .await;
    assert_eq!(
        (a.status, a.body.clone()),
        (StatusCode::NOT_FOUND, json!({}))
    );
}

#[tokio::test]
async fn a_car_meet_ticket_leaves_its_ticket_session_unfound() {
    let t = T::new();
    let host = t.player("Hostess", 1).await;
    t.host(&host, LOBBY_A).await;
    let ip = "198.51.100.1";
    let w = fwd(
        &t,
        &host,
        ip,
        Method::PUT,
        "sessiondirectory",
        &session_path("defaultTemplate_qos", "cm"),
        Some(json!({"constants": {"custom": {"hopperId": 3, "gameServerPlatform": {}}}})),
    )
    .await;
    assert_eq!(w.status, StatusCode::CREATED);
    assert!(
        w.body["servers"].get("gameServerPlatform").is_none(),
        "a car meet ticket session never gets a server"
    );
    let a = fwd(
        &t,
        &host,
        ip,
        Method::POST,
        "momatch",
        &format!("/serviceconfigs/{SCID}/hoppers/CarMeet_qos"),
        Some(
            json!({"ticketSessionRef": {"templateName": "defaultTemplate_qos", "name": "cm"},
            "ticketAttributes": {"Location": "Nice"}}),
        ),
    )
    .await;
    assert_eq!(a.status, StatusCode::OK, "{}", a.body);
    let id = a.body["ticketId"].as_str().unwrap();
    let d = fwd(
        &t,
        &host,
        ip,
        Method::GET,
        "momatch",
        &format!("/serviceconfigs/{SCID}/hoppers/CarMeet_qos/tickets/{id}"),
        None,
    )
    .await;
    assert_eq!(
        d.body["targetSessionRef"]["templateName"],
        "defaultTemplate"
    );
    let ts = fwd(
        &t,
        &host,
        ip,
        Method::GET,
        "sessiondirectory",
        &session_path("defaultTemplate_qos", "cm"),
        None,
    )
    .await;
    assert!(ts.body["servers"].get("matchmaking").is_none());
}

#[tokio::test]
async fn a_seated_joiner_is_sent_to_the_host_and_its_rows_go_with_the_lobby() {
    let t = T::new();
    let host = t.player("Hostess", 1).await;
    let guest = t.player("Wanderer", 2).await;
    let hosted = t.host(&host, LOBBY_A).await;
    seat_by_code(&t, &host, &guest, hosted["code"].as_str().unwrap()).await;
    let gip = "203.0.113.50";
    let path = session_path("defaultTemplate", "G1");
    let w = fwd(
        &t,
        &guest,
        gip,
        Method::PUT,
        "sessiondirectory",
        &path,
        Some(game_session()),
    )
    .await;
    assert_eq!(w.status, StatusCode::CREATED, "{}", w.body);
    // The host's public address as the VM observed its create (common::T posts from .1).
    assert_eq!(address_of(&w.body), "fh2inf:198.51.100.1:5101");
    let a = ticket(&t, &guest, gip, "gt").await;
    assert_eq!(a.status, StatusCode::OK, "{}", a.body);
    // The lobby ends: its rows are gone, and the guest is seatless again.
    let (s, _) = t
        .call(
            Method::DELETE,
            &format!("/vm/v1/lobbies/{LOBBY_A}"),
            Some(&host),
            "198.51.100.1",
            None,
        )
        .await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    let r = fwd(
        &t,
        &guest,
        gip,
        Method::GET,
        "sessiondirectory",
        &path,
        None,
    )
    .await;
    assert_eq!(r.status, StatusCode::SERVICE_UNAVAILABLE);
    let host_ts = fwd(
        &t,
        &guest,
        gip,
        Method::GET,
        "sessiondirectory",
        &session_path("defaultTemplate_qos", "gt"),
        None,
    )
    .await;
    assert_eq!(
        host_ts.status,
        StatusCode::NOT_FOUND,
        "written in the lobby, gone with it"
    );
    assert_eq!(
        t.app.freeroam_counts(),
        (0, 0),
        "no session or ticket of the lobby is left"
    );
}

#[tokio::test]
async fn in_game_matchmaking_places_a_seatless_caller_in_an_official_lobby() {
    let t = agent_t();
    open_official(&t, OFFICIAL).await;
    let p = t.player("Rider", 1).await;
    let ip = "198.51.100.9";
    let a = ticket(&t, &p, ip, "tk").await;
    assert_eq!(a.status, StatusCode::OK, "{}", a.body);
    let placed = t.events_of(&p, "official_placed").await;
    assert_eq!(placed.len(), 1);
    assert_eq!(placed[0]["data"]["lobbyId"], OFFICIAL);
    assert_eq!(placed[0]["data"]["grant"]["pool"], false);
    let seat = t.get("/vm/v1/seat", &p).await.1;
    assert_eq!(
        (
            seat["seat"]["lobbyId"].clone(),
            seat["seat"]["state"].clone()
        ),
        (json!(OFFICIAL), json!("reserved"))
    );
    // The target names the Official engine; the seat now serves every forward.
    let id = a.body["ticketId"].as_str().unwrap();
    let d = fwd(
        &t,
        &p,
        ip,
        Method::GET,
        "momatch",
        &format!("/serviceconfigs/{SCID}/hoppers/FreeRoam_qos/tickets/{id}"),
        None,
    )
    .await;
    let target = d.body["targetSessionRef"]["name"].as_str().unwrap();
    let tg = fwd(
        &t,
        &p,
        ip,
        Method::GET,
        "sessiondirectory",
        &session_path("defaultTemplate_qos", target),
        None,
    )
    .await;
    assert_eq!(address_of(&tg.body), format!("fh2inf:{ENGINE}"));
    let w = fwd(
        &t,
        &p,
        ip,
        Method::PUT,
        "sessiondirectory",
        &session_path("defaultTemplate", "x"),
        Some(game_session()),
    )
    .await;
    assert_eq!(address_of(&w.body), format!("fh2inf:{ENGINE}"));
    // A second ticket routes to the same seat: no second placement.
    let a = ticket(&t, &p, ip, "tk2").await;
    assert_eq!(a.status, StatusCode::OK);
    assert_eq!(t.events_of(&p, "official_placed").await.len(), 1);
}

/// A seatless caller's car meet or Road Trip ticket on `hopper`, from its own ticket session.
async fn hopper_ticket(t: &T, token: &str, ip: &str, name: &str, hopper: &str) -> Answer {
    let w = fwd(
        t,
        token,
        ip,
        Method::PUT,
        "sessiondirectory",
        &session_path("defaultTemplate_qos", name),
        Some(json!({"constants": {"custom": {"gameServerPlatform": {}}}})),
    )
    .await;
    assert_eq!(w.status, StatusCode::CREATED, "{}", w.body);
    fwd(
        t,
        token,
        ip,
        Method::POST,
        "momatch",
        &format!("/serviceconfigs/{SCID}/hoppers/{hopper}"),
        Some(
            json!({"ticketSessionRef": {"templateName": "defaultTemplate_qos", "name": name},
            "ticketAttributes": {"Location": "Nice"}}),
        ),
    )
    .await
}

#[tokio::test]
async fn a_seatless_car_meet_or_road_trip_ticket_is_placed_in_a_lobby_of_that_activity() {
    let t = agent_t();
    let carmeet = "7f1c1d0e-0000-4000-8000-0000000000c2";
    let roadtrip = "7f1c1d0e-0000-4000-8000-0000000000c3";
    // Only a free roam lobby: a car meet never lands in it (today's 503).
    open_official(&t, OFFICIAL).await;
    let p = t.player("Rider", 1).await;
    let a = hopper_ticket(&t, &p, "198.51.100.9", "cm0", "CarMeet_qos").await;
    assert_eq!(a.status, StatusCode::SERVICE_UNAVAILABLE, "{}", a.body);
    assert!(t.events_of(&p, "official_placed").await.is_empty());
    // The car meet lobby opens: the same ask is placed there (the 3.x auto-join).
    open_official_as(&t, carmeet, "carmeet").await;
    let a = hopper_ticket(&t, &p, "198.51.100.9", "cm1", "CarMeet_qos").await;
    assert_eq!(a.status, StatusCode::OK, "{}", a.body);
    let placed = t.events_of(&p, "official_placed").await;
    assert_eq!(placed.len(), 1);
    assert_eq!(placed[0]["data"]["lobbyId"], carmeet);
    let seat = t.get("/vm/v1/seat", &p).await.1;
    assert_eq!(seat["seat"]["lobbyId"], carmeet);
    // A Road Trip ticket of a seatless player lands in the Road Trip lobby.
    open_official_as(&t, roadtrip, "roadtrip").await;
    let q = t.player("Driver", 2).await;
    let a = hopper_ticket(&t, &q, "198.51.100.10", "rt", "RoadTrip_qos").await;
    assert_eq!(a.status, StatusCode::OK, "{}", a.body);
    let placed = t.events_of(&q, "official_placed").await;
    assert_eq!(placed.len(), 1);
    assert_eq!(placed[0]["data"]["lobbyId"], roadtrip);
}

/// The status answer of ticket `id` on `hopper`.
async fn read_ticket(t: &T, token: &str, ip: &str, hopper: &str, id: &str) -> Value {
    let a = fwd(
        t,
        token,
        ip,
        Method::GET,
        "momatch",
        &format!("/serviceconfigs/{SCID}/hoppers/{hopper}/tickets/{id}"),
        None,
    )
    .await;
    assert_eq!(a.status, StatusCode::OK, "{}", a.body);
    a.body
}

#[tokio::test]
async fn players_in_free_roam_move_to_one_road_trip_lobby_when_their_tickets_are_taken() {
    let t = agent_t();
    let roadtrip = "7f1c1d0e-0000-4000-8000-0000000000c3";
    open_official(&t, OFFICIAL).await;
    let players = [
        (t.player("Rider", 1).await, "198.51.100.9"),
        (t.player("Driver", 2).await, "198.51.100.10"),
    ];
    let lobby_of = async |p: &str| t.get("/vm/v1/seat", p).await.1["seat"]["lobbyId"].clone();
    for (p, ip) in &players {
        assert_eq!(
            ticket(&t, p, ip, &format!("fr-{ip}")).await.status,
            StatusCode::OK
        );
        assert_eq!(lobby_of(p).await, OFFICIAL);
    }
    // No Road Trip lobby: refused, and the free roam seat stays.
    let (p, ip) = &players[0];
    let a = hopper_ticket(&t, p, ip, "rt0", "RoadTrip_qos").await;
    assert_eq!(a.status, StatusCode::SERVICE_UNAVAILABLE, "{}", a.body);
    assert_eq!(lobby_of(p).await, OFFICIAL);

    open_official_as(&t, roadtrip, "roadtrip").await;
    for (p, ip) in &players {
        let a = hopper_ticket(&t, p, ip, &format!("rt-{ip}"), "RoadTrip_qos").await;
        assert_eq!(a.status, StatusCode::OK, "{}", a.body);
        // The game still plays in free roam until it reads the found ticket.
        assert_eq!(lobby_of(p).await, OFFICIAL);
        let id = a.body["ticketId"].as_str().unwrap();
        for _ in 0..2 {
            let d = read_ticket(&t, p, ip, "RoadTrip_qos", id).await;
            assert_eq!(d["ticketStatus"], "found");
            assert_eq!(lobby_of(p).await, roadtrip);
        }
        assert_eq!(t.events_of(p, "official_placed").await.len(), 2);
    }
    // And back: a free roam ticket leaves the Road Trip lobby the same way.
    let (p, ip) = &players[0];
    let a = ticket(&t, p, ip, "fr2").await;
    assert_eq!(a.status, StatusCode::OK, "{}", a.body);
    let id = a.body["ticketId"].as_str().unwrap();
    read_ticket(&t, p, ip, "FreeRoam_qos", id).await;
    assert_eq!(lobby_of(p).await, OFFICIAL);
}

#[tokio::test]
async fn a_found_ticket_searches_again_when_its_lobby_filled_up() {
    let t = agent_t();
    let roadtrip = "7f1c1d0e-0000-4000-8000-0000000000c3";
    open_official(&t, OFFICIAL).await;
    open_official_as(&t, roadtrip, "roadtrip").await;
    let ip = "198.51.100.9";
    let p = t.player("Rider", 1).await;
    assert_eq!(ticket(&t, &p, ip, "fr").await.status, StatusCode::OK);
    let a = hopper_ticket(&t, &p, ip, "rt", "RoadTrip_qos").await;
    let id = a.body["ticketId"].as_str().unwrap();
    // The last seats go to others between the ticket and the game's read of it.
    for n in 0..8 {
        let q = t.player(&format!("Other{n}"), 10 + n).await;
        let a = hopper_ticket(
            &t,
            &q,
            &format!("198.51.100.{}", 20 + n),
            &format!("rt{n}"),
            "RoadTrip_qos",
        )
        .await;
        assert_eq!(a.status, StatusCode::OK, "{}", a.body);
    }
    let d = read_ticket(&t, &p, ip, "RoadTrip_qos", id).await;
    assert_eq!(d["ticketStatus"], "searching");
    assert_eq!(
        t.get("/vm/v1/seat", &p).await.1["seat"]["lobbyId"],
        OFFICIAL
    );
}

#[tokio::test]
async fn each_name_keeps_sixteen_live_sessions_and_they_lapse_after_30_minutes() {
    let t = T::new();
    let host = t.player("Hostess", 1).await;
    t.host(&host, LOBBY_A).await;
    let ip = "198.51.100.1";
    for i in 0..17 {
        let w = fwd(
            &t,
            &host,
            ip,
            Method::PUT,
            "sessiondirectory",
            &session_path("t", &format!("s{i}")),
            Some(json!({})),
        )
        .await;
        assert_eq!(w.status, StatusCode::CREATED);
        t.clock.advance_ms(1);
    }
    let first = fwd(
        &t,
        &host,
        ip,
        Method::GET,
        "sessiondirectory",
        &session_path("t", "s0"),
        None,
    )
    .await;
    assert_eq!(first.status, StatusCode::NOT_FOUND, "the oldest expired");
    let last = fwd(
        &t,
        &host,
        ip,
        Method::GET,
        "sessiondirectory",
        &session_path("t", "s16"),
        None,
    )
    .await;
    assert_eq!(last.status, StatusCode::OK);
    // Keep the lobby alive past 30 minutes; the sessions lapse.
    for _ in 0..62 {
        t.clock.advance_secs(30);
        let (s, v) = t
            .call(
                Method::PUT,
                &format!("/vm/v1/lobbies/{LOBBY_A}"),
                Some(&host),
                ip,
                Some(json!({"peers": []})),
            )
            .await;
        assert_eq!(s, StatusCode::OK, "{v}");
    }
    let lapsed = fwd(
        &t,
        &host,
        ip,
        Method::GET,
        "sessiondirectory",
        &session_path("t", "s5"),
        None,
    )
    .await;
    assert_eq!(lapsed.status, StatusCode::NOT_FOUND);
}

#[test]
fn the_documents_keep_the_platforms_bytes() {
    let v4: SocketAddr = "192.0.2.10:5101".parse().unwrap();
    assert_eq!(
        doc::secure_device_address(&v4),
        "ZmgyaW5mOjE5Mi4wLjIuMTA6NTEwMQ=="
    );
    let v6: SocketAddr = "[2001:db8::1]:5101".parse().unwrap();
    assert_eq!(
        doc::secure_device_address(&v6),
        "ZmgyaW5mOlsyMDAxOmRiODo6MV06NTEwMQ=="
    );
    assert_eq!(
        doc::game_tag(Some("Abcdefghijklmnopqrst#12345"), 1),
        "Abcdefghi#12345"
    );
    assert_eq!(doc::game_tag(None, 2_535_100_000_001_234), "Driver 1234");
    assert_eq!(doc::iso_ms(1_792_245_600_123), "2026-10-17T14:00:00.123Z");
    let big = json!({ "a": vec![json!(1e308); 900] });
    assert_eq!(
        doc::storable(&big, 128 << 10),
        Err(doc::Unstorable::TooLarge)
    );
    assert_eq!(
        doc::storable(&json!({"a": "x\u{0}y"}), 128 << 10),
        Err(doc::Unstorable::Nul)
    );
    let none = doc::cluster(None, &doc::FH2_SESSION);
    assert_eq!(none["secureDeviceAddress"], doc::PLACEHOLDER_ADDRESS);
    let fm5 = doc::variants(&doc::FM5_SESSION);
    assert_eq!(fm5["gsiSets"][0]["maxAllowedPlayers"], "16");
    // the FM5 and FH2 profiles are the platform's, chosen by the session's game
    assert_eq!(doc::SessionProfile::of("fm5"), &doc::FM5_SESSION);
    assert_eq!(doc::SessionProfile::of("fh2"), &doc::FH2_SESSION);
}

#[tokio::test]
async fn an_official_group_session_is_read_by_its_members_only() {
    let t = agent_t();
    let carmeet = "7f1c1d0e-0000-4000-8000-0000000000c1";
    open_official_as(&t, carmeet, "carmeet").await;
    let mut players = Vec::new();
    for (name, n) in [("Alice", 1u8), ("Bobby", 2)] {
        let tok = t.player(name, n).await;
        let (s, v) = t
            .post(&format!("/vm/v1/official/{carmeet}/join"), &tok, json!({}))
            .await;
        assert_eq!(s, StatusCode::OK, "{v}");
        let x = fi_lobby::grant::verify(
            &[(
                "g1".to_owned(),
                *ed25519_dalek::SigningKey::from_bytes(&[common::GRANT_SEED; 32])
                    .verifying_key()
                    .as_bytes(),
            )],
            &serde_json::from_value(v["relay"].clone()).unwrap(),
            t.clock.now_ms() / 1000,
        )
        .unwrap()
        .xuid;
        players.push((tok, x));
    }
    let xs: Vec<&str> = players.iter().map(|(_, x)| x.as_str()).collect();
    let (s, _) = agent(
        &t,
        Method::POST,
        &format!("/vm/v1/agent/lobbies/{carmeet}/announce"),
        json!({"peers": xs}),
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    let (s, g) = agent(
        &t,
        Method::POST,
        &format!("/vm/v1/agent/lobbies/{carmeet}/game-sessions"),
        json!({"kind": "freeroam", "xuids": xs}),
    )
    .await;
    assert_eq!(s, StatusCode::CREATED, "{g}");
    let path = format!(
        "/serviceconfigs/{}/sessiontemplates/{}/sessions/{}",
        g["scid"].as_str().unwrap(),
        g["templateName"].as_str().unwrap(),
        g["name"].as_str().unwrap()
    );
    // Bobby reads it: himself first, nobody named host, the engine as server.
    let r = fwd(
        &t,
        &players[1].0,
        "198.51.100.2",
        Method::GET,
        "sessiondirectory",
        &path,
        None,
    )
    .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.body);
    assert_eq!(
        r.body["members"]["0"]["constants"]["system"]["xuid"],
        players[1].1.as_str()
    );
    assert_eq!(r.body["membersInfo"]["count"], 2);
    assert!(
        r.body.get(doc::FI_OFFICIAL).is_none(),
        "server-only fields never answered"
    );
    assert_eq!(address_of(&r.body), format!("fh2inf:{ENGINE}"));
    // Alice marks herself active (a member write); a stranger sees nothing.
    let w = fwd(
        &t,
        &players[0].0,
        "198.51.100.1",
        Method::PUT,
        "sessiondirectory",
        &path,
        Some(json!({"members": {"me": {"properties": {"system": {"active": true}}}}})),
    )
    .await;
    assert_eq!(w.status, StatusCode::OK, "{}", w.body);
    assert_eq!(
        w.body["members"]["0"]["properties"]["system"]["active"],
        true
    );
    let stranger = t.player("Carol", 3).await;
    let (s, _) = t
        .post(
            &format!("/vm/v1/official/{carmeet}/join"),
            &stranger,
            json!({}),
        )
        .await;
    assert_eq!(s, StatusCode::OK);
    let n = fwd(
        &t,
        &stranger,
        "198.51.100.3",
        Method::GET,
        "sessiondirectory",
        &path,
        None,
    )
    .await;
    assert_eq!(
        (n.status, n.body.clone()),
        (StatusCode::NOT_FOUND, json!({}))
    );
}
