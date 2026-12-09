//! The one-time seed of the registry from production's names and friendships (REGISTRY_API.md §2.1,
//! §2.2, §7; SERVER_PLAN.md §6 steps 3-4, each its own owner go; never during the OD-253 freeze).
//!
//! The export is a JSON file made from a read-only SQL session (Q-S3), age-encrypted in
//! between and deleted after the import. Its shape ([`SeedExport`]) is this crate's, not a wire
//! contract: one row per account (its Azimuth identity only, Q-S1) and the accepted friendships
//! between accounts.
//!
//! Rules:
//!
//! - Names follow the production rule (1-20 ASCII letters or digits, the first a letter); a name
//!   over 15 is cut to its first 15. Accounts are taken oldest first (`createdAtMs`, then
//!   `accountId`): the oldest keeps the (cut) name, a later clash gets the lowest free `Name2`,
//!   `Name3`, … with the digits kept inside the 15 (OD-120's rule, owner 2026-11-20 "Cut to 15,
//!   Name2 on clash"). A name already registered on the VM is a clash too. **A reserved name
//!   (`Admin`, `Official`, `Lobby`, ...) is refused, never renamed** (owner 2026-11-20, "Refuse
//!   it"): the profile is imported with **no gamertag** (`needs_name`), and its owner picks one at
//!   R1's PIN card (REGISTRY_API.md §2.1, §7).
//! - XUIDs and profile ids are kept: FH2 is required, FM5 is minted when absent. Any imported XUID
//!   at or above `REGISTRY_FLOOR`, a duplicate XUID or profile id, a malformed id, or one already
//!   used or retired on the VM refuses the **whole** import (nothing is written).
//! - One random PIN per name ([`crate::pin::mint`]), stored as its peppered hash; the plain PIN
//!   goes only to the [`PinSink`] (the sealed `pin_handout` row of §7, written by the handout
//!   step). The import never logs or returns a PIN.
//! - Friendships between two imported accounts become accepted edges; others are counted and
//!   skipped, and so is an edge past `FRIENDS_MAX` on either side.
//!
//! The import is one transaction: all or nothing. The PINs reach the [`PinSink`] only **after**
//! that transaction committed (B1 security review #10), so a refused or rolled-back import never
//! hands out a PIN of a name that does not exist. A sink failure after the commit is
//! [`SeedError::Sink`] with the names already imported: the owner re-runs the handout step (or
//! resets the names); the sink must be idempotent per xuid.

use crate::name_key;
use crate::pin::{self, StoredPin};
use crate::secrets::Peppers;
use crate::store::{Registry, StoreError};
use fi_protocol::registry::{NAME_MAX, REGISTRY_FLOOR};
use fi_protocol::seat::FRIENDS_MAX;
use serde::Deserialize;
use std::collections::{HashMap, HashSet};

/// The production name rule's longest name (OD-120).
pub const PRODUCTION_NAME_MAX: usize = 20;
/// The export format version this crate reads.
pub const SEED_VERSION: u32 = 1;

/// The seed export file.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SeedExport {
    /// [`SEED_VERSION`].
    pub version: u32,
    /// One per account (its Azimuth identity).
    pub profiles: Vec<SeedProfile>,
    /// Accepted friendships between accounts.
    #[serde(default)]
    pub friendships: Vec<SeedFriendship>,
}

/// One account of the export.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SeedProfile {
    /// The production account id (the seed-time join key; not stored).
    pub account_id: String,
    /// The Azimuth identity's gamertag.
    pub gamertag: String,
    /// The account's creation (Unix ms): the oldest keeps a clashing name.
    pub created_at_ms: i64,
    /// The Azimuth identity's XUID, decimal.
    pub fh2_xuid: String,
    /// Its production profile id, when it has one.
    #[serde(default)]
    pub fh2_profile_id: Option<String>,
    /// The account's FM5 career XUID, when it has one.
    #[serde(default)]
    pub fm5_xuid: Option<String>,
    /// Its production profile id.
    #[serde(default)]
    pub fm5_profile_id: Option<String>,
}

/// One accepted friendship of the export.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SeedFriendship {
    /// One account id.
    pub a: String,
    /// The other.
    pub b: String,
}

/// Where the minted PINs go (the sealed handout, §7). Never a log.
pub trait PinSink {
    /// Takes the plain PIN of the imported name holding FH2 `xuid`.
    fn minted(&mut self, xuid: u64, gamertag: &str, pin: &str) -> Result<(), String>;
}

