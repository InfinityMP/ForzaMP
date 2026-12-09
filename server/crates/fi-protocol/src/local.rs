//! The local server `fi-world`'s control surface (`/local/v1`, docs/contracts/LOCAL_SERVER.md §1-§2;
//! OD-253, CR-S117; superseded by OD-254, kept only while the 3.x C# parity tests read it). The
//! launch ticket v2's claims (§5, CR-S119) were deleted in OD-254 M2 S1. Mirror:
//! `packages/contracts/src/local.ts`. Routes: [`crate::routes::local`]. Pool rows: [`crate::pool`].

use serde::{Deserialize, Serialize};

/// The control protocol version (`X-Fi-Local-Proto`, the ready line's `proto`).
pub const PROTO: u32 = 1;
/// Environment variable: the control bearer (base64url of 32 random bytes).
pub const ENV_CONTROL_TOKEN: &str = "FI_WORLD_CONTROL_TOKEN";
/// Environment variable: `<kid>:<standard base64 Ed25519 public key>`, the per-run ticket key.
pub const ENV_TICKET_KEY: &str = "FI_WORLD_TICKET_KEY";
/// Exit: stopped.
pub const EXIT_STOPPED: i32 = 0;
/// Exit: bad arguments or environment.
pub const EXIT_BAD_ARGUMENTS: i32 = 2;
/// Exit: the port is busy.
pub const EXIT_PORT_BUSY: i32 = 3;
/// Exit: the World or the sidecar is unusable.
pub const EXIT_WORLD_UNUSABLE: i32 = 4;
/// Exit: game data missing.
pub const EXIT_GAME_DATA_MISSING: i32 = 5;
/// Exit: internal error.
pub const EXIT_INTERNAL: i32 = 70;
/// `stop` finishes within this many seconds.
pub const STOP_WITHIN_SECS: u64 = 2;
/// Most other members of a lobby (`LocalLobby.members`).
pub const MEMBERS_MAX: usize = 11;
/// Shortest lobby lease (seconds).
pub const LOBBY_LEASE_MIN_SECS: u32 = 30;
/// Longest lobby lease (seconds).
pub const LOBBY_LEASE_MAX_SECS: u32 = 120;
/// `LocalLobby.role` values.
pub const LOBBY_ROLES: [&str; 2] = ["host", "guest"];
/// Liveries kept per friend (LOCAL_SERVER.md §3a.4; CR-S122).
pub const KEPT_LIVERIES_MAX: usize = 30;
/// Tunes kept per friend, once the `tune` kind exists.
pub const KEPT_TUNES_MAX: usize = 30;
/// Bytes kept per friend, all items (64 MiB).
pub const KEPT_FRIEND_BYTES_MAX: u64 = 67_108_864;
/// Bytes kept per local profile, all friends (256 MiB).
pub const KEPT_TOTAL_BYTES_MAX: u64 = 268_435_456;
/// Bytes a kept row counts beyond its decoded blobs.
pub const KEPT_ROW_OVERHEAD: u64 = 256;
/// Origins in one `KeptPurge`.
pub const KEPT_PURGE_ORIGINS_MAX: usize = 200;

/// The one stdout line `fi-world` prints when it is usable.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ReadyLine {
    /// Always `ready`.
    pub event: String,
    /// The bound port (the OS's choice with `--port 0`).
    pub port: u16,
    /// The server's SemVer.
    pub version: String,
    /// [`PROTO`].
    pub proto: u32,
    /// The server's process id, so the launcher checks that the process on the port is its own
    /// child before it sends any secret (LOCAL_SERVER.md §1, §5a). Optional for parsers of the
    /// first form; `fi-world` always writes it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pid: Option<u32>,
}

/// A component's state on [`LocalHealth`]: the string `"ok"` or an object naming the problem.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum LocalComponentState {
    /// `"ok"`.
    Ok(String),
    /// `{unreadable: <code>}` or `{unusable: <reason>}`.
    Problem(std::collections::BTreeMap<String, String>),
}

