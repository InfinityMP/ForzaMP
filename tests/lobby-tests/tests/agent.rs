//! The Official Lobbies agent routes (`/vm/v1/agent/*`, LOBBY_API.md §7; WORLDS_OFFICIAL.md §4):
//! the signature exactly as matchmaking's (the §4.2 vectors), the one 401, lobbies of the agent's
//! own VM only, announce seating official seats so they outlive the 10 min hold, release, kick,
//! the 45 s TTL and a car meet's group lobby.

mod common;

use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{Method, Request, StatusCode};
use common::{T, T0, b64, keys};
use ed25519_dalek::{Signer, SigningKey};
use fi_lobby::clock::{Clock, FakeClock};
use fi_lobby::config::Settings;
use fi_lobby::routes::agent::{AgentHost, agent_message, parse_agents, verify_agent};
use fi_lobby::{App, router};
use fi_registry::Registry;
use http_body_util::BodyExt;
use serde_json::{Value, json};
use std::net::SocketAddr;
use std::sync::Arc;
use tower::ServiceExt;

const VM: &str = "local-mac";
const OTHER_VM: &str = "vm-other";
const CARMEET: &str = "7f1c1d0e-0000-4000-8000-0000000000c1";
const FREEROAM: &str = "7f1c1d0e-0000-4000-8000-0000000000f1";

fn vector_key() -> SigningKey {
    SigningKey::from_bytes(&std::array::from_fn(|i| i as u8))
}

fn other_key() -> SigningKey {
    SigningKey::from_bytes(&[0x5a; 32])
}

fn hosts_json() -> String {
    json!([
        {"vmId": VM, "publicKey": b64(vector_key().verifying_key().as_bytes()),
         "endpoint": "203.0.113.7:5200", "name": "Official", "maxWorlds": 3},
        {"vmId": OTHER_VM, "publicKey": b64(other_key().verifying_key().as_bytes()),
         "endpoint": "203.0.113.8:5200", "name": "Other", "maxWorlds": 3},
    ])
    .to_string()
}

fn agent_t() -> T {
    agent_t_with(parse_agents(&hosts_json()).unwrap())
}

fn agent_t_with(agents: Vec<AgentHost>) -> T {
    agent_t_games(agents, vec!["fh2".into()])
}

fn agent_t_games(agents: Vec<AgentHost>, games: Vec<String>) -> T {
    let clock = Arc::new(FakeClock::new(T0));
    let settings = Settings {
        agents,
        games,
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

/// One agent call signed by `key` as `vm` at the service clock (+ `skew` seconds).
async fn agent_call(
    t: &T,
    key: &SigningKey,
    vm: &str,
    method: Method,
    path: &str,
    body: Option<Value>,
    skew: i64,
) -> (StatusCode, Value) {
    let bytes = body
        .map(|b| serde_json::to_vec(&b).unwrap())
        .unwrap_or_default();
    let secs = (t.clock.now_ms() / 1000 + skew).to_string();
    let sig = b64(&key
        .sign(&agent_message(method.as_str(), path, &secs, &bytes))
        .to_bytes());
    let mut req = Request::builder()
        .method(method)
        .uri(path)
        .header("fi-world-agent", format!("v1 {vm} {secs} {sig}"))
        .header("content-type", "application/json")
        .body(Body::from(bytes))
        .unwrap();
    let addr: SocketAddr = "203.0.113.7:40000".parse().unwrap();
    req.extensions_mut().insert(ConnectInfo(addr));
    let res = t.router.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    let v = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes).unwrap_or(Value::Null)
    };
    (status, v)
}

async fn as_vm(t: &T, method: Method, path: &str, body: Option<Value>) -> (StatusCode, Value) {
    agent_call(t, &vector_key(), VM, method, path, body, 0).await
}

fn lobby_path(id: &str) -> String {
    format!("/vm/v1/agent/lobbies/{id}")
}

async fn open(t: &T, id: &str, activity: &str) -> Value {
    let (s, v) = as_vm(
        t,
        Method::PUT,
        &lobby_path(id),
        Some(json!({"game": "fh2", "activity": activity, "maxPlayers": 8})),
    )
    .await;
    assert_eq!(s, StatusCode::CREATED, "{v}");
    v
}

async fn announce(t: &T, id: &str, peers: &[&str]) -> (StatusCode, Value) {
    as_vm(
        t,
        Method::POST,
        &format!("{}/announce", lobby_path(id)),
        Some(json!({"peers": peers})),
    )
    .await
}

