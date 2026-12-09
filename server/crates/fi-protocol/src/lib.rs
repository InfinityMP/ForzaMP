//! Wire contracts of the v1 client APIs (docs/contracts/ACCOUNTS.md, SAVES_API.md, PORTAL_API.md,
//! GAME_PLATFORM.md, and the platform v1 surfaces CORE_API.md, GATE_API.md, UNIVERSE_API.md,
//! MATCHMAKING_API.md, whose DTO modules the lanes fill).
//!
//! Request and response bodies, route paths, header names, and the error envelope with every
//! stable code and its HTTP status. The TypeScript mirror is `packages/contracts`
//! (`@forzamp/contracts`); tests/parity.rs keeps the two error tables equal and checks that
//! every `fi_saves::SaveError` code is listed here.
//!
//! OD-253 local-first (2026-11-20): [`seat`], [`registry`], [`lobby`], [`local`] and [`pool`] are
//! the VM's seat API, what stays of the VM registry, the VM lobbies, the local server and the lobby
//! data pool (SEAT_API.md, REGISTRY_API.md, LOBBY_API.md, LOCAL_SERVER.md). `accounts`, `saves`, `portal`, `dashboard`, `gate`, `game`, `core` and `matchmaking` describe
//! surfaces **retired at the OD-253 cutover**; the launcher's frozen Rust reference and the play
//! dashboard still read them. The modules of the deleted services (`crash`, `content`, `universe`,
//! `online_control`) were removed with them (OD-254 M2 S9).
//!
//! Conventions: camelCase fields; ids are UUID strings; XUIDs are decimal strings; digests are
//! lower-case hex; instants are RFC 3339 UTC with six fractional digits ([`instant`]). Request
//! bodies refuse unknown fields; clients must ignore unknown response fields.

pub mod accounts;
pub mod admin;
pub mod core;
pub mod dashboard;
pub mod error;
pub mod game;
pub mod gate;
pub mod headers;
pub mod instant;
pub mod lobby;
pub mod local;
pub mod matchmaking;
pub mod pool;
pub mod portal;
pub mod reference;
pub mod registry;
pub mod relay_watch;
pub mod routes;
pub mod saves;
pub mod seat;
pub mod server;
pub mod update;

pub use error::{ErrorBody, ErrorCode};
