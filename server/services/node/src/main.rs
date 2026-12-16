//! `forzamp-server` (SERVER.md §1): one file, several roles.
//!
//! ```text
//! forzamp-server [host] [flags]          run the server (SERVER.md §6)
//! forzamp-server engine <engine args>    the Lobby Engine (child role; never by hand)
//! forzamp-server serve <engine args>     the same, as the engine's agent re-executes it
//! forzamp-server admin <command> …       the owner CLI (SERVER.md §10)
//! forzamp-server check [flags] [--json]  local binds and UPnP (SERVER.md §10)
//! forzamp-server config [key=value …]    shows or changes server.toml (SERVER.md §10)
//! forzamp-server gamedata build …        game data from an install (SERVER.md §4.3)
//! forzamp-server --version
//! ```

use lobby_engine::alloc::CountingAlloc;

// The engine's memory budget reads real bytes in the engine role (CR-S163 item 2); in the host
// role it only counts.
#[global_allocator]
static ALLOC: CountingAlloc = CountingAlloc;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    // The engine roles come first, before any thread exists: `serve_main` reads and removes the
    // control secret from the environment (CR-S163 item 1).
    match args.first().map(String::as_str) {
        Some("engine") => std::process::exit(lobby_engine::serve_main(&args[1..])),
        Some("serve") => std::process::exit(lobby_engine::serve_main(&args)),
        _ => {}
    }
    std::process::exit(fi_node::cli::main(args));
}
