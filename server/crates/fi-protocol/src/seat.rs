//! DTOs of the VM's seat API (`/seat/v1`, `/privacy`, `/ping`; docs/contracts/SEAT_API.md; OD-253,
//! CR-S148..S150): profiles, the presence token, name-keyed friends with the `?since` long-poll,
//! privacy consent, abuse reports, `status`, game sessions, lobbies and invites (v1.5, OD-254). MKWMP's wire, with the **[FI]**
//! differences of SEAT_API.md §0. Mirror: `packages/contracts/src/seat.ts`. Routes:
//! [`crate::routes::seat`].
//!
//! Errors are `{"error": {"code", "message", "privacyVersion"?}}` with the bare codes of
//! [`SeatCode`] (README Names exception), never [`crate::ErrorCode`]. Every DTO that carries a PIN,
//! a token or a session key redacts it in `Debug`.

use crate::registry::VmProfile;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Shortest name (SEAT_API.md §2.1, **[FI]**; the rule is [`crate::registry::name_rule`]).
pub const NAME_MIN: usize = crate::registry::NAME_MIN;
/// Longest name: 15, what the game shows.
pub const NAME_MAX: usize = crate::registry::NAME_MAX;
/// A PIN is exactly this many ASCII digits.
pub const PIN_LEN: usize = crate::registry::PIN_LEN;
/// A presence lives this long past its last request (ms).
pub const PRESENCE_TTL_MS: u64 = 90_000;
/// Live presences per profile; a further sign-in ends the least recently used.
pub const PRESENCES_PER_PROFILE: usize = 4;
/// Accepted friends per profile.
pub const FRIENDS_MAX: usize = 100;
/// Pending outgoing requests per profile.
pub const PENDING_OUT_MAX: usize = 50;
/// The friends long-poll's longest wait (seconds).
pub const FRIENDS_WAIT_SECS: u64 = 25;
/// A report's `details`, in characters.
pub const REPORT_DETAILS_MAX: usize = 500;
/// Every report is deleted this many days after filing.
pub const REPORT_KEEP_DAYS: u64 = 90;
/// The privacy text served (bytes; the launcher's cap).
pub const PRIVACY_TEXT_MAX: usize = 262_144;
/// Every request body (bytes).
pub const BODY_MAX_BYTES: usize = 16_384;
/// A seated game session's heartbeat interval (`nextPollMs`, §10.2).
pub const SESSION_HEARTBEAT_MS: u64 = 20_000;
/// A seated game session not heard this long gives its seat up (ms, §10.4).
pub const SESSION_TIMEOUT_MS: u64 = 60_000;
/// Grace past `nextPollMs` (ms; v1.5 kept for the mirror: a create with the PIN always takes the
/// name's session over, §10.4).
pub const SESSION_STALE_GRACE_MS: u64 = 5_000;
/// The `capacity` setting's ceiling (v1.5, §10.3; SERVER.md §5: 1-1000).
pub const CAPACITY_MAX: u32 = 1_000;

/// `reads` per ip_hash per minute (`status`, `/privacy`, profile look-up).
pub const READS_PER_MIN: u32 = 120;
/// Successful registrations per ip_hash per hour.
pub const REGISTER_PER_HOUR: u32 = 5;
/// Presence sign-ins per ip_hash per minute.
pub const PRESENCE_PER_MIN: u32 = 30;
/// Seat session creates per ip_hash per minute.
pub const JOIN_PER_MIN: u32 = 30;
/// Seat session heartbeats per session per minute.
pub const POLL_PER_MIN: u32 = 60;
/// Friends reads per token per minute.
pub const FRIENDS_GET_PER_MIN: u32 = 120;
/// Friend requests per profile per hour.
pub const FRIEND_ADD_PER_HOUR: u32 = 20;
/// Accepts and deletes per profile per hour.
pub const FRIEND_ACT_PER_HOUR: u32 = 120;
/// Reports filed (tries) per profile per day.
pub const REPORT_FILE_PER_DAY: u32 = 5;
/// Reports filed (tries) per ip_hash per day.
pub const REPORT_FILE_IP_PER_DAY: u32 = 10;
/// Report withdrawals per profile per day.
pub const REPORT_WITHDRAW_PER_DAY: u32 = 5;
/// Report reads per token per minute.
pub const REPORT_GET_PER_MIN: u32 = 60;
/// Privacy answers per token per minute.
pub const PRIVACY_PER_MIN: u32 = 10;