/// Why an import was refused (nothing was written).
#[derive(Debug, thiserror::Error)]
pub enum SeedError {
    /// Another export version.
    #[error("unsupported seed version")]
    Version,
    /// An imported XUID at or above `REGISTRY_FLOOR` (names the account id only).
    #[error("account {0}: an imported XUID is at or above REGISTRY_FLOOR")]
    XuidAboveFloor(String),
    /// A malformed XUID or profile id.
    #[error("account {0}: malformed id")]
    BadId(String),
    /// A XUID or profile id twice in the export, or already used or retired on the VM.
    #[error("account {0}: duplicate or already used id")]
    DuplicateId(String),
    /// An account id twice.
    #[error("account {0}: twice in the export")]
    DuplicateAccount(String),
    /// The PIN could not be minted or hashed.
    #[error("the PIN could not be minted")]
    Pin,
    /// The sink refused a PIN.
    #[error("the PIN sink failed: {0}")]
    Sink(String),
    /// The store failed.
    #[error(transparent)]
    Store(#[from] StoreError),
}

impl From<rusqlite::Error> for SeedError {
    fn from(e: rusqlite::Error) -> Self {
        Self::Store(StoreError::from(e))
    }
}

/// What an import did (account ids and counts only; no name, PIN or XUID).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SeedReport {
    /// Names imported.
    pub imported: usize,
    /// Account ids whose name changed (cut to 15, or `Name2` on a clash).
    pub renamed: Vec<String>,
    /// Account ids imported **without a name** (a reserved name): `needs_name` until R1's PIN card
    /// claims one.
    pub nameless: Vec<String>,
    /// `(account id, reason)` of accounts not imported (a name the production rule refuses).
    pub skipped: Vec<(String, &'static str)>,
    /// Accepted edges written.
    pub edges: usize,
    /// Edges skipped (an unknown account, a self edge, a duplicate, or past `FRIENDS_MAX`).
    pub edges_skipped: usize,
}

fn production_name_ok(name: &str) -> bool {
    (1..=PRODUCTION_NAME_MAX).contains(&name.len())
        && name.bytes().all(|b| b.is_ascii_alphanumeric())
        && name.as_bytes()[0].is_ascii_alphabetic()
}

fn parse_xuid(account: &str, text: &str) -> Result<u64, SeedError> {
    let x: u64 = text
        .parse()
        .ok()
        .filter(|x| *x > 0 && text.bytes().all(|b| b.is_ascii_digit()))
        .ok_or_else(|| SeedError::BadId(account.to_owned()))?;
    if x >= REGISTRY_FLOOR {
        return Err(SeedError::XuidAboveFloor(account.to_owned()));
    }
    Ok(x)
}

fn parse_profile_id(account: &str, text: &Option<String>) -> Result<Option<String>, SeedError> {
    match text {
        None => Ok(None),
        Some(t) => uuid::Uuid::parse_str(t)
            .map(|u| Some(u.hyphenated().to_string()))
            .map_err(|_| SeedError::BadId(account.to_owned())),
    }
}

/// The name an account gets: the cut name, or the lowest free `NameN` inside 15 characters.
fn assign_name(wanted: &str, taken: &dyn Fn(&str) -> bool) -> String {
    let cut: String = wanted.chars().take(NAME_MAX).collect();
    if !taken(&cut) {
        return cut;
    }
    for n in 2u64.. {
        let suffix = n.to_string();
        let keep = NAME_MAX.saturating_sub(suffix.len()).min(cut.len());
        let candidate = format!("{}{suffix}", &cut[..keep]);
        if !taken(&candidate) {
            return candidate;
        }
    }
    unreachable!("the integers are not exhausted")
}

/// Imports `export` into `registry`, minting one PIN per name into `sink`.
pub fn import(
    registry: &mut Registry,
    export: &SeedExport,
    peppers: &Peppers,
    sink: &mut dyn PinSink,
    now: i64,
) -> Result<SeedReport, SeedError> {
    if export.version != SEED_VERSION {
        return Err(SeedError::Version);
    }
    let mut report = SeedReport::default();
    // Validate every id first, so a bad export writes nothing.
    let mut accounts = HashSet::new();
    let mut xuids = HashSet::new();
    let mut pids = HashSet::new();
    struct Parsed<'a> {
        row: &'a SeedProfile,
        fh2: u64,
        fh2_pid: Option<String>,
        fm5: Option<u64>,
        fm5_pid: Option<String>,
    }
    let mut parsed = Vec::with_capacity(export.profiles.len());
    for row in &export.profiles {
        let acc = row.account_id.as_str();
        if !accounts.insert(acc) {
            return Err(SeedError::DuplicateAccount(acc.to_owned()));
        }
        let fh2 = parse_xuid(acc, &row.fh2_xuid)?;
        let fm5 = row
            .fm5_xuid
            .as_deref()
            .map(|x| parse_xuid(acc, x))
            .transpose()?;
        let fh2_pid = parse_profile_id(acc, &row.fh2_profile_id)?;
        let fm5_pid = parse_profile_id(acc, &row.fm5_profile_id)?;
        // CR-S146: production gives an account one XUID (and possibly one profile id) for every
        // game, so the same id may repeat inside one account; across two accounts it refuses.
        let own_xuids: HashSet<u64> = std::iter::once(fh2).chain(fm5).collect();
        for x in own_xuids {
            if !xuids.insert(x) {
                return Err(SeedError::DuplicateId(acc.to_owned()));
            }
        }
        let own_pids: HashSet<&String> = [&fh2_pid, &fm5_pid].into_iter().flatten().collect();
        for p in own_pids {
            if !pids.insert(p.clone()) {
                return Err(SeedError::DuplicateId(acc.to_owned()));
            }
        }
        parsed.push(Parsed {
            row,
            fh2,
            fh2_pid,
            fm5,
            fm5_pid,
        });
    }
    parsed.sort_by(|a, b| {
        (a.row.created_at_ms, &a.row.account_id).cmp(&(b.row.created_at_ms, &b.row.account_id))
    });

