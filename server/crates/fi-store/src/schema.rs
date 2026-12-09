//! The schema of `game.sqlite`, "game v1" (OD-254; DESIGN.md §7.3-§7.6, SERVER.md §3, §12).
//!
//! Forward migrations, embedded, applied in order, never edited once a release contains them;
//! SQLite's `user_version` is the number applied and `application_id` is [`APPLICATION_ID`]. A
//! file of a newer schema is refused before anything opens it for writing. The game schema starts
//! at version 1: no production migration history is carried.
//!
//! **Version 1 is assembled from the areas** ([`crate::area::AREAS`]: each area's `V1` in
//! `src/area/<area>.rs`, in that order). **Version 1 is frozen** (OD-254 M2 S9): it never changes
//! again, not even a comment. A change is a new version (`MIGRATIONS[1]`, ...), a forward migration
//! that alters the tables of a file already at version 1. [`FROZEN_V1_FINGERPRINT`] pins the text
//! and the test `v1_is_frozen` fails on any edit. A file made by a build before the freeze whose
//! v1 differed carries another [`v1_fingerprint`] (kept in `store_meta`) and is refused with
//! [`crate::OpenError::PreReleaseSchema`]: it never held the frozen tables, so a DEV server starts
//! over with a fresh `game.sqlite`.
//!
//! **One file, every player.** Every per-player row is keyed by the player's `xuid` (the game
//! session's XUID for the game, SEAT_API.md §10): the one-row tables (`game_logon`,
//! `game_profile`, `player_position`, `game_drivatar`) have `xuid` as their primary key, and
//! every key or unique constraint that assumed one owner leads with `xuid`. Blobs are BLOB columns
//! keyed by SHA-256. Types follow DESIGN.md §7.5: uuid → 16-byte BLOB, timestamptz → Unix
//! milliseconds, jsonb → TEXT checked with `json_valid` on write, bytea → BLOB.
//!
//! Car Clubs are shared by nature (a club, its members, invites and requests); their tables are
//! keyed as they were (`game_club_member.xuid`, one club per player). `fact` is the idempotency
//! table of every game write (a fact id is namespaced by the game session, so two players never
//! share one).

use crate::area::AREAS;

/// `PRAGMA application_id` of `game.sqlite` ("FIGM"): a SQLite file with another one is not a
/// game store.
pub const APPLICATION_ID: i32 = 0x4649_474D;

/// The store's own bookkeeping (not an area's): the v1 fingerprint while v1 is open.
const META: &str = "
CREATE TABLE store_meta (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL
) STRICT, WITHOUT ROWID;
";

/// The `store_meta` key of [`v1_fingerprint`].
pub const V1_FINGERPRINT_KEY: &str = "v1_fingerprint";

/// One migration: the SQL batches it runs, in order, in one transaction.
pub type Migration = fn() -> Vec<&'static str>;

fn game_v1() -> Vec<&'static str> {
    std::iter::once(META)
        .chain(AREAS.iter().map(|a| a.v1))
        .collect()
}

/// The migrations; `MIGRATIONS[i]` takes `user_version` from `i` to `i + 1`.
pub const MIGRATIONS: &[Migration] = &[game_v1];

/// The schema version this build writes.
pub const GAME_SCHEMA: u32 = MIGRATIONS.len() as u32;

/// The FNV-1a 64 hash of game v1's SQL as this build assembles it, in hex: two builds with the
/// same v1 agree, an edit of v1 does not.
pub fn v1_fingerprint() -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for part in game_v1() {
        for b in part.bytes().chain(std::iter::once(0)) {
            h ^= u64::from(b);
            h = h.wrapping_mul(0x0100_0000_01b3);
        }
    }
    format!("{h:016x}")
}

/// [`v1_fingerprint`] of the frozen game v1 (OD-254 M2 S9). Never edit it to make a test pass:
/// add a migration instead.
pub const FROZEN_V1_FINGERPRINT: &str = "27b4c42c29868168";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn v1_is_frozen() {
        assert_eq!(
            v1_fingerprint(),
            FROZEN_V1_FINGERPRINT,
            "game v1 is frozen: a schema change is a new migration (MIGRATIONS[1]), never an edit of an area's V1"
        );
    }
}