/// `Report.reason` values.
pub const REPORT_REASONS: [&str; 6] = [
    "harassment",
    "hate",
    "sexual",
    "threats",
    "disruption",
    "other",
];
/// `Report.status` values.
pub const REPORT_STATUSES: [&str; 2] = ["open", "closed"];
/// `FriendEntry.state` values, in the list's order.
pub const FRIEND_STATES: [&str; 3] = ["playing", "online", "offline"];
/// `FriendAdded.state` values.
pub const FRIEND_ADDED_STATES: [&str; 2] = ["pending", "accepted"];
/// `FriendLobbyRef.kind`, `LobbyRoster.kind`, `LobbyEntry.kind`, `LobbySeat.kind` and
/// `Invite.lobbyKind` values (v1.5, §14).
pub const LOBBY_KINDS: [&str; 2] = ["open", "private"];
/// `FriendLobbyRef.joinable` values (v1.5, §5.1: `code` is gone with invite codes).
pub const JOINABLE: [&str; 2] = ["open", "request"];
/// A lobby's `activity` values (v1.5, §14: `fh2` `freeroam`, `carmeet`, `roadtrip`; `fm5` `race`).
pub const LOBBY_ACTIVITIES: [&str; 4] = ["freeroam", "carmeet", "roadtrip", "race"];
/// `FriendActivity.mode` and `ActivityReport.mode` values (CR-S173, §5.1, §10.6).
pub const PLAYING_MODES: [&str; 7] = [
    "freeroam", "solo", "roadtrip", "carmeet", "race", "private", "menus",
];
/// A session's reported mode changes at most once per this many ms (CR-S173, §10.6).
pub const ACTIVITY_MIN_MS: u64 = 2_000;
/// `LobbySeat.state` values (v1.5, §15.4).
pub const LOBBY_SEAT_STATES: [&str; 2] = ["reserved", "seated"];
/// `SeatEnded.reason` values (v1.5, §15.5).
pub const SEAT_ENDED_REASONS: [&str; 4] = ["left", "kicked", "lobby_ended", "expired"];
/// Who kicked (`ended.by`, v1.5 CR-S166): the private lobby's leader, or the server's operator.
pub const SEAT_ENDED_BY: [&str; 2] = ["leader", "operator"];
/// A private lobby's `whoCanJoin` values (v1.5, §14; `friends` is the default).
pub const WHO_CAN_JOIN: [&str; 2] = ["friends", "invited"];
/// `Invite.kind` values (v1.5, §16.1).
pub const INVITE_KINDS: [&str; 2] = ["invite", "allowed"];
/// `RosterPlayer.friendState` values.
pub const FRIEND_RELATIONS: [&str; 4] = ["none", "friend", "requestSent", "wantsToBeFriend"];
/// Roster reads per token per minute.
pub const LOBBY_GET_PER_MIN: u32 = 120;
/// Seats of a lobby at least (v1.5, §14).
pub const SEATS_MIN: u32 = 2;
/// A private lobby's `name` at most, in characters (v1.5, §15.1).
pub const LOBBY_NAME_MAX: usize = 32;
/// A reserved lobby seat unused this long is released (`expired`; v1.5, §15.4).
pub const SEAT_HOLD_SECS: u64 = 120;
/// A private lobby seat taken by PIN, or one whose game went back to single player, is held this
/// long unused: the player may still have to reach the game's online menu.
pub const PIN_SEAT_HOLD_SECS: u64 = 600;
/// An ended private lobby's PIN is not drawn again for this long.
pub const PIN_RETIRED_SECS: u64 = 600;
/// Wrong lobby PINs per profile per [`LOBBY_PIN_WINDOW_SECS`] (`lobby_pin`; only misses count).
pub const LOBBY_PIN_MISSES: u32 = 10;
/// Wrong lobby PINs per ip_hash per window.
pub const LOBBY_PIN_IP_MISSES: u32 = 30;
/// Wrong lobby PINs server-wide per window.
pub const LOBBY_PIN_GLOBAL_MISSES: u32 = 1_000;
/// The `lobby_pin` window.
pub const LOBBY_PIN_WINDOW_SECS: i64 = 600;
/// An invite's life (v1.5, §16.2).
pub const INVITE_TTL_SECS: u64 = 120;
/// An `allowed` invite's life after the leader allowed an ask (v1.5, §16.4).
pub const ALLOWED_TTL_SECS: u64 = 60;
/// An ask to join's life (v1.5, §15.3).
pub const REQUEST_TTL_SECS: u64 = 120;
/// A member's pending invites at most (v1.5, §16.2).
pub const INVITES_PENDING_MAX: usize = 8;
/// Open asks into one lobby at most (v1.5, §15.3).
pub const REQUESTS_OPEN_MAX: usize = 8;
/// The invite inbox long-poll's longest hold (v1.5, §16.1).
pub const INVITES_WAIT_SECS: u64 = 25;
/// Lobby writes and placements per profile per minute (`lobby_act`, v1.5 §13).
pub const LOBBY_ACT_PER_MIN: u32 = 30;
/// Lobby list reads per token per minute (`lobby_list`, v1.5 §13).
pub const LOBBY_LIST_PER_MIN: u32 = 12;
/// Invites sent per profile per minute (`invite_send`, v1.5 §13).
pub const INVITE_SEND_PER_MIN: u32 = 30;
/// Invite inbox reads per token per minute (`invites_get`, v1.5 §13).
pub const INVITES_GET_PER_MIN: u32 = 120;
/// `GameSession.state` values (v1.5, §10.2).
pub const SESSION_STATES: [&str; 2] = ["seated", "queued"];
/// The `X-Fi-Game` catalog (v1.5, §1; SERVER.md §4.1): every id a header may name.
pub const GAMES: [&str; 3] = ["fh2", "fm5", "fh3"];
/// The `capacity` setting's default (v1.5, §10.3; owner O8).
pub const CAPACITY_DEFAULT: u32 = 16;
/// Queued game sessions at most (§10.3).
pub const QUEUE_MAX: usize = 100;
/// `nextPollMs` while queued (§10.3).
pub const QUEUE_POLL_MS: u64 = 5_000;
/// A queued session that misses three polls leaves the queue (§10.3).
pub const QUEUE_STALE_MS: u64 = 15_000;
/// A game session key's sliding life (§10.4).
pub const SESSION_KEY_TTL_MS: u64 = 86_400_000;
/// `status.protocol` (v1.5, §8; DESIGN A4).
pub const PROTOCOL: u32 = 1;
/// `status.features` values (v1.5, §8). No `voice` (owner 2026-12-04: voice chat removed; use
/// Discord).
pub const FEATURES: [&str; 5] = ["lobbies", "invites", "queue", "admin", "lanDiscovery"];

