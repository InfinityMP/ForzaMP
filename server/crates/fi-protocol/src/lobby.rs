//! DTOs of lobbies on the VM (`/vm/v1`, docs/contracts/LOBBY_API.md; OD-253, CR-S116): hosted
//! and official lobbies, invite codes, join requests on the VM's 30 s clock, grants with relay
//! grant claims v2, seats, members and the official list. Written beside [`crate::matchmaking`],
//! which it replaces at the OD-253 cutover (the rename map, CR-S121); the shapes it keeps (ports,
//! network hints, punches, the relay grant envelope) are re-used from there. Mirror:
//! `packages/contracts/src/lobby.ts`. Routes: [`crate::routes::vm`].

use serde::{Deserialize, Serialize};

use crate::matchmaking::{
    AnnouncePort, ModEntry, NetworkCandidate, Punch, RelayGrant, RelayGrantHost, RelayGrantRelay,
    RelayLatencies,
};

/// `Lobby.kind` values.
pub const LOBBY_KINDS: [&str; 2] = ["hosted", "official"];
/// Fewest seats, a player host included.
pub const SEATS_MIN: u32 = 2;
/// The host's heartbeat (seconds).
pub const HEARTBEAT_EVERY_SECS: u64 = 15;
/// A lobby without a heartbeat for this long ends `host_timeout` (seconds).
pub const LOBBY_TTL_SECS: u64 = 45;
/// A join request's life on the VM's clock (seconds, Q14).
pub const REQUEST_TTL_SECS: i64 = 30;
/// Pending requests per lobby.
pub const PENDING_MAX: usize = 8;
/// A guest reads its seat at least this often while in a lobby (seconds).
pub const GUEST_POLL_SECS: u64 = 20;
/// Without a successful seat read for this long, a guest ends the lobby (seconds).
pub const GUEST_GRACE_SECS: u64 = 60;
/// Wrong invite codes VM-wide per hour.
pub const CODE_GUESSES_GLOBAL_PER_HOUR: u32 = 500;
/// Decimal digits of an invite code.
pub const CODE_DIGITS: usize = 8;
/// A grant's claims live at most this long (seconds).
pub const GRANT_TTL_SECS: i64 = 60;
/// A network routing hint lives this long after the request that gave it (LOBBY_API.md §5).
pub const NETWORK_HINT_TTL_SECS: i64 = 30;
/// The relay grant claims version of `/vm/v1` grants.
pub const GRANT_CLAIMS_VERSION: u32 = 2;
/// `JoinRequestState.state` values.
pub const REQUEST_STATES: [&str; 5] = ["pending", "accepted", "declined", "expired", "withdrawn"];
/// `JoinRequestState.reason` values (declined).
pub const DECLINE_REASONS: [&str; 4] = ["host", "timeout", "full", "lobby_ended"];
/// `LobbySeat.state` values.
pub const SEAT_STATES: [&str; 3] = ["reserved", "seated", "hosting"];
/// `LobbySeatEnded.reason` values.
pub const SEAT_ENDS: [&str; 4] = ["expired", "released", "kicked", "lobby_ended"];
/// `LobbyMember.role` values.
pub const MEMBER_ROLES: [&str; 3] = ["host", "seated", "reserved"];
/// The free-roam hosts the local server forwards (LOBBY_API.md §8): `smartmatch` is FH3's name
/// of SmartMatch, answered as `momatch` for a game whose session profile names it.
pub const FREEROAM_HOSTS: [&str; 5] = [
    "gameserverds",
    "gameserverms",
    "sessiondirectory",
    "momatch",
    "smartmatch",
];

/// Whether `code` is a well-formed invite code (8 digits, an optional hyphen after the fourth).
pub fn normalize_code(code: &str) -> Option<String> {
    let digits: String = match code.len() {
        8 => code.to_owned(),
        9 if code.as_bytes()[4] == b'-' => format!("{}{}", &code[..4], &code[5..]),
        _ => return None,
    };
    digits.bytes().all(|b| b.is_ascii_digit()).then_some(digits)
}