/// Registers `name` and joins Official Lobby `id`: (token, xuid).
async fn joiner(t: &T, name: &str, device: u8, id: &str) -> (String, String) {
    let ip = format!("198.51.100.{device}");
    let v = t.register(name, device, &ip).await;
    let token = v["token"].as_str().unwrap().to_owned();
    let xuid = v["xuid"].as_str().unwrap().to_owned();
    let (s, g) = t
        .post(&format!("/vm/v1/official/{id}/join"), &token, json!({}))
        .await;
    assert_eq!(s, StatusCode::OK, "{g}");
    (token, xuid)
}

#[test]
fn the_signature_is_worlds_official_4_2() {
    const V1_HEADER: &str = "v1 local-mac 1793750400 mAV+0LE5h39r4oF4WEhXo9Cpwv0L784vSs05hM2/vc9CuE/MBIrkFpzlH6xd04nUOaIrplacH2/sv5P+L547Cg==";
    const V2_PATH: &str = "/mm/v1/official/worlds/01900000-0000-7000-8000-000000000001";
    const V2_BODY: &str = r#"{"game":"fh2","mode":"noob","activity":"freeroam","maxPlayers":12}"#;
    const V2_HEADER: &str = "v1 local-mac 1793750415 OR7d/J4aZ1ksGXMhO2+rikYTJ360YjooL5e/q7ZC91Fd+/lvVTuUVhiighFKYiIWcZsoGy7lt5lcsnhlXxBBBw==";
    assert_eq!(
        b64(vector_key().verifying_key().as_bytes()),
        "A6EHv/POEL4dcN0Y50vAmWfk1jCbpQ1fHdyGZBJVMbg="
    );
    let hosts: Vec<AgentHost> = parse_agents(&hosts_json()).unwrap();
    let hello = "/mm/v1/official/hello";
    let at = 1_793_750_400;
    for skew in [-30, 0, 30] {
        assert!(verify_agent(&hosts, Some(V1_HEADER), "GET", hello, b"", at + skew).is_some());
        assert!(
            verify_agent(
                &hosts,
                Some(V2_HEADER),
                "PUT",
                V2_PATH,
                V2_BODY.as_bytes(),
                at + 15 + skew
            )
            .is_some()
        );
    }
    for skew in [-31, 31] {
        assert!(verify_agent(&hosts, Some(V1_HEADER), "GET", hello, b"", at + skew).is_none());
    }
    let sig = V1_HEADER.rsplit(' ').next().unwrap();
    for bad in [
        format!("v2 local-mac 1793750400 {sig}"),
        format!("v1 vm-other 1793750400 {sig}"),
        format!("v1 local-mac 01793750400 {sig}"),
        format!("v1 local-mac +1793750400 {sig}"),
        format!("v1  local-mac 1793750400 {sig}"),
        format!("v1 local-mac 1793750400 {sig} x"),
        format!("v1 local-mac 1793750400 {}", sig.trim_end_matches('=')),
        "v1 local-mac 1793750400".to_owned(),
        String::new(),
    ] {
        assert!(
            verify_agent(&hosts, Some(&bad), "GET", hello, b"", at).is_none(),
            "{bad}"
        );
    }
    assert!(verify_agent(&hosts, Some(V1_HEADER), "POST", hello, b"", at).is_none());
    assert!(verify_agent(&hosts, Some(V1_HEADER), "GET", hello, b"{}", at).is_none());
    assert!(verify_agent(&hosts, None, "GET", hello, b"", at).is_none());
}

