//! Log capture (its own test binary, so the global subscriber sees every thread): register (minted
//! and restore), sign-in (right, wrong, unknown), friends with the long-poll, privacy, a report, a
//! seat session, self delete, a lobby with a code and a request, at TRACE. No line may carry a PIN,
//! the client address, its ip_hash, a presence token, a session key, a PIN hash, a report's text or
//! an invite code (SEAT_API.md §1, §7, §9.1; AGENTS.md "Safety").

mod common;

use axum::http::Method;
use common::*;
use serde_json::json;
use std::io::Write;
use std::sync::{Arc, Mutex};

#[derive(Clone, Default)]
struct Buf(Arc<Mutex<Vec<u8>>>);

impl Write for Buf {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(b);
        Ok(b.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn no_pin_address_ip_hash_token_or_code_is_logged() {
    let buf = Buf::default();
    let w = buf.clone();
    tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .json()
        .with_writer(move || w.clone())
        .init();
    let t = T::new();
    let ip = "203.0.113.77";
    let (_, minted) = t
        .call(
            Method::POST,
            "/seat/v1/profiles",
            None,
            ip,
            Some(json!({"name": "Minted"})),
        )
        .await;
    let minted_pin = minted["pin"].as_str().unwrap().to_owned();
    let v = t.register("Rider", 1, ip).await;
    let token = v["token"].as_str().unwrap().to_owned();
    for (name, pin) in [("Rider", "111112"), ("Nobody", "222223")] {
        t.call(
            Method::POST,
            "/seat/v1/presence",
            None,
            ip,
            Some(json!({"name": name, "pin": pin})),
        )
        .await;
    }
    let pal = t.player("Pal", 2).await;
    t.befriend(("Rider", &token), ("Pal", &pal)).await;
    let cursor = t.get("/seat/v1/friends", &pal).await.1["cursor"].clone();
    t.get(
        &format!("/seat/v1/friends?since={}", cursor.as_u64().unwrap() + 1),
        &pal,
    )
    .await;
    let details = "synthetic-report-text-4711";
    t.post(
        "/seat/v1/reports",
        &token,
        json!({"name": "Pal", "reason": "other", "details": details}),
    )
    .await;
    let (_, seat) = t
        .call(
            Method::POST,
            "/seat/v1/sessions",
            None,
            ip,
            Some(json!({"name": "Rider", "pin": PIN})),
        )
        .await;
    let session_key = seat["sessionKey"].as_str().unwrap().to_owned();
    let code = t.host(&token, LOBBY_A).await["code"]
        .as_str()
        .unwrap()
        .to_owned();
    let stranger = t.player("Stranger", 3).await;
    t.call(
        Method::POST,
        "/vm/v1/lobbies/requests",
        Some(&stranger),
        ip,
        Some(json!({"code": code})),
    )
    .await;
    t.call(
        Method::POST,
        "/vm/v1/lobbies/requests",
        Some(&stranger),
        ip,
        Some(json!({"code": "00000000"})),
    )
    .await;
    t.get("/vm/v1/seat", &pal).await;
    let phc = t.app.registry().pin_hash("minted").unwrap().unwrap();
    t.call(
        Method::DELETE,
        "/seat/v1/profiles/Minted",
        None,
        ip,
        Some(json!({"pin": minted_pin})),
    )
    .await;

    let logs = String::from_utf8(buf.0.lock().unwrap().clone()).unwrap();
    assert!(logs.contains("registered"), "the capture works: {logs}");
    assert!(logs.contains("report filed") && logs.contains("profile deleted"));
    let ip_hash = fi_registry::ip_hash(&keys().ip_key, ip.parse().unwrap());
    for (what, secret) in [
        ("pin", PIN),
        ("minted pin", minted_pin.as_str()),
        ("pin hash", phc.as_str()),
        ("wrong pin", "111112"),
        ("unknown-name pin", "222223"),
        ("address", ip),
        ("ip_hash", ip_hash.as_str()),
        ("token", token.as_str()),
        ("session key", session_key.as_str()),
        ("report text", details),
        ("invite code", code.as_str()),
    ] {
        assert!(!logs.contains(secret), "{what} leaked into the logs");
    }
}
