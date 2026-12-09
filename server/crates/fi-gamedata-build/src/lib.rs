//! Builds a game data directory (`FI_GAME_DATA_DIR`, `fi-world --data-dir`) on the player's own PC
//! from their own game install (its `Mount` folder): a pure-Rust port of `tools/gamedata` (`build.py`,
//! `extract_schema.py`, `extract_fh2.py`, `extract_fh2_packs.py`, `manifest.py`) that writes the
//! very bytes those tools write, so players need no Python (OD-253 B4g, LOCAL_SERVER.md §1,
//! `fi-world gamedata build`).
//!
//! What the install gives (never shipped: AGENTS.md rule 3) is read from the install: the
//! web-service schema from the executable (a minimal PE reader, [`pe`]), the catalog, parts
//! prices and livery shape ids from `media/stripped/gamedbRC.slt` (a bounded SQLite reader,
//! [`sqlite`]) and the track names of its stringtable zips ([`zip`]); the car packs' cars from
//! their `mod.json`/`database.json`/`strings.json`. The published tables (our own, public, in
//! `server/gamedata/`) are compiled in ([`TABLES`]) and copied. Then `manifest.json`.
//!
//! FH3's folder (`--game fh3`: its schema, and its catalog from the same database and English
//! stringtable as FH2's, read through [`Game::circuit_tables`] and either stringtable format,
//! [`fh2::Strings`]) has no Python counterpart either: `build.py` builds FH2's.
//!
//! One table has no Python counterpart: FH2's built-in drivatars ([`drivatars::TABLE`], from
//! `media/drivatarglobalcache/DefaultCache.bin` when the install holds it, the models and their levels only). It
//! is game-derived, so it lives only in `--out`, never in `server/gamedata/`; without the file
//! the build writes no such table and warns.
//!
//! Every input is bounded and every error names the file. Nothing is written outside `--out`:
//! each file goes to a dot-named temporary next to it, then is renamed over it; a folder inside
//! `--out` that is a link is refused; `--out` must be empty or hold an earlier build (its
//! `manifest.json`). Everything is computed before the first write, so a failed build leaves
//! `--out` as it was.

pub mod drivatars;
pub mod fh2;
pub mod packs;
pub mod pe;
pub mod pyjson;
pub mod schema;
pub mod sqlite;
pub mod zip;

use sha2::Digest as _;
use std::fmt;
use std::io::Read as _;
use std::path::{Path, PathBuf};

/// The executable of every game (the AppxManifest's `TitleId` tells them apart).
pub const EXECUTABLE: &str = "forza_durango_release_final.exe";
/// The manifest's name and format (`manifest.py`).
pub const MANIFEST: &str = "manifest.json";
/// The manifest format.
pub const FORMAT: &str = "fi-gamedata/1";
/// The inputs record next to the manifest (a dot file: never listed in the manifest).
pub const INPUTS: &str = ".inputs.json";
/// The largest stringtable zip read.
pub const MAX_ZIP: u64 = 64 << 20;
/// The largest AppxManifest.xml read.
pub const MAX_APPX: u64 = 1 << 20;
/// The most files the manifest lists.
pub const MAX_FILES: usize = 4096;
/// The largest file the manifest hashes.
pub const MAX_LISTED: u64 = 256 << 20;

