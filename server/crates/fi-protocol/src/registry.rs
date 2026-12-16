//! What stays of the VM registry contract (`/vm/v1`, docs/contracts/REGISTRY_API.md §2; OD-253):
//! XUIDs and profile ids, the lobby event stream and the relay grant keys. Accounts, the VM session,
//! friends and presence are [`crate::seat`]'s (SEAT_API.md). Routes: [`crate::routes::vm`].

use serde::{Deserialize, Serialize};

/// The games a name plays (REGISTRY_API.md §2.2).
pub const GAMES: [&str; 3] = ["fh2", "fm5", "fh3"];
/// The first XUID the registry mints (CR-S113); above every production XUID.
pub const REGISTRY_FLOOR: u64 = 2_535_200_000_000_001;

/// Long-poll wait of `/vm/v1/events` (seconds).
pub const EVENTS_WAIT_SECS: u64 = 25;
/// Events kept per name.
pub const EVENTS_RING: usize = 256;

/// `Event.type` values: lobby events only (SEAT_API.md §10.2; friends use `/seat/v1/friends`).
pub const EVENT_TYPES: [&str; 8] = [
    "join_request",
    "join_answer",
    "join_withdrawn",
    "member_joined",
    "member_left",
    "kicked",
    "lobby_ended",
    "official_placed",
];
/// `LobbyEndedEventData.reason` values.
pub const LOBBY_END_REASONS: [&str; 3] = ["host_left", "host_timeout", "banned"];
/// `MemberEventData.reason` values (`member_left`).
pub const MEMBER_LEFT_REASONS: [&str; 3] = ["left", "kicked", "timeout"];
/// Every `/vm/v1` request body (bytes), but the free-roam forward's.
pub const BODY_MAX_BYTES: usize = 16 * 1024;
/// The free-roam forward's body (bytes; LOBBY_API.md §8).
pub const FREEROAM_BODY_MAX_BYTES: usize = 256 * 1024;
/// Bytes of a device key (Ed25519 public key; `X-Fi-Device-Key`, SEAT_API.md §10.2).
pub const DEVICE_KEY_BYTES: usize = 32;
/// IPv6 addresses are keyed by this prefix (bits).
pub const IPV6_PREFIX_BITS: u8 = 48;

/// The longest gamertag of an account at an Identity Provider.
pub const ACCOUNT_NAME_MAX: usize = 16;

/// Whether `name` can be a gamertag of an Identity Provider: the provider's own rule decides, this
/// only bounds what the server stores, logs and hands to the games (which show 15 characters).
pub fn account_name_ok(name: &str) -> bool {
    (1..=ACCOUNT_NAME_MAX).contains(&name.len())
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// `GET /vm/v1/keys` → 200 (LOBBY_API.md §5, CR-S135): the relay grant verify keys.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VmKeys {
    /// `kid:hex` (lower-case hex of the 32-byte Ed25519 public key), current first.
    pub grant_keys: Vec<String>,
}

/// One game's identity of a name (REGISTRY_API.md §2.2).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VmProfile {
    /// One of [`GAMES`].
    pub game: String,
    /// UUIDv4, stable; the relay grant's `sub` and the launcher's `ProfileId`.
    pub profile_id: String,
    /// Decimal XUID, stable.
    pub xuid: String,
}

/// One event of the lobby stream (`GET /vm/v1/events`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Event {
    /// The VM's boot id (SEAT_API.md §10.2: the field keeps its name).
    pub epoch: String,
    /// Per name within the boot id, from 1.
    pub seq: u64,
    /// One of [`EVENT_TYPES`] (clients ignore others).
    #[serde(rename = "type")]
    pub kind: String,
    /// When it happened.
    pub at: String,
    /// The type's data object.
    pub data: serde_json::Value,
}

/// `GET /vm/v1/events` → 200.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EventPage {
    /// The VM's boot epoch.
    pub epoch: String,
    /// Newer than `after`, oldest first.
    pub events: Vec<Event>,
    /// The last `seq` returned (or `after`).
    pub next: u64,
    /// `epoch` absent or different, or `after` outside the ring: re-read the seat.
    pub resync: bool,
}

/// `join_request` data (to the host; LOBBY_API.md §4).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JoinRequestEventData {
    /// The request.
    pub request_id: String,
    /// The host's lobby.
    pub lobby_id: String,
    /// The guest.
    pub xuid: String,
    /// The guest's name.
    pub gamertag: String,
    /// Asked with the invite code (not a friend).
    pub via_code: bool,
    /// The VM's deadline (created + 30 s).
    pub expires_at: String,
}

/// `join_answer` data (to the guest).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JoinAnswerEventData {
    /// The request.
    pub request_id: String,
    /// The lobby.
    pub lobby_id: String,
    /// Accepted.
    pub accepted: bool,
    /// Declined: `host`, `timeout`, `full`, `lobby_ended`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// Accepted: the seat.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grant: Option<crate::lobby::LobbyGrant>,
}

/// `join_withdrawn` data (to the host; LOBBY_API.md §4): the guest withdrew a pending request.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JoinWithdrawnEventData {
    /// The request.
    pub request_id: String,
    /// The host's lobby.
    pub lobby_id: String,
    /// The guest.
    pub xuid: String,
}

/// `member_joined`, `member_left` data.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MemberEventData {
    /// The lobby.
    pub lobby_id: String,
    /// The member.
    pub xuid: String,
    /// The member's profile id for the lobby's game.
    pub profile_id: String,
    /// The member's name.
    pub gamertag: String,
    /// `member_joined`: the member's device key (standard base64 Ed25519 public key).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_key: Option<String>,
    /// `member_left`: one of [`MEMBER_LEFT_REASONS`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// `kicked` data.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LobbyEventData {
    /// The lobby.
    pub lobby_id: String,
}

/// `lobby_ended` data.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LobbyEndedEventData {
    /// The lobby.
    pub lobby_id: String,
    /// One of [`LOBBY_END_REASONS`].
    pub reason: String,
}

/// `official_placed` data (LOBBY_API.md §7.1).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OfficialPlacedEventData {
    /// The Official Lobby the caller was placed in.
    pub lobby_id: String,
    /// Its official grant (`pool: false`).
    pub grant: crate::lobby::LobbyGrant,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn gamertags_are_the_providers() {
        assert!(account_name_ok("7up_the-Road_16c") && account_name_ok("Admin"));
        assert!(!account_name_ok("") && !account_name_ok(&"a".repeat(17)));
        assert!(!account_name_ok("a b") && !account_name_ok("a#1"));
        const { assert!(REGISTRY_FLOOR > 2_535_000_000_000_000) };
    }

    #[test]
    fn events_round_trip() {
        let page = json!({"epoch": "e1", "events": [{"epoch": "e1", "seq": 3, "type": "join_request",
            "at": "2026-11-20T12:00:00.000000Z",
            "data": {"requestId": "r", "lobbyId": "l", "xuid": "1", "gamertag": "G",
                "viaCode": true, "expiresAt": "2026-11-20T12:00:30.000000Z"}}],
            "next": 3, "resync": false});
        let p: EventPage = serde_json::from_value(page.clone()).unwrap();
        assert_eq!(serde_json::to_value(&p).unwrap(), page);
        let data: JoinRequestEventData = serde_json::from_value(p.events[0].data.clone()).unwrap();
        assert!(data.via_code);
        assert!(
            !EVENT_TYPES
                .iter()
                .any(|t| t.starts_with("friend_") || *t == "session_replaced")
        );
    }
}
