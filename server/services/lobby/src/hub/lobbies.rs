//! The v1.5 lobby and invite side (SEAT_API.md §14-§16, CR-S158, CR-S159; OD-254 Q2): every lobby
//! runs on the server's engine. **Open** lobbies are the Official Lobbies the placement (today the
//! M1 engine agent child) keeps; a **private** lobby is an empty open spare of the game's private
//! activity promoted on create (its next agent answer says `private: true`, so the agent keeps
//! another spare), with a leader. Asks to join and invites are memory only, gamertags on the wire,
//! and end with the lobby or the name's last presence. Every change moves the friends cursor,
//! which is also the invite inbox's cursor (§16.1: "moves on any change to these lists").
//!
//! Refusals are the contract's bare codes ([`SeatCode`]); the routes check the presence, the
//! header, the caller's seated game session and the buckets first.

use super::{Hub, InGameSession, LobbyState, Member, PrivateLobby, Role, SEC, Who};
use fi_protocol::seat::{self as st, SeatCode};
use std::collections::HashMap;

/// A seat held unused this long is released (§15.4).
pub(super) const SEAT_HOLD_MS: i64 = st::SEAT_HOLD_SECS as i64 * SEC;

/// A seat taken by PIN, or waiting while its game is in single player, is held this long.
const PIN_HOLD_MS: i64 = st::PIN_SEAT_HOLD_SECS as i64 * SEC;

/// An expired invite is remembered this long, so its accept answers `INVITE_EXPIRED` rather than
/// `INVITE_NOT_FOUND` (§16.3); it counts nowhere (no seat, no pending limit, no inbox).
pub(super) const EXPIRED_INVITE_KEPT_MS: i64 = 10 * 60 * SEC;

/// An ask to join a private lobby (§15.3).
#[derive(Clone, Debug)]
pub(crate) struct Ask {
    id: String,
    lobby_id: String,
    from: Who,
    created_ms: i64,
    expires_ms: i64,
}

/// An invite (§16.2) or an allowed ask (§16.4).
#[derive(Clone, Debug)]
pub(crate) struct InviteRow {
    id: String,
    from_key: String,
    from_gamertag: String,
    to_key: String,
    to_gamertag: String,
    lobby_id: String,
    kind: &'static str,
    created_ms: i64,
    expires_ms: i64,
    /// A place in the lobby is kept for it (not while its invitee still has to start the game).
    holds: bool,
    /// Seen expired by the tick (its going moved the cursor).
    expired: bool,
}

impl InviteRow {
    fn live(&self, now: i64) -> bool {
        now < self.expires_ms
    }
}

/// Asks and invites (hub memory).
#[derive(Default)]
pub(crate) struct Social {
    asks: HashMap<String, Ask>,
    invites: HashMap<String, InviteRow>,
    /// Live private lobbies by PIN, every game's.
    pins: HashMap<st::LobbyPin, String>,
    /// Ended lobbies' PINs → when they may be drawn again (Unix ms).
    retired: HashMap<st::LobbyPin, i64>,
}

/// What the game's own private create meant to a player who may hold a private seat already.
pub(super) enum Recreate {
    /// No private seat of this game: a new lobby.
    None,
    /// The session joins the lobby the player is in.
    Kept,
    /// Refused; the player stays where they are.
    Refused,
}

/// What `POST /seat/v1/lobbies/{id}/join` did.
pub enum Joined {
    /// 200: the caller's seat (`SeatAnswer`).
    Seat,
    /// 202: an ask to join (`JoinAsked`).
    Asked(st::JoinRequest),
    /// The private lobby's leader is not the one whose friendship the caller checked (it changed
    /// in between): check the new one and call again.
    Recheck(String),
}

/// What `POST /seat/v1/invites` did.
pub enum Invited {
    /// 201: a new invite.
    Created(st::Invite),
    /// 200: the same pending invite.
    Pending(st::Invite),
}

/// A game's lobbies (LOBBY_API.md §5-§7).
pub(super) struct LobbyRules {
    /// The activity its private lobbies run; `None`: it has none.
    private_activity: Option<&'static str>,
    /// Anyone may be placed in, see and join its open lobbies.
    pub(super) public: bool,
    /// A private seat waits while the game is in single player (the game's way back online leads
    /// to it) instead of ending.
    seat_waits: bool,
}

/// FM5's open lobbies are only the spares its private matches start from.
pub(super) fn rules(game: &str) -> LobbyRules {
    match game {
        "fh2" => LobbyRules {
            private_activity: Some("freeroam"),
            public: true,
            seat_waits: true,
        },
        "fm5" => LobbyRules {
            private_activity: Some("race"),
            public: false,
            seat_waits: false,
        },
        _ => LobbyRules {
            private_activity: None,
            public: true,
            seat_waits: false,
        },
    }
}

/// The private activity of a game (§14: `fh2` free roam, `fm5` race).
pub fn private_activity(game: &str) -> Option<&'static str> {
    rules(game).private_activity
}

