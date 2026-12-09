//! The game plane's side of the seat service (SERVER.md §9; SEAT_API.md §10): `forzamp-server`
//! answers the game's own requests in the same process, so the game plane asks this service who a
//! request is ([`App::game_caller`]: the `X-Fi-Session` key of a seated game session), answers the
//! free-roam hosts over the hub's memory ([`App::game_freeroam`]: no forward, LOBBY_API.md §8's
//! handlers called in process) and reads the caller's friends' presence ([`App::game_friends`]).
//! Nothing here logs a key, an address or a body.

use crate::error::{ApiError, SeatError};
use crate::freeroam::handlers::Request as FreeroamRequest;
use crate::hub::Who;
use crate::routes::App;
use axum::http::HeaderMap;
use axum::response::Response;
use fi_registry::FriendState;
use std::net::IpAddr;

/// The player of one game request: a seated game session's facts (SEAT_API.md §10).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GameCaller {
    /// The game session's id (32 lower-case hex), the namespace of the game plane's fact ids.
    pub session_id: String,
    /// The same id as a UUID (its 16 bytes).
    pub session: uuid::Uuid,
    /// The name key.
    pub key: String,
    /// The registered case.
    pub gamertag: String,
    /// The session's game (`fh2`, `fm5`).
    pub game: String,
    /// The name's XUID for that game.
    pub xuid: u64,
    /// The name's profile id for that game.
    pub profile_id: String,
}

/// One accepted friend as the game's presence reads show them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FriendPresence {
    /// The friend's XUID for the caller's game (friends without one are left out).
    pub xuid: u64,
    /// The friend's registered case.
    pub gamertag: String,
    /// Signed in (a presence or a game session).
    pub online: bool,
    /// When the friendship or the state last changed, Unix ms (the friendship's time).
    pub updated_ms: i64,
}

impl App {
    /// The caller of a game request (SERVER.md §9 "Refusals"): `X-Fi-Session` names a live game
    /// session whose game is the `X-Fi-Game` header and which is seated. The request counts as
    /// the session's activity (SEAT_API.md §10.4): a lapsed session is seated again when a seat
    /// is free.
    pub fn game_caller(&self, headers: &HeaderMap) -> Result<GameCaller, SeatError> {
        let now = self.now();
        let game = crate::routes::seat::game_header(self, headers, true)?
            .ok_or_else(crate::routes::seat::game_required)?;
        let key = headers
            .get(fi_protocol::headers::FI_SESSION)
            .and_then(|v| v.to_str().ok())
            .map(str::trim)
            .filter(|k| !k.is_empty())
            .ok_or_else(crate::routes::seat::session_unknown)?
            .to_owned();
        crate::routes::seat::caller_of_key(self, &key, &game, now)
    }

    /// One free-roam request (`gameserverds.xboxlive.com`, `gameserverms…`, `sessiondirectory…`,
    /// `momatch…`; the bare first label is accepted too) of
    /// `caller`, answered over the hub as `ANY /vm/v1/freeroam/{host}/{path}` answers it.
    /// `path` starts with `/`; `client_ip` is used only for the same-network check, then dropped.
    pub fn game_freeroam(
        &self,
        caller: &GameCaller,
        host: &str,
        method: &str,
        path: &str,
        body: &[u8],
        client_ip: Option<IpAddr>,
    ) -> Result<Response, ApiError> {
        // The game names the full host (`gameserverds.xboxlive.com`); the hub keys the four
        // hosts by their first label (LOBBY_API.md §8).
        let host = host.strip_suffix(".xboxlive.com").unwrap_or(host);
        if !fi_protocol::lobby::FREEROAM_HOSTS.contains(&host) {
            return Err(ApiError::invalid("host"));
        }
        let who = Who {
            key: caller.key.clone(),
            gamertag: caller.gamertag.clone(),
            xuid: caller.xuid.to_string(),
            profile_id: caller.profile_id.clone(),
            device_key: String::new(),
        };
        let req = FreeroamRequest {
            host,
            method,
            path,
            body,
        };
        let now = self.now();
        let answer = self.hub().freeroam(
            &req,
            &who,
            &caller.game,
            caller.session,
            client_ip,
            &self.keys().grant,
            now,
        )?;
        Ok(crate::routes::freeroam_respond(answer))
    }

    /// The caller's accepted friends with a profile for its game, and whether each is online.
    pub fn game_friends(&self, caller: &GameCaller) -> Result<Vec<FriendPresence>, ApiError> {
        let rows = self
            .registry()
            .friends(&caller.key)
            .map_err(|_| ApiError::internal())?;
        let hub = self.hub();
        Ok(rows
            .into_iter()
            .filter(|r| r.state == FriendState::Accepted && !r.other.banned)
            .filter_map(|r| {
                let g = r.other.game(&caller.game)?;
                Some(FriendPresence {
                    xuid: g.xuid,
                    gamertag: r.other.gamertag.clone(),
                    online: hub.online(&r.other.key) || hub.playing(&r.other.key),
                    updated_ms: r.since_ms,
                })
            })
            .collect())
    }
}