/// The bare error codes of SEAT_API.md §12 (their own table, never in [`crate::ErrorCode`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SeatCode {
    /// 422 (shape) or 400 (a rule): the body is not the route's JSON.
    RequestInvalid,
    /// 413: a body over [`BODY_MAX_BYTES`].
    TooLarge,
    /// 400: the name or `pin` rule (register).
    NameInvalid,
    /// 409: the name is taken (register).
    NameRegistered,
    /// 403: the name is reserved (register).
    NameReserved,
    /// 404: no such profile (sign-in, self delete, seat session).
    ProfileNotFound,
    /// 401: the PIN is wrong.
    PinWrong,
    /// 403: the name or the ip_hash is banned (**[FI]**).
    Banned,
    /// 429 with `Retry-After`: every bucket and every lock.
    RateLimited,
    /// 401: a missing, unknown, expired or outdated presence token.
    PresenceNotFound,
    /// 403 with `privacyVersion`: consent to the current policy first.
    PrivacyRequired,
    /// 409 with `privacyVersion`: the accepted version is not the current one.
    PrivacyVersion,
    /// 400: a friend request to oneself.
    FriendSelf,
    /// 404: no such live, named, unbanned profile.
    FriendUnknown,
    /// 409: already friends.
    FriendExists,
    /// 409: already asked.
    FriendPending,
    /// 409: 100 friends or 50 outgoing requests.
    FriendLimit,
    /// 404: no pending request from that name.
    RequestNotFound,
    /// 409: one open report per profile.
    ReportActive,
    /// 404: no such live gamertag to report.
    ReportUnknown,
    /// 400: a report about oneself.
    ReportSelf,
    /// 400: a bad `reason`.
    ReportInvalid,
    /// 404: no open report to withdraw.
    ReportNotFound,
    /// 404 (heartbeat) or 401 (game plane): no such live game session (§10.4).
    SessionNotFound,
    /// 400: a game-scoped route without `X-Fi-Game` (v1.5, §1).
    GameRequired,
    /// 400: an `X-Fi-Game` value outside [`GAMES`] (v1.5, §1).
    GameInvalid,
    /// 409: a game this server does not serve (`status.games`; v1.5, §1).
    GameNotServed,
    /// 409: the header is not the session's game (v1.5, §10.1).
    GameMismatch,
    /// 409: the game plane with a session queued since its create (v1.5, §10.3).
    SessionQueued,
    /// 409: the game plane with a session whose seat lapsed (silent past
    /// [`SESSION_TIMEOUT_MS`]) and found no free seat, so it waits in the queue (v1.5, §10.4).
    SessionLapsed,
    /// 503 with `Retry-After: 30`: game session create past [`QUEUE_MAX`] (v1.5, §10.3).
    QueueFull,
    /// 409: a lobby or invite action without a seated game session of that game (v1.5, §14).
    SessionRequired,
    /// 404: no such live lobby of this game, or the name has no seat there (v1.5, §15).
    LobbyNotFound,
    /// 409: a server with a `max_lobbies` limit runs that many lobbies already (v1.5, §14).
    LobbyLimit,
    /// 404: no live private lobby has that PIN.
    PinUnknown,
    /// 409: a private create or a join by PIN for a game without private lobbies.
    PrivateNotServed,
    /// 409: an ask into the lobby the caller leads (v1.5, §15.3).
    OwnLobby,
    /// 409: the caller (or the invitee) is in that lobby already (v1.5, §15.3, §16.2).
    InLobby,
    /// 403: barred from that lobby for its life (kicked; v1.5, §15.5).
    Barred,
    /// 409: no free seat (v1.5, §15, §16).
    LobbyFull,
    /// 403: a private lobby with `whoCanJoin: invited` (v1.5, §15.3).
    InviteOnly,
    /// 403: an ask from someone who is not the leader's accepted friend (v1.5, §15.3).
    FriendsOnly,
    /// 409: the caller's ask into that lobby is open already (v1.5, §15.3).
    RequestOpen,
    /// 409: [`REQUESTS_OPEN_MAX`] asks into that lobby are open (v1.5, §15.3).
    RequestLimit,
    /// 403: a leader-only action by someone else, or in an open lobby (v1.5, §15.5, §16.2).
    NotLeader,
    /// 409: an invite without a lobby seat of the header's game (v1.5, §16.2).
    NoLobby,
    /// 404: an invite to a name that is not the caller's accepted friend (v1.5, §16.2).
    NotFriend,
    /// 409: an invite to a friend without a live presence (v1.5, §16.2).
    FriendOffline,
    /// 409: the caller has [`INVITES_PENDING_MAX`] pending invites (v1.5, §16.2).
    PendingLimit,
    /// 404: no such pending invite to the caller (v1.5, §16.3).
    InviteNotFound,
    /// 409: the invite expired (v1.5, §16.3).
    InviteExpired,
    /// 404: the ask is gone (v1.5, §16.4).
    RequestGone,
    /// 409: the asker sits in another lobby now (v1.5, §16.4).
    RequestElsewhere,
    /// 409: `whoCanJoin` no longer lets the asker in (v1.5, §16.4).
    NotAllowed,
    /// 503 with `Retry-After: 5`: the server is draining (v1.5, SERVER.md §8).
    ShuttingDown,
    /// 503 with `Retry-After: 5`: the Argon2 permits are busy (**[FI]**).
    ServiceUnavailable,
    /// 401: an identity token this server does not take (§14).
    TokenInvalid,
    /// 400 (404 on `/identity`): an identity token at a server that keeps its own accounts (§14).
    IdentityLocal,
    /// 400: a PIN, a registration or a friend write at a server whose accounts live at an Identity
    /// Provider (§14).
    IdentityRemote,
    /// 503 with `Retry-After: 5`: the Identity Provider's keys could not be read yet (§14).
    IdentityUnavailable,
    /// 500: a storage failure (no detail).
    RegistryError,
}

impl SeatCode {
    /// Every code, in the contract's order.
    pub const ALL: [SeatCode; 61] = [
        Self::RequestInvalid,
        Self::TooLarge,
        Self::NameInvalid,
        Self::NameRegistered,
        Self::NameReserved,
        Self::ProfileNotFound,
        Self::PinWrong,
        Self::Banned,
        Self::RateLimited,
        Self::PresenceNotFound,
        Self::PrivacyRequired,
        Self::PrivacyVersion,
        Self::FriendSelf,
        Self::FriendUnknown,
        Self::FriendExists,
        Self::FriendPending,
        Self::FriendLimit,
        Self::RequestNotFound,
        Self::ReportActive,
        Self::ReportUnknown,
        Self::ReportSelf,
        Self::ReportInvalid,
        Self::ReportNotFound,
        Self::SessionNotFound,
        Self::GameRequired,
        Self::GameInvalid,
        Self::GameNotServed,
        Self::GameMismatch,
        Self::SessionQueued,
        Self::SessionLapsed,
        Self::QueueFull,
        Self::SessionRequired,
        Self::LobbyNotFound,
        Self::LobbyLimit,
        Self::PinUnknown,
        Self::PrivateNotServed,
        Self::OwnLobby,
        Self::InLobby,
        Self::Barred,
        Self::LobbyFull,
        Self::InviteOnly,
        Self::FriendsOnly,
        Self::RequestOpen,
        Self::RequestLimit,
        Self::NotLeader,
        Self::NoLobby,
        Self::NotFriend,
        Self::FriendOffline,
        Self::PendingLimit,
        Self::InviteNotFound,
        Self::InviteExpired,
        Self::RequestGone,
        Self::RequestElsewhere,
        Self::NotAllowed,
        Self::ShuttingDown,
        Self::ServiceUnavailable,
        Self::TokenInvalid,
        Self::IdentityLocal,
        Self::IdentityRemote,
        Self::IdentityUnavailable,
        Self::RegistryError,
    ];

