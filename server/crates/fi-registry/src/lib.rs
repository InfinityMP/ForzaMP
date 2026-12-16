//! The server's registry (docs/contracts/SEAT_API.md, REGISTRY_API.md §2): what it keeps about a
//! player, and nothing else. The account is the Identity Provider's; here are its id and gamertag, one
//! XUID and one profile id per game, the keyed hash of the last IP, a ban flag, first and last sign-in
//! instants, the friendships the provider named and the abuse reports. One SQLite file
//! (`registry.sqlite`), WAL, forward migrations by `user_version`. Presences, lobbies and events live
//! in fi-lobby's memory.
//!
//! | Module | What |
//! | --- | --- |
//! | [`secrets`] | The ip_hash key: a file on the server, never logged |
//! | [`limits`] | Sliding-window counters of the memory buckets (SEAT_API.md §13, LOBBY_API.md) |
//! | [`Registry`] | Players, XUIDs, bans, retired ids, friends, self delete, owner operations |
//! | [`AccountSignIn`] | A player signed in with their account |
//! | [`report`] | Abuse reports (SEAT_API.md §7): one open per profile, kept 90 days |
//!
//! Clock-free: every call takes `now` (Unix milliseconds). Nothing here logs; no `Debug` prints a key
//! or an ip_hash.

pub mod game_session;
mod identity;
pub mod limits;
pub mod report;
pub mod secrets;
mod store;

pub use identity::AccountSignIn;
pub use store::{
    BanRow, FriendRow, GameId, Profile, Registry, Relation, SCHEMA_VERSION, SignInError, StoreError,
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