    let reserved_keys = registry.reserved_keys();

    let mut minted: Vec<(u64, String, String)> = Vec::new();
    let tx = registry.transaction()?;
    for p in &parsed {
        let ids_used = Registry::tx_xuid_used(&tx, p.fh2)?
            || p.fm5
                .map(|x| Registry::tx_xuid_used(&tx, x))
                .transpose()?
                .unwrap_or(false)
            || p.fh2_pid
                .as_deref()
                .map(|i| Registry::tx_pid_used(&tx, i))
                .transpose()?
                .unwrap_or(false)
            || p.fm5_pid
                .as_deref()
                .map(|i| Registry::tx_pid_used(&tx, i))
                .transpose()?
                .unwrap_or(false);
        if ids_used {
            return Err(SeedError::DuplicateId(p.row.account_id.clone()));
        }
    }
    let mut assigned: HashSet<String> = HashSet::new();
    let mut key_of: HashMap<&str, String> = HashMap::new();
    for p in &parsed {
        if !production_name_ok(&p.row.gamertag) {
            report.skipped.push((p.row.account_id.clone(), "name"));
            continue;
        }
        let taken = |candidate: &str| {
            let k = name_key(candidate);
            assigned.contains(&k)
                || reserved_keys.contains(&k)
                || Registry::tx_name_used(&tx, &k).unwrap_or(true)
        };
        let cut: String = p.row.gamertag.chars().take(NAME_MAX).collect();
        let nameless = reserved_keys.contains(&name_key(&cut));
        let name = if nameless {
            String::new()
        } else {
            assign_name(&p.row.gamertag, &taken)
        };
        if nameless {
            report.nameless.push(p.row.account_id.clone());
        } else if name != p.row.gamertag {
            report.renamed.push(p.row.account_id.clone());
        }
        let plain = pin::mint().map_err(|_| SeedError::Pin)?;
        let stored: StoredPin = pin::hash(peppers, &plain).map_err(|_| SeedError::Pin)?;
        let ids = [
            ("fh2", Some(p.fh2), p.fh2_pid.clone()),
            ("fm5", p.fm5, p.fm5_pid.clone()),
        ];
        let key = Registry::insert_imported(
            &tx,
            &name,
            p.fh2,
            &stored,
            &ids,
            p.row.created_at_ms.min(now),
        )?;
        minted.push((p.fh2, name.clone(), plain));
        if !nameless {
            assigned.insert(key.clone());
        }
        key_of.insert(p.row.account_id.as_str(), key);
        report.imported += 1;
    }
    for f in &export.friendships {
        let (Some(a), Some(b)) = (key_of.get(f.a.as_str()), key_of.get(f.b.as_str())) else {
            report.edges_skipped += 1;
            continue;
        };
        if a == b
            || Registry::tx_count_accepted(&tx, a)? >= FRIENDS_MAX
            || Registry::tx_count_accepted(&tx, b)? >= FRIENDS_MAX
            || !Registry::insert_edge(&tx, a, b, now)?
        {
            report.edges_skipped += 1;
            continue;
        }
        report.edges += 1;
    }
    tx.commit()?;
    for (xuid, name, plain) in &minted {
        sink.minted(*xuid, name, plain).map_err(SeedError::Sink)?;
    }
    Ok(report)
}
