//! Official Lobbies as their host's agent drives them (LOBBY_API.md §7 "The agent";
//! WORLDS_OFFICIAL.md §4-§5, §11.4): open/change, announce (the agent's heartbeat: peers seat
//! reserved grants and release those who left, as a player host's heartbeat does), close, kick and
//! the group lobby a car meet's session opens. Every operation names the calling agent's `vmId`;
//! a lobby of another VM, or a player's, is `LOBBY.NOT_HOST`.
//!
//! An agent-opened lobby lives [`lb::LOBBY_TTL_SECS`] (45 s, matchmaking's `WORLD_TTL_SECS` for
//! official worlds) after its last `PUT` or announce, then ends `host_timeout`.

use super::{Hub, LobbyRefusal, LobbyState, Role, SEC, Who};
use fi_protocol::lobby as lb;
use fi_protocol::matchmaking::{Heartbeat, Punch};
use std::collections::{HashMap, HashSet};

/// The name prefix of a group session (`fh2inf-invite-<lobby, 32 hex>-<16 hex>`, at most 63
/// characters; MATCHMAKING_API.md §3.8): its service config and template are its game's
/// (`SessionProfile::invite`).
pub const INVITE_PREFIX: &str = "fh2inf-invite-";

/// The calling agent's host (from `FI_LOBBY_AGENTS`).
#[derive(Clone, Copy, Debug)]
pub struct AgentRef<'a> {
    /// Its `vmId`.
    pub vm_id: &'a str,
    /// Open lobbies at most (the safety ceiling); `None`: no lobby count limit.
    pub max_lobbies: Option<u32>,
    /// The engine's public endpoint, which every official lobby of the VM announces.
    pub endpoint: std::net::SocketAddr,
    /// The player whose PC it is, if it is one.
    pub owner: Option<&'a str>,
}

/// What `PUT /vm/v1/agent/lobbies/{id}` asks.
#[derive(Clone, Debug)]
pub struct AgentSettings {
    /// `fh2` | `fm5`.
    pub game: String,
    /// An official activity of the game.
    pub activity: String,
    /// Guests.
    pub seats: u32,
}

/// The MPSD session a car meet's game-mode session opened (the free-roam store makes its
/// document from this, MATCHMAKING_API.md §3.8 shape, owned by `members[0]`).
#[derive(Clone, Debug)]
pub struct GroupSession {
    /// The group lobby.
    pub lobby_id: String,
    /// The lobby's game.
    pub game: String,
    /// `scid`.
    pub scid: String,
    /// Template.
    pub template: String,
    /// Session name.
    pub name: String,
    /// `(xuid, gamertag)` of every invited player, the owner first.
    pub members: Vec<(String, String)>,
    /// When it was made (Unix ms).
    pub created_ms: i64,
}

/// The agent side of the hub.
#[derive(Debug, Default)]
pub struct OfficialState {
    /// Agent-opened lobbies → last `PUT`/announce (Unix ms).
    announced: HashMap<String, i64>,
    /// The engine endpoint of each agent-opened lobby.
    endpoints: HashMap<String, std::net::SocketAddr>,
    /// Group lobbies (never listed, never placed into).
    groups: HashSet<String>,
    /// Game-mode sessions by name.
    sessions: HashMap<String, GroupSession>,
    /// The server's own agent's `maxWorlds` ceiling as its last `PUT` named it (`None`: unknown, or no limit).
    max_lobbies: Option<u32>,
}

