//! A synthetic forzamp-server in process: fi-lobby over an in-memory registry, the game plane
//! over a temporary game.sqlite as the router's fallback, and players registered, signed in and
//! seated through the seat API (`POST /seat/v1/sessions` with `X-Fi-Game: fh2`), whose session
//! keys every game request sends as `X-Fi-Session`.
#![allow(dead_code)]

pub mod gold;
#[allow(unused_imports)]
pub use gold::*;

use axum::Router;
use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{Method, Request, StatusCode};
use fi_auth::keys::SigningKeys;
use fi_lobby::clock::FakeClock;
use fi_lobby::config::{Keys, Settings};
use fi_node::Node;
use fi_node::game::GamePlane;
use fi_registry::Registry;
use fi_registry::secrets::{IpHashKey, Peppers};
use fi_xtsw::{Envelope, Schema, decode_results, encode_params, parse_envelope};
use http_body_util::BodyExt;
use serde_json::{Value as Json, json};
use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use tower::ServiceExt;

/// A made-up XUID for parameters that name some player (never a session's).
pub const ME: u64 = 2_535_200_000_000_101;
/// A made-up XUID of another player this server never saw.
pub const MATE: u64 = 2_535_200_000_000_202;
/// The first player's synthetic name.
pub const ME_TAG: &str = "Tester";
/// The second player's synthetic name.
pub const MATE_TAG: &str = "Mate";
pub const PIN: &str = "482913";
/// A real route and car of the game data (Castelletto High Speed, Supra), T-S2 §8.9.
pub const TRACK: u32 = 574;
pub const CAR: u32 = 461;
/// The inflated init length of a real Rivals ghost (T-S2 §8.9).
pub const INIT_LEN: usize = 4717;
pub const RPC_HOST: &str = "gameservices.fh2.forzamotorsport.net";

pub fn data_dir() -> PathBuf {
    PathBuf::from(std::env::var("FI_GAME_DATA_DIR").expect("FI_GAME_DATA_DIR (cargo sets it)"))
}

pub fn now_ms() -> i64 {
    fi_node::game::now_ms()
}

