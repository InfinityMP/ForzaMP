//! Presences (SEAT_API.md §4): a launcher signed in with name + PIN. The token is 32 OS-random
//! bytes as 64 lower-case hex, kept only here with the name key, the PIN hash it was made with, an
//! internal id (the lobby routes' "sid", never the token) and its last use. It lives
//! [`PRESENCE_TTL_MS`] past its last request; a profile has at most [`PRESENCES_PER_PROFILE`] (a
//! further sign-in ends the least recently used). A name whose last presence ends leaves the lobby
//! side (its hosted lobby, seat and open request, SEAT_API.md §10.2). Every first and last
//! presence of a name bumps the friends cursor. Tokens are never logged.

use super::{EndReason, Hub};
use fi_protocol::seat::{PRESENCE_TTL_MS, PRESENCES_PER_PROFILE};

const TTL_MS: i64 = PRESENCE_TTL_MS as i64;

/// One presence.
#[derive(Clone)]
pub(crate) struct Entry {
    id: String,
    key: String,
    pin_hash: String,
    /// When it was made (the management API's `online` since, ADMIN_API.md §4.2).
    since_ms: i64,
    last_ms: i64,
    friends_gen: u64,
    events_gen: u64,
    lobby_gen: u64,
    invites_gen: u64,
}

/// What a request authenticated as.
#[derive(Clone)]
pub struct Presence {
    /// Internal id (UUIDv4): the lobby side's `sid`, the poll keys.
    pub id: String,
    /// The name's key.
    pub key: String,
    /// The PIN hash the presence was made with.
    pub pin_hash: String,
}

impl std::fmt::Debug for Presence {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Presence")
            .field("id", &self.id)
            .field("key", &self.key)
            .finish_non_exhaustive()
    }
}

fn token() -> Option<String> {
    let b = fi_auth::random_bytes::<32>().ok()?;
    Some(fi_auth::hex(&b))
}

impl Hub {
    /// The friends cursor (SEAT_API.md §5.1).
    pub fn cursor(&self) -> u64 {
        self.changes
    }

    /// Something a friends list shows may have changed: moves the cursor, wakes the long-polls.
    pub fn bump(&mut self) {
        self.changes += 1;
        self.friends_notify.notify_waiters();
    }

    /// The notifier of every friends long-poll.
    pub fn friends_notifier(&self) -> std::sync::Arc<tokio::sync::Notify> {
        self.friends_notify.clone()
    }

    /// A new presence of `key` after a correct PIN verified against `pin_hash`. `None` when the
    /// OS random source failed (nothing changed; the caller answers 503).
    pub fn sign_in(&mut self, key: &str, pin_hash: &str, now: i64) -> Option<String> {
        self.sweep_presences(now);
        let t = token()?;
        let mut mine: Vec<(String, i64)> = self
            .presences
            .iter()
            .filter(|(_, e)| e.key == key)
            .map(|(t, e)| (t.clone(), e.last_ms))
            .collect();
        mine.sort_by_key(|(_, at)| *at);
        let was_online = !mine.is_empty();
        while mine.len() >= PRESENCES_PER_PROFILE {
            let (old, _) = mine.remove(0);
            self.presences.remove(&old);
        }
        self.presences.insert(
            t.clone(),
            Entry {
                id: uuid::Uuid::new_v4().to_string(),
                key: key.to_owned(),
                pin_hash: pin_hash.to_owned(),
                since_ms: now,
                last_ms: now,
                friends_gen: 0,
                events_gen: 0,
                lobby_gen: 0,
                invites_gen: 0,
            },
        );
        if !was_online {
            self.bump();
        }
        Some(t)
    }

    /// The live presence of `token`, marked used now; a lapsed one ends (`None`).
    pub fn touch(&mut self, token: &str, now: i64) -> Option<Presence> {
        let lapsed = self
            .presences
            .get(token)
            .is_some_and(|e| now - e.last_ms > TTL_MS);
        if lapsed {
            self.end_presence(token, now);
            return None;
        }
        let e = self.presences.get_mut(token)?;
        e.last_ms = now;
        Some(Presence {
            id: e.id.clone(),
            key: e.key.clone(),
            pin_hash: e.pin_hash.clone(),
        })
    }

    /// Ends `token` (`DELETE /seat/v1/presence`; an unknown token changes nothing). The name's
    /// last presence ending leaves the lobby side.
    pub fn end_presence(&mut self, token: &str, now: i64) {
        let Some(e) = self.presences.remove(token) else {
            return;
        };
        if !self.online(&e.key) {
            self.leave_everything(&e.key, EndReason::SignOut, now);
            self.bump();
        }
    }