/// A uniform 6-digit PIN, leading zeros kept; `None` when the OS random source fails.
fn draw_pin() -> Option<st::LobbyPin> {
    // Values past the last whole million are drawn again, so every PIN is equally likely.
    const SPAN: u32 = 1_000_000;
    const LIMIT: u32 = u32::MAX - u32::MAX % SPAN;
    loop {
        let n = u32::from_le_bytes(fi_auth::random_bytes::<4>().ok()?);
        if n < LIMIT {
            return Some(st::LobbyPin(format!("{:06}", n % SPAN)));
        }
    }
}

fn secs(ms: i64) -> i64 {
    ms.div_euclid(1000)
}

fn mint_id() -> Option<String> {
    let b = fi_auth::random_bytes::<16>().ok()?;
    Some(uuid::Builder::from_random_bytes(b).into_uuid().to_string())
}

impl LobbyState {
    /// `LobbyEntry` (§15.1).
    pub(super) fn entry(&self) -> st::LobbyEntry {
        let private = self.private.as_ref();
        st::LobbyEntry {
            lobby_id: self.id.clone(),
            game: self.game.clone(),
            kind: self.kind().into(),
            activity: self.activity.clone(),
            name: private.and(self.name.clone()),
            leader: private.and_then(|_| self.leader_gamertag()),
            players: self.players(),
            capacity: self.seats,
            in_progress: self.in_progress,
            who_can_join: private.map(|p| p.who_can_join.into()),
        }
    }

    fn member(&self, key: &str) -> Option<&Member> {
        self.members.iter().find(|m| m.who.key == key)
    }

    /// The member seated longest (seated before reserved, then the oldest seat), but `except`.
    fn longest_seated(&self, except: &str) -> Option<String> {
        self.members
            .iter()
            .filter(|m| m.who.key != except)
            .min_by_key(|m| (m.role != Role::Seated, m.since_ms))
            .map(|m| m.who.key.clone())
    }
}

impl Hub {
    /// The engine lobby `id` as the `/seat/v1` routes see it: not a `/vm/v1` hosted lobby, not a
    /// car meet's group lobby.
    fn server_lobby(&self, id: &str) -> Option<&LobbyState> {
        self.lobbies.get(id).filter(|l| {
            l.host.is_none()
                && !self.is_group(&l.id)
                && (l.private.is_some() || (l.owner.is_none() && rules(&l.game).public))
        })
    }

    /// `GET /seat/v1/lobbies`: `game`'s open lobbies, full ones included, by activity (the
    /// contract's order), then most players.
    pub fn open_lobbies(&self, game: &str) -> Vec<st::LobbyEntry> {
        if !rules(game).public {
            return Vec::new();
        }
        let mut out: Vec<(usize, u32, i64, st::LobbyEntry)> = self
            .lobbies
            .values()
            .filter(|l| l.public() && l.game == game && !self.is_group(&l.id))
            .map(|l| {
                let rank = st::LOBBY_ACTIVITIES
                    .iter()
                    .position(|a| *a == l.activity)
                    .unwrap_or(usize::MAX);
                (rank, l.players(), l.created_ms, l.entry())
            })
            .collect();
        out.sort_by(|a, b| {
            a.0.cmp(&b.0)
                .then(b.1.cmp(&a.1))
                .then(a.2.cmp(&b.2))
                .then(a.3.lobby_id.cmp(&b.3.lobby_id))
        });
        out.into_iter().map(|(_, _, _, e)| e).collect()
    }

    /// The caller's seat with its lobby's kind and activity (a seat answer, §15.4).
    pub fn seat_of_name(
        &self,
        key: &str,
    ) -> Option<(String, &'static str, String, super::SeatFacts)> {
        let id = self.seat_of.get(key)?;
        let l = self.lobbies.get(id)?;
        let m = l.member(key)?;
        Some((l.id.clone(), l.kind(), l.activity.clone(), l.seat_facts(m)))
    }

    /// The lobby `key` holds a seat in, its game and whether it leads it.
    pub fn lobby_of_name(&self, key: &str) -> Option<(String, String, bool)> {
        let id = self.seat_of.get(key)?;
        let l = self.lobbies.get(id)?;
        Some((l.id.clone(), l.game.clone(), l.leader_key() == Some(key)))
    }

    /// The leader of private lobby `id` (the route's friend check).
    pub fn leader_of(&self, id: &str) -> Option<String> {
        self.server_lobby(id)?
            .private
            .as_ref()
            .map(|p| p.leader.clone())
    }

    /// Reserves a seat for `who` in `id` held `hold_ms` (§15.4; the old seat ends `left`).
    fn seat_held(&mut self, id: &str, who: Who, hold_ms: i64, now: i64) -> Result<(), SeatCode> {
        self.leave_seat(&who.key, "released", "left", now);
        if let Some(h) = self.hosting.get(&who.key).cloned() {
            self.end_lobby(&h, "host_left", now);
        }
        let mut m = Member::reserved(who.clone(), now).ok_or(SeatCode::ServiceUnavailable)?;
        m.expires_ms = now + hold_ms;
        m.hold_until_ms = now + hold_ms;
        let l = self.lobbies.get_mut(id).ok_or(SeatCode::LobbyNotFound)?;
        l.members.push(m);
        self.seat_of.insert(who.key.clone(), id.to_owned());
        self.ended.remove(&who.key);
        self.bump();
        Ok(())
    }

