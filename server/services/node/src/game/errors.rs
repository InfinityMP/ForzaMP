//! The game plane's own refusals (SERVER.md §9: after the seat checks, the game's answers): the
//! flat `{code, message, details?}` envelope of `fi_protocol::ErrorBody` with the code's status.
//! The seat checks themselves answer the seat envelope (`fi_lobby::error::SeatError`).

use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use fi_protocol::ErrorCode;
use serde_json::{Value as Json, json};

/// One refusal.
#[derive(Clone, Debug, PartialEq)]
pub struct ApiError {
    /// The stable code (its status comes with it).
    pub code: ErrorCode,
    /// English, for logs.
    pub message: String,
    /// Structured context.
    pub details: Option<Json>,
    /// `Retry-After` seconds, when the answer carries one.
    pub retry_after: Option<u64>,
}

impl ApiError {
    /// A refusal with `code`.
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            details: None,
            retry_after: None,
        }
    }

    /// With `details`.
    pub fn with_details(mut self, details: Json) -> Self {
        self.details = Some(details);
        self
    }

    /// With `Retry-After`.
    pub fn retry_after(mut self, secs: u64) -> Self {
        self.retry_after = Some(secs);
        self
    }

    /// 400 `REQUEST.INVALID {field}`.
    pub fn invalid(field: &str, message: impl Into<String>) -> Self {
        Self::new(ErrorCode::RequestInvalid, message).with_details(json!({ "field": field }))
    }

    /// 503 `SERVICE.UNAVAILABLE`: a storage failure (logged by the caller, never its value).
    pub fn unavailable() -> Self {
        Self::new(
            ErrorCode::ServiceUnavailable,
            "the server cannot answer now",
        )
    }

    /// 413 `REQUEST.TOO_LARGE`.
    pub fn too_large() -> Self {
        Self::new(ErrorCode::RequestTooLarge, "the body is too large")
    }
}

impl From<fi_store::Error> for ApiError {
    fn from(e: fi_store::Error) -> Self {
        tracing::error!(cause = e.cause(), "the game store failed");
        ApiError::unavailable()
    }
}

impl From<rusqlite::Error> for ApiError {
    fn from(e: rusqlite::Error) -> Self {
        tracing::error!(
            cause = fi_store::Error::Sqlite(e).cause(),
            "the game store failed"
        );
        ApiError::unavailable()
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let status =
            StatusCode::from_u16(self.code.status()).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
        let body = self.code.body(self.message, self.details);
        let mut r = (status, axum::Json(body)).into_response();
        if let Some(s) = self.retry_after
            && let Ok(v) = HeaderValue::from_str(&s.to_string())
        {
            r.headers_mut().insert(header::RETRY_AFTER, v);
        }
        r
    }
}
