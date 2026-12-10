//! Memory: presences (SEAT_API.md §4), thin seat sessions (§10.1), the friends cursor (§5.1),
//! the per-name lobby event rings, lobbies, join requests, seats and the buckets. Lost on restart,
//! by design (the boot id tells clients).
//!
//! The hub never touches the registry: callers read what they need from it first (lock order is
//! always registry, then hub; neither is held across an `.await`).

mod admin;
mod freeroam;
mod lobbies;
mod official;
mod presence;
mod roster;
mod seats;

pub use lobbies::{Invited, Joined, private_activity};
pub use official::{AgentRef, AgentSettings, GroupSession};
pub use presence::Presence;
pub use roster::{EndedView, FriendActivityView, FriendLobby, RosterView, SeatFacts};
pub use seats::{ModeReport, SeatCounts, SeatRefusal, SeatState};

use fi_protocol::lobby::{self as lb, GRANT_TTL_SECS, LobbyGrantClaims};
use fi_protocol::matchmaking::{
    AnnouncePort, ModEntry, NetworkHints, Punch, RelayGrant, RelayGrantHost, RelayGrantRelay,
    RelayUdpProof,
};
use fi_protocol::registry::{self as reg, EVENTS_RING};
use fi_registry::Profile;
use fi_registry::limits::Window;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;
use tokio::sync::Notify;

/// Wire instant of Unix ms.
pub fn iso(ms: i64) -> String {
    fi_protocol::instant::format_unix_ms(ms).unwrap_or_default()
}

const SEC: i64 = 1000;
/// A seat's reservation lives this long without being used (LOBBY_API.md §5, `holdUntil`).
pub const HOLD_SECS: i64 = 600;
/// Ended seats and resolved requests stay readable this long.
const KEEP_ENDED_SECS: i64 = 300;
/// A kicked grant shows `kicked: true` on the host's punches this long.
const KICKED_SHOW_SECS: i64 = 60;
/// Tries at an unused random invite code before giving up (B1 security review #9).
const CODE_TRIES: usize = 64;

#[derive(Default)]
struct Ring {
    last_seq: u64,
    events: VecDeque<reg::Event>,
    notify: Arc<Notify>,
}

/// A seat's role in a lobby.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    /// Granted, not yet in the engine.
    Reserved,
    /// The host's heartbeat lists it.
    Seated,
}

/// Who a member is, for the lobby's game.
#[derive(Clone, Debug)]
pub struct Who {
    /// Name key.
    pub key: String,
    /// Registered case.
    pub gamertag: String,
    /// The XUID for the lobby's game.
    pub xuid: String,
    /// The profile id for the lobby's game.
    pub profile_id: String,
    /// The member's device key.
    pub device_key: String,
}

impl Who {
    /// From a registry row, the game and the session's device key.
    pub fn of(profile: &Profile, game: &str, device_key: &str) -> Option<Self> {
        let g = profile.game(game)?;
        Some(Self {
            key: profile.key.clone(),
            gamertag: profile.gamertag.clone(),
            xuid: g.xuid.to_string(),
            profile_id: g.profile_id.clone(),
            device_key: device_key.to_owned(),
        })
    }
}

#[derive(Clone, Debug)]
struct Member {
    who: Who,
    role: Role,
    since_ms: i64,
    grant_id: String,
    expires_ms: i64,
    hold_until_ms: i64,
    /// The grant's FIUP credential (UDP_SOCKET_PROOF.md §1): the joiner's grant and the host's
    /// punch only. `Debug` of `Proof` redacts it.
    proof: Proof,
    /// The peer's routing hint (`POST /vm/v1/seat/network`), memory only.
    net: Option<PeerHint>,
    /// This seat's own transport from a renew (CR-S130); `None`: the lobby's.
    transport: Option<&'static str>,
}

impl Member {
    /// A fresh reservation for `who` (a new grant id and FIUP key); `None` when the OS random
    /// source fails (the caller answers 503, never a zero key).
    fn reserved(who: Who, now: i64) -> Option<Self> {
        Some(Self {
            who,
            role: Role::Reserved,
            since_ms: now,
            grant_id: uuid::Uuid::new_v4().to_string(),
            expires_ms: now + GRANT_TTL_SECS * SEC,
            hold_until_ms: now + HOLD_SECS * SEC,
            proof: Proof(fi_auth::random_bytes::<32>().ok()?),
            net: None,
            transport: None,
        })
    }

    fn udp_proof(&self) -> RelayUdpProof {
        RelayUdpProof {
            version: 1,
            key: fi_auth::b64::std_encode(&self.proof.0),
        }
    }
}

/// A grant's 32-byte FIUP key.
#[derive(Clone)]
struct Proof([u8; 32]);

impl std::fmt::Debug for Proof {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Proof([REDACTED])")
    }
}

/// A peer's routing hint: its revision, tuple and observation time.
#[derive(Clone, Debug)]
struct PeerHint {
    revision: u32,
    tuple: crate::network::Tuple,
    seen_ms: i64,
}

/// What a hosted lobby's network is at create (LOBBY_API.md §5).
#[derive(Clone, Debug, Default)]
pub struct Net {
    /// The chosen relay, if any.
    pub relay: Option<RelayGrantRelay>,
    /// The host asked for the relay (`transport: "relay"`) or reported `nat: "symmetric"`.
    pub relay_born: bool,
    /// The host's routing tuple from this request.
    pub host: Option<crate::network::Tuple>,
}

/// Why `POST /vm/v1/seat/network` is refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NetworkRefusal {
    /// 404 `LOBBY.NOT_FOUND` (no such live grant of the caller).
    NotFound,
    /// 409 `LOBBY.NETWORK_REVISION`.
    Revision,
}

#[derive(Clone, Debug)]
struct Kicked {
    grant_id: String,
    xuid: String,
    relay: RelayGrant,
    until_ms: i64,
}

/// A lobby (hosted or official).
#[derive(Clone, Debug)]
struct LobbyState {
    id: String,
    game: String,
    host: Option<Who>,
    official: Option<String>,
    name: Option<String>,
    seats: u32,
    created_ms: i64,
    heartbeat_ms: i64,
    code: Option<String>,
    activity: String,
    /// When `activity` was last set (the friends list's `playing.since`, CR-S173).
    activity_ms: i64,
    endpoint: Option<AnnouncePort>,
    mods: Vec<ModEntry>,
    pool: bool,
    /// The relay every grant names (hosted only; fixed at create).
    relay: Option<RelayGrantRelay>,
    /// `relay` or `direct` (LOBBY_API.md §5); `direct` without a relay.
    transport: &'static str,
    /// The host's routing tuple and when it was observed (create and heartbeats).
    host_net: Option<(crate::network::Tuple, i64)>,
    in_progress: bool,
    members: Vec<Member>,
    barred: HashSet<String>,
    kicked: Vec<Kicked>,
    /// v1.5 (SEAT_API.md §14): a private lobby on the server's engine, with its leader.
    private: Option<PrivateLobby>,
}

/// What makes an engine lobby private (SEAT_API.md v1.5 §14).
#[derive(Clone, Debug)]
struct PrivateLobby {
    /// The leader's name key (a member).
    leader: String,
    /// `friends` or `invited`.
    who_can_join: &'static str,
    /// Lets anyone who types it in; to the members only, never logged.
    pin: fi_protocol::seat::LobbyPin,
    /// CR-S174 (SEAT_API.md §15.7): the private session its creator made in game, when it was
    /// created in game and while that session was not deleted.
    game_session: Option<InGameSession>,
}

