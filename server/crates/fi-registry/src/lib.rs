//! The VM registry's store (docs/contracts/REGISTRY_API.md §2, §3.5, §7 and SEAT_API.md; OD-253,
//! CR-S112..S115, CR-S148..S152).
//!
//! What the VM keeps about a player, and nothing else: the name in its registered case, one XUID
//! and one profile id per game, the peppered Argon2id hash of the PIN, the keyed hash of the last
//! IP and up to 8 "known" ones, a ban flag, failure counters and locks, created and last-seen
//! instants, the accepted privacy version, the friend edges and the abuse reports. One SQLite file (`registry.sqlite`), WAL, forward migrations by
//! `user_version`. Presences, seat sessions, lobbies and events live in fi-lobby's memory.
//!
//! | Module | What |
//! | --- | --- |
//! | [`secrets`] | The PIN pepper ring and the ip_hash key: VM-held files, never logged |
//! | [`pin`] | `Argon2id(HMAC-SHA-256(pepper, pin))`, the equal-work verify of an unknown name, PIN minting |
//! | [`limits`] | Sliding-window counters of the memory buckets (SEAT_API.md §13, LOBBY_API.md) |
//! | [`Registry`] | Names, XUIDs, locks and backoff, bans, retired ids, consent, friends, self delete, owner operations |
//! | [`AccountSignIn`] | Profiles whose account lives at an Identity Provider |
//! | [`report`] | Abuse reports (SEAT_API.md §7): one open per profile, kept 90 days |
//! | [`handout`] | R1's sealed PIN handout (`pin_handout`, XChaCha20-Poly1305 under the VM-only handout key) |
//! | [`seed`] | The one-time import of production's names and friendships (§7) |
//!
//! Clock-free: every call takes `now` (Unix milliseconds). The Argon2 work is never done under
//! the store: [`Registry::verify_gate`] answers the stored hash, the caller verifies off the lock
//! ([`pin::verify`]) and reports back with [`Registry::verify_wrong`] or [`Registry::verify_ok`].
//! Nothing here logs; no `Debug` prints a PIN, a hash, a key or an ip_hash.

pub mod game_session;
pub mod handout;
mod identity;
pub mod limits;
pub mod pin;
pub mod report;
pub mod secrets;
pub mod seed;
mod store;

pub use identity::AccountSignIn;
pub use store::{
    Attempt, BanRow, ClaimNameError, FriendAdded, FriendError, FriendRow, FriendState, GameId,
    LockScope, Profile, RegisterError, Registry, Relation, SCHEMA_VERSION, StoreError,
    VerifyRefusal,
};

use std::net::IpAddr;

/// The unique key of a name: its ASCII lower case (REGISTRY_API.md §2.1).
pub fn name_key(name: &str) -> String {
    name.to_ascii_lowercase()
}

/// `ip_hash` (REGISTRY_API.md §1, §3.5): `HMAC-SHA-256(key, prefix)` as lower-case hex. IPv4 is
/// the whole address, IPv6 its /48, an IPv4-mapped IPv6 address counts as the IPv4 address. The
/// address itself is never stored or logged; only this value is.
pub fn ip_hash(key: &secrets::IpHashKey, ip: IpAddr) -> String {
    let prefix: Vec<u8> = match ip {
        IpAddr::V4(v4) => [b"4:".as_slice(), &v4.octets()].concat(),
        IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => [b"4:".as_slice(), &v4.octets()].concat(),
            None => {
                let bytes = v6.octets();
                let keep = usize::from(fi_protocol::registry::IPV6_PREFIX_BITS / 8);
                [b"6:".as_slice(), &bytes[..keep]].concat()
            }
        },
    };
    fi_auth::hex(&fi_auth::hmac_sha256(key.expose(), &prefix))
}
