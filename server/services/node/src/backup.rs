//! Backup and restore (DESIGN.md §3.4, §7.6; SERVER.md §10; ADMIN_API.md §4.8).
//!
//! **Backup** copies every database with SQLite's online backup ([`fi_store::backup_file`]: one
//! snapshot each, players keep playing), the game store files (`game.sqlite`, `game-fh3.sqlite`)
//! first and `registry.sqlite` second (so a
//! player registered meanwhile can never leave game rows without an account; a player erased
//! meanwhile is purged again by the start's purge of retired ids), and puts them with `keys/`,
//! `server.toml` and `privacy.md` in one stored zip ([`crate::zipfile`]). The management token is
//! not archived (a restored server makes its own at its first start). Archives made by the
//! management API and the daily task live in `<data>/backups/` as
//! `<YYYYMMDDTHHMMSSZ>-manual|auto.zip`, the 7 newest of each kind kept.
//!
//! **Restore** unpacks into an empty or missing folder only, refuses an archive without
//! `registry.sqlite`, `game.sqlite` or the keys (a partial backup; a game's own store file such as
//! `game-fh3.sqlite` may be absent: an archive made before it existed restores and the file starts
//! empty), checks every database it holds (application
//! id, schema not newer than this build, the pre-release fingerprint, `quick_check`) in a staging
//! folder before anything is put in place, and on any failure leaves the folder as it found it.
//!
//! Messages and logs name no path; the archive holds PIN hashes and the server's keys.

use crate::data::Folder;
use crate::zipfile::{Reader, Writer};
use std::collections::HashSet;
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

/// Archives kept per kind.
pub const KEPT: usize = fi_protocol::admin::BACKUPS_KEPT;

/// A backup or restore failure; the message is for the owner and names no path.
#[derive(Debug)]
pub struct Failure {
    /// What was wrong, in one line.
    pub message: String,
    /// The exit code of the CLI (SERVER.md §13): 1 a missing file, 2 bad arguments, 4 unusable.
    pub exit: i32,
}

impl Failure {
    fn new(exit: i32, message: impl Into<String>) -> Self {
        Failure {
            message: message.into(),
            exit,
        }
    }
    /// A data folder that cannot be used (exit 4).
    pub fn unusable(message: impl Into<String>) -> Self {
        Failure::new(4, message)
    }
    fn io(what: &str, e: &std::io::Error) -> Self {
        Failure::new(4, format!("{what} ({:?})", e.kind()))
    }
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

/// One archive in `<data>/backups/` (ADMIN_API.md `AdminBackup`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Info {
    /// `20261123T140000Z-manual`.
    pub id: String,
    /// The file's size.
    pub bytes: u64,
    /// Unix seconds, from the id.
    pub created_at: u64,
    /// Made by the daily task.
    pub automatic: bool,
}

// ---- time ----------------------------------------------------------------------------------------

fn civil(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let y = yoe + era * 400 + i64::from(m <= 2);
    (y, m, d)
}

fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = y - i64::from(m <= 2);
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let mp = i64::from(if m > 2 { m - 3 } else { m + 9 });
    let doy = (153 * mp + 2) / 5 + i64::from(d) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// `20261123T140000Z` of Unix seconds.
pub fn stamp(secs: i64) -> String {
    let days = secs.div_euclid(86_400);
    let t = secs.rem_euclid(86_400);
    let (y, m, d) = civil(days);
    format!(
        "{y:04}{m:02}{d:02}T{:02}{:02}{:02}Z",
        t / 3600,
        t % 3600 / 60,
        t % 60
    )
}

/// Unix seconds of a `YYYYMMDDTHHMMSSZ` stamp.
fn parse_stamp(s: &str) -> Option<u64> {
    let b = s.as_bytes();
    if b.len() != 16 || b[8] != b'T' || b[15] != b'Z' {
        return None;
    }
    let n = |r: std::ops::Range<usize>| s.get(r)?.parse::<u32>().ok();
    let (y, m, d) = (n(0..4)?, n(4..6)?, n(6..8)?);
    let (hh, mm, ss) = (n(9..11)?, n(11..13)?, n(13..15)?);
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) || hh > 23 || mm > 59 || ss > 60 {
        return None;
    }
    let days = days_from_civil(i64::from(y), m, d);
    u64::try_from(days * 86_400 + i64::from(hh * 3600 + mm * 60 + ss)).ok()
}

// ---- managed archives ----------------------------------------------------------------------------

/// `<data>/backups/`.
pub fn dir(folder: &Folder) -> PathBuf {
    folder.dir.join("backups")
}

