//! `forzamp-server` (OD-254; docs/contracts/SERVER.md): one executable, one data folder, one TCP
//! and one UDP port. The library holds everything so the private tests drive the same code.
//!
//! | Module | What |
//! | --- | --- |
//! | [`cli`] | Roles and the `host` flags (SERVER.md §5, §13) |
//! | [`host`] | The start order, the console, the `ready` line, the stop (SERVER.md §6) |
//! | [`data`] | The data folder, `server.lock`, keys, the management token, `run.json` (SERVER.md §3) |
//! | [`settings`] | `server.toml` (SERVER.md §5) |
//! | [`gamedata`] | Game data from the host's install (SERVER.md §4) |
//! | [`engine`] | The Lobby Engine child role (SERVER.md §8, §8a "M1") |
//! | [`lan`] | LAN discovery (SERVER.md §11) |
//! | [`upnp`] | UPnP for the server's port (SERVER.md §7.1) |
//! | [`admin`] | The owner CLI (SERVER.md §10) |
//! | [`check`] | `check`: local binds and UPnP (SERVER.md §7, §10) |
//! | [`admin_api`] | The management API `/admin/v1` (ADMIN_API.md) |
//! | [`tasks`] | The periodic tasks: retention, expiry, checkpoints, the daily backup (DESIGN.md §7.5) |
//! | [`backup`], [`zipfile`] | `backup` / `restore` and the management API's archives (DESIGN.md §7.6) |
//! | [`logs`] | The one log emit point and its ring (SERVER.md §14) |
//! | [`announce`] | The listing in a Beholder directory |
//! | [`manage`] | The owner operations both share |
//! | [`game`] | The game plane `/{host}/{path}` over the shared game store (SERVER.md §9) |
//!
//! Logs carry ids only: never a PIN, token, session key, key, address or payload.

pub mod admin;
pub mod admin_api;
pub mod announce;
pub mod backup;
pub mod check;
pub mod cli;
pub mod config;
pub mod data;
pub mod engine;
pub mod game;
pub mod gamedata;
pub mod host;
pub mod lan;
pub mod logs;
pub mod manage;
pub mod private_host;
pub mod settings;
pub mod tasks;
pub mod upnp;
pub mod zipfile;

use std::sync::Arc;

/// The state every handler of the server gets.
#[derive(Clone)]
pub struct Node {
    /// The seat service (identity, friends, game sessions, lobbies).
    pub lobby: fi_lobby::App,
    /// The game plane.
    pub game: Arc<game::GamePlane>,
}

/// The server's SemVer (the ready line, `--version`).
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// The whole router on the one TCP port (SERVER.md §2): the seat service's named surfaces, and
/// the game plane as the fallback for `/{host}/{path}`.
pub fn router(node: Node) -> axum::Router {
    game::purge_on_erase(&node);
    let game = axum::Router::new()
        .fallback(game::serve)
        .with_state(node.clone());
    fi_lobby::router(node.lobby).fallback_service(game)
}

/// What `forzamp-server` serves (SERVER.md §2): [`router`] plus the management API
/// (`/admin/v1`, ADMIN_API.md), every request answering 503 `SHUTTING_DOWN` while the server
/// drains (SERVER.md §8).
pub fn serve_router(node: Node, admin: Arc<admin_api::Admin>) -> axum::Router {
    game::purge_on_erase(&node);
    let game = axum::Router::new()
        .fallback(game::serve)
        .with_state(node.clone());
    fi_lobby::router(node.lobby)
        .merge(admin_api::router(admin.clone()))
        .fallback_service(game)
        .layer(axum::middleware::from_fn_with_state(
            admin,
            admin_api::drain_gate,
        ))
}
