//! Game data (SERVER.md §4): `gamedata/<game>/` built from the host's own install with
//! `fi-gamedata-build` (CR-S139), rebuilt only when its inputs changed, never shipped
//! (AGENTS.md rule 3). FH2, FM5 (M2) and FH3 (S-FH3-1: its schema; its RPCs come with their
//! handlers) are served.

use crate::data::Folder;
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// The game ids this build serves (SERVER.md §4.1).
pub const SERVED: [&str; 3] = ["fh2", "fm5", "fh3"];

/// The English title of a game id, for the console's lines.
pub fn title(game: &str) -> &'static str {
    match game {
        "fh2" => "Forza Horizon 2",
        "fm5" => "Forza Motorsport 5",
        "fh3" => "Forza Horizon 3",
        _ => "this game",
    }
}

/// Whether `dir` holds a build (its `manifest.json`).
pub fn present(dir: &Path) -> bool {
    dir.join("manifest.json").is_file()
}

/// Builds (or keeps, when current) `gamedata/<game>/` from `mount`; `Err` is the one line the
/// console prints (the builder names the file, never its bytes).
pub fn build(folder: &Folder, game: &str, mount: &Path) -> Result<Vec<String>, String> {
    build_checked(folder, game, mount).map_err(|(_, e)| e)
}

/// [`build`] with the `gamesRefused` reason of a failure (SERVER.md §4.2): `no_folder` (the
/// folder is missing, unreadable or not a game's `Mount` folder), `title_mismatch` (its
/// `AppxManifest.xml` names another title, or none for a game that must name its own) or
/// `build_failed`.
pub fn build_checked(
    folder: &Folder,
    game: &str,
    mount: &Path,
) -> Result<Vec<String>, (&'static str, String)> {
    if !mount.is_dir() {
        return Err(("no_folder", format!("{} is not a folder", mount.display())));
    }
    build_inner(folder, game, mount).map_err(|e| match e {
        Failed::Build(e) => {
            let reason = if e.file.ends_with("AppxManifest.xml") {
                "title_mismatch"
            } else if e.file.ends_with(fi_gamedata_build::EXECUTABLE)
                && e.problem.starts_with("is missing")
            {
                "no_folder"
            } else {
                "build_failed"
            };
            (reason, e.to_string())
        }
        Failed::Other(e) => ("build_failed", e),
    })
}

enum Failed {
    Build(fi_gamedata_build::Error),
    Other(String),
}

fn build_inner(folder: &Folder, game: &str, mount: &Path) -> Result<Vec<String>, Failed> {
    let out = folder.gamedata(game);
    if let Some(parent) = out.parent() {
        fi_lobby::config::private_dir(parent)
            .map_err(|_| Failed::Other("gamedata/ cannot be created".into()))?;
    }
    let mut args: Vec<OsString> = vec![
        "build".into(),
        "--game".into(),
        game.into(),
        "--game-dir".into(),
        mount.as_os_str().to_owned(),
        "--out".into(),
        out.as_os_str().to_owned(),
    ];
    if game == "fh2" {
        // SERVER.md §4.3: the pt-BR track names whenever br.zip exists; packs from the folder.
        let br = mount.join("media/stripped/stringtables/br.zip");
        if br.is_file() {
            args.push("--pt-br".into());
            args.push(br.into_os_string());
        }
        if folder.packs().is_dir() {
            args.push("--packs".into());
            args.push(folder.packs().into_os_string());
        }
    }
    let opts = fi_gamedata_build::parse_args(&args).map_err(Failed::Other)?;
    let built = fi_gamedata_build::build(&opts).map_err(Failed::Build)?;
    private_tree(&out);
    Ok(built.warnings)
}

/// Folders 0700 and files 0600 below `dir` (SERVER.md §3: every file of the data folder).
fn private_tree(dir: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = |p: &Path, m: u32| {
            let _ = std::fs::set_permissions(p, std::fs::Permissions::from_mode(m));
        };
        mode(dir, 0o700);
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for e in entries.flatten() {
            let p = e.path();
            match e.file_type() {
                Ok(t) if t.is_dir() => private_tree(&p),
                Ok(t) if t.is_file() => mode(&p, 0o600),
                _ => {}
            }
        }
    }
    #[cfg(not(unix))]
    let _ = dir;
}

/// What [`resolve_games`] decided.
#[derive(Debug, Default)]
pub struct Resolution {
    /// The games served, with their `gamedata/<game>/`.
    pub games: BTreeMap<String, PathBuf>,
    /// `[games]` to store.
    pub keep: BTreeMap<String, String>,
    /// The `--game-dir` games refused.
    pub failed: usize,
    /// Every game whose folder (given or stored) failed, with its `gamesRefused` reason.
    pub reasons: BTreeMap<String, &'static str>,
}

