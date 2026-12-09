//! The data folder (SERVER.md §3): created 0700 with every file 0600, one process per folder
//! (`server.lock`), the keys made once (a synced temporary, then linked), the management token,
//! `server.toml` with its commented defaults, and `run.json` while running.

use fi_lobby::config::{ConfigError, create_private_file, ensure_key, private_dir, write_secret};
use std::fs::File;
use std::path::{Path, PathBuf};

/// The default folder per OS user (SERVER.md §3).
pub fn default_dir() -> Option<PathBuf> {
    if cfg!(windows) {
        return std::env::var_os("LOCALAPPDATA")
            .map(|d| PathBuf::from(d).join("ForzaMP").join("Server"));
    }
    if let Some(x) = std::env::var_os("XDG_DATA_HOME").filter(|x| !x.is_empty()) {
        return Some(PathBuf::from(x).join("forzamp-server"));
    }
    std::env::var_os("HOME")
        .filter(|h| !h.is_empty())
        .map(|h| PathBuf::from(h).join(".local/share/forzamp-server"))
}

/// The longest socket path the engine takes, in bytes.
pub const ENGINE_SOCKET_MAX: usize = 100;

/// The folder's files.
#[derive(Clone, Debug)]
pub struct Folder {
    /// The absolute folder.
    pub dir: PathBuf,
}

impl Folder {
    /// `registry.sqlite`.
    pub fn registry(&self) -> PathBuf {
        self.dir.join("registry.sqlite")
    }
    /// `game.sqlite`.
    pub fn game(&self) -> PathBuf {
        self.dir.join(fi_domain::game::GAME_STORE)
    }
    /// Every game store file (`game.sqlite`, `game-fh3.sqlite`: `GameRules::store_files`), with
    /// its name.
    pub fn game_stores(&self) -> Vec<(&'static str, PathBuf)> {
        fi_domain::GameRules::store_files()
            .into_iter()
            .map(|f| (f, self.dir.join(f)))
            .collect()
    }
    /// `keys/<name>`.
    pub fn key(&self, name: &str) -> PathBuf {
        self.dir.join("keys").join(name)
    }
    /// `admin-token`.
    pub fn admin_token(&self) -> PathBuf {
        self.dir.join("admin-token")
    }
    /// `run.json`.
    pub fn run_json(&self) -> PathBuf {
        self.dir.join("run.json")
    }
    /// `server.toml`.
    pub fn server_toml(&self) -> PathBuf {
        self.dir.join("server.toml")
    }
    /// `privacy.md`.
    pub fn privacy(&self) -> PathBuf {
        self.dir.join("privacy.md")
    }
    /// `gamedata/<game>/`.
    pub fn gamedata(&self, game: &str) -> PathBuf {
        self.dir.join("gamedata").join(game)
    }
    /// `packs/`.
    pub fn packs(&self) -> PathBuf {
        self.dir.join("packs")
    }
    /// The engine's control socket (Linux).
    pub fn engine_socket(&self) -> PathBuf {
        self.dir.join("engine.sock")
    }
    /// Whether the engine can use [`Self::engine_socket`]: a Unix socket's path is short, and the
    /// engine refuses one over 100 bytes at every start, so the server says it once instead.
    /// Windows uses a pipe.
    pub fn engine_socket_fits(&self) -> Result<(), String> {
        let over = self
            .engine_socket()
            .as_os_str()
            .len()
            .saturating_sub(ENGINE_SOCKET_MAX);
        if cfg!(windows) || over == 0 {
            return Ok(());
        }
        Err(format!(
            "the data folder's path is {over} characters too long for the engine's socket: choose a shorter folder with --data"
        ))
    }
}

/// Resolves `--data` (or the default) to an absolute folder and creates it 0700.
pub fn open(data: Option<&Path>) -> Result<Folder, String> {
    let dir = match data {
        Some(d) => d.to_path_buf(),
        None => default_dir().ok_or("no default data folder (set --data)")?,
    };
    private_dir(&dir).map_err(|_| "the data folder cannot be created".to_owned())?;
    let dir = std::fs::canonicalize(&dir).map_err(|_| "the data folder cannot be read")?;
    private_dir(&dir.join("keys")).map_err(|_| "the keys folder cannot be created")?;
    Ok(Folder { dir })
}

/// The folder of `--data` (or the default) as it is, never created: the owner's commands
/// (`backup`) on a folder a server already made.
pub fn existing(data: Option<&Path>) -> Result<Folder, String> {
    let dir = match data {
        Some(d) => d.to_path_buf(),
        None => default_dir().ok_or("no default data folder (set --data)")?,
    };
    let dir = std::fs::canonicalize(&dir).map_err(|_| "the data folder does not exist")?;
    Ok(Folder { dir })
}