/// `GET /local/v1/health` → 200.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalHealth {
    /// The server's SemVer.
    pub version: String,
    /// [`PROTO`].
    pub proto: u32,
    /// `fh2` | `fm5`.
    pub game: String,
    /// The World's snapshot.
    pub world: LocalComponentState,
    /// The sidecar.
    pub sidecar: LocalComponentState,
    /// `online` | `offline`.
    pub vm: String,
    /// The current lobby, while one is set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lobby: Option<LocalLobby>,
    /// The friends' kept rows (LOCAL_SERVER.md §3a).
    pub kept: KeptState,
}

/// `LocalHealth.kept`: the state of the friends' kept rows.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct KeptState {
    /// Friends with kept rows.
    pub friends: u32,
    /// Their bytes, counted as §3a.4 does.
    pub bytes: u64,
    /// Rows whose `validator_version` differs from `rules_version`.
    pub stale: u32,
    /// The running `fi_peerdata::RULES_VERSION`.
    pub rules_version: u32,
}

/// `PUT /local/v1/vm` body: the VM presence for forwards (SEAT_API.md §10.2).
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LocalVm {
    /// The VM's base URL.
    pub base: String,
    /// The VM presence token (`Authorization: Bearer`, SEAT_API.md §4.2).
    pub token: String,
    /// The launcher's own deadline for it (the VM ends a presence 90 s past its last use).
    pub expires_at: String,
    /// The player's profile id for the World's game (UUID; CR-S131).
    pub profile_id: String,
    /// The player's XUID for the World's game, decimal.
    pub xuid: String,
    /// The player's registered gamertag.
    pub gamertag: String,
}

impl std::fmt::Debug for LocalVm {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LocalVm")
            .field("base", &self.base)
            .field("token", &"[REDACTED]")
            .field("expires_at", &self.expires_at)
            .field("profile_id", &self.profile_id)
            .field("xuid", &self.xuid)
            .field("gamertag", &self.gamertag)
            .finish()
    }
}

/// One other member of the caller's lobby.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LocalMember {
    /// XUID, decimal.
    pub xuid: String,
    /// The member's profile id for the lobby's game (the key of its kept rows, §3a).
    pub profile_id: String,
    /// Registered case, exactly the VM roster's (a card must match it).
    pub gamertag: String,
    /// The member's Ed25519 public key (standard base64), from the VM roster.
    pub device_key: String,
}

/// `PUT /local/v1/lobby` body (and `LocalHealth.lobby`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LocalLobby {
    /// The lobby.
    pub lobby_id: String,
    /// One of [`LOBBY_ROLES`].
    pub role: String,
    /// The data pool runs.
    pub pool: bool,
    /// [`LOBBY_LEASE_MIN_SECS`]..=[`LOBBY_LEASE_MAX_SECS`]: without a renewing `PUT` the local
    /// server purges every guest row and forgets the lobby.
    pub lease_seconds: u32,
    /// The other members, at most [`MEMBERS_MAX`].
    pub members: Vec<LocalMember>,
}

/// One friend of the pushed list (`LocalFriends.items`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LocalFriend {
    /// The friend's profile id for this World's game (the kept rows' `origin`).
    pub profile_id: String,
    /// The friend's XUID for this World's game, decimal.
    pub xuid: String,
    /// Registered case.
    pub gamertag: String,
}

/// `PUT /local/v1/friends` body: the accepted friends of the last `GET /seat/v1/friends`
/// (at most [`crate::seat::FRIENDS_MAX`]).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LocalFriends {
    /// The VM boot epoch of that read.
    pub epoch: String,
    /// The list's `generatedAt` (wire instant).
    pub generated_at: String,
    /// The accepted friends.
    pub items: Vec<LocalFriend>,
}

/// `LOCAL.FRIENDS_STALE` details: the stored list's epoch and instant.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LocalFriendsStale {
    /// The stored epoch.
    pub epoch: String,
    /// The stored `generatedAt`.
    pub generated_at: String,
}