/// The games that start (SERVER.md §4.2): every game with a folder given or stored is built
/// first; then every served game with a present build, limited by `only` when set. Lines for
/// the console are pushed to `lines`; `asked_failed` counts the `--game-dir` games refused.
pub fn resolve(
    folder: &Folder,
    given: &BTreeMap<String, PathBuf>,
    stored: &BTreeMap<String, String>,
    only: Option<&[String]>,
    lines: &mut Vec<String>,
) -> (BTreeMap<String, PathBuf>, BTreeMap<String, String>, usize) {
    let r = resolve_games(folder, given, stored, only, lines);
    (r.games, r.keep, r.failed)
}

/// [`resolve`] with the reason of each failed folder. A failed folder refuses that game only
/// (M1b: never a start failure); a game whose earlier build is present is still served from it.
pub fn resolve_games(
    folder: &Folder,
    given: &BTreeMap<String, PathBuf>,
    stored: &BTreeMap<String, String>,
    only: Option<&[String]>,
    lines: &mut Vec<String>,
) -> Resolution {
    let mut keep = stored.clone();
    let mut failed = 0;
    let mut reasons = BTreeMap::new();
    for (game, mount) in given {
        if !SERVED.contains(&game.as_str()) {
            lines.push(format!(
                "--game-dir {game}={}: {game} is not served by this build.",
                mount.display()
            ));
            failed += 1;
            reasons.insert(game.clone(), "not_served_by_build");
            continue;
        }
        match build_checked(folder, game, mount) {
            Ok(warnings) => {
                for w in warnings {
                    lines.push(format!("warning: {w}"));
                }
                keep.insert(game.clone(), mount.to_string_lossy().into_owned());
            }
            Err((reason, e)) => {
                lines.push(format!(
                    "--game-dir {game}={}: {e}; {game} is not served.",
                    mount.display()
                ));
                failed += 1;
                reasons.insert(game.clone(), reason);
            }
        }
    }
    for (game, mount) in stored {
        if given.contains_key(game) || !SERVED.contains(&game.as_str()) {
            continue;
        }
        if let Err((reason, e)) = build_checked(folder, game, Path::new(mount)) {
            let then = if present(&folder.gamedata(game)) {
                "the previous game data stays"
            } else {
                "it is not served"
            };
            lines.push(format!("{} (from server.toml): {e}; {then}.", title(game)));
            reasons.insert(game.clone(), reason);
        }
    }
    let mut games = BTreeMap::new();
    for game in SERVED {
        let dir = folder.gamedata(game);
        if present(&dir) && only.is_none_or(|o| o.iter().any(|g| g == game)) {
            games.insert(game.to_owned(), dir);
        }
    }
    Resolution {
        games,
        keep,
        failed,
        reasons,
    }
}

/// `forzamp-server gamedata build --game <id> --game-dir <Mount> [--out <dir>]`.
pub fn cli(args: &[String]) -> i32 {
    use fi_protocol::server::{EXIT_BAD_ARGUMENTS, EXIT_NOT_FOUND, EXIT_STOPPED};
    let mut a: Vec<OsString> = args.iter().map(OsString::from).collect();
    if !args.iter().any(|x| x == "--out") {
        let game = args
            .iter()
            .position(|x| x == "--game")
            .and_then(|i| args.get(i + 1))
            .cloned()
            .unwrap_or_default();
        match crate::data::open(None) {
            Ok(f) => {
                a.push("--out".into());
                a.push(f.gamedata(&game).into_os_string());
            }
            Err(e) => {
                eprintln!("forzamp-server: {e}");
                return EXIT_BAD_ARGUMENTS;
            }
        }
    }
    let opts = match fi_gamedata_build::parse_args(&a) {
        Ok(o) => o,
        Err(e) => {
            eprintln!("forzamp-server: {e}");
            return EXIT_BAD_ARGUMENTS;
        }
    };
    match fi_gamedata_build::build(&opts) {
        Ok(built) => {
            for w in &built.warnings {
                eprintln!("forzamp-server: warning: {w}");
            }
            EXIT_STOPPED
        }
        Err(e) => {
            // Exit 5 is retired (SERVER.md §13): a failed build is exit 1, as an admin command
            // whose target does not exist (§10).
            eprintln!("forzamp-server: {e}");
            EXIT_NOT_FOUND
        }
    }
}