/// The published tables (`build.py` `MANUAL`), compiled in from `server/gamedata/`.
///
/// The two Storefront keyword tables (`fh2/storefront-keywords.json`,
/// `fh3/storefront-keywords.json`) are hand-picked, not extracted: no install holds a keyword
/// list, its ids or its buckets (the service sent them). They are the Beta's 46 texts of the
/// share screen's `Storefront.str`, with our own ids (position + 1, never reordered) and buckets;
/// FH3's is a byte copy of FH2's, every text being in FH3's own `Storefront.str` too.
pub const TABLES: [(&str, &[u8]); 13] = [
    (
        "fh2/car-names.json",
        include_bytes!("../../../../gamedata/fh2/car-names.json"),
    ),
    (
        "fh2/card-ids.json",
        include_bytes!("../../../../gamedata/fh2/card-ids.json"),
    ),
    (
        "fh2/economy-settings.json",
        include_bytes!("../../../../gamedata/fh2/economy-settings.json"),
    ),
    (
        "fh2/economy.json",
        include_bytes!("../../../../gamedata/fh2/economy.json"),
    ),
    (
        "fh2/gate-confirmations.json",
        include_bytes!("../../../../gamedata/fh2/gate-confirmations.json"),
    ),
    (
        "fh2/gate-tables.json",
        include_bytes!("../../../../gamedata/fh2/gate-tables.json"),
    ),
    (
        "fh2/stats-boards-v2.json",
        include_bytes!("../../../../gamedata/fh2/stats-boards-v2.json"),
    ),
    (
        "fh2/stats-extras.json",
        include_bytes!("../../../../gamedata/fh2/stats-extras.json"),
    ),
    (
        "fh2/stats-layout.json",
        include_bytes!("../../../../gamedata/fh2/stats-layout.json"),
    ),
    (
        "fh2/storefront-keywords.json",
        include_bytes!("../../../../gamedata/fh2/storefront-keywords.json"),
    ),
    (
        "fh2/topspeed.tsv",
        include_bytes!("../../../../gamedata/fh2/topspeed.tsv"),
    ),
    (
        "fh3/game-settings.json",
        include_bytes!("../../../../gamedata/fh3/game-settings.json"),
    ),
    (
        "fh3/storefront-keywords.json",
        include_bytes!("../../../../gamedata/fh3/storefront-keywords.json"),
    ),
];

/// A build error: the file (or folder) and what is wrong with it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error {
    /// The path concerned.
    pub file: String,
    /// The problem.
    pub problem: String,
}

impl Error {
    /// An error about `path`.
    pub fn file(path: impl AsRef<Path>, problem: impl Into<String>) -> Error {
        Error {
            file: path.as_ref().display().to_string(),
            problem: problem.into(),
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.file, self.problem)
    }
}

impl std::error::Error for Error {}

/// Lowercase hex.
pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Reads `path`, at most `max` bytes; a missing file is named as such.
pub fn read_bounded(path: &Path, max: u64) -> Result<Vec<u8>, Error> {
    let file = std::fs::File::open(path).map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            Error::file(path, "is missing")
        } else {
            Error::file(path, format!("cannot be read: {e}"))
        }
    })?;
    let meta = file
        .metadata()
        .map_err(|e| Error::file(path, format!("cannot be read: {e}")))?;
    if !meta.is_file() {
        return Err(Error::file(path, "is not a file"));
    }
    if meta.len() > max {
        return Err(Error::file(path, format!("is larger than {max} bytes")));
    }
    let mut out = Vec::with_capacity(meta.len() as usize);
    file.take(max + 1)
        .read_to_end(&mut out)
        .map_err(|e| Error::file(path, format!("cannot be read: {e}")))?;
    if out.len() as u64 > max {
        return Err(Error::file(path, format!("is larger than {max} bytes")));
    }
    Ok(out)
}

/// The game a directory is built for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Game {
    /// Forza Horizon 2 (TitleId `1A96545B`).
    Fh2,
    /// Forza Motorsport 5 (TitleId `7B35D917`).
    Fm5,
    /// Forza Horizon 3 (TitleId `4CE1DFAB`).
    Fh3,
}

impl Game {
    /// `fh2` / `fm5` / `fh3`.
    pub fn id(self) -> &'static str {
        match self {
            Game::Fh2 => "fh2",
            Game::Fm5 => "fm5",
            Game::Fh3 => "fh3",
        }
    }

    /// The AppxManifest `TitleId`.
    pub fn title_id(self) -> &'static str {
        match self {
            Game::Fh2 => "1A96545B",
            Game::Fm5 => "7B35D917",
            Game::Fh3 => "4CE1DFAB",
        }
    }

    /// The game database's tables of races (`TrackId`, `NumLaps`) a circuit's lap count is read
    /// from, the later's count winning ([`fh2::catalog`]): FH2's career races, then its online
    /// events; FH3's online events only (its `CareerRaces` also name cut and placeholder tracks);
    /// none for FM5 (no catalog built).
    pub fn circuit_tables(self) -> &'static [&'static str] {
        match self {
            Game::Fh2 => &["AnthemEventRaces", "AnthemOnlineEvents"],
            Game::Fh3 => &["AnthemOnlineEvents"],
            Game::Fm5 => &[],
        }
    }

    /// Whether the build reads the game database and its English stringtable for a catalog.
    pub fn has_catalog(self) -> bool {
        !self.circuit_tables().is_empty()
    }

    /// Parses `fh2` / `fm5` / `fh3`.
    pub fn parse(s: &str) -> Option<Game> {
        match s {
            "fh2" => Some(Game::Fh2),
            "fm5" => Some(Game::Fm5),
            "fh3" => Some(Game::Fh3),
            _ => None,
        }
    }
}