/// `POST /local/v1/kept/purge` body: 1 to [`KEPT_PURGE_ORIGINS_MAX`] profile ids.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct KeptPurge {
    /// The friends' profile ids (`origin`).
    pub origins: Vec<String>,
}

/// `POST /local/v1/kept/purge` → 200.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct KeptPurgeAnswer {
    /// Rows deleted.
    pub purged: u32,
}

/// `POST /local/v1/kept/revalidate` body: always `{}`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct KeptRevalidate {}

/// `POST /local/v1/kept/revalidate` → 200, once no stale row is left.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct KeptRevalidateAnswer {
    /// The running `fi_peerdata::RULES_VERSION`.
    pub rules_version: u32,
    /// Stale rows re-run through the validation.
    pub checked: u32,
    /// Of those, the rows deleted.
    pub dropped: u32,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn health_states_are_ok_or_an_object() {
        let h = json!({"version": "0.1.0", "proto": 1, "game": "fh2", "world": "ok",
            "sidecar": {"unusable": "schema"}, "vm": "offline",
            "kept": {"friends": 2, "bytes": 1024, "stale": 0, "rulesVersion": 1}});
        let health: LocalHealth = serde_json::from_value(h.clone()).unwrap();
        assert_eq!(health.world, LocalComponentState::Ok("ok".into()));
        assert_eq!(serde_json::to_value(&health).unwrap(), h);
    }

    #[test]
    fn kept_bodies_round_trip_and_refuse_unknown_fields() {
        let friends = json!({"epoch": "e1", "generatedAt": "2026-11-20T12:00:00.000000Z",
            "items": [{"profileId": "p2", "xuid": "2", "gamertag": "Pal"}]});
        let f: LocalFriends = serde_json::from_value(friends.clone()).unwrap();
        assert_eq!(serde_json::to_value(&f).unwrap(), friends);
        assert!(
            serde_json::from_value::<LocalFriend>(json!({"xuid": "2", "gamertag": "Pal"})).is_err()
        );
        let purge = json!({"origins": ["p2"]});
        let p: KeptPurge = serde_json::from_value(purge.clone()).unwrap();
        assert_eq!(serde_json::to_value(&p).unwrap(), purge);
        assert_eq!(
            serde_json::to_value(KeptRevalidate::default()).unwrap(),
            json!({})
        );
        assert!(serde_json::from_value::<KeptRevalidate>(json!({"x": 1})).is_err());
        assert_eq!(KEPT_FRIEND_BYTES_MAX, 64 * 1024 * 1024);
        assert_eq!(KEPT_TOTAL_BYTES_MAX, 256 * 1024 * 1024);
    }

    #[test]
    fn control_bodies_round_trip_and_redact() {
        let vm = json!({"base": "https://vm.test", "token": "v4.public.secret",
            "expiresAt": "2026-11-20T13:00:00.000000Z",
            "profileId": "0b6f3c1e-8f2a-4d5e-9c1b-2a3d4e5f6a7b", "xuid": "42",
            "gamertag": "Driver"});
        let v: LocalVm = serde_json::from_value(vm.clone()).unwrap();
        assert_eq!(serde_json::to_value(&v).unwrap(), vm);
        assert!(!format!("{v:?}").contains("secret"));
        let lobby = json!({"lobbyId": "l", "role": "guest", "pool": true, "leaseSeconds": 90,
            "members": [{"xuid": "1", "profileId": "p1", "gamertag": "Host",
                "deviceKey": "AAAA"}]});
        let l: LocalLobby = serde_json::from_value(lobby.clone()).unwrap();
        assert_eq!(serde_json::to_value(&l).unwrap(), lobby);
        let ready: ReadyLine =
            serde_json::from_str(r#"{"event":"ready","port":50123,"version":"0.1.0","proto":1}"#)
                .unwrap();
        assert_eq!(ready.proto, PROTO);
    }
}
