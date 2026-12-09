//! The periodic tasks of the server (DESIGN.md §7.5 last row, §7.6; OD-254 M2 S8): tokio
//! intervals inside `forzamp-server` in place of production's scheduled `fi-cli` jobs.
//!
//! | Task | Every | What |
//! | --- | --- | --- |
//! | `reports` | hour | reports filed more than 90 days ago are deleted |
//! | `sessions` | 15 min | game session keys unused for 24 h are deleted |
//! | `facts` | hour | idempotency facts older than [`FACT_KEEP_MS`] (30 days) are deleted |
//! | `freeroam` | minute | dead free-roam documents and tickets are dropped |
//! | `checkpoint` | 5 min | `wal_checkpoint(PASSIVE)` of both databases (never waits; the stop truncates) |
//! | `backup` | hour check | the daily automatic backup when none is 24 h old; the 7 newest kept |
//!
//! The clock is the seat service's ([`fi_lobby::App::now`], a fake one in tests): [`Tasks::run_due`]
//! takes it from there, runs what is due and answers what it did, so tests advance a clock instead
//! of waiting. Each run logs one line `periodic task` with its counts (ids and counts only; a run
//! that changed nothing logs at `debug`, so a quiet server's ring is not buried).

use crate::Node;
use crate::data::Folder;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

const MINUTE: i64 = 60_000;
const HOUR: i64 = 60 * MINUTE;
const DAY: i64 = 24 * HOUR;

/// Idempotency facts are kept 30 days: a game's retry of one request comes within minutes, so
/// this is far past any replay window.
pub const FACT_KEEP_MS: i64 = 30 * DAY;

/// One task's name and interval (ms).
const SCHEDULE: [(&str, i64); 6] = [
    ("reports", HOUR),
    ("sessions", 15 * MINUTE),
    ("facts", HOUR),
    ("freeroam", MINUTE),
    ("checkpoint", 5 * MINUTE),
    ("backup", HOUR),
];

/// What one run did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Run {
    /// The task's name (the table above).
    pub task: &'static str,
    /// What it counted: `deleted`, `dropped`, `bytes`, …
    pub counts: Vec<(&'static str, u64)>,
    /// It failed (logged at `error`).
    pub failed: bool,
}

impl Run {
    /// A count by name.
    pub fn count(&self, name: &str) -> u64 {
        self.counts
            .iter()
            .find(|(n, _)| *n == name)
            .map_or(0, |(_, v)| *v)
    }
    fn log(&self) {
        let c = |n| self.count(n);
        let busy = self.counts.iter().any(|(n, v)| *n != "ok" && *v > 0);
        macro_rules! line {
            ($lvl:ident) => {
                tracing::$lvl!(
                    task = self.task,
                    deleted = c("deleted"),
                    dropped = c("dropped"),
                    bytes = c("bytes"),
                    registry = c("registry"),
                    game = c("game"),
                    "periodic task"
                )
            };
        }
        if self.failed {
            tracing::error!(task = self.task, "periodic task failed");
        } else if busy {
            line!(info);
        } else {
            line!(debug);
        }
    }
}

/// The scheduler: when each task last ran, and what it needs.
pub struct Tasks {
    node: Node,
    folder: Folder,
    next: Mutex<BTreeMap<&'static str, i64>>,
}

impl Tasks {
    /// Starts the schedule at `now`: the sweeps are due at once (as the start's sweep was), the
    /// checkpoint after its interval, the first backup check `backup_delay` after the start.
    pub fn new(node: Node, folder: Folder, now: i64, backup_delay: Duration) -> Arc<Self> {
        crate::backup::clean_stale(&folder);
        let mut next = BTreeMap::new();
        for (name, every) in SCHEDULE {
            let first = match name {
                "checkpoint" => now + every,
                "backup" => now + i64::try_from(backup_delay.as_millis()).unwrap_or(i64::MAX),
                _ => now,
            };
            next.insert(name, first);
        }
        Arc::new(Tasks {
            node,
            folder,
            next: Mutex::new(next),
        })
    }