    /// `POST /seat/v1/lobbies` (§15): promotes the empty spare on the player's own PC when that
    /// can be reached, else the server's oldest of the game's private activity (409 `LOBBY_LIMIT` when the engine has none free) into a private lobby led by
    /// `who`, and seats the leader.
    pub fn create_private(
        &mut self,
        who: Who,
        game: &str,
        name: Option<String>,
        who_can_join: &'static str,
        capacity: Option<u32>,
        now: i64,
    ) -> Result<st::LobbyEntry, SeatCode> {
        let activity = private_activity(game).ok_or(SeatCode::PrivateNotServed)?;
        let mut spares: Vec<(bool, i64, String)> = self
            .lobbies
            .values()
            .filter(|l| {
                l.host.is_none()
                    && l.private.is_none()
                    && l.game == game
                    && l.activity == activity
                    && l.members.is_empty()
                    && l.owner
                        .as_ref()
                        .is_none_or(|o| *o == who.key && self.host_reachable(l.official.as_deref()))
                    && !l.in_progress
                    && !self.is_group(&l.id)
                    && self.official_endpoint(&l.id).is_some()
            })
            .map(|l| (l.owner.is_none(), l.created_ms, l.id.clone()))
            .collect();
        spares.sort();
        // No empty spare: at the ceiling it is 409 `LOBBY_LIMIT`; below it the placement opens
        // the next spare within seconds (503 with `Retry-After: 5`).
        let Some((on_server, _, id)) = spares.into_iter().next() else {
            return Err(if self.at_lobby_limit() {
                SeatCode::LobbyLimit
            } else {
                SeatCode::ServiceUnavailable
            });
        };
        let pin = self.mint_pin(&id, now)?;
        // The creator's old seat ends first (it may pass or end another private lobby).
        self.leave(&who.key, now);
        let l = self.lobbies.get_mut(&id).ok_or(SeatCode::LobbyLimit)?;
        l.private = Some(PrivateLobby {
            leader: who.key.clone(),
            who_can_join,
            pin,
            game_session: None,
        });
        l.name = name;
        if let Some(c) = capacity {
            l.seats = l.seats.min(c);
        }
        self.seat_held(&id, who, SEAT_HOLD_MS, now)?;
        tracing::info!(lobby = %id, game, on_server, "a private lobby was created");
        self.lobbies
            .get(&id)
            .map(LobbyState::entry)
            .ok_or(SeatCode::LobbyNotFound)
    }

    /// The game's own private session create (§15.7, CR-S174): as `POST /seat/v1/lobbies` without
    /// a body (no name, `whoCanJoin: friends`, the lobby's capacity), then the lobby keeps the
    /// session it was created from. Answers the lobby's id; a refusal changes nothing.
    pub fn create_private_in_game(
        &mut self,
        who: Who,
        game: &str,
        session: InGameSession,
        now: i64,
    ) -> Result<String, SeatCode> {
        let entry = self.create_private(who, game, None, "friends", None, now)?;
        if let Some(p) = self
            .lobbies
            .get_mut(&entry.lobby_id)
            .and_then(|l| l.private.as_mut())
        {
            p.game_session = Some(session);
        }
        tracing::info!(lobby = %entry.lobby_id, game, "a private lobby was created in game");
        Ok(entry.lobby_id)
    }

    /// A PIN no live private lobby of any game has, nor one that ended lately, for lobby `id`.
    fn mint_pin(&mut self, id: &str, now: i64) -> Result<st::LobbyPin, SeatCode> {
        for _ in 0..64 {
            let pin = draw_pin().ok_or(SeatCode::ServiceUnavailable)?;
            let retired = self
                .social
                .retired
                .get(&pin)
                .is_some_and(|until| now < *until);
            if !retired && !self.social.pins.contains_key(&pin) {
                self.social.pins.insert(pin.clone(), id.to_owned());
                return Ok(pin);
            }
        }
        Err(SeatCode::ServiceUnavailable)
    }

    /// The PIN of a lobby that ended opens nothing, and is not drawn again for a while.
    pub(super) fn retire_pin(&mut self, pin: &st::LobbyPin, now: i64) {
        if self.social.pins.remove(pin).is_some() {
            let until = now + st::PIN_RETIRED_SECS as i64 * SEC;
            self.social.retired.insert(pin.clone(), until);
        }
    }

