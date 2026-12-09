//! What the management API (`/admin/v1`, ADMIN_API.md; served by `forzamp-server`) asks of the
//! seat service: the caller's keyed source, the live settings, the operator's kick, who is on the
//! server and the drain. The routes themselves live in `forzamp-server` (services/node).

use super::App;
use crate::hub::SeatCounts;
use crate::seat::privacy::Policy;
use axum::http::HeaderMap;
use std::collections::BTreeMap;
use std::net::IpAddr;
use std::sync::Arc;

/// What a name holds on the server (ADMIN_API.md §4.2), before its gamertag is read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Holding {
    /// The name key.
    pub key: String,
    /// `playing`, `queued` or `online`.
    pub state: &'static str,
    /// `playing` and `queued`: the session's game.
    pub game: Option<String>,
    /// `playing` with a lobby seat.
    pub lobby_id: Option<String>,
    /// When that state began (Unix ms).
    pub since_ms: i64,
}

impl App {
    /// The keyed source of a request from `peer` (SEAT_API.md §1's client address rules, then
    /// the ip_hash): what the management API's per-source limit counts. The address is dropped.
    pub fn source_hash(&self, peer: IpAddr, headers: &HeaderMap) -> String {
        let ip = crate::config::client_ip(&self.0.settings, peer.to_canonical(), headers);
        fi_registry::ip_hash(&self.0.keys.ip_key, ip)
    }

    /// `status`' seat counts after the due sweeps.
    pub fn seat_counts(&self) -> SeatCounts {
        let now = self.now();
        let mut hub = self.hub();
        hub.sweep_seats(now);
        hub.seat_counts()
    }

    /// Open lobbies by `"<game>-<kind>"`.
    pub fn lobby_counts(&self) -> BTreeMap<String, u32> {
        self.hub().lobby_counts()
    }

    /// The live `capacity` (SEAT_API.md §10.3): lowering it ends no seat; raising it seats the
    /// queue in order at its next heartbeats.
    pub fn set_capacity(&self, capacity: u32) {
        self.hub().set_capacity(capacity);
    }

    /// The live `name`: the next status carries it.
    pub fn set_name(&self, name: &str) {
        name.clone_into(&mut self.0.name.write().unwrap_or_else(|p| p.into_inner()));
    }

    /// The live privacy policy: served at once by `GET /privacy`; consent to another version no
    /// longer counts, so every player is asked again (SEAT_API.md §6.3).
    pub fn set_privacy(&self, policy: Policy) {
        *self.0.privacy.write().unwrap_or_else(|p| p.into_inner()) = Arc::new(policy);
        self.hub().bump();
    }

    /// The operator's kick (ADMIN_API.md §4.3): the name's stored game sessions end (their keys
    /// stop working), then its session and lobby seat in memory. Presences stay. Answers whether
    /// there was anything to end.
    pub fn admin_kick(&self, key: &str) -> Result<bool, fi_registry::StoreError> {
        let stored = self.registry().session_delete_name(key)?;
        let now = self.now();
        let live = self.hub().admin_kick(key, now);
        Ok(!stored.is_empty() || live)
    }

    /// Ends every presence, game session and lobby seat of `key` after an owner action that
    /// already changed the registry (ban: `banned`; reset-pin: not).
    pub fn admin_end_name(&self, key: &str, banned: bool) {
        self.end_name(key, banned);
    }

    /// Who holds what (ADMIN_API.md §4.2): one entry per name with a seated or queued game
    /// session or a live presence; unordered.
    pub fn holdings(&self) -> Vec<Holding> {
        let now = self.now();
        let mut hub = self.hub();
        hub.sweep_seats(now);
        let online = hub.online_since();
        let mut out: Vec<Holding> = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for (key, game, seated, since_ms) in hub.session_listing() {
            if !seen.insert(key.clone()) {
                continue;
            }
            let lobby_id = if seated { hub.seat_lobby(&key) } else { None };
            out.push(Holding {
                state: if seated { "playing" } else { "queued" },
                game: Some(game),
                lobby_id,
                since_ms,
                key,
            });
        }
        for (key, since_ms) in online {
            if seen.insert(key.clone()) {
                out.push(Holding {
                    key,
                    state: "online",
                    game: None,
                    lobby_id: None,
                    since_ms,
                });
            }
        }
        out
    }

    /// The drain (SERVER.md §8): every lobby ends with the ended notice.
    pub fn drain(&self) {
        let now = self.now();
        self.hub().end_all_lobbies(now);
    }
}
