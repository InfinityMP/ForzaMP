//! Arguments of every role but the engine's (SERVER.md §5, §10, §13). Secrets never travel in
//! argv or the environment; a bad argument is exit 2 with one line naming it.

use fi_protocol::server::{EXIT_BAD_ARGUMENTS, EXIT_STOPPED};
use std::collections::BTreeMap;
use std::path::PathBuf;

/// The `host` flags (SERVER.md §5). `None`: not given (then `server.toml`, then the default).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HostArgs {
    /// `--data`.
    pub data: Option<PathBuf>,
    /// `--name`.
    pub name: Option<String>,
    /// `--port`.
    pub port: Option<u16>,
    /// `--bind`.
    pub bind: Option<std::net::IpAddr>,
    /// `--capacity`.
    pub capacity: Option<u32>,
    /// `--public-address`.
    pub public_address: Option<String>,
    /// `--client-address`.
    pub client_address: Option<String>,
    /// `--games` (comma list).
    pub games: Option<Vec<String>>,
    /// `--game-dir <game>=<folder>`, at most one per game.
    pub game_dirs: BTreeMap<String, PathBuf>,
    /// `--no-upnp`.
    pub no_upnp: bool,
    /// `--no-lan-discovery`.
    pub no_lan_discovery: bool,
    /// `--parent <pid>` (informative only).
    pub parent: Option<u32>,
}

fn bad(text: impl std::fmt::Display) -> i32 {
    eprintln!("forzamp-server: {text}");
    EXIT_BAD_ARGUMENTS
}

/// Parses the flags after `host` (or with no role word).
pub fn parse_host(args: &[String]) -> Result<HostArgs, String> {
    let mut a = HostArgs::default();
    let mut it = args.iter();
    while let Some(flag) = it.next() {
        let (flag, inline) = match flag.split_once('=') {
            Some((f, v)) if f.starts_with("--") && f != "--game-dir" => {
                (f.to_owned(), Some(v.to_owned()))
            }
            _ => (flag.clone(), None),
        };
        let switch = matches!(flag.as_str(), "--no-upnp" | "--no-lan-discovery");
        let value = if switch {
            String::new()
        } else {
            match inline {
                Some(v) => v,
                None => it.next().cloned().ok_or(format!("{flag} needs a value"))?,
            }
        };
        let once = |set: bool| -> Result<(), String> {
            if set {
                Err(format!("{flag} is given twice"))
            } else {
                Ok(())
            }
        };
        match flag.as_str() {
            "--data" => {
                once(a.data.is_some())?;
                if value.is_empty() {
                    return Err("--data is empty".into());
                }
                a.data = Some(PathBuf::from(value));
            }
            "--name" => {
                once(a.name.is_some())?;
                if !crate::settings::name_ok(&value) {
                    return Err("--name: 1-48 characters, no control characters, no leading or trailing space".into());
                }
                a.name = Some(value);
            }
            "--port" => {
                once(a.port.is_some())?;
                a.port = Some(
                    value
                        .parse::<u16>()
                        .ok()
                        .filter(|p| *p > 0)
                        .ok_or("--port: 1-65535")?,
                );
            }
            "--bind" => {
                once(a.bind.is_some())?;
                a.bind = Some(value.parse().map_err(|_| "--bind: an IP address")?);
            }
            "--capacity" => {
                once(a.capacity.is_some())?;
                a.capacity = Some(
                    value
                        .parse::<u32>()
                        .ok()
                        .filter(|c| (1..=fi_protocol::seat::CAPACITY_MAX).contains(c))
                        .ok_or("--capacity: 1-1000")?,
                );
            }
            "--public-address" => {
                once(a.public_address.is_some())?;
                if !crate::settings::public_address_ok(&value) {
                    return Err("--public-address: host[:port]".into());
                }
                a.public_address = Some(value);
            }
            "--client-address" => {
                once(a.client_address.is_some())?;
                if !matches!(value.as_str(), "peer" | "cf" | "forwarded") {
                    return Err("--client-address: peer, cf or forwarded".into());
                }
                a.client_address = Some(value);
            }
            "--games" => {
                once(a.games.is_some())?;
                a.games = Some(crate::settings::game_list(&value).ok_or("--games: fh2,fm5,fh3")?);
            }
            "--game-dir" => {
                let (game, dir) = value.split_once('=').ok_or("--game-dir: <game>=<folder>")?;
                if dir.is_empty() {
                    return Err("--game-dir: <game>=<folder>".into());
                }
                if a.game_dirs
                    .insert(game.to_owned(), PathBuf::from(dir))
                    .is_some()
                {
                    return Err(format!("--game-dir {game} is given twice"));
                }
            }
            "--no-upnp" => a.no_upnp = true,
            "--no-lan-discovery" => a.no_lan_discovery = true,
            "--parent" => {
                once(a.parent.is_some())?;
                a.parent = Some(value.parse().map_err(|_| "--parent: a process id")?);
            }
            other => return Err(format!("unknown argument {other}")),
        }
    }
    Ok(a)
}

