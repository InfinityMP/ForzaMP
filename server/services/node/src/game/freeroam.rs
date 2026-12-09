//! The free-roam hosts (`gameserverds`, `gameserverms`, `sessiondirectory`, `momatch`), answered
//! in process by the lobby hub's memory (SERVER.md §9 "Dispatch"; LOBBY_API.md §8's handlers,
//! called through [`fi_lobby::App::game_freeroam`]): no forward any more. The client address is
//! used only for the same-network check and then dropped; it is never logged.

use super::GameRequest;
use crate::Node;
use axum::response::{IntoResponse, Response};
use std::net::IpAddr;

/// `{path}` as the hub reads it: the path the game sent, with its leading `/` (no query).
pub fn hub_path(path: &str) -> String {
    format!("/{}", path.trim_start_matches('/'))
}

/// Answers one free-roam request: the hub's answer, or the seat service's own refusal.
pub fn answer(node: &Node, req: &GameRequest<'_>, client_ip: Option<IpAddr>) -> Response {
    let method = req.method.as_str().to_ascii_uppercase();
    match node.lobby.game_freeroam(
        req.caller,
        req.host,
        &method,
        &hub_path(req.path),
        req.body,
        client_ip,
    ) {
        Ok(r) => r,
        Err(e) => e.into_response(),
    }
}