    /// `POST /seat/v1/lobby/pin` after the caller's session check: a seat in the private lobby of
    /// `pin` (`whoCanJoin` and friendship are not asked). Already in it: the seat stays.
    pub fn join_by_pin(
        &mut self,
        pin: &st::LobbyPin,
        who: Who,
        game: &str,
        now: i64,
    ) -> Result<(), SeatCode> {
        let id = self
            .social
            .pins
            .get(pin)
            .cloned()
            .ok_or(SeatCode::PinUnknown)?;
        let l = self.server_lobby(&id).ok_or(SeatCode::PinUnknown)?;
        if l.game != game {
            return Err(SeatCode::GameMismatch);
        }
        if l.member(&who.key).is_some() {
            return Ok(());
        }
        if l.barred.contains(&who.key) {
            return Err(SeatCode::Barred);
        }
        if l.full() {
            return Err(SeatCode::LobbyFull);
        }
        self.seat_held(&id, who, PIN_HOLD_MS, now)?;
        tracing::info!(lobby = %id, "a player joined a private lobby by its PIN");
        Ok(())
    }

    /// The game of `key` left the lobby for single player. Where a private seat waits for it, the
    /// seat is `reserved` again with a new grant and key (the engine let the old ones go) and
    /// keeps its place in the lobby; `false`: it does not wait, the caller ends it.
    pub(super) fn keep_seat(&mut self, key: &str, now: i64) -> bool {
        if !self.has_seat_session(key) {
            return false;
        }
        let Some(l) = self
            .seat_of
            .get(key)
            .and_then(|id| self.lobbies.get_mut(id))
            .filter(|l| l.private.is_some() && rules(&l.game).seat_waits)
        else {
            return false;
        };
        let Some(m) = l.members.iter_mut().find(|m| m.who.key == key) else {
            return false;
        };
        let Some(mut fresh) = Member::reserved(m.who.clone(), now) else {
            return false;
        };
        fresh.since_ms = m.since_ms;
        fresh.expires_ms = now + PIN_HOLD_MS;
        fresh.hold_until_ms = now + PIN_HOLD_MS;
        *m = fresh;
        tracing::info!(lobby = %l.id, "a private lobby seat waits for its player");
        self.bump();
        true
    }

    /// A private seat waiting for a game session that ended (the player closed the game) ends.
    pub(super) fn drop_gameless_holds(&mut self, now: i64) {
        let gone: Vec<String> = self
            .lobbies
            .values()
            .filter(|l| l.private.is_some() && rules(&l.game).seat_waits)
            .flat_map(|l| &l.members)
            .filter(|m| m.role == Role::Reserved && self.session_game(&m.who.key).is_none())
            .map(|m| m.who.key.clone())
            .collect();
        for k in gone {
            self.leave_seat(&k, "released", "left", now);
        }
    }

    /// The game's own private create by a player who holds a private seat of `game` already.
    pub(super) fn recreate_in_game(
        &mut self,
        key: &str,
        game: &str,
        session: &InGameSession,
        now: i64,
    ) -> Recreate {
        let Some(l) = self
            .seat_of
            .get(key)
            .and_then(|id| self.lobbies.get_mut(id))
            .filter(|l| l.game == game)
        else {
            return Recreate::None;
        };
        let Some(p) = l.private.as_mut() else {
            return Recreate::None;
        };
        if !rules(game).seat_waits {
            return Recreate::Refused;
        }
        // The lobby keeps the session it has; one without takes this one.
        if p.game_session.is_none() {
            p.game_session = Some(session.clone());
        }
        if let Some(m) = l
            .members
            .iter_mut()
            .find(|m| m.who.key == key && m.role == Role::Reserved)
        {
            m.expires_ms = m.expires_ms.max(now + SEAT_HOLD_MS);
            m.hold_until_ms = m.hold_until_ms.max(m.expires_ms);
        }
        tracing::info!(lobby = %l.id, "a private create in game leads back to the player's lobby");
        self.bump();
        Recreate::Kept
    }

    /// The in-game session of the private lobby `key` holds a seat in (§15.7), if any.
    pub fn in_game_session_of(&self, key: &str) -> Option<&InGameSession> {
        let id = self.seat_of.get(key)?;
        self.lobbies
            .get(id)?
            .private
            .as_ref()?
            .game_session
            .as_ref()
    }

    /// The creator deleted the in-game session of lobby `id`: the seats stop naming it.
    pub fn drop_in_game_session(&mut self, id: &str) {
        if let Some(p) = self.lobbies.get_mut(id).and_then(|l| l.private.as_mut())
            && p.game_session.take().is_some()
        {
            self.bump();
        }
    }

