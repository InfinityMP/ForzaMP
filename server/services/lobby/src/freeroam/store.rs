//! The in-memory free-roam store (LOBBY_API.md §8): MPSD session documents and SmartMatch
//! tickets, with the platform's `fi_db::freeroam` rules (MATCHMAKING_API.md §4a "Storage") kept
//! as they are: sessions and tickets belong to the profile that made them while they live (for
//! anybody else a live session does not exist), a session lives 30 minutes after its last owner
//! read or any write, a ticket 30 minutes after its creation, 16 live of each per profile (a new
//! one expires the oldest). Rows made while their owner was in a lobby carry that lobby and go
//! with it. Lost on restart, like everything lobby-shaped.
//!
//! The documents' addresses are not kept here: a hosted lobby's joiners are sent to the host's
//! routing tuple (`host_net`, memory only, never logged), an Official Lobby's members to its
//! engine's announced endpoint.

use serde_json::Value;
use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};

/// Milliseconds a session lives after its last owner read or any write.
pub const SESSION_TTL_MS: i64 = 30 * 60 * 1000;
/// Milliseconds a ticket lives after its creation.
pub const TICKET_TTL_MS: i64 = 30 * 60 * 1000;
/// Live sessions (and, separately, tickets) one profile keeps; a new one expires the oldest.
pub const MAX_LIVE_PER_OWNER: usize = 16;
/// Live sessions (and, separately, tickets) the VM keeps in all; past it a new one is 503.
pub const MAX_LIVE_TOTAL: usize = 50_000;
/// Longest key part (scid, template, name, hopper).
pub const MAX_KEY_PART: usize = 128;
/// The name prefix of every car meet invite session (MATCHMAKING_API.md §3.8).
pub const INVITE_PREFIX: &str = "fh2inf-invite-";
/// The name prefix of the shared meet sessions the platform once made (members still read them).
pub const MEET_PREFIX: &str = "fh2inf-meet-";

/// A key part: 1 to [`MAX_KEY_PART`] letters, digits, `.`, `_` or `-`, lower-cased.
pub fn key_part(text: &str) -> Option<String> {
    let ok = (1..=MAX_KEY_PART).contains(&text.len())
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'));
    ok.then(|| text.to_ascii_lowercase())
}

/// Whether `name` is a session several players share (a car meet invite's, or a legacy meet's):
/// its members read it and write their own entry.
pub fn is_invite_name(name: &str) -> bool {
    name.starts_with(INVITE_PREFIX) || name.starts_with(MEET_PREFIX)
}

/// The name prefix of one lobby's invite sessions (its id in 32 hex digits).
pub fn invite_prefix(lobby: &uuid::Uuid) -> String {
    format!("{INVITE_PREFIX}{}-", lobby.simple())
}

/// A session's key, lower case.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct SessionKey {
    /// Game.
    pub game: String,
    /// Service configuration id.
    pub scid: String,
    /// Session template.
    pub template: String,
    /// Session name.
    pub name: String,
}

impl SessionKey {
    /// The key of `scid`/`template`/`name` in `game`; `None` when a part is malformed.
    pub fn new(game: &str, scid: &str, template: &str, name: &str) -> Option<Self> {
        Some(Self {
            game: game.to_owned(),
            scid: key_part(scid)?,
            template: key_part(template)?,
            name: key_part(name)?,
        })
    }
}

/// A stored session.
#[derive(Clone, Debug)]
pub struct Session {
    /// The owner's profile id (meaningful only while live).
    pub owner: String,
    /// The lobby its owner was in when it was made.
    pub lobby: Option<String>,
    /// The document.
    pub doc: Value,
    /// Its revision.
    pub revision: i64,
    /// Its change number: rises with every revision and never falls below the time (tenths of a
    /// second since [`CHANGE_EPOCH_MS`]), so a later server process answers higher numbers than
    /// an earlier one for a session a game still holds.
    pub change: i64,
    updated_ms: i64,
    expires_ms: i64,
}

impl Session {
    fn live(&self, now: i64) -> bool {
        self.expires_ms > now
    }

    fn bump_change(&mut self, now: i64) {
        self.change = (self.change + 1).max(change_floor(now));
    }
}