fn info_of(name: &str, bytes: u64) -> Option<Info> {
    let id = name.strip_suffix(".zip")?;
    if !id_ok(id) {
        return None;
    }
    let (stamp, kind) = id.split_once('-')?;
    let automatic = match kind.split('-').next()? {
        "auto" => true,
        "manual" => false,
        _ => return None,
    };
    Some(Info {
        id: id.to_owned(),
        bytes,
        created_at: parse_stamp(stamp)?,
        automatic,
    })
}

/// An archive id: 1-64 of `[A-Za-z0-9-]` (ADMIN_API.md §4.8).
pub fn id_ok(id: &str) -> bool {
    (1..=64).contains(&id.len()) && id.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
}

/// The archives of `<data>/backups/`, newest first (an unreadable folder lists none).
pub fn list(folder: &Folder) -> Vec<Info> {
    let mut out: Vec<Info> = fs::read_dir(dir(folder))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let meta = e.metadata().ok().filter(fs::Metadata::is_file)?;
            info_of(e.file_name().to_str()?, meta.len())
        })
        .collect();
    out.sort_by(|a, b| (b.created_at, &b.id).cmp(&(a.created_at, &a.id)));
    out
}

/// The file of archive `id`, when it exists.
pub fn path_of(folder: &Folder, id: &str) -> Option<PathBuf> {
    if !id_ok(id) {
        return None;
    }
    let p = dir(folder).join(format!("{id}.zip"));
    info_of(&format!("{id}.zip"), 0)?;
    p.is_file().then_some(p)
}

fn running() -> &'static Mutex<HashSet<PathBuf>> {
    static RUNNING: OnceLock<Mutex<HashSet<PathBuf>>> = OnceLock::new();
    RUNNING.get_or_init(Default::default)
}

/// Held while one managed backup of a data folder runs (one at a time per folder).
pub struct Running(PathBuf);

impl Running {
    /// `None` when a managed backup of `folder` is already running.
    pub fn take(folder: &Folder) -> Option<Running> {
        let mut r = running().lock().unwrap_or_else(|p| p.into_inner());
        r.insert(folder.dir.clone())
            .then(|| Running(folder.dir.clone()))
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        running()
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(&self.0);
    }
}

/// Makes one managed archive at `now_ms`, then keeps the newest [`KEPT`] of its kind. The caller
/// holds [`Running`]. A second archive in the same second gets `-2`, `-3`, … after the kind.
pub fn create_managed(folder: &Folder, now_ms: i64, automatic: bool) -> Result<Info, Failure> {
    let d = dir(folder);
    private_dir(&d).map_err(|e| Failure::io("the backups folder cannot be made", &e))?;
    let secs = now_ms.div_euclid(1000);
    let kind = if automatic { "auto" } else { "manual" };
    let base = format!("{}-{kind}", stamp(secs));
    let mut id = base.clone();
    let mut n = 1;
    while d.join(format!("{id}.zip")).exists() {
        n += 1;
        id = format!("{base}-{n}");
    }
    let dest = d.join(format!("{id}.zip"));
    let bytes = create_archive(folder, &dest)?;
    prune(folder, automatic);
    Ok(Info {
        id,
        bytes,
        created_at: u64::try_from(secs).unwrap_or(0),
        automatic,
    })
}

/// Deletes the archives of one kind past the newest [`KEPT`].
pub fn prune(folder: &Folder, automatic: bool) {
    for old in list(folder)
        .into_iter()
        .filter(|i| i.automatic == automatic)
        .skip(KEPT)
    {
        let _ = fs::remove_file(dir(folder).join(format!("{}.zip", old.id)));
    }
}

/// Removes what a stopped or crashed backup left in `<data>/backups/` (staging folders, `.part`).
pub fn clean_stale(folder: &Folder) {
    for e in fs::read_dir(dir(folder)).into_iter().flatten().flatten() {
        let name = e.file_name();
        let name = name.to_string_lossy();
        if name.starts_with(".tmp-") {
            let p = e.path();
            let _ = if p.is_dir() {
                fs::remove_dir_all(p)
            } else {
                fs::remove_file(p)
            };
        }
    }
}

fn private_dir(p: &Path) -> std::io::Result<()> {
    fi_lobby::config::private_dir(p).map_err(|_| std::io::Error::other("private dir"))
}

// ---- the archive ---------------------------------------------------------------------------------

/// Files of `keys/` that go into an archive (flat names).
fn key_files(folder: &Folder) -> Vec<(String, PathBuf)> {
    let mut v: Vec<(String, PathBuf)> = fs::read_dir(folder.dir.join("keys"))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.metadata().is_ok_and(|m| m.is_file()))
        .filter_map(|e| {
            let n = e.file_name().to_str()?.to_owned();
            name_ok(&n).then(|| (n, e.path()))
        })
        .collect();
    v.sort();
    v
}

