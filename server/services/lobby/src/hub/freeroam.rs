//! The free-roam forward over the hub (LOBBY_API.md §8, §7.1): the caller's lobby as the
//! handlers' "world", the §7.1 placement of a seatless ticket (free roam, car meet, Road Trip), and the store's upkeep.

use super::lobbies::Recreate;
use super::{Hub, InGameSession, Role, SEC, Who};
use crate::error::ApiError;
use crate::freeroam::handlers::{self, Answer, Caller, Request, Route, Via, World};
use crate::freeroam::store::{self, SessionKey};
use serde_json::json;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};

/// A reservation routed by a FreeRoam ticket stays at least this long (the platform's arrival,
/// MATCHMAKING_API.md §4a step 2), within its `holdUntil`.
const ARRIVAL_SECS: i64 = 60;

struct HubWorld<'a> {
    hub: &'a mut Hub,
    who: &'a Who,
    game: &'a str,
    client_ip: Option<IpAddr>,
    grant_keys: &'a fi_auth::keys::SigningKeys,
    now: i64,
}

impl HubWorld<'_> {
    fn hosted_route(&self, id: &str) -> Option<Route> {
        let l = self.hub.lobbies.get(id)?;
        let port = l.endpoint.as_ref()?.port;
        Some(Route {
            addr: SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), port),
            lobby_id: id.to_owned(),
            via: Via::Hosting,
        })
    }

    fn seat_route(&self, id: &str, via: Via) -> Option<Route> {
        let l = self.hub.lobbies.get(id)?;
        let addr = match &l.host {
            Some(_) => {
                // The host's routing tuple as its create or heartbeat was observed.
                let (t, _) = l.host_net.as_ref()?;
                store::joiner_address(t.ip, t.public_port, t.local_port, &t.lan, self.client_ip)
            }
            None => self.hub.official_endpoint(id)?,
        };
        Some(Route {
            addr,
            lobby_id: id.to_owned(),
            via,
        })
    }

    /// The oldest open official lobby of `activity` with a free seat for the caller.
    fn open_lobby(&self, activity: &str) -> Option<String> {
        if !super::lobbies::rules(self.game).public {
            return None;
        }
        let mut open: Vec<(i64, String)> = self
            .hub
            .lobbies
            .values()
            .filter(|l| {
                l.public()
                    && l.game == self.game
                    && l.activity == activity
                    && !l.full()
                    && !l.barred.contains(&self.who.key)
                    && !self.hub.is_group(&l.id)
                    && self.hub.official_endpoint(&l.id).is_some()
            })
            .map(|l| (l.created_ms, l.id.clone()))
            .collect();
        open.sort();
        open.into_iter().next().map(|(_, id)| id)
    }

    /// The caller's seat is in an open lobby whose engine runs another activity than `activity`
    /// and would refuse the game's connection. Private and hosted lobbies run every activity; a
    /// group lobby's reserved seat still waits for its own session.
    fn misplaced(&self, activity: &str) -> bool {
        self.hub
            .seat_of
            .get(&self.who.key)
            .and_then(|id| self.hub.lobbies.get(id))
            .is_some_and(|l| {
                l.public()
                    && l.activity != activity
                    && !(self.hub.is_group(&l.id)
                        && l.members
                            .iter()
                            .any(|m| m.who.key == self.who.key && m.role == Role::Reserved))
            })
    }

    fn place(&mut self, activity: &str) -> Result<Option<Route>, ApiError> {
        let Some(id) = self.open_lobby(activity) else {
            return Ok(None);
        };
        if let Err(wait) = self.hub.buckets.lobby_request.take(&self.who.key, self.now) {
            return Err(ApiError::rate_limited(wait));
        }
        let grant = self
            .hub
            .official_join(&id, self.who.clone(), self.game, self.grant_keys, self.now)
            .map_err(|_| ApiError::unavailable())?;
        let data = json!({
            "lobbyId": id,
            "grant": serde_json::to_value(&grant).unwrap_or(serde_json::Value::Null),
        });
        self.hub
            .push(&self.who.key, "official_placed", data, self.now);
        tracing::info!(name = %self.who.key, lobby = %id, activity, "placed by in-game matchmaking");
        Ok(self.seat_route(&id, Via::Placed))
    }
}