#[test]
fn the_agent_list_refuses_what_fi_worlds_refuses() {
    assert!(parse_agents("[]").unwrap().is_empty());
    let key = b64(vector_key().verifying_key().as_bytes());
    for bad in [
        json!({}).to_string(),
        json!([{"vmId": "Bad Id", "publicKey": key, "endpoint": "203.0.113.7:5200", "name": "x", "maxWorlds": 1}]).to_string(),
        json!([{"vmId": "a", "publicKey": "AAAA", "endpoint": "203.0.113.7:5200", "name": "x", "maxWorlds": 1}]).to_string(),
        json!([{"vmId": "a", "publicKey": key, "endpoint": "203.0.113.7", "name": "x", "maxWorlds": 1}]).to_string(),
        json!([{"vmId": "a", "publicKey": key, "endpoint": "0.0.0.0:5200", "name": "x", "maxWorlds": 1}]).to_string(),
        json!([{"vmId": "a", "publicKey": key, "endpoint": "203.0.113.7:5200", "name": "", "maxWorlds": 1}]).to_string(),
        json!([{"vmId": "a", "publicKey": key, "endpoint": "203.0.113.7:5200", "name": "x", "maxWorlds": 65}]).to_string(),
        json!([{"vmId": "a", "publicKey": key, "endpoint": "203.0.113.7:5200", "name": "x", "maxWorlds": 1},
               {"vmId": "b", "publicKey": key, "endpoint": "203.0.113.7:5200", "name": "x", "maxWorlds": 1}]).to_string(),
        json!([{"vmId": "a", "publicKey": key, "endpoint": "203.0.113.7:5200", "name": "x", "maxWorlds": 1, "extra": 1}]).to_string(),
    ] {
        let e = parse_agents(&bad).unwrap_err().to_string();
        assert!(e.starts_with("FI_LOBBY_AGENTS: "), "{bad}: {e}");
        assert!(!e.contains(&key), "a configuration error never quotes a value");
    }
}

#[tokio::test]
async fn hello_answers_a_signed_agent_and_one_401_otherwise() {
    let t = agent_t();
    let (s, v) = as_vm(&t, Method::GET, "/vm/v1/agent/hello", None).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["serverTimeMs"], T0);
    assert_eq!(v["grantVerifyKeys"][0]["kid"], "g1");
    // CR-S185: the activities by served game (FH2 alone here)
    assert_eq!(
        v["activities"],
        json!({"fh2": ["freeroam", "carmeet", "roadtrip"]})
    );
    let refusals = [
        agent_call(
            &t,
            &vector_key(),
            VM,
            Method::GET,
            "/vm/v1/agent/hello",
            None,
            31,
        )
        .await,
        agent_call(
            &t,
            &other_key(),
            VM,
            Method::GET,
            "/vm/v1/agent/hello",
            None,
            0,
        )
        .await,
        agent_call(
            &t,
            &vector_key(),
            "vm-unknown",
            Method::GET,
            "/vm/v1/agent/hello",
            None,
            0,
        )
        .await,
        t.call(Method::GET, "/vm/v1/agent/hello", None, "203.0.113.7", None)
            .await,
    ];
    for (s, v) in refusals {
        assert_eq!(s, StatusCode::UNAUTHORIZED);
        assert_eq!(v["code"], "LOBBY.AGENT_UNAUTHORIZED");
        assert!(v.get("details").is_none(), "one answer, no oracle: {v}");
    }
    // A body over 16 KiB is 413 before any signature check.
    let big = json!({"peers": [], "activity": "x".repeat(17 * 1024)});
    let (s, _) = as_vm(
        &t,
        Method::POST,
        &format!("{}/announce", lobby_path(FREEROAM)),
        Some(big),
    )
    .await;
    assert_eq!(s, StatusCode::PAYLOAD_TOO_LARGE);
}