/// The start of the change-number clock (2026-11-01T00:00:00Z, Unix ms).
pub const CHANGE_EPOCH_MS: i64 = 1_793_491_200_000;

/// The lowest change number at `now`: tenths of a second since [`CHANGE_EPOCH_MS`] (a 32-bit
/// number for about six years).
pub fn change_floor(now: i64) -> i64 {
    ((now - CHANGE_EPOCH_MS) / 100).max(1)
}

#[derive(Clone, Debug)]
struct Ticket {
    game: String,
    owner: String,
    hopper: String,
    details: Value,
    lobby: Option<String>,
    created_ms: i64,
    expires_ms: i64,
}

/// What ending a session did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ended {
    /// The owner's live session ended.
    Ended,
    /// No live session by that key.
    Missing,
    /// Another profile's live session: untouched.
    Foreign,
}

/// The store is full ([`MAX_LIVE_TOTAL`]): the caller gets 503.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Full;

/// The store.
#[derive(Debug, Default)]
pub struct Store {
    sessions: HashMap<SessionKey, Session>,
    tickets: HashMap<String, Ticket>,
    /// The activity handle of each owner (one: a new one replaces it).
    handles: HashMap<String, Value>,
}

impl Store {
    /// Sets `owner`'s activity handle (replacing its earlier one); [`Full`] past
    /// [`MAX_LIVE_TOTAL`] owners.
    pub fn set_handle(&mut self, owner: &str, handle: Value) -> Result<(), Full> {
        if !self.handles.contains_key(owner) && self.handles.len() >= MAX_LIVE_TOTAL {
            return Err(Full);
        }
        self.handles.insert(owner.to_owned(), handle);
        Ok(())
    }

    /// The activity handles whose `ownerXuid` is one of `xuids`.
    pub fn handles_of(&self, xuids: &[String]) -> Vec<Value> {
        let mut out: Vec<Value> = self
            .handles
            .values()
            .filter(|h| {
                h["ownerXuid"]
                    .as_str()
                    .is_some_and(|x| xuids.iter().any(|w| w == x))
            })
            .cloned()
            .collect();
        out.sort_by(|a, b| a["id"].as_str().cmp(&b["id"].as_str()));
        out
    }

    /// Removes `owner`'s activity handle when its id is `id`; whether one was removed.
    pub fn drop_handle(&mut self, owner: &str, id: &str) -> bool {
        let hit = self
            .handles
            .get(owner)
            .and_then(|h| h["id"].as_str())
            .is_some_and(|h| h.eq_ignore_ascii_case(id));
        if hit {
            self.handles.remove(owner);
        }
        hit
    }

    /// The change number of `key`'s live session.
    pub fn change_of(&self, key: &SessionKey, now: i64) -> Option<i64> {
        self.live(key, now).map(|s| s.change)
    }

    /// The live session of `key`, whoever owns it.
    pub fn live(&self, key: &SessionKey, now: i64) -> Option<&Session> {
        self.sessions.get(key).filter(|s| s.live(now))
    }

    /// Whether `owner` has a live session at `key` (no touch).
    pub fn is_live_of(&self, key: &SessionKey, owner: &str, now: i64) -> bool {
        self.live(key, now).is_some_and(|s| s.owner == owner)
    }

    /// The owner's live session of `key`, its life extended (a read touches it).
    pub fn read_own(&mut self, key: &SessionKey, owner: &str, now: i64) -> Option<(Value, i64)> {
        let s = self.sessions.get_mut(key)?;
        if !s.live(now) || s.owner != owner {
            return None;
        }
        s.updated_ms = now;
        s.expires_ms = now + SESSION_TTL_MS;
        Some((s.doc.clone(), s.revision))
    }

    /// Replaces the owner's live session document of `key` without a write of the game's: the
    /// revision rises by one. `None` when it is not live or not the owner's.
    pub fn set_doc(&mut self, key: &SessionKey, owner: &str, doc: Value, now: i64) -> Option<i64> {
        let s = self.sessions.get_mut(key)?;
        if !s.live(now) || s.owner != owner {
            return None;
        }
        let mut stored = doc;
        if let Some(o) = stored.as_object_mut() {
            o.remove("nextTimer");
        }
        s.doc = stored;
        s.revision += 1;
        s.bump_change(now);
        Some(s.revision)
    }

