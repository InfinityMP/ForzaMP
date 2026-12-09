// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-only; see LICENSE and NOTICE.
//! `lobby-engine`: the ForzaMP Lobby Engine (contract DEDICATED_SERVER.md §2, WORLDS_OFFICIAL.md §1). One binary,
//! one role per process; a thin caller of `lobby_engine::serve::serve_main` (OD-254, CR-S163):
//!
//! ```text
//! lobby-engine serve --profile private|public --control <endpoint> [options]   # the world engine
//! lobby-engine serve --version                 # also `lobby-engine --version`
//! lobby-engine serve --health --control unix:<path>
//! lobby-engine serve --probe-bind <port>
//! lobby-engine relay                           # not implemented yet: exit 7
//! lobby-engine agent [options]                 # the world agent (Linux and Windows)
//! ```

use lobby_engine::alloc::CountingAlloc;

#[global_allocator]
static ALLOC: CountingAlloc = CountingAlloc;

fn main() {
    // First thing, before any thread exists: `serve_main` removes the control secret from the environment.
    let args: Vec<String> = std::env::args().skip(1).collect();
    std::process::exit(lobby_engine::serve::serve_main(&args));
}
