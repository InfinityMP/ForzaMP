//! PIN hashing (REGISTRY_API.md §3.5): `pin_hash = Argon2id(HMAC-SHA-256(pepper, pin_ascii),
//! salt)` with `fi_auth::password`'s parameters (m = 19,456 KiB, t = 2, p = 1, 16-byte OS salt, PHC
//! string), stored with the pepper's id. Every function here is CPU-heavy on purpose: callers run
//! it on `spawn_blocking` behind the service's permits, never under the store's lock.
//!
//! [`verify_unknown`] spends the same work as [`verify`] and always answers `false`, so the time of
//! a verify of a name nobody holds matches a wrong PIN (the contract claims no equalization, since
//! `names/{name}` reveals existence; the work is spent anyway so the answer time is not a second
//! oracle and the cost to a guesser is the same).

use crate::secrets::Peppers;
use fi_auth::password;

/// A stored PIN hash: the PHC string and the pepper it was made under.
#[derive(Clone, PartialEq, Eq)]
pub struct StoredPin {
    /// `$argon2id$v=19$m=19456,t=2,p=1$<salt>$<hash>`.
    pub phc: String,
    /// The pepper's id.
    pub pepper_id: u8,
}

impl std::fmt::Debug for StoredPin {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StoredPin")
            .field("phc", &"[REDACTED]")
            .field("pepper_id", &self.pepper_id)
            .finish()
    }
}

/// The PIN could not be hashed (the OS random source failed).
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("the PIN could not be hashed")]
pub struct HashError;

fn peppered(pepper: &[u8], pin: &str) -> String {
    fi_auth::hex(&fi_auth::hmac_sha256(pepper, pin.as_bytes()))
}

/// Hashes `pin` under the current pepper.
pub fn hash(peppers: &Peppers, pin: &str) -> Result<StoredPin, HashError> {
    let (id, pepper) = peppers.current();
    let phc = password::hash(&peppered(pepper, pin)).map_err(|_| HashError)?;
    Ok(StoredPin { phc, pepper_id: id })
}

/// Whether `pin` matches `stored`. A row whose pepper is no longer in the ring spends the same
/// work and never matches (the name then needs an owner reset).
pub fn verify(peppers: &Peppers, pin: &str, stored: &StoredPin) -> bool {
    match peppers.get(stored.pepper_id) {
        Some(pepper) => password::verify(&peppered(pepper, pin), &stored.phc),
        None => verify_unknown(peppers, pin),
    }
}

/// The work of [`verify`] for a name without a row; always `false`.
pub fn verify_unknown(peppers: &Peppers, pin: &str) -> bool {
    let (_, pepper) = peppers.current();
    password::verify_unknown(&peppered(pepper, pin))
}

/// Whether a row hashed under `pepper_id` should be re-hashed (an older pepper of the ring).
pub fn needs_rehash(peppers: &Peppers, pepper_id: u8) -> bool {
    peppers.current().0 != pepper_id
}

/// A random PIN that passes the registration rule (the seed's minted PINs, §7).
pub fn mint() -> Result<String, fi_auth::RandomUnavailable> {
    loop {
        let bytes = fi_auth::random_bytes::<8>()?;
        // 10^6 divides 2^64 unevenly; reject the tail so every PIN is equally likely.
        let n = u64::from_le_bytes(bytes);
        const LIMIT: u64 = u64::MAX - (u64::MAX % 1_000_000);
        if n >= LIMIT {
            continue;
        }
        let pin = format!("{:06}", n % 1_000_000);
        if fi_protocol::registry::pin_rule(&pin).is_none() {
            return Ok(pin);
        }
    }
}
