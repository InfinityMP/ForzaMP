//! The seat API over the router (SEAT_API.md; CR-S148..S150): every route with MKWMP launcher
//! bodies and every code of §12, the nested envelope, `no-store`, the friends long-poll and its
//! cursor, consent always enforced, reports, self delete, bans, thin seat sessions, status, ping and
//! the privacy text. Synthetic names only.

mod common;

use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{Method, Request, StatusCode};
use common::*;
use fi_protocol::seat::SeatCode;
use fi_registry::Registry;
use http_body_util::BodyExt;
use serde_json::{Value, json};
use std::collections::HashSet;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use tower::ServiceExt;

const IP: &str = "198.51.100.1";

/// Every code a test saw, to check §12 is covered.
static SEEN: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn code(v: &Value) -> Option<&str> {
    let c = v["error"]["code"].as_str();
    if let Some(c) = c {
        SEEN.lock().unwrap().push(c.to_owned());
        assert!(
            v["error"]["message"].is_string(),
            "every refusal has a message: {v}"
        );
    }
    c
}

async fn raw(
    t: &T,
    method: Method,
    path: &str,
    headers: &[(&str, &str)],
    body: Option<Vec<u8>>,
) -> (StatusCode, axum::http::HeaderMap, Vec<u8>) {
    let mut b = Request::builder().method(method).uri(path);
    for (k, v) in headers {
        b = b.header(*k, *v);
    }
    let mut req = b
        .body(body.map(Body::from).unwrap_or_else(Body::empty))
        .unwrap();
    req.extensions_mut().insert(ConnectInfo(
        format!("{IP}:4000").parse::<SocketAddr>().unwrap(),
    ));
    let res = t.router.clone().oneshot(req).await.unwrap();
    let (parts, body) = res.into_parts();
    (
        parts.status,
        parts.headers,
        body.collect().await.unwrap().to_bytes().to_vec(),
    )
}

async fn anon(t: &T, method: Method, path: &str, body: Value) -> (StatusCode, Value) {
    t.call(method, path, None, IP, Some(body)).await
}