fn b64(bytes: &[u8]) -> String {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

fn keys() -> Keys {
    Keys {
        peppers: Peppers::single([7; 32]),
        ip_key: IpHashKey::new([9; 32]),
        grant: SigningKeys::parse("G", &format!("g1:{}", b64(&[0x42; 32]))).unwrap(),
    }
}

/// One seated player: its router and its game session.
#[derive(Clone)]
pub struct Client {
    pub router: Router,
    /// `X-Fi-Session`.
    pub key: String,
    /// The session's XUID for fh2.
    pub xuid: u64,
    /// The registered name.
    pub tag: String,
}

pub struct Run {
    pub dir: tempfile::TempDir,
    pub node: Node,
    pub router: Router,
    /// The first player, [`ME_TAG`].
    pub app: Client,
    /// The seat service's clock (friendships, presence and sessions are stamped with it).
    pub clock: Arc<FakeClock>,
}

pub struct Answer {
    pub status: StatusCode,
    pub headers: axum::http::HeaderMap,
    pub body: Vec<u8>,
}

impl Answer {
    pub fn json(&self) -> Json {
        serde_json::from_slice(&self.body).unwrap_or(Json::Null)
    }
}

pub async fn send(router: &Router, mut req: Request<Body>) -> Answer {
    let addr: SocketAddr = "192.168.1.20:40000".parse().unwrap();
    req.extensions_mut().insert(ConnectInfo(addr));
    let r = router.clone().oneshot(req).await.unwrap();
    let status = r.status();
    let headers = r.headers().clone();
    let body = r.into_body().collect().await.unwrap().to_bytes().to_vec();
    Answer {
        status,
        headers,
        body,
    }
}

pub async fn seat(
    router: &Router,
    method: Method,
    path: &str,
    token: Option<&str>,
    body: Json,
) -> Answer {
    let mut b = Request::builder()
        .method(method)
        .uri(path)
        .header("content-type", "application/json")
        .header("x-fi-game", "fh2");
    if let Some(t) = token {
        b = b.header("authorization", format!("Bearer {t}"));
    }
    send(router, b.body(Body::from(body.to_string())).unwrap()).await
}

/// The router of `node` as forzamp-server mounts it (`fi_node::router`).
pub fn router_of(node: &Node) -> Router {
    fi_node::router(node.clone())
}

/// A fresh server in a new temporary folder with [`ME_TAG`] seated.
pub async fn start() -> Run {
    start_with(
        tempfile::tempdir().unwrap(),
        Registry::open_in_memory().unwrap(),
    )
    .await
}

/// As [`start`], with the registry in the folder's `registry.sqlite` (the owner's CLI opens it).
pub async fn start_on_files() -> Run {
    let dir = tempfile::tempdir().unwrap();
    let registry = Registry::open(&dir.path().join("registry.sqlite")).unwrap();
    start_with(dir, registry).await
}

async fn start_with(dir: tempfile::TempDir, registry: Registry) -> Run {
    let clock = Arc::new(FakeClock::new(now_ms()));
    let lobby = fi_lobby::App::new(registry, keys(), Settings::default(), clock.clone());
    let gamedata: BTreeMap<String, PathBuf> = [("fh2".to_owned(), data_dir())].into();
    let game = GamePlane::open(&dir.path().join("game.sqlite"), &gamedata).unwrap();
    let node = Node {
        lobby,
        game: Arc::new(game),
    };
    let router = router_of(&node);
    let app = player_on(&router, ME_TAG).await;
    Run {
        dir,
        node,
        router,
        app,
        clock,
    }
}

/// Registers `name`, accepts the policy and opens its fh2 game session.
pub async fn player_on(router: &Router, name: &str) -> Client {
    let a = seat(
        router,
        Method::POST,
        "/seat/v1/profiles",
        None,
        json!({"name": name, "pin": PIN}),
    )
    .await;
    assert_eq!(a.status, StatusCode::CREATED, "{:?}", a.json());
    let a = seat(
        router,
        Method::POST,
        "/seat/v1/presence",
        None,
        json!({"name": name, "pin": PIN}),
    )
    .await;
    assert_eq!(a.status, StatusCode::OK, "{:?}", a.json());
    let token = a.json()["token"].as_str().unwrap().to_owned();
    let version = Settings::default().privacy.version.clone();
    let a = seat(
        router,
        Method::PUT,
        "/seat/v1/privacy",
        Some(&token),
        json!({"accepted": true, "version": version}),
    )
    .await;
    assert_eq!(a.status, StatusCode::NO_CONTENT, "{:?}", a.json());
    let a = seat(
        router,
        Method::POST,
        "/seat/v1/sessions",
        None,
        json!({"name": name, "pin": PIN}),
    )
    .await;
    assert_eq!(a.status, StatusCode::CREATED, "{:?}", a.json());
    let s = a.json();
    Client {
        router: router.clone(),
        key: s["sessionKey"].as_str().unwrap().to_owned(),
        xuid: s["xuid"].as_str().unwrap().parse().unwrap(),
        tag: name.to_owned(),
    }
}

impl Run {
    /// Another seated player on the same server.
    pub async fn player(&self, name: &str) -> Client {
        player_on(&self.router, name).await
    }

    /// The game store, for checks of what was written.
    pub fn db(&self) -> rusqlite::Connection {
        rusqlite::Connection::open(self.dir.path().join("game.sqlite")).unwrap()
    }
}

/// The class names the hook sends (`X-ClassName`).
pub fn class_header(key: &str) -> String {
    let assembly = if key.starts_with("Xls.") {
        "Xls.WebServices"
    } else {
        "Forza.WebServices"
    };
    format!("{key}, {assembly}")
}

static REQUEST: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// A fresh `X-Fh2-Request-Id`.
pub fn next_id() -> String {
    REQUEST
        .fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        .to_string()
}

/// One Forza RPC with the session `key` and request id `id`: the raw HTTP answer.
pub async fn rpc_with(
    c: &Client,
    key: &str,
    method: &str,
    params: &Json,
    session: &str,
    id: &str,
    lang: Option<&str>,
) -> Answer {
    let body = encode_params(Schema::fh2(), key, method, params).unwrap();
    rpc_body(c, key, method, body, session, id, lang).await
}

/// One Forza RPC of `c` with the exact request bytes the game sent (a capture's): the raw HTTP
/// answer.
pub async fn rpc_bytes(c: &Client, key: &str, method: &str, body: &[u8]) -> Answer {
    rpc_body(c, key, method, body.to_vec(), &c.key, &next_id(), None).await
}

async fn rpc_body(
    c: &Client,
    key: &str,
    method: &str,
    body: Vec<u8>,
    session: &str,
    id: &str,
    lang: Option<&str>,
) -> Answer {
    let mut b = Request::builder()
        .method("POST")
        .uri(format!("/{RPC_HOST}/Services.FH2Release/o.xtsw"))
        .header("x-fi-session", session)
        .header("x-fi-game", "fh2")
        .header(
            "x-fh2-original-url",
            format!("https://{RPC_HOST}/Services.FH2Release/o.xtsw"),
        )
        .header("x-fh2-request-id", id)
        .header("x-classname", class_header(key))
        .header("x-method", method)
        .header("content-type", "bin/xtsw");
    if let Some(l) = lang {
        b = b.header("x-fh2-lang", l);
    }
    send(&c.router, b.body(Body::from(body)).unwrap()).await
}

/// One Forza RPC of `c`: the raw HTTP answer.
pub async fn rpc_raw(c: &Client, key: &str, method: &str, params: &Json) -> Answer {
    rpc_with(c, key, method, params, &c.key, &next_id(), None).await
}

/// The outcome of an answer: `Ok(results JSON)` or `Err(Xls code)`.
pub fn outcome(a: &Answer, key: &str, method: &str) -> Result<Json, u32> {
    assert_eq!(
        a.status,
        StatusCode::OK,
        "{method}: {}",
        String::from_utf8_lossy(&a.body)
    );
    match parse_envelope(&a.body).unwrap() {
        Envelope::Ok { results } => Ok(decode_results(Schema::fh2(), key, method, results)
            .unwrap()
            .into_json()),
        Envelope::Error { code, .. } => Err(code),
    }
}

/// A Forza RPC of `c`: `Ok(results JSON)` or `Err(Xls code)`.
pub async fn rpc(c: &Client, key: &str, method: &str, params: &Json) -> Result<Json, u32> {
    let a = rpc_raw(c, key, method, params).await;
    outcome(&a, key, method)
}

/// A JSON host request of `c` (`GET` when `body` is `None`).
pub async fn live(c: &Client, host: &str, path_and_query: &str, body: Option<Json>) -> Answer {
    let mut b = Request::builder()
        .uri(format!("/{host}{path_and_query}"))
        .header("x-fi-session", &c.key)
        .header("x-fi-game", "fh2")
        .header(
            "x-fh2-original-url",
            format!("https://{host}{path_and_query}"),
        )
        .header("x-fh2-request-id", next_id());
    let body = match body {
        Some(j) => {
            b = b.method("POST").header("content-type", "application/json");
            Body::from(j.to_string())
        }
        None => {
            b = b.method("GET");
            Body::empty()
        }
    };
    send(&c.router, b.body(body).unwrap()).await
}

/// The bytes of a hex text (a capture's).
pub fn unhex(text: &str) -> Vec<u8> {
    let t: String = text.split_whitespace().collect();
    (0..t.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&t[i..i + 2], 16).unwrap())
        .collect()
}