/// What to build.
#[derive(Clone, Debug)]
pub struct Options {
    /// `--game`.
    pub game: Game,
    /// `--game-dir`: the game install's `Mount` folder, the one holding
    /// `forza_durango_release_final.exe` (`<install>\Forza\ForzaHorizon2\Mount`), not the
    /// Azimuth folder.
    pub game_dir: PathBuf,
    /// `--pt-br` (FH2 only): the pt-BR track names, as `build.py --pt-br <zip>` adds them; none
    /// without it.
    pub pt_br: Option<PtBr>,
    /// `--out`.
    pub out: PathBuf,
    /// `--packs`: the installed car packs (FH2 only), one folder per pack.
    pub packs: Option<PathBuf>,
}

/// One input file, as `.inputs.json` records it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Input {
    /// Its path relative to the Mount folder, `/`-separated.
    pub name: String,
    /// Its size.
    pub size: u64,
    /// Its SHA-256.
    pub sha256: String,
}

/// A finished build.
#[derive(Clone, Debug)]
pub struct Built {
    /// The files the manifest lists.
    pub files: Vec<String>,
    /// The install files read.
    pub inputs: Vec<Input>,
    /// The SHA-256 of `manifest.json`.
    pub manifest_sha256: String,
    /// False when `--out` was already up to date and nothing was written.
    pub rebuilt: bool,
    /// Car packs skipped as another game's (`packs::extract`) and the built-in drivatars' cache
    /// missing or left out ([`drivatars`]); empty when nothing was rebuilt.
    pub warnings: Vec<String>,
}

/// Where `--pt-br` reads the pt-BR `Tracks.str` from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PtBr {
    /// Bare `--pt-br`: the install's own `media/stripped/stringtables/br.zip` (the zip the
    /// official catalog was built with: `build.py --pt-br <Mount>/media/stripped/stringtables/br.zip`).
    Install,
    /// `--pt-br <zip>`: that stringtable zip.
    Zip(PathBuf),
}

/// `--game-dir`, which must hold the executable itself: the install's `Mount` folder.
pub fn mount_of(game_dir: &Path) -> Result<PathBuf, Error> {
    if game_dir.join(EXECUTABLE).is_file() {
        return Ok(game_dir.to_path_buf());
    }
    Err(Error::file(
        game_dir.join(EXECUTABLE),
        "is missing (--game-dir is the game install's Mount folder, \
         <install>\\Forza\\ForzaHorizon2\\Mount, not the Azimuth folder)",
    ))
}

/// Refuses an install whose AppxManifest names another game: FH2 when it names another title,
/// FM5 and FH3 unless it names their own (the launcher's GameContentLocation rule: every game
/// ships an executable of the same name).
fn check_title(mount: &Path, game: Game) -> Result<(), Error> {
    let path = mount.join("AppxManifest.xml");
    let title = match read_bounded(&path, MAX_APPX) {
        Ok(bytes) => title_id(&String::from_utf8_lossy(&bytes)),
        Err(_) => None,
    };
    match title {
        Some(t) if t.eq_ignore_ascii_case(game.title_id()) => Ok(()),
        None if game == Game::Fh2 => Ok(()),
        Some(t) => Err(Error::file(
            path,
            format!("names title {t}, not {}'s", game.id()),
        )),
        None => Err(Error::file(
            path,
            format!("does not name {}'s title", game.id()),
        )),
    }
}

