//! What stays of the VM registry contract (`/vm/v1`, docs/contracts/REGISTRY_API.md §2, §3.5, §7;
//! OD-253): names, XUIDs and profile ids, the PIN hash and lockout constants, the lobby event
//! stream, the relay grant keys and the R1 PIN handout. The registry's routes, the VM session,
//! friends and presence moved to [`crate::seat`] (SEAT_API.md, CR-S148). Mirror:
//! `packages/contracts/src/registry.ts`. Routes: [`crate::routes::vm`].
//!
//! Every DTO that carries a PIN redacts it in `Debug`.

use serde::{Deserialize, Serialize};

/// Shortest name (REGISTRY_API.md §2.1).
pub const NAME_MIN: usize = 1;
/// Longest name: 15, what the game shows (REGISTRY_API.md §2.1; review fix 7).
pub const NAME_MAX: usize = 15;
/// Names nobody may register, compared in ASCII lower case.
pub const RESERVED_NAMES: [&str; 10] = [
    "azimuth",
    "player",
    "forzamp",
    "infinity",
    "admin",
    "moderator",
    "host",
    "guest",
    "official",
    "lobby",
];
/// A PIN is exactly this many ASCII digits.
pub const PIN_LEN: usize = 6;
/// `NAME_INVALID.rule` values.
pub const NAME_RULES: [&str; 3] = ["length", "charset", "first_letter"];
/// `PIN_INVALID.rule` values.
pub const PIN_RULES: [&str; 3] = ["format", "repeated", "sequence"];
/// The games a name plays (REGISTRY_API.md §2.2).
pub const GAMES: [&str; 3] = ["fh2", "fm5", "fh3"];
/// The first XUID the registry mints (CR-S113); above every production XUID.
pub const REGISTRY_FLOOR: u64 = 2_535_200_000_000_001;

/// Argon2id memory cost (KiB), `fi_auth::password`'s.
pub const ARGON2_M_KIB: u32 = 19_456;
/// Argon2id passes.
pub const ARGON2_T: u32 = 2;
/// Argon2id lanes.
pub const ARGON2_P: u32 = 1;
/// Salt length (bytes, OS RNG).
pub const ARGON2_SALT_BYTES: usize = 16;
/// Concurrent hashes on the VM.
pub const ARGON2_PERMITS: usize = 4;
/// Consecutive wrong PINs before a lock.
pub const LOCK_AFTER_FAILURES: u32 = 5;
/// The first lock (seconds); each further lock doubles.
pub const LOCK_FIRST_SECS: u64 = 900;
/// The longest lock (seconds).
pub const LOCK_MAX_SECS: u64 = 86_400;
/// Wrong PINs per ip_hash per hour, across names.
pub const IP_FAILURES_PER_HOUR: u32 = 20;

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
/// Bytes of the PIN pepper and of the ip_hash key.
pub const PEPPER_BYTES: usize = 32;
/// IPv6 addresses are keyed by this prefix (bits).
pub const IPV6_PREFIX_BITS: u8 = 48;
/// Wrong PINs for one name, all addresses, per rolling hour before the name's backoff.
pub const NAME_FAILURES_PER_HOUR: u32 = 20;
/// ip_hashes of correct verifies remembered per name (exempt from the name backoff).
pub const KNOWN_IP_HASHES: usize = 8;
/// The name backoff's first window (seconds).
pub const BACKOFF_FIRST_SECS: u64 = 60;
/// The name backoff's longest window (seconds).
pub const BACKOFF_MAX_SECS: u64 = 3_600;
/// Wrong PINs VM-wide per rolling hour before "known addresses only".
pub const GLOBAL_FAILURES_PER_HOUR: u32 = 300;
/// Registrations VM-wide per hour.
pub const GLOBAL_REGISTRATIONS_PER_HOUR: u32 = 200;
/// Argon2 verifies (sign-in, self delete, seat session) VM-wide per hour that did not end in a
/// correct PIN: wrong PINs and unknown names (SEAT_API.md §9.2; a correct PIN releases its run).
pub const GLOBAL_VERIFIES_PER_HOUR: u32 = 6_000;
/// Friend requests VM-wide per hour.
pub const GLOBAL_FRIEND_WRITES_PER_HOUR: u32 = 2_000;
/// `ForzaMPPin.state` values (CR-S114).
pub const PIN_HANDOUT_STATES: [&str; 2] = ["unclaimed", "claimed"];
/// The notebook's handout signature header (REGISTRY_API.md §7).
pub const HANDOUT_HEADER: &str = "FI-Handout";
/// The first line of the handout's signed message.
pub const HANDOUT_PREFIX: &[u8] = b"fi-handout-v1\n";