/// The game's own private session a lobby was created from (SEAT_API.md §15.7).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InGameSession {
    /// The store's key (lower case).
    pub key: crate::freeroam::store::SessionKey,
    /// The service config id as the game named it in its path (`LobbySeat.gameSession`).
    pub scid: String,
    /// The template, as named.
    pub template: String,
    /// The session name, as named.
    pub name: String,
}

impl LobbyState {
    fn players(&self) -> u32 {
        u32::try_from(self.members.len()).unwrap_or(u32::MAX) + u32::from(self.host.is_some())
    }

    fn full(&self) -> bool {
        self.players() >= self.seats
    }

    fn view(&self) -> lb::Lobby {
        lb::Lobby {
            lobby_id: self.id.clone(),
            kind: if self.host.is_some() {
                "hosted"
            } else {
                "official"
            }
            .into(),
            game: self.game.clone(),
            name: self.name.clone(),
            host_xuid: self.host.as_ref().map(|h| h.xuid.clone()),
            host_gamertag: self.host.as_ref().map(|h| h.gamertag.clone()),
            official: self.official.clone(),
            seats: self.seats,
            players: self.players(),
            pool: self.pool,
            activity: self.activity.clone(),
            created_at: iso(self.created_ms),
        }
    }

    fn host_key(&self) -> Option<&str> {
        self.host.as_ref().map(|h| h.key.as_str())
    }

    fn member_keys(&self) -> Vec<String> {
        self.host
            .iter()
            .map(|h| h.key.clone())
            .chain(self.members.iter().map(|m| m.who.key.clone()))
            .collect()
    }
}

/// A join request (LOBBY_API.md §4).
#[derive(Clone, Debug)]
struct Request {
    id: String,
    lobby_id: String,
    guest: Who,
    expires_ms: i64,
    state: &'static str,
    reason: Option<&'static str>,
    grant: Option<lb::LobbyGrant>,
    resolved_ms: Option<i64>,
}

impl Request {
    fn view(&self) -> lb::JoinRequestState {
        lb::JoinRequestState {
            request_id: self.id.clone(),
            lobby_id: self.lobby_id.clone(),
            state: self.state.into(),
            expires_at: iso(self.expires_ms),
            reason: self.reason.map(str::to_owned),
            grant: self.grant.clone(),
        }
    }
}

/// The memory buckets (SEAT_API.md §13, LOBBY_API.md §3-§5).
#[allow(missing_docs)]
pub struct Buckets {
    pub reads: Window,
    pub reg_create_ip: Window,
    pub reg_create_global: Window,
    pub presence_ip: Window,
    pub join_ip: Window,
    pub poll: Window,
    pub reg_verify_global: Window,
    pub reg_fail_ip: Window,
    pub reg_fail_global: Window,
    pub friends_get: Window,
    pub friend_add: Window,
    pub friend_add_global: Window,
    pub friend_act: Window,
    pub report_file: Window,
    pub report_file_ip: Window,
    pub report_withdraw: Window,
    pub report_get: Window,
    pub privacy: Window,
    pub code_name: Window,
    pub code_ip: Window,
    pub code_day_name: Window,
    pub code_day_ip: Window,
    pub code_global: Window,
    pub lobby_request: Window,
    pub lobby_seat: Window,
    pub lobby_host: Window,
    pub lobby_announce: Window,
    pub lobby_members: Window,
    pub lobby_list: Window,
    pub lobby_network: Window,
    pub lobby_get: Window,
    pub lobby_act: Window,
    pub invite_send: Window,
    pub invites_get: Window,
    pub pin_name: Window,
    pub pin_ip: Window,
    pub pin_global: Window,
}

impl Default for Buckets {
    fn default() -> Self {
        use fi_protocol::registry as r;
        use fi_protocol::seat as s;
        Self {
            reads: Window::new(s::READS_PER_MIN, 60),
            reg_create_ip: Window::new(s::REGISTER_PER_HOUR, 3600),
            reg_create_global: Window::new(r::GLOBAL_REGISTRATIONS_PER_HOUR, 3600),
            presence_ip: Window::new(s::PRESENCE_PER_MIN, 60),
            join_ip: Window::new(s::JOIN_PER_MIN, 60),
            poll: Window::new(s::POLL_PER_MIN, 60),
            reg_verify_global: Window::new(r::GLOBAL_VERIFIES_PER_HOUR, 3600),
            reg_fail_ip: Window::new(r::IP_FAILURES_PER_HOUR, 3600),
            reg_fail_global: Window::new(r::GLOBAL_FAILURES_PER_HOUR, 3600),
            friends_get: Window::new(s::FRIENDS_GET_PER_MIN, 60),
            friend_add: Window::new(s::FRIEND_ADD_PER_HOUR, 3600),
            friend_add_global: Window::new(r::GLOBAL_FRIEND_WRITES_PER_HOUR, 3600),
            friend_act: Window::new(s::FRIEND_ACT_PER_HOUR, 3600),
            report_file: Window::new(s::REPORT_FILE_PER_DAY, 86_400),
            report_file_ip: Window::new(s::REPORT_FILE_IP_PER_DAY, 86_400),
            report_withdraw: Window::new(s::REPORT_WITHDRAW_PER_DAY, 86_400),
            report_get: Window::new(s::REPORT_GET_PER_MIN, 60),
            privacy: Window::new(s::PRIVACY_PER_MIN, 60),
            code_name: Window::new(5, 600),
            code_ip: Window::new(5, 600),
            code_day_name: Window::new(20, 86_400),
            code_day_ip: Window::new(20, 86_400),
            code_global: Window::new(lb::CODE_GUESSES_GLOBAL_PER_HOUR, 3600),
            lobby_request: Window::new(6, 60),
            lobby_seat: Window::new(30, 60),
            lobby_host: Window::new(30, 60),
            lobby_announce: Window::new(6, 60),
            lobby_members: Window::new(30, 60),
            lobby_list: Window::new(12, 60),
            lobby_network: Window::new(12, 60),
            lobby_get: Window::new(s::LOBBY_GET_PER_MIN, 60),
            lobby_act: Window::new(s::LOBBY_ACT_PER_MIN, 60),
            invite_send: Window::new(s::INVITE_SEND_PER_MIN, 60),
            invites_get: Window::new(s::INVITES_GET_PER_MIN, 60),
            pin_name: Window::new(s::LOBBY_PIN_MISSES, s::LOBBY_PIN_WINDOW_SECS),
            pin_ip: Window::new(s::LOBBY_PIN_IP_MISSES, s::LOBBY_PIN_WINDOW_SECS),
            pin_global: Window::new(s::LOBBY_PIN_GLOBAL_MISSES, s::LOBBY_PIN_WINDOW_SECS),
        }
    }
}

/// Why a lobby operation is refused (the routes map each to its code).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LobbyRefusal {
    /// `LOBBY.NOT_FOUND`.
    NotFound,
    /// `LOBBY.NOT_HOST`.
    NotHost,
    /// `LOBBY.ALREADY_HOSTING`.
    AlreadyHosting,
    /// `LOBBY.OWN_LOBBY`.
    OwnLobby,
    /// `LOBBY.BARRED`.
    Barred,
    /// `LOBBY.NOT_FRIEND`.
    NotFriend,
    /// `LOBBY.FULL`.
    Full,
    /// `LOBBY.REQUEST_OPEN`.
    RequestOpen,
    /// `LOBBY.REQUEST_EXPIRED`.
    RequestExpired,
    /// `LOBBY.CODE_INVALID`.
    CodeInvalid,
    /// 429 with the wait.
    RateLimited(u64),
    /// 409 `LOBBY.FULL {reason: "max_worlds"}` (the agent's `maxWorlds` ceiling).
    MaxWorlds,
    /// 409 `LOBBY.WORLD_MISMATCH {field}` (an agent `PUT` changing game or activity).
    WorldMismatch(&'static str),
    /// 400 `REQUEST.INVALID {field}`.
    Invalid(&'static str),
    /// The grant could not be signed.
    Internal,
}

/// How a name's last presence ended (its hosted lobby's end reason).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EndReason {
    /// Sign-out, a lapse, self delete, an owner reset or a new PIN.
    SignOut,
    /// The owner banned the name.
    Banned,
}

