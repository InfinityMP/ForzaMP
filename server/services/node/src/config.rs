//! `forzamp-server config [--data <dir>] [<key>=<value> ...] [--json]` (SERVER.md §10): shows or
//! changes `server.toml` without an editor, for install scripts and containers. `<key>=` goes back
//! to the default. Every change is checked together, as the next start would, before the file is
//! written; a running server keeps its settings until it restarts.

use crate::cli::HostArgs;
use crate::data::{self, Folder};
use crate::settings::{KEYS, ServerToml, Value};
use fi_protocol::server::{EXIT_BAD_ARGUMENTS, EXIT_DATA_UNUSABLE, EXIT_STOPPED};
use std::path::PathBuf;

/// The arguments.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ConfigArgs {
    /// `--data`.
    pub data: Option<PathBuf>,
    /// `--json`.
    pub json: bool,
    /// The changes in order; `None` goes back to the default.
    pub changes: Vec<(String, Option<Value>)>,
}

/// Why nothing was changed: the exit code and one line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failure {
    /// The exit code (SERVER.md §13).
    pub exit: i32,
    /// One line.
    pub message: String,
}

/// A value of `key`, of the type its default has.
fn value_of(key: &str, text: &str) -> Result<Option<Value>, String> {
    let (_, default) = KEYS
        .iter()
        .find(|(k, _)| *k == key)
        .ok_or_else(|| format!("unknown setting {key}"))?;
    if text.is_empty() {
        return Ok(None);
    }
    if text.chars().any(char::is_control) {
        return Err(format!("{key}: no control characters"));
    }
    if default.starts_with('"') {
        return Ok(Some(Value::Text(text.to_owned())));
    }
    if matches!(*default, "true" | "false") {
        return match text {
            "true" => Ok(Some(Value::Bool(true))),
            "false" => Ok(Some(Value::Bool(false))),
            _ => Err(format!("{key}: true or false")),
        };
    }
    text.parse()
        .map(|n| Some(Value::Int(n)))
        .map_err(|_| format!("{key}: a number"))
}

/// Parses the arguments after `config`.
pub fn parse(args: &[String]) -> Result<ConfigArgs, String> {
    let mut out = ConfigArgs::default();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--json" => out.json = true,
            "--data" if out.data.is_some() => return Err("--data is given twice".into()),
            "--data" => out.data = Some(it.next().ok_or("--data needs a value")?.into()),
            a if a.starts_with("--") => return Err(format!("unknown argument {a}")),
            a => {
                let (key, text) = a
                    .split_once('=')
                    .ok_or_else(|| format!("{a}: <setting>=<value>"))?;
                if out.changes.iter().any(|(k, _)| k == key) {
                    return Err(format!("{key} is given twice"));
                }
                out.changes.push((key.to_owned(), value_of(key, text)?));
            }
        }
    }
    Ok(out)
}

/// Applies the changes; the settings as they are in the file now.
pub fn apply(args: &ConfigArgs) -> Result<ServerToml, Failure> {
    let unusable = |message: String| Failure {
        exit: EXIT_DATA_UNUSABLE,
        message,
    };
    let refused = |message: String| Failure {
        exit: EXIT_BAD_ARGUMENTS,
        message,
    };
    let read = |folder: &Folder| {
        ServerToml::read(&folder.server_toml())
            .map(Option::unwrap_or_default)
            .map_err(refused)
    };
    if args.changes.is_empty() {
        return read(&data::existing(args.data.as_deref()).map_err(unusable)?);
    }
    let folder = data::open(args.data.as_deref()).map_err(unusable)?;
    let mut toml = read(&folder)?;
    for (key, value) in &args.changes {
        match value {
            Some(v) => toml.values.insert(key.clone(), v.clone()),
            None => toml.values.remove(key),
        };
    }
    crate::host::resolve(&HostArgs::default(), &toml, false).map_err(refused)?;
    data::write_private(&folder.server_toml(), &toml.render())
        .map_err(|_| unusable("server.toml cannot be written".into()))?;
    Ok(toml)
}

/// The command; the exit code.
pub fn cli(args: &[String]) -> i32 {
    let json = args.iter().any(|a| a == "--json");
    let done = parse(args)
        .map_err(|message| Failure {
            exit: EXIT_BAD_ARGUMENTS,
            message,
        })
        .and_then(|a| apply(&a));
    match done {
        Ok(toml) if json => {
            let set: serde_json::Map<String, serde_json::Value> = toml
                .values
                .iter()
                .map(|(k, v)| {
                    let v = match v {
                        Value::Text(t) => t.as_str().into(),
                        Value::Int(i) => (*i).into(),
                        Value::Bool(b) => (*b).into(),
                    };
                    (k.clone(), v)
                })
                .collect();
            println!("{}", serde_json::Value::Object(set));
            EXIT_STOPPED
        }
        Ok(toml) => {
            print!("{}", toml.render());
            EXIT_STOPPED
        }
        Err(f) => {
            if json {
                let code = if f.exit == EXIT_BAD_ARGUMENTS {
                    "BAD_ARGUMENTS"
                } else {
                    "DATA_UNUSABLE"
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