    /// `POST /seat/v1/lobbies/{id}/join` (§15.2, §15.3); `seated`: the caller holds a seated
    /// game session of `game`; `friend_of`: the leader whose friendship the route checked (read
    /// before this hub section) and whether the caller is its accepted friend. A private lobby
    /// led by someone else now answers [`Joined::Recheck`] with its leader, before anything
    /// changes.
    pub fn join_lobby(
        &mut self,
        id: &str,
        who: Who,
        game: &str,
        seated: bool,
        friend_of: (Option<&str>, bool),
        now: i64,
    ) -> Result<Joined, SeatCode> {
        let l = self.server_lobby(id).ok_or(SeatCode::LobbyNotFound)?;
        if l.game != game {
            return Err(SeatCode::GameMismatch);
        }
        if !seated {
            return Err(SeatCode::SessionRequired);
        }
        let Some(p) = l.private.clone() else {
            if l.member(&who.key).is_some() {
                return Ok(Joined::Seat);
            }
            if l.barred.contains(&who.key) {
                return Err(SeatCode::Barred);
            }
            if l.full() {
                return Err(SeatCode::LobbyFull);
            }
            self.seat_held(id, who, SEAT_HOLD_MS, now)?;
            return Ok(Joined::Seat);
        };
        if p.leader == who.key {
            return Err(SeatCode::OwnLobby);
        }
        if l.member(&who.key).is_some() {
            return Err(SeatCode::InLobby);
        }
        if friend_of.0 != Some(p.leader.as_str()) {
            return Ok(Joined::Recheck(p.leader.clone()));
        }
        let leader_friend = friend_of.1;
        // A pending invite (or an allowed ask) to the caller for this lobby takes the seat.
        if let Some(inv) = self.pending_invite(&who.key, id, now) {
            return self
                .accept_invite(&who, &inv, game, now)
                .map(|_| Joined::Seat);
        }
        let l = self.server_lobby(id).ok_or(SeatCode::LobbyNotFound)?;
        if l.barred.contains(&who.key) {
            return Err(SeatCode::Barred);
        }
        if p.who_can_join == "invited" {
            return Err(SeatCode::InviteOnly);
        }
        if !leader_friend {
            return Err(SeatCode::FriendsOnly);
        }
        if l.full() {
            return Err(SeatCode::LobbyFull);
        }
        if self
            .social
            .asks
            .values()
            .any(|a| a.from.key == who.key && now < a.expires_ms)
        {
            return Err(SeatCode::RequestOpen);
        }
        let open = self
            .social
            .asks
            .values()
            .filter(|a| a.lobby_id == id && now < a.expires_ms)
            .count();
        if open >= st::REQUESTS_OPEN_MAX {
            return Err(SeatCode::RequestLimit);
        }
        let ask = Ask {
            id: mint_id().ok_or(SeatCode::ServiceUnavailable)?,
            lobby_id: id.to_owned(),
            from: who,
            created_ms: now,
            expires_ms: now + st::REQUEST_TTL_SECS as i64 * SEC,
        };
        let view = Self::ask_view(&ask, now);
        self.social.asks.insert(ask.id.clone(), ask);
        self.bump();
        Ok(Joined::Asked(view))
    }

    fn ask_view(a: &Ask, now: i64) -> st::JoinRequest {
        st::JoinRequest {
            request_id: a.id.clone(),
            from: a.from.gamertag.clone(),
            lobby_id: a.lobby_id.clone(),
            expires_at: secs(a.expires_ms),
            generated_at: secs(now),
        }
    }

    /// The private lobby `key` leads, or 403 `NOT_LEADER` (no seat, an open lobby, a member).
    fn led_by(&self, key: &str) -> Result<String, SeatCode> {
        let id = self.seat_of.get(key).ok_or(SeatCode::NotLeader)?;
        let l = self.lobbies.get(id).ok_or(SeatCode::NotLeader)?;
        match &l.private {
            Some(p) if p.leader == key => Ok(id.clone()),
            _ => Err(SeatCode::NotLeader),
        }
    }

    /// `PATCH /seat/v1/lobby` (§15.5, the leader): name and `whoCanJoin` (new joins only).
    pub fn patch_lobby(
        &mut self,
        key: &str,
        name: Option<String>,
        who_can_join: Option<&'static str>,
    ) -> Result<st::LobbyEntry, SeatCode> {
        let id = self.led_by(key)?;
        let l = self.lobbies.get_mut(&id).ok_or(SeatCode::NotLeader)?;
        if let Some(n) = name {
            l.name = Some(n);
        }
        if let (Some(w), Some(p)) = (who_can_join, l.private.as_mut()) {
            p.who_can_join = w;
        }
        let entry = l.entry();
        self.bump();
        Ok(entry)
    }

    /// `DELETE /seat/v1/lobby/players/{gamertag}` (§15.5, the leader): the player's seat ends
    /// `kicked`, the engine gets the grant back as kicked, and the name is barred for the
    /// lobby's life.
    pub fn kick_player(
        &mut self,
        key: &str,
        target: &str,
        grant_keys: &fi_auth::keys::SigningKeys,
        now: i64,
    ) -> Result<(), SeatCode> {
        let id = self.led_by(key)?;
        if target == key {
            return Err(SeatCode::LobbyNotFound);
        }
        let l = self.lobbies.get_mut(&id).ok_or(SeatCode::NotLeader)?;
        let m = l.member(target).cloned().ok_or(SeatCode::LobbyNotFound)?;
        l.barred.insert(m.who.key.clone());
        // The engine drops the peer: its grant shows `kicked` (no FIUP key) for 60 s.
        if let Some(mut relay) = Self::sign_for(l, &m, grant_keys, now) {
            relay.udp_proof = None;
            l.kicked.push(super::Kicked {
                grant_id: m.grant_id.clone(),
                xuid: m.who.xuid.clone(),
                relay,
                until_ms: now + super::KICKED_SHOW_SECS * SEC,
            });
        }
        self.leave_seat(&m.who.key, "kicked", "kicked", now);
        tracing::info!(lobby = %id, "a private lobby's leader kicked a player");
        Ok(())
    }