/// Takes the exclusive `server.lock` for the process's life (held while the returned file is
/// open); another process holding it is the `pid` it wrote.
pub fn lock(folder: &Folder) -> Result<File, String> {
    let path = folder.dir.join("server.lock");
    let mut o = std::fs::OpenOptions::new();
    o.read(true).write(true).create(true).truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    let f = o.open(&path).map_err(|_| "server.lock cannot be opened")?;
    match f.try_lock() {
        Ok(()) => {
            let _ = f.set_len(0);
            let _ =
                std::io::Write::write_all(&mut &f, format!("{}\n", std::process::id()).as_bytes());
            Ok(f)
        }
        Err(_) => {
            let pid = std::fs::read_to_string(&path).unwrap_or_default();
            Err(format!(
                "another server runs on this data folder (pid {})",
                pid.trim()
            ))
        }
    }
}

/// The keys the seat service and the engine need, made on the first start (SERVER.md §3).
pub struct Made {
    /// The pepper and ip_hash keys were made now (a fresh registry).
    pub fresh: bool,
    /// The management token was made now (print it once).
    pub token: Option<String>,
}

/// Makes the missing keys and the token; a missing pepper or ip_hash key next to an existing
/// registry is an error (exit 4). Also creates `registry.sqlite` 0600 before SQLite opens it.
pub fn ensure_keys(folder: &Folder) -> Result<Made, ConfigError> {
    let fresh = !folder.registry().exists();
    ensure_key(
        "keys/pin-pepper.key",
        &folder.key("pin-pepper.key"),
        None,
        fresh,
    )?;
    ensure_key("keys/ip-hash.key", &folder.key("ip-hash.key"), None, fresh)?;
    ensure_key(
        "keys/grant-signing.key",
        &folder.key("grant-signing.key"),
        Some("g1"),
        true,
    )?;
    // The engine agent's identity (M1 only: its signed loopback hop, removed with the agent role
    // in M3; SERVER.md §8a "M1").
    ensure_key("keys/agent.key", &folder.key("agent.key"), None, true)?;
    // The server's recognition key (SERVER.md §3.1, M1b): made at the first start that finds it
    // absent, an older folder's included; `hostKey` is its public half.
    ensure_key("keys/host.key", &folder.key("host.key"), None, true)?;
    let token = if folder.admin_token().exists() {
        None
    } else {
        let bytes = fi_auth::random_bytes::<32>()
            .map_err(|_| ConfigError("admin-token: the random source failed".into()))?;
        let t = fi_auth::b64::url_encode(&bytes);
        write_secret(&folder.admin_token(), &format!("{t}\n"))
            .map_err(|_| ConfigError("admin-token: cannot be written".into()))?;
        Some(t)
    };
    if fresh {
        create_private_file(&folder.registry())
            .map_err(|_| ConfigError("registry.sqlite: cannot be created".into()))?;
    }
    for (name, path) in folder.game_stores() {
        if !path.exists() {
            create_private_file(&path)
                .map_err(|_| ConfigError(format!("{name}: cannot be created")))?;
        }
    }
    Ok(Made { fresh, token })
}

/// Writes `text` to `path` whole and 0600 (a synced temporary, then renamed over it).
pub fn write_private(path: &Path, text: &str) -> std::io::Result<()> {
    let tmp = path.with_extension(format!("tmp-{}", std::process::id()));
    let _ = std::fs::remove_file(&tmp);
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    let done = (|| {
        let mut f = o.open(&tmp)?;
        std::io::Write::write_all(&mut f, text.as_bytes())?;
        f.sync_all()?;
        std::fs::rename(&tmp, path)
    })();
    if done.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    done
}

/// `run.json` (ADMIN_API.md §3): `{pid, http, udp, version, protocol, bootId, startedAt}`;
/// `http`/`udp` are bare integer ports.
pub fn write_run(
    folder: &Folder,
    http: u16,
    udp: u16,
    boot_id: &str,
    started_at: i64,
) -> std::io::Result<()> {
    let v = serde_json::json!({
        "pid": std::process::id(),
        "http": http,
        "udp": udp,
        "version": crate::VERSION,
        "protocol": fi_protocol::seat::PROTOCOL,
        "bootId": boot_id,
        "startedAt": started_at,
    });
    write_private(&folder.run_json(), &format!("{v}\n"))
}

/// Removes `run.json` at a clean stop.
pub fn remove_run(folder: &Folder) {
    let _ = std::fs::remove_file(folder.run_json());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_data_folder_too_deep_for_the_engines_socket_is_refused() {
        let of = |len: usize| {
            Folder {
                dir: PathBuf::from(format!("/{}", "d".repeat(len - 1))),
            }
            .engine_socket_fits()
        };
        // "/engine.sock" is 12 bytes.
        assert_eq!(of(88), Ok(()));
        assert_eq!(of(89).is_ok(), cfg!(windows));
    }
}
