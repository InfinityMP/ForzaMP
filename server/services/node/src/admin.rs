//! `forzamp-server admin …` (SERVER.md §10, SEAT_API.md §11): the owner's commands on the
//! server's machine. They open the data folder's `registry.sqlite` directly; a running server
//! sees a ban, reset, kick or new PIN at the name's next request (its presences and game session
//! end). `reset` then purges the name's game rows from `game.sqlite` (DESIGN.md §7.3). Each change writes one audit line (name key or report id, action, time) to standard
//! error; never a PIN (`reset-pin` prints the new one on standard output only). M1: `--json`,
//! `list`, `wipe-data` and `rotate-token` come with M2/M4 (`backup`, `restore` and `check` are
//! commands of their own: `cli.rs`, `check.rs`).

use fi_lobby::clock::{Clock, SystemClock};
use fi_registry::Registry;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

fn usage() -> ExitCode {
    eprintln!(
        "usage: forzamp-server admin [--data <dir>] ban <gamertag> [--with-ip-hash] | unban <gamertag> | kick <gamertag> | reset <gamertag> [--unlock] | reset-pin <gamertag> | reports [open|closed|all] | report close <id> actioned|dismissed|duplicate | report delete <id>"
    );
    ExitCode::from(2)
}

/// The registry of a node that has served once: the owner commands never create one (SEAT review
/// N2: an empty registry with no keys would make `serve` refuse to start).
fn open_registry(data: &Path) -> Result<Registry, ExitCode> {
    let path = data.join("registry.sqlite");
    if !path.exists() {
        eprintln!("forzamp-server: no registry in the data folder (start the server once first)");
        return Err(ExitCode::from(4));
    }
    Registry::open(&path).map_err(|e| {
        eprintln!("forzamp-server: {e}");
        ExitCode::from(4)
    })
}

fn audit(what: &str, action: &str, now: i64) {
    let at = fi_protocol::instant::format_unix_ms(now).unwrap_or_default();
    eprintln!("forzamp-server audit: {what} action={action} at={at}");
}

fn owner(data: &Path, action: &str, args: &[String]) -> ExitCode {
    let Some(name) = args.first() else {
        return usage();
    };
    let flag = args.get(1).map(String::as_str);
    let mut registry = match open_registry(data) {
        Ok(r) => r,
        Err(c) => return c,
    };
    let now = SystemClock.now_ms();
    let key = fi_registry::name_key(name);
    let done = match (action, flag) {
        ("ban", None | Some("--with-ip-hash")) => {
            crate::manage::ban(&mut registry, name, flag.is_some(), now).map(|p| p.is_some())
        }
        ("kick", None) => crate::manage::kick(&mut registry, &key),
        ("unban", None) => registry.unban(name),
        ("reset", None) => registry.reset(name, now).map(|gone| match gone {
            Some(p) => {
                purge_game(data, &p.ids.iter().map(|g| g.xuid).collect::<Vec<_>>());
                true
            }
            None => false,
        }),
        ("reset", Some("--unlock")) => registry.unlock(name),
        ("reset-pin", None) => return reset_pin(data, &mut registry, &key, now),
        _ => return usage(),
    };
    match done {
        Ok(true) => {
            let action = match flag {
                Some(f) => format!("{action} {f}"),
                None => action.to_owned(),
            };
            audit(&format!("name={key}"), &action, now);
            ExitCode::SUCCESS
        }
        Ok(false) => {
            eprintln!("forzamp-server: no such name");
            ExitCode::from(1)
        }
        Err(e) => {
            eprintln!("forzamp-server: {e}");
            ExitCode::from(70)
        }
    }
}

/// After `reset` erased a name: the game rows of its XUIDs (DESIGN.md §7.3), in every game store
/// file (`game.sqlite`, `game-fh3.sqlite`) directly (a running server's writer and this one take
/// turns through SQLite's lock). A failure is reported and left to the purge at the server's next
/// start; the reset itself stands.
fn purge_game(data: &Path, xuids: &[u64]) {
    for file in fi_domain::GameRules::store_files() {
        let path = data.join(file);
        if !path.exists() {
            continue;
        }
        let done = fi_store::Store::open(&path)
            .map_err(|e| e.reason().to_owned())
            .and_then(|store| store.purge_players_blocking(xuids).map_err(|e| e.cause()));
        if let Err(cause) = done {
            eprintln!(
                "forzamp-server: the game rows of {file} were not purged now ({cause}); the server purges them at its next start"
            );
        }
    }
}