    /// The wire code.
    pub fn code(self) -> &'static str {
        match self {
            Self::RequestInvalid => "REQUEST_INVALID",
            Self::TooLarge => "TOO_LARGE",
            Self::NameInvalid => "NAME_INVALID",
            Self::NameRegistered => "NAME_REGISTERED",
            Self::NameReserved => "NAME_RESERVED",
            Self::ProfileNotFound => "PROFILE_NOT_FOUND",
            Self::PinWrong => "PIN_WRONG",
            Self::Banned => "BANNED",
            Self::RateLimited => "RATE_LIMITED",
            Self::PresenceNotFound => "PRESENCE_NOT_FOUND",
            Self::PrivacyRequired => "PRIVACY_REQUIRED",
            Self::PrivacyVersion => "PRIVACY_VERSION",
            Self::FriendSelf => "FRIEND_SELF",
            Self::FriendUnknown => "FRIEND_UNKNOWN",
            Self::FriendExists => "FRIEND_EXISTS",
            Self::FriendPending => "FRIEND_PENDING",
            Self::FriendLimit => "FRIEND_LIMIT",
            Self::RequestNotFound => "REQUEST_NOT_FOUND",
            Self::ReportActive => "REPORT_ACTIVE",
            Self::ReportUnknown => "REPORT_UNKNOWN",
            Self::ReportSelf => "REPORT_SELF",
            Self::ReportInvalid => "REPORT_INVALID",
            Self::ReportNotFound => "REPORT_NOT_FOUND",
            Self::SessionNotFound => "SESSION_NOT_FOUND",
            Self::GameRequired => "GAME_REQUIRED",
            Self::GameInvalid => "GAME_INVALID",
            Self::GameNotServed => "GAME_NOT_SERVED",
            Self::GameMismatch => "GAME_MISMATCH",
            Self::SessionQueued => "SESSION_QUEUED",
            Self::SessionLapsed => "SESSION_LAPSED",
            Self::QueueFull => "QUEUE_FULL",
            Self::SessionRequired => "SESSION_REQUIRED",
            Self::LobbyNotFound => "LOBBY_NOT_FOUND",
            Self::LobbyLimit => "LOBBY_LIMIT",
            Self::PinUnknown => "PIN_UNKNOWN",
            Self::PrivateNotServed => "PRIVATE_NOT_SERVED",
            Self::OwnLobby => "OWN_LOBBY",
            Self::InLobby => "IN_LOBBY",
            Self::Barred => "BARRED",
            Self::LobbyFull => "LOBBY_FULL",
            Self::InviteOnly => "INVITE_ONLY",
            Self::FriendsOnly => "FRIENDS_ONLY",
            Self::RequestOpen => "REQUEST_OPEN",
            Self::RequestLimit => "REQUEST_LIMIT",
            Self::NotLeader => "NOT_LEADER",
            Self::NoLobby => "NO_LOBBY",
            Self::NotFriend => "NOT_FRIEND",
            Self::FriendOffline => "FRIEND_OFFLINE",
            Self::PendingLimit => "PENDING_LIMIT",
            Self::InviteNotFound => "INVITE_NOT_FOUND",
            Self::InviteExpired => "INVITE_EXPIRED",
            Self::RequestGone => "REQUEST_GONE",
            Self::RequestElsewhere => "REQUEST_ELSEWHERE",
            Self::NotAllowed => "NOT_ALLOWED",
            Self::ShuttingDown => "SHUTTING_DOWN",
            Self::ServiceUnavailable => "SERVICE_UNAVAILABLE",
            Self::TokenInvalid => "TOKEN_INVALID",
            Self::IdentityLocal => "IDENTITY_LOCAL",
            Self::IdentityRemote => "IDENTITY_REMOTE",
            Self::IdentityUnavailable => "IDENTITY_UNAVAILABLE",
            Self::RegistryError => "REGISTRY_ERROR",
        }
    }

    /// The HTTP status (`REQUEST_INVALID` is 422; a rule refusal sends 400 explicitly).
    pub fn status(self) -> u16 {
        match self {
            Self::RequestInvalid => 422,
            Self::TooLarge => 413,
            Self::NameInvalid
            | Self::FriendSelf
            | Self::ReportSelf
            | Self::ReportInvalid
            | Self::GameRequired
            | Self::GameInvalid
            | Self::IdentityLocal
            | Self::IdentityRemote => 400,
            Self::PinWrong | Self::PresenceNotFound | Self::TokenInvalid => 401,
            Self::NameReserved
            | Self::Banned
            | Self::PrivacyRequired
            | Self::Barred
            | Self::InviteOnly
            | Self::FriendsOnly
            | Self::NotLeader => 403,
            Self::ProfileNotFound
            | Self::FriendUnknown
            | Self::RequestNotFound
            | Self::ReportUnknown
            | Self::ReportNotFound
            | Self::SessionNotFound
            | Self::LobbyNotFound
            | Self::PinUnknown
            | Self::NotFriend
            | Self::InviteNotFound
            | Self::RequestGone => 404,
            Self::NameRegistered
            | Self::PrivacyVersion
            | Self::FriendExists
            | Self::FriendPending
            | Self::FriendLimit
            | Self::ReportActive
            | Self::GameNotServed
            | Self::GameMismatch
            | Self::SessionQueued
            | Self::SessionLapsed
            | Self::SessionRequired
            | Self::LobbyLimit
            | Self::PrivateNotServed
            | Self::OwnLobby
            | Self::InLobby
            | Self::LobbyFull
            | Self::RequestOpen
            | Self::RequestLimit
            | Self::NoLobby
            | Self::FriendOffline
            | Self::PendingLimit
            | Self::InviteExpired
            | Self::RequestElsewhere
            | Self::NotAllowed => 409,
            Self::RateLimited => 429,
            Self::RegistryError => 500,
            Self::ServiceUnavailable
            | Self::QueueFull
            | Self::ShuttingDown
            | Self::IdentityUnavailable => 503,
        }
    }

    /// The code of `code`, if it is one.
    pub fn parse(code: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|c| c.code() == code)
    }
}

