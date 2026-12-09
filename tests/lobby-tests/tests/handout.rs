//! R1's `internal/handout` check (REGISTRY_API.md §7, OD-253 B1b, code only): the `FI-Handout`
//! signature form, its ±30 s window, the not-seeded 404 and that the route is not mounted.

mod common;

use axum::http::{Method, StatusCode};
use common::*;
use ed25519_dalek::{Signer, SigningKey};
use fi_lobby::handout::{self, HandoutKeys};
use fi_protocol::ErrorCode;
use fi_registry::Registry;
use fi_registry::handout::{HandoutKey, seal};
use serde_json::json;

const PATH: &str = "/vm/v1/internal/handout";
const NOW_S: i64 = 1_795_000_000;

fn notebook() -> SigningKey {
    SigningKey::from_bytes(&[0x61; 32])
}

fn header(secs: i64, body: &[u8], key: &SigningKey) -> String {
    let msg = handout::message("POST", PATH, &secs.to_string(), body);
    format!("v1 {secs} {}", b64(&key.sign(&msg).to_bytes()))
}

fn keys() -> HandoutKeys {
    HandoutKeys::parse(&b64(notebook().verifying_key().as_bytes())).unwrap()
}

#[test]
fn the_signature_form_window_and_refusals() {
    let body = br#"{"xuid":"2533270000000001"}"#;
    let ok = header(NOW_S, body, &notebook());
    assert!(handout::verify(&keys(), Some(&ok), "POST", PATH, body, NOW_S + 30).is_ok());
    let refused = |h: Option<&str>, method: &str, b: &[u8], now: i64| {
        handout::verify(&keys(), h, method, PATH, b, now)
            .unwrap_err()
            .code
    };
    assert_eq!(
        refused(Some(&ok), "POST", body, NOW_S + 31),
        ErrorCode::AuthTokenInvalid
    );
    assert_eq!(
        refused(Some(&ok), "PUT", body, NOW_S),
        ErrorCode::AuthTokenInvalid
    );
    assert_eq!(
        refused(Some(&ok), "POST", b"{}", NOW_S),
        ErrorCode::AuthTokenInvalid
    );
    assert_eq!(
        refused(None, "POST", body, NOW_S),
        ErrorCode::AuthTokenInvalid
    );
    let stranger = header(NOW_S, body, &SigningKey::from_bytes(&[0x62; 32]));
    assert_eq!(
        refused(Some(&stranger), "POST", body, NOW_S),
        ErrorCode::AuthTokenInvalid
    );
    for bad in [
        ok.replacen("v1", "v2", 1),
        ok.replacen(' ', "  ", 1),
        format!("{ok} x"),
        ok.replacen(&NOW_S.to_string(), &format!("0{NOW_S}"), 1),
    ] {
        assert_eq!(
            refused(Some(&bad), "POST", body, NOW_S),
            ErrorCode::AuthTokenInvalid,
            "{bad}"
        );
    }
    assert!(HandoutKeys::parse("").is_err());
    assert!(HandoutKeys::parse("AAAA").is_err());
}

