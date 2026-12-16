//! A fi-lobby under a fake clock, driven in process (tower), with synthetic keys and names. A
//! player signs in with a token of the synthetic Identity Provider; lobby calls send its presence bearer and its device key (SEAT_API.md §10.2).
#![allow(dead_code)]

use axum::Router;
use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{Method, Request, StatusCode};
use fi_auth::keys::SigningKeys;
use fi_lobby::clock::FakeClock;
use fi_lobby::config::{Keys, Settings};
use fi_lobby::{App, router};
use fi_registry::Registry;
use fi_registry::secrets::IpHashKey;
pub use fi_test_identity::{settings, token};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use tower::ServiceExt;

pub const T0: i64 = 1_795_000_000_000;
pub const GRANT_SEED: u8 = 0x42;

pub fn b64(bytes: &[u8]) -> String {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

pub fn keys() -> Keys {
    Keys {
        ip_key: IpHashKey::new([9; 32]),
        grant: SigningKeys::parse("G", &format!("g1:{}", b64(&[GRANT_SEED; 32]))).unwrap(),
    }
}

pub struct T {
    pub app: App,
    pub router: Router,
    pub clock: Arc<FakeClock>,
    /// The device each presence token sends as `X-Fi-Device-Key`.
    pub devices: Mutex<HashMap<String, u8>>,
}

impl T {
    pub fn new() -> Self {
        Self::with_registry(Registry::open_in_memory().unwrap())
    }

    pub fn with_registry(registry: Registry) -> Self {
        Self::with(registry, settings())
    }

    pub fn with(registry: Registry, settings: Settings) -> Self {
        let clock = Arc::new(FakeClock::new(T0));
        let app = App::new(registry, keys(), settings, clock.clone());
        Self {
            router: router(app.clone()),
            app,
            clock,
            devices: Mutex::new(HashMap::new()),
        }
    }

    /// The built-in policy's version.
    pub fn policy(&self) -> String {
        self.app.settings().privacy.version.clone()
    }

    pub async fn call(
        &self,
        method: Method,
        path: &str,
        token: Option<&str>,
        ip: &str,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
        let mut b = Request::builder().method(method).uri(path);
        // SEAT_API.md v1.5 §1: the game sessions, the roster, lobbies and invites are
        // game-scoped.
        if path.starts_with("/seat/v1/sessions")
            || path.starts_with("/seat/v1/lobb")
            || path.starts_with("/seat/v1/invites")
        {
            b = b.header("x-fi-game", "fh2");
        }
        if let Some(t) = token {
            b = b.header("authorization", format!("Bearer {t}"));
            if path.starts_with("/vm/v1/")
                && let Some(d) = self.devices.lock().unwrap().get(t)
            {
                b = b.header("x-fi-device-key", device(*d));
            }
        }
        let body = match body {
            Some(v) => {
                b = b.header("content-type", "application/json");
                Body::from(serde_json::to_vec(&v).unwrap())
            }
            None => Body::empty(),
        };
        let mut req = b.body(body).unwrap();
        let addr: SocketAddr = format!("{ip}:40000").parse().unwrap();
        req.extensions_mut().insert(ConnectInfo(addr));
        let res = self.router.clone().oneshot(req).await.unwrap();
        let status = res.status();
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        let v = if bytes.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&bytes)
                .unwrap_or(Value::String(String::from_utf8_lossy(&bytes).into()))
        };
        (status, v)
    }

    pub async fn get(&self, path: &str, token: &str) -> (StatusCode, Value) {
        self.call(Method::GET, path, Some(token), "198.51.100.1", None)
            .await
    }

    pub async fn post(&self, path: &str, token: &str, body: Value) -> (StatusCode, Value) {
        self.call(Method::POST, path, Some(token), "198.51.100.1", Some(body))
            .await
    }

    pub async fn delete(&self, path: &str, token: &str) -> (StatusCode, Value) {
        self.call(Method::DELETE, path, Some(token), "198.51.100.1", None)
            .await
    }

    pub async fn put(&self, path: &str, token: &str, body: Value) -> (StatusCode, Value) {
        self.call(Method::PUT, path, Some(token), "198.51.100.1", Some(body))
            .await
    }

    /// `POST /seat/v1/presence` from `ip`: the answer.
    pub async fn sign_in(&self, name: &str, ip: &str) -> (StatusCode, Value) {
        self.call(
            Method::POST,
            "/seat/v1/presence",
            None,
            ip,
            Some(identity(name)),
        )
        .await
    }

    /// Signs `name` in: the presence answer, plus the fh2 `xuid` and `profileId` for the lobby
    /// suites' convenience.
    pub async fn register(&self, name: &str, device: u8, ip: &str) -> Value {
        let (s, mut v) = self.sign_in(name, ip).await;
        assert_eq!(s, StatusCode::OK, "{v}");
        let token = v["token"].as_str().unwrap().to_owned();
        self.devices.lock().unwrap().insert(token.clone(), device);
        let fh2 = v["profiles"][0].clone();
        v["xuid"] = fh2["xuid"].clone();
        v["profileId"] = fh2["profileId"].clone();
        v
    }

    /// Signs a name in and returns its presence token.
    pub async fn player(&self, name: &str, device: u8) -> String {
        self.register(name, device, &format!("198.51.100.{device}"))
            .await["token"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    /// Makes `a` and `b` friends at the provider, as the server reads it.
    pub fn befriend(&self, a: &str, b: &str) {
        fi_test_identity::befriend(&self.app, a, b);
    }

    /// Every event of the token's page from `after` (the epoch of this process).
    pub async fn events(&self, token: &str) -> Vec<Value> {
        let epoch = self.app.epoch();
        let (s, v) = self
            .get(&format!("/vm/v1/events?epoch={epoch}&after=0"), token)
            .await;
        assert_eq!(s, StatusCode::OK, "{v}");
        v["events"].as_array().cloned().unwrap_or_default()
    }

    pub async fn events_of(&self, token: &str, kind: &str) -> Vec<Value> {
        self.events(token)
            .await
            .into_iter()
            .filter(|e| e["type"] == kind)
            .collect()
    }

    pub async fn host(&self, token: &str, lobby_id: &str) -> Value {
        let (s, v) = self
            .post(
                "/vm/v1/lobbies",
                token,
                json!({"lobbyId": lobby_id, "seats": 4, "name": "Sunday drive", "endpoint": {"port": 5101}}),
            )
            .await;
        assert_eq!(s, StatusCode::CREATED, "{v}");
        v
    }

    pub fn advance(&self, secs: i64) {
        self.clock.advance_secs(secs);
        self.app.tick();
    }
}

/// The body of a sign-in or an erasure by `name`.
pub fn identity(name: &str) -> Value {
    json!({"identityToken": token(name)})
}

pub fn device(n: u8) -> String {
    let sk = ed25519_dalek::SigningKey::from_bytes(&[n; 32]);
    b64(sk.verifying_key().as_bytes())
}

pub const LOBBY_A: &str = "5f1c1d0e-0000-4000-8000-000000000001";
pub const LOBBY_B: &str = "5f1c1d0e-0000-4000-8000-000000000002";