#[tokio::test]
async fn register_look_up_and_restore() {
    let t = T::new();
    // Minted: 201 {name, pin}, the PIN passes the mint rule, no-store.
    let (s, h, b) = raw(
        &t,
        Method::POST,
        "/seat/v1/profiles",
        &[("content-type", "application/json")],
        Some(br#"{"name":"Rider7"}"#.to_vec()),
    )
    .await;
    assert_eq!(s, StatusCode::CREATED);
    assert_eq!(h["cache-control"], "no-store");
    let v: Value = serde_json::from_slice(&b).unwrap();
    assert_eq!(v["name"], "Rider7");
    let pin = v["pin"].as_str().unwrap();
    assert!(fi_protocol::registry::pin_rule(pin).is_none());
    // Look-up: registered case, reserved, invalid.
    let (s, v) = t
        .call(Method::GET, "/seat/v1/profiles/RIDER7", None, IP, None)
        .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(
        v,
        json!({"name": "Rider7", "registered": true, "reserved": false})
    );
    let v = t
        .call(Method::GET, "/seat/v1/profiles/Admin", None, IP, None)
        .await
        .1;
    assert_eq!(
        v,
        json!({"name": "Admin", "registered": false, "reserved": true})
    );
    let v = t
        .call(Method::GET, "/seat/v1/profiles/a_b", None, IP, None)
        .await
        .1;
    assert_eq!(v["registered"], false);
    // Refusals in §3.2's order.
    for (body, status, want) in [
        (json!({"name": "a_b"}), 400, "NAME_INVALID"),
        (json!({"name": "x".repeat(16)}), 400, "NAME_INVALID"),
        (json!({"name": "Good", "pin": "12345"}), 400, "NAME_INVALID"),
        (json!({"name": "admin"}), 403, "NAME_RESERVED"),
        (json!({"name": "rider7"}), 409, "NAME_REGISTERED"),
        (
            json!({"name": "Good", "game": "fh2"}),
            422,
            "REQUEST_INVALID",
        ),
        (json!({"gamertag": "Good"}), 422, "REQUEST_INVALID"),
    ] {
        let (s, e) = anon(&t, Method::POST, "/seat/v1/profiles", body).await;
        assert_eq!((s.as_u16(), code(&e)), (status, Some(want)), "{e}");
    }
    // A restore: any 6 digits, echoed (no run rule on an incoming PIN).
    let (s, v) = anon(
        &t,
        Method::POST,
        "/seat/v1/profiles",
        json!({"name": "Restored", "pin": "123456"}),
    )
    .await;
    assert_eq!(
        (s, v["pin"].as_str()),
        (StatusCode::CREATED, Some("123456"))
    );
    // A body over 16 KiB.
    let (s, _, b) = raw(
        &t,
        Method::POST,
        "/seat/v1/profiles",
        &[("content-type", "application/json")],
        Some(vec![b' '; 17 * 1024]),
    )
    .await;
    let e: Value = serde_json::from_slice(&b).unwrap();
    assert_eq!((s.as_u16(), code(&e)), (413, Some("TOO_LARGE")));
}

#[tokio::test]
async fn sign_in_presence_answer_and_sign_out() {
    let t = T::new();
    t.register_only("Rider", IP).await;
    let (s, v) = t.sign_in("rider", IP).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let token = v["token"].as_str().unwrap();
    assert!(token.len() == 64 && token.bytes().all(|b| b.is_ascii_hexdigit()));
    assert_eq!(v["name"], "Rider");
    assert_eq!(v["ttlMs"], 90_000);
    assert_eq!(v["privacyAccepted"], false, "no consent yet");
    assert_eq!(v["privacyVersion"], t.policy());
    assert_eq!(v["privacyEnforced"], true);
    let p = v["profiles"].as_array().unwrap();
    assert_eq!(
        (p[0]["game"].as_str(), p[1]["game"].as_str()),
        (Some("fh2"), Some("fm5"))
    );
    let (s, e) = anon(
        &t,
        Method::POST,
        "/seat/v1/presence",
        json!({"name": "Rider", "pin": "111112"}),
    )
    .await;
    assert_eq!((s.as_u16(), code(&e)), (401, Some("PIN_WRONG")));
    let (s, e) = anon(
        &t,
        Method::POST,
        "/seat/v1/presence",
        json!({"name": "Nobody", "pin": PIN}),
    )
    .await;
    assert_eq!((s.as_u16(), code(&e)), (404, Some("PROFILE_NOT_FOUND")));
    // Sign-out is idempotent; the token is gone.
    for _ in 0..2 {
        let (s, _) = t.delete("/seat/v1/presence", token).await;
        assert_eq!(s, StatusCode::NO_CONTENT);
    }
    let (s, e) = t.get("/seat/v1/friends", token).await;
    assert_eq!((s.as_u16(), code(&e)), (401, Some("PRESENCE_NOT_FOUND")));
    let (s, e) = t
        .call(Method::GET, "/seat/v1/friends", None, IP, None)
        .await;
    assert_eq!((s.as_u16(), code(&e)), (401, Some("PRESENCE_NOT_FOUND")));
}

#[tokio::test]
async fn four_presences_per_profile_the_fifth_ends_the_oldest_and_the_ttl_is_90s() {
    let t = T::new();
    t.register_only("Rider", IP).await;
    let mut tokens = Vec::new();
    for i in 0..5 {
        t.advance(1);
        let (_, v) = t.sign_in("Rider", &format!("198.51.100.{}", 10 + i)).await;
        tokens.push(v["token"].as_str().unwrap().to_owned());
    }
    let (s, _) = t
        .put("/seat/v1/privacy", &tokens[0], json!({"accepted": false}))
        .await;
    assert_eq!(s, StatusCode::UNAUTHORIZED, "the oldest made room");
    for tk in &tokens[1..] {
        let (s, _) = t
            .put("/seat/v1/privacy", tk, json!({"accepted": false}))
            .await;
        assert_eq!(s, StatusCode::NO_CONTENT);
    }
    t.advance(91);
    let (s, e) = t
        .put("/seat/v1/privacy", &tokens[4], json!({"accepted": false}))
        .await;
    assert_eq!((s.as_u16(), code(&e)), (401, Some("PRESENCE_NOT_FOUND")));
}

#[tokio::test]
async fn consent_is_always_enforced_and_versioned() {
    let t = T::new();
    t.register_only("Rider", IP).await;
    let token = t.sign_in("Rider", IP).await.1["token"]
        .as_str()
        .unwrap()
        .to_owned();
    for (m, path, body) in [
        (Method::GET, "/seat/v1/friends", None),
        (
            Method::POST,
            "/seat/v1/friends",
            Some(json!({"name": "Pal"})),
        ),
        (Method::POST, "/seat/v1/friends/Pal/accept", None),
        (Method::GET, "/seat/v1/reports", None),
        (
            Method::POST,
            "/seat/v1/reports",
            Some(json!({"name": "Pal", "reason": "hate"})),
        ),
    ] {
        let (s, e) = t.call(m, path, Some(&token), IP, body).await;
        assert_eq!(
            (s.as_u16(), code(&e)),
            (403, Some("PRIVACY_REQUIRED")),
            "{path}"
        );
        assert_eq!(e["error"]["privacyVersion"], t.policy());
    }
    // Always open without consent: delete friend, withdraw report (404 nothing open), privacy.
    let (s, _) = t.delete("/seat/v1/friends/Pal", &token).await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    let (s, e) = t.delete("/seat/v1/reports", &token).await;
    assert_eq!((s.as_u16(), code(&e)), (404, Some("REPORT_NOT_FOUND")));
    let (s, e) = t
        .put("/seat/v1/privacy", &token, json!({"accepted": true}))
        .await;
    assert_eq!((s.as_u16(), code(&e)), (400, Some("REQUEST_INVALID")));
    let (s, e) = t
        .put(
            "/seat/v1/privacy",
            &token,
            json!({"accepted": true, "version": "0".repeat(64)}),
        )
        .await;
    assert_eq!((s.as_u16(), code(&e)), (409, Some("PRIVACY_VERSION")));
    assert_eq!(e["error"]["privacyVersion"], t.policy());
    let (s, e) = t
        .put(
            "/seat/v1/privacy",
            &token,
            json!({"accepted": true, "version": t.policy(), "extra": 1}),
        )
        .await;
    assert_eq!((s.as_u16(), code(&e)), (422, Some("REQUEST_INVALID")));
    let (s, _) = t
        .put(
            "/seat/v1/privacy",
            &token,
            json!({"accepted": true, "version": t.policy()}),
        )
        .await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    assert_eq!(t.get("/seat/v1/friends", &token).await.0, StatusCode::OK);
    assert_eq!(t.sign_in("Rider", IP).await.1["privacyAccepted"], true);
    // Withdraw: gated again.
    t.put("/seat/v1/privacy", &token, json!({"accepted": false}))
        .await;
    let (_, e) = t.get("/seat/v1/friends", &token).await;
    assert_eq!(code(&e), Some("PRIVACY_REQUIRED"));
}

#[tokio::test]
async fn the_privacy_text_etag_304_cors_and_status() {
    let t = T::new();
    let (s, h, b) = raw(
        &t,
        Method::GET,
        "/privacy",
        &[("accept", "text/markdown")],
        None,
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(h["content-type"], "text/markdown; charset=utf-8");
    assert_eq!(h["access-control-allow-origin"], "*");
    assert_eq!(h["cache-control"], "no-cache");
    let etag = h["etag"].to_str().unwrap().to_owned();
    assert_eq!(etag, format!("\"{}\"", t.policy()));
    let text = String::from_utf8(b).unwrap();
    assert_eq!(fi_auth::hex(&fi_auth::sha256(text.as_bytes())), t.policy());
    assert!(
        text.contains("keyed hash of the IP addresses") && text.contains("Política de privacidade")
    );
    assert!(text.contains("never expire") && text.contains("90 days"));
    assert!(text.len() <= fi_protocol::seat::PRIVACY_TEXT_MAX);
    for inm in [etag.clone(), format!("W/{etag}"), "*".to_owned()] {
        let (s, _, _) = raw(
            &t,
            Method::GET,
            "/privacy",
            &[("if-none-match", &inm)],
            None,
        )
        .await;
        assert_eq!(s, StatusCode::NOT_MODIFIED, "{inm}");
    }
    let (s, h, b) = raw(&t, Method::GET, "/seat/v1/status", &[], None).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(h["access-control-allow-origin"], "*");
    assert_eq!(h["cache-control"], "no-store");
    let v: Value = serde_json::from_slice(&b).unwrap();
    let st: fi_protocol::seat::SeatStatus = serde_json::from_value(v.clone()).unwrap();
    assert_eq!(st.boot_id, t.app.epoch());
    assert_eq!(
        (st.name.as_str(), st.seats_total, st.queued),
        ("ForzaMP", 16, 0)
    );
    // owner 2026-12-04: voice chat removed (use Discord): no voicePort, no "voice" feature
    assert!(v.get("voicePort").is_none());
    assert_eq!(st.features, vec!["queue".to_owned()]);
    assert_eq!(
        (st.games.clone(), st.udp_port, st.protocol),
        (vec!["fh2".to_owned()], 8140, fi_protocol::seat::PROTOCOL)
    );
    assert_eq!(st.privacy.version, t.policy());
    assert!(st.privacy.enforced);
    assert!(v.get("lobbyCa").is_none() && v.get("reportKinds").is_none());
    let (s, _, b) = raw(&t, Method::GET, "/ping", &[], None).await;
    assert_eq!((s, b.len()), (StatusCode::NO_CONTENT, 0));
}

#[tokio::test]
async fn friends_request_accept_decline_and_the_list() {
    let t = T::new();
    let ann = t.player("Ann", 1).await;
    let bob = t.player("Bob", 2).await;
    let cid = t.player("Cid", 3).await;
    let (s, v) = t
        .post("/seat/v1/friends", &ann, json!({"name": "BOB"}))
        .await;
    assert_eq!(
        (s, v),
        (StatusCode::OK, json!({"name": "Bob", "state": "pending"}))
    );
    for (who, name, status, want) in [
        (&ann, "bob", 409, "FRIEND_PENDING"),
        (&ann, "Ann", 400, "FRIEND_SELF"),
        (&ann, "Nobody", 404, "FRIEND_UNKNOWN"),
    ] {
        let (s, e) = t.post("/seat/v1/friends", who, json!({"name": name})).await;
        assert_eq!((s.as_u16(), code(&e)), (status, Some(want)));
    }
    let l = t.get("/seat/v1/friends", &bob).await.1;
    assert_eq!(l["incoming"][0]["name"], "Ann");
    assert_eq!(l["incoming"][0]["since"], T0 / 1000);
    assert_eq!(l["incoming"][0]["profiles"].as_array().unwrap().len(), 3);
    assert_eq!(
        t.get("/seat/v1/friends", &ann).await.1["outgoing"][0]["name"],
        "Bob"
    );
    let (s, e) = t.post("/seat/v1/friends/Cid/accept", &bob, json!({})).await;
    assert_eq!((s.as_u16(), code(&e)), (404, Some("REQUEST_NOT_FOUND")));
    let (s, _) = t.post("/seat/v1/friends/ann/accept", &bob, json!({})).await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    let (s, e) = t
        .post("/seat/v1/friends", &bob, json!({"name": "Ann"}))
        .await;
    assert_eq!((s.as_u16(), code(&e)), (409, Some("FRIEND_EXISTS")));
    // A request to someone who asked first accepts.
    t.post("/seat/v1/friends", &cid, json!({"name": "Ann"}))
        .await;
    let (_, v) = t
        .post("/seat/v1/friends", &ann, json!({"name": "cid"}))
        .await;
    assert_eq!(v["state"], "accepted");
    // States: online for signed-in friends, then offline after sign-out; order and fields.
    let l: fi_protocol::seat::FriendLists =
        serde_json::from_value(t.get("/seat/v1/friends", &ann).await.1).unwrap();
    let names: Vec<_> = l
        .friends
        .iter()
        .map(|f| (f.name.as_str(), f.state.as_str()))
        .collect();
    assert_eq!(names, [("Bob", "online"), ("Cid", "online")]);
    t.delete("/seat/v1/presence", &cid).await;
    t.call(
        Method::POST,
        "/seat/v1/sessions",
        None,
        IP,
        Some(json!({"name": "Bob", "pin": PIN})),
    )
    .await;
    let l = t.get("/seat/v1/friends", &ann).await.1;
    assert_eq!(
        l["friends"][0],
        json!({"name": "Bob", "state": "playing",
        "profiles": l["friends"][0]["profiles"].clone(),
        // CR-S173: seated, nothing reported yet: the game and since when, no mode.
        "playing": {"game": "fh2", "since": l["friends"][0]["playing"]["since"].clone()}})
    );
    assert!(
        l["friends"][0]["playing"]["since"]
            .as_str()
            .is_some_and(|s| s.ends_with('Z'))
    );
    assert_eq!(l["friends"][1]["state"], "offline");
    // Delete: unfriend, and 204 when nothing is there.
    for _ in 0..2 {
        let (s, _) = t.delete("/seat/v1/friends/Bob", &ann).await;
        assert_eq!(s, StatusCode::NO_CONTENT);
    }
    assert_eq!(
        t.get("/seat/v1/friends", &ann).await.1["friends"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_long_poll_holds_until_the_cursor_moves_and_one_poll_per_token() {
    let t = Arc::new(T::new());
    let ann = t.player("Ann", 1).await;
    let bob = t.player("Bob", 2).await;
    let cursor = t.get("/seat/v1/friends", &ann).await.1["cursor"]
        .as_u64()
        .unwrap();
    // Another value answers at once.
    let (s, _) = t
        .get(&format!("/seat/v1/friends?since={}", cursor + 7), &ann)
        .await;
    assert_eq!(s, StatusCode::OK);
    let poll = {
        let (t, ann) = (t.clone(), ann.clone());
        tokio::spawn(async move {
            t.get(&format!("/seat/v1/friends?since={cursor}"), &ann)
                .await
        })
    };
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    assert!(!poll.is_finished(), "held while nothing changes");
    t.post("/seat/v1/friends", &bob, json!({"name": "Ann"}))
        .await;
    let (s, v) = tokio::time::timeout(std::time::Duration::from_secs(5), poll)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(s, StatusCode::OK);
    assert!(v["cursor"].as_u64().unwrap() > cursor);
    assert_eq!(v["incoming"][0]["name"], "Bob");
    // One open poll per token: a second poll answers the first at once.
    let cursor = v["cursor"].as_u64().unwrap();
    let first = {
        let (t, ann) = (t.clone(), ann.clone());
        tokio::spawn(async move {
            t.get(&format!("/seat/v1/friends?since={cursor}"), &ann)
                .await
        })
    };
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    let second = {
        let (t, ann) = (t.clone(), ann.clone());
        tokio::spawn(async move {
            t.get(&format!("/seat/v1/friends?since={cursor}"), &ann)
                .await
        })
    };
    let (s, _) = tokio::time::timeout(std::time::Duration::from_secs(5), first)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(s, StatusCode::OK);
    assert!(!second.is_finished(), "the newer poll stays open");
    second.abort();
    // A presence starting is a change.
    let before = t.app.cursor();
    t.player("Cid", 3).await;
    assert!(t.app.cursor() > before);
}

#[tokio::test]
async fn reports_one_open_codes_and_no_kind() {
    let t = T::new();
    let ann = t.player("Ann", 1).await;
    t.player("Bob", 2).await;
    let (s, v) = t.get("/seat/v1/reports", &ann).await;
    assert_eq!((s, v), (StatusCode::OK, json!({"report": null})));
    for (body, status, want) in [
        (json!({"name": "Ann", "reason": "hate"}), 400, "REPORT_SELF"),
        (
            json!({"name": "Bob", "reason": "spam"}),
            400,
            "REPORT_INVALID",
        ),
        (
            json!({"name": "Nobody", "reason": "hate"}),
            404,
            "REPORT_UNKNOWN",
        ),
        (
            json!({"name": "Bob", "reason": "hate", "kind": "camera"}),
            422,
            "REQUEST_INVALID",
        ),
    ] {
        let (s, e) = t.post("/seat/v1/reports", &ann, body).await;
        assert_eq!((s.as_u16(), code(&e)), (status, Some(want)));
    }
    let (s, v) = t
        .post(
            "/seat/v1/reports",
            &ann,
            json!({"name": "bob", "reason": "harassment", "details": "synthetic"}),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{v}");
    let r: fi_protocol::seat::Report = serde_json::from_value(v["report"].clone()).unwrap();
    assert_eq!(
        (r.reporter.as_str(), r.reported.as_str(), r.status.as_str()),
        ("Ann", "Bob", "open")
    );
    assert!(v["report"]["closed"].is_null() && v["report"].get("kind").is_none());
    let (s, e) = t
        .post(
            "/seat/v1/reports",
            &ann,
            json!({"name": "Bob", "reason": "other"}),
        )
        .await;
    assert_eq!((s.as_u16(), code(&e)), (409, Some("REPORT_ACTIVE")));
    assert_eq!(
        t.get("/seat/v1/reports", &ann).await.1["report"]["id"],
        r.id
    );
    // 5 tries per profile per day (refused ones included) are spent now.
    let (s, e) = t
        .post(
            "/seat/v1/reports",
            &ann,
            json!({"name": "Bob", "reason": "other"}),
        )
        .await;
    assert_eq!((s.as_u16(), code(&e)), (429, Some("RATE_LIMITED")));
    let (s, _) = t.delete("/seat/v1/reports", &ann).await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    assert_eq!(
        t.get("/seat/v1/reports", &ann).await.1,
        json!({"report": null})
    );
}

#[tokio::test]
async fn self_delete_frees_the_name_ends_presences_and_is_open_to_a_banned_name() {
    let t = T::new();
    let ann = t.player("Ann", 1).await;
    let bob = t.player("Bob", 2).await;
    t.befriend(("Ann", &ann), ("Bob", &bob)).await;
    let (s, e) = anon(
        &t,
        Method::DELETE,
        "/seat/v1/profiles/Ann",
        json!({"pin": "111112"}),
    )
    .await;
    assert_eq!((s.as_u16(), code(&e)), (401, Some("PIN_WRONG")));
    let (s, e) = anon(
        &t,
        Method::DELETE,
        "/seat/v1/profiles/Ghost",
        json!({"pin": PIN}),
    )
    .await;
    assert_eq!((s.as_u16(), code(&e)), (404, Some("PROFILE_NOT_FOUND")));
    t.app.registry().ban("Ann", false, T0).unwrap();
    let (s, e) = t.sign_in("Ann", IP).await;
    assert_eq!((s.as_u16(), code(&e)), (403, Some("BANNED")));
    let (s, e) = t.get("/seat/v1/reports", &ann).await;
    assert_eq!(
        (s.as_u16(), code(&e)),
        (401, Some("PRESENCE_NOT_FOUND")),
        "a ban ends it"
    );
    let (s, _) = anon(
        &t,
        Method::DELETE,
        "/seat/v1/profiles/ann",
        json!({"pin": PIN}),
    )
    .await;
    assert_eq!(
        s,
        StatusCode::NO_CONTENT,
        "erasure stays open to a banned name"
    );
    assert!(
        t.get("/seat/v1/friends", &bob).await.1["friends"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    let (s, _) = anon(
        &t,
        Method::POST,
        "/seat/v1/profiles",
        json!({"name": "Ann"}),
    )
    .await;
    assert_eq!(s, StatusCode::CREATED, "the name is free at once");
}

#[tokio::test]
async fn a_banned_ip_hash_cannot_register_or_sign_in() {
    let t = T::new();
    t.register_only("Ann", IP).await;
    t.sign_in("Ann", IP).await;
    t.app.registry().ban("Ann", true, T0).unwrap();
    let (s, e) = anon(
        &t,
        Method::POST,
        "/seat/v1/profiles",
        json!({"name": "Other"}),
    )
    .await;
    assert_eq!((s.as_u16(), code(&e)), (403, Some("BANNED")));
    t.app.registry().unban("Ann").unwrap();
    let (s, _) = t.sign_in("Ann", IP).await;
    assert_eq!(s, StatusCode::OK);
}

async fn create_ann(t: &T) -> (StatusCode, Value) {
    t.call(
        Method::POST,
        "/seat/v1/sessions",
        None,
        IP,
        Some(json!({"name": "Ann", "pin": PIN})),
    )
    .await
}

#[tokio::test]
async fn game_sessions_heartbeat_take_over_and_end() {
    let t = T::new();
    t.register_only("Ann", IP).await;
    let (s, e) = create_ann(&t).await;
    assert_eq!((s.as_u16(), code(&e)), (403, Some("PRIVACY_REQUIRED")));
    let token = t.sign_in("Ann", IP).await.1["token"]
        .as_str()
        .unwrap()
        .to_owned();
    t.put(
        "/seat/v1/privacy",
        &token,
        json!({"accepted": true, "version": t.policy()}),
    )
    .await;
    let (s, v) = create_ann(&t).await;
    assert_eq!(s, StatusCode::CREATED, "{v}");
    let seat: fi_protocol::seat::GameSession = serde_json::from_value(v.clone()).unwrap();
    assert_eq!(
        (
            seat.state.as_str(),
            seat.queued,
            seat.next_poll_ms,
            seat.game.as_str()
        ),
        ("seated", 0, 20_000, "fh2")
    );
    assert_eq!((seat.seats_total, seat.seats_free), (16, 15));
    assert_eq!(seat.boot_id, t.app.epoch());
    assert!(!seat.xuid.is_empty() && !seat.profile_id.is_empty());
    assert!(seat.game_base.starts_with("http://") && seat.udp_endpoint.ends_with(":8140"));
    assert!(seat.server_time.ends_with('Z'));
    assert!(v.get("ticket").is_none() && v.get("position").is_none());
    let key = seat.session_key.clone().unwrap();
    assert_eq!(key.len(), 64);
    let path = format!("/seat/v1/sessions/{}", seat.session_id);
    let (s, v) = t.get(&path, &key).await;
    assert_eq!(s, StatusCode::OK);
    assert!(v.get("sessionKey").is_none());
    let (s, e) = t.get(&path, "wrong").await;
    assert_eq!((s.as_u16(), code(&e)), (404, Some("SESSION_NOT_FOUND")));
    let st = t
        .call(Method::GET, "/seat/v1/status", None, IP, None)
        .await
        .1;
    assert_eq!(st["seated"], 1);
    // The newest create with the PIN takes the name over at once (no NAME_TAKEN): a new key,
    // the old one dead, the seat kept.
    let (s, v) = create_ann(&t).await;
    assert_eq!(s, StatusCode::CREATED, "{v}");
    assert_eq!(v["state"], "seated");
    let (s, _) = t.get(&path, &key).await;
    assert_eq!(s, StatusCode::NOT_FOUND, "the old session ended");
    let st = t
        .call(Method::GET, "/seat/v1/status", None, IP, None)
        .await
        .1;
    assert_eq!(st["seated"], 1, "one seat per name");
    let path2 = format!("/seat/v1/sessions/{}", v["sessionId"].as_str().unwrap());
    let key2 = v["sessionKey"].as_str().unwrap().to_owned();
    // A new PIN (owner reset-pin) ends it at its next heartbeat.
    {
        let peppers = fi_registry::secrets::Peppers::single([7; 32]);
        let fresh = fi_registry::pin::hash(&peppers, "730914").unwrap();
        t.app.registry().set_pin("ann", &fresh).unwrap();
    }
    let (s, e) = t.get(&path2, &key2).await;
    assert_eq!((s.as_u16(), code(&e)), (404, Some("SESSION_NOT_FOUND")));
    let (s, _) = t.delete(&path2, &key2).await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    // And the presence made with the old hash ends too.
    let (s, _) = t.get("/seat/v1/friends", &token).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn a_lobby_route_takes_the_presence_bearer_and_the_game_header() {
    let t = T::new();
    let p = t.player("Rider", 1).await;
    let (s, _) = t.get("/vm/v1/seat", &p).await;
    assert_eq!(s, StatusCode::OK);
    let (s, e) = t.get("/vm/v1/seat", "0".repeat(64).as_str()).await;
    assert_eq!((s.as_u16(), code(&e)), (401, Some("PRESENCE_NOT_FOUND")));
    let (s, _, b) = raw(
        &t,
        Method::GET,
        "/vm/v1/seat",
        &[
            ("authorization", &format!("Bearer {p}")),
            ("x-fi-game", "gt7"),
        ],
        None,
    )
    .await;
    let e: Value = serde_json::from_slice(&b).unwrap();
    assert_eq!(
        (s.as_u16(), e["details"]["field"].as_str()),
        (400, Some("X-Fi-Game"))
    );
    let (s, _, b) = raw(
        &t,
        Method::GET,
        "/vm/v1/seat",
        &[
            ("authorization", &format!("Bearer {p}")),
            ("x-fi-device-key", "AAAA"),
        ],
        None,
    )
    .await;
    let e: Value = serde_json::from_slice(&b).unwrap();
    assert_eq!(
        (s.as_u16(), e["details"]["field"].as_str()),
        (400, Some("X-Fi-Device-Key"))
    );
    // The removed routes are gone.
    for path in [
        "/vm/v1/registry/profiles",
        "/vm/v1/registry/sessions",
        "/vm/v1/friends",
        "/vm/v1/launcher-policy.json",
        "/seat/v1/keys",
        "/seat/v1/admin/profiles",
    ] {
        let (s, _) = t.call(Method::GET, path, Some(&p), IP, None).await;
        assert!(
            s == StatusCode::NOT_FOUND || s == StatusCode::METHOD_NOT_ALLOWED,
            "{path}: {s}"
        );
    }
    // The last presence ending ends the hosted lobby.
    t.host(&p, LOBBY_A).await;
    t.delete("/seat/v1/presence", &p).await;
    assert_eq!(t.app.counts().1, 0);
}

#[tokio::test]
async fn reserved_and_the_rate_limited_reads() {
    let t = T::with(
        Registry::open_in_memory().unwrap(),
        fi_lobby::config::Settings {
            extra_reserved: vec!["Sponsor".into()],
            name: "Node".into(),
            ..Default::default()
        },
    );
    let v = t
        .call(Method::GET, "/seat/v1/profiles/sponsor", None, IP, None)
        .await
        .1;
    assert_eq!(v["reserved"], true);
    let mut limited = None;
    for i in 0..121 {
        let (s, h, b) = raw(&t, Method::GET, "/seat/v1/status", &[], None).await;
        if s == StatusCode::TOO_MANY_REQUESTS {
            let e: Value = serde_json::from_slice(&b).unwrap();
            assert_eq!(code(&e), Some("RATE_LIMITED"));
            assert!(h.contains_key("retry-after"));
            limited = Some(i);
            break;
        }
    }
    assert_eq!(
        limited,
        Some(119),
        "120 reads per minute including the look-up"
    );
}

/// Runs last by name: every §12 code but the storage/busy ones was seen by the tests above.
#[tokio::test]
async fn zz_every_contract_code_is_exercised() {
    // The other tests run in this binary concurrently; give them a moment.
    for _ in 0..200 {
        let seen: HashSet<String> = SEEN.lock().unwrap().iter().cloned().collect();
        let missing: Vec<_> = SeatCode::ALL
            .iter()
            .map(|c| c.code())
            .filter(|c| {
                !matches!(
                    *c,
                    "SERVICE_UNAVAILABLE" | "REGISTRY_ERROR" | "FRIEND_LIMIT"
                    // v1.5 game sessions: exercised in game_sessions.rs (another binary);
                    // GAME_MISMATCH needs a second served game (M2: fm5), QUEUE_FULL 101
                    // sessions, SHUTTING_DOWN the drain of the management stop (M4).
                    | "GAME_REQUIRED" | "GAME_INVALID" | "GAME_NOT_SERVED" | "GAME_MISMATCH"
                    | "SESSION_QUEUED" | "SESSION_LAPSED" | "QUEUE_FULL" | "SHUTTING_DOWN"
                    // v1.5 lobbies and invites: exercised in seat_lobbies.rs.
                    // PINs: exercised in in_game_private.rs.
                    | "PIN_UNKNOWN" | "PRIVATE_NOT_SERVED"
                    | "SESSION_REQUIRED" | "LOBBY_NOT_FOUND" | "LOBBY_LIMIT" | "OWN_LOBBY"
                    | "IN_LOBBY" | "BARRED" | "LOBBY_FULL" | "INVITE_ONLY" | "FRIENDS_ONLY"
                    | "REQUEST_OPEN" | "REQUEST_LIMIT" | "NOT_LEADER" | "NO_LOBBY"
                    | "NOT_FRIEND" | "FRIEND_OFFLINE" | "PENDING_LIMIT" | "INVITE_NOT_FOUND"
                    // An Identity Provider's accounts: exercised in identity.rs.
                    | "TOKEN_INVALID" | "IDENTITY_LOCAL" | "IDENTITY_REMOTE"
                    | "IDENTITY_UNAVAILABLE"
                    | "INVITE_EXPIRED" | "REQUEST_GONE" | "REQUEST_ELSEWHERE" | "NOT_ALLOWED"
                )
            })
            .filter(|c| !seen.contains(*c))
            .collect();
        if missing.is_empty() {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    let seen: HashSet<String> = SEEN.lock().unwrap().iter().cloned().collect();
    panic!("codes not exercised: {seen:?}");
}

/// CR-S154: the overlay's roster and a friend's visible lobby (SEAT_API.md §5.1, §5.3).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_lobby_roster_and_the_friends_visible_lobby() {
    let t = Arc::new(T::new());
    let host = t.player("Hosty", 1).await;
    let guest = t.player("Guesty", 2).await;
    let fan = t.player("Fanny", 3).await;
    t.befriend(("Hosty", &host), ("Guesty", &guest)).await;
    // Fanny is Guesty's friend only, and asked Hosty.
    t.befriend(("Guesty", &guest), ("Fanny", &fan)).await;
    t.post("/seat/v1/friends", &fan, json!({"name": "Hosty"}))
        .await;
    let (s, v) = t.get("/seat/v1/lobby", &guest).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(v["inLobby"], false);
    assert_eq!(v["players"], json!([]));
    assert!(v.get("lobbyId").is_none() && v["cursor"].is_u64());
    t.host(&host, LOBBY_A).await;
    // Guesty sees Hosty's hosted lobby (host is a friend): ask to join.
    let l = t.get("/seat/v1/friends", &guest).await.1;
    assert_eq!(
        l["friends"][0]["lobby"],
        json!({"lobbyId": LOBBY_A, "game": "fh2", "kind": "private", "activity": "freeroam",
            "joinable": "request"})
    );
    // Guesty asks; the roster long-poll of the host wakes when the guest is seated.
    let (_, r) = t
        .post(
            &format!("/vm/v1/lobbies/{LOBBY_A}/requests"),
            &guest,
            json!({}),
        )
        .await;
    let rid = r["requestId"].as_str().unwrap().to_owned();
    let poll = {
        let (t, host) = (t.clone(), host.clone());
        let c = t.get("/seat/v1/lobby", &host).await.1["cursor"]
            .as_u64()
            .unwrap();
        tokio::spawn(async move { t.get(&format!("/seat/v1/lobby?since={c}"), &host).await })
    };
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    assert!(!poll.is_finished());
    let (s, _) = t
        .post(
            &format!("/vm/v1/requests/{rid}"),
            &host,
            json!({"accept": true}),
        )
        .await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    let (s, v) = tokio::time::timeout(std::time::Duration::from_secs(5), poll)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(s, StatusCode::OK);
    let roster: fi_protocol::seat::LobbyRoster = serde_json::from_value(v.clone()).unwrap();
    assert!(roster.in_lobby);
    assert_eq!(roster.lobby_id.as_deref(), Some(LOBBY_A));
    assert_eq!(
        (roster.kind.as_deref(), roster.capacity),
        (Some("private"), Some(4))
    );
    assert_eq!(roster.name.as_deref(), Some("Sunday drive"));
    // v1.5: a `/vm/v1` host leads its lobby and holds no seat.
    assert_eq!(roster.leader.as_deref(), Some("Hosty"));
    assert!(roster.seat.is_none());
    let rows: Vec<_> = roster
        .players
        .iter()
        .map(|p| (p.gamertag.as_str(), p.is_you, p.friend_state.as_str()))
        .collect();
    assert_eq!(rows, [("Hosty", true, "none"), ("Guesty", false, "friend")]);
    assert!(
        roster.players.iter().all(|p| p.xuid.is_some()),
        "CR-S176: every roster player carries a xuid"
    );
    // From Fanny's side: Guesty sits in a lobby hosted by someone who is not Fanny's friend:
    // hidden (no `code` leak).
    let l = t.get("/seat/v1/friends", &fan).await.1;
    assert_eq!(l["friends"][0]["name"], "Guesty");
    assert!(l["friends"][0].get("lobby").is_none(), "{l}");
    // The guest's roster shows the relation the other way.
    let v = t.get("/seat/v1/lobby", &guest).await.1;
    assert_eq!(
        v["players"][1],
        json!({"gamertag": "Guesty", "xuid": roster.players[1].xuid, "isYou": true, "friendState": "none"})
    );
    // Hosty accepting Fanny makes the lobby visible to her; she sees requestSent→friend.
    t.post("/seat/v1/friends/Fanny/accept", &host, json!({}))
        .await;
    let l = t.get("/seat/v1/friends", &fan).await.1;
    let lobbies: Vec<_> = l["friends"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["lobby"]["joinable"].clone())
        .collect();
    assert!(lobbies.iter().all(|j| j == "request"), "{l}");
    // An Official Lobby seat is open to friends.
    let official = "7f1c1d0e-0000-4000-8000-000000000009";
    t.app
        .official_upsert(official, "vm-sao-1", "fh2", "freeroam", 8);
    let solo = t.player("Solo", 4).await;
    t.befriend(("Solo", &solo), ("Fanny", &fan)).await;
    let (s, _) = t
        .post(
            &format!("/vm/v1/official/{official}/join"),
            &solo,
            json!({}),
        )
        .await;
    assert_eq!(s, StatusCode::OK);
    let v = t.get("/seat/v1/lobby", &solo).await.1;
    assert_eq!((v["kind"].as_str(), v.get("name")), (Some("open"), None));
    assert_eq!(v["seat"]["state"], "reserved");
    let l = t.get("/seat/v1/friends", &fan).await.1;
    let solo_row = l["friends"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["name"] == "Solo")
        .unwrap()
        .clone();
    assert_eq!(
        solo_row["lobby"],
        json!({"lobbyId": official, "game": "fh2", "kind": "open", "activity": "freeroam",
            "joinable": "open"})
    );
}

/// CR-S176: roster players and friend entries carry the xuid of the request's game; a stranger's
/// never appears in a friends list.
#[tokio::test]
async fn roster_and_friends_carry_the_xuid_of_the_requested_game() {
    let t = Arc::new(T::new());
    let host = t.register("Hosty", 1, "198.51.100.1").await;
    let pal = t.register("Palty", 2, "198.51.100.2").await;
    let stranger = t.register("Strange", 3, "198.51.100.3").await;
    let (ht, pt, st) = (
        host["token"].as_str().unwrap().to_owned(),
        pal["token"].as_str().unwrap().to_owned(),
        stranger["token"].as_str().unwrap().to_owned(),
    );
    t.befriend(("Hosty", &ht), ("Palty", &pt)).await;
    let id = |v: &Value, game: &str| -> String {
        v["profiles"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["game"] == game)
            .unwrap()["xuid"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    let (pal_fh2, pal_fm5) = (id(&pal, "fh2"), id(&pal, "fm5"));
    assert_ne!(pal_fh2, pal_fm5);
    let friends = |game: Option<&'static str>| {
        let (t, ht) = (t.clone(), ht.clone());
        async move {
            let bearer = format!("Bearer {ht}");
            let mut h = vec![("authorization", bearer.as_str())];
            if let Some(g) = game {
                h.push(("x-fi-game", g));
            }
            let (s, _, b) = raw(&t, Method::GET, "/seat/v1/friends", &h, None).await;
            assert_eq!(s, StatusCode::OK);
            serde_json::from_slice::<Value>(&b).unwrap()
        }
    };
    assert_eq!(friends(Some("fh2")).await["friends"][0]["xuid"], pal_fh2);
    assert_eq!(friends(Some("fm5")).await["friends"][0]["xuid"], pal_fm5);
    assert!(friends(None).await["friends"][0].get("xuid").is_none());
    for g in [Some("fh2"), Some("fm5"), None] {
        let all = friends(g).await.to_string();
        for x in [id(&stranger, "fh2"), id(&stranger, "fm5")] {
            assert!(!all.contains(&x), "a non-friend's xuid never appears");
        }
    }
    // The roster: both seated players, fh2 header.
    t.host(&ht, LOBBY_A).await;
    let (_, r) = t
        .post(
            &format!("/vm/v1/lobbies/{LOBBY_A}/requests"),
            &pt,
            json!({}),
        )
        .await;
    let rid = r["requestId"].as_str().unwrap().to_owned();
    let (s, _) = t
        .post(
            &format!("/vm/v1/requests/{rid}"),
            &ht,
            json!({"accept": true}),
        )
        .await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    let _ = &st;
    let (_, v) = t.get("/seat/v1/lobby", &ht).await;
    let roster: fi_protocol::seat::LobbyRoster = serde_json::from_value(v).unwrap();
    let xs: Vec<_> = roster.players.iter().map(|p| p.xuid.clone()).collect();
    assert_eq!(xs, [Some(id(&host, "fh2")), Some(pal_fh2)]);
}