/// `POST /vm/v1/lobbies` body.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LobbyCreate {
    /// Client-minted UUIDv4, stable for the lobby's life.
    pub lobby_id: String,
    /// [`SEATS_MIN`] to the game's own `maxPlayers` (FH2 12, FM5 16), the host included.
    pub seats: u32,
    /// 1 to 48 characters.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The host's UDP port (MATCHMAKING_API.md §2.5, UDP_SOCKET_PROOF.md §5).
    pub endpoint: AnnouncePort,
    /// The host's NAT test (MATCHMAKING_API.md §5b).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nat: Option<String>,
    /// The host's measured relay round trips.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relays: Option<RelayLatencies>,
    /// `relay`: always through the relay (OD-146).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transport: Option<String>,
    /// The host's mod set (display and car-state sync only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mods: Option<Vec<ModEntry>>,
}

/// `PUT /vm/v1/lobbies/{lobbyId}` body (every 15 s).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LobbyHeartbeat {
    /// XUIDs in the engine now.
    pub peers: Vec<String>,
    /// A changed port or LAN addresses.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub endpoint: Option<AnnouncePort>,
    /// What the lobby runs now (absent: unchanged).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub activity: Option<String>,
    /// The host's game is not in the lobby; absent means `false`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub host_away: bool,
    /// New seat count (never below the players).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seats: Option<u32>,
    /// New name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

/// A lobby as its host, members and the host's friends see it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Lobby {
    /// The lobby.
    pub lobby_id: String,
    /// One of [`LOBBY_KINDS`].
    pub kind: String,
    /// `fh2` | `fm5`.
    pub game: String,
    /// Its name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// `hosted`: the host's XUID.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_xuid: Option<String>,
    /// `hosted`: the host's name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_gamertag: Option<String>,
    /// `official`: the host's `vmId`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub official: Option<String>,
    /// Seat count.
    pub seats: u32,
    /// Players now (host, seated, reserved).
    pub players: u32,
    /// The data pool runs (hosted FH2 only).
    pub pool: bool,
    /// What it runs now.
    pub activity: String,
    /// When it opened.
    pub created_at: String,
}

/// `POST /vm/v1/lobbies` → 201.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HostedLobby {
    /// The lobby.
    pub lobby: Lobby,
    /// Its invite code (8 digits).
    pub code: String,
}

/// `PUT /vm/v1/lobbies/{lobbyId}` → 200.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LobbyAnnounced {
    /// The lobby.
    pub lobby: Lobby,
    /// Its invite code.
    pub code: String,
    /// Same as `GET /vm/v1/punches`.
    pub punches: Vec<Punch>,
    /// An Official Lobby that is a promoted private spare (LOBBY_API.md §7 "Agent answers");
    /// always false for a hosted lobby.
    #[serde(default)]
    pub private: bool,
    /// The host's car-state sync ids (MATCHMAKING_API.md §5f); omitted when empty.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_sync: Option<Vec<u8>>,
}

/// `POST /vm/v1/lobbies/{lobbyId}/code` → 200.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LobbyCode {
    /// The new code.
    pub code: String,
}

/// `POST /vm/v1/lobbies/requests` body.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct JoinByCode {
    /// 8 digits, an optional hyphen ([`normalize_code`]).
    pub code: String,
}

/// `POST /vm/v1/requests/{requestId}` body (host).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct JoinDecision {
    /// Accept (true) or decline.
    pub accept: bool,
}

/// A join request as the guest sees it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JoinRequestState {
    /// The request.
    pub request_id: String,
    /// The lobby.
    pub lobby_id: String,
    /// One of [`REQUEST_STATES`].
    pub state: String,
    /// The VM's deadline.
    pub expires_at: String,
    /// `declined`: one of [`DECLINE_REASONS`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// `accepted`: the seat.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grant: Option<LobbyGrant>,
}

/// A reserved seat with its relay grant.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LobbyGrant {
    /// Grant id.
    pub id: String,
    /// The lobby.
    pub lobby_id: String,
    /// At most [`GRANT_TTL_SECS`] away (renewable up to `holdUntil`).
    pub expires_at: String,
    /// The latest a renew keeps the seat.
    pub hold_until: String,
    /// What the hook presents to the relay (claims v2).
    pub relay: RelayGrant,
    /// `direct` | `relay`.
    pub transport: String,
    /// The data pool runs in this lobby.
    pub pool: bool,
    /// The FIUP header's 8-byte host field for this lobby, decimal (the lobby's host tag: an
    /// official lobby's `official_host_tag`, a player lobby's host XUID); opaque to the client.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_xuid: Option<String>,
}

