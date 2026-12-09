//! Game sessions in memory (SEAT_API.md v1.5 §10, CR-S157; owner O8): at most `capacity` are
//! **seated**, the rest wait in a first-come queue of at most [`QUEUE_MAX`]. The keys themselves
//! live in `registry.sqlite` as hashes (fi-registry v5); this is only the seat and queue state, so
//! after a restart every stored session is **idle** until it is heard again.
//!
//! - **Heard:** a heartbeat or a game-plane request. A seated session not heard for
//!   [`SESSION_TIMEOUT_MS`] gives its seat up and becomes idle; a queued one not heard for
//!   [`QUEUE_STALE_MS`] leaves the queue (idle).
//! - **An idle session heard again** takes a free seat when nobody waits, else joins the queue's
//!   end and is marked `lapsed`: the game plane answers it 409 `SESSION_LAPSED` (never seated since
//!   its last seat) instead of `SESSION_QUEUED` (queued since its create).
//! - **A freed seat** goes to the queue's head at its next poll; it is held for the head
//!   `QUEUE_POLL_MS` + 5 s, after which the head leaves the queue (idle) and the next is offered.
//! - **One session per name:** a create with the PIN ends the name's older session (the take-over
//!   of §10.4, "the newest create wins"); its seat, if it had one, passes to the new session.
//!
//! Every seat change bumps the friends cursor (`playing`). The session key is never here.
//!
//! **The reported mode (CR-S173, §10.6):** what the launcher says its game is doing, memory only,
//! at most one change per [`ACTIVITY_MIN_MS`]; cleared with the session and when its seat lapses.

use super::Hub;
use fi_protocol::seat::{
    ACTIVITY_MIN_MS, QUEUE_MAX, QUEUE_POLL_MS, QUEUE_STALE_MS, SESSION_TIMEOUT_MS,
};
use std::collections::{HashMap, VecDeque};

const TIMEOUT_MS: i64 = SESSION_TIMEOUT_MS as i64;
const STALE_MS: i64 = QUEUE_STALE_MS as i64;
const HOLD_MS: i64 = QUEUE_POLL_MS as i64 + 5_000;
const MODE_MIN_MS: i64 = ACTIVITY_MIN_MS as i64;

/// A seated session as the friends list reads it: (game, seated since, the reported mode and
/// when it was set).
pub(crate) type SeatedSession<'a> = (&'a str, i64, Option<(&'a str, i64)>);

/// What a mode report did (SEAT_API.md §10.6).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModeReport {
    /// The same mode was already stored (or the session is not in memory): nothing changed.
    Unchanged,
    /// Stored; the friends cursor moved.
    Set,
    /// A change within [`ACTIVITY_MIN_MS`] of the previous one: retry after this many ms.
    TooSoon(i64),
}

/// Where a session stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SeatState {
    /// It holds a seat.
    Seated,
    /// It waits; `position` 1-based.
    Queued {
        /// 1-based place in the queue.
        position: u32,
        /// It lost a seat to silence and found none free (`SESSION_LAPSED`).
        lapsed: bool,
    },
}

#[derive(Clone, Debug)]
struct Live {
    key: String,
    game: String,
    /// When its current state (seated or queued) began (ADMIN_API.md §4.2 `since`).
    since_ms: i64,
    last_ms: i64,
    seated: bool,
    queued: bool,
    lapsed: bool,
    /// The launcher's reported mode and when it was set (CR-S173).
    mode: Option<(String, i64)>,
    /// When the reported mode last changed (the 2 s limit).
    mode_changed_ms: Option<i64>,
}

/// The sessions heard since start, by id.
#[derive(Default)]
pub(crate) struct Seats {
    by_id: HashMap<String, Live>,
    by_name: HashMap<String, String>,
    queue: VecDeque<String>,
    /// The queue's head offered a freed seat, until when.
    hold: Option<(String, i64)>,
    capacity: u32,
}

