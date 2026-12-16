//! Private lobbies on their creator's PC: a PC registers under its player's game session, its spare
//! is that player's alone, a private create takes it once the relay can reach it, and each seat
//! says where its player finds the lobby. Synthetic names and addresses only.

mod common;

use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{Method, Request, StatusCode};
use common::{T, T0, b64, keys};
use ed25519_dalek::{Signer, SigningKey};
use fi_link::relay::{Out, Relay};
use fi_link::wire::{Frame, Id, Key};
use fi_lobby::clock::{Clock, FakeClock};
use fi_lobby::config::Settings;
use fi_lobby::routes::agent::{agent_message, parse_agents};
use fi_lobby::routes::hosting::Seats;
use fi_lobby::{App, router};
use fi_registry::Registry;
use http_body_util::BodyExt;
use serde_json::{Value, json};
use std::net::SocketAddr;
use std::sync::Arc;
use tower::ServiceExt;

const SERVERS: &str = "7f1c1d0e-0000-4000-8000-0000000002f1";
const OWN: &str = "7f1c1d0e-0000-4000-8000-0000000002f2";
const NEXT: &str = "7f1c1d0e-0000-4000-8000-0000000002f3";
const PC_IP: &str = "198.51.100.1";
const PC: &str = "198.51.100.1:5000";

fn key(n: u8) -> SigningKey {
    SigningKey::from_bytes(&[n; 32])
}