/// An error answer: `{"error": SeatErrorBody}`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SeatError {
    /// The refusal.
    pub error: SeatErrorBody,
}

/// The `error` object.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SeatErrorBody {
    /// A [`SeatCode`].
    pub code: String,
    /// English, shown to the player; never a PIN, hash, token or address.
    pub message: String,
    /// `PRIVACY_REQUIRED`, `PRIVACY_VERSION`: the current policy version.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub privacy_version: Option<String>,
}

/// `GET /seat/v1/profiles/{name}` → 200.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfileLookup {
    /// The registered case when `registered`, else the name as asked.
    pub name: String,
    /// A live profile holds the name.
    pub registered: bool,
    /// The name is reserved.
    pub reserved: bool,
}

/// `POST /seat/v1/profiles` body.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RegisterRequest {
    /// The name (§2.1).
    pub name: String,
    /// A restore's PIN (6 digits); absent: the VM mints one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pin: Option<String>,
}

impl std::fmt::Debug for RegisterRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RegisterRequest")
            .field("name", &self.name)
            .field("pin", &self.pin.as_ref().map(|_| "[REDACTED]"))
            .finish()
    }
}

/// `POST /seat/v1/profiles` → 201: the only time the PIN leaves the VM.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RegisterAnswer {
    /// The registered case.
    pub name: String,
    /// The PIN (minted, or the restore's).
    pub pin: String,
}

impl std::fmt::Debug for RegisterAnswer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RegisterAnswer")
            .field("name", &self.name)
            .field("pin", &"[REDACTED]")
            .finish()
    }
}

/// `DELETE /seat/v1/profiles/{name}` body.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PinBody {
    /// The PIN.
    pub pin: String,
}

impl std::fmt::Debug for PinBody {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("PinBody { pin: [REDACTED] }")
    }
}

/// `POST /seat/v1/presence` and `POST /seat/v1/sessions` body.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PresenceSignIn {
    /// The name (any case).
    pub name: String,
    /// The PIN.
    pub pin: String,
}

impl std::fmt::Debug for PresenceSignIn {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PresenceSignIn")
            .field("name", &self.name)
            .field("pin", &"[REDACTED]")
            .finish()
    }
}

/// The body of a sign-in, a session, `PUT /seat/v1/sessions/{id}/identity` and a self delete at a
/// server whose accounts live at an Identity Provider (§14).
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct IdentitySignIn {
    /// The player's token for this server.
    pub identity_token: String,
}

impl std::fmt::Debug for IdentitySignIn {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("IdentitySignIn { identity_token: [REDACTED] }")
    }
}

/// `POST /seat/v1/presence` → 200.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PresenceAnswer {
    /// 64 lower-case hex; `Authorization: Bearer`.
    pub token: String,
    /// The registered case.
    pub name: String,
    /// [`PRESENCE_TTL_MS`].
    pub ttl_ms: u64,
    /// The stored consent is the current version's.
    pub privacy_accepted: bool,
    /// The current policy version.
    pub privacy_version: String,
    /// `true`, except where an Identity Provider asks for consent (§14).
    pub privacy_enforced: bool,
    /// **[FI]** One per game.
    pub profiles: Vec<VmProfile>,
}

impl std::fmt::Debug for PresenceAnswer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PresenceAnswer")
            .field("token", &"[REDACTED]")
            .field("name", &self.name)
            .field("ttl_ms", &self.ttl_ms)
            .field("privacy_accepted", &self.privacy_accepted)
            .field("privacy_version", &self.privacy_version)
            .field("privacy_enforced", &self.privacy_enforced)
            .field("profiles", &self.profiles)
            .finish()
    }
}

/// One accepted friend.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FriendEntry {
    /// Registered case.
    pub name: String,
    /// One of [`FRIEND_STATES`].
    pub state: String,
    /// **[FI]** The friend's ids per game.
    pub profiles: Vec<VmProfile>,
    /// **[FI, CR-S176]** The friend's XUID (decimal) for the request's `X-Fi-Game`; absent without
    /// the header or when the friend has none for that game.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub xuid: Option<String>,
    /// **[FI, CR-S173]** What the friend is doing, while `state` is `playing` (§5.1).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub playing: Option<FriendActivity>,
    /// **[FI, CR-S154]** The friend's lobby, where the caller may see it (§5.1).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lobby: Option<FriendLobbyRef>,
}

/// What a playing friend is doing (SEAT_API.md §5.1, CR-S173).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FriendActivity {
    /// The `X-Fi-Game` id of the friend's seated session (else its lobby's game).
    pub game: String,
    /// One of [`PLAYING_MODES`]: the lobby's, else the launcher's report; absent when unknown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
    /// Wire instant: when the shown mode (without one: playing) began.
    pub since: String,
}

/// `PUT /seat/v1/sessions/{id}/activity` body (SEAT_API.md §10.6, CR-S173).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ActivityReport {
    /// One of [`PLAYING_MODES`].
    pub mode: String,
}

/// A friend's lobby as the caller may see it (SEAT_API.md §5.1, CR-S154; v1.5 CR-S158).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FriendLobbyRef {
    /// The lobby.
    pub lobby_id: String,
    /// The lobby's game (`X-Fi-Game` id; CR-S173).
    pub game: String,
    /// One of [`LOBBY_KINDS`].
    pub kind: String,
    /// One of [`LOBBY_ACTIVITIES`].
    pub activity: String,
    /// One of [`JOINABLE`].
    pub joinable: String,
}