/// Why a create is refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SeatRefusal {
    /// 503 `QUEUE_FULL`: every seat is taken and the queue holds [`QUEUE_MAX`].
    QueueFull,
}

/// The counts a session answer carries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SeatCounts {
    /// `capacity`.
    pub total: u32,
    /// Seated sessions.
    pub seated: u32,
    /// Queued sessions.
    pub queued: u32,
}

impl Seats {
    fn seated(&self) -> u32 {
        u32::try_from(self.by_id.values().filter(|s| s.seated).count()).unwrap_or(u32::MAX)
    }

    fn free(&self) -> bool {
        self.seated() < self.capacity
    }

    fn position(&self, id: &str) -> u32 {
        self.queue
            .iter()
            .position(|q| q == id)
            .map_or(0, |i| u32::try_from(i + 1).unwrap_or(u32::MAX))
    }

    fn unqueue(&mut self, id: &str) {
        self.queue.retain(|q| q != id);
        if self.hold.as_ref().is_some_and(|(h, _)| h == id) {
            self.hold = None;
        }
        if let Some(s) = self.by_id.get_mut(id) {
            s.queued = false;
        }
    }

    fn state(&self, id: &str) -> Option<SeatState> {
        let s = self.by_id.get(id)?;
        if s.seated {
            Some(SeatState::Seated)
        } else {
            Some(SeatState::Queued {
                position: self.position(id).max(1),
                lapsed: s.lapsed,
            })
        }
    }
}

impl Hub {
    /// Sets `capacity` (1-1000; SERVER.md §5). Lowering it ends no seat.
    pub fn set_capacity(&mut self, capacity: u32) {
        self.seats.capacity = capacity;
    }

    /// The counts of `status` and of every session answer.
    pub fn seat_counts(&self) -> SeatCounts {
        SeatCounts {
            total: self.seats.capacity,
            seated: self.seats.seated(),
            queued: u32::try_from(self.seats.queue.len()).unwrap_or(u32::MAX),
        }
    }

    /// `POST /seat/v1/sessions` after the PIN and consent (the key is already stored): ends the
    /// name's older session in memory (`ended`, the ids the registry removed), then seats or
    /// queues the new one.
    pub fn session_create(
        &mut self,
        id: &str,
        key: &str,
        game: &str,
        ended: &[String],
        now: i64,
    ) -> Result<SeatState, SeatRefusal> {
        self.sweep_seats(now);
        let mut inherited = false;
        let mut olds: Vec<String> = ended.to_vec();
        if let Some(old) = self.seats.by_name.get(key) {
            olds.push(old.clone());
        }
        for old in olds {
            if let Some(s) = self.seats.by_id.get(&old) {
                inherited |= s.seated;
            }
            self.seats.unqueue(&old);
            self.seats.by_id.remove(&old);
        }
        self.seats.by_name.remove(key);
        let seat = inherited || (self.seats.queue.is_empty() && self.seats.free());
        if !seat && self.seats.queue.len() >= QUEUE_MAX {
            if inherited {
                self.bump();
            }
            return Err(SeatRefusal::QueueFull);
        }
        self.seats.by_id.insert(
            id.to_owned(),
            Live {
                key: key.to_owned(),
                game: game.to_owned(),
                since_ms: now,
                last_ms: now,
                seated: seat,
                queued: !seat,
                lapsed: false,
                mode: None,
                mode_changed_ms: None,
            },
        );
        self.seats.by_name.insert(key.to_owned(), id.to_owned());
        if !seat {
            self.seats.queue.push_back(id.to_owned());
        }
        self.bump();
        self.offer_seats(now);
        Ok(self.seats.state(id).unwrap_or(SeatState::Seated))
    }