fn name_ok(n: &str) -> bool {
    !n.is_empty()
        && n.len() <= 64
        && !n.starts_with('.')
        && n.bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'-'))
}

fn unique_suffix() -> String {
    format!(
        "{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.subsec_nanos())
    )
}

/// One consistent archive of `folder` at `dest` (which must not exist); its size. Safe while the
/// server runs. `dest` is made whole or not at all.
pub fn create_archive(folder: &Folder, dest: &Path) -> Result<u64, Failure> {
    if dest.exists() {
        return Err(Failure::new(2, "that file already exists"));
    }
    let parent = dest
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map_or_else(|| PathBuf::from("."), Path::to_path_buf);
    if !parent.is_dir() {
        return Err(Failure::new(2, "the folder of that file does not exist"));
    }
    if folder.game_stores().iter().any(|(_, p)| !p.is_file()) || !folder.registry().is_file() {
        return Err(Failure::new(
            4,
            "the data folder has no databases (start the server once first)",
        ));
    }
    let stage = parent.join(format!(".tmp-backup-{}", unique_suffix()));
    private_dir(&stage).map_err(|e| Failure::io("the staging folder cannot be made", &e))?;
    let part = parent.join(format!(".tmp-{}.part", unique_suffix()));
    let done = write_archive(folder, &stage, &part, dest);
    let _ = fs::remove_dir_all(&stage);
    if done.is_err() {
        let _ = fs::remove_file(&part);
    }
    done
}

fn write_archive(folder: &Folder, stage: &Path, part: &Path, dest: &Path) -> Result<u64, Failure> {
    let copy = |e: fi_store::Error| {
        Failure::new(4, format!("a database cannot be copied ({})", e.cause()))
    };
    // Game stores first, registry second (module docs).
    for (name, path) in folder.game_stores() {
        fi_store::backup_file(&path, &stage.join(name)).map_err(copy)?;
    }
    fi_store::backup_file(&folder.registry(), &stage.join("registry.sqlite")).map_err(copy)?;
    let mut o = fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    let file = o
        .open(part)
        .map_err(|e| Failure::io("the archive cannot be created", &e))?;
    let w = |e: std::io::Error| Failure::io("the archive cannot be written", &e);
    let mut z = Writer::new(std::io::BufWriter::new(file));
    z.add_file("registry.sqlite", &stage.join("registry.sqlite"))
        .map_err(w)?;
    for (name, _) in folder.game_stores() {
        z.add_file(name, &stage.join(name)).map_err(w)?;
    }
    for (name, path) in key_files(folder) {
        if let Ok(bytes) = fs::read(path) {
            z.add_bytes(&format!("keys/{name}"), &bytes).map_err(w)?;
        }
    }
    for name in ["server.toml", "privacy.md"] {
        if let Ok(bytes) = fs::read(folder.dir.join(name)) {
            z.add_bytes(name, &bytes).map_err(w)?;
        }
    }
    let out = z.finish().map_err(w)?;
    let file = out
        .into_inner()
        .map_err(|e| Failure::io("the archive cannot be written", e.error()))?;
    file.sync_all().map_err(w)?;
    let bytes = file.metadata().map_or(0, |m| m.len());
    fs::rename(part, dest).map_err(|e| Failure::io("the archive cannot be put in place", &e))?;
    Ok(bytes)
}

// ---- restore -------------------------------------------------------------------------------------

/// What a restore put in place.
#[derive(Debug)]
pub struct Restored {
    /// The registry's schema version.
    pub registry_schema: i64,
    /// The game store's schema version.
    pub game_schema: u32,
    /// Files restored.
    pub files: usize,
}

fn entry_ok(name: &str) -> bool {
    match name.strip_prefix("keys/") {
        Some(k) => name_ok(k),
        None => {
            matches!(name, "registry.sqlite" | "server.toml" | "privacy.md")
                || fi_domain::GameRules::store_files().contains(&name)
        }
    }
}

