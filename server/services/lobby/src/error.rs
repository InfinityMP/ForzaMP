//! Refusals. The `/vm/v1` lobby routes answer the contract's flat envelope `{code, message,
//! details?}` ([`ApiError`]); the seat routes (SEAT_API.md §1) answer `{"error": {code, message,
//! privacyVersion?}}` with a bare code ([`SeatError`]), and so does the presence refusal of a lobby
//! route (§10.2). Both carry `Retry-After` when the refusal has one and the [`Refusal`] extension
//! for the access log (the code and a field name; never a value).

use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use fi_protocol::ErrorCode;
use fi_protocol::seat::{SeatCode, SeatError as SeatErrorEnvelope, SeatErrorBody};
use fi_runtime::http::Refusal;
use serde_json::{Value, json};

/// A seat refusal (SEAT_API.md §1, §12).
#[derive(Clone, Debug)]
pub struct SeatError {
    /// The bare code (its status comes with it).
    pub code: SeatCode,
    /// The status when it differs from the code's (400 `REQUEST_INVALID` for a rule).
    pub status: Option<u16>,
    /// The English message (never a PIN, hash, token or address).
    pub message: String,
    /// `PRIVACY_REQUIRED`, `PRIVACY_VERSION`: the current version.
    pub privacy_version: Option<String>,
    /// `Retry-After` (seconds).
    pub retry_after: Option<u64>,
}

impl SeatError {
    /// A refusal with its message.
    pub fn new(code: SeatCode, message: impl Into<String>) -> Self {
        Self {
            code,
            status: None,
            message: message.into(),
            privacy_version: None,
            retry_after: None,
        }
    }

    /// 422 `REQUEST_INVALID` naming the field (shape), or 400 when `rule` (a rule).
    pub fn invalid(field: &str, rule: bool) -> Self {
        let mut e = Self::new(
            SeatCode::RequestInvalid,
            format!(
                "invalid request: {}",
                field.chars().take(64).collect::<String>()
            ),
        );
        if rule {
            e.status = Some(400);
        }
        e
    }

    /// 429 `RATE_LIMITED` with `Retry-After` (MKWMP's message).
    pub fn rate_limited(secs: u64) -> Self {
        let secs = secs.max(1);
        let mut e = Self::new(
            SeatCode::RateLimited,
            format!("too many tries; wait {} min", secs.div_ceil(60)),
        );
        e.retry_after = Some(secs);
        e
    }

    /// 503 `SERVICE_UNAVAILABLE` with `Retry-After: 5`.
    pub fn unavailable() -> Self {
        let mut e = Self::new(
            SeatCode::ServiceUnavailable,
            "the server is busy, try again in a moment",
        );
        e.retry_after = Some(5);
        e
    }

    /// 500 `REGISTRY_ERROR` (the cause is never sent).
    pub fn storage() -> Self {
        Self::new(
            SeatCode::RegistryError,
            "the server could not read its registry",
        )
    }

    /// 401 `PRESENCE_NOT_FOUND`.
    pub fn presence() -> Self {
        Self::new(SeatCode::PresenceNotFound, "sign in again")
    }

    /// With `privacyVersion`.
    pub fn version(mut self, v: &str) -> Self {
        self.privacy_version = Some(v.to_owned());
        self
    }
}

impl IntoResponse for SeatError {
    fn into_response(self) -> Response {
        let status = StatusCode::from_u16(self.status.unwrap_or(self.code.status()))
            .unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
        let body = SeatErrorEnvelope {
            error: SeatErrorBody {
                code: self.code.code().to_owned(),
                message: self.message,
                privacy_version: self.privacy_version,
            },
        };
        let mut response = (status, axum::Json(body)).into_response();
        let h = response.headers_mut();
        h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
        if let Some(secs) = self.retry_after
            && let Ok(v) = HeaderValue::from_str(&secs.to_string())
        {
            h.insert(header::RETRY_AFTER, v);
        }
        response.extensions_mut().insert(Refusal {
            code: self.code.code(),
            field: None,
        });
        response
    }
}

impl From<fi_registry::StoreError> for SeatError {
    fn from(e: fi_registry::StoreError) -> Self {
        tracing::error!(error = %e, "registry store failed");
        Self::storage()
    }
}

/// A refusal.
#[derive(Clone, Debug)]
pub struct ApiError {
    /// The code (its status comes with it).
    pub code: ErrorCode,
    /// `details`.
    pub details: Option<Value>,
    /// `Retry-After` (seconds).
    pub retry_after: Option<u64>,
    /// Answered in the seat envelope instead (the presence refusal of a lobby route).
    pub seat: Option<Box<SeatError>>,
}

impl From<SeatError> for ApiError {
    fn from(e: SeatError) -> Self {
        Self {
            code: ErrorCode::AuthTokenInvalid,
            details: None,
            retry_after: e.retry_after,
            seat: Some(Box::new(e)),
        }
    }
}

impl ApiError {
    /// A bare refusal.
    pub fn new(code: ErrorCode) -> Self {
        Self {
            code,
            details: None,
            retry_after: None,
            seat: None,
        }
    }

    /// With `details`.
    pub fn details(mut self, details: Value) -> Self {
        self.details = Some(details);
        self
    }

    /// With `Retry-After`.
    pub fn retry(mut self, secs: u64) -> Self {
        self.retry_after = Some(secs.max(1));
        self
    }

    /// 400 `REQUEST.INVALID {field}`.
    pub fn invalid(field: &str) -> Self {
        Self::new(ErrorCode::RequestInvalid).details(json!({ "field": field }))
    }

    /// 429 `REQUEST.RATE_LIMITED` with `Retry-After` and `details.retryAfterSeconds`.
    pub fn rate_limited(secs: u64) -> Self {
        let secs = secs.max(1);
        Self::new(ErrorCode::RequestRateLimited)
            .details(json!({ "retryAfterSeconds": secs }))
            .retry(secs)
    }

    /// 503 `SERVICE.UNAVAILABLE` with `Retry-After: 5`.
    pub fn unavailable() -> Self {
        Self::new(ErrorCode::ServiceUnavailable).retry(5)
    }

    /// 500 for a store failure (the cause is never sent).
    pub fn internal() -> Self {
        Self::new(ErrorCode::ServiceUnavailable).retry(5)
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        if let Some(seat) = self.seat {
            return seat.into_response();
        }
        let status =
            StatusCode::from_u16(self.code.status()).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
        let field = self
            .details
            .as_ref()
            .and_then(|d| d.get("field"))
            .and_then(Value::as_str)
            .map(|f| f.chars().take(64).collect());
        let body = self.code.body(self.code.code(), self.details);
        let mut response = (status, axum::Json(body)).into_response();
        if let Some(secs) = self.retry_after
            && let Ok(v) = HeaderValue::from_str(&secs.to_string())
        {
            response.headers_mut().insert(header::RETRY_AFTER, v);
        }
        response.extensions_mut().insert(Refusal {
            code: self.code.code(),
            field,
        });
        response
    }
}

impl From<fi_registry::StoreError> for ApiError {
    fn from(e: fi_registry::StoreError) -> Self {
        tracing::error!(error = %e, "registry store failed");
        Self::internal()
    }
}