    /// The ask `rid` and its asker's name key, when `key` leads its lobby (the route checks the
    /// asker's friendship with the current leader before [`Self::answer_ask`]).
    pub fn ask_of(&self, key: &str, rid: &str) -> Result<String, SeatCode> {
        match self.social.asks.get(rid) {
            Some(a) => {
                let l = self.lobbies.get(&a.lobby_id).ok_or(SeatCode::RequestGone)?;
                match &l.private {
                    Some(p) if p.leader == key => Ok(a.from.key.clone()),
                    _ => Err(SeatCode::NotLeader),
                }
            }
            None => self.led_by(key).and(Err(SeatCode::RequestGone)),
        }
    }

    /// `POST /seat/v1/lobby/requests/{id} {allow}` (§16.4): allowed, the asker gets an `allowed`
    /// invite from the leader for [`st::ALLOWED_TTL_SECS`]; declined, the ask goes and the asker
    /// gets nothing. `friend_of`: the asker whose friendship with the caller the route checked
    /// (read before this hub section) and whether it is the caller's accepted friend. Inside this
    /// section the caller must still lead the ask's lobby ([`Self::ask_of`]) and the ask must still
    /// be that asker's; otherwise nothing changes (`NOT_LEADER` / `REQUEST_GONE`).
    pub fn answer_ask(
        &mut self,
        key: &str,
        rid: &str,
        allow: bool,
        friend_of: (&str, bool),
        now: i64,
    ) -> Result<(), SeatCode> {
        if self.ask_of(key, rid)? != friend_of.0 {
            return Err(SeatCode::RequestGone);
        }
        let asker_friend = friend_of.1;
        let a = self
            .social
            .asks
            .get(rid)
            .cloned()
            .ok_or(SeatCode::RequestGone)?;
        if now >= a.expires_ms {
            self.social.asks.remove(rid);
            self.bump();
            return Err(SeatCode::RequestGone);
        }
        if !allow {
            self.social.asks.remove(rid);
            self.bump();
            return Ok(());
        }
        let l = self.lobbies.get(&a.lobby_id).ok_or(SeatCode::RequestGone)?;
        let p = l.private.as_ref().ok_or(SeatCode::RequestGone)?;
        if p.who_can_join != "friends" || !asker_friend || l.barred.contains(&a.from.key) {
            return Err(SeatCode::NotAllowed);
        }
        if self.seat_of.contains_key(&a.from.key) || self.hosting.contains_key(&a.from.key) {
            return Err(SeatCode::RequestElsewhere);
        }
        if self.taken(l, now) >= l.seats {
            return Err(SeatCode::LobbyFull);
        }
        let leader = l
            .member(key)
            .map(|m| m.who.gamertag.clone())
            .unwrap_or_default();
        let row = InviteRow {
            id: mint_id().ok_or(SeatCode::ServiceUnavailable)?,
            from_key: key.to_owned(),
            from_gamertag: leader,
            to_key: a.from.key.clone(),
            to_gamertag: a.from.gamertag.clone(),
            lobby_id: a.lobby_id.clone(),
            kind: "allowed",
            created_ms: now,
            expires_ms: now + st::ALLOWED_TTL_SECS as i64 * SEC,
            holds: true,
            expired: false,
        };
        self.social.asks.remove(rid);
        self.social.invites.insert(row.id.clone(), row);
        self.bump();
        Ok(())
    }

    /// Seats plus reserved seats plus the places pending invites into `l` keep (§16.2's capacity
    /// check).
    fn taken(&self, l: &LobbyState, now: i64) -> u32 {
        let pending = self
            .social
            .invites
            .values()
            .filter(|i| i.lobby_id == l.id && i.holds && i.live(now))
            .count();
        l.players()
            .saturating_add(u32::try_from(pending).unwrap_or(u32::MAX))
    }

    fn invite_view(&self, i: &InviteRow, now: i64) -> st::Invite {
        let (kind, activity) = self
            .lobbies
            .get(&i.lobby_id)
            .map(|l| (l.kind(), l.activity.clone()))
            .unwrap_or(("private", String::new()));
        st::Invite {
            invite_id: i.id.clone(),
            from: i.from_gamertag.clone(),
            to: i.to_gamertag.clone(),
            lobby_id: i.lobby_id.clone(),
            lobby_kind: kind.into(),
            kind: i.kind.into(),
            activity,
            expires_at: secs(i.expires_ms),
            generated_at: secs(now),
            away: false,
        }
    }

