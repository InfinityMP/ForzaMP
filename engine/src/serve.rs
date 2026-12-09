// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-only; see LICENSE and NOTICE.
//! The engine's process entry as a library function (OD-254, CR-S163): everything `lobby-engine`'s `main` does, returning
//! the exit code instead of exiting, so another binary (the server's `engine` role) can embed the engine.
//!
//! An embedding binary must:
//!   1. call [`serve_main`] first thing in its `main`, before it spawns any thread (and before anything else reads the
//!      environment): the control secret (`cli::SECRET_ENV`) is read once and removed from the process environment
//!      here, which is only sound while no other thread exists. The `unsafe` stays in this crate;
//!   2. pass the arguments after the program name (`std::env::args().skip(1)`, or the tail after its own role word);
//!   3. optionally install [`crate::alloc::CountingAlloc`] as its `#[global_allocator]` (see that type) so the memory
//!      budget reads real bytes;
//!   4. keep `panic = "unwind"` in its release profile: a world's fault boundary catches the panic of its world.
//!
//! [`serve_main`] installs the process-wide panic hook (logging only) and the log sink; call it once per process.

use std::{io::Write, time::Duration};

use crate::{
    cli::{self, Command, Endpoint, Role},
    log, log_ids,
    net::{self, BindFailure},
    runtime::{self, exit},
};

/// Runs the engine role named by `args` (`serve ...`, `--version`, `agent ...`, `relay`) and returns the process exit
/// code. Behaves exactly as the `lobby-engine` binary. See the module docs for what the caller must guarantee.
pub fn serve_main(args: &[String]) -> i32 {
    // The secret is read once and removed from this process's environment before any other
    // thread exists (contract §3.1).
    let secret = std::env::var(cli::SECRET_ENV).ok();
    remove_secret_from_env();
    let args = match cli::parse_role(args) {
        Ok(Role::Serve(args)) => args,
        Ok(Role::Version) => return version(),
        Ok(Role::Agent(args)) => return agent(&args),
        Ok(Role::Unimplemented(role)) => {
            log::error(log_ids::DS_ROLE_UNIMPLEMENTED)
                .field("role", role)
                .emit();
            return exit::ROLE_UNIMPLEMENTED;
        }
        Err(field) => {
            log::error(log_ids::DS_CONFIG_INVALID)
                .field("field", field)
                .emit();
            return exit::CONFIG;
        }
    };
    let env = |name: &str| -> Option<String> {
        if name == cli::SECRET_ENV {
            secret.clone()
        } else {
            std::env::var(name).ok()
        }
    };
    let command = match cli::parse(&args, &env) {
        Ok(c) => c,
        Err(field) => {
            log::error(log_ids::DS_CONFIG_INVALID)
                .field("field", field)
                .emit();
            return exit::CONFIG;
        }
    };
    match command {
        Command::Version => version(),
        Command::ProbeBind(port) => probe_bind(port),
        Command::Health(endpoint) => health(&endpoint),
        Command::Run(rc) => {
            log::start(rc.log_level);
            install_panic_hook();
            let code = runtime::run(*rc);
            log::shutdown(Duration::from_secs(2));
            code
        }
    }
}
#[allow(unsafe_code)]
fn remove_secret_from_env() {
    if std::env::var_os(cli::SECRET_ENV).is_some() {
        // SAFETY: called first thing in `serve_main` (the embedder calls it first in its `main`), before any thread is spawned, so nothing reads
        // the environment concurrently.
        unsafe { std::env::remove_var(cli::SECRET_ENV) };
    }
}

/// Panics are logged (anonymised) as one line; the hook never exits: a world's fault boundary
/// may catch the panic, and a panic of the loop thread becomes exit 70 when it is joined.
fn install_panic_hook() {
    std::panic::set_hook(Box::new(|info| {
        let text = match info.payload().downcast_ref::<&str>() {
            Some(s) => (*s).to_string(),
            None => info
                .payload()
                .downcast_ref::<String>()
                .cloned()
                .unwrap_or_default(),
        };
        let thread = std::thread::current().name().unwrap_or("?").to_string();
        log::error(log_ids::DS_PANIC)
            .field("thread", thread)
            .msg(&text)
            .emit();
    }));
}

/// `lobby-engine agent`: the agent of an Official Lobbies host or of `forzamp-server` (Linux and
/// Windows; SERVER.md §8, DEDICATED_SERVER.md §16).
fn agent(args: &[String]) -> i32 {
    log::start(log::Level::Info);
    let env = |name: &str| std::env::var(name).ok();
    let code = crate::agent::main(args, &env);
    log::shutdown(Duration::from_secs(2));
    code
}

fn version() -> i32 {
    let line = serde_json::json!({
        "name": "lobby-engine",
        "version": crate::VERSION,
        "commit": crate::commit(),
        "proto": [crate::PROTO_MIN, crate::PROTO_MAX],
    });
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{line}");
    let _ = out.flush();
    exit::OK
}

/// Binds the world socket as `world.open` would, holds it 1 s (the firewall prompt's moment),
/// then exits: 0 bound, 3 in use, 4 denied, 1 other (contract §2.4).
fn probe_bind(port: u16) -> i32 {
    match net::bind_world(port) {
        Ok(_bound) => {
            std::thread::sleep(Duration::from_secs(1));
            0
        }
        Err(BindFailure::InUse) => 3,
        Err(BindFailure::Denied) => 4,
        Err(BindFailure::Other) => 1,
    }
}

/// The VM's HEALTHCHECK: connects, `hello` (no controller) + `health`; 0 ready, 1 not. Unix only:
/// a Windows pipe has one instance, the controller's, so there is nothing to probe (`--health`
/// with `pipe:` is refused by the parser), and only the Linux VM's healthcheck uses it.
#[cfg(unix)]
fn health(endpoint: &Endpoint) -> i32 {
    use std::io::{BufRead, BufReader};
    use std::os::unix::net::UnixStream;
    let Endpoint::Unix(path) = endpoint else {
        return 1;
    };
    let Ok(mut stream) = UnixStream::connect(path) else {
        return 1;
    };
    let wait = Some(Duration::from_secs(5));
    if stream.set_read_timeout(wait).is_err() || stream.set_write_timeout(wait).is_err() {
        return 1;
    }
    // the contract's integer `proto` (§3.2)
    let request = format!(
        "{{\"id\":1,\"op\":\"hello\",\"proto\":{}}}\n{{\"id\":2,\"op\":\"health\"}}\n",
        crate::PROTO_MAX
    );
    if stream.write_all(request.as_bytes()).is_err() {
        return 1;
    }
    let reader = BufReader::new(stream);
    for line in reader.lines().take(16) {
        let Ok(line) = line else { return 1 };
        let Ok(v) = serde_json::from_str::<serde_json::Value>(&line) else {
            continue;
        };
        if v.get("id").and_then(|i| i.as_u64()) == Some(2) {
            let ready = v.get("ok").and_then(|b| b.as_bool()) == Some(true)
                && v.get("ready").and_then(|b| b.as_bool()) == Some(true);
            return if ready { 0 } else { 1 };
        }
    }
    1
}

#[cfg(not(unix))]
fn health(_endpoint: &Endpoint) -> i32 {
    1
}