    /// A heartbeat or a game request of stored session `id` (of `key`, `game`) at `now`: an
    /// unknown id (after a restart) enters as idle; then §10.3/§10.4 (an idle session takes a
    /// free seat when nobody waits, else queues as lapsed; the queue's head takes a held seat).
    pub fn session_heard(&mut self, id: &str, key: &str, game: &str, now: i64) -> SeatState {
        self.sweep_seats(now);
        if !self.seats.by_id.contains_key(id) {
            if let Some(other) = self.seats.by_name.get(key).cloned()
                && other != id
            {
                self.seats.unqueue(&other);
                self.seats.by_id.remove(&other);
            }
            self.seats.by_id.insert(
                id.to_owned(),
                Live {
                    key: key.to_owned(),
                    game: game.to_owned(),
                    since_ms: now,
                    last_ms: now,
                    seated: false,
                    queued: false,
                    lapsed: false,
                    mode: None,
                    mode_changed_ms: None,
                },
            );
            self.seats.by_name.insert(key.to_owned(), id.to_owned());
        }
        let (seated, queued) = {
            let s = self.seats.by_id.get_mut(id).expect("inserted above");
            s.last_ms = now;
            (s.seated, s.queued)
        };
        if !seated && !queued {
            // Idle: back in, at a free seat only when nobody waits (first come, first served).
            if self.seats.queue.is_empty() && self.seats.free() {
                if let Some(s) = self.seats.by_id.get_mut(id) {
                    s.seated = true;
                    s.lapsed = false;
                    s.since_ms = now;
                }
                self.bump();
            } else if self.seats.queue.len() < QUEUE_MAX {
                self.seats.queue.push_back(id.to_owned());
                if let Some(s) = self.seats.by_id.get_mut(id) {
                    s.queued = true;
                    s.lapsed = true;
                    s.since_ms = now;
                }
            }
        }
        self.offer_seats(now);
        if self.seats.queue.front().is_some_and(|h| h == id) && self.seats.free() {
            self.seats.unqueue(id);
            if let Some(s) = self.seats.by_id.get_mut(id) {
                s.seated = true;
                s.lapsed = false;
                s.since_ms = now;
            }
            self.bump();
        }
        self.seats.state(id).unwrap_or(SeatState::Queued {
            position: 0,
            lapsed: true,
        })
    }

    /// A freed seat goes to the queue's head, held [`HOLD_MS`]; a head that does not take it in
    /// time leaves the queue (idle) and the next is offered.
    fn offer_seats(&mut self, now: i64) {
        loop {
            if !self.seats.free() {
                self.seats.hold = None;
                return;
            }
            let Some(head) = self.seats.queue.front().cloned() else {
                self.seats.hold = None;
                return;
            };
            match &self.seats.hold {
                Some((h, until)) if *h == head && now > *until => {
                    self.seats.unqueue(&head);
                }
                Some((h, _)) if *h == head => return,
                _ => {
                    self.seats.hold = Some((head, now + HOLD_MS));
                    return;
                }
            }
        }
    }

    /// `DELETE /seat/v1/sessions/{id}`, a kick, a ban: the session leaves memory.
    pub fn session_end(&mut self, id: &str) {
        if let Some(s) = self.seats.by_id.get(id).cloned() {
            self.seats.unqueue(id);
            self.seats.by_id.remove(id);
            if self.seats.by_name.get(&s.key).is_some_and(|x| x == id) {
                self.seats.by_name.remove(&s.key);
            }
            self.bump();
        }
    }

    /// Ends `key`'s session in memory; answers whether there was one (no bump: the caller bumps).
    pub(crate) fn end_seat_of(&mut self, key: &str) -> bool {
        match self.seats.by_name.remove(key) {
            Some(id) => {
                self.seats.unqueue(&id);
                self.seats.by_id.remove(&id).is_some()
            }
            None => false,
        }
    }

    pub(crate) fn rebind_seats(&mut self, _key: &str, _old: &str, _new: &str) {
        // The PIN hash a session was made with is kept in the registry row (fi-registry v5); a
        // re-hash under a new pepper is checked there (`App::game_caller`).
    }