/// `TitleId="XXXXXXXX"` of an AppxManifest.
fn title_id(xml: &str) -> Option<String> {
    let mut rest = xml;
    while let Some(at) = rest.find("TitleId") {
        let before_ok = at == 0
            || !rest.as_bytes()[at - 1].is_ascii_alphanumeric() && rest.as_bytes()[at - 1] != b'_';
        let tail = rest[at + 7..].trim_start();
        rest = &rest[at + 7..];
        if !before_ok {
            continue;
        }
        let Some(tail) = tail.strip_prefix('=') else {
            continue;
        };
        let Some(tail) = tail.trim_start().strip_prefix('"') else {
            continue;
        };
        let id = tail.get(..8)?;
        if id.bytes().all(|b| b.is_ascii_hexdigit()) && tail[8..].starts_with('"') {
            return Some(id.to_string());
        }
    }
    None
}

impl Input {
    /// The record of `bytes` read as `name`.
    pub fn of(name: impl Into<String>, bytes: &[u8]) -> Input {
        Input {
            name: name.into(),
            size: bytes.len() as u64,
            sha256: hex(&sha2::Sha256::digest(bytes)),
        }
    }
}

/// The version of the builder's output rules: bump it with every change to what it writes from
/// the same inputs, so a folder built by an older `fi-world` is rebuilt.
pub const BUILDER: u32 = 3;

/// The SHA-256 of the compiled published tables (names and bytes): `.inputs.json`'s `tables`.
pub fn tables_sha256() -> String {
    let mut h = sha2::Sha256::new();
    for (name, bytes) in TABLES {
        h.update(name.as_bytes());
        h.update([0]);
        h.update((bytes.len() as u64).to_le_bytes());
        h.update(bytes);
    }
    hex(&h.finalize())
}

/// The install files a build reads, read (the first stage of [`files`]).
pub struct Install {
    mount: PathBuf,
    exe: Vec<u8>,
    slt: Option<Vec<u8>>,
    en: Option<Vec<u8>>,
    br: Option<(PathBuf, Vec<u8>)>,
    packs: Option<packs::Packs>,
    /// FH2's DefaultCache.bin when the install holds it (`Err`: why it could not be read).
    drivatars: Option<Result<Vec<u8>, String>>,
    /// Every file read, in order: Mount-relative names, then `packs/<pack>/<file>`.
    pub inputs: Vec<Input>,
}

const SLT: &str = "media/stripped/gamedbRC.slt";
const EN: &str = "media/stripped/stringtables/EN.zip";
const BR: &str = "media/stripped/stringtables/br.zip";

/// Reads every input of `opts` (bounded; a missing one is named).
pub fn read_install(opts: &Options) -> Result<Install, Error> {
    let mount = mount_of(&opts.game_dir)?;
    check_title(&mount, opts.game)?;
    let mut inputs = Vec::new();
    let read = |inputs: &mut Vec<Input>, rel: &str, max: u64| -> Result<Vec<u8>, Error> {
        let bytes = read_bounded(&mount.join(rel), max)?;
        inputs.push(Input::of(rel, &bytes));
        Ok(bytes)
    };
    let exe = read(&mut inputs, EXECUTABLE, pe::MAX_FILE as u64)?;
    let (mut slt, mut en, mut br) = (None, None, None);
    if opts.game.has_catalog() {
        slt = Some(read(&mut inputs, SLT, sqlite::MAX_FILE as u64)?);
        en = Some(read(&mut inputs, EN, MAX_ZIP)?);
    }
    match (&opts.pt_br, opts.game) {
        (Some(_), Game::Fm5 | Game::Fh3) => {
            return Err(Error::file(&opts.game_dir, "--pt-br is for fh2 only"));
        }
        (Some(PtBr::Install), Game::Fh2) => {
            let bytes = read_bounded(&mount.join(BR), MAX_ZIP)?;
            inputs.push(Input::of(BR, &bytes));
            br = Some((mount.join(BR), bytes));
        }
        (Some(PtBr::Zip(zip)), Game::Fh2) => {
            let bytes = read_bounded(zip, MAX_ZIP)?;
            inputs.push(Input::of(format!("pt-br:{}", zip.display()), &bytes));
            br = Some((zip.clone(), bytes));
        }
        (None, _) => {}
    }
    let packs = match (&opts.packs, opts.game) {
        (Some(_), Game::Fm5 | Game::Fh3) => {
            return Err(Error::file(&opts.game_dir, "--packs is for fh2 only"));
        }
        (Some(dir), Game::Fh2) => {
            let mut read = Vec::new();
            let p = packs::read(dir, &mut read)?;
            inputs.extend(read.into_iter().map(|i| Input {
                name: format!("packs/{}", i.name),
                ..i
            }));
            Some(p)
        }
        (None, _) => None,
    };
    // Optional: an install without the built-in drivatars' cache still builds (a warning).
    let mut drivatars = None;
    if opts.game == Game::Fh2 && mount.join(drivatars::SOURCE).is_file() {
        drivatars = Some(
            match read_bounded(&mount.join(drivatars::SOURCE), drivatars::MAX_FILE) {
                Ok(bytes) => {
                    inputs.push(Input::of(drivatars::SOURCE, &bytes));
                    Ok(bytes)
                }
                Err(e) => Err(e.to_string()),
            },
        );
    }
    Ok(Install {
        mount,
        exe,
        slt,
        en,
        br,
        packs,
        drivatars,
        inputs,
    })
}