impl World for HubWorld<'_> {
    fn seated(&self) -> bool {
        self.hub.has_seat(&self.who.key)
    }

    fn current(&mut self) -> Option<Route> {
        if let Some(id) = self.hub.hosting.get(&self.who.key).cloned() {
            return self.hosted_route(&id);
        }
        let id = self.hub.seat_of.get(&self.who.key).cloned()?;
        self.seat_route(&id, Via::Seat)
    }

    fn for_ticket(&mut self, activity: &str) -> Result<Option<Route>, ApiError> {
        if self.misplaced(activity) {
            // Still playing in its old world: the seat moves once the game takes the ticket.
            return Ok(self
                .open_lobby(activity)
                .and_then(|id| self.seat_route(&id, Via::Placed)));
        }
        if let Some(route) = self.current() {
            if route.via == Via::Seat
                && let Some(l) = self.hub.lobbies.get_mut(&route.lobby_id)
                && let Some(m) = l
                    .members
                    .iter_mut()
                    .find(|m| m.who.key == self.who.key && m.role == Role::Reserved)
            {
                let arrival = (self.now + ARRIVAL_SECS * SEC).min(m.hold_until_ms);
                m.expires_ms = m.expires_ms.max(arrival);
            }
            return Ok(Some(route));
        }
        if self.seated() {
            // Seated or hosting, but its world's address is not known yet: no world.
            return Ok(None);
        }
        self.place(activity)
    }

    fn take_ticket(&mut self, activity: &str) -> Result<bool, ApiError> {
        if !self.misplaced(activity) {
            return Ok(true);
        }
        Ok(self.place(activity)?.is_some())
    }

    fn lobby(&self) -> Option<String> {
        self.hub
            .hosting
            .get(&self.who.key)
            .or_else(|| self.hub.seat_of.get(&self.who.key))
            .cloned()
    }

    fn private_create(&mut self, session: InGameSession) -> Result<(), ApiError> {
        // SEAT_API.md §14: a lobby seat needs the caller's seated game session (the game plane's
        // callers always hold one; a `/vm/v1` forward may not).
        if !self.hub.has_seat_session(&self.who.key) {
            return Err(ApiError::unavailable());
        }
        if let Err(wait) = self.hub.buckets.lobby_act.take(&self.who.key, self.now) {
            return Err(ApiError::rate_limited(wait));
        }
        // A player who holds a private lobby's seat makes no second lobby: where a seat waits for
        // the game, the new session is the player's way back into it; elsewhere it is refused.
        match self
            .hub
            .recreate_in_game(&self.who.key, self.game, &session, self.now)
        {
            Recreate::None => {}
            Recreate::Kept => return Ok(()),
            Recreate::Refused => return Err(ApiError::unavailable()),
        }
        // No empty spare (at `max_lobbies`, or the engine's next one not open yet): the game
        // plane's 503 with `Retry-After: 5`; nothing changed (§15.7).
        self.hub
            .create_private_in_game(self.who.clone(), self.game, session, self.now)
            .map(|_| ())
            .map_err(|_| ApiError::unavailable())
    }

    fn shares(&self, key: &SessionKey) -> bool {
        self.hub
            .in_game_session_of(&self.who.key)
            .is_some_and(|g| &g.key == key)
    }

    fn left_in_game(&mut self, deleted: bool) {
        if deleted && let Some(id) = self.hub.seat_of.get(&self.who.key).cloned() {
            self.hub.drop_in_game_session(&id);
        }
        if self.hub.keep_seat(&self.who.key, self.now) {
            return;
        }
        tracing::info!(name = %self.who.key, "left a private lobby in game");
        self.hub.leave(&self.who.key, self.now);
    }
}

impl Hub {
    /// Drops the dead free-roam rows (the periodic task); how many.
    pub fn purge_freeroam(&mut self, now: i64) -> usize {
        let lobbies: std::collections::HashSet<String> = self.lobbies.keys().cloned().collect();
        self.freeroam.purge(now, &|l| lobbies.contains(l))
    }

    /// One free-roam forward (`ANY /vm/v1/freeroam/{host}/{path}`) of the session `sid` of `who`
    /// (its `game`), from `client_ip` (the same-network check only, then dropped). Answers
    /// the emulated service's own answer or a refusal.
    #[allow(clippy::too_many_arguments)]
    pub fn freeroam(
        &mut self,
        req: &Request<'_>,
        who: &Who,
        game: &str,
        sid: uuid::Uuid,
        client_ip: Option<IpAddr>,
        grant_keys: &fi_auth::keys::SigningKeys,
        now: i64,
    ) -> Result<Answer, ApiError> {
        let mut store = std::mem::take(&mut self.freeroam);
        let lobbies: std::collections::HashSet<String> = self.lobbies.keys().cloned().collect();
        store.purge(now, &|l| lobbies.contains(l));
        let caller = Caller {
            game: game.to_owned(),
            profile_id: uuid::Uuid::parse_str(&who.profile_id).unwrap_or_default(),
            xuid: who.xuid.parse().unwrap_or_default(),
            gamertag: who.gamertag.clone(),
            sid,
        };
        self.materialize_group(&mut store, req, game, now);
        let mut world = HubWorld {
            hub: self,
            who,
            game,
            client_ip: client_ip.map(|ip| ip.to_canonical()),
            grant_keys,
            now,
        };
        let answer = handlers::handle(&mut store, &mut world, req, &caller, now);
        self.freeroam = store;
        answer
    }