/// Relay grant claims v2 (LOBBY_API.md §5; canonical JSON in this field order; Unix seconds).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LobbyGrantClaims {
    /// [`GRANT_CLAIMS_VERSION`].
    pub v: u32,
    /// Signing key id.
    pub kid: String,
    /// Grant id.
    pub grant: String,
    /// The lobby id (the claim keeps its v1 name, Q-L9).
    pub world: String,
    /// The joiner's `profileId` for the lobby's game (UUID; both client verifiers require it).
    pub sub: String,
    /// Joiner's XUID, decimal.
    pub xuid: String,
    /// Exactly one of `{xuid}` / `{official}`.
    pub host: RelayGrantHost,
    /// `joiner` | `host`.
    pub role: String,
    /// The data pool runs; the Lobby Engine drops 0x3E96 when false. Required.
    pub pool: bool,
    /// Issued at.
    pub iat: i64,
    /// Expires at (`exp - iat` at most [`GRANT_TTL_SECS`]).
    pub exp: i64,
    /// The relay both sides meet at; omitted when none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relay: Option<RelayGrantRelay>,
    /// Car-state sync ids, read leniently as in v1 (MATCHMAKING_API.md §5f).
    #[serde(
        default,
        skip_serializing_if = "crate::matchmaking::sync_is_empty",
        deserialize_with = "crate::matchmaking::lenient_sync"
    )]
    pub sync: Option<Vec<u8>>,
}

/// The caller's live seat, or the lobby it hosts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LobbySeat {
    /// One of [`SEAT_STATES`].
    pub state: String,
    /// The lobby.
    pub lobby_id: String,
    /// The lobby as the caller sees it.
    pub lobby: Lobby,
    /// Reserved and seated.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grant_id: Option<String>,
    /// Reserved: when it lapses without a renew.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<String>,
    /// Reserved: the latest a renew reaches.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hold_until: Option<String>,
    /// Reserved and seated: the fresh relay grant.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relay: Option<RelayGrant>,
    /// Reserved and seated: `direct` | `relay`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transport: Option<String>,
    /// Reserved and seated: the FIUP header's host field for this lobby ([`LobbyGrant::host_xuid`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_xuid: Option<String>,
}

/// How the caller's last seat ended.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LobbySeatEnded {
    /// The lobby.
    pub lobby_id: String,
    /// The grant.
    pub grant_id: String,
    /// When.
    pub at: String,
    /// One of [`SEAT_ENDS`].
    pub reason: String,
}

/// `POST /vm/v1/seat/renew` body (optional; no body or `{}`: unchanged). CR-S130.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LobbySeatRenew {
    /// `direct` | `relay`: this seat's transport from now on (the joiner's hook moved paths).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transport: Option<String>,
}

/// `GET /vm/v1/seat`, `POST /vm/v1/seat/renew` → 200.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LobbySeatAnswer {
    /// The VM's boot epoch: a change means the lobby ended (LOBBY_API.md §1).
    pub epoch: String,
    /// The live seat (`null`: none).
    pub seat: Option<LobbySeat>,
    /// The last seat, when it ended within 5 minutes and none is live.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended: Option<LobbySeatEnded>,
    /// When it was read.
    pub generated_at: String,
}

/// `POST /vm/v1/seat/network` → 200 (MATCHMAKING_API.md §4b's answer with `lobbyId`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LobbySeatNetwork {
    /// Exact grant of the request.
    pub grant_id: String,
    /// Its lobby.
    pub lobby_id: String,
    /// Exact accepted request revision.
    pub revision: u32,
    /// Host destinations, at most 1 public and 4 LAN.
    pub candidates: Vec<NetworkCandidate>,
    /// Server clock at generation.
    pub generated_at: String,
    /// Conservative deadline for these hints.
    pub expires_at: String,
}

/// One member as the roster shows it (never an address).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LobbyMember {
    /// XUID, decimal.
    pub xuid: String,
    /// The member's profile id for the lobby's game (becomes `LocalMember.profile_id`).
    pub profile_id: String,
    /// Registered case.
    pub gamertag: String,
    /// One of [`MEMBER_ROLES`].
    pub role: String,
    /// `none` | `friends` | `outgoing` | `incoming` | `self`.
    pub friend: String,
    /// Host: when it opened; seated/reserved: when the seat was issued.
    pub since: String,
    /// The member launcher's Ed25519 public key (standard base64; pool signatures).
    pub device_key: String,
    /// The member's declared mod set (`[]`: none).
    #[serde(default)]
    pub mods: Vec<ModEntry>,
}

