//! R1's `POST /vm/v1/internal/handout` (REGISTRY_API.md §7), **code only**: no deployed route serves
//! it until R1's release step (the OD-253 freeze), so [`crate::router`] does not mount it and no
//! configuration reads its keys yet.
//!
//! The notebook signs `FI-Handout: v1 <seconds> <signature>` with WORLDS_OFFICIAL.md §4.1's form
//! under the domain `"fi-handout-v1\n"`: Ed25519 over `"fi-handout-v1\n" ‖ method ‖ "\n" ‖
//! path-and-query ‖ "\n" ‖ seconds ‖ "\n" ‖ hex(SHA-256(body))`, window ±30 s; its public halves
//! are `FI_LOBBY_HANDOUT_KEYS` (standard base64 of 32 bytes, comma separated). Any refusal is 401
//! `AUTH.TOKEN_INVALID`.

use crate::error::ApiError;
use ed25519_dalek::{Signature, VerifyingKey};
use fi_protocol::ErrorCode;
use fi_protocol::registry::{HandoutAnswer, HandoutRequest};
use fi_registry::handout::{HandoutKey, OpenHandoutError};
use fi_registry::{ClaimNameError, Registry};
use serde_json::json;

/// The signature domain.
pub const DOMAIN: &str = "fi-handout-v1\n";
/// The clock window, in seconds.
pub const WINDOW_SECS: i64 = 30;

/// The notebook's public keys (`FI_LOBBY_HANDOUT_KEYS`).
#[derive(Clone, Debug)]
pub struct HandoutKeys(Vec<VerifyingKey>);

impl HandoutKeys {
    /// Parses `base64,base64`; the error names the variable only.
    pub fn parse(text: &str) -> Result<Self, &'static str> {
        let mut out = Vec::new();
        for item in text.split(',').map(str::trim).filter(|i| !i.is_empty()) {
            let bytes: [u8; 32] = fi_auth::b64::std_decode(item)
                .and_then(|b| b.try_into().ok())
                .ok_or("FI_LOBBY_HANDOUT_KEYS: standard base64 of 32-byte Ed25519 keys")?;
            out.push(
                VerifyingKey::from_bytes(&bytes)
                    .map_err(|_| "FI_LOBBY_HANDOUT_KEYS: not an Ed25519 key")?,
            );
        }
        if out.is_empty() {
            return Err("FI_LOBBY_HANDOUT_KEYS: no key");
        }
        Ok(Self(out))
    }
}

/// The signed message.
pub fn message(method: &str, path_and_query: &str, secs: &str, body: &[u8]) -> Vec<u8> {
    format!(
        "{DOMAIN}{method}\n{path_and_query}\n{secs}\n{}",
        fi_auth::hex(&fi_auth::sha256(body))
    )
    .into_bytes()
}

fn refused() -> ApiError {
    ApiError::new(ErrorCode::AuthTokenInvalid)
}

/// Checks the `FI-Handout` header value at `now_secs`.
pub fn verify(
    keys: &HandoutKeys,
    header: Option<&str>,
    method: &str,
    path_and_query: &str,
    body: &[u8],
    now_secs: i64,
) -> Result<(), ApiError> {
    let header = header.ok_or_else(refused)?;
    let parts: Vec<&str> = header.split(' ').collect();
    let [version, secs, signature] = parts.as_slice() else {
        return Err(refused());
    };
    if *version != "v1"
        || secs.is_empty()
        || secs.starts_with('0')
        || !secs.bytes().all(|b| b.is_ascii_digit())
        || signature.len() != 88
    {
        return Err(refused());
    }
    let at: i64 = secs.parse().map_err(|_| refused())?;
    if (now_secs - at).abs() > WINDOW_SECS {
        return Err(refused());
    }
    let sig: [u8; 64] = fi_auth::b64::std_decode(signature)
        .and_then(|b| b.try_into().ok())
        .ok_or_else(refused)?;
    let sig = Signature::from_bytes(&sig);
    let msg = message(method, path_and_query, secs, body);
    keys.0
        .iter()
        .any(|k| k.verify_strict(&msg, &sig).is_ok())
        .then_some(())
        .ok_or_else(refused)
}

fn claim_refusal(e: ClaimNameError) -> ApiError {
    match e {
        ClaimNameError::Unknown => ApiError::new(ErrorCode::RegistryNotSeeded),
        ClaimNameError::AlreadyNamed => {
            ApiError::new(ErrorCode::PortalConflict).details(json!({ "reason": "name_set" }))
        }
        ClaimNameError::Invalid(rule) => {
            ApiError::new(ErrorCode::RegistryNameInvalid).details(json!({ "rule": rule }))
        }
        ClaimNameError::Reserved => ApiError::new(ErrorCode::RegistryNameReserved),
        ClaimNameError::Taken => ApiError::new(ErrorCode::RegistryNameTaken),
        ClaimNameError::Store(e) => e.into(),
    }
}

/// Answers a verified request: unseals the PIN of `xuid` and stamps its first view (404
/// `REGISTRY.NOT_SEEDED` when there is none).
pub fn answer(
    registry: &mut Registry,
    key: &HandoutKey,
    body: &[u8],
    now_ms: i64,
) -> Result<HandoutAnswer, ApiError> {
    let req: HandoutRequest =
        serde_json::from_slice(body).map_err(|_| ApiError::invalid("body"))?;
    let xuid: u64 = req.xuid.parse().map_err(|_| ApiError::invalid("xuid"))?;
    if let Some(wanted) = req.gamertag.as_deref() {
        // R1's PIN card names a profile imported without a name (CR-S133).
        registry
            .set_imported_name(xuid, wanted)
            .map_err(claim_refusal)?;
    }
    match registry.open_handout(key, xuid, now_ms) {
        Ok(Some((gamertag, pin, viewed))) => Ok(HandoutAnswer {
            needs_name: gamertag.is_empty(),
            gamertag,
            pin,
            viewed_at: crate::hub::iso(viewed),
        }),
        Ok(None) => Err(ApiError::new(ErrorCode::RegistryNotSeeded)),
        Err(OpenHandoutError::Store(e)) => Err(e.into()),
        Err(OpenHandoutError::Seal(_)) => {
            tracing::error!("a sealed PIN does not open under the handout key");
            Err(ApiError::internal())
        }
    }
}

/// [`answer`] as the route's response: 200 with `Cache-Control: private, no-store` (the PIN is
/// never cached, PIN audit CR-S146), or the refusal.
pub fn respond(
    registry: &mut Registry,
    key: &HandoutKey,
    body: &[u8],
    now_ms: i64,
) -> axum::response::Response {
    use axum::response::IntoResponse;
    match answer(registry, key, body, now_ms) {
        Ok(a) => {
            let mut r = axum::Json(a).into_response();
            r.headers_mut().insert(
                axum::http::header::CACHE_CONTROL,
                axum::http::HeaderValue::from_static("private, no-store"),
            );
            r
        }
        Err(e) => e.into_response(),
    }
}