/// Whether `name` passes the name rule (`None`) or which rule it breaks.
pub fn name_rule(name: &str) -> Option<&'static str> {
    if !(NAME_MIN..=NAME_MAX).contains(&name.len()) {
        return Some("length");
    }
    if !name.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return Some("charset");
    }
    if !name.as_bytes()[0].is_ascii_alphabetic() {
        return Some("first_letter");
    }
    None
}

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

/// Whether `name` is reserved (ASCII case-insensitive).
pub fn is_reserved(name: &str) -> bool {
    RESERVED_NAMES.iter().any(|r| r.eq_ignore_ascii_case(name))
}

/// Whether `pin` passes the PIN rule (`None`) or which rule it breaks.
pub fn pin_rule(pin: &str) -> Option<&'static str> {
    let b = pin.as_bytes();
    if b.len() != PIN_LEN || !b.iter().all(u8::is_ascii_digit) {
        return Some("format");
    }
    if b.iter().all(|&d| d == b[0]) {
        return Some("repeated");
    }
    let up = b.windows(2).all(|w| w[1] == w[0] + 1);
    let down = b.windows(2).all(|w| w[0] == w[1] + 1);
    if up || down {
        return Some("sequence");
    }
    None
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

/// `POST /vm/v1/internal/handout` body (notebook → VM, signed; CR-S114).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HandoutRequest {
    /// The imported profile's FH2 XUID, decimal.
    pub xuid: String,
    /// Present only to name a profile imported without a name (`needsName`, CR-S133): the
    /// gamertag the player picked at R1's PIN card.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gamertag: Option<String>,
}

/// `POST /vm/v1/internal/handout` → 200.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HandoutAnswer {
    /// Registered case; `""` while `needs_name`.
    pub gamertag: String,
    /// The profile was imported without a name (its name was reserved, CR-S133): R1's PIN card
    /// asks for a new one and sends it back in `HandoutRequest.gamertag`.
    #[serde(default)]
    pub needs_name: bool,
    /// The minted PIN.
    pub pin: String,
    /// The first view.
    pub viewed_at: String,
}

impl std::fmt::Debug for HandoutAnswer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HandoutAnswer")
            .field("gamertag", &self.gamertag)
            .field("needs_name", &self.needs_name)
            .field("pin", &"[REDACTED]")
            .field("viewed_at", &self.viewed_at)
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn name_and_pin_rules() {
        assert_eq!(name_rule("Azimuth7"), None);
        assert_eq!(name_rule(""), Some("length"));
        assert_eq!(name_rule(&"a".repeat(16)), Some("length"));
        assert_eq!(name_rule(&"a".repeat(15)), None);
        assert_eq!(name_rule("a_b"), Some("charset"));
        assert_eq!(name_rule("7up"), Some("first_letter"));
        assert!(account_name_ok("7up_the-Road_16c") && account_name_ok("Admin"));
        assert!(!account_name_ok("") && !account_name_ok(&"a".repeat(17)));
        assert!(!account_name_ok("a b") && !account_name_ok("a#1"));
        assert!(is_reserved("ADMIN") && !is_reserved("Admin2"));
        assert_eq!(pin_rule("482913"), None);
        for bad in ["12345", "1234567", "12a456", "１２３４５６"] {
            assert_eq!(pin_rule(bad), Some("format"), "{bad}");
        }
        assert_eq!(pin_rule("777777"), Some("repeated"));
        for run in ["012345", "123456", "456789", "987654", "543210"] {
            assert_eq!(pin_rule(run), Some("sequence"), "{run}");
        }
        assert_eq!(pin_rule("123457"), None);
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