    /// Whether `key` holds a seated game session.
    pub fn has_seat_session(&self, key: &str) -> bool {
        self.seats
            .by_name
            .get(key)
            .and_then(|id| self.seats.by_id.get(id))
            .is_some_and(|s| s.seated)
    }

    /// `PUT /seat/v1/sessions/{id}/activity` after the session was heard (§10.6): stores `mode`
    /// unless it is the stored one or the previous change is under [`ACTIVITY_MIN_MS`] old.
    pub fn report_mode(&mut self, id: &str, mode: &str, now: i64) -> ModeReport {
        let Some(s) = self.seats.by_id.get_mut(id) else {
            return ModeReport::Unchanged;
        };
        if s.mode.as_ref().is_some_and(|(m, _)| m == mode) {
            return ModeReport::Unchanged;
        }
        if let Some(at) = s.mode_changed_ms
            && now - at < MODE_MIN_MS
        {
            return ModeReport::TooSoon(MODE_MIN_MS - (now - at));
        }
        s.mode = Some((mode.to_owned(), now));
        s.mode_changed_ms = Some(now);
        self.bump();
        ModeReport::Set
    }

    /// `key`'s seated session: (game, seated since, the reported mode and when it was set).
    pub(crate) fn seated_session(&self, key: &str) -> Option<SeatedSession<'_>> {
        let s = self
            .seats
            .by_name
            .get(key)
            .and_then(|id| self.seats.by_id.get(id))
            .filter(|s| s.seated)?;
        Some((
            s.game.as_str(),
            s.since_ms,
            s.mode.as_ref().map(|(m, at)| (m.as_str(), *at)),
        ))
    }

    /// The game of `key`'s session in memory.
    pub fn session_game(&self, key: &str) -> Option<String> {
        let id = self.seats.by_name.get(key)?;
        self.seats.by_id.get(id).map(|s| s.game.clone())
    }

    /// Seated sessions silent past [`SESSION_TIMEOUT_MS`] become idle; queued ones silent past
    /// [`QUEUE_STALE_MS`] leave the queue (idle). Idle sessions stay known (their keys live 24 h
    /// in the registry).
    pub(crate) fn sweep_seats(&mut self, now: i64) {
        let mut changed = false;
        let ids: Vec<String> = self.seats.by_id.keys().cloned().collect();
        for id in ids {
            let Some(s) = self.seats.by_id.get(&id).cloned() else {
                continue;
            };
            if s.seated && now - s.last_ms > TIMEOUT_MS {
                if let Some(x) = self.seats.by_id.get_mut(&id) {
                    x.seated = false;
                    // A lapsed seat forgets what the game was doing (§10.6).
                    x.mode = None;
                }
                changed = true;
            } else if s.queued && now - s.last_ms > STALE_MS {
                self.seats.unqueue(&id);
            }
        }
        if changed {
            self.bump();
        }
        self.offer_seats(now);
    }

    /// Every session seated or queued: (name key, game, seated, since) for the management API's
    /// players (ADMIN_API.md §4.2). Idle sessions hold nothing and are left out.
    pub fn session_listing(&self) -> Vec<(String, String, bool, i64)> {
        self.seats
            .by_id
            .values()
            .filter(|s| s.seated || s.queued)
            .map(|s| (s.key.clone(), s.game.clone(), s.seated, s.since_ms))
            .collect()
    }

    /// Names playing: a seated game session, a lobby seat or a hosted lobby (`status.seated`
    /// counts seated game sessions only, [`Self::seat_counts`]).
    pub fn seated_count(&self) -> u32 {
        self.seats.seated()
    }

    /// Open lobbies by `"<game>-<kind>"` (`status.lobbies`; v1.5 kinds `open`/`private`).
    pub fn lobby_counts(&self) -> std::collections::BTreeMap<String, u32> {
        let mut out = std::collections::BTreeMap::new();
        for l in self.lobbies.values() {
            *out.entry(format!("{}-{}", l.game, l.kind())).or_insert(0) += 1;
        }
        out
    }
}
