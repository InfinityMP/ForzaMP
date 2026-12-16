//! Private lobbies on their creator's PC: which PCs may run one, whose they are, and how a player
//! gets there.
//!
//! A PC registers under its player's game session and is then one more agent's host with a `vmId`
//! of its own. Its lobbies carry that player as their **owner**: until one is made private nobody
//! else sees it, is placed in it or may join it.

use super::{Hub, SEC};
use crate::config::is_private_source;
use crate::routes::agent::{AgentHost, AgentOwner};
use fi_link::relay::{Grant, Hosts};
use fi_link::wire::{Id, Key};
use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};

/// A registration not refreshed for this long ends.
const KEEP_SECS: i64 = 90;
/// Lobbies a PC runs: the private one and the next spare.
const LOBBIES_MAX: u32 = 2;
/// Signed calls a PC may make in a second.
const CALLS_PER_SEC: u32 = 10;

/// What a PC registers with.
#[derive(Clone)]
pub struct HostAsk {
    /// The server is open to the internet ([`Settings::open_to_internet`]).
    ///
    /// [`Settings::open_to_internet`]: crate::config::Settings::open_to_internet
    pub public_server: bool,
    /// Its agent's Ed25519 key.
    pub key: [u8; 32],
    /// Its engine's loopback port.
    pub engine_port: u16,
    /// Its public socket's local port.
    pub port: u16,
    /// Its private addresses.
    pub lan: Vec<IpAddr>,
    /// Where the request came from (memory only, never logged).
    pub ip: IpAddr,
}

struct PlayerHost {
    ask: HostAsk,
    session: String,
    name: String,
    game: String,
    id: Id,
    tunnel: Key,
    seen_ms: i64,
    /// The second counted and its calls.
    calls: (i64, u32),
}

/// The PCs registered, by `vmId`, and their public addresses as the relay sees them.
#[derive(Default)]
pub(super) struct PlayerHosts {
    by_vm: HashMap<String, PlayerHost>,
    seen_at: Hosts,
}

/// A registration as its PC is told it.
pub struct HostPass {
    /// The agent's `vmId`.
    pub vm_id: String,
    /// The relay's name for the PC.
    pub id: Id,
    /// The key of its frames with the relay.
    pub tunnel: Key,
}

/// How a player reaches a lobby on a player's PC.
#[derive(Debug, PartialEq, Eq)]
pub enum PlayerRoute {
    /// It is on the player's own PC: the engine's loopback port.
    Own(u16),
    /// Through the relay, or directly at one of these.
    Via(Vec<SocketAddr>),
}

impl Hub {
    /// Registers, or refreshes, the PC of game session `session` of `name`. `None`: the session
    /// is not seated, or the OS random source failed.
    pub fn host_register(
        &mut self,
        session: &str,
        name: &str,
        game: &str,
        ask: HostAsk,
        now: i64,
    ) -> Option<HostPass> {
        if !self.has_seat_session(name) || !self.is_session_of(name, session) {
            return None;
        }
        let known = self
            .players
            .by_vm
            .iter()
            .find(|(_, h)| h.session == session)
            .map(|(vm, h)| (vm.clone(), h.ask.key == ask.key));
        if let Some((vm, same)) = known {
            if same && let Some(h) = self.players.by_vm.get_mut(&vm) {
                h.ask = ask;
                h.seen_ms = now;
                return Some(HostPass {
                    vm_id: vm,
                    id: h.id,
                    tunnel: h.tunnel,
                });
            }
            self.host_end(&vm, now);
        }
        let vm_id = format!("p-{}", fi_auth::hex(&fi_auth::random_bytes::<12>().ok()?));
        let h = PlayerHost {
            ask,
            session: session.to_owned(),
            name: name.to_owned(),
            game: game.to_owned(),
            id: fi_auth::random_bytes().ok()?,
            tunnel: fi_auth::random_bytes().ok()?,
            seen_ms: now,
            calls: (0, 0),
        };
        let pass = HostPass {
            vm_id: vm_id.clone(),
            id: h.id,
            tunnel: h.tunnel,
        };
        tracing::info!(vm_id, game, "a player's PC may host its private lobbies");
        self.players.by_vm.insert(vm_id, h);
        Some(pass)
    }

    /// Ends a registration and its lobbies.
    fn host_end(&mut self, vm_id: &str, now: i64) {
        let Some(h) = self.players.by_vm.remove(vm_id) else {
            return;
        };
        self.players.seen_at.set(h.id, None);
        let lobbies: Vec<String> = self
            .lobbies
            .values()
            .filter(|l| l.official.as_deref() == Some(vm_id))
            .map(|l| l.id.clone())
            .collect();
        for id in lobbies {
            self.agent_forget(&id);
            self.end_lobby(&id, "host_left", now);
        }
        tracing::info!(vm_id, "a player's PC hosts no more");
    }