    /// An invite as its sender sees it.
    fn sent_view(&self, i: &InviteRow, now: i64) -> st::Invite {
        st::Invite {
            away: !self.online(&i.to_key),
            ..self.invite_view(i, now)
        }
    }

    /// `POST /seat/v1/invites {name}` (§16.2) after the shape and the caller's presence: `to` is
    /// the caller's friend of that name (key, gamertag), `in_game` whether they are in this game
    /// here. One who is not gets time to start it, and no place is kept meanwhile.
    pub fn send_invite(
        &mut self,
        from: &Who,
        game: &str,
        to: Option<(String, String)>,
        in_game: bool,
        now: i64,
    ) -> Result<Invited, SeatCode> {
        let id = self
            .seat_of
            .get(&from.key)
            .cloned()
            .ok_or(SeatCode::NoLobby)?;
        let l = self.lobbies.get(&id).ok_or(SeatCode::NoLobby)?;
        if l.game != game || l.host.is_some() || self.is_group(&id) {
            return Err(SeatCode::NoLobby);
        }
        if let Some(p) = &l.private
            && p.leader != from.key
        {
            return Err(SeatCode::NotLeader);
        }
        let (to_key, to_gamertag) = to.ok_or(SeatCode::NotFriend)?;
        // A session outlives its launcher by a while.
        let in_game = in_game && self.online(&to_key);
        if l.member(&to_key).is_some() {
            return Err(SeatCode::InLobby);
        }
        if l.barred.contains(&to_key) {
            return Err(SeatCode::Barred);
        }
        if let Some(i) = self.social.invites.values().find(|i| {
            i.from_key == from.key && i.to_key == to_key && i.lobby_id == id && now < i.expires_ms
        }) {
            return Ok(Invited::Pending(self.sent_view(i, now)));
        }
        if self.taken(l, now) >= l.seats {
            return Err(SeatCode::LobbyFull);
        }
        let mine = self
            .social
            .invites
            .values()
            .filter(|i| i.from_key == from.key && i.kind == "invite" && i.live(now))
            .count();
        if mine >= st::INVITES_PENDING_MAX {
            return Err(SeatCode::PendingLimit);
        }
        let row = InviteRow {
            id: mint_id().ok_or(SeatCode::ServiceUnavailable)?,
            from_key: from.key.clone(),
            from_gamertag: from.gamertag.clone(),
            to_key,
            to_gamertag,
            lobby_id: id,
            kind: "invite",
            created_ms: now,
            expires_ms: now
                + SEC
                    * if in_game {
                        st::INVITE_TTL_SECS
                    } else {
                        st::INVITE_WAITING_TTL_SECS
                    } as i64,
            holds: in_game,
            expired: false,
        };
        let view = self.sent_view(&row, now);
        self.social.invites.insert(row.id.clone(), row);
        self.bump();
        Ok(Invited::Created(view))
    }

    /// The oldest pending, unexpired invite to `key` into `lobby`.
    fn pending_invite(&self, key: &str, lobby: &str, now: i64) -> Option<InviteRow> {
        self.social
            .invites
            .values()
            .filter(|i| i.to_key == key && i.lobby_id == lobby && now < i.expires_ms)
            .min_by_key(|i| i.created_ms)
            .cloned()
    }

    fn accept_invite(
        &mut self,
        who: &Who,
        inv: &InviteRow,
        game: &str,
        now: i64,
    ) -> Result<(), SeatCode> {
        let l = self
            .server_lobby(&inv.lobby_id)
            .ok_or(SeatCode::LobbyNotFound)?;
        if l.game != game {
            return Err(SeatCode::GameMismatch);
        }
        if l.barred.contains(&who.key) {
            return Err(SeatCode::Barred);
        }
        if l.member(&who.key).is_some() {
            self.social.invites.remove(&inv.id);
            self.bump();
            return Ok(());
        }
        // The place the invite keeps counts in `taken`; it is the one used now.
        if self.taken(l, now).saturating_sub(u32::from(inv.holds)) >= l.seats {
            return Err(SeatCode::LobbyFull);
        }
        self.social.invites.remove(&inv.id);
        self.seat_held(&inv.lobby_id, who.clone(), SEAT_HOLD_MS, now)
    }

    /// `POST /seat/v1/invites/{id}/accept` (§16.3) after the caller's session check.
    pub fn accept_invite_id(
        &mut self,
        who: &Who,
        invite_id: &str,
        game: &str,
        now: i64,
    ) -> Result<(), SeatCode> {
        let inv = self
            .social
            .invites
            .get(invite_id)
            .filter(|i| i.to_key == who.key)
            .cloned()
            .ok_or(SeatCode::InviteNotFound)?;
        if now >= inv.expires_ms {
            return Err(SeatCode::InviteExpired);
        }
        self.accept_invite(who, &inv, game, now)
    }

