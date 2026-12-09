//! The game store of `forzamp-server` (OD-254; DESIGN.md §7.3-§7.6; SERVER.md §3, §9, §12):
//! `game.sqlite`, everything the game sends (profiles, times, ghosts, liveries, storefront,
//! clubs), one file shared by every player of the server. Every per-player row is keyed by the
//! player's XUID ([`schema`]); the game plane (`fi-node`) filters and inserts by the caller's
//! XUID and reads other players' rows from the same tables. Formerly `fi-worlddb` (OD-254 M2 S1).
//!
//! One [`Store`] per process ([`store`]): one writer thread owning the read-write connection,
//! each write one `BEGIN IMMEDIATE` transaction ([`Store::write`]); [`store::READERS`] read-only
//! connections for the reads ([`Store::read`]). WAL, `synchronous=NORMAL`, `foreign_keys=ON`, a
//! busy timeout, a WAL size limit; `application_id`, `user_version` and the pre-release v1
//! fingerprint checked before the file is opened for writing. Every store method takes "now" as
//! an argument. No transaction spans another file (the registry is `fi-registry`'s
//! `registry.sqlite`). The file is created `0600` when missing.
//!
//! **Layout for the M2 areas** ([`area`]): each area (core, profile, boards, ghosts, liveries,
//! storefront, clubs, inbox, drivatars, fm5) owns `src/area/<area>.rs`: its tables in game v1
//! (`V1`), its purge, and its store methods as it grows. Game v1 is those `V1`s
//! in [`area::AREAS`] order and is **frozen** (OD-254 M2 S9): a change is a new migration
//! ([`schema`]).
//!
//! Logs carry counts and reasons only, never a row value.

pub mod area;
pub mod schema;
pub mod store;

pub use store::{Db, Store, backup_file, check_file};

use std::fmt;

/// A storage failure (SQLite or the file system). Never carries a row value.
#[derive(Debug)]
pub enum Error {
    /// SQLite refused an operation.
    Sqlite(rusqlite::Error),
    /// A file operation failed.
    Io(std::io::Error),
    /// The store's thread is gone (the store is closing) or the job panicked.
    Gone,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Sqlite(e) => write!(f, "sqlite: {e}"),
            Error::Io(e) => write!(f, "io: {e}"),
            Error::Gone => f.write_str("the game store is closed"),
        }
    }
}

impl std::error::Error for Error {}

impl Error {
    /// A path-free cause for the logs: `io:<ErrorKind>[/os <n>]` or `sqlite:<extended code>`
    /// (`sqlite:other` for a rusqlite error without one). Never a path or a message.
    pub fn cause(&self) -> String {
        match self {
            Error::Io(e) => match e.raw_os_error() {
                Some(n) => format!("io:{:?}/os {n}", e.kind()),
                None => format!("io:{:?}", e.kind()),
            },
            Error::Sqlite(rusqlite::Error::SqliteFailure(f, _)) => {
                format!("sqlite:{}", f.extended_code)
            }
            Error::Sqlite(_) => "sqlite:other".to_owned(),
            Error::Gone => "store:gone".to_owned(),
        }
    }
}

impl From<rusqlite::Error> for Error {
    fn from(e: rusqlite::Error) -> Self {
        Error::Sqlite(e)
    }
}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error::Io(e)
    }
}

/// Why `game.sqlite` cannot be opened (`forzamp-server` exit 4, SERVER.md §12).
#[derive(Debug)]
pub enum OpenError {
    /// The file is not a game store (another SQLite file, or not SQLite at all).
    NotGameStore,
    /// The file is game v1 as an earlier pre-release build made it (before S9's freeze): its
    /// tables differ from this build's v1. Move it away; `registry.sqlite` is not affected.
    PreReleaseSchema,
    /// The file was written by a newer schema.
    NewerSchema {
        /// Its `user_version`.
        found: u32,
    },
    /// Storage failed.
    Store(Error),
}

impl OpenError {
    /// The stable reason for the logs.
    pub fn reason(&self) -> &'static str {
        match self {
            OpenError::NotGameStore => "not_game_store",
            OpenError::PreReleaseSchema => "pre_release_schema",
            OpenError::NewerSchema { .. } => "newer_schema",
            OpenError::Store(_) => "store",
        }
    }

    /// A path-free cause of a [`OpenError::Store`] for the logs; `None` for the other reasons.
    pub fn cause(&self) -> Option<String> {
        match self {
            OpenError::Store(e) => Some(e.cause()),
            _ => None,
        }
    }
}

impl fmt::Display for OpenError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            OpenError::NewerSchema { found } => write!(
                f,
                "game.sqlite is schema {found}, this server knows up to {}: use a newer forzamp-server",
                schema::GAME_SCHEMA
            ),
            OpenError::NotGameStore => f.write_str("game.sqlite is not a game store"),
            OpenError::PreReleaseSchema => f.write_str(
                "game.sqlite was made by an earlier pre-release build of game schema 1: move it away and start again (registry.sqlite is kept)",
            ),
            OpenError::Store(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for OpenError {}

impl From<Error> for OpenError {
    fn from(e: Error) -> Self {
        OpenError::Store(e)
    }
}

impl From<rusqlite::Error> for OpenError {
    fn from(e: rusqlite::Error) -> Self {
        match e.sqlite_error_code() {
            Some(rusqlite::ErrorCode::NotADatabase) => OpenError::NotGameStore,
            _ => OpenError::Store(Error::Sqlite(e)),
        }
    }
}

impl From<std::io::Error> for OpenError {
    fn from(e: std::io::Error) -> Self {
        OpenError::Store(Error::Io(e))
    }
}