/// Unpacks `archive` into the empty or missing folder `data`.
pub fn restore(archive: &Path, data: &Path) -> Result<Restored, Failure> {
    if !archive.is_file() {
        return Err(Failure::new(1, "the archive does not exist"));
    }
    let existed = data.exists();
    if existed {
        let mut it =
            fs::read_dir(data).map_err(|_| Failure::new(4, "the data folder cannot be read"))?;
        if it.next().is_some() {
            return Err(Failure::new(
                4,
                "the data folder is not empty: restore only into an empty or missing folder",
            ));
        }
    }
    let mut zip = Reader::open(archive)
        .map_err(|e| Failure::new(4, format!("the archive cannot be read: {e}")))?;
    let mut seen = HashSet::new();
    for e in &zip.entries {
        if !entry_ok(&e.name) {
            return Err(Failure::new(
                4,
                "the archive holds a file a backup never has",
            ));
        }
        if !seen.insert(e.name.clone()) {
            return Err(Failure::new(4, "the archive names a file twice"));
        }
    }
    // `game.sqlite` is required; a game's own store file (`game-fh3.sqlite`) is not: an archive
    // made before it existed restores, and the file starts empty at the next start.
    for need in [
        "registry.sqlite",
        fi_domain::game::GAME_STORE,
        "keys/pin-pepper.key",
        "keys/ip-hash.key",
    ] {
        if !seen.contains(need) {
            return Err(Failure::new(
                4,
                "the archive is not a complete server backup",
            ));
        }
    }
    private_dir(data).map_err(|e| Failure::io("the data folder cannot be made", &e))?;
    let result = place(&mut zip, data);
    if result.is_err() {
        // Leave the folder as it was found.
        if existed {
            for e in fs::read_dir(data).into_iter().flatten().flatten() {
                let p = e.path();
                let _ = if p.is_dir() {
                    fs::remove_dir_all(p)
                } else {
                    fs::remove_file(p)
                };
            }
        } else {
            let _ = fs::remove_dir_all(data);
        }
    }
    result
}

fn place(zip: &mut Reader, data: &Path) -> Result<Restored, Failure> {
    let stage = data.join(".restore-tmp");
    private_dir(&stage).map_err(|e| Failure::io("the staging folder cannot be made", &e))?;
    private_dir(&stage.join("keys"))
        .map_err(|e| Failure::io("the keys folder cannot be made", &e))?;
    let entries = zip.entries.clone();
    for e in &entries {
        let mut o = fs::OpenOptions::new();
        o.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            o.mode(0o600);
        }
        let mut f = o
            .open(stage.join(&e.name))
            .map_err(|e| Failure::io("a file cannot be restored", &e))?;
        zip.extract(e, &mut f)
            .map_err(|e| Failure::new(4, format!("the archive is damaged: {e}")))?;
        f.flush()
            .map_err(|e| Failure::io("a file cannot be restored", &e))?;
        f.sync_all()
            .map_err(|e| Failure::io("a file cannot be restored", &e))?;
    }
    // Both databases are checked before anything is put in place.
    let registry_schema = fi_registry::Registry::file_schema(&stage.join("registry.sqlite"))
        .map_err(|_| Failure::new(4, "registry.sqlite in the archive is not a registry"))?;
    if registry_schema > fi_registry::SCHEMA_VERSION {
        return Err(Failure::new(
            4,
            format!(
                "registry.sqlite is schema {registry_schema}, this server knows up to {}: use a newer forzamp-server",
                fi_registry::SCHEMA_VERSION
            ),
        ));
    }
    if registry_schema < 1 {
        return Err(Failure::new(4, "registry.sqlite in the archive is empty"));
    }
    let game_schema = fi_store::check_file(&stage.join(fi_domain::game::GAME_STORE))
        .map_err(|e| Failure::new(4, e.to_string()))?;
    let stores: Vec<&str> = fi_domain::GameRules::store_files()
        .into_iter()
        .filter(|f| stage.join(f).is_file())
        .collect();
    for file in stores.iter().filter(|f| **f != fi_domain::game::GAME_STORE) {
        fi_store::check_file(&stage.join(file))
            .map_err(|e| Failure::new(4, format!("{file}: {e}")))?;
    }
    for db in std::iter::once("registry.sqlite").chain(stores.iter().copied()) {
        let ok = rusqlite::Connection::open_with_flags(
            stage.join(db),
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .and_then(|c| c.query_row("PRAGMA quick_check", [], |r| r.get::<_, String>(0)))
        .is_ok_and(|s| s == "ok");
        if !ok {
            return Err(Failure::new(4, format!("{db} in the archive is damaged")));
        }
    }
    private_dir(&data.join("keys"))
        .map_err(|e| Failure::io("the keys folder cannot be made", &e))?;
    for e in &entries {
        fs::rename(stage.join(&e.name), data.join(&e.name))
            .map_err(|e| Failure::io("a file cannot be put in place", &e))?;
    }
    let _ = fs::remove_dir_all(&stage);
    Ok(Restored {
        registry_schema,
        game_schema,
        files: entries.len(),
    })
}
