// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-only; see LICENSE and NOTICE.
//! The Forza Horizon 3 game module (`game: "fh3"`; spec E-nerdcore, batch W5 part 1): FH3's
//! NerdCore codec ([`codec`]) and a world that accepts OpenConnection, answers it, and logs every
//! datagram it gets decoded ([`capture`]), so that the next live run doubles as a capture.
//!
//! A world is a free-roam lobby that, for now, owns no objects and runs no join (the join spec is
//! not written yet): the client connects, pings, and whatever else it sends is decoded into the
//! log. Public worlds name `activity: "freeroam"`, private ones none, as FM5's. The world runs no
//! car check: there is no FH3 catalog yet.

pub mod capture;
pub mod codec;
pub mod server;

#[cfg(test)]
mod e2e_tests;
#[cfg(test)]
mod join_tests;
#[cfg(test)]
mod tests;

use std::net::SocketAddr;

use serde_json::{Map, Value, json};

use crate::{
    control::proto::{CmdError, CmdResult},
    core::{
        Profile,
        fields::Obj,
        game::{Game, GameCtx, GameEvent, GameWorld, Notice, OpenInfo, Send},
    },
};
use server::Server;

pub const GAME_ID: &str = "fh3";
/// FH3's one activity so far.
pub const ACTIVITY: &str = "freeroam";
/// Seats per world: the game's `MAXIMUM_CONNECTIONS` (spec §1.4).
pub const MAX_PLAYERS: u8 = 12;

/// The FH3 module (no process-wide state, no process command).
#[derive(Debug, Default)]
pub struct Fh3;

impl Game for Fh3 {
    fn id(&self) -> &'static str {
        GAME_ID
    }

    fn max_players(&self) -> u8 {
        MAX_PLAYERS
    }

    fn open(&self, info: OpenInfo) -> Result<(Box<dyn GameWorld>, Vec<Notice>), CmdError> {
        let o = info.request;
        if info.max_players > MAX_PLAYERS {
            return Err(o.bad("maxPlayers"));
        }
        let activity = match (info.profile, o.has("activity")) {
            (Profile::Private, true) => return Err(o.bad("activity")),
            (Profile::Private, false) => None,
            (Profile::Public, _) => match o.str("activity")? {
                ACTIVITY => Some(ACTIVITY),
                _ => return Err(o.bad("activity")),
            },
        };
        let world = Fh3World {
            server: Server::new(
                info.admit.clone(),
                usize::from(info.max_players),
                info.profile == Profile::Private,
            ),
            activity,
            is_player: info.is_player,
            host_xuid: info.host_xuid,
        };
        Ok((Box::new(world), Vec::new()))
    }
}

/// One FH3 world's game side.
pub struct Fh3World {
    server: Server,
    /// A public world's activity (`None`: private).
    activity: Option<&'static str>,
    is_player: bool,
    host_xuid: u64,
}

impl Fh3World {
    fn flush(&mut self, out: &mut Vec<Send>) {
        out.append(&mut self.server.out);
    }
}

impl GameWorld for Fh3World {
    fn spec(&self) -> Value {
        json!({"activity": self.activity})
    }

    fn lobbies(&self) -> Vec<&'static str> {
        Vec::new()
    }

    fn command(&mut self, _op: &str, _request: Obj, _ctx: &mut GameCtx) -> Option<CmdResult> {
        None
    }

    fn receive(&mut self, data: &[u8], from: SocketAddr, now: u64, out: &mut Vec<Send>) {
        let from = crate::stun::plain_endpoint(from);
        // the hook's FH2 side channels have no FH3 counterpart yet
        if crate::stun::is_framed(data) {
            self.server.dropped += 1;
            capture::log_dropped("in", "framed", data.len());
            return;
        }
        self.server.receive(data, from, now);
        self.flush(out);
    }

    fn tick(&mut self, now: u64, out: &mut Vec<Send>) {
        self.server.tick(now);
        self.flush(out);
    }

    fn next_tick(&self, _profile: Profile, now: u64) -> Option<u64> {
        (!self.server.is_idle()).then_some(now + 100)
    }

    fn synced(&self) -> usize {
        self.server.synced()
    }

    fn handshaking(&self) -> usize {
        self.server.handshaking()
    }

    fn kick(&mut self, xuid: u64, _now: u64, out: &mut Vec<Send>) -> usize {
        let n = self.server.kick(xuid);
        self.flush(out);
        n
    }

    fn close_all(&mut self, out: &mut Vec<Send>) {
        self.server.close_all();
        self.flush(out);
    }

    fn state(&self) -> Map<String, Value> {
        let synced = self.server.synced();
        let xuids = self.server.xuids();
        let peers: Vec<String> = xuids.iter().map(u64::to_string).collect();
        let mut m = Map::new();
        m.insert("peers".into(), json!(peers));
        m.insert("lobbyPlayers".into(), json!(synced));
        m.insert("activity".into(), json!(ACTIVITY));
        m.insert("engines".into(), json!({ server::ENGINE: synced }));
        let host_in = self.is_player && xuids.contains(&self.host_xuid);
        m.insert("hostInWorld".into(), Value::Bool(host_in));
        m
    }

    fn dropped(&self) -> u64 {
        self.server.dropped
    }

    /// A free-roam world may become a private official world (spec §join.7).
    fn supports_private(&self) -> bool {
        self.activity == Some(ACTIVITY)
    }

    fn set_private(&mut self, out: &mut Vec<Send>) {
        if self.supports_private() {
            self.server.set_private();
            self.flush(out);
        }
    }

    fn occupants(&self, except: u64) -> usize {
        self.server.occupants(except)
    }

    fn take_events(&mut self) -> Vec<GameEvent> {
        std::mem::take(&mut self.server.events)
    }
}