    /// The live invite session of `key` when `xuid` is one of its members (no extension: members
    /// cannot keep an old invite alive).
    pub fn read_invite(&self, key: &SessionKey, xuid: i64, now: i64) -> Option<(Value, i64)> {
        if !is_invite_name(&key.name) {
            return None;
        }
        let s = self.live(key, now)?;
        super::doc::member_of(&s.doc, xuid)?;
        Some((s.doc.clone(), s.revision))
    }

    /// Writes `key`: a new life (`created`: revision 1, the owner's oldest live sessions past
    /// [`MAX_LIVE_PER_OWNER`] expire) or the next revision. Lives [`SESSION_TTL_MS`] from now.
    pub fn save(
        &mut self,
        key: &SessionKey,
        owner: &str,
        lobby: Option<String>,
        doc: Value,
        created: bool,
        now: i64,
    ) -> Result<i64, Full> {
        if created && !self.sessions.contains_key(key) && self.sessions.len() >= MAX_LIVE_TOTAL {
            return Err(Full);
        }
        let entry = self.sessions.entry(key.clone()).or_insert_with(|| Session {
            owner: owner.to_owned(),
            lobby: lobby.clone(),
            doc: Value::Null,
            revision: 0,
            change: 0,
            updated_ms: now,
            expires_ms: now,
        });
        entry.owner = owner.to_owned();
        entry.doc = doc;
        entry.revision = if created { 1 } else { entry.revision + 1 };
        entry.bump_change(now);
        if created {
            entry.lobby = lobby;
        }
        entry.updated_ms = now;
        entry.expires_ms = now + SESSION_TTL_MS;
        let revision = entry.revision;
        if created {
            let mut own: Vec<(i64, String, SessionKey)> = self
                .sessions
                .iter()
                .filter(|(k, s)| k.game == key.game && s.owner == owner && s.live(now))
                .map(|(k, s)| (s.updated_ms, k.name.clone(), k.clone()))
                .collect();
            // Newest first (the platform's `updated_at DESC, name DESC`); the rest expire.
            own.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.cmp(&a.1)));
            for (_, _, k) in own.into_iter().skip(MAX_LIVE_PER_OWNER) {
                if let Some(s) = self.sessions.get_mut(&k) {
                    s.expires_ms = now;
                }
            }
        }
        Ok(revision)
    }

    /// Ends the owner's live session of `key`.
    pub fn end(&mut self, key: &SessionKey, owner: &str, now: i64) -> Ended {
        match self.sessions.get_mut(key) {
            Some(s) if s.live(now) && s.owner != owner => Ended::Foreign,
            Some(s) if s.live(now) => {
                s.expires_ms = now;
                Ended::Ended
            }
            _ => Ended::Missing,
        }
    }

    /// The owner's most recent live session named `name` (any scid and template).
    pub fn own_named(&self, game: &str, owner: &str, name: &str, now: i64) -> Option<SessionKey> {
        self.sessions
            .iter()
            .filter(|(k, s)| k.game == game && k.name == name && s.owner == owner && s.live(now))
            .max_by_key(|(_, s)| s.updated_ms)
            .map(|(k, _)| k.clone())
    }

    /// Ends every live session of `game` whose name starts with `prefix`, whoever owns it (a
    /// lobby's earlier invite sessions). Returns how many.
    pub fn end_with_prefix(&mut self, game: &str, prefix: &str, now: i64) -> usize {
        let mut n = 0;
        for (k, s) in &mut self.sessions {
            if k.game == game && k.name.starts_with(prefix) && s.live(now) {
                s.expires_ms = now;
                n += 1;
            }
        }
        n
    }

    /// Stores a found ticket (alive [`TICKET_TTL_MS`]); the owner's oldest live tickets past
    /// [`MAX_LIVE_PER_OWNER`] expire.
    #[allow(clippy::too_many_arguments)]
    pub fn insert_ticket(
        &mut self,
        id: &str,
        game: &str,
        owner: &str,
        hopper: &str,
        details: Value,
        lobby: Option<String>,
        now: i64,
    ) -> Result<(), Full> {
        if self.tickets.len() >= MAX_LIVE_TOTAL {
            return Err(Full);
        }
        self.tickets.insert(
            id.to_owned(),
            Ticket {
                game: game.to_owned(),
                owner: owner.to_owned(),
                hopper: hopper.to_owned(),
                details,
                lobby,
                created_ms: now,
                expires_ms: now + TICKET_TTL_MS,
            },
        );
        let mut own: Vec<(i64, String)> = self
            .tickets
            .iter()
            .filter(|(_, t)| t.game == game && t.owner == owner && t.expires_ms > now)
            .map(|(i, t)| (t.created_ms, i.clone()))
            .collect();
        own.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.cmp(&a.1)));
        for (_, i) in own.into_iter().skip(MAX_LIVE_PER_OWNER) {
            if let Some(t) = self.tickets.get_mut(&i) {
                t.expires_ms = now;
            }
        }
        Ok(())
    }

    /// The details of the owner's live ticket `id`.
    pub fn ticket_details(&self, game: &str, id: &str, owner: &str, now: i64) -> Option<Value> {
        self.tickets
            .get(id)
            .filter(|t| t.game == game && t.owner == owner && t.expires_ms > now)
            .map(|t| t.details.clone())
    }

    /// Ends the owner's live ticket `id` (anything else: nothing).
    pub fn end_ticket(&mut self, game: &str, id: &str, owner: &str, now: i64) -> bool {
        match self.tickets.get_mut(id) {
            Some(t) if t.game == game && t.owner == owner && t.expires_ms > now => {
                t.expires_ms = now;
                true
            }
            _ => false,
        }
    }

    /// Live tickets of `hopper` (lower case) in `game`.
    pub fn population(&self, game: &str, hopper: &str, now: i64) -> usize {
        self.tickets
            .values()
            .filter(|t| t.game == game && t.hopper == hopper && t.expires_ms > now)
            .count()
    }

    /// Drops what is dead: expired rows and the rows of a lobby that no longer lives.
    pub fn purge(&mut self, now: i64, lobby_lives: &dyn Fn(&str) -> bool) -> usize {
        let before = self.sessions.len() + self.tickets.len();
        let gone = |l: &Option<String>| l.as_deref().is_some_and(|l| !lobby_lives(l));
        self.sessions.retain(|_, s| s.live(now) && !gone(&s.lobby));
        self.tickets
            .retain(|_, t| t.expires_ms > now && !gone(&t.lobby));
        before - self.sessions.len() - self.tickets.len()
    }

    /// Live sessions and tickets (diagnostics, tests).
    pub fn counts(&self, now: i64) -> (usize, usize) {
        (
            self.sessions.values().filter(|s| s.live(now)).count(),
            self.tickets.values().filter(|t| t.expires_ms > now).count(),
        )
    }
}