fn track_names(path: &Path, zip_bytes: &[u8]) -> Result<fh2::Strings, Error> {
    let table = zip::read_member(zip_bytes, "Tracks.str").map_err(|e| Error::file(path, e))?;
    fh2::Strings::parse(&table).map_err(|e| Error::file(path, format!("Tracks.str {e}")))
}

/// The catalog of `game`'s database (FH2's and FH3's): its JSON, and the database and digest for
/// FH2's other tables.
fn catalog_of(game: Game, install: &Install) -> Result<(String, sqlite::Db<'_>, String), Error> {
    let mount = &install.mount;
    let slt_path = mount.join(SLT);
    let slt = install
        .slt
        .as_deref()
        .ok_or_else(|| Error::file(&slt_path, "is missing"))?;
    let digest = hex(&sha2::Sha256::digest(slt));
    let db = sqlite::Db::open(slt).map_err(|e| Error::file(&slt_path, e))?;
    let en = install
        .en
        .as_deref()
        .ok_or_else(|| Error::file(mount.join(EN), "is missing"))?;
    let mut names = vec![("en", track_names(&mount.join(EN), en)?)];
    if let Some((path, br)) = &install.br {
        names.push(("pt-BR", track_names(path, br)?));
    }
    let catalog = fh2::catalog(&db, &digest, &names, game.circuit_tables())
        .map_err(|e| Error::file(&slt_path, e))?;
    Ok((catalog, db, digest))
}

/// A file of the directory: its `/`-separated name and its bytes.
pub type NamedFile = (String, Vec<u8>);