#[test]
fn the_answer_unseals_and_unseeded_is_404() {
    let mut r = Registry::open_in_memory().unwrap();
    let export: fi_registry::seed::SeedExport = serde_json::from_value(json!({
        "version": 1,
        "profiles": [{"accountId": "a", "gamertag": "SyntheticOne", "createdAtMs": 1,
            "fh2Xuid": "2533270000000001"}],
        "friendships": []
    }))
    .unwrap();
    let key = HandoutKey::new([0x44; 32]);
    let mut sink = fi_registry::handout::HandoutSink::new(key.clone());
    fi_registry::seed::import(
        &mut r,
        &export,
        &fi_registry::secrets::Peppers::single([7; 32]),
        &mut sink,
        T0,
    )
    .unwrap();
    r.put_handouts(sink.rows()).unwrap();
    let a = handout::answer(&mut r, &key, br#"{"xuid":"2533270000000001"}"#, T0).unwrap();
    assert_eq!(a.gamertag, "SyntheticOne");
    assert_eq!(a.pin.len(), 6);
    assert!(!format!("{a:?}").contains(&a.pin));
    let e = handout::answer(&mut r, &key, br#"{"xuid":"2533270000000009"}"#, T0).unwrap_err();
    assert_eq!(e.code, ErrorCode::RegistryNotSeeded);
    let e = handout::answer(&mut r, &key, br#"{"xuid":"1","x":1}"#, T0).unwrap_err();
    assert_eq!(e.code, ErrorCode::RequestInvalid);
    let _ = seal(&key, 1, "000000").unwrap();
}

#[test]
fn a_reserved_import_carries_needs_name_and_the_card_names_it() {
    let mut r = Registry::open_in_memory().unwrap();
    let export: fi_registry::seed::SeedExport = serde_json::from_value(json!({
        "version": 1,
        "profiles": [
            {"accountId": "a", "gamertag": "Admin", "createdAtMs": 1, "fh2Xuid": "2533270000000021"},
            {"accountId": "b", "gamertag": "SyntheticOne", "createdAtMs": 2, "fh2Xuid": "2533270000000022"}
        ],
        "friendships": []
    }))
    .unwrap();
    let key = HandoutKey::new([0x44; 32]);
    let mut sink = fi_registry::handout::HandoutSink::new(key.clone());
    fi_registry::seed::import(
        &mut r,
        &export,
        &fi_registry::secrets::Peppers::single([7; 32]),
        &mut sink,
        T0,
    )
    .unwrap();
    r.put_handouts(sink.rows()).unwrap();
    let a = handout::answer(&mut r, &key, br#"{"xuid":"2533270000000021"}"#, T0).unwrap();
    assert!(a.needs_name && a.gamertag.is_empty());
    assert_eq!(a.pin.len(), 6);
    let named = handout::answer(&mut r, &key, br#"{"xuid":"2533270000000022"}"#, T0).unwrap();
    assert!(!named.needs_name);
    assert_eq!(named.gamertag, "SyntheticOne");
    let claim = |r: &mut Registry, who: &str, tag: &str| {
        let body = format!(r#"{{"xuid":"{who}","gamertag":"{tag}"}}"#);
        handout::answer(r, &key, body.as_bytes(), T0)
    };
    let x = "2533270000000021";
    assert_eq!(
        claim(&mut r, x, "Official").unwrap_err().code,
        ErrorCode::RegistryNameReserved
    );
    assert_eq!(
        claim(&mut r, x, "syntheticone").unwrap_err().code,
        ErrorCode::RegistryNameTaken
    );
    assert_eq!(
        claim(&mut r, x, "1x").unwrap_err().code,
        ErrorCode::RegistryNameInvalid
    );
    let ok = claim(&mut r, x, "Fresh7").unwrap();
    assert!(!ok.needs_name);
    assert_eq!(
        (ok.gamertag.as_str(), ok.pin.as_str()),
        ("Fresh7", a.pin.as_str())
    );
    assert_eq!(
        claim(&mut r, x, "Other").unwrap_err().code,
        ErrorCode::PortalConflict
    );
    assert_eq!(
        claim(&mut r, "2533270000000099", "Other").unwrap_err().code,
        ErrorCode::RegistryNotSeeded
    );
}

#[tokio::test]
async fn the_handout_route_is_not_mounted_during_the_freeze() {
    let t = T::new();
    let (s, _) = t
        .call(
            Method::POST,
            PATH,
            None,
            "198.51.100.1",
            Some(json!({"xuid": "1"})),
        )
        .await;
    assert_eq!(s, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn the_handout_answer_is_never_cached() {
    let mut r = Registry::open_in_memory().unwrap();
    let export: fi_registry::seed::SeedExport = serde_json::from_value(json!({
        "version": 1,
        "profiles": [{"accountId": "a", "gamertag": "SyntheticOne", "createdAtMs": 1,
            "fh2Xuid": "2533270000000001"}],
        "friendships": []
    }))
    .unwrap();
    let key = HandoutKey::new([0x44; 32]);
    let mut sink = fi_registry::handout::HandoutSink::new(key.clone());
    fi_registry::seed::import(
        &mut r,
        &export,
        &fi_registry::secrets::Peppers::single([7; 32]),
        &mut sink,
        T0,
    )
    .unwrap();
    r.put_handouts(sink.rows()).unwrap();
    let res = handout::respond(&mut r, &key, br#"{"xuid":"2533270000000001"}"#, T0);
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(
        res.headers()
            .get("cache-control")
            .and_then(|v| v.to_str().ok()),
        Some("private, no-store")
    );
    let res = handout::respond(&mut r, &key, br#"{"xuid":"2533270000000009"}"#, T0);
    assert_eq!(res.status(), StatusCode::NOT_FOUND);
}