/// The address a joiner is sent to (the platform's `fi_db::freeroam::joiner_address_with_ports`):
/// the host's public IP and public port, or its first LAN address and local port when the joiner
/// shares that public IP (or the host was seen on loopback). Both IPs canonical. A routing hint
/// only: it never authorizes a peer or bypasses the grant's UDP socket proof.
pub fn joiner_address(
    host_ip: IpAddr,
    public_port: u16,
    local_port: u16,
    lan: &[IpAddr],
    caller_ip: Option<IpAddr>,
) -> SocketAddr {
    let host_ip = host_ip.to_canonical();
    let same = caller_ip.map(|ip| ip.to_canonical()) == Some(host_ip);
    if (same || host_ip.is_loopback())
        && let Some(ip) = lan.first()
    {
        return SocketAddr::new(*ip, local_port);
    }
    SocketAddr::new(
        host_ip,
        if host_ip.is_loopback() {
            local_port
        } else {
            public_port
        },
    )
}

/// A private address a host may announce as `endpoint.lan`: RFC 1918 and link-local IPv4, unique
/// local and link-local IPv6.
pub fn is_lan(ip: &IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_private() || v4.is_link_local(),
        IpAddr::V6(v6) => {
            (v6.segments()[0] & 0xfe00) == 0xfc00 || (v6.segments()[0] & 0xffc0) == 0xfe80
        }
    }
}