/// The hub.
pub struct Hub {
    /// The VM's boot id (the lobby events' `epoch`, `status.bootId`).
    pub epoch: String,
    /// Presences, by token (hub/presence.rs).
    presences: HashMap<String, presence::Entry>,
    /// Game sessions' seats and queue (hub/seats.rs).
    seats: seats::Seats,
    /// The friends cursor: bumped by anything a friends list shows (SEAT_API.md §5.1).
    changes: u64,
    /// Wakes the friends long-polls on every bump.
    friends_notify: Arc<Notify>,
    rings: HashMap<String, Ring>,
    lobbies: HashMap<String, LobbyState>,
    hosting: HashMap<String, String>,
    seat_of: HashMap<String, String>,
    codes: HashMap<(String, String), String>,
    requests: HashMap<String, Request>,
    open_request: HashMap<String, String>,
    ended: HashMap<String, (lb::LobbySeatEnded, i64)>,
    /// Names whose `ended` entry is an operator's kick (`ended.by`, CR-S166); cleared by any
    /// other end.
    ended_by_operator: HashSet<String>,
    /// Official Lobbies' agent state (hub/official.rs).
    official: official::OfficialState,
    /// The memory buckets.
    pub buckets: Buckets,
    /// The free-roam store (LOBBY_API.md §8).
    pub(crate) freeroam: crate::freeroam::store::Store,
    /// v1.5 asks to join and invites (hub/lobbies.rs).
    social: lobbies::Social,
}

impl Hub {
    /// An empty hub for a process whose boot epoch is `epoch`.
    pub fn new(epoch: String) -> Self {
        Self {
            epoch,
            presences: HashMap::new(),
            seats: seats::Seats::default(),
            changes: 0,
            friends_notify: Arc::new(Notify::new()),
            rings: HashMap::new(),
            lobbies: HashMap::new(),
            hosting: HashMap::new(),
            seat_of: HashMap::new(),
            codes: HashMap::new(),
            requests: HashMap::new(),
            open_request: HashMap::new(),
            ended: HashMap::new(),
            ended_by_operator: HashSet::new(),
            official: official::OfficialState::default(),
            buckets: Buckets::default(),
            freeroam: Default::default(),
            social: Default::default(),
        }
    }

    /// Ends everything `key` holds on the lobby side: its hosted lobby (`host_reason`), its seat
    /// and its open join request (SEAT_API.md §10.2: the last presence ending, a self delete, a
    /// ban or a reset).
    pub fn leave_everything(&mut self, key: &str, why: EndReason, now: i64) {
        let host_reason = if why == EndReason::Banned {
            "banned"
        } else {
            "host_left"
        };
        if let Some(id) = self.hosting.get(key).cloned() {
            self.end_lobby(&id, host_reason, now);
        }
        self.leave_seat(key, "released", "left", now);
        self.drop_social_of(key, true);
        if let Some(rid) = self.open_request.remove(key)
            && let Some(r) = self.requests.get_mut(&rid)
            && r.state == "pending"
        {
            r.state = "withdrawn";
            r.resolved_ms = Some(now);
            let (lobby_id, xuid) = (r.lobby_id.clone(), r.guest.xuid.clone());
            self.withdrawn_event(&rid, &lobby_id, &xuid, now);
        }
    }

    // ---- events -------------------------------------------------------------------------------

    /// Appends an event to `key`'s ring and wakes its long-poll.
    pub fn push(&mut self, key: &str, kind: &str, data: Value, now: i64) {
        let epoch = self.epoch.clone();
        let ring = self.rings.entry(key.to_owned()).or_default();
        ring.last_seq += 1;
        ring.events.push_back(reg::Event {
            epoch,
            seq: ring.last_seq,
            kind: kind.to_owned(),
            at: iso(now),
            data,
        });
        while ring.events.len() > EVENTS_RING {
            ring.events.pop_front();
        }
        ring.notify.notify_waiters();
    }

    /// The notifier of `key`'s ring.
    pub fn notifier(&mut self, key: &str) -> Arc<Notify> {
        self.rings.entry(key.to_owned()).or_default().notify.clone()
    }

    /// The lobby event page of name `key` (LOBBY_API.md, the `/vm/v1/events` long-poll).
    pub fn page(&self, key: &str, epoch: Option<&str>, after: Option<u64>) -> reg::EventPage {
        let empty = Ring::default();
        let ring = self.rings.get(key).unwrap_or(&empty);
        let oldest = ring.events.front().map(|e| e.seq);
        let after_v = after.unwrap_or(0);
        let resync = epoch != Some(self.epoch.as_str())
            || after.is_none()
            || after_v > ring.last_seq
            || oldest.is_some_and(|o| after_v + 1 < o);
        let events: Vec<reg::Event> = ring
            .events
            .iter()
            .filter(|e| resync || e.seq > after_v)
            .cloned()
            .collect();
        let next =
            events
                .last()
                .map(|e| e.seq)
                .unwrap_or(if resync { ring.last_seq } else { after_v });
        reg::EventPage {
            epoch: self.epoch.clone(),
            events,
            next,
            resync,
        }
    }

    // ---- lobbies ------------------------------------------------------------------------------

    /// A fresh invite code: `None` when the random source fails or [`CODE_TRIES`] draws all
    /// collided (never a predictable code, never an unbounded loop).
    fn mint_code(&self, game: &str) -> Option<String> {
        for _ in 0..CODE_TRIES {
            let b = fi_auth::random_bytes::<8>().ok()?;
            let code = format!("{:08}", u64::from_le_bytes(b) % 100_000_000);
            if !self.codes.contains_key(&(game.to_owned(), code.clone())) {
                return Some(code);
            }
        }
        None
    }

    /// `POST /vm/v1/lobbies`: answers `(lobby, code)`; idempotent for the same id and host.
    pub fn create_lobby(
        &mut self,
        host: Who,
        game: &str,
        body: lb::LobbyCreate,
        net: Net,
        now: i64,
    ) -> Result<(lb::Lobby, String), LobbyRefusal> {
        if let Some(l) = self.lobbies.get_mut(&body.lobby_id) {
            return if l.host_key() == Some(host.key.as_str()) {
                if let Some(t) = net.host {
                    l.host_net = Some((t, now));
                }
                Ok((l.view(), l.code.clone().unwrap_or_default()))
            } else {
                Err(LobbyRefusal::Invalid("lobbyId"))
            };
        }
        if self.hosting.contains_key(&host.key) {
            return Err(LobbyRefusal::AlreadyHosting);
        }
        // One live seat per name: hosting leaves the old seat.
        let code = self.mint_code(game).ok_or(LobbyRefusal::Internal)?;
        self.leave_seat(&host.key, "released", "left", now);
        let state = LobbyState {
            id: body.lobby_id.clone(),
            game: game.to_owned(),
            host: Some(host.clone()),
            official: None,
            name: body.name,
            seats: body.seats,
            created_ms: now,
            heartbeat_ms: now,
            code: Some(code.clone()),
            activity: "freeroam".into(),
            activity_ms: now,
            endpoint: Some(body.endpoint),
            mods: body.mods.unwrap_or_default(),
            pool: game == "fh2",
            transport: if net.relay.is_some() && net.relay_born {
                "relay"
            } else {
                "direct"
            },
            relay: net.relay,
            host_net: net.host.map(|t| (t, now)),
            in_progress: false,
            members: Vec::new(),
            barred: HashSet::new(),
            kicked: Vec::new(),
            private: None,
        };
        let view = state.view();
        self.codes
            .insert((game.to_owned(), code.clone()), body.lobby_id.clone());
        self.hosting.insert(host.key.clone(), body.lobby_id.clone());
        self.bump();
        self.lobbies.insert(body.lobby_id, state);
        Ok((view, code))
    }