/// `GET /seat/v1/lobby` → 200 (SEAT_API.md §5.3, CR-S154; v1.5 CR-S158).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LobbyRoster {
    /// The friends cursor (`?since=`).
    pub cursor: u64,
    /// The caller holds a lobby seat.
    pub in_lobby: bool,
    /// The lobby.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lobby_id: Option<String>,
    /// A private lobby's name, when it has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// One of [`LOBBY_KINDS`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    /// v1.5: one of [`LOBBY_ACTIVITIES`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub activity: Option<String>,
    /// Its seats.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capacity: Option<u32>,
    /// v1.5, private only: the leader's gamertag.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub leader: Option<String>,
    /// v1.5 (CR-S166), private only: one of [`WHO_CAN_JOIN`], the lobby's current value, shown to every member.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub who_can_join: Option<String>,
    /// Private only: the lobby's PIN, to its members only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pin: Option<LobbyPin>,
    /// The leader first (private), then the members in seat order, the caller included.
    pub players: Vec<RosterPlayer>,
    /// v1.5 (§15.4): the caller's own seat, with its secret `udpKey`, while `inLobby`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seat: Option<LobbySeat>,
    /// v1.5 (§15.5): the caller's last seat, for 60 s after it ended.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended: Option<SeatEnded>,
    /// v1.5 (OD-254 M1): the server's clock (a wire instant, RFC 3339), so a client whose clock
    /// drifts can time the 5 s UDP proof (UDP_SOCKET_PROOF.md).
    pub server_time: String,
}

/// A private lobby's PIN: [`PIN_LEN`] digits that let anyone in, so `Debug` redacts it.
#[derive(Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct LobbyPin(pub String);

impl std::fmt::Debug for LobbyPin {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("LobbyPin([REDACTED])")
    }
}

/// `POST /seat/v1/lobby/pin` body: join the private lobby of this PIN.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LobbyPinJoin {
    /// As the player typed it.
    pub pin: LobbyPin,
}

/// One player of [`LobbyRoster`]: gamertags, plus (CR-S176) the XUID for the game's gamercard.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RosterPlayer {
    /// Registered case.
    pub gamertag: String,
    /// **[FI, CR-S176]** The player's XUID (decimal) for the request's `X-Fi-Game`; absent when
    /// the player has none for that game.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub xuid: Option<String>,
    /// The caller's own row.
    pub is_you: bool,
    /// One of [`FRIEND_RELATIONS`], relative to the caller.
    pub friend_state: String,
}

/// A lobby seat: what the hook needs to move the game in (v1.5, §15.4). `udpKey` is a secret:
/// `no-store`, never in a list, event, log or another player's answer; `Debug` redacts it.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LobbySeat {
    /// The lobby (the FIUP world UUID).
    pub lobby_id: String,
    /// The lobby's game.
    pub game: String,
    /// One of [`LOBBY_KINDS`].
    pub kind: String,
    /// One of [`LOBBY_ACTIVITIES`].
    pub activity: String,
    /// One of [`LOBBY_SEAT_STATES`].
    pub state: String,
    /// The seat's grant (a UUID; the FIUP grant UUID), opaque.
    pub grant_id: String,
    /// Standard padded base64 of the seat's 32-byte FIUP key, opaque.
    pub udp_key: String,
    /// The server's UDP endpoint `host:port` (as `GameSession.udpEndpoint`).
    pub udp_endpoint: String,
    /// The FIUP header's host field for this lobby (decimal), opaque.
    pub host_xuid: String,
    /// While `reserved`: when the seat is released unused (Unix seconds).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<i64>,
    /// CR-S174 (§15.4, §15.7): the private session the lobby's creator made in game, while the
    /// lobby keeps it (FM5's move-in names it); absent otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub game_session: Option<GameSessionRef>,
}

/// A game session reference as the game names it in its MPSD path (v1.5 CR-S174, §15.4).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GameSessionRef {
    /// The service configuration id.
    pub scid: String,
    /// The session template.
    pub template_name: String,
    /// The session name.
    pub name: String,
}

impl std::fmt::Debug for LobbySeat {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LobbySeat")
            .field("lobby_id", &self.lobby_id)
            .field("game", &self.game)
            .field("kind", &self.kind)
            .field("activity", &self.activity)
            .field("state", &self.state)
            .field("grant_id", &self.grant_id)
            .field("udp_key", &"[REDACTED]")
            .field("udp_endpoint", &self.udp_endpoint)
            .field("host_xuid", &self.host_xuid)
            .field("expires_at", &self.expires_at)
            .field("game_session", &self.game_session)
            .finish()
    }
}

/// The caller's last lobby seat, on the roster for 60 s after it ended (v1.5, §5.3, §15.5).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SeatEnded {
    /// The lobby.
    pub lobby_id: String,
    /// One of [`SEAT_ENDED_REASONS`].
    pub reason: String,
    /// v1.5 (CR-S166): who kicked, one of [`SEAT_ENDED_BY`]; present only with `reason: "kicked"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
    /// When (Unix seconds).
    pub at: i64,
}

/// One lobby as a list or an answer shows it (v1.5, §15.1).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LobbyEntry {
    /// A UUID.
    pub lobby_id: String,
    /// Its game.
    pub game: String,
    /// One of [`LOBBY_KINDS`].
    pub kind: String,
    /// One of [`LOBBY_ACTIVITIES`].
    pub activity: String,
    /// Private only, when it has one: at most [`LOBBY_NAME_MAX`] characters.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Private only: the leader's gamertag.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub leader: Option<String>,
    /// Seated plus reserved.
    pub players: u32,
    /// Its seats.
    pub capacity: u32,
    /// A race or event runs in it.
    pub in_progress: bool,
    /// Private only: one of [`WHO_CAN_JOIN`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub who_can_join: Option<String>,
}

/// `GET /seat/v1/lobbies` → 200 (v1.5, §15.1): this game's open lobbies.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LobbyList {
    /// By activity, then most players.
    pub lobbies: Vec<LobbyEntry>,
    /// Unix seconds.
    pub generated_at: i64,
}