    /// Ends every presence and seat session of `key` (self delete, ban, reset, a changed PIN)
    /// and its lobby side.
    pub fn end_name(&mut self, key: &str, why: EndReason, now: i64) {
        let before = self.presences.len();
        self.presences.retain(|_, e| e.key != key);
        let ended_seat = self.end_seat_of(key);
        self.leave_everything(key, why, now);
        if before != self.presences.len() || ended_seat {
            self.bump();
        }
    }

    /// A sign-in re-hashed `key`'s PIN under the current pepper: its live presences move from
    /// `old` to `new` (they were made with the same PIN).
    pub fn rebind(&mut self, key: &str, old: &str, new: &str) {
        for e in self.presences.values_mut() {
            if e.key == key && e.pin_hash == old {
                new.clone_into(&mut e.pin_hash);
            }
        }
        self.rebind_seats(key, old, new);
    }

    /// Every name with a live presence and its oldest presence's start (the management API's
    /// players, ADMIN_API.md §4.2).
    pub fn online_since(&self) -> std::collections::HashMap<String, i64> {
        let mut out = std::collections::HashMap::new();
        for e in self.presences.values() {
            let at = out.entry(e.key.clone()).or_insert(e.since_ms);
            *at = (*at).min(e.since_ms);
        }
        out
    }

    /// Whether `key` has a live presence.
    pub fn online(&self, key: &str) -> bool {
        self.presences.values().any(|e| e.key == key)
    }

    /// Whether `key` plays: a seat session (§10.1), a lobby seat, or a hosted lobby.
    pub fn playing(&self, key: &str) -> bool {
        self.has_seat_session(key) || self.has_seat(key)
    }

    /// Ends the presences past their TTL.
    pub(crate) fn sweep_presences(&mut self, now: i64) {
        let lapsed: Vec<String> = self
            .presences
            .iter()
            .filter(|(_, e)| now - e.last_ms > TTL_MS)
            .map(|(t, _)| t.clone())
            .collect();
        for t in lapsed {
            self.end_presence(&t, now);
        }
    }

    /// Starts a friends long-poll for `token`: answers its generation, and the previous poll of
    /// the same token answers at once (one open poll per token, SEAT_API.md §5.1).
    pub fn begin_friends_poll(&mut self, token: &str) -> u64 {
        let Some(e) = self.presences.get_mut(token) else {
            return 0;
        };
        e.friends_gen += 1;
        let generation = e.friends_gen;
        self.friends_notify.notify_waiters();
        generation
    }

    /// Whether `generation` is still `token`'s open friends poll.
    pub fn friends_poll_current(&self, token: &str, generation: u64) -> bool {
        self.presences
            .get(token)
            .is_some_and(|e| e.friends_gen == generation)
    }

    /// Starts a roster long-poll for `token` (one per token, independent of the friends poll).
    pub fn begin_lobby_poll(&mut self, token: &str) -> u64 {
        let Some(e) = self.presences.get_mut(token) else {
            return 0;
        };
        e.lobby_gen += 1;
        let generation = e.lobby_gen;
        self.friends_notify.notify_waiters();
        generation
    }

    /// Whether `generation` is still `token`'s open roster poll.
    pub fn lobby_poll_current(&self, token: &str, generation: u64) -> bool {
        self.presences
            .get(token)
            .is_some_and(|e| e.lobby_gen == generation)
    }

    /// Starts an invite inbox long-poll for `token` (v1.5 §16.1: one per token).
    pub fn begin_invites_poll(&mut self, token: &str) -> u64 {
        let Some(e) = self.presences.get_mut(token) else {
            return 0;
        };
        e.invites_gen += 1;
        let generation = e.invites_gen;
        self.friends_notify.notify_waiters();
        generation
    }

    /// Whether `generation` is still `token`'s open invite inbox poll.
    pub fn invites_poll_current(&self, token: &str, generation: u64) -> bool {
        self.presences
            .get(token)
            .is_some_and(|e| e.invites_gen == generation)
    }

    /// Starts a lobby events long-poll for `token` (a newer poll ends the older one).
    pub fn begin_events_poll(&mut self, token: &str) -> u64 {
        let Some(e) = self.presences.get_mut(token) else {
            return 0;
        };
        e.events_gen += 1;
        let (key, generation) = (e.key.clone(), e.events_gen);
        self.notifier(&key).notify_waiters();
        generation
    }

    /// Whether `generation` is still `token`'s open events poll.
    pub fn events_poll_current(&self, token: &str, generation: u64) -> bool {
        self.presences
            .get(token)
            .is_some_and(|e| e.events_gen == generation)
    }

    /// Whether `token` is a live presence (an open long-poll ends when it does not).
    pub fn presence_live(&self, token: &str) -> bool {
        self.presences.contains_key(token)
    }
}