pub fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// `bytes` with every registry-minted XUID moved to the one the registry minted before CR-S177
/// (S-FH3-1c): a name now gets three ids (fh2, fm5, fh3) where it got two (fh2, fm5), so the
/// `k`-th name's fh2 and fm5 XUIDs `REGISTRY_FLOOR + 3k (+1)` were `REGISTRY_FLOOR + 2k (+1)` when
/// the recorded replies (`fixtures/golden.txt`) were made. Only the ids move (one to one); an fh3
/// XUID (`REGISTRY_FLOOR + 3k + 2`) fails the comparison; every other byte is compared as it is.
pub fn as_recorded(bytes: &[u8]) -> Vec<u8> {
    const SPAN: u64 = 3 * 10_000;
    let floor = fi_protocol::registry::REGISTRY_FLOOR;
    let mut out = bytes.to_vec();
    let mut i = 0;
    while i + 8 <= out.len() {
        let x = u64::from_be_bytes(out[i..i + 8].try_into().unwrap());
        if (floor..floor + SPAN).contains(&x) {
            let (k, r) = ((x - floor) / 3, (x - floor) % 3);
            // An fh3 XUID has no recorded counterpart: in an FH2 or FM5 reply it is a leak, and
            // mapping it would make it equal another name's recorded id.
            assert!(
                r < 2,
                "an fh3 XUID ({x}) in a recorded FH2/FM5 reply at byte {i}"
            );
            out[i..i + 8].copy_from_slice(&(floor + 2 * k + r).to_be_bytes());
            i += 8;
        } else {
            i += 1;
        }
    }
    out
}