/// The process: the role word, then its arguments; the exit code.
pub fn main(args: Vec<String>) -> i32 {
    match args.first().map(String::as_str) {
        Some("--version") => {
            println!(
                "forzamp-server {} (protocol {})",
                crate::VERSION,
                fi_protocol::seat::PROTOCOL
            );
            EXIT_STOPPED
        }
        Some("admin") => crate::admin::main(&args[1..]),
        Some("gamedata") => crate::gamedata::cli(&args[1..]),
        Some("backup") => backup_cli(&args[1..]),
        Some("restore") => restore_cli(&args[1..]),
        Some("private-host") => crate::private_host::main(&args[1..]),
        Some("nat") => lobby_engine::natprobe::main(&args[1..]),
        Some("check") => crate::check::cli(&args[1..]),
        Some("config") => crate::config::cli(&args[1..]),
        Some("host") => match parse_host(&args[1..]) {
            Ok(a) => crate::host::run(a),
            Err(e) => bad(e),
        },
        Some(first) if !first.starts_with("--") => bad(format!(
            "unknown command {first} (host, check, config, admin, backup, restore, gamedata, --version)"
        )),
        _ => match parse_host(&args) {
            Ok(a) => crate::host::run(a),
            Err(e) => bad(e),
        },
    }
}

/// What `backup` and `restore` take: one file, `--data`, `--json`.
struct FileArgs {
    file: PathBuf,
    data: Option<PathBuf>,
    json: bool,
}

fn file_args(args: &[String]) -> Result<FileArgs, String> {
    let (mut file, mut data, mut json) = (None, None, false);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--json" => json = true,
            "--data" => {
                if data.is_some() {
                    return Err("--data is given twice".into());
                }
                data = Some(PathBuf::from(it.next().ok_or("--data needs a value")?));
            }
            other if other.starts_with("--") => return Err(format!("unknown argument {other}")),
            other => {
                if file.replace(PathBuf::from(other)).is_some() {
                    return Err("one file only".into());
                }
            }
        }
    }
    Ok(FileArgs {
        file: file.ok_or("a file is needed")?,
        data,
        json,
    })
}

fn report(json: bool, ok: serde_json::Value, failure: Option<crate::backup::Failure>) -> i32 {
    match failure {
        None => {
            if json {
                println!("{ok}");
            } else {
                eprintln!(
                    "forzamp-server: {}",
                    ok["message"].as_str().unwrap_or("done")
                );
            }
            EXIT_STOPPED
        }
        Some(f) => {
            if json {
                let code = match f.exit {
                    1 => "NOT_FOUND",
                    2 => "BAD_ARGUMENTS",
                    _ => "DATA_UNUSABLE",
                };
                println!(
                    "{}",
                    serde_json::json!({"error": {"code": code, "message": f.message}})
                );
            } else {
                eprintln!("forzamp-server: {}", f.message);
            }
            f.exit
        }
    }
}

/// `forzamp-server backup <file> [--data <dir>] [--json]` (SERVER.md §10): one consistent
/// archive of the data folder, safe while the server runs.
fn backup_cli(args: &[String]) -> i32 {
    let a = match file_args(args) {
        Ok(a) => a,
        Err(e) => return bad(format!("backup: {e}")),
    };
    let folder = match crate::data::existing(a.data.as_deref()) {
        Ok(f) => f,
        Err(e) => {
            return report(
                a.json,
                serde_json::Value::Null,
                Some(crate::backup::Failure::unusable(e)),
            );
        }
    };
    match crate::backup::create_archive(&folder, &a.file) {
        Ok(bytes) => {
            tracing_audit("backup");
            report(
                a.json,
                serde_json::json!({"ok": true, "bytes": bytes, "message": format!("backup written ({bytes} bytes)")}),
                None,
            )
        }
        Err(f) => report(a.json, serde_json::Value::Null, Some(f)),
    }
}

/// `forzamp-server restore <file> --data <dir> [--json]`: into an empty or missing folder only.
fn restore_cli(args: &[String]) -> i32 {
    let a = match file_args(args) {
        Ok(a) => a,
        Err(e) => return bad(format!("restore: {e}")),
    };
    let Some(data) = a.data else {
        return bad("restore: --data <folder> is required");
    };
    match crate::backup::restore(&a.file, &data) {
        Ok(r) => {
            tracing_audit("restore");
            report(
                a.json,
                serde_json::json!({
                    "ok": true, "files": r.files,
                    "registrySchema": r.registry_schema, "gameSchema": r.game_schema,
                    "message": format!("restored {} files; start the server on this folder (a new management token is made at its first start)", r.files),
                }),
                None,
            )
        }
        Err(f) => report(a.json, serde_json::Value::Null, Some(f)),
    }
}

/// The CLI's audit line (SERVER.md §10; the server's own log when it runs, standard error here).
fn tracing_audit(action: &str) {
    eprintln!("forzamp-server audit: action={action} via=cli");
}
