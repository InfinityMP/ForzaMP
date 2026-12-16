//! `PUT /seat/v1/sessions/{id}/host`: a player's PC offers to run its player's private lobbies; and
//! what the relay reads of the hub.

use super::seat::{Origin, body, no_store, session_of};
use super::{App, RoutingAddress};
use crate::error::SeatError;
use crate::hub::{HostAsk, private_activity};
use axum::Extension;
use axum::body::Body;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;
use fi_link::relay::{Directory, Grant, Relay};
use fi_link::wire::{Id, Key};
use fi_protocol::seat::{self as st, SeatCode};

/// The route (bearer session key, `X-Fi-Game`): registers the PC, or refreshes it.
pub(super) async fn host(
    State(app): State<App>,
    Extension(reached): Extension<super::Reached>,
    Extension(RoutingAddress(ip)): Extension<RoutingAddress>,
    headers: HeaderMap,
    Path(id): Path<String>,
    raw: Body,
) -> Result<Response, SeatError> {
    let now = app.now();
    let (s, _) = session_of(&app, &headers, &id, now)?;
    app.take_seat(|b| b.poll.take(&s.id, now))?;
    let b: st::HostOffer = body(raw).await?;
    let Some(port) = app
        .settings()
        .relay_port
        .filter(|_| private_activity(&s.game).is_some())
    else {
        return Err(SeatError::new(
            SeatCode::PrivateNotServed,
            "private lobbies of this game are not hosted by players here",
        ));
    };
    let key: [u8; 32] = fi_auth::b64::std_decode(&b.public_key)
        .and_then(|k| k.try_into().ok())
        .filter(|k| ed25519_dalek::VerifyingKey::from_bytes(k).is_ok())
        .ok_or_else(|| SeatError::invalid("publicKey", true))?;
    if b.port == 0 || b.engine_port == 0 {
        return Err(SeatError::invalid("port", true));
    }
    let mut lan: Vec<std::net::IpAddr> = b.lan.iter().map(|a| a.to_canonical()).collect();
    lan.retain(|a| crate::config::is_private_source(*a) && !a.is_loopback());
    lan.truncate(st::HOST_LAN_MAX);
    let ask = HostAsk {
        public_server: app.settings().open_to_internet(),
        key,
        engine_port: b.engine_port,
        port: b.port,
        lan,
        ip,
    };
    let pass = app
        .hub()
        .host_register(&s.id, &s.name_key, &s.game, ask, now)
        .ok_or_else(SeatError::unavailable)?;
    let relay = Origin::of(&headers, &reached).relay(app.settings(), port);
    Ok(no_store(
        StatusCode::OK,
        &st::HostPass {
            vm_id: pass.vm_id,
            host_id: fi_auth::b64::std_encode(&pass.id),
            tunnel_key: fi_auth::b64::std_encode(&pass.tunnel),
            relay,
            refresh_ms: st::HOST_REFRESH_MS,
        },
    ))
}

/// The hub as the relay reads it.
pub struct Seats(App);

impl Directory for Seats {
    fn host(&self, id: &Id) -> Option<Key> {
        self.0.hub().relay_key(id)
    }
    fn grant(&self, id: &Id) -> Option<Grant> {
        self.0.hub().relay_grant(id)
    }
}

impl App {
    /// The relay of this server's private lobbies; `None`: the OS random source failed.
    pub fn relay(&self) -> Option<Relay<Seats>> {
        let secret = fi_auth::random_bytes().ok()?;
        let hosts = self.hub().relay_hosts();
        Some(Relay::new(Seats(self.clone()), hosts, secret))
    }
}