    /// `POST /seat/v1/invites/{id}/decline` (§16.3; idempotent, an unknown id is fine): the invitee
    /// declines, or the sender takes it back.
    pub fn decline_invite(&mut self, key: &str, invite_id: &str) {
        if self
            .social
            .invites
            .get(invite_id)
            .is_some_and(|i| i.to_key == key || i.from_key == key)
        {
            self.social.invites.remove(invite_id);
            self.bump();
        }
    }

    /// `GET /seat/v1/invites` (§16.1) of `key` for `game`.
    pub fn inbox(&self, key: &str, game: &str, now: i64) -> st::InviteInbox {
        let game_of = |lobby: &str| self.lobbies.get(lobby).map(|l| l.game.as_str());
        let mut incoming: Vec<&InviteRow> = self
            .social
            .invites
            .values()
            .filter(|i| i.to_key == key && now < i.expires_ms && game_of(&i.lobby_id) == Some(game))
            .collect();
        incoming.sort_by_key(|i| (i.created_ms, i.id.clone()));
        let mut sent: Vec<&InviteRow> = self
            .social
            .invites
            .values()
            .filter(|i| i.from_key == key && now < i.expires_ms)
            .collect();
        sent.sort_by_key(|i| (i.created_ms, i.id.clone()));
        let mut requests: Vec<&Ask> = match self.led_by(key) {
            Ok(id) => self
                .social
                .asks
                .values()
                .filter(|a| a.lobby_id == id && now < a.expires_ms)
                .collect(),
            Err(_) => Vec::new(),
        };
        requests.sort_by_key(|a| (a.created_ms, a.id.clone()));
        requests.truncate(st::REQUESTS_OPEN_MAX);
        st::InviteInbox {
            cursor: self.cursor(),
            incoming: incoming
                .into_iter()
                .map(|i| self.invite_view(i, now))
                .collect(),
            sent: sent.into_iter().map(|i| self.sent_view(i, now)).collect(),
            requests: requests
                .into_iter()
                .map(|a| Self::ask_view(a, now))
                .collect(),
            generated_at: secs(now),
        }
    }

    /// A private lobby whose leader left: leadership passes to the member seated longest, or the
    /// empty lobby closes (`lobby_ended`; SEAT_API.md §14).
    pub(super) fn after_leaving(&mut self, id: &str, key: &str, now: i64) {
        let Some(l) = self.lobbies.get_mut(id) else {
            return;
        };
        let Some(p) = l.private.as_ref() else {
            return;
        };
        if l.members.is_empty() {
            self.end_lobby(id, "host_left", now);
            return;
        }
        if p.leader != key {
            return;
        }
        if let Some(next) = l.longest_seated(key)
            && let Some(p) = l.private.as_mut()
        {
            p.leader = next;
            tracing::info!(lobby = %id, "a private lobby's leadership passed");
        }
        // Asks wait in the leader's inbox: they follow the new leader.
        self.bump();
    }

    /// Asks and invites of `key` (`as_target` too: invites to it, on its last presence ending).
    pub(super) fn drop_social_of(&mut self, key: &str, as_target: bool) {
        let before = (self.social.asks.len(), self.social.invites.len());
        self.social.asks.retain(|_, a| a.from.key != key);
        if as_target {
            self.social
                .invites
                .retain(|_, i| i.to_key != key && i.from_key != key);
        } else {
            self.social.invites.retain(|_, i| i.to_key != key);
        }
        if before != (self.social.asks.len(), self.social.invites.len()) {
            self.bump();
        }
    }

    /// Asks and invites into lobby `id` (it ended).
    pub(super) fn drop_social_in(&mut self, id: &str) {
        let before = (self.social.asks.len(), self.social.invites.len());
        self.social.asks.retain(|_, a| a.lobby_id != id);
        self.social.invites.retain(|_, i| i.lobby_id != id);
        if before != (self.social.asks.len(), self.social.invites.len()) {
            self.bump();
        }
    }

    /// Expired asks go; an expired invite leaves the inboxes (the cursor moves) and is
    /// remembered [`EXPIRED_INVITE_KEPT_MS`] more for its accept's `INVITE_EXPIRED` (§16.3).
    pub(super) fn social_tick(&mut self, now: i64) {
        let before = (self.social.asks.len(), self.social.invites.len());
        self.social.asks.retain(|_, a| now < a.expires_ms);
        self.social.retired.retain(|_, until| now < *until);
        let mut expired = false;
        for i in self.social.invites.values_mut() {
            if !i.expired && !i.live(now) {
                i.expired = true;
                expired = true;
            }
        }
        self.social
            .invites
            .retain(|_, i| now < i.expires_ms.saturating_add(EXPIRED_INVITE_KEPT_MS));
        if expired || before != (self.social.asks.len(), self.social.invites.len()) {
            self.bump();
        }
    }

    /// Whether `id` is a private engine lobby (its agent answer says `private: true`).
    pub fn is_private(&self, id: &str) -> bool {
        self.lobbies.get(id).is_some_and(|l| l.private.is_some())
    }
}
