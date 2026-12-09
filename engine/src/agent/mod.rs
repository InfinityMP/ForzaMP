// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-only; see LICENSE and NOTICE.
// Written for ForzaMP; fh2-mods (conner-mcvay, MIT) used as inspiration and reference; no code copied.
//! `lobby-engine agent`: the world agent of a Worlds host (WORLDS_OFFICIAL.md §1, §4, §5;
//! DEDICATED_SERVER.md §16). It is the "host's launcher" of official worlds:
//!
//!   - `config`: the settings (`FI_WORLDS_*` and their options), validated before anything starts;
//!   - `sign`: the `FI-World-Agent` signature of every call (WORLDS_OFFICIAL.md §4.1);
//!   - `private`: a private official world's fields (WORLDS_OFFICIAL.md §12.8b);
//!   - `catalog`: the server-side game catalog, read-only (`catalog.set`, `catalog.parts`);
//!   - `engine`: the engine child (`lobby-engine serve --profile public`) and its control channel
//!     (a Unix socket the engine listens on; on Windows a named pipe the agent creates, `pipe_server`);
//!   - `http`: the signed calls to MATCHMAKING_API §2.9;
//!   - `run`: the supervisor and the placement loop.
//!
//! It runs on Linux (an Official Lobbies VM, or under `forzamp-server`) and on Windows (under
//! `forzamp-server`, SERVER.md §8).
//!
//! **Stop.** The agent stops gracefully (every world `DELETE`d, the engine's `shutdown`, exit 0)
//! on SIGTERM or SIGINT (Unix), and on every OS when its standard input is a pipe and that pipe
//! reaches EOF or carries a `stop` line: the parent closes the agent's stdin to stop it (the
//! node does so on Linux and Windows, where there is no SIGTERM). A standard input that is not a
//! pipe (a terminal, `/dev/null` under systemd, `NUL`) is not watched.

pub mod config;
pub mod private;
pub mod sign;

pub mod catalog;
mod engine;
mod http;
#[cfg(windows)]
mod pipe_server;
mod run;

/// The agent's exit codes.
pub mod exit {
    /// Stopped (SIGTERM/SIGINT, or its stdin pipe closed) after closing its worlds.
    pub const OK: i32 = 0;
    /// A setting is invalid (`agent.config.invalid {field}`).
    pub const CONFIG: i32 = 2;
    /// Another controller holds the engine's control socket (a second agent on this VM).
    pub const ENGINE_BUSY: i32 = 3;
}

/// Runs the agent with its arguments (after `agent`) and an environment reader; returns the exit
/// code.
pub fn main(args: &[String], env: &dyn Fn(&str) -> Option<String>) -> i32 {
    use crate::{log, log_ids};
    let cfg = match config::parse(args, env) {
        Ok(c) => c,
        Err(field) => {
            log::error(log_ids::AGENT_CONFIG_INVALID)
                .field("field", field)
                .emit();
            return exit::CONFIG;
        }
    };
    run::run(cfg)
}

/// A random (version 4) UUID, canonical lowercase: client-minted world ids and idempotency keys.
pub fn uuid_v4() -> String {
    let mut b = [0u8; 16];
    if getrandom::fill(&mut b).is_err() {
        // no randomness is no identity; the caller's retry mints again
        let t = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        b = t.to_le_bytes();
    }
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let h = sign::hex(&b);
    format!(
        "{}-{}-{}-{}-{}",
        &h[0..8],
        &h[8..12],
        &h[12..16],
        &h[16..20],
        &h[20..32]
    )
}

#[cfg(test)]
mod tests {
    #[test]
    fn minted_ids_are_canonical_v4_uuids() {
        let a = super::uuid_v4();
        let b = super::uuid_v4();
        assert_ne!(a, b);
        assert!(crate::core::grant::uuid(&a), "{a}");
        assert_eq!(&a[14..15], "4");
        assert!(matches!(&a[19..20], "8" | "9" | "a" | "b"), "{a}");
    }
}