fn server() -> T {
    let clock = Arc::new(FakeClock::new(T0));
    let hosts = json!([{"vmId": "local", "publicKey": b64(key(1).verifying_key().as_bytes()),
        "endpoint": "203.0.113.7:8140", "name": "Official", "maxWorlds": 1}])
    .to_string();
    let settings = Settings {
        agents: parse_agents(&hosts).unwrap(),
        games: vec!["fh2".into(), "fm5".into(), "fh3".into()],
        public_endpoint: Some("203.0.113.7".into()),
        relay_port: Some(8142),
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

async fn send(
    t: &T,
    method: Method,
    path: &str,
    ip: &str,
    headers: &[(&str, &str)],
    body: &Value,
) -> (StatusCode, Value) {
    let mut b = Request::builder()
        .method(method)
        .uri(path)
        .header("content-type", "application/json");
    for (k, v) in headers {
        b = b.header(*k, *v);
    }
    let bytes = match body {
        Value::Null => Vec::new(),
        v => serde_json::to_vec(v).unwrap(),
    };
    let mut req = b.body(Body::from(bytes)).unwrap();
    let from: SocketAddr = format!("{ip}:40000").parse().unwrap();
    req.extensions_mut().insert(ConnectInfo(from));
    let res = t.router.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

/// A signed call of the agent `vm` with key `k`.
async fn agent(
    t: &T,
    vm: &str,
    k: u8,
    method: Method,
    path: &str,
    body: Value,
) -> (StatusCode, Value) {
    let bytes = match &body {
        Value::Null => Vec::new(),
        v => serde_json::to_vec(v).unwrap(),
    };
    let secs = (t.clock.now_ms() / 1000).to_string();
    let message = agent_message(method.as_str(), path, &secs, &bytes);
    let sig = b64(&key(k).sign(&message).to_bytes());
    let header = format!("v1 {vm} {secs} {sig}");
    send(
        t,
        method,
        path,
        PC_IP,
        &[("fi-world-agent", &header)],
        &body,
    )
    .await
}

async fn open(t: &T, vm: &str, k: u8, id: &str, activity: &str) -> (StatusCode, Value) {
    let body = json!({"game": "fh2", "activity": activity, "maxPlayers": 12});
    let path = format!("/vm/v1/agent/lobbies/{id}");
    agent(t, vm, k, Method::PUT, &path, body).await
}

struct P {
    token: String,
    session: String,
    key: String,
    ip: String,
    game: &'static str,
}

impl P {
    async fn new(t: &T, name: &str, ip: &str, game: &'static str) -> P {
        let me = t.register(name, 1, ip).await;
        let (s, v) = send(
            t,
            Method::POST,
            "/seat/v1/sessions",
            ip,
            &[("x-fi-game", game)],
            &common::identity(name),
        )
        .await;
        assert_eq!(s, StatusCode::CREATED, "{v}");
        P {
            token: me["token"].as_str().unwrap().into(),
            session: v["sessionId"].as_str().unwrap().into(),
            key: v["sessionKey"].as_str().unwrap().into(),
            ip: ip.into(),
            game,
        }
    }

    async fn seat(&self, t: &T, method: Method, path: &str, body: Value) -> (StatusCode, Value) {
        let bearer = format!("Bearer {}", self.token);
        let headers = [("authorization", bearer.as_str()), ("x-fi-game", self.game)];
        send(t, method, path, &self.ip, &headers, &body).await
    }

    async fn offer(&self, t: &T, k: u8) -> (StatusCode, Value) {
        let bearer = format!("Bearer {}", self.key);
        let headers = [("authorization", bearer.as_str()), ("x-fi-game", self.game)];
        let path = format!("/seat/v1/sessions/{}/host", self.session);
        let body = json!({"publicKey": b64(key(k).verifying_key().as_bytes()),
            "enginePort": 6001, "port": 5555, "lan": ["192.168.0.10", "8.8.8.8", "127.0.0.1"]});
        send(t, Method::PUT, &path, &self.ip, &headers, &body).await
    }

    async fn create(&self, t: &T) -> Value {
        let (s, v) = self
            .seat(t, Method::POST, "/seat/v1/lobbies", json!({}))
            .await;
        assert_eq!(s, StatusCode::CREATED, "{v}");
        v["seat"].clone()
    }

    async fn listed(&self, t: &T) -> Vec<String> {
        let (s, v) = self
            .seat(t, Method::GET, "/seat/v1/lobbies", Value::Null)
            .await;
        assert_eq!(s, StatusCode::OK, "{v}");
        let all = v["lobbies"].as_array().unwrap().iter();
        all.map(|l| l["lobbyId"].as_str().unwrap().to_owned())
            .collect()
    }
}

fn decoded<const N: usize>(v: &Value) -> [u8; N] {
    fi_auth::b64::std_decode(v.as_str().unwrap())
        .unwrap()
        .try_into()
        .unwrap()
}

fn receive(relay: &mut Relay<Seats>, data: &[u8], from: &str, now: u64) -> Vec<Out> {
    let mut out = Vec::new();
    relay.receive(data, from.parse().unwrap(), now, &mut out);
    out
}

/// The PC's registration at the relay, from [`PC`].
fn reach(relay: &mut Relay<Seats>, pass: &Value) {
    reach_from(relay, pass, PC);
}

fn reach_from(relay: &mut Relay<Seats>, pass: &Value, pc: &str) {
    let (host, key): (Id, Key) = (decoded(&pass["hostId"]), decoded(&pass["tunnelKey"]));
    let ask = |cookie| {
        Frame::Register {
            host,
            nonce: [1; 16],
            cookie,
        }
        .bytes(&key)
    };
    let out = receive(relay, &ask([0; 16]), pc, 10);
    let Some(Frame::Challenge { cookie, .. }) = Frame::read(&out[0].1, &key) else {
        panic!("no challenge")
    };
    assert_eq!(receive(relay, &ask(cookie), pc, 11).len(), 1);
}

#[tokio::test]
async fn a_private_lobby_runs_on_its_creators_pc() {
    let t = server();
    let mut relay = t.app.relay().unwrap();
    let (s, v) = open(&t, "local", 1, SERVERS, "freeroam").await;
    assert_eq!(s, StatusCode::CREATED, "{v}");
    let leader = P::new(&t, "Leader", PC_IP, "fh2").await;
    let friend = P::new(&t, "Visitor", "192.0.2.20", "fh2").await;
    let near = P::new(&t, "Neighbour", PC_IP, "fh2").await;

    let (s, pass) = leader.offer(&t, 7).await;
    assert_eq!(s, StatusCode::OK, "{pass}");
    assert_eq!(pass["relay"], "203.0.113.7:8142");
    assert_eq!(leader.offer(&t, 7).await.1, pass, "a refresh");
    let vm = pass["vmId"].as_str().unwrap();

    // its agent: this game's private activity only, two lobbies, its own key
    let (s, v) = agent(&t, vm, 7, Method::GET, "/vm/v1/agent/hello", Value::Null).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["activities"], json!({"fh2": ["freeroam"]}));
    let (s, _) = open(&t, vm, 8, OWN, "freeroam").await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
    let (s, _) = open(&t, vm, 7, OWN, "carmeet").await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    let (s, v) = open(&t, vm, 7, OWN, "freeroam").await;
    assert_eq!(s, StatusCode::CREATED, "{v}");
    let (s, _) = open(&t, vm, 7, SERVERS, "freeroam").await;
    assert_ne!(s, StatusCode::OK, "the server's lobby is not its own");

    // nobody sees or joins the spare
    assert_eq!(leader.listed(&t).await, [SERVERS]);
    let join = format!("/seat/v1/lobbies/{OWN}/join");
    let (s, _) = friend.seat(&t, Method::POST, &join, json!({})).await;
    assert_eq!(s, StatusCode::NOT_FOUND);

    // not reachable yet: the server runs the lobby
    let seat = leader.create(&t).await;
    assert_eq!(
        (&seat["lobbyId"], &seat["udpEndpoint"]),
        (&json!(SERVERS), &json!("203.0.113.7:8140"))
    );
    leader
        .seat(&t, Method::DELETE, "/seat/v1/lobby", Value::Null)
        .await;

    // reachable: the player's PC does
    reach(&mut relay, &pass);
    let seat = leader.create(&t).await;
    assert_eq!(seat["lobbyId"], OWN);
    assert_eq!(seat["udpEndpoint"], "127.0.0.1:6001");
    assert!(seat.get("udpCandidates").is_none());
    let (s, v) = open(&t, vm, 7, NEXT, "freeroam").await;
    assert_eq!(s, StatusCode::CREATED, "{v}");
    let (s, _) = open(
        &t,
        vm,
        7,
        "7f1c1d0e-0000-4000-8000-0000000002f4",
        "freeroam",
    )
    .await;
    assert_eq!(s, StatusCode::CONFLICT, "two lobbies");

    let (_, v) = leader
        .seat(&t, Method::GET, "/seat/v1/lobby", Value::Null)
        .await;
    let pin = json!({"pin": v["pin"]});
    let (s, v) = friend
        .seat(&t, Method::POST, "/seat/v1/lobby/pin", pin.clone())
        .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let seat = v["seat"].clone();
    assert_eq!(seat["udpEndpoint"], "203.0.113.7:8142");
    assert_eq!(seat["udpCandidates"], json!([PC]));
    let (_, v) = near.seat(&t, Method::POST, "/seat/v1/lobby/pin", pin).await;
    assert_eq!(v["seat"]["udpCandidates"], json!([PC, "192.168.0.10:5555"]));

    // the relay knows the friend's seat as the engine will: the HELLO of its game is answered
    let uuid = |v: &Value| id_bytes(v.as_str().unwrap());
    let tag = lobby_engine::core::fiup::official_host_tag(vm);
    assert_eq!(seat["hostXuid"], tag.to_string());
    let (_, me) = friend
        .seat(&t, Method::GET, "/seat/v1/lobby?game=fh2", Value::Null)
        .await;
    let you = me["players"].as_array().unwrap().iter();
    let xuid: u64 = you
        .filter(|p| p["isYou"] == true)
        .map(|p| p["xuid"].as_str().unwrap().parse().unwrap())
        .next()
        .unwrap();
    let mut hello =
        lobby_engine::core::fiup::header(uuid(&seat["grantId"]), uuid(&seat["lobbyId"]), tag, xuid)
            .to_vec();
    hello[5] = 1;
    hello.extend([0x66; 16]);
    let mut signed = b"fi-udp-proof-v1/hello\n".to_vec();
    signed.extend(&hello);
    use hmac::{KeyInit, Mac};
    let mac =
        <hmac::Hmac<sha2::Sha256> as KeyInit>::new_from_slice(&decoded::<32>(&seat["udpKey"]))
            .unwrap()
            .chain_update(&signed)
            .finalize()
            .into_bytes();
    hello.extend(mac);
    let out = receive(&mut relay, &hello, "192.0.2.20:9000", 100);
    assert_eq!(
        out.len(),
        1,
        "the relay asks the player to prove its address"
    );
    let out = receive(&mut relay, &out[0].1, "192.0.2.20:9000", 101);
    assert_eq!(out[0].0, PC.parse().unwrap(), "and tells the PC of it");

    // the session ends: so do the registration and its lobbies
    let bearer = format!("Bearer {}", leader.key);
    let headers = [("authorization", bearer.as_str()), ("x-fi-game", "fh2")];
    let path = format!("/seat/v1/sessions/{}", leader.session);
    send(&t, Method::DELETE, &path, PC_IP, &headers, &Value::Null).await;
    t.app.tick();
    let (s, _) = agent(&t, vm, 7, Method::GET, "/vm/v1/agent/hello", Value::Null).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
    let (_, v) = friend
        .seat(&t, Method::GET, "/seat/v1/lobby", Value::Null)
        .await;
    assert_eq!(
        (&v["inLobby"], &v["ended"]["reason"]),
        (&json!(false), &json!("lobby_ended"))
    );
}

fn id_bytes(text: &str) -> [u8; 16] {
    let hex: String = text.chars().filter(|c| *c != '-').collect();
    let mut out = [0; 16];
    for (i, b) in out.iter_mut().enumerate() {
        *b = u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).unwrap();
    }
    out
}

#[tokio::test]
async fn a_registration_lapses_is_replaced_and_is_limited() {
    let t = server();
    let p = P::new(&t, "Leader", PC_IP, "fh2").await;
    let (_, a) = p.offer(&t, 7).await;
    let (_, b) = p.offer(&t, 8).await;
    assert_ne!(a["vmId"], b["vmId"], "another start of the PC's host");
    let hello = "/vm/v1/agent/hello";
    let vm = |v: &Value| v["vmId"].as_str().unwrap().to_owned();
    let (s, _) = agent(&t, &vm(&a), 7, Method::GET, hello, Value::Null).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
    // calls it did not sign use up nothing
    for _ in 0..20 {
        let (s, _) = agent(&t, &vm(&b), 9, Method::GET, hello, Value::Null).await;
        assert_eq!(s, StatusCode::UNAUTHORIZED);
    }
    for _ in 0..10 {
        let (s, _) = agent(&t, &vm(&b), 8, Method::GET, hello, Value::Null).await;
        assert_eq!(s, StatusCode::OK);
    }
    let (s, _) = agent(&t, &vm(&b), 8, Method::GET, hello, Value::Null).await;
    assert_eq!(s, StatusCode::TOO_MANY_REQUESTS);
    t.advance(91);
    let (s, _) = agent(&t, &vm(&b), 8, Method::GET, hello, Value::Null).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);

    // a game without private lobbies
    let q = P::new(&t, "Visitor", "192.0.2.20", "fh3").await;
    let (s, v) = q.offer(&t, 9).await;
    assert_eq!(
        (s, &v["error"]["code"]),
        (StatusCode::CONFLICT, &json!("PRIVATE_NOT_SERVED"))
    );
}

/// A PC of the public server's own network: friends elsewhere would not reach it, so its player's
/// private lobby runs on the server.
#[tokio::test]
async fn a_pc_beside_a_public_server_does_not_host() {
    let t = server();
    let mut relay = t.app.relay().unwrap();
    open(&t, "local", 1, SERVERS, "freeroam").await;
    let leader = P::new(&t, "Leader", "192.168.0.10", "fh2").await;
    let (_, pass) = leader.offer(&t, 7).await;
    let vm = pass["vmId"].as_str().unwrap();
    let (s, v) = open(&t, vm, 7, OWN, "freeroam").await;
    assert_eq!(s, StatusCode::CREATED, "{v}");
    reach_from(&mut relay, &pass, "192.168.0.10:5555");
    assert_eq!(leader.create(&t).await["lobbyId"], SERVERS);
}