#[tokio::test]
async fn put_opens_changes_and_keeps_to_its_own_vm() {
    let t = agent_t();
    let v = open(&t, FREEROAM, "freeroam").await;
    assert_eq!(v["lobby"]["kind"], "official");
    assert_eq!(v["lobby"]["official"], VM);
    assert_eq!(v["lobby"]["pool"], false);
    assert_eq!(v["code"], "");
    let path = lobby_path(FREEROAM);
    let (s, v) = as_vm(
        &t,
        Method::PUT,
        &path,
        Some(json!({"game": "fh2", "activity": "freeroam", "maxPlayers": 10})),
    )
    .await;
    assert_eq!(
        (s, v["lobby"]["seats"].clone()),
        (StatusCode::OK, json!(10))
    );
    // CR-S129: a changed game or activity is 409 LOBBY.WORLD_MISMATCH {field}, never a 400.
    for (body, field) in [
        (
            json!({"game": "fm5", "activity": "race", "maxPlayers": 8}),
            "game",
        ),
        (
            json!({"game": "fh2", "activity": "carmeet", "maxPlayers": 8}),
            "activity",
        ),
    ] {
        let (s, v) = as_vm(&t, Method::PUT, &path, Some(body.clone())).await;
        assert_eq!(
            (s, v["code"].clone(), v["details"]["field"].clone()),
            (
                StatusCode::CONFLICT,
                json!("LOBBY.WORLD_MISMATCH"),
                json!(field)
            ),
            "{body}"
        );
    }
    // CR-S103's 400 for a `pool` field stays exactly a 400 REQUEST.INVALID {field: "pool"}.
    let (s, v) = as_vm(
        &t,
        Method::PUT,
        &path,
        Some(json!({"game": "fh2", "maxPlayers": 8, "pool": true})),
    )
    .await;
    assert_eq!(
        (s, v["code"].clone(), v["details"]["field"].clone()),
        (
            StatusCode::BAD_REQUEST,
            json!("REQUEST.INVALID"),
            json!("pool")
        )
    );
    for (body, field) in [
        (json!({"game": "fh2", "maxPlayers": 1}), "maxPlayers"),
        (json!({"game": "fh2", "maxPlayers": 13}), "maxPlayers"),
        (
            json!({"game": "fm5", "activity": "race", "maxPlayers": 17}),
            "maxPlayers",
        ),
        (
            json!({"game": "fh2", "activity": "race", "maxPlayers": 8}),
            "activity",
        ),
        (json!({"game": "gta", "maxPlayers": 8}), "game"),
        // an unknown field (the retired profile `mode` too) is refused by name
        (
            json!({"game": "fh2", "mode": "noob", "maxPlayers": 8}),
            "mode",
        ),
    ] {
        let (s, v) = as_vm(&t, Method::PUT, &path, Some(body.clone())).await;
        assert_eq!(s, StatusCode::BAD_REQUEST, "{body}");
        assert_eq!(v["details"]["field"], field, "{body}");
    }
    let (s, v) = as_vm(
        &t,
        Method::PUT,
        "/vm/v1/agent/lobbies/not-a-uuid",
        Some(json!({"game": "fh2", "maxPlayers": 8})),
    )
    .await;
    assert_eq!(
        (s, v["details"]["field"].clone()),
        (StatusCode::BAD_REQUEST, json!("lobbyId"))
    );
    // Another VM's agent: 403 on every route of this lobby.
    for (m, p, b) in [
        (
            Method::PUT,
            path.clone(),
            Some(json!({"game": "fh2", "maxPlayers": 8})),
        ),
        (
            Method::POST,
            format!("{path}/announce"),
            Some(json!({"peers": []})),
        ),
        (Method::DELETE, path.clone(), None),
        (
            Method::POST,
            format!("{path}/moderation"),
            Some(json!({"action": "kick", "xuid": "1"})),
        ),
    ] {
        let (s, v) = agent_call(&t, &other_key(), OTHER_VM, m, &p, b, 0).await;
        assert_eq!(s, StatusCode::FORBIDDEN, "{p}");
        assert_eq!(v["code"], "LOBBY.NOT_HOST");
    }
    // The ceiling (maxWorlds 3).
    open(&t, "7f1c1d0e-0000-4000-8000-0000000000f2", "freeroam").await;
    open(&t, "7f1c1d0e-0000-4000-8000-0000000000f3", "roadtrip").await;
    let (s, v) = as_vm(
        &t,
        Method::PUT,
        &lobby_path("7f1c1d0e-0000-4000-8000-0000000000f4"),
        Some(json!({"game": "fh2", "maxPlayers": 8})),
    )
    .await;
    assert_eq!(
        (s, v["code"].clone(), v["details"]["reason"].clone()),
        (
            StatusCode::CONFLICT,
            json!("LOBBY.FULL"),
            json!("max_worlds")
        )
    );
    // An unknown lobby's announce is 404; DELETE is idempotent.
    let (s, v) = announce(&t, "7f1c1d0e-0000-4000-8000-0000000000f9", &[]).await;
    assert_eq!(
        (s, v["code"].clone()),
        (StatusCode::NOT_FOUND, json!("LOBBY.NOT_FOUND"))
    );
    for _ in 0..2 {
        let (s, _) = as_vm(&t, Method::DELETE, &path, None).await;
        assert_eq!(s, StatusCode::NO_CONTENT);
    }
    let p = t.player("Watcher", 30).await;
    let list = t.get("/vm/v1/official", &p).await.1;
    assert_eq!(list["items"].as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn announced_seats_outlive_the_hold_and_missing_ones_are_released() {
    let t = agent_t();
    open(&t, FREEROAM, "freeroam").await;
    let (alice, ax) = joiner(&t, "Alice", 1, FREEROAM).await;
    let (bob, bx) = joiner(&t, "Bob", 2, FREEROAM).await;
    let (s, v) = announce(&t, FREEROAM, &[]).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let punches = v["punches"].as_array().unwrap();
    assert_eq!(punches.len(), 2);
    for p in punches {
        let claims: Value = serde_json::from_slice(
            &fi_auth::b64::std_decode(p["relay"]["claims"].as_str().unwrap()).unwrap(),
        )
        .unwrap();
        assert_eq!(claims["role"], "joiner");
        assert_eq!(claims["host"], json!({"official": VM}));
        assert_eq!(claims["pool"], false);
    }
    // Both in the engine: seated, then kept for 15 minutes of 15 s announces (past the 10 min hold).
    let (_, v) = announce(&t, FREEROAM, &[&ax, &bx]).await;
    assert_eq!(v["lobby"]["players"], 2);
    assert!(t.events_of(&alice, "member_joined").await.len() >= 2);
    for _ in 0..60 {
        t.advance(15);
        let (s, _) = announce(&t, FREEROAM, &[&ax, &bx]).await;
        assert_eq!(s, StatusCode::OK);
        // Their launchers stay signed in (a presence lapses 90 s after its last request).
        for tok in [&alice, &bob] {
            t.get("/seat/v1/friends", tok).await;
        }
    }
    for tok in [&alice, &bob] {
        let seat = t.get("/vm/v1/seat", tok).await.1;
        assert_eq!(seat["seat"]["state"], "seated", "{seat}");
        assert_eq!(seat["seat"]["lobbyId"], FREEROAM);
    }
    // Bob left the engine.
    let (_, v) = announce(&t, FREEROAM, &[&ax]).await;
    assert_eq!(v["lobby"]["players"], 1);
    let seat = t.get("/vm/v1/seat", &bob).await.1;
    assert_eq!(seat["seat"], Value::Null);
    assert_eq!(seat["ended"]["reason"], "released");
    let left = t.events_of(&alice, "member_left").await;
    assert_eq!(left.last().unwrap()["data"]["reason"], "left");
}

#[tokio::test]
async fn an_agent_lobby_ends_45_s_after_its_last_announce() {
    let t = agent_t();
    open(&t, FREEROAM, "freeroam").await;
    let (alice, ax) = joiner(&t, "Alice", 1, FREEROAM).await;
    t.advance(40);
    let (s, _) = announce(&t, FREEROAM, &[&ax]).await;
    assert_eq!(s, StatusCode::OK);
    t.advance(45);
    // Not yet past the TTL: still announced.
    assert_eq!(t.app.counts().1, 1);
    t.advance(1);
    assert_eq!(t.app.counts().1, 0);
    let ended = t.events_of(&alice, "lobby_ended").await;
    assert_eq!(ended[0]["data"]["reason"], "host_timeout");
    let (s, _) = announce(&t, FREEROAM, &[]).await;
    assert_eq!(s, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn the_agent_kicks_and_the_guest_stays_barred() {
    let t = agent_t();
    open(&t, FREEROAM, "freeroam").await;
    let (alice, ax) = joiner(&t, "Alice", 1, FREEROAM).await;
    announce(&t, FREEROAM, &[&ax]).await;
    let path = format!("{}/moderation", lobby_path(FREEROAM));
    for (body, field) in [
        (json!({"action": "ban", "xuid": ax}), "action"),
        (
            json!({"action": "kick", "xuid": ax, "reason": "x"}),
            "action",
        ),
        (json!({"action": "kick", "xuid": "12a"}), "xuid"),
    ] {
        let (s, v) = as_vm(&t, Method::POST, &path, Some(body)).await;
        assert_eq!(
            (s, v["details"]["field"].clone()),
            (StatusCode::BAD_REQUEST, json!(field))
        );
    }
    let (s, v) = as_vm(
        &t,
        Method::POST,
        &path,
        Some(json!({"action": "kick", "xuid": ax})),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v, json!({"action": "kick", "xuid": ax}));
    assert_eq!(t.events_of(&alice, "kicked").await.len(), 1);
    let seat = t.get("/vm/v1/seat", &alice).await.1;
    assert_eq!(seat["ended"]["reason"], "kicked");
    let (_, v) = announce(&t, FREEROAM, &[]).await;
    assert_eq!(v["punches"][0]["kicked"], true);
    let (s, v) = t
        .post(
            &format!("/vm/v1/official/{FREEROAM}/join"),
            &alice,
            json!({}),
        )
        .await;
    assert_eq!(
        (s, v["code"].clone()),
        (StatusCode::FORBIDDEN, json!("LOBBY.BARRED"))
    );
    let (s, v) = as_vm(
        &t,
        Method::POST,
        &path,
        Some(json!({"action": "kick", "xuid": ax})),
    )
    .await;
    assert_eq!(
        (s, v["code"].clone()),
        (StatusCode::NOT_FOUND, json!("LOBBY.NOT_FOUND"))
    );
}

#[tokio::test]
async fn a_car_meet_session_opens_an_unlisted_group_lobby_for_its_players() {
    let t = agent_t();
    open(&t, CARMEET, "carmeet").await;
    open(&t, FREEROAM, "freeroam").await;
    let (alice, ax) = joiner(&t, "Alice", 1, CARMEET).await;
    let (bob, bx) = joiner(&t, "Bob", 2, CARMEET).await;
    let (_carol, cx) = joiner(&t, "Carol", 3, FREEROAM).await;
    announce(&t, CARMEET, &[&ax, &bx]).await;
    let path = format!("{}/game-sessions", lobby_path(CARMEET));
    for (body, field) in [
        (json!({"kind": "showdown", "xuids": [ax]}), "kind"),
        (json!({"kind": "freeroam", "xuids": []}), "xuids"),
        (json!({"kind": "freeroam", "xuids": [ax, ax]}), "xuids"),
        (json!({"kind": "freeroam", "xuids": ["007"]}), "xuids"),
        (json!({"kind": "freeroam", "xuids": [ax, cx]}), "xuids"),
    ] {
        let (s, v) = as_vm(&t, Method::POST, &path, Some(body.clone())).await;
        assert_eq!(
            (s, v["details"]["field"].clone()),
            (StatusCode::BAD_REQUEST, json!(field)),
            "{body}"
        );
    }
    // Only a car meet starts one.
    let (s, v) = as_vm(
        &t,
        Method::POST,
        &format!("{}/game-sessions", lobby_path(FREEROAM)),
        Some(json!({"kind": "freeroam", "xuids": [cx]})),
    )
    .await;
    assert_eq!(
        (s, v["details"]["field"].clone()),
        (StatusCode::BAD_REQUEST, json!("kind"))
    );
    let (s, v) = as_vm(
        &t,
        Method::POST,
        &path,
        Some(json!({"kind": "roadtrip", "xuids": [bx, ax]})),
    )
    .await;
    assert_eq!(s, StatusCode::CREATED, "{v}");
    assert_eq!(v["kind"], "roadtrip");
    assert_eq!(v["scid"], "788f0100-a4bc-46c3-b19b-d1001a96545b");
    assert_eq!(v["templateName"], "defaulttemplate");
    assert_eq!(v["members"], json!([bx, ax]));
    let group = v["world"]["worldId"].as_str().unwrap().to_owned();
    assert_eq!(v["world"]["activity"], "roadtrip");
    let name = v["name"].as_str().unwrap();
    assert!(name.starts_with(&format!("fh2inf-invite-{}-", group.replace('-', ""))));
    assert!(name.len() <= 64);
    // Their seats moved to the group lobby (reserved), which nobody lists or joins.
    for tok in [&alice, &bob] {
        let seat = t.get("/vm/v1/seat", tok).await.1;
        assert_eq!(seat["seat"]["lobbyId"], group.as_str(), "{seat}");
        assert_eq!(seat["seat"]["state"], "reserved");
    }
    let list = t.get("/vm/v1/official", &alice).await.1;
    assert!(
        list["items"]
            .as_array()
            .unwrap()
            .iter()
            .all(|l| l["lobbyId"] != group.as_str())
    );
    let dave = t.player("Dave", 4).await;
    let (s, _) = t
        .post(&format!("/vm/v1/official/{group}/join"), &dave, json!({}))
        .await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    // The agent announces the group; once its seats are gone it closes (404).
    let (s, v) = announce(&t, &group, &[&ax, &bx]).await;
    assert_eq!(
        (s, v["lobby"]["players"].clone()),
        (StatusCode::OK, json!(2))
    );
    let (s, _) = announce(&t, &group, &[]).await;
    assert_eq!(s, StatusCode::NOT_FOUND);
}

/// CR-S129 (WINDOWS `src/agent/run.rs`): PUT and announce answer `punches` and `private`, and the
/// answer names no official host; game-sessions past maxWorlds is 409 LOBBY.FULL
/// {reason: "max_worlds"}; 403/404 on announce mean the lobby is lost.
#[tokio::test]
async fn agent_answers_carry_punches_and_private_and_refusals_are_distinct() {
    let t = agent_t();
    let v = open(&t, CARMEET, "carmeet").await;
    assert_eq!(v["private"], false);
    assert_eq!(v["punches"], json!([]));
    let (_, ax) = joiner(&t, "Alice", 1, CARMEET).await;
    let (_, bx) = joiner(&t, "Bob", 2, CARMEET).await;
    for (s, v) in [
        announce(&t, CARMEET, &[&ax]).await,
        as_vm(
            &t,
            Method::PUT,
            &lobby_path(CARMEET),
            Some(json!({"game": "fh2", "activity": "carmeet", "maxPlayers": 8})),
        )
        .await,
    ] {
        assert_eq!(s, StatusCode::OK, "{v}");
        assert_eq!(v["private"], false);
        let punches = v["punches"].as_array().unwrap();
        assert_eq!(punches.len(), 2);
        assert!(punches.len() <= 256);
        let a: fi_protocol::lobby::LobbyAnnounced = serde_json::from_value(v.clone()).unwrap();
        assert!(!a.private);
        // The answer never carries the host's endpoint or a host claim to take.
        let text = v.to_string();
        assert!(!text.contains("203.0.113.7"), "{text}");
        assert!(v.get("host").is_none() && v["lobby"].get("hostXuid").is_none());
    }
    // Fill the ceiling (maxWorlds 3), then a car meet session asks for a group lobby: 409 FULL
    // with reason max_worlds (the agent's "server at maxWorlds").
    open(&t, "7f1c1d0e-0000-4000-8000-0000000000f2", "freeroam").await;
    open(&t, "7f1c1d0e-0000-4000-8000-0000000000f3", "freeroam").await;
    announce(&t, CARMEET, &[&ax, &bx]).await;
    let (s, v) = as_vm(
        &t,
        Method::POST,
        &format!("{}/game-sessions", lobby_path(CARMEET)),
        Some(json!({"kind": "freeroam", "xuids": [ax]})),
    )
    .await;
    assert_eq!(
        (s, v["code"].clone(), v["details"]["reason"].clone()),
        (
            StatusCode::CONFLICT,
            json!("LOBBY.FULL"),
            json!("max_worlds")
        )
    );
    // Lost: another VM announcing this lobby is 403 NOT_HOST; after DELETE the owner's announce
    // is 404 NOT_FOUND.
    let (s, v) = agent_call(
        &t,
        &other_key(),
        OTHER_VM,
        Method::POST,
        &format!("{}/announce", lobby_path(CARMEET)),
        Some(json!({"peers": []})),
        0,
    )
    .await;
    assert_eq!(
        (s, v["code"].clone()),
        (StatusCode::FORBIDDEN, json!("LOBBY.NOT_HOST"))
    );
    let (s, _) = as_vm(&t, Method::DELETE, &lobby_path(CARMEET), None).await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    let (s, v) = announce(&t, CARMEET, &[]).await;
    assert_eq!(
        (s, v["code"].clone()),
        (StatusCode::NOT_FOUND, json!("LOBBY.NOT_FOUND"))
    );
}

/// OD-254 M1 (SERVER.md §8a "M1"): the engine's agent child speaks its own WORLDS_OFFICIAL.md
/// paths; the same handlers answer them and a pool world is refused.
#[tokio::test]
async fn the_agent_child_paths_open_announce_and_close() {
    let t = agent_t();
    let (s, _) = as_vm(&t, Method::GET, "/mm/v1/official/hello", None).await;
    assert_eq!(s, StatusCode::OK);
    let id = "01900000-0000-7000-8000-0000000000a1";
    let path = format!("/mm/v1/official/worlds/{id}");
    let (s, v) = as_vm(
        &t,
        Method::PUT,
        &path,
        Some(json!({"game": "fh2", "activity": "freeroam", "maxPlayers": 12})),
    )
    .await;
    assert_eq!(s, StatusCode::CREATED, "{v}");
    let (s, v) = as_vm(
        &t,
        Method::POST,
        &format!("{path}/announce"),
        Some(json!({"peers": []})),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let (s, v) = as_vm(
        &t,
        Method::PUT,
        "/mm/v1/official/worlds/01900000-0000-7000-8000-0000000000a2",
        Some(json!({"game": "fh2", "activity": "freeroam", "maxPlayers": 12, "pool": true})),
    )
    .await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{v}");
    // Unsigned or signed by another key: refused as on /vm/v1/agent.
    let (s, _) = agent_call(
        &t,
        &other_key(),
        VM,
        Method::GET,
        "/mm/v1/official/hello",
        None,
        0,
    )
    .await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
    let (s, _) = as_vm(&t, Method::DELETE, &path, None).await;
    assert!(s.is_success(), "{s}");
}

/// OD-254 M2 lobby limits (CR-S175): the ForzaMP server's agent has no lobby count limit
/// (`max_lobbies = -1`, `AgentHost.max_lobbies: None`), so a 5th and later lobby opens; a lobby's
/// seats are its game's own, so FM5's race spare is announced with 16 seats (it was 400 under
/// the generic 12) and its 16 seats show in the official list.
#[tokio::test]
async fn no_lobby_count_limit_and_fm5_lobbies_take_16_seats() {
    let mut hosts = parse_agents(&hosts_json()).unwrap();
    hosts[0].max_lobbies = None;
    let t = agent_t_with(hosts);
    for i in 0..8 {
        open(
            &t,
            &format!("7f1c1d0e-0000-4000-8000-0000000001{i:02}"),
            "freeroam",
        )
        .await;
    }
    let race = "7f1c1d0e-0000-4000-8000-0000000002f5";
    let (s, v) = as_vm(
        &t,
        Method::PUT,
        &lobby_path(race),
        Some(json!({"game": "fm5", "activity": "race", "maxPlayers": 16})),
    )
    .await;
    assert_eq!(s, StatusCode::CREATED, "{v}");
    assert_eq!(v["lobby"]["seats"], 16, "{v}");
    let (s, v) = as_vm(
        &t,
        Method::POST,
        &format!("{}/announce", lobby_path(race)),
        Some(json!({"peers": []})),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    // The other agent keeps its FI_LOBBY_AGENTS ceiling (maxWorlds 3).
    for i in 0..3 {
        let (s, v) = agent_call(
            &t,
            &other_key(),
            OTHER_VM,
            Method::PUT,
            &lobby_path(&format!("7f1c1d0e-0000-4000-8000-0000000003{i:02}")),
            Some(json!({"game": "fh2", "maxPlayers": 8})),
            0,
        )
        .await;
        assert_eq!(s, StatusCode::CREATED, "{v}");
    }
    let (s, v) = agent_call(
        &t,
        &other_key(),
        OTHER_VM,
        Method::PUT,
        &lobby_path("7f1c1d0e-0000-4000-8000-000000000399"),
        Some(json!({"game": "fh2", "maxPlayers": 8})),
        0,
    )
    .await;
    assert_eq!(
        (s, v["details"]["reason"].clone()),
        (StatusCode::CONFLICT, json!("max_worlds")),
        "{v}"
    );
}

/// CR-S185: the hello lists each served game's own official activities (its `GameRules`), and
/// only the served games.
#[tokio::test]
async fn hello_lists_the_activities_of_each_served_game() {
    let t = agent_t_games(
        parse_agents(&hosts_json()).unwrap(),
        vec!["fh2".into(), "fm5".into(), "fh3".into()],
    );
    let (s, v) = as_vm(&t, Method::GET, "/vm/v1/agent/hello", None).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(
        v["activities"],
        json!({"fh2": ["freeroam", "carmeet", "roadtrip"], "fm5": ["race"], "fh3": ["freeroam"]})
    );
    // FH3 alone: no FH2 or FM5 entry
    let t = agent_t_games(parse_agents(&hosts_json()).unwrap(), vec!["fh3".into()]);
    let (_, v) = as_vm(&t, Method::GET, "/vm/v1/agent/hello", None).await;
    assert_eq!(v["activities"], json!({"fh3": ["freeroam"]}));
    // an FH3 free roam world opens with the agent's PUT (no new activity kind)
    let id = "7f1c1d0e-0000-4000-8000-0000000003f1";
    let (s, v) = as_vm(
        &t,
        Method::PUT,
        &format!("/vm/v1/agent/lobbies/{id}"),
        Some(json!({"game": "fh3", "activity": "freeroam", "maxPlayers": 12})),
    )
    .await;
    assert_eq!(s, StatusCode::CREATED, "{v}");
    // FH3 runs no car meet
    let (s, _) = as_vm(
        &t,
        Method::PUT,
        "/vm/v1/agent/lobbies/7f1c1d0e-0000-4000-8000-0000000003f2",
        Some(json!({"game": "fh3", "activity": "carmeet", "maxPlayers": 12})),
    )
    .await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
}