/// `POST /seat/v1/lobbies` body (v1.5, §15): a private lobby the caller leads.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LobbyCreate {
    /// At most [`LOBBY_NAME_MAX`] characters, no control characters.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// One of [`WHO_CAN_JOIN`]; absent: `friends`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub who_can_join: Option<String>,
    /// [`SEATS_MIN`] to the game's own `maxPlayers` (FH2 12, FM5 16); absent: the spare's seats.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capacity: Option<u32>,
}

/// `POST /seat/v1/lobbies` → 201 (v1.5, §15).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LobbyCreated {
    /// The new private lobby.
    pub lobby: LobbyEntry,
    /// The leader's seat.
    pub seat: LobbySeat,
}

/// A seat answer: `POST /seat/v1/lobbies/{id}/join` → 200, `POST /seat/v1/invites/{id}/accept`
/// → 200 (v1.5, §15.2, §16.3).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SeatAnswer {
    /// The caller's seat.
    pub seat: LobbySeat,
}

/// An ask to join a private lobby (v1.5, §15.3, §16.1).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JoinRequest {
    /// The ask's id.
    pub request_id: String,
    /// The asker's gamertag.
    pub from: String,
    /// The lobby.
    pub lobby_id: String,
    /// Unix seconds.
    pub expires_at: i64,
    /// Unix seconds, the server's clock.
    pub generated_at: i64,
}

/// `POST /seat/v1/lobbies/{id}/join` → 202 (v1.5, §15.3).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JoinAsked {
    /// The open ask.
    pub request: JoinRequest,
}

/// `PATCH /seat/v1/lobby` body (v1.5, §15.5; the leader).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LobbyPatch {
    /// As [`LobbyCreate::name`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// One of [`WHO_CAN_JOIN`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub who_can_join: Option<String>,
}

/// `PATCH /seat/v1/lobby` → 200 (v1.5, §15.5).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LobbyAnswer {
    /// The lobby after the change.
    pub lobby: LobbyEntry,
}

/// `POST /seat/v1/lobby/requests/{id}` body (v1.5, §16.4; the leader).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RequestDecision {
    /// Let the asker in.
    pub allow: bool,
}

/// One invite (v1.5, §16.1).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Invite {
    /// 1-64 of `[A-Za-z0-9:._-]`.
    pub invite_id: String,
    /// The sender's gamertag.
    pub from: String,
    /// The invitee's gamertag.
    pub to: String,
    /// The lobby.
    pub lobby_id: String,
    /// One of [`LOBBY_KINDS`].
    pub lobby_kind: String,
    /// One of [`INVITE_KINDS`].
    pub kind: String,
    /// One of [`LOBBY_ACTIVITIES`].
    pub activity: String,
    /// Unix seconds, the server's clock.
    pub expires_at: i64,
    /// Unix seconds, the server's clock.
    pub generated_at: i64,
}

/// `GET /seat/v1/invites[?since=]` → 200 (v1.5, §16.1).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InviteInbox {
    /// Moves on any change to these lists (`?since=`).
    pub cursor: u64,
    /// Pending invites to the caller into lobbies of the header's game, oldest first.
    pub incoming: Vec<Invite>,
    /// The caller's own pending invites.
    pub sent: Vec<Invite>,
    /// Asks into the lobby the caller leads, at most [`REQUESTS_OPEN_MAX`].
    pub requests: Vec<JoinRequest>,
    /// Unix seconds.
    pub generated_at: i64,
}

/// `POST /seat/v1/invites` body (v1.5, §16.2).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct InviteSend {
    /// The friend's gamertag.
    pub name: String,
}

/// `POST /seat/v1/invites` → 201 or 200 (v1.5, §16.2).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InviteAnswer {
    /// The pending invite.
    pub invite: Invite,
}

/// One pending request, either way.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RequestEntry {
    /// Registered case.
    pub name: String,
    /// When it was made (Unix seconds).
    pub since: u64,
    /// **[FI]** The other name's ids per game.
    pub profiles: Vec<VmProfile>,
}

/// `GET /seat/v1/friends` → 200.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FriendLists {
    /// Changes whenever a list may have changed; `?since=` it to long-poll.
    pub cursor: u64,
    /// Playing, online, offline, then name (case-insensitive).
    pub friends: Vec<FriendEntry>,
    /// Requests to the caller.
    pub incoming: Vec<RequestEntry>,
    /// The caller's requests.
    pub outgoing: Vec<RequestEntry>,
}

/// `POST /seat/v1/friends` body.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FriendAdd {
    /// The name to ask (or whose request to accept).
    pub name: String,
}

/// `POST /seat/v1/friends` → 200.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FriendAdded {
    /// Registered case.
    pub name: String,
    /// One of [`FRIEND_ADDED_STATES`].
    pub state: String,
}

/// `PUT /seat/v1/privacy` body.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PrivacyAnswer {
    /// Accept or withdraw.
    pub accepted: bool,
    /// The version accepted (required when `accepted`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
}

/// One abuse report (§7).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    /// Never reused.
    pub id: i64,
    /// The reporter's name at filing.
    pub reporter: String,
    /// The reported name at filing.
    pub reported: String,
    /// When the reported profile was registered (Unix seconds).
    pub reported_created: u64,
    /// One of [`REPORT_REASONS`].
    pub reason: String,
    /// At most [`REPORT_DETAILS_MAX`] characters.
    pub details: String,
    /// Unix seconds.
    pub created: u64,
    /// One of [`REPORT_STATUSES`].
    pub status: String,
    /// When closed (Unix seconds); `null` while open.
    pub closed: Option<u64>,
    /// The owner's note; `null` while open.
    pub outcome: Option<String>,
}

/// `POST /seat/v1/reports` body (**[FI]** no `kind`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ReportFile {
    /// The gamertag reported.
    pub name: String,
    /// One of [`REPORT_REASONS`].
    pub reason: String,
    /// Free text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub details: Option<String>,
}