    fn hosted_by<'a>(
        &'a mut self,
        id: &str,
        key: &str,
    ) -> Result<&'a mut LobbyState, LobbyRefusal> {
        let l = self.lobbies.get_mut(id).ok_or(LobbyRefusal::NotFound)?;
        if l.host_key() != Some(key) {
            return Err(LobbyRefusal::NotHost);
        }
        Ok(l)
    }

    /// `PUT /vm/v1/lobbies/{id}` (the host's heartbeat).
    pub fn heartbeat(
        &mut self,
        id: &str,
        key: &str,
        hb: lb::LobbyHeartbeat,
        observed: Option<std::net::IpAddr>,
        grant_keys: &fi_auth::keys::SigningKeys,
        now: i64,
    ) -> Result<lb::LobbyAnnounced, LobbyRefusal> {
        let l = self.hosted_by(id, key)?;
        // The host's routing hint: this heartbeat's observation with its (new or kept) endpoint.
        let endpoint = hb.endpoint.clone().or_else(|| l.endpoint.clone());
        if let (Some(ip), Some(e)) = (observed, endpoint.as_ref()) {
            match crate::network::tuple(ip, e) {
                Ok(t) => l.host_net = Some((t, now)),
                Err(f) => return Err(LobbyRefusal::Invalid(f)),
            }
        }
        if let Some(seats) = hb.seats
            && (!(lb::SEATS_MIN..=fi_domain::GameRules::of(&l.game).max_players).contains(&seats)
                || seats < l.players())
        {
            return Err(LobbyRefusal::Invalid("seats"));
        }
        l.heartbeat_ms = now;
        if let Some(s) = hb.seats {
            l.seats = s;
        }
        if let Some(n) = hb.name {
            l.name = Some(n);
        }
        // The heartbeat always moves the friends cursor (below), so a new activity shows.
        if let Some(a) = hb.activity
            && a != l.activity
        {
            l.activity = a;
            l.activity_ms = now;
        }
        if let Some(e) = hb.endpoint {
            l.endpoint = Some(e);
        }
        let peers: HashSet<&str> = hb.peers.iter().map(String::as_str).collect();
        let mut joined = Vec::new();
        let mut left = Vec::new();
        for m in &mut l.members {
            let present = peers.contains(m.who.xuid.as_str());
            match (m.role, present) {
                (Role::Reserved, true) => {
                    m.role = Role::Seated;
                    joined.push(m.who.clone());
                }
                (Role::Seated, false) => left.push(m.who.key.clone()),
                _ => {}
            }
        }
        for who in joined {
            self.member_event(id, "member_joined", &who, None, now);
        }
        for k in left {
            self.leave_seat(&k, "released", "left", now);
        }
        self.bump();
        let l = self.lobbies.get(id).ok_or(LobbyRefusal::NotFound)?;
        Ok(lb::LobbyAnnounced {
            lobby: l.view(),
            code: l.code.clone().unwrap_or_default(),
            punches: Self::punches_of(l, grant_keys, now),
            private: false,
            host_sync: None,
        })
    }

    /// The host's punches (LOBBY_API.md §5 "Punches", CR-S126): a hosted lobby's items carry the
    /// `role: "host"` copy of each member's grant (naming the joiner's xuid) with its FIUP key and
    /// the peer's fresh hints; an official lobby's the joiner's own copy. Kicked items keep the copy
    /// they had, without a key or hints.
    fn punches_of(l: &LobbyState, grant_keys: &fi_auth::keys::SigningKeys, now: i64) -> Vec<Punch> {
        let role = if l.host.is_some() { "host" } else { "joiner" };
        let mut out: Vec<Punch> = l
            .members
            .iter()
            .filter_map(|m| {
                Some(Punch {
                    grant_id: m.grant_id.clone(),
                    xuid: m.who.xuid.clone(),
                    endpoint: None,
                    candidates: Self::peer_hints(l, m, now),
                    relay: Self::sign_role(l, m, role, grant_keys, now)?,
                    kicked: false,
                    transport: Self::transport_of(l, m).into(),
                    // CR-S134 (L5): a hosted pool lobby with a relay keeps the host's leg for
                    // every live grant, so a relayed guest launcher's pool slot reaches the engine.
                    pool_leg: l.host.is_some() && l.pool && l.relay.is_some(),
                })
            })
            .collect();
        out.extend(l.kicked.iter().filter(|k| now < k.until_ms).map(|k| Punch {
            grant_id: k.grant_id.clone(),
            xuid: k.xuid.clone(),
            endpoint: None,
            candidates: None,
            relay: k.relay.clone(),
            kicked: true,
            transport: l.transport.into(),
            pool_leg: false,
        }));
        out
    }

    /// The peer `m`'s fresh hints for the host (UDP_SOCKET_PROOF.md §6), `None` when absent or
    /// expired.
    fn peer_hints(l: &LobbyState, m: &Member, now: i64) -> Option<NetworkHints> {
        let hint = m.net.as_ref()?;
        let (host, _) = l.host_net.as_ref()?;
        let expires = Self::hint_expiry(m, hint.seen_ms);
        (expires > now).then(|| NetworkHints {
            revision: hint.revision,
            candidates: crate::network::candidates(&hint.tuple, host.ip),
            generated_at: iso(now),
            expires_at: iso(expires),
        })
    }

    fn hint_expiry(m: &Member, seen_ms: i64) -> i64 {
        let mut e = seen_ms + lb::NETWORK_HINT_TTL_SECS * SEC;
        if m.role == Role::Reserved {
            e = e.min(m.expires_ms);
        }
        e
    }

    /// `GET /vm/v1/punches` (the host's).
    pub fn punches(
        &self,
        key: &str,
        grant_keys: &fi_auth::keys::SigningKeys,
        now: i64,
    ) -> Result<Vec<Punch>, LobbyRefusal> {
        let id = self.hosting.get(key).ok_or(LobbyRefusal::NotFound)?;
        let l = self.lobbies.get(id).ok_or(LobbyRefusal::NotFound)?;
        Ok(Self::punches_of(l, grant_keys, now))
    }

    /// The joiner's own copy of `m`'s grant, with its FIUP key.
    fn sign_for(
        l: &LobbyState,
        m: &Member,
        grant_keys: &fi_auth::keys::SigningKeys,
        now: i64,
    ) -> Option<RelayGrant> {
        Self::sign_role(l, m, "joiner", grant_keys, now)
    }

    /// `m`'s grant signed with `role` for the next 60 s, naming the lobby's relay, with `m`'s
    /// FIUP key in the HTTPS envelope.
    fn sign_role(
        l: &LobbyState,
        m: &Member,
        role: &str,
        grant_keys: &fi_auth::keys::SigningKeys,
        now: i64,
    ) -> Option<RelayGrant> {
        let iat = now / SEC;
        let host = match (&l.host, &l.official) {
            (Some(h), _) => RelayGrantHost::Xuid(h.xuid.clone()),
            (None, Some(vm)) => RelayGrantHost::Official(vm.clone()),
            (None, None) => return None,
        };
        crate::grant::sign(
            grant_keys,
            LobbyGrantClaims {
                v: lb::GRANT_CLAIMS_VERSION,
                kid: String::new(),
                grant: m.grant_id.clone(),
                world: l.id.clone(),
                sub: m.who.profile_id.clone(),
                xuid: m.who.xuid.clone(),
                host,
                role: role.into(),
                pool: l.pool,
                iat,
                exp: iat + GRANT_TTL_SECS,
                relay: l.relay.clone(),
                sync: None,
            },
        )
        .ok()
        .map(|mut g| {
            g.udp_proof = Some(m.udp_proof());
            g
        })
    }

    fn grant_of(
        l: &LobbyState,
        m: &Member,
        grant_keys: &fi_auth::keys::SigningKeys,
        now: i64,
    ) -> Option<lb::LobbyGrant> {
        Some(lb::LobbyGrant {
            id: m.grant_id.clone(),
            lobby_id: l.id.clone(),
            expires_at: iso(m.expires_ms.min(now + GRANT_TTL_SECS * SEC)),
            hold_until: iso(m.hold_until_ms),
            relay: Self::sign_for(l, m, grant_keys, now)?,
            transport: Self::transport_of(l, m).into(),
            pool: l.pool,
            host_xuid: crate::grant::host_field(
                l.host.as_ref().map(|h| h.xuid.as_str()),
                l.official.as_deref(),
            ),
        })
    }

    /// `DELETE /vm/v1/lobbies/{id}` (idempotent; another host's lobby is `NOT_HOST`).
    pub fn delete_lobby(&mut self, id: &str, key: &str, now: i64) -> Result<(), LobbyRefusal> {
        match self.hosted_by(id, key) {
            Ok(_) => {
                self.end_lobby(id, "host_left", now);
                Ok(())
            }
            Err(LobbyRefusal::NotFound) => Ok(()),
            Err(e) => Err(e),
        }
    }

    /// `POST /vm/v1/lobbies/{id}/code`: the old code dies at once.
    pub fn replace_code(&mut self, id: &str, key: &str) -> Result<String, LobbyRefusal> {
        let game = self.hosted_by(id, key)?.game.clone();
        let code = self.mint_code(&game).ok_or(LobbyRefusal::Internal)?;
        let l = self.lobbies.get_mut(id).ok_or(LobbyRefusal::NotFound)?;
        if let Some(old) = l.code.replace(code.clone()) {
            self.codes.remove(&(game.clone(), old));
        }
        self.codes.insert((game, code.clone()), id.to_owned());
        Ok(code)
    }

    /// Whether `caller` (of `game`) may read lobby `id`: its host, a member, or the host's friend
    /// while it shows in their list (`is_friend` of the host).
    pub fn lobby_view(
        &self,
        id: &str,
        caller: &str,
        game: &str,
        is_friend: bool,
    ) -> Result<lb::Lobby, LobbyRefusal> {
        let l = self.lobbies.get(id).ok_or(LobbyRefusal::NotFound)?;
        if l.game != game {
            return Err(LobbyRefusal::NotFound);
        }
        let member = l.member_keys().iter().any(|k| k == caller);
        let shows = l.host.is_some() && is_friend && !l.full() && !l.barred.contains(caller);
        if member || shows {
            Ok(l.view())
        } else {
            Err(LobbyRefusal::NotFound)
        }
    }

    /// The host key of a hosted lobby of `game` (the friend check of a request by id).
    pub fn host_of(&self, id: &str, game: &str) -> Option<String> {
        self.lobbies
            .get(id)
            .filter(|l| l.game == game)
            .and_then(|l| l.host_key().map(str::to_owned))
    }

    /// The lobby an invite code opens, for `game`.
    pub fn lobby_by_code(&self, game: &str, code: &str) -> Option<String> {
        self.codes.get(&(game.to_owned(), code.to_owned())).cloned()
    }

    /// `POST …/requests` (by id when `via_code` is false, else by code; the friend or code check
    /// is the caller's): the refusals of LOBBY_API.md §4 in order, then the request.
    pub fn request_join(
        &mut self,
        id: &str,
        guest: Who,
        game: &str,
        via_code: bool,
        is_friend: bool,
        now: i64,
    ) -> Result<lb::JoinRequestState, LobbyRefusal> {
        let l = self.lobbies.get(id).ok_or(LobbyRefusal::NotFound)?;
        if l.game != game || l.host.is_none() {
            return Err(LobbyRefusal::NotFound);
        }
        if l.host_key() == Some(guest.key.as_str())
            || l.members.iter().any(|m| m.who.key == guest.key)
        {
            return Err(LobbyRefusal::OwnLobby);
        }
        if l.barred.contains(&guest.key) {
            return Err(LobbyRefusal::Barred);
        }
        if !via_code && !is_friend {
            return Err(LobbyRefusal::NotFriend);
        }
        if l.full() {
            return Err(LobbyRefusal::Full);
        }
        if let Some(rid) = self.open_request.get(&guest.key)
            && self.requests.get(rid).is_some_and(|r| r.state == "pending")
        {
            return Err(LobbyRefusal::RequestOpen);
        }
        if let Err(wait) = self.buckets.lobby_request.take(&guest.key, now) {
            return Err(LobbyRefusal::RateLimited(wait));
        }
        let pending = self
            .requests
            .values()
            .filter(|r| r.lobby_id == id && r.state == "pending")
            .count();
        if pending >= lb::PENDING_MAX {
            return Err(LobbyRefusal::Full);
        }
        let host_key = l.host_key().unwrap_or_default().to_owned();
        let rid = uuid::Uuid::new_v4().to_string();
        let expires_ms = now + lb::REQUEST_TTL_SECS * SEC;
        let r = Request {
            id: rid.clone(),
            lobby_id: id.to_owned(),
            guest: guest.clone(),
            expires_ms,
            state: "pending",
            reason: None,
            grant: None,
            resolved_ms: None,
        };
        let view = r.view();
        self.requests.insert(rid.clone(), r);
        self.open_request.insert(guest.key.clone(), rid.clone());
        self.push(
            &host_key,
            "join_request",
            json!({
                "requestId": rid,
                "lobbyId": id,
                "xuid": guest.xuid,
                "gamertag": guest.gamertag,
                "viaCode": via_code,
                "expiresAt": iso(expires_ms),
            }),
            now,
        );
        Ok(view)
    }

    /// `GET /vm/v1/requests/{id}` (the guest's).
    pub fn request_state(
        &self,
        rid: &str,
        key: &str,
    ) -> Result<lb::JoinRequestState, LobbyRefusal> {
        self.requests
            .get(rid)
            .filter(|r| r.guest.key == key)
            .map(Request::view)
            .ok_or(LobbyRefusal::NotFound)
    }

    /// `DELETE /vm/v1/requests/{id}` (the guest withdraws; idempotent).
    pub fn withdraw(&mut self, rid: &str, key: &str, now: i64) {
        if let Some(r) = self.requests.get_mut(rid)
            && r.guest.key == key
            && r.state == "pending"
        {
            r.state = "withdrawn";
            r.resolved_ms = Some(now);
            self.open_request.remove(key);
            let (lobby_id, xuid) = (r.lobby_id.clone(), r.guest.xuid.clone());
            self.withdrawn_event(rid, &lobby_id, &xuid, now);
        }
    }

    /// `join_withdrawn {requestId, lobbyId, xuid}` to the lobby's host (LOBBY_API.md §4).
    fn withdrawn_event(&mut self, rid: &str, lobby_id: &str, xuid: &str, now: i64) {
        let Some(host) = self
            .lobbies
            .get(lobby_id)
            .and_then(|l| l.host_key().map(str::to_owned))
        else {
            return;
        };
        self.push(
            &host,
            "join_withdrawn",
            json!({"requestId": rid, "lobbyId": lobby_id, "xuid": xuid}),
            now,
        );
    }

    fn decline(&mut self, rid: &str, reason: &'static str, now: i64) {
        let Some(r) = self.requests.get_mut(rid) else {
            return;
        };
        if r.state != "pending" {
            return;
        }
        r.state = "declined";
        r.reason = Some(reason);
        r.resolved_ms = Some(now);
        let (guest, lobby_id) = (r.guest.key.clone(), r.lobby_id.clone());
        self.open_request.remove(&guest);
        self.push(
            &guest,
            "join_answer",
            json!({"requestId": rid, "lobbyId": lobby_id, "accepted": false, "reason": reason}),
            now,
        );
    }

    /// `POST /vm/v1/requests/{id} {accept}` (the host's answer on the VM's clock).
    pub fn decide(
        &mut self,
        rid: &str,
        key: &str,
        accept: bool,
        grant_keys: &fi_auth::keys::SigningKeys,
        now: i64,
    ) -> Result<(), LobbyRefusal> {
        let r = self.requests.get(rid).ok_or(LobbyRefusal::NotFound)?;
        let lobby_id = r.lobby_id.clone();
        let host_ok = self
            .lobbies
            .get(&lobby_id)
            .is_some_and(|l| l.host_key() == Some(key));
        if !host_ok {
            return Err(if self.lobbies.contains_key(&lobby_id) {
                LobbyRefusal::NotHost
            } else {
                LobbyRefusal::NotFound
            });
        }
        if r.state != "pending" || now >= r.expires_ms {
            if r.state == "pending" {
                self.decline(rid, "timeout", now);
            }
            return Err(LobbyRefusal::RequestExpired);
        }
        if !accept {
            self.decline(rid, "host", now);
            return Ok(());
        }
        let full = self.lobbies.get(&lobby_id).is_none_or(LobbyState::full);
        if full {
            self.decline(rid, "full", now);
            return Ok(());
        }
        let guest = r.guest.clone();
        // B1 security review #11: a guest who opened a lobby of its own since asking has moved
        // on; a late accept must not end that lobby (seat() would). The request is withdrawn and
        // the host's answer is stale.
        if self.hosting.contains_key(&guest.key) {
            if let Some(r) = self.requests.get_mut(rid) {
                r.state = "withdrawn";
                r.resolved_ms = Some(now);
            }
            if self.open_request.get(&guest.key).is_some_and(|x| x == rid) {
                self.open_request.remove(&guest.key);
            }
            return Err(LobbyRefusal::RequestExpired);
        }
        let grant = self
            .seat(&lobby_id, guest.clone(), grant_keys, now)
            .ok_or(LobbyRefusal::Internal)?;
        if let Some(r) = self.requests.get_mut(rid) {
            r.state = "accepted";
            r.grant = Some(grant.clone());
            r.resolved_ms = Some(now);
        }
        self.open_request.remove(&guest.key);
        self.push(
            &guest.key,
            "join_answer",
            json!({"requestId": rid, "lobbyId": lobby_id, "accepted": true,
                "grant": serde_json::to_value(&grant).unwrap_or(Value::Null)}),
            now,
        );
        Ok(())
    }

    /// Reserves a seat for `who` in lobby `id` (leaving any old seat) and answers its grant.
    fn seat(
        &mut self,
        id: &str,
        who: Who,
        grant_keys: &fi_auth::keys::SigningKeys,
        now: i64,
    ) -> Option<lb::LobbyGrant> {
        self.leave_seat(&who.key, "released", "left", now);
        if let Some(h) = self.hosting.get(&who.key).cloned() {
            self.end_lobby(&h, "host_left", now);
        }
        let m = Member::reserved(who.clone(), now)?;
        let l = self.lobbies.get_mut(id)?;
        l.members.push(m.clone());
        let grant = Self::grant_of(l, &m, grant_keys, now);
        self.seat_of.insert(who.key.clone(), id.to_owned());
        self.ended.remove(&who.key);
        self.bump();
        grant
    }

    fn member_event(&mut self, id: &str, kind: &str, who: &Who, reason: Option<&str>, now: i64) {
        let Some(l) = self.lobbies.get(id) else {
            return;
        };
        let mut data = json!({
            "lobbyId": id,
            "xuid": who.xuid,
            "profileId": who.profile_id,
            "gamertag": who.gamertag,
        });
        if kind == "member_joined" {
            data["deviceKey"] = json!(who.device_key);
        }
        if let Some(r) = reason {
            data["reason"] = json!(r);
        }
        let to: Vec<String> = l
            .member_keys()
            .into_iter()
            .filter(|k| *k != who.key)
            .collect();
        let to: Vec<String> = if kind == "member_joined" {
            // Every member, the host included, and the joiner itself.
            to.into_iter()
                .chain(std::iter::once(who.key.clone()))
                .collect()
        } else {
            to
        };
        for k in to {
            self.push(&k, kind, data.clone(), now);
        }
    }

    /// Leaves `key`'s guest seat: `seat_reason` for its `ended` record, `left_reason` for
    /// `member_left` to the remaining members.
    pub fn leave_seat(&mut self, key: &str, seat_reason: &str, left_reason: &str, now: i64) {
        let Some(id) = self.seat_of.remove(key) else {
            return;
        };
        let Some(l) = self.lobbies.get_mut(&id) else {
            return;
        };
        let Some(pos) = l.members.iter().position(|m| m.who.key == key) else {
            return;
        };
        let m = l.members.remove(pos);
        self.bump();
        self.bump();
        self.ended_by_operator.remove(key);
        self.ended.insert(
            key.to_owned(),
            (
                lb::LobbySeatEnded {
                    lobby_id: id.clone(),
                    grant_id: m.grant_id.clone(),
                    at: iso(now),
                    reason: seat_reason.to_owned(),
                },
                now,
            ),
        );
        self.member_event(&id, "member_left", &m.who, Some(left_reason), now);
        self.after_leaving(&id, key, now);
    }

    /// Ends lobby `id` for everyone: `lobby_ended {reason}` to every member, every seat and
    /// request of it ends, its code dies.
    pub fn end_lobby(&mut self, id: &str, reason: &'static str, now: i64) {
        let Some(l) = self.lobbies.remove(id) else {
            return;
        };
        self.bump();
        if let Some(code) = &l.code {
            self.codes.remove(&(l.game.clone(), code.clone()));
        }
        if let Some(h) = &l.host {
            self.hosting.remove(&h.key);
        }
        for m in &l.members {
            self.seat_of.remove(&m.who.key);
            self.ended_by_operator.remove(&m.who.key);
            self.ended.insert(
                m.who.key.clone(),
                (
                    lb::LobbySeatEnded {
                        lobby_id: id.to_owned(),
                        grant_id: m.grant_id.clone(),
                        at: iso(now),
                        reason: "lobby_ended".into(),
                    },
                    now,
                ),
            );
        }
        for k in l.member_keys() {
            self.push(
                &k,
                "lobby_ended",
                json!({"lobbyId": id, "reason": reason}),
                now,
            );
        }
        let pending: Vec<String> = self
            .requests
            .values()
            .filter(|r| r.lobby_id == id && r.state == "pending")
            .map(|r| r.id.clone())
            .collect();
        for rid in pending {
            self.decline(&rid, "lobby_ended", now);
        }
        if let Some(p) = &l.private {
            self.retire_pin(&p.pin, now);
        }
        self.drop_social_in(id);
    }

    /// `DELETE /vm/v1/lobbies/{id}/members/{xuid}` (the host kicks a guest).
    pub fn kick(
        &mut self,
        id: &str,
        key: &str,
        xuid: &str,
        grant_keys: &fi_auth::keys::SigningKeys,
        now: i64,
    ) -> Result<(), LobbyRefusal> {
        let l = self.hosted_by(id, key)?;
        let Some(m) = l.members.iter().find(|m| m.who.xuid == xuid).cloned() else {
            return Err(LobbyRefusal::NotFound);
        };
        l.barred.insert(m.who.key.clone());
        // The copy the host had (host role), without its FIUP key (LOBBY_API.md §5).
        if let Some(mut relay) = Self::sign_role(l, &m, "host", grant_keys, now) {
            relay.udp_proof = None;
            l.kicked.push(Kicked {
                grant_id: m.grant_id.clone(),
                xuid: m.who.xuid.clone(),
                relay,
                until_ms: now + KICKED_SHOW_SECS * SEC,
            });
        }
        self.push(&m.who.key, "kicked", json!({"lobbyId": id}), now);
        self.leave_seat(&m.who.key, "kicked", "kicked", now);
        Ok(())
    }

    /// `GET /vm/v1/lobbies/{id}/members` (host and members); `relation(a, b)` reads the registry.
    pub fn members(
        &self,
        id: &str,
        caller: &str,
        relation: &dyn Fn(&str) -> &'static str,
        now: i64,
    ) -> Result<lb::LobbyMembers, LobbyRefusal> {
        let l = self.lobbies.get(id).ok_or(LobbyRefusal::NotFound)?;
        if !l.member_keys().iter().any(|k| k == caller) {
            return Err(LobbyRefusal::NotFound);
        }
        let mut items = Vec::new();
        if let Some(h) = &l.host {
            items.push(lb::LobbyMember {
                xuid: h.xuid.clone(),
                profile_id: h.profile_id.clone(),
                gamertag: h.gamertag.clone(),
                role: "host".into(),
                friend: relation(&h.key).into(),
                since: iso(l.created_ms),
                device_key: h.device_key.clone(),
                mods: l.mods.clone(),
            });
        }
        let mut seated: Vec<&Member> = l
            .members
            .iter()
            .filter(|m| m.role == Role::Seated)
            .collect();
        let mut reserved: Vec<&Member> = l
            .members
            .iter()
            .filter(|m| m.role == Role::Reserved)
            .collect();
        seated.sort_by_key(|m| m.since_ms);
        reserved.sort_by_key(|m| m.since_ms);
        for (m, role) in seated
            .into_iter()
            .map(|m| (m, "seated"))
            .chain(reserved.into_iter().map(|m| (m, "reserved")))
        {
            items.push(lb::LobbyMember {
                xuid: m.who.xuid.clone(),
                profile_id: m.who.profile_id.clone(),
                gamertag: m.who.gamertag.clone(),
                role: role.into(),
                friend: relation(&m.who.key).into(),
                since: iso(m.since_ms),
                device_key: m.who.device_key.clone(),
                mods: Vec::new(),
            });
        }
        Ok(lb::LobbyMembers {
            lobby_id: id.to_owned(),
            items,
            generated_at: iso(now),
        })
    }

    // ---- seats --------------------------------------------------------------------------------

    /// A seat's transport: its own from a renew, else the lobby's; never `relay` without a relay.
    fn transport_of(l: &LobbyState, m: &Member) -> &'static str {
        match m.transport {
            Some("relay") if l.relay.is_some() => "relay",
            Some(_) => "direct",
            None => l.transport,
        }
    }

    /// `POST /vm/v1/seat/renew {transport}` (LOBBY_API.md §5 "A seat's own transport"): sets the
    /// caller's seat transport; a change drops its network hint. `Err(true)`: `relay` in a lobby
    /// without a relay (409 `LOBBY.NO_RELAY`); `Err(false)`: no seat (the answer says so).
    pub fn set_seat_transport(&mut self, key: &str, transport: &'static str) -> Result<(), bool> {
        let id = self.seat_of.get(key).ok_or(false)?.clone();
        let l = self.lobbies.get_mut(&id).ok_or(false)?;
        if transport == "relay" && l.relay.is_none() {
            return Err(true);
        }
        let lobby_transport = l.transport;
        let m = l
            .members
            .iter_mut()
            .find(|m| m.who.key == key)
            .ok_or(false)?;
        let before = m.transport.unwrap_or(lobby_transport);
        m.transport = Some(transport);
        if before != transport {
            m.net = None;
        }
        Ok(())
    }

    /// `GET /vm/v1/seat` and `POST /vm/v1/seat/renew` (`renew` extends a reservation).
    pub fn seat_answer(
        &mut self,
        key: &str,
        renew: bool,
        grant_keys: &fi_auth::keys::SigningKeys,
        now: i64,
    ) -> lb::LobbySeatAnswer {
        let seat = if let Some(id) = self.hosting.get(key) {
            self.lobbies.get(id).map(|l| lb::LobbySeat {
                state: "hosting".into(),
                lobby_id: l.id.clone(),
                lobby: l.view(),
                grant_id: None,
                expires_at: None,
                hold_until: None,
                relay: None,
                transport: None,
                host_xuid: None,
            })
        } else if let Some(id) = self.seat_of.get(key).cloned() {
            let l = self.lobbies.get_mut(&id);
            l.and_then(|l| {
                let idx = l.members.iter().position(|m| m.who.key == key)?;
                if renew && l.members[idx].role == Role::Reserved {
                    let m = &mut l.members[idx];
                    m.expires_ms = (now + GRANT_TTL_SECS * SEC).min(m.hold_until_ms);
                }
                let m = l.members[idx].clone();
                let reserved = m.role == Role::Reserved;
                Some(lb::LobbySeat {
                    state: if reserved { "reserved" } else { "seated" }.into(),
                    lobby_id: l.id.clone(),
                    lobby: l.view(),
                    grant_id: Some(m.grant_id.clone()),
                    expires_at: reserved.then(|| iso(m.expires_ms)),
                    hold_until: reserved.then(|| iso(m.hold_until_ms)),
                    relay: Self::sign_for(l, &m, grant_keys, now),
                    transport: Some(Self::transport_of(l, &m).into()),
                    host_xuid: crate::grant::host_field(
                        l.host.as_ref().map(|h| h.xuid.as_str()),
                        l.official.as_deref(),
                    ),
                })
            })
        } else {
            None
        };
        let ended = if seat.is_none() {
            self.ended
                .get(key)
                .filter(|(_, at)| now <= at + KEEP_ENDED_SECS * SEC)
                .map(|(e, _)| e.clone())
        } else {
            None
        };
        lb::LobbySeatAnswer {
            epoch: self.epoch.clone(),
            seat,
            ended,
            generated_at: iso(now),
        }
    }

    /// `DELETE /vm/v1/seat`: a guest leaves; a host ends its lobby (`host_left`).
    pub fn leave(&mut self, key: &str, now: i64) {
        if let Some(id) = self.hosting.get(key).cloned() {
            self.end_lobby(&id, "host_left", now);
        }
        self.leave_seat(key, "released", "left", now);
    }

    // ---- Official Lobbies ---------------------------------------------------------------------

    /// Opens or updates an Official Lobby (the agent's `PUT /vm/v1/agent/lobbies/{id}`).
    pub fn official_upsert(
        &mut self,
        id: &str,
        vm_id: &str,
        game: &str,
        activity: &str,
        max_players: u32,
        now: i64,
    ) {
        let l = self
            .lobbies
            .entry(id.to_owned())
            .or_insert_with(|| LobbyState {
                id: id.to_owned(),
                game: game.to_owned(),
                host: None,
                official: Some(vm_id.to_owned()),
                name: None,
                seats: max_players,
                created_ms: now,
                heartbeat_ms: now,
                code: None,
                activity: activity.to_owned(),
                activity_ms: now,
                endpoint: None,
                mods: Vec::new(),
                pool: false,
                relay: None,
                transport: "direct",
                host_net: None,
                in_progress: false,
                members: Vec::new(),
                barred: HashSet::new(),
                kicked: Vec::new(),
                private: None,
            });
        if l.host.is_none() {
            l.seats = max_players;
            l.heartbeat_ms = now;
        }
    }

    /// `GET /vm/v1/official?game=`.
    pub fn officials(&self, game: &str, now: i64) -> lb::OfficialLobbyList {
        let mut items: Vec<(i64, lb::OfficialLobby)> = self
            .lobbies
            .values()
            .filter(|l| {
                l.host.is_none()
                    && l.private.is_none()
                    && l.game == game
                    && lobbies::rules(game).public
                    && !self.official.groups_has(&l.id)
            })
            .map(|l| {
                (
                    l.created_ms,
                    lb::OfficialLobby {
                        lobby_id: l.id.clone(),
                        game: l.game.clone(),
                        activity: l.activity.clone(),
                        players: l.players(),
                        max_players: l.seats,
                        official: l.official.clone().unwrap_or_default(),
                        in_progress: l.in_progress,
                    },
                )
            })
            .collect();
        items.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.lobby_id.cmp(&b.1.lobby_id)));
        lb::OfficialLobbyList {
            items: items.into_iter().map(|(_, o)| o).collect(),
            generated_at: iso(now),
        }
    }

    /// `POST /vm/v1/official/{id}/join`: a grant at once (`pool: false`).
    pub fn official_join(
        &mut self,
        id: &str,
        who: Who,
        game: &str,
        grant_keys: &fi_auth::keys::SigningKeys,
        now: i64,
    ) -> Result<lb::LobbyGrant, LobbyRefusal> {
        let l = self.lobbies.get(id).ok_or(LobbyRefusal::NotFound)?;
        if l.host.is_some()
            || l.private.is_some()
            || l.game != game
            || !lobbies::rules(game).public
            || self.official.groups_has(id)
        {
            return Err(LobbyRefusal::NotFound);
        }
        if let Some(m) = l.members.iter().find(|m| m.who.key == who.key) {
            let m = m.clone();
            return Self::grant_of(l, &m, grant_keys, now).ok_or(LobbyRefusal::Internal);
        }
        if l.barred.contains(&who.key) {
            return Err(LobbyRefusal::Barred);
        }
        if l.full() {
            return Err(LobbyRefusal::Full);
        }
        let key = who.key.clone();
        let grant = self
            .seat(id, who, grant_keys, now)
            .ok_or(LobbyRefusal::Internal)?;
        // SEAT_API.md v1.5 §15.4: a reserved seat is released unused after 120 s.
        if let Some(m) = self
            .lobbies
            .get_mut(id)
            .and_then(|l| l.members.iter_mut().find(|m| m.who.key == key))
        {
            m.expires_ms = m.expires_ms.max(now + lobbies::SEAT_HOLD_MS);
        }
        Ok(grant)
    }

    /// `POST /vm/v1/seat/network` (LOBBY_API.md §5 "Network hints"): stores the caller's hint for
    /// its exact live grant and answers the host's candidates.
    pub fn seat_network(
        &mut self,
        key: &str,
        req: &fi_protocol::matchmaking::SeatNetworkRequest,
        tuple: crate::network::Tuple,
        now: i64,
    ) -> Result<lb::LobbySeatNetwork, NetworkRefusal> {
        let id = self
            .seat_of
            .get(key)
            .ok_or(NetworkRefusal::NotFound)?
            .clone();
        let l = self.lobbies.get_mut(&id).ok_or(NetworkRefusal::NotFound)?;
        let m = l
            .members
            .iter_mut()
            .find(|m| m.who.key == key && m.grant_id == req.grant_id)
            .ok_or(NetworkRefusal::NotFound)?;
        if m.role == Role::Reserved && now >= m.expires_ms {
            return Err(NetworkRefusal::NotFound);
        }
        let seen = match &m.net {
            Some(h) if req.revision < h.revision => return Err(NetworkRefusal::Revision),
            Some(h) if req.revision == h.revision => {
                if h.tuple != tuple {
                    return Err(NetworkRefusal::Revision);
                }
                h.seen_ms
            }
            _ => {
                m.net = Some(PeerHint {
                    revision: req.revision,
                    tuple: tuple.clone(),
                    seen_ms: now,
                });
                now
            }
        };
        let mut expires = Self::hint_expiry(m, seen);
        let candidates = match &l.host_net {
            Some((host, at)) => {
                expires = expires.min(at + lb::NETWORK_HINT_TTL_SECS * SEC);
                if expires > now {
                    crate::network::candidates(host, tuple.ip)
                } else {
                    Vec::new()
                }
            }
            None => Vec::new(),
        };
        Ok(lb::LobbySeatNetwork {
            grant_id: req.grant_id.clone(),
            lobby_id: id,
            revision: req.revision,
            candidates,
            generated_at: iso(now),
            expires_at: iso(expires),
        })
    }

    /// Whether `key` holds a seat or hosts (the free-roam forward's gate).
    pub fn has_seat(&self, key: &str) -> bool {
        self.hosting.contains_key(key) || self.seat_of.contains_key(key)
    }

    // ---- time ---------------------------------------------------------------------------------

    /// Runs every deadline due at `now`: join requests past 30 s answer `timeout`, lobbies
    /// without a heartbeat for 45 s end `host_timeout`, reservations past their expiry end
    /// `expired`, lapsed presences and seat sessions end, old records are dropped.
    pub fn tick(&mut self, now: i64) {
        let due: Vec<String> = self
            .requests
            .values()
            .filter(|r| r.state == "pending" && now >= r.expires_ms)
            .map(|r| r.id.clone())
            .collect();
        for rid in due {
            self.decline(&rid, "timeout", now);
        }
        self.requests.retain(|_, r| {
            r.resolved_ms
                .is_none_or(|t| now <= t + KEEP_ENDED_SECS * SEC)
        });
        let ttl = i64::try_from(lb::LOBBY_TTL_SECS).unwrap_or(45) * SEC;
        let stale: Vec<String> = self
            .lobbies
            .values()
            .filter(|l| l.host.is_some() && now > l.heartbeat_ms + ttl)
            .map(|l| l.id.clone())
            .collect();
        for id in stale {
            self.end_lobby(&id, "host_timeout", now);
        }
        self.official_tick(now);
        let lapsed: Vec<String> = self
            .lobbies
            .values()
            .flat_map(|l| {
                l.members
                    .iter()
                    .filter(|m| {
                        m.role == Role::Reserved && (now > m.expires_ms || now > m.hold_until_ms)
                    })
                    .map(|m| m.who.key.clone())
            })
            .collect();
        for k in lapsed {
            self.leave_seat(&k, "expired", "timeout", now);
        }
        self.drop_gameless_holds(now);
        for l in self.lobbies.values_mut() {
            l.kicked.retain(|k| now < k.until_ms);
        }
        self.sweep_presences(now);
        self.sweep_seats(now);
        self.social_tick(now);
        self.ended
            .retain(|_, (_, at)| now <= *at + KEEP_ENDED_SECS * SEC);
        let ended = &self.ended;
        self.ended_by_operator.retain(|k| ended.contains_key(k));
    }

    /// Presences live (diagnostics, tests).
    pub fn session_count(&self) -> usize {
        self.presences.len()
    }

    /// Lobbies open (diagnostics, tests).
    pub fn lobby_count(&self) -> usize {
        self.lobbies.len()
    }

    /// The keys of lobby `id`'s host and members.
    pub fn member_keys_of(&self, id: &str) -> Option<Vec<String>> {
        self.lobbies.get(id).map(LobbyState::member_keys)
    }
}
