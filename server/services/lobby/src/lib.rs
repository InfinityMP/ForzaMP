//! fi-lobby: the VM's HTTPS service of OD-253 local-first (SERVER_PLAN.md §1, §2.1-§2.5).
//!
//! | Module | What |
//! | --- | --- |
//! | [`clock`] | The service's only clock ([`clock::FakeClock`] drives the 30 s join clock in tests) |
//! | [`config`] | `FI_LOBBY_*` settings and the key files |
//! | [`error`] | The error envelope of every refusal |
//! | [`grant`] | Relay grant claims v2: Ed25519 over `fi-relay-grant-v1\n` ‖ claims (fi-relay's form) |
//! | [`handout`] | R1's `internal/handout` check and answer (code only, not mounted) |
//! | [`game`] | The game plane's side: the caller of a game request, free roam in process, friends' presence |
//! | [`hub`] | Memory: presences, game sessions' seats and queue, the friends cursor, event rings, lobbies, requests, seats, buckets |
//! | [`network`] | UDP routing hints of `POST /vm/v1/seat/network` (memory only, redacted) |
//! | [`relays`] | `FI_LOBBY_RELAYS` and a hosted lobby's relay choice |
//! | [`routes`] | The seat API (`/seat/v1`, `/privacy`, `/ping`; SEAT_API.md) and the `/vm/v1` lobby routes (LOBBY_API.md) |
//! | [`serve`] | The accept loop: connection caps, header and body read deadlines (SEAT_API.md §1) |
//! | [`seat`] | The privacy policy (built-in EN + pt-BR, or `FI_LOBBY_PRIVACY_FILE`) |
//!
//! Persistent: `registry.sqlite` (fi-registry; game session keys as hashes since v5) only. Memory, lost on restart: everything else;
//! the seat status and every lobby answer carry the process's boot id so clients notice a restart.
//!
//! Logs carry name keys, XUIDs, report ids and other ids only: never an address, an ip_hash, a
//! PIN, a token, a session key, a hash, an invite code or a report's text.

pub mod clock;
pub mod config;
pub mod error;
pub mod freeroam;
pub mod game;
pub mod grant;
pub mod handout;
pub mod hub;
pub mod network;
pub mod relays;
pub mod routes;
pub mod seat;
pub mod serve;

pub use routes::{App, router};
