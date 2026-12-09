//! `ANY /vm/v1/freeroam/{host}/{*path}` (LOBBY_API.md §8, §7.1; presence bearer and `X-Fi-Game`,
//! SEAT_API.md §10.2): the local server's forward of
//! the game's four free-roam hosts, answered by [`crate::freeroam`] over the hub. The caller's
//! address is read here only for the same-network check (a joiner on the host's public address
//! gets the host's LAN address, MATCHMAKING_API.md §4a "The address"), then dropped; never logged.

use super::App;
use crate::error::ApiError;
use crate::freeroam::doc;
use crate::freeroam::handlers::{Answer, Request};
use axum::body::Body;
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use fi_protocol::lobby as lb;
use fi_protocol::registry as reg;
use std::net::IpAddr;

/// The client address the middleware resolved (SEAT_API.md §1: a header only from a trusted
/// proxy; SEAT review I3), never re-read from the request's headers here.
fn client_ip(request: &axum::extract::Request) -> Option<IpAddr> {
    request
        .extensions()
        .get::<super::RoutingAddress>()
        .map(|a| a.0.to_canonical())
}

impl App {
    /// Live free-roam sessions and tickets (diagnostics, tests).
    pub fn freeroam_counts(&self) -> (usize, usize) {
        let now = self.now();
        self.hub().freeroam_counts(now)
    }
}

/// The emulated service's answer as the platform sends it: JSON with its `ETag` (server-only
/// fields stripped), or 204.
pub(crate) fn respond(answer: Answer) -> Response {
    match answer {
        Answer::NoContent => StatusCode::NO_CONTENT.into_response(),
        Answer::Json {
            status,
            mut body,
            etag,
        } => {
            if body.get(doc::FI_OFFICIAL).is_some() || body.get(doc::FI_HOST_CLAIMS).is_some() {
                doc::strip_server_fields(&mut body);
            }
            let bytes = serde_json::to_vec(&body).unwrap_or_else(|_| b"{}".to_vec());
            let status = StatusCode::from_u16(status).unwrap_or(StatusCode::OK);
            let mut response = (status, bytes).into_response();
            let h = response.headers_mut();
            h.insert(
                header::CONTENT_TYPE,
                HeaderValue::from_static("application/json; charset=utf-8"),
            );
            if let Ok(v) = HeaderValue::from_str(&format!("\"{etag}\"")) {
                h.insert(header::ETAG, v);
            }
            response
        }
    }
}

/// The forward of `host`/`path` (the route's captures).
pub(super) async fn forward(
    app: App,
    host: String,
    path: String,
    request: axum::extract::Request,
) -> Result<Response, ApiError> {
    let c = app.lobby_caller(request.headers())?;
    if !lb::FREEROAM_HOSTS.contains(&host.as_str()) {
        return Err(ApiError::invalid("host"));
    }
    let ip = client_ip(&request);
    let method = request.method().as_str().to_ascii_uppercase();
    let bytes =
        super::collect(Body::new(request.into_body()), reg::FREEROAM_BODY_MAX_BYTES).await?;
    let who = c.who().ok_or_else(ApiError::internal)?;
    let sid = uuid::Uuid::parse_str(&c.me.presence.id).unwrap_or_default();
    let path = format!("/{}", path.trim_start_matches('/'));
    let req = Request {
        host: &host,
        method: &method,
        path: &path,
        body: &bytes,
    };
    let now = app.now();
    let answer = app
        .hub()
        .freeroam(&req, &who, &c.game, sid, ip, &app.0.keys.grant, now)?;
    Ok(respond(answer))
}