/// `reset-pin` (SEAT.md Q2): a minted PIN under the current pepper, printed once; friends, ids and
/// consent stay.
fn reset_pin(data: &Path, registry: &mut Registry, key: &str, now: i64) -> ExitCode {
    match registry.profile(key) {
        Ok(Some(p)) if !p.needs_name() => {}
        Ok(_) => {
            eprintln!("forzamp-server: no such name");
            return ExitCode::from(1);
        }
        Err(e) => {
            eprintln!("forzamp-server: {e}");
            return ExitCode::from(70);
        }
    }
    match registry.has_account(key) {
        Ok(false) => {}
        Ok(true) => {
            eprintln!(
                "forzamp-server: this player signs in at the Identity Provider and has no PIN"
            );
            return ExitCode::from(1);
        }
        Err(e) => {
            eprintln!("forzamp-server: {e}");
            return ExitCode::from(70);
        }
    }
    use crate::manage::PinError;
    let made = crate::manage::peppers(data).and_then(|p| crate::manage::mint_pin(&p));
    let (pin, stored) = match made {
        Ok(m) => m,
        Err(PinError::Pepper) => {
            eprintln!("forzamp-server: keys/pin-pepper.key cannot be read");
            return ExitCode::from(4);
        }
        Err(PinError::Random) => {
            eprintln!("forzamp-server: the random source failed");
            return ExitCode::from(70);
        }
        Err(PinError::Hash) => {
            eprintln!("forzamp-server: the PIN could not be hashed");
            return ExitCode::from(70);
        }
    };
    if let Err(e) = crate::manage::store_pin(registry, key, &stored) {
        eprintln!("forzamp-server: {e}");
        return ExitCode::from(70);
    }
    audit(&format!("name={key}"), "reset-pin", now);
    println!("{pin}");
    ExitCode::SUCCESS
}

fn reports(data: &Path, args: &[String]) -> ExitCode {
    let registry = match open_registry(data) {
        Ok(r) => r,
        Err(c) => return c,
    };
    let filter = args.first().map_or("open", String::as_str);
    match registry.reports(filter) {
        Ok(Some(list)) => {
            for r in list {
                let at =
                    fi_protocol::instant::format_unix_secs(i64::try_from(r.created).unwrap_or(0))
                        .unwrap_or_default();
                println!(
                    "#{} {} {} -> {} [{}] {}{}",
                    r.id,
                    at,
                    r.reporter,
                    r.reported,
                    r.reason,
                    r.status,
                    r.outcome.map(|o| format!(" ({o})")).unwrap_or_default()
                );
                // Every line of the text indented (SEAT review N7): a report cannot forge a
                // listing line on the owner's terminal.
                if !r.details.is_empty() {
                    println!("    {}", r.details.replace('\n', "\n    "));
                }
            }
            ExitCode::SUCCESS
        }
        Ok(None) => usage(),
        Err(e) => {
            eprintln!("forzamp-server: {e}");
            ExitCode::from(70)
        }
    }
}

fn report(data: &Path, args: &[String]) -> ExitCode {
    let (Some(verb), Some(id)) = (
        args.first(),
        args.get(1).and_then(|i| i.parse::<i64>().ok()),
    ) else {
        return usage();
    };
    let mut registry = match open_registry(data) {
        Ok(r) => r,
        Err(c) => return c,
    };
    let now = SystemClock.now_ms();
    let done = match verb.as_str() {
        "close" => {
            // ADMIN_API.md §4.5: a fixed code.
            let Some(outcome) = args
                .get(2)
                .filter(|o| crate::manage::outcome_ok(o))
                .filter(|_| args.len() == 3)
                .cloned()
            else {
                return usage();
            };
            registry.report_close(id, &outcome, now)
        }
        "delete" => registry.report_delete(id),
        _ => return usage(),
    };
    match done {
        Ok(()) => {
            audit(&format!("report={id}"), &format!("report {verb}"), now);
            ExitCode::SUCCESS
        }
        Err(fi_registry::report::ReportError::NotFound) => {
            eprintln!("forzamp-server: no such report");
            ExitCode::from(1)
        }
        Err(e) => {
            eprintln!("forzamp-server: {e}");
            ExitCode::from(70)
        }
    }
}

/// `admin [--data <dir>] <command> …`; the exit code.
pub fn main(args: &[String]) -> i32 {
    let (data, rest): (Option<PathBuf>, &[String]) = match args.first().map(String::as_str) {
        Some("--data") => match args.get(1) {
            Some(d) => (Some(PathBuf::from(d)), &args[2..]),
            None => return 2,
        },
        _ => (None, args),
    };
    let Some(dir) = data.or_else(crate::data::default_dir) else {
        eprintln!("forzamp-server: no data folder (set --data)");
        return 4;
    };
    let code = match rest.first().map(String::as_str) {
        Some(action @ ("ban" | "unban" | "kick" | "reset" | "reset-pin")) => {
            owner(&dir, action, &rest[1..])
        }
        Some("reports") => reports(&dir, &rest[1..]),
        Some("report") => report(&dir, &rest[1..]),
        _ => usage(),
    };
    if code == ExitCode::SUCCESS {
        0
    } else if code == ExitCode::from(1) {
        1
    } else if code == ExitCode::from(4) {
        4
    } else if code == ExitCode::from(70) {
        70
    } else {
        2
    }
}