/// Computes every file of the directory from the read install, without writing.
pub fn compute(game: Game, install: &Install) -> Result<(Vec<NamedFile>, Vec<String>), Error> {
    let mut warnings = Vec::new();
    let mount = &install.mount;
    let schema = schema::schema(&install.exe, EXECUTABLE)
        .map_err(|e| Error::file(mount.join(EXECUTABLE), e))?;
    let mut out: Vec<NamedFile> = Vec::new();
    match game {
        // FM5: the schema only (its other tables come with its handlers).
        Game::Fm5 => {
            out.push(("fm5/xtsw-schema.json".into(), schema.into_bytes()));
        }
        // FH3: the schema and the catalog of its database (its other tables come with their
        // handlers).
        Game::Fh3 => {
            out.push(("fh3/xtsw-schema.json".into(), schema.into_bytes()));
            let (catalog, _, _) = catalog_of(game, install)?;
            out.push(("fh3/catalog.json".into(), catalog.into_bytes()));
        }
        Game::Fh2 => {
            out.push(("fh2/xtsw-schema.json".into(), schema.into_bytes()));
            let slt_path = mount.join(SLT);
            let (catalog, db, digest) = catalog_of(game, install)?;
            let parts = fh2::parts(&db, &digest).map_err(|e| Error::file(&slt_path, e))?;
            let shapes = fh2::livery_shapes(&db, &digest).map_err(|e| Error::file(&slt_path, e))?;
            let packs = match &install.packs {
                Some(p) => {
                    let base = pyjson::loads(&catalog).map_err(|e| Error::file(&slt_path, e))?;
                    let (json, w) = packs::extract(p, &base)?;
                    warnings = w;
                    json
                }
                None => packs::empty(),
            };
            out.push(("fh2/catalog.json".into(), catalog.into_bytes()));
            out.push(("fh2/parts.json".into(), parts.into_bytes()));
            out.push(("fh2/livery-shapes.json".into(), shapes.into_bytes()));
            out.push(("fh2/packs.json".into(), packs.into_bytes()));
            let source = mount.join(drivatars::SOURCE);
            match &install.drivatars {
                Some(Ok(bytes)) => match drivatars::table(bytes) {
                    Ok(t) => {
                        if t.skipped > 0 {
                            warnings.push(format!(
                                "{}: {} built-in drivatars left out (malformed)",
                                source.display(),
                                t.skipped
                            ));
                        }
                        out.push((drivatars::TABLE.into(), t.json.into_bytes()));
                    }
                    Err(e) => {
                        warnings.push(format!("{}: {e}; no built-in drivatars", source.display()))
                    }
                },
                Some(Err(e)) => warnings.push(format!("{e}; no built-in drivatars")),
                None => warnings.push(format!(
                    "{} is missing: no built-in drivatars",
                    source.display()
                )),
            }
        }
    }
    for (name, bytes) in TABLES {
        out.push((name.to_string(), bytes.to_vec()));
    }
    Ok((out, warnings))
}

/// [`read_install`] then [`compute`]: every file of the directory and the inputs read.
pub fn files(opts: &Options) -> Result<(Vec<NamedFile>, Vec<Input>), Error> {
    let install = read_install(opts)?;
    let (files, _) = compute(opts.game, &install)?;
    Ok((files, install.inputs))
}

/// Builds the directory into `opts.out`: the files, `manifest.json`, then `.inputs.json`. When
/// `--out` already holds a build of the same game from the same inputs, tables and [`BUILDER`]
/// whose files still match its manifest, nothing is computed or written (`rebuilt: false`).
pub fn build(opts: &Options) -> Result<Built, Error> {
    let out = &opts.out;
    prepare_out(out)?;
    let install = read_install(opts)?;
    let record = render_inputs(opts.game, &install.inputs);
    if let Some(sha) = up_to_date(out, &record) {
        return Ok(Built {
            files: scan(out)?.into_iter().map(|(n, _)| n).collect(),
            inputs: install.inputs,
            manifest_sha256: sha,
            rebuilt: false,
            warnings: Vec::new(),
        });
    }
    let (files, warnings) = compute(opts.game, &install)?;
    // The old record goes first and the new one last: a build cut short is never up to date.
    let _ = std::fs::remove_file(out.join(INPUTS));
    for (name, bytes) in &files {
        write_inside(out, name, bytes)?;
    }
    // A table this build does not write must not outlive an earlier build's.
    if opts.game == Game::Fh2 && !files.iter().any(|(n, _)| n == drivatars::TABLE) {
        let stale = out.join(drivatars::TABLE);
        if std::fs::symlink_metadata(&stale).is_ok_and(|m| m.is_file()) {
            std::fs::remove_file(&stale)
                .map_err(|e| Error::file(&stale, format!("cannot be removed: {e}")))?;
        }
    }
    let listed = scan(out)?;
    let manifest = render_manifest(&listed);
    write_inside(out, MANIFEST, manifest.as_bytes())?;
    write_inside(out, INPUTS, record.as_bytes())?;
    Ok(Built {
        files: listed.into_iter().map(|(n, _)| n).collect(),
        inputs: install.inputs,
        manifest_sha256: hex(&sha2::Sha256::digest(manifest.as_bytes())),
        rebuilt: true,
        warnings,
    })
}