    /// An Official Lobby's group session (the agent's `game-sessions`, `Hub::group_session`)
    /// becomes its MPSD document the first time one of its members reaches it: every invited
    /// player an inactive member, owned by no player (the lobby), its server the engine's
    /// endpoint; each member then reads and writes it as an invite session (§3.8).
    fn materialize_group(
        &self,
        store: &mut crate::freeroam::store::Store,
        req: &Request<'_>,
        game: &str,
        now: i64,
    ) {
        if req.host != handlers::SESSIONDIRECTORY {
            return;
        }
        let parts: Vec<&str> = req.path.split('/').filter(|s| !s.is_empty()).collect();
        if parts.len() < 6 {
            return;
        }
        let Some(name) = store::key_part(parts[5]) else {
            return;
        };
        let Some(g) = self.group_session(&name) else {
            return;
        };
        let Some(key) = store::SessionKey::new(&g.game, &g.scid, &g.template, &g.name) else {
            return;
        };
        if g.game != game || store.live(&key, now).is_some() {
            return;
        }
        let members: Vec<crate::freeroam::Invited> = g
            .members
            .iter()
            .filter_map(|(x, tag)| {
                Some(crate::freeroam::Invited {
                    xuid: x.parse().ok()?,
                    gamertag: Some(tag.clone()),
                })
            })
            .collect();
        let world = self.official_endpoint(&g.lobby_id);
        let session = crate::freeroam::invite_doc(&g.game, world, &members, true, now);
        if crate::freeroam::doc::storable(&session, handlers::MAX_DOC).is_ok() {
            let owner = format!("lobby:{}", g.lobby_id);
            let _ = store.save(&key, &owner, Some(g.lobby_id.clone()), session, true, now);
        }
    }

    /// Creates lobby `lobby_id`'s car meet invite session for `members` (MATCHMAKING_API.md §3.8),
    /// owned by the name `owner` (its profile id for the lobby's game is the owner). Its server is
    /// the owner's own route. `None` when the lobby or the owner is unknown.
    pub fn freeroam_invite(
        &mut self,
        lobby_id: &str,
        owner: &Who,
        members: &[crate::freeroam::Invited],
        now: i64,
    ) -> Option<crate::freeroam::store::SessionKey> {
        let l = self.lobbies.get(lobby_id)?;
        let (game, official) = (l.game.clone(), l.host.is_none());
        let world = if l.host_key() == Some(owner.key.as_str()) {
            l.endpoint
                .as_ref()
                .map(|e| SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), e.port))
        } else if l.host.is_some() {
            // A seated starter of a hosted lobby: the host's routing hint (every member's read
            // names its own route anyway).
            l.host_net.as_ref().map(|(t, _)| {
                store::joiner_address(t.ip, t.public_port, t.local_port, &t.lan, None)
            })
        } else {
            self.official_endpoint(lobby_id)
        };
        crate::freeroam::create_invite(
            &mut self.freeroam,
            &game,
            &owner.profile_id,
            lobby_id,
            world,
            members,
            official,
            now,
        )
    }

    /// `POST /vm/v1/lobbies/{id}/game-sessions` (LOBBY_API.md §2 "Car meet sessions", CR-S130):
    /// the host's car meet invite session for `xuids` (each the host or a live seat of the lobby),
    /// owned by `xuids[0]`. Answers the session's key.
    pub fn host_game_session(
        &mut self,
        id: &str,
        key: &str,
        game: &str,
        xuids: &[String],
        now: i64,
    ) -> Result<store::SessionKey, super::LobbyRefusal> {
        use super::LobbyRefusal as R;
        let l = self.lobbies.get(id).ok_or(R::NotFound)?;
        if l.game != game || l.host.is_none() {
            return Err(R::NotFound);
        }
        if l.host_key() != Some(key) {
            return Err(R::NotHost);
        }
        let mut whos: Vec<Who> = Vec::with_capacity(xuids.len());
        for x in xuids {
            let who = match &l.host {
                Some(h) if &h.xuid == x => h.clone(),
                _ => l
                    .members
                    .iter()
                    .find(|m| &m.who.xuid == x && (m.role == Role::Seated || now < m.expires_ms))
                    .map(|m| m.who.clone())
                    .ok_or(R::Invalid("xuids"))?,
            };
            whos.push(who);
        }
        let members: Vec<crate::freeroam::Invited> = whos
            .iter()
            .map(|w| crate::freeroam::Invited {
                xuid: w.xuid.parse().unwrap_or(0),
                gamertag: Some(w.gamertag.clone()),
            })
            .collect();
        let owner = whos.first().cloned().ok_or(R::Invalid("xuids"))?;
        self.freeroam_invite(id, &owner, &members, now)
            .ok_or(R::Internal)
    }

    /// Live free-roam sessions and tickets (diagnostics, tests).
    pub fn freeroam_counts(&self, now: i64) -> (usize, usize) {
        self.freeroam.counts(now)
    }
}
