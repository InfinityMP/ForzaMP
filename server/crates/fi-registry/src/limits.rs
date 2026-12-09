//! Sliding-window counters for the memory buckets of REGISTRY_API.md §1 and LOBBY_API.md §3-§5
//! (`reg.name`, `reg.create`, `reg.verify`, `reg.fail`, `friends.write`, `lobby.*`, and the VM-wide
//! global caps). Memory only: a restart forgets them, as the contract says. Keys are ip_hashes,
//! name keys or session ids, never addresses (ip_hash already keys IPv6 by its /48, REGISTRY_API.md
//! §1). The number of keys is bounded: past [`MAX_KEYS`] only expired keys are dropped; a table
//! still full of live keys fails closed (a new key is refused with the window's span, 429), so an
//! attacker filling it can never evict a live counter and reset someone's limit.

use std::collections::{HashMap, VecDeque};

/// Most keys one window remembers.
pub const MAX_KEYS: usize = 100_000;

/// `limit` hits per `span_ms` per key.
#[derive(Debug)]
pub struct Window {
    limit: u32,
    span_ms: i64,
    hits: HashMap<String, VecDeque<i64>>,
}

impl Window {
    /// A window of `limit` hits per `span_secs`.
    pub fn new(limit: u32, span_secs: i64) -> Self {
        Self {
            limit,
            span_ms: span_secs * 1000,
            hits: HashMap::new(),
        }
    }

    fn prune(q: &mut VecDeque<i64>, now: i64, span_ms: i64) {
        while q.front().is_some_and(|&t| t <= now - span_ms) {
            q.pop_front();
        }
    }

    /// Hits of `key` inside the window at `now`.
    pub fn count(&mut self, key: &str, now: i64) -> u32 {
        let span = self.span_ms;
        match self.hits.get_mut(key) {
            Some(q) => {
                Self::prune(q, now, span);
                u32::try_from(q.len()).unwrap_or(u32::MAX)
            }
            None => 0,
        }
    }

    /// `Some(seconds until a hit is allowed again)` when `key` is at its limit, or when `key` is
    /// new and the table is full of live keys (fail closed).
    pub fn exceeded(&mut self, key: &str, now: i64) -> Option<u64> {
        if !self.hits.contains_key(key) && self.hits.len() >= MAX_KEYS {
            self.shed(now);
            if self.hits.len() >= MAX_KEYS {
                return Some(
                    u64::try_from((self.span_ms + 999) / 1000)
                        .unwrap_or(1)
                        .max(1),
                );
            }
        }
        if self.count(key, now) < self.limit {
            return None;
        }
        let oldest = self.hits.get(key).and_then(|q| q.front().copied())?;
        let wait_ms = (oldest + self.span_ms - now).max(1);
        Some(u64::try_from((wait_ms + 999) / 1000).unwrap_or(1))
    }

    /// Records a hit of `key` (dropped when the table is full of live keys: callers check
    /// [`Self::exceeded`] first, which refuses that case).
    pub fn hit(&mut self, key: &str, now: i64) {
        if !self.hits.contains_key(key) && self.hits.len() >= MAX_KEYS {
            self.shed(now);
            if self.hits.len() >= MAX_KEYS {
                return;
            }
        }
        let q = self.hits.entry(key.to_owned()).or_default();
        q.push_back(now);
        // A key never needs more than `limit` entries to answer.
        while q.len() > self.limit as usize {
            q.pop_front();
        }
    }

    /// [`Self::exceeded`], then [`Self::hit`] when allowed.
    pub fn take(&mut self, key: &str, now: i64) -> Result<(), u64> {
        if let Some(wait) = self.exceeded(key, now) {
            return Err(wait);
        }
        self.hit(key, now);
        Ok(())
    }

    /// Removes one hit of `key` recorded at `at` (a reservation released: the attempt it held
    /// turned out not to count, e.g. a correct PIN). Nothing when it is gone already.
    pub fn release(&mut self, key: &str, at: i64) {
        if let Some(q) = self.hits.get_mut(key) {
            if let Some(pos) = q.iter().rposition(|&t| t == at) {
                q.remove(pos);
            }
            if q.is_empty() {
                self.hits.remove(key);
            }
        }
    }

    /// Drops expired keys only (never a live one).
    fn shed(&mut self, now: i64) {
        let span = self.span_ms;
        self.hits.retain(|_, q| {
            Self::prune(q, now, span);
            !q.is_empty()
        });
    }

    /// Keys remembered (tests and diagnostics).
    pub fn len(&self) -> usize {
        self.hits.len()
    }

    /// No key remembered.
    pub fn is_empty(&self) -> bool {
        self.hits.is_empty()
    }
}