/// The manifest's SHA-256 when `out` holds `record` and files that match its manifest.
fn up_to_date(out: &Path, record: &str) -> Option<String> {
    let have = std::fs::read(out.join(INPUTS)).ok()?;
    if have != record.as_bytes() {
        return None;
    }
    let manifest = std::fs::read(out.join(MANIFEST)).ok()?;
    let listed = scan(out).ok()?;
    (render_manifest(&listed).as_bytes() == manifest.as_slice())
        .then(|| hex(&sha2::Sha256::digest(&manifest)))
}

/// `--out` must be a folder (created when missing), not a link, empty or holding a manifest.
fn prepare_out(out: &Path) -> Result<(), Error> {
    match std::fs::symlink_metadata(out) {
        Ok(m) if m.file_type().is_symlink() => return Err(Error::file(out, "is a link")),
        Ok(m) if !m.is_dir() => return Err(Error::file(out, "is not a folder")),
        Ok(_) => {
            let mut entries = std::fs::read_dir(out)
                .map_err(|e| Error::file(out, format!("cannot be read: {e}")))?;
            if entries.next().is_some() && !out.join(MANIFEST).is_file() {
                return Err(Error::file(
                    out,
                    "is not empty and holds no earlier build (manifest.json)",
                ));
            }
        }
        Err(_) => std::fs::create_dir_all(out)
            .map_err(|e| Error::file(out, format!("cannot be created: {e}")))?,
    }
    Ok(())
}

/// Writes `out/<name>` (a `/`-separated relative name of plain parts) through a temporary.
fn write_inside(out: &Path, name: &str, bytes: &[u8]) -> Result<(), Error> {
    let parts: Vec<&str> = name.split('/').collect();
    if parts
        .iter()
        .any(|p| p.is_empty() || *p == "." || *p == "..")
    {
        return Err(Error::file(out.join(name), "is not a plain relative name"));
    }
    let mut dir = out.to_path_buf();
    for p in &parts[..parts.len() - 1] {
        dir.push(p);
        match std::fs::symlink_metadata(&dir) {
            Ok(m) if m.file_type().is_symlink() || !m.is_dir() => {
                return Err(Error::file(&dir, "is a link or a file, not a folder"));
            }
            Ok(_) => {}
            Err(_) => std::fs::create_dir(&dir)
                .map_err(|e| Error::file(&dir, format!("cannot be created: {e}")))?,
        }
    }
    let last = parts[parts.len() - 1];
    let target = dir.join(last);
    let tmp = dir.join(format!(".{last}.tmp"));
    std::fs::write(&tmp, bytes)
        .map_err(|e| Error::file(&tmp, format!("cannot be written: {e}")))?;
    std::fs::rename(&tmp, &target)
        .map_err(|e| Error::file(&target, format!("cannot be written: {e}")))
}

/// `manifest.py`'s `scan`: every file under `root` but dot names and the manifest, sorted, with
/// its SHA-256 (links to folders are not walked).
pub fn scan(root: &Path) -> Result<Vec<(String, String)>, Error> {
    let mut files = Vec::new();
    walk(root, root, &mut files, 0)?;
    files.sort();
    Ok(files)
}

fn walk(
    root: &Path,
    dir: &Path,
    files: &mut Vec<(String, String)>,
    depth: usize,
) -> Result<(), Error> {
    if depth > 16 {
        return Err(Error::file(dir, "is nested too deeply"));
    }
    let mut entries: Vec<(String, PathBuf, std::fs::FileType)> = Vec::new();
    for e in std::fs::read_dir(dir).map_err(|e| Error::file(dir, format!("cannot be read: {e}")))? {
        let e = e.map_err(|e| Error::file(dir, format!("cannot be read: {e}")))?;
        let name = e
            .file_name()
            .into_string()
            .map_err(|_| Error::file(dir, "holds a name that is not UTF-8"))?;
        let ty = e
            .file_type()
            .map_err(|e| Error::file(dir, format!("cannot be read: {e}")))?;
        entries.push((name, e.path(), ty));
    }
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    for (name, path, ty) in entries {
        if name.starts_with('.') {
            continue;
        }
        let is_dir = ty.is_dir() || (ty.is_symlink() && path.is_dir());
        if is_dir {
            if !ty.is_symlink() {
                walk(root, &path, files, depth + 1)?;
            }
            continue;
        }
        let rel = path
            .strip_prefix(root)
            .map_err(|_| Error::file(&path, "is outside the folder"))?
            .components()
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join("/");
        if rel == MANIFEST {
            continue;
        }
        if files.len() >= MAX_FILES {
            return Err(Error::file(
                root,
                format!("holds more than {MAX_FILES} files"),
            ));
        }
        let bytes = read_bounded(&path, MAX_LISTED)?;
        files.push((rel, hex(&sha2::Sha256::digest(&bytes))));
    }
    Ok(())
}