/// `GET /seat/v1/reports` → 200 (`report` null when none is open); `POST` → 201.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReportAnswer {
    /// The caller's open report.
    pub report: Option<Report>,
}

/// `status.privacy`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SeatPrivacy {
    /// The current policy version.
    pub version: String,
    /// `true`, except where an Identity Provider asks for consent (§14).
    pub enforced: bool,
}

/// `GET /seat/v1/status` → 200 (§8).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SeatStatus {
    /// UUIDv4 per process start.
    pub boot_id: String,
    /// The `name` setting.
    pub name: String,
    /// The server's UDP endpoint `host:port` (v1.5: `public_address`, else the host used with
    /// `udpPort`).
    pub lobby_endpoint: String,
    /// v1.5: the `capacity` setting.
    pub seats_total: u32,
    /// v1.5: seated game sessions.
    pub seated: u32,
    /// v1.5: queued game sessions.
    pub queued: u32,
    /// `"<game>-<kind>"` → open lobbies.
    pub lobbies: BTreeMap<String, u32>,
    /// The policy.
    pub privacy: SeatPrivacy,
    /// v1.5: the games served (SERVER.md §4.2).
    pub games: Vec<String>,
    /// v1.5: the engine's UDP port.
    pub udp_port: u16,
    /// v1.5: [`PROTOCOL`].
    pub protocol: u32,
    /// v1.5: from [`FEATURES`].
    pub features: Vec<String>,
    /// M1b: the server's recognition key (SERVER.md §3.1), standard padded base64 of the 32-byte
    /// Ed25519 public key; absent on an older server.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_key: Option<String>,
    /// The Identity Provider whose accounts play here (§14); absent on a server with its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub identity: Option<String>,
}

/// A game session (§10.2): `POST /seat/v1/sessions` → 201 (with `sessionKey`), `GET` → 200.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GameSession {
    /// The server's boot id.
    pub boot_id: String,
    /// 32 lower-case hex.
    pub session_id: String,
    /// The registered case.
    pub name: String,
    /// The `X-Fi-Game` id.
    pub game: String,
    /// One of [`SESSION_STATES`].
    pub state: String,
    /// 1-based, only while `queued`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position: Option<u32>,
    /// The `capacity` setting.
    pub seats_total: u32,
    /// `seatsTotal` − seated, never below 0.
    pub seats_free: u32,
    /// Sessions waiting.
    pub queued: u32,
    /// [`SESSION_HEARTBEAT_MS`] while seated, [`QUEUE_POLL_MS`] while queued.
    pub next_poll_ms: u64,
    /// Create only: 64 lower-case hex; the heartbeat's bearer and the game plane's `X-Fi-Session`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_key: Option<String>,
    /// The origin the game's requests go to (`{gameBase}/{original host}/{path}`).
    pub game_base: String,
    /// The server's UDP endpoint `host:port`.
    pub udp_endpoint: String,
    /// The name's XUID for `game` (decimal).
    pub xuid: String,
    /// The name's profile id for `game`.
    pub profile_id: String,
    /// The server's clock (a wire instant, RFC 3339; OD-254 M1).
    pub server_time: String,
}

impl std::fmt::Debug for GameSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GameSession")
            .field("boot_id", &self.boot_id)
            .field("session_id", &self.session_id)
            .field("name", &self.name)
            .field("game", &self.game)
            .field("state", &self.state)
            .field("position", &self.position)
            .field("seats_total", &self.seats_total)
            .field("seats_free", &self.seats_free)
            .field("next_poll_ms", &self.next_poll_ms)
            .field(
                "session_key",
                &self.session_key.as_ref().map(|_| "[REDACTED]"),
            )
            .finish_non_exhaustive()
    }
}

/// Whether `pin` is exactly [`PIN_LEN`] ASCII digits (the only rule on an incoming PIN, §3.2).
pub fn pin_format_ok(pin: &str) -> bool {
    pin.len() == PIN_LEN && pin.bytes().all(|b| b.is_ascii_digit())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn codes_are_bare_and_unique() {
        let mut seen = std::collections::HashSet::new();
        for c in SeatCode::ALL {
            assert!(!c.code().contains('.'), "{}", c.code());
            assert!(seen.insert(c.code()));
            assert_eq!(SeatCode::parse(c.code()), Some(c));
        }
        assert_eq!(SeatCode::RateLimited.status(), 429);
        assert_eq!(SeatCode::RequestInvalid.status(), 422);
    }

    #[test]
    fn secrets_are_redacted_and_bodies_strict() {
        let r: RegisterRequest =
            serde_json::from_value(json!({"name": "Rider", "pin": "482913"})).unwrap();
        assert!(!format!("{r:?}").contains("482913"));
        assert!(serde_json::from_value::<RegisterRequest>(json!({"name": "Rider"})).is_ok());
        assert!(
            serde_json::from_value::<RegisterRequest>(json!({"name": "R", "game": "fh2"})).is_err()
        );
        let p = PresenceSignIn {
            name: "Rider".into(),
            pin: "482913".into(),
        };
        assert!(!format!("{p:?}").contains("482913"));
        let j: LobbyPinJoin = serde_json::from_value(json!({"pin": "048291"})).unwrap();
        assert_eq!(j.pin.0, "048291");
        assert!(!format!("{j:?}").contains("048291"));
        assert!(
            serde_json::from_value::<ReportFile>(
                json!({"name": "X", "reason": "hate", "kind": "camera"})
            )
            .is_err()
        );
        assert!(pin_format_ok("123456") && !pin_format_ok("12345") && !pin_format_ok("12345a"));
    }

    #[test]
    fn report_nulls_are_sent() {
        let r = Report {
            id: 1,
            reporter: "A".into(),
            reported: "B".into(),
            reported_created: 1,
            reason: "hate".into(),
            details: String::new(),
            created: 2,
            status: "open".into(),
            closed: None,
            outcome: None,
        };
        let v = serde_json::to_value(&r).unwrap();
        assert!(v["closed"].is_null() && v.get("closed").is_some());
        let a = serde_json::to_value(ReportAnswer { report: None }).unwrap();
        assert_eq!(a, json!({"report": null}));
    }
}
