//! Relay grant claims v2 (LOBBY_API.md §5): the canonical JSON of
//! [`fi_protocol::lobby::LobbyGrantClaims`] (its field order, Unix seconds), signed with Ed25519
//! over `"fi-relay-grant-v1\n"` ‖ claims by the current key of the VM's grant ring, exactly the
//! envelope `fi_auth::relay_grant` signs for v1 and `fi_relay::grant` verifies (the prefix, the
//! `kid:base64(seed)` ring and the wire form [`RelayGrant`] are unchanged). `exp - iat ≤ 60`.

use ed25519_dalek::{Signature, Signer, VerifyingKey};
use fi_auth::b64;
use fi_auth::keys::SigningKeys;
use fi_protocol::lobby::{GRANT_CLAIMS_VERSION, GRANT_TTL_SECS, LobbyGrantClaims};
use fi_protocol::matchmaking::{RELAY_GRANT_PREFIX, RelayGrant, RelayGrantHost};

/// Accepted clock difference for `iat` in the future.
pub const SKEW_SECS: i64 = 30;

/// Why a grant could not be signed or was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GrantError {
    /// Claims out of bounds (lifetime, role, sub, host).
    Bounds,
    /// Malformed, unknown key, bad signature, wrong version or lifetime.
    Invalid,
    /// Past `exp`.
    Expired,
}

fn claims_ok(c: &LobbyGrantClaims) -> bool {
    c.v == GRANT_CLAIMS_VERSION
        && c.exp > c.iat
        && c.exp - c.iat <= GRANT_TTL_SECS
        && matches!(c.role.as_str(), "joiner" | "host")
        && uuid::Uuid::parse_str(&c.sub).is_ok()
        && match &c.host {
            RelayGrantHost::Xuid(x) => !x.is_empty() && x.bytes().all(|b| b.is_ascii_digit()),
            RelayGrantHost::Official(v) => !v.is_empty(),
        }
}

/// The FIUP header host field of a lobby, decimal (SEAT_API.md §15.4 `hostXuid`): a player
/// host's XUID, or the official host tag of the VM (DEDICATED_SERVER.md §6.3; the engine's
/// `fiup::official_host_tag`, kept equal by a test in `fi-lobby-tests`).
pub fn host_field(host_xuid: Option<&str>, official: Option<&str>) -> Option<String> {
    match (host_xuid, official) {
        (Some(x), _) => Some(x.to_owned()),
        (None, Some(vm)) => Some(official_host_tag(vm).to_string()),
        (None, None) => None,
    }
}

/// `0x8000000000000000 | first 8 bytes, big endian, of SHA-256("fi-official-host-v1\n" ‖ vmId)`.
pub fn official_host_tag(vm_id: &str) -> u64 {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    h.update(b"fi-official-host-v1\n");
    h.update(vm_id.as_bytes());
    let d = h.finalize();
    let mut first = [0u8; 8];
    first.copy_from_slice(&d[..8]);
    u64::from_be_bytes(first) | 0x8000_0000_0000_0000
}

/// Signs `claims` (its `kid` and `v` are set) into the wire form.
pub fn sign(keys: &SigningKeys, mut claims: LobbyGrantClaims) -> Result<RelayGrant, GrantError> {
    let (kid, key) = keys.current();
    claims.kid = kid.to_owned();
    claims.v = GRANT_CLAIMS_VERSION;
    if !claims_ok(&claims) {
        return Err(GrantError::Bounds);
    }
    let bytes = serde_json::to_vec(&claims).map_err(|_| GrantError::Bounds)?;
    let mut message = RELAY_GRANT_PREFIX.to_vec();
    message.extend_from_slice(&bytes);
    let signature = key.sign(&message);
    Ok(RelayGrant {
        claims: b64::std_encode(&bytes),
        signature: b64::std_encode(&signature.to_bytes()),
        udp_proof: None,
    })
}

/// Verifies a v2 grant with `(kid, public key)` pairs at `now` (Unix seconds); refuses any other
/// version, an unknown claim and a missing `pool`.
pub fn verify(
    keys: &[(String, [u8; 32])],
    grant: &RelayGrant,
    now: i64,
) -> Result<LobbyGrantClaims, GrantError> {
    let bytes = b64::std_decode(&grant.claims).ok_or(GrantError::Invalid)?;
    let signature: [u8; 64] = b64::std_decode(&grant.signature)
        .and_then(|s| s.try_into().ok())
        .ok_or(GrantError::Invalid)?;
    let unverified: serde_json::Value =
        serde_json::from_slice(&bytes).map_err(|_| GrantError::Invalid)?;
    let kid = unverified
        .get("kid")
        .and_then(|k| k.as_str())
        .ok_or(GrantError::Invalid)?;
    let key = keys
        .iter()
        .find(|(k, _)| k == kid)
        .and_then(|(_, b)| VerifyingKey::from_bytes(b).ok())
        .ok_or(GrantError::Invalid)?;
    let mut message = RELAY_GRANT_PREFIX.to_vec();
    message.extend_from_slice(&bytes);
    key.verify_strict(&message, &Signature::from_bytes(&signature))
        .map_err(|_| GrantError::Invalid)?;
    let claims: LobbyGrantClaims =
        serde_json::from_slice(&bytes).map_err(|_| GrantError::Invalid)?;
    if !claims_ok(&claims) || claims.iat > now + SKEW_SECS {
        return Err(GrantError::Invalid);
    }
    if claims.exp <= now {
        return Err(GrantError::Expired);
    }
    Ok(claims)
}