/// `manifest.py`'s `render`.
pub fn render_manifest(files: &[(String, String)]) -> String {
    use pyjson::{Style, Value};
    let files = Value::Dict(
        files
            .iter()
            .map(|(n, h)| (n.clone(), Value::str(h.clone())))
            .collect(),
    );
    let v = Value::dict([("format", Value::str(FORMAT)), ("files", files)]);
    pyjson::dumps(&v, Style::indented(true, true)) + "\n"
}

/// `.inputs.json`: the game, [`BUILDER`], the compiled tables' SHA-256 and every install file
/// read (name, size, SHA-256).
pub fn render_inputs(game: Game, inputs: &[Input]) -> String {
    use pyjson::{Style, Value};
    let list = inputs
        .iter()
        .map(|i| {
            Value::dict([
                ("name", Value::str(i.name.clone())),
                ("size", Value::Int(i128::from(i.size))),
                ("sha256", Value::str(i.sha256.clone())),
            ])
        })
        .collect();
    let v = Value::dict([
        ("format", Value::str("fi-gamedata-build/1")),
        ("game", Value::str(game.id())),
        ("builder", Value::Int(i128::from(BUILDER))),
        ("tables", Value::str(tables_sha256())),
        ("inputs", Value::List(list)),
    ]);
    pyjson::dumps(&v, Style::indented(false, true)) + "\n"
}

/// The `gamedata build` arguments (after `gamedata`).
pub fn parse_args(args: &[std::ffi::OsString]) -> Result<Options, String> {
    let mut it = args.iter();
    if it.next().and_then(|a| a.to_str()) != Some("build") {
        return Err(
            "usage: gamedata build --game fh2|fm5|fh3 --game-dir <the install's Mount folder> --out <dir> \
             [--pt-br [<zip>]] [--packs <dir>]"
                .into(),
        );
    }
    let (mut game, mut dir, mut out, mut packs) = (None, None, None, None);
    let mut pt_br: Option<PtBr> = None;
    let mut it = it.peekable();
    while let Some(flag) = it.next() {
        let flag = flag.to_str().ok_or("an argument is not UTF-8")?.to_owned();
        if flag == "--pt-br" {
            if pt_br.is_some() {
                return Err("--pt-br is given twice".into());
            }
            // Bare, or followed by a zip (any value that is not the next flag).
            pt_br = Some(
                match it.next_if(|v| !v.to_str().is_some_and(|v| v.starts_with("--"))) {
                    Some(zip) => PtBr::Zip(zip.into()),
                    None => PtBr::Install,
                },
            );
            continue;
        }
        let value = it.next().ok_or_else(|| format!("{flag} needs a value"))?;
        let slot = match flag.as_str() {
            "--game" => &mut game,
            "--game-dir" => &mut dir,
            "--out" => &mut out,
            "--packs" => &mut packs,
            other => return Err(format!("unknown argument {other}")),
        };
        if slot.replace(value.clone()).is_some() {
            return Err(format!("{flag} is given twice"));
        }
    }
    let game = game.ok_or("--game is required")?;
    let game = Game::parse(game.to_str().unwrap_or("")).ok_or("--game must be fh2, fm5 or fh3")?;
    Ok(Options {
        game,
        game_dir: dir.ok_or("--game-dir is required")?.into(),
        out: out.ok_or("--out is required")?.into(),
        packs: packs.map(PathBuf::from),
        pt_br,
    })
}
