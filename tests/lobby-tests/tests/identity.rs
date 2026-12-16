//! The accounts live at an Identity Provider: sign-in and sessions with identity
//! tokens, friends, who may still play, and a gamertag that passes to another account. The
//! provider is a small HTTP server on 127.0.0.1 that signs with a synthetic key.

mod common;

use axum::extract::{ConnectInfo, State};
use axum::http::{HeaderMap, Method, StatusCode};
use axum::routing::{get, post};
use axum::{Json, Router};
use common::{T, T0};
use fi_lobby::config::Settings;
use fi_lobby::routes::identity::IdentitySettings;
use fi_lobby::serve::LocalAddr;
use fi_registry::Registry;
use http_body_util::BodyExt;
use identity_token::Issuer;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tower::ServiceExt;

const ISSUER: &str = "https://id.example.net";
const HERE: &str = "https://play.example.net:8140";
const ALSO_HERE: &str = "http://198.51.100.200:8140";
const IP: &str = "198.51.100.1";
/// 32 zero bytes, and 32 bytes of 0x04, as base64url.
const SEED: &str = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
const OTHER_SEED: &str = "BAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQ";

#[derive(Default)]
struct Said {
    /// Account id → its friends' account ids.
    friends: HashMap<String, Vec<String>>,
    gone: HashSet<String>,
    down: bool,
    key_reads: u32,
}

type Provider = Arc<Mutex<Said>>;

fn issuer(kid: &str, seed: &str) -> Issuer {
    Issuer::from_seed_b64(ISSUER, kid, seed, 600).unwrap()
}

fn token_at(name: &str, uid: &str, aud: &str, at_ms: i64) -> String {
    issuer("id1", SEED).sign(
        &name.to_ascii_lowercase(),
        uid,
        name,
        aud,
        u64::try_from(at_ms / 1000).unwrap(),
    )
}

fn uid_of(token: &str, aud: Option<&str>) -> String {
    issuer("id1", SEED)
        .verifier()
        .verify_signed(token, aud)
        .unwrap()
        .uid
        .unwrap()
}

async fn keys(State(p): State<Provider>) -> (StatusCode, Json<Value>) {
    let mut p = p.lock().unwrap();
    p.key_reads += 1;
    if p.down {
        return (StatusCode::BAD_GATEWAY, Json(json!({})));
    }
    let key = issuer("id1", SEED).public_key_b64();
    (
        StatusCode::OK,
        Json(json!({"issuer": ISSUER, "keys": [{"kid": "id1", "publicKey": key}]})),
    )
}

async fn friends(State(p): State<Provider>, headers: HeaderMap) -> Json<Value> {
    let token = headers["authorization"].to_str().unwrap();
    let uid = uid_of(token.strip_prefix("Bearer ").unwrap(), None);
    let list = p
        .lock()
        .unwrap()
        .friends
        .get(&uid)
        .cloned()
        .unwrap_or_default();
    let accounts: Vec<Value> = list
        .iter()
        .map(|u| json!({"name": "Someone", "uid": u}))
        .collect();
    Json(json!({"friendAccounts": accounts}))
}

async fn check(State(p): State<Provider>, Json(body): Json<Value>) -> (StatusCode, Json<Value>) {
    let p = p.lock().unwrap();
    if p.down {
        return (StatusCode::BAD_GATEWAY, Json(json!({})));
    }
    // One check, one address of the server: that of every token in it.
    let aud = body["aud"].as_str().unwrap();
    let gone: Vec<Value> = body["tokens"]
        .as_array()
        .unwrap()
        .iter()
        .enumerate()
        .filter(|(_, t)| p.gone.contains(&uid_of(t.as_str().unwrap(), Some(aud))))
        .map(|(i, _)| json!({"index": i, "reason": "BANNED"}))
        .collect();
    (StatusCode::OK, Json(json!({"gone": gone, "unread": []})))
}

/// A server that trusts a running provider.
async fn server() -> (T, Provider) {
    let said = Provider::default();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let internal = format!("http://{}", listener.local_addr().unwrap());
    let router = Router::new()
        .route("/identity/v1/keys", get(keys))
        .route("/identity/v1/friends/names", get(friends))
        .route("/identity/v1/seats/check", post(check))
        .with_state(said.clone());
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let settings = Settings {
        identity: IdentitySettings {
            issuer: ISSUER.into(),
            internal: Some(internal),
            audiences: vec![HERE.into(), ALSO_HERE.into()],
        },
        ..Settings::default()
    };
    (T::with(Registry::open_in_memory().unwrap(), settings), said)
}

async fn send(t: &T, path: &str, token: &str) -> (StatusCode, Value) {
    t.call(
        Method::POST,
        path,
        None,
        IP,
        Some(json!({"identityToken": token})),
    )
    .await
}