/// `GET /vm/v1/lobbies/{lobbyId}/members` → 200.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LobbyMembers {
    /// The lobby.
    pub lobby_id: String,
    /// Host, then seated by arrival, then reserved by issue.
    pub items: Vec<LobbyMember>,
    /// When it was read.
    pub generated_at: String,
}

/// One Official Lobby of the list.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OfficialLobby {
    /// The lobby.
    pub lobby_id: String,
    /// `fh2` | `fm5`.
    pub game: String,
    /// What it runs.
    pub activity: String,
    /// Guests now.
    pub players: u32,
    /// Guest seats.
    pub max_players: u32,
    /// The host's `vmId`.
    pub official: String,
    /// Past the point newcomers may join.
    pub in_progress: bool,
}

/// `GET /vm/v1/official` → 200.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OfficialLobbyList {
    /// Open Official Lobbies of the caller's game.
    pub items: Vec<OfficialLobby>,
    /// When it was read.
    pub generated_at: String,
}

/// `PUT /vm/v1/agent/lobbies/{lobbyId}` body: `OfficialWorldSettings` without `pool`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OfficialLobbySettings {
    /// One of the VM's games; fixed once open.
    pub game: String,
    /// Official activity; absent: `freeroam`; fixed once open.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub activity: Option<String>,
    /// Guests, 2-12.
    pub max_players: u8,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn codes_normalize() {
        assert_eq!(normalize_code("12345678").as_deref(), Some("12345678"));
        assert_eq!(normalize_code("1234-5678").as_deref(), Some("12345678"));
        for bad in [
            "1234567",
            "123-45678",
            "1234 5678",
            "12345678a",
            "abcd-efgh",
        ] {
            assert_eq!(normalize_code(bad), None, "{bad}");
        }
    }

    #[test]
    fn claims_v2_round_trip_and_refuse_v1_fields() {
        let c = json!({"v": 2, "kid": "g1", "grant": "g", "world": "l",
            "sub": "0b6f4f0e-6b52-4a77-9a5b-5c1f0b0e8f11", "xuid": "1001", "host": {"xuid": "1002"},
            "role": "joiner", "pool": true, "iat": 10, "exp": 70});
        let claims: LobbyGrantClaims = serde_json::from_value(c.clone()).unwrap();
        assert_eq!(serde_json::to_value(&claims).unwrap(), c);
        assert_eq!(
            serde_json::to_string(&claims).unwrap(),
            r#"{"v":2,"kid":"g1","grant":"g","world":"l","sub":"0b6f4f0e-6b52-4a77-9a5b-5c1f0b0e8f11","xuid":"1001","host":{"xuid":"1002"},"role":"joiner","pool":true,"iat":10,"exp":70}"#
        );
        for (k, v) in [("tier", json!("free")), ("voiceBlockedUntil", json!(1))] {
            let mut bad = c.clone();
            bad[k] = v;
            assert!(
                serde_json::from_value::<LobbyGrantClaims>(bad).is_err(),
                "{k}"
            );
        }
        let mut no_pool = c;
        no_pool.as_object_mut().unwrap().remove("pool");
        assert!(serde_json::from_value::<LobbyGrantClaims>(no_pool).is_err());
    }

    #[test]
    fn create_and_request_shapes() {
        let body = json!({"lobbyId": "5f1c1d0e-0000-4000-8000-000000000001", "seats": 8,
            "name": "Sunday drive", "endpoint": {"port": 5101}});
        let create: LobbyCreate = serde_json::from_value(body.clone()).unwrap();
        assert_eq!(serde_json::to_value(&create).unwrap(), body);
        let mut extra = body;
        extra["audience"] = json!("everyone");
        assert!(serde_json::from_value::<LobbyCreate>(extra).is_err());
        let state = json!({"requestId": "r", "lobbyId": "l", "state": "declined",
            "expiresAt": "2026-11-20T12:00:30.000000Z", "reason": "timeout"});
        let s: JoinRequestState = serde_json::from_value(state.clone()).unwrap();
        assert_eq!(serde_json::to_value(&s).unwrap(), state);
    }
}