    /// Runs every task due at `now` (the seat clock) and answers what each did.
    pub async fn run_due(&self, now: i64) -> Vec<Run> {
        let due: Vec<&'static str> = {
            let mut n = self.next.lock().unwrap_or_else(|p| p.into_inner());
            let mut due = Vec::new();
            for (name, every) in SCHEDULE {
                if n.get(name).is_some_and(|t| *t <= now) {
                    n.insert(name, now + every);
                    due.push(name);
                }
            }
            due
        };
        let mut out = Vec::new();
        for name in due {
            if let Some(run) = self.run(name, now).await {
                run.log();
                out.push(run);
            }
        }
        out
    }

    fn done(task: &'static str, counts: Vec<(&'static str, u64)>) -> Option<Run> {
        Some(Run {
            task,
            counts,
            failed: false,
        })
    }

    fn failed(task: &'static str) -> Option<Run> {
        Some(Run {
            task,
            counts: Vec::new(),
            failed: true,
        })
    }

    async fn run(&self, task: &'static str, now: i64) -> Option<Run> {
        let lobby = self.node.lobby.clone();
        match task {
            "reports" => {
                match tokio::task::spawn_blocking(move || lobby.sweep_reports(now)).await {
                    Ok(Ok(n)) => Self::done(task, vec![("deleted", n as u64)]),
                    _ => Self::failed(task),
                }
            }
            "sessions" => {
                match tokio::task::spawn_blocking(move || lobby.sweep_sessions(now)).await {
                    Ok(Ok(n)) => Self::done(task, vec![("deleted", n as u64)]),
                    _ => Self::failed(task),
                }
            }
            "facts" => {
                // Every game store file's facts (`game.sqlite`, `game-fh3.sqlite`).
                let before = now - FACT_KEEP_MS;
                let mut deleted = 0;
                for (_, store) in self.node.game.stores() {
                    match store
                        .write::<u64, fi_store::Error, _>(move |db| db.expire_facts(before))
                        .await
                    {
                        Ok(n) => deleted += n,
                        Err(_) => return Self::failed(task),
                    }
                }
                Self::done(task, vec![("deleted", deleted)])
            }
            "freeroam" => {
                match tokio::task::spawn_blocking(move || lobby.purge_freeroam(now)).await {
                    Ok(n) => Self::done(task, vec![("dropped", n as u64)]),
                    Err(_) => Self::failed(task),
                }
            }
            "checkpoint" => {
                let plane = self.node.game.clone();
                let r = tokio::task::spawn_blocking(move || {
                    let game = plane
                        .stores()
                        .all(|(_, store)| store.checkpoint_blocking().is_ok());
                    let registry = lobby.registry().checkpoint().is_ok();
                    (registry, game)
                })
                .await;
                match r {
                    // `ok` marks a quiet run: 1 each when it worked.
                    Ok((true, true)) => {
                        Self::done(task, vec![("ok", 1), ("registry", 0), ("game", 0)])
                    }
                    _ => Self::failed(task),
                }
            }
            "backup" => self.backup(now).await,
            _ => None,
        }
    }

    /// The daily automatic backup, when none of the automatic kind is 24 h old.
    async fn backup(&self, now: i64) -> Option<Run> {
        let newest = crate::backup::list(&self.folder)
            .into_iter()
            .find(|b| b.automatic)
            .map_or(i64::MIN, |b| {
                i64::try_from(b.created_at).unwrap_or(0) * 1000
            });
        if newest != i64::MIN && newest.saturating_add(DAY) > now {
            return Self::done("backup", vec![("ok", 1)]);
        }
        // A manual backup running right now: the next hourly check tries again.
        let running = crate::backup::Running::take(&self.folder)?;
        let folder = self.folder.clone();
        let made = tokio::task::spawn_blocking(move || {
            let _held = running;
            crate::backup::create_managed(&folder, now, true)
        })
        .await;
        match made {
            Ok(Ok(info)) => {
                tracing::info!(action = "backup", target = %info.id, via = "task", "admin action");
                Self::done("backup", vec![("bytes", info.bytes)])
            }
            Ok(Err(e)) => {
                tracing::error!(reason = %e, "automatic backup failed");
                Self::failed("backup")
            }
            Err(_) => Self::failed("backup"),
        }
    }

    /// Runs the schedule on the seat clock, checking every second, until the handle is aborted.
    pub fn spawn(self: Arc<Self>) -> tokio::task::JoinHandle<()> {
        tokio::spawn(async move {
            let mut every = tokio::time::interval(Duration::from_secs(1));
            every.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                every.tick().await;
                let now = self.node.lobby.now();
                self.run_due(now).await;
            }
        })
    }
}