/// Signs `name` in; the presence token and the answer.
async fn presence(t: &T, name: &str, uid: &str) -> (String, Value) {
    let (s, v) = send(
        t,
        "/seat/v1/presence",
        &token_at(name, uid, HERE, t.app.now()),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    (v["token"].as_str().unwrap().to_owned(), v)
}

async fn session(t: &T, name: &str, uid: &str) -> Value {
    let (s, v) = send(
        t,
        "/seat/v1/sessions",
        &token_at(name, uid, HERE, t.app.now()),
    )
    .await;
    assert_eq!(s, StatusCode::CREATED, "{v}");
    v
}

async fn heartbeat(t: &T, s: &Value) -> StatusCode {
    let path = format!("/seat/v1/sessions/{}", s["sessionId"].as_str().unwrap());
    t.get(&path, s["sessionKey"].as_str().unwrap()).await.0
}

/// The friends' names once there are `n` (they are read off the request).
async fn friend_names(t: &T, token: &str, n: usize) -> Vec<String> {
    let mut names = Vec::new();
    for _ in 0..200 {
        let (s, v) = t.get("/seat/v1/friends", token).await;
        assert_eq!(s, StatusCode::OK, "{v}");
        names = v["friends"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f["name"].as_str().unwrap().to_owned())
            .collect();
        if names.len() == n {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
        t.clock.advance_secs(1);
    }
    names
}

fn code(v: &Value) -> &str {
    v["error"]["code"].as_str().unwrap_or_default()
}

#[tokio::test]
async fn a_token_signs_in_and_keeps_the_same_profile() {
    let (t, _) = server().await;
    let (_, first) = presence(&t, "Rider", "u1").await;
    assert_eq!(first["name"], "Rider");
    let (_, again) = presence(&t, "Rider", "u1").await;
    assert_eq!(first["profiles"], again["profiles"]);
    let s = session(&t, "Rider", "u1").await;
    assert_eq!(s["state"], "seated");
    assert_eq!(s["xuid"], first["profiles"][0]["xuid"]);
    assert_eq!(heartbeat(&t, &s).await, StatusCode::OK);

    let (_, status) = t.call(Method::GET, "/seat/v1/status", None, IP, None).await;
    assert_eq!(status["identity"], ISSUER);
}

#[tokio::test]
async fn the_providers_gamertags_are_taken_as_they_are() {
    let (t, _) = server().await;
    // Longer than the games show, a digit first, the provider's signs; and
    // two that look the same in a game are two players.
    let names = [
        "Sixteen_Chars-01",
        "Sixteen_Chars-02",
        "7up",
        "_rider-",
        "Host",
    ];
    let mut seen = HashSet::new();
    for (i, name) in names.iter().enumerate() {
        let s = session(&t, name, &format!("u{i}")).await;
        assert_eq!(s["name"], *name);
        assert!(seen.insert(s["xuid"].to_string()), "{name}");
    }
    let (s, v) = send(
        &t,
        "/seat/v1/presence",
        &token_at("not a tag", "u9", HERE, T0),
    )
    .await;
    assert_eq!((s, code(&v)), (StatusCode::UNAUTHORIZED, "TOKEN_INVALID"));
}

#[tokio::test]
async fn only_a_good_token_for_this_server_is_taken() {
    let (t, said) = server().await;
    let now = u64::try_from(T0 / 1000).unwrap();
    let bad = [
        "nonsense".to_owned(),
        token_at("Rider", "u1", HERE, T0 - 3_600_000),
        // The provider's key id, signed by someone else.
        issuer("id1", OTHER_SEED).sign("rider", "u1", "Rider", HERE, now),
        // A key the provider does not have.
        issuer("id9", OTHER_SEED).sign("rider", "u1", "Rider", HERE, now),
    ];
    for token in &bad {
        let (s, v) = send(&t, "/seat/v1/presence", token).await;
        assert_eq!(
            (s, code(&v)),
            (StatusCode::UNAUTHORIZED, "TOKEN_INVALID"),
            "{v}"
        );
    }
    assert_eq!(t.app.registry().count().unwrap(), 0);
    // Unknown keys do not make this server ask again and again.
    assert_eq!(said.lock().unwrap().key_reads, 1);
}

async fn at(t: &T, aud: &str, client: &str, local: &str) -> (u16, String) {
    let mut req = axum::http::Request::post("/seat/v1/presence")
        .header("content-type", "application/json")
        // Nobody is believed about where they are.
        .header("host", aud.split("//").nth(1).unwrap())
        .body(axum::body::Body::from(
            json!({"identityToken": token_at("Rider", "u1", aud, T0)}).to_string(),
        ))
        .unwrap();
    let client: SocketAddr = client.parse().unwrap();
    req.extensions_mut().insert(ConnectInfo(client));
    req.extensions_mut()
        .insert(LocalAddr(local.parse().unwrap()));
    let res = t.router.clone().oneshot(req).await.unwrap();
    let status = res.status().as_u16();
    let body = res.into_body().collect().await.unwrap().to_bytes();
    let v: Value = serde_json::from_slice(&body).unwrap();
    (status, code(&v).to_owned())
}

/// A token is good at the address its player used, and only where that names this very server.
#[tokio::test]
async fn a_token_names_an_address_of_this_server() {
    const LAN: &str = "192.168.1.20:8140";
    const AT_HOME: &str = "192.168.1.30:4000";
    const ELSEWHERE: &str = "198.51.100.9:4000";
    let (t, _) = server().await;
    let ok = (200, String::new());
    let no = (421, "ADDRESS_UNKNOWN".to_owned());
    for here in [HERE, ALSO_HERE] {
        assert_eq!(at(&t, here, ELSEWHERE, LAN).await, ok);
    }
    // The address the connection came in at, from the same network only.
    let lan = format!("http://{LAN}");
    assert_eq!(at(&t, &lan, AT_HOME, LAN).await, ok);
    assert_eq!(at(&t, &lan, ELSEWHERE, LAN).await, no);
    for other in [
        "http://192.168.1.21:8140",
        "http://192.168.1.20:8141",
        "http://localhost:8140",
        "https://elsewhere.example.net",
    ] {
        assert_eq!(at(&t, other, AT_HOME, LAN).await, no, "{other}");
    }
    let loopback = "127.0.0.1:4000";
    assert_eq!(
        at(&t, "http://localhost:8140", loopback, "127.0.0.1:8140").await,
        ok
    );
    // The address the router gave, while it does.
    let outside = "http://203.0.113.5:8140";
    assert_eq!(at(&t, outside, ELSEWHERE, LAN).await, no);
    t.app
        .set_external(Some("203.0.113.5:8140".parse().unwrap()));
    assert_eq!(at(&t, outside, ELSEWHERE, LAN).await, ok);
    t.app.set_external(None);
    assert_eq!(at(&t, outside, ELSEWHERE, LAN).await, no);
}

#[tokio::test]
async fn without_the_providers_keys_nobody_is_judged() {
    let (t, said) = server().await;
    said.lock().unwrap().down = true;
    let token = token_at("Rider", "u1", HERE, T0);
    let (s, v) = send(&t, "/seat/v1/presence", &token).await;
    assert_eq!(
        (s, code(&v)),
        (StatusCode::SERVICE_UNAVAILABLE, "IDENTITY_UNAVAILABLE")
    );
    said.lock().unwrap().down = false;
    t.advance(31);
    assert_eq!(
        send(&t, "/seat/v1/presence", &token).await.0,
        StatusCode::OK
    );
}

#[tokio::test]
async fn friends_are_the_providers_who_played_here() {
    let (t, said) = server().await;
    said.lock().unwrap().friends.extend([
        ("u1".into(), vec!["u2".into(), "u3".into()]),
        ("u2".into(), vec!["u1".into()]),
    ]);
    presence(&t, "Second", "u2").await;
    let (first, _) = presence(&t, "First", "u1").await;
    assert_eq!(friend_names(&t, &first, 1).await, ["Second"]);

    // Unfriended at the provider: seen with the next token, once a minute has passed.
    said.lock().unwrap().friends.clear();
    t.advance(61);
    let (first, _) = presence(&t, "First", "u1").await;
    assert!(friend_names(&t, &first, 0).await.is_empty());
}

#[tokio::test]
async fn a_player_told_gone_leaves_and_needs_a_newer_token() {
    let (t, said) = server().await;
    let old = token_at("Rider", "u1", HERE, t.app.now());
    let (token, _) = presence(&t, "Rider", "u1").await;
    let gone = session(&t, "Rider", "u1").await;
    let stays = session(&t, "Other", "u2").await;
    assert_eq!(t.app.check_players().await, Ok(0));

    said.lock().unwrap().gone.insert("u1".into());
    said.lock().unwrap().down = true;
    assert!(t.app.check_players().await.is_err());
    assert_eq!(heartbeat(&t, &gone).await, StatusCode::OK);

    said.lock().unwrap().down = false;
    assert_eq!(t.app.check_players().await, Ok(1));
    assert_eq!(heartbeat(&t, &gone).await, StatusCode::NOT_FOUND);
    assert_eq!(heartbeat(&t, &stays).await, StatusCode::OK);
    assert_eq!(
        t.get("/seat/v1/friends", &token).await.0,
        StatusCode::UNAUTHORIZED
    );
    let (s, v) = send(&t, "/seat/v1/sessions", &old).await;
    assert_eq!((s, code(&v)), (StatusCode::UNAUTHORIZED, "TOKEN_INVALID"));

    said.lock().unwrap().gone.clear();
    t.advance(1);
    session(&t, "Rider", "u1").await;
}

/// Players who came by different addresses are checked by theirs.
#[tokio::test]
async fn players_of_both_addresses_are_checked() {
    let (t, said) = server().await;
    let mut seated = Vec::new();
    for (i, aud) in [HERE, ALSO_HERE, HERE, ALSO_HERE].into_iter().enumerate() {
        let token = token_at(&format!("Rider{i}"), &format!("u{i}"), aud, t.app.now());
        let (s, v) = send(&t, "/seat/v1/sessions", &token).await;
        assert_eq!(s, StatusCode::CREATED, "{v}");
        seated.push(v);
    }
    said.lock().unwrap().gone.insert("u3".into());
    assert_eq!(t.app.check_players().await, Ok(1));
    let mut left = Vec::new();
    for s in &seated {
        left.push(heartbeat(&t, s).await.as_u16());
    }
    assert_eq!(left, [200, 200, 200, 404]);
}

#[tokio::test]
async fn a_whole_server_gone_at_once_is_not_believed() {
    let (t, said) = server().await;
    let mut seated = Vec::new();
    for i in 0..6 {
        let uid = format!("u{i}");
        seated.push(session(&t, &format!("Rider{i}"), &uid).await);
        said.lock().unwrap().gone.insert(uid);
    }
    assert_eq!(t.app.check_players().await, Ok(0));
    for s in &seated {
        assert_eq!(heartbeat(&t, s).await, StatusCode::OK);
    }
}

#[tokio::test]
async fn a_session_takes_only_its_own_players_fresh_token() {
    let (t, _) = server().await;
    let s = session(&t, "Rider", "u1").await;
    let path = format!(
        "/seat/v1/sessions/{}/identity",
        s["sessionId"].as_str().unwrap()
    );
    let key = s["sessionKey"].as_str().unwrap();
    let put = async |name: &str, uid: &str| {
        let body = json!({"identityToken": token_at(name, uid, HERE, t.app.now())});
        t.put(&path, key, body).await
    };
    assert_eq!(put("Rider", "u1").await.0, StatusCode::NO_CONTENT);
    let (s, v) = put("Other", "u2").await;
    assert_eq!((s, code(&v)), (StatusCode::UNAUTHORIZED, "TOKEN_INVALID"));
}

#[tokio::test]
async fn a_gamertag_of_another_account_is_a_new_player() {
    let (t, _) = server().await;
    let erased = Arc::new(Mutex::new(Vec::new()));
    let seen = erased.clone();
    t.app.on_profile_erased(Arc::new(move |xuids| {
        seen.lock().unwrap().extend(xuids);
        Box::pin(async {})
    }));
    let (old_token, first) = presence(&t, "Rider", "u1").await;
    let old_session = session(&t, "Rider", "u1").await;
    let (_, second) = presence(&t, "Rider", "u2").await;
    assert_ne!(first["profiles"], second["profiles"]);
    assert_eq!(erased.lock().unwrap().len(), 3);
    assert_eq!(
        t.get("/seat/v1/friends", &old_token).await.0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(heartbeat(&t, &old_session).await, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn this_servers_own_ban_holds() {
    let (t, _) = server().await;
    presence(&t, "Rider", "u1").await;
    t.app.registry().ban("Rider", false, T0).unwrap();
    let (s, v) = send(&t, "/seat/v1/presence", &token_at("Rider", "u1", HERE, T0)).await;
    assert_eq!((s, code(&v)), (StatusCode::FORBIDDEN, "BANNED"));
}

#[tokio::test]
async fn a_player_erases_only_what_is_theirs_here() {
    let (t, _) = server().await;
    presence(&t, "Rider", "u1").await;
    let erase = async |name: &str, uid: &str| {
        t.call(
            Method::DELETE,
            "/seat/v1/profiles/Rider",
            None,
            IP,
            Some(json!({"identityToken": token_at(name, uid, HERE, t.app.now())})),
        )
        .await
        .0
    };
    assert_eq!(erase("Other", "u2").await, StatusCode::UNAUTHORIZED);
    assert_eq!(erase("Rider", "u9").await, StatusCode::NOT_FOUND);
    assert_eq!(erase("Rider", "u1").await, StatusCode::NO_CONTENT);
    assert_eq!(t.app.registry().count().unwrap(), 0);
}