impl Hub {
    fn agent_lobby<'a>(
        &'a mut self,
        agent: &AgentRef<'_>,
        id: &str,
    ) -> Result<&'a mut LobbyState, LobbyRefusal> {
        let l = self.lobbies.get_mut(id).ok_or(LobbyRefusal::NotFound)?;
        if l.host.is_some() || l.official.as_deref() != Some(agent.vm_id) {
            return Err(LobbyRefusal::NotHost);
        }
        Ok(l)
    }

    fn agent_open_count(&self, vm_id: &str) -> usize {
        self.lobbies
            .values()
            .filter(|l| l.host.is_none() && l.official.as_deref() == Some(vm_id))
            .count()
    }

    fn agent_answer(
        &self,
        id: &str,
        grant_keys: &fi_auth::keys::SigningKeys,
        now: i64,
    ) -> Result<lb::LobbyAnnounced, LobbyRefusal> {
        let l = self.lobbies.get(id).ok_or(LobbyRefusal::NotFound)?;
        let punches: Vec<Punch> = Self::punches_of(l, grant_keys, now);
        Ok(lb::LobbyAnnounced {
            lobby: l.view(),
            code: String::new(),
            punches,
            // SEAT_API.md v1.5 §14: a spare promoted by `POST /seat/v1/lobbies` is private; the
            // agent keeps another spare and runs this one as a private session.
            private: l.private.is_some(),
            host_sync: None,
        })
    }

    /// `PUT /vm/v1/agent/lobbies/{id}`: opens (`true`) or changes (`false`) one Official Lobby of
    /// the agent's VM. Game and activity are fixed once open; `seats` may not go below the guests.
    pub fn agent_put(
        &mut self,
        agent: &AgentRef<'_>,
        id: &str,
        s: AgentSettings,
        grant_keys: &fi_auth::keys::SigningKeys,
        now: i64,
    ) -> Result<(lb::LobbyAnnounced, bool), LobbyRefusal> {
        let opened = if self.lobbies.contains_key(id) {
            let l = self.agent_lobby(agent, id)?;
            if l.game != s.game {
                return Err(LobbyRefusal::WorldMismatch("game"));
            }
            if l.activity != s.activity {
                return Err(LobbyRefusal::WorldMismatch("activity"));
            }
            if s.seats < l.players() {
                return Err(LobbyRefusal::Invalid("maxPlayers"));
            }
            // A private lobby keeps the capacity its leader chose (never above the engine's).
            l.seats = match l.private {
                Some(_) => l.seats.min(s.seats),
                None => s.seats,
            };
            l.heartbeat_ms = now;
            false
        } else {
            if let Some(max) = agent.max_lobbies
                && self.agent_open_count(agent.vm_id) >= max as usize
            {
                tracing::warn!(
                    vm_id = agent.vm_id,
                    max,
                    "an Official Lobbies host reached its maxWorlds safety ceiling"
                );
                return Err(LobbyRefusal::MaxWorlds);
            }
            self.official_upsert(id, agent.vm_id, &s.game, &s.activity, s.seats, now);
            if let Some(l) = self.lobbies.get_mut(id) {
                l.owner = agent.owner.map(str::to_owned);
            }
            true
        };
        self.official.announced.insert(id.to_owned(), now);
        if agent.owner.is_none() {
            self.official.max_lobbies = agent.max_lobbies;
        }
        self.official
            .endpoints
            .insert(id.to_owned(), agent.endpoint);
        Ok((self.agent_answer(id, grant_keys, now)?, opened))
    }

    /// `POST /vm/v1/agent/lobbies/{id}/announce`: `peers` seats listed reserved grants
    /// (`member_joined`) and releases seated guests missing from it (`member_left {left}`), as a
    /// player host's heartbeat; refreshes the TTL. A group lobby with no live seat left ends here
    /// (404, the agent closes it).
    pub fn agent_announce(
        &mut self,
        agent: &AgentRef<'_>,
        id: &str,
        hb: &Heartbeat,
        grant_keys: &fi_auth::keys::SigningKeys,
        now: i64,
    ) -> Result<lb::LobbyAnnounced, LobbyRefusal> {
        let l = self.agent_lobby(agent, id)?;
        l.heartbeat_ms = now;
        l.in_progress = hb.in_progress;
        let peers: HashSet<&str> = hb.peers.iter().map(String::as_str).collect();
        let mut joined: Vec<Who> = Vec::new();
        let mut left: Vec<String> = Vec::new();
        for m in &mut l.members {
            match (m.role, peers.contains(m.who.xuid.as_str())) {
                (Role::Reserved, true) => {
                    m.role = Role::Seated;
                    joined.push(m.who.clone());
                }
                (Role::Seated, false) => left.push(m.who.key.clone()),
                _ => {}
            }
        }
        let all_left = l.members.len() == left.len();
        let empty_group = all_left && self.official.groups.contains(id);
        for who in joined {
            self.member_event(id, "member_joined", &who, None, now);
        }
        for k in left {
            if !self.keep_seat(&k, now) {
                self.leave_seat(&k, "released", "left", now);
            }
        }
        if empty_group {
            self.agent_forget(id);
            self.end_lobby(id, "host_left", now);
            return Err(LobbyRefusal::NotFound);
        }
        self.official.announced.insert(id.to_owned(), now);
        self.agent_answer(id, grant_keys, now)
    }

    /// `DELETE /vm/v1/agent/lobbies/{id}` (idempotent; another VM's or a player's is `NOT_HOST`).
    pub fn agent_close(
        &mut self,
        agent: &AgentRef<'_>,
        id: &str,
        now: i64,
    ) -> Result<(), LobbyRefusal> {
        match self.agent_lobby(agent, id) {
            Ok(_) => {
                self.agent_forget(id);
                self.end_lobby(id, "host_left", now);
                Ok(())
            }
            Err(LobbyRefusal::NotFound) => Ok(()),
            Err(e) => Err(e),
        }
    }

    /// `POST …/moderation {action: "kick", xuid}`: as a host's kick (the guest's grant is revoked
    /// and shows `kicked` on the punches for 60 s, the guest gets `kicked`, the others
    /// `member_left {kicked}`, the name is barred from the lobby for its life).
    pub fn agent_kick(
        &mut self,
        agent: &AgentRef<'_>,
        id: &str,
        xuid: &str,
        grant_keys: &fi_auth::keys::SigningKeys,
        now: i64,
    ) -> Result<(), LobbyRefusal> {
        let l = self.agent_lobby(agent, id)?;
        let Some(m) = l.members.iter().find(|m| m.who.xuid == xuid).cloned() else {
            return Err(LobbyRefusal::NotFound);
        };
        l.barred.insert(m.who.key.clone());
        if let Some(mut relay) = Self::sign_for(l, &m, grant_keys, now) {
            // A kicked punch carries no FIUP key (LOBBY_API.md §5).
            relay.udp_proof = None;
            l.kicked.push(super::Kicked {
                grant_id: m.grant_id.clone(),
                xuid: m.who.xuid.clone(),
                relay,
                until_ms: now + super::KICKED_SHOW_SECS * SEC,
            });
        }
        self.push(
            &m.who.key,
            "kicked",
            serde_json::json!({"lobbyId": id}),
            now,
        );
        self.leave_seat(&m.who.key, "kicked", "kicked", now);
        Ok(())
    }

    /// `POST …/game-sessions`: a session started in a `carmeet` lobby opens a group lobby of the
    /// VM (activity `kind`, seats = the players, at least 2) for exactly `xuids` (each a guest
    /// of `id`), moves their seats there (fresh reserved grants: their next seat read answers
    /// it; the car meet seat ends `released`), and records the MPSD session they go to, owned by
    /// `xuids[0]`. Answers the group lobby id and the session.
    pub fn agent_game_session(
        &mut self,
        agent: &AgentRef<'_>,
        id: &str,
        kind: &str,
        xuids: &[String],
        grant_keys: &fi_auth::keys::SigningKeys,
        now: i64,
    ) -> Result<(String, GroupSession), LobbyRefusal> {
        let l = self.agent_lobby(agent, id)?;
        if l.activity != "carmeet" {
            return Err(LobbyRefusal::Invalid("kind"));
        }
        let game = l.game.clone();
        let mut moving: Vec<Who> = Vec::with_capacity(xuids.len());
        for x in xuids {
            let m = l
                .members
                .iter()
                .find(|m| &m.who.xuid == x)
                .ok_or(LobbyRefusal::Invalid("xuids"))?;
            moving.push(m.who.clone());
        }
        if let Some(max) = agent.max_lobbies
            && self.agent_open_count(agent.vm_id) >= max as usize
        {
            return Err(LobbyRefusal::MaxWorlds);
        }
        let group = uuid::Uuid::new_v4();
        let group_id = group.hyphenated().to_string();
        let max = fi_domain::GameRules::of(&game).max_players;
        let seats = u32::try_from(moving.len())
            .unwrap_or(max)
            .clamp(lb::SEATS_MIN, max);
        self.official_upsert(&group_id, agent.vm_id, &game, kind, seats, now);
        self.official.groups.insert(group_id.clone());
        self.official.announced.insert(group_id.clone(), now);
        self.official
            .endpoints
            .insert(group_id.clone(), agent.endpoint);
        for who in &moving {
            // `seat` leaves the car meet seat (`released`) and reserves a fresh grant here.
            self.seat(&group_id, who.clone(), grant_keys, now)
                .ok_or(LobbyRefusal::Internal)?;
        }
        let random = uuid::Uuid::new_v4().simple().to_string();
        let name = format!("{INVITE_PREFIX}{}-{}", group.simple(), &random[..16]);
        let invite = crate::freeroam::doc::SessionProfile::of(&game).invite;
        let session = GroupSession {
            lobby_id: group_id.clone(),
            game,
            scid: invite.scid.to_owned(),
            template: invite.template.to_owned(),
            name: name.clone(),
            members: moving
                .iter()
                .map(|w| (w.xuid.clone(), w.gamertag.clone()))
                .collect(),
            created_ms: now,
        };
        self.official.sessions.insert(name, session.clone());
        Ok((group_id, session))
    }

    /// The game-mode session `name` a car meet opened (the free-roam store's input).
    pub fn group_session(&self, name: &str) -> Option<&GroupSession> {
        self.official.sessions.get(name)
    }

    /// Whether `id` is a group lobby (never listed or placed into).
    pub fn is_group(&self, id: &str) -> bool {
        self.official.groups.contains(id)
    }

    /// The engine endpoint an agent-opened lobby announces (the free-roam documents' address).
    pub fn official_endpoint(&self, id: &str) -> Option<std::net::SocketAddr> {
        self.official.endpoints.get(id).copied()
    }

    pub(super) fn agent_forget(&mut self, id: &str) {
        self.official.announced.remove(id);
        self.official.endpoints.remove(id);
        self.official.groups.remove(id);
        self.official.sessions.retain(|_, s| s.lobby_id != id);
    }

    /// Ends agent-opened lobbies without a `PUT` or announce for [`lb::LOBBY_TTL_SECS`].
    pub(super) fn official_tick(&mut self, now: i64) {
        let ttl = i64::try_from(lb::LOBBY_TTL_SECS).unwrap_or(45) * SEC;
        let stale: Vec<String> = self
            .official
            .announced
            .iter()
            .filter(|(_, at)| now > **at + ttl)
            .map(|(id, _)| id.clone())
            .collect();
        for id in stale {
            self.agent_forget(&id);
            self.end_lobby(&id, "host_timeout", now);
        }
        // a lobby that ended some other way leaves no agent state behind
        let lobbies = &self.lobbies;
        let gone: Vec<String> = self
            .official
            .announced
            .keys()
            .filter(|id| !lobbies.contains_key(*id))
            .cloned()
            .collect();
        for id in gone {
            self.agent_forget(&id);
        }
    }
}

impl Hub {
    /// Whether the server's engine runs as many lobbies as its agent may open (`max_lobbies`, both kinds;
    /// SEAT_API.md v1.5 §14). Unknown before the agent's first `PUT`.
    pub(super) fn at_lobby_limit(&self) -> bool {
        self.official.max_lobbies.is_some_and(|max| {
            let players = self.lobbies.values().filter(|l| l.owner.is_some()).count();
            self.official.announced.len() >= max as usize + players
        })
    }
}

impl OfficialState {
    /// Whether `id` is a group lobby.
    pub(super) fn groups_has(&self, id: &str) -> bool {
        self.groups.contains(id)
    }
}