    /// Ends the registrations whose session ended or that were not refreshed.
    pub(super) fn hosts_tick(&mut self, now: i64) {
        let over: Vec<String> = self
            .players
            .by_vm
            .iter()
            .filter(|(_, h)| {
                now > h.seen_ms + KEEP_SECS * SEC || !self.is_session_of(&h.name, &h.session)
            })
            .map(|(vm, _)| vm.clone())
            .collect();
        for vm in over {
            self.host_end(&vm, now);
        }
    }

    /// The agent's host of a registered PC.
    /// `endpoint` is what the session documents name (the relay); each seat has the addresses the
    /// game uses.
    pub(crate) fn player_agent(&self, vm_id: &str, endpoint: SocketAddr) -> Option<AgentHost> {
        let h = self.players.by_vm.get(vm_id)?;
        Some(AgentHost {
            vm_id: vm_id.to_owned(),
            key: h.ask.key,
            endpoint,
            name: String::new(),
            max_lobbies: Some(LOBBIES_MAX),
            region: None,
            owner: Some(AgentOwner {
                name: h.name.clone(),
                game: h.game.clone(),
            }),
        })
    }

    /// Counts a call that the PC signed; false: too many this second.
    pub(crate) fn player_agent_called(&mut self, vm_id: &str, now: i64) -> bool {
        let Some(h) = self.players.by_vm.get_mut(vm_id) else {
            return false;
        };
        let second = now.div_euclid(SEC);
        if h.calls.0 != second {
            h.calls = (second, 0);
        }
        h.calls.1 += 1;
        h.calls.1 <= CALLS_PER_SEC
    }

    /// Whether players can reach the PC `vm_id` now. On a server open to the internet, a PC of the
    /// server's own network does not count: only its private address is known, and its lobbies
    /// lose nothing on the server.
    pub(super) fn host_reachable(&self, vm_id: Option<&str>) -> bool {
        vm_id
            .and_then(|vm| self.players.by_vm.get(vm))
            .is_some_and(|h| {
                let at = self.players.seen_at.get(&h.id);
                at.is_some_and(|a| !h.ask.public_server || !is_private_source(a.ip()))
            })
    }

    /// How `name`, whose requests come from `ip`, reaches lobby `id`; `None`: it is on the server.
    pub fn player_route(&self, id: &str, name: &str, ip: IpAddr) -> Option<PlayerRoute> {
        let l = self.lobbies.get(id).filter(|l| l.owner.is_some())?;
        let h = self.players.by_vm.get(l.official.as_deref()?)?;
        if h.name == name {
            return Some(PlayerRoute::Own(h.ask.engine_port));
        }
        let near = ip == h.ask.ip || (is_private_source(ip) && is_private_source(h.ask.ip));
        let mut at: Vec<SocketAddr> = self
            .players
            .seen_at
            .get(&h.id)
            .filter(|a| {
                if a.ip().is_loopback() {
                    ip.is_loopback()
                } else {
                    near || !is_private_source(a.ip())
                }
            })
            .into_iter()
            .collect();
        if near {
            let lan = h.ask.lan.iter().map(|a| SocketAddr::new(*a, h.ask.port));
            at.extend(lan.filter(|a| Some(a) != at.first()).collect::<Vec<_>>());
        }
        Some(PlayerRoute::Via(at))
    }

    /// The addresses the relay keeps up to date.
    pub(crate) fn relay_hosts(&self) -> Hosts {
        self.players.seen_at.clone()
    }

    /// The tunnel key of the PC the relay knows as `id`.
    pub(crate) fn relay_key(&self, id: &Id) -> Option<Key> {
        self.players
            .by_vm
            .values()
            .find(|h| h.id == *id)
            .map(|h| h.tunnel)
    }

    /// The live seat of `grant` in a lobby on a player's PC, as the relay checks it.
    pub(crate) fn relay_grant(&self, grant: &Id) -> Option<Grant> {
        let wanted = uuid::Uuid::from_bytes(*grant).hyphenated().to_string();
        let (l, m) = self
            .lobbies
            .values()
            .filter(|l| l.owner.is_some())
            .find_map(|l| Some((l, l.members.iter().find(|m| m.grant_id == wanted)?)))?;
        let host = self.players.by_vm.get(l.official.as_deref()?)?;
        let mut identity = [0; 48];
        identity[..16].copy_from_slice(grant);
        identity[16..32].copy_from_slice(uuid::Uuid::parse_str(&l.id).ok()?.as_bytes());
        identity[32..40].copy_from_slice(&l.host_xuid().parse::<u64>().ok()?.to_be_bytes());
        identity[40..].copy_from_slice(&m.who.xuid.parse::<u64>().ok()?.to_be_bytes());
        Some(Grant {
            host: host.id,
            identity,
            key: m.proof.0,
        })
    }
}
