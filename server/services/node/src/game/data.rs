//! One Horizon game's data on the game plane (S-FH3-1): its xtsw schema, its tables and its
//! allowlist, picked by the session's game ([`GameData::of`]) and handed to [`super::rpc`] and the
//! handlers, so one handler serves every Horizon game over that game's own data and nothing
//! names a game's tables in code.
//!
//! - FH2's ([`GameData::fh2`]): the process's game data directory (`fi_gamedata`, checked by
//!   [`super::check_game_data`]): its schema, catalog and Storefront keywords, and
//!   [`super::forza::served`].
//! - FH3's ([`GameData::fh3`]): the schema, settings, catalog and (when listed) Storefront
//!   keywords of FH3's own game data folder ([`load_fh3`], as FM5's schema is read,
//!   [`super::fm5::load_schema`]); its allowlist and Pure replies are [`super::fh3`]'s (the boot
//!   stubs, S-FH3-2; the Logon, card, profile and the boot path's methods with FH2's wire through
//!   FH2's handlers, and `GetGameSettings`, S-FH3-3; the drivatars and the Storefront, S-FH3-5;
//!   `GetFileKeywords`, S-FH3-8), every other FH3 Forza RPC 404 `GAME.NOT_SERVED`; its own
//!   stubbed hosts [`super::stubs::FH3`].
//!
//! The dropped surfaces ([`super::dropped`]) are answered before any game's allowlist is read
//! ([`GameData::served`]). FM5 keeps its own module and table ([`super::fm5`]).

use super::drivatars::Builtin;
use super::errors::ApiError;
use super::forza::{self, Served};
use super::stubs::Stubs;
use fi_gamedb::Catalog;
use fi_xtsw::Schema;
use std::path::Path;
use std::sync::OnceLock;

/// Which methods a game's Forza RPC answers, and how: `(xls, class short name, method)`.
pub type Allowlist = fn(bool, &str, &str) -> Option<Served>;

/// A game's reply of a [`Served::Pure`] method: `(data, xls, class short name, method, params)`.
pub type Pure = fn(&GameData, bool, &str, &str, &serde_json::Value) -> Option<serde_json::Value>;

/// One game's schema, tables and allowlist.
pub struct GameData {
    /// The game code.
    pub game: &'static str,
    /// The game's xtsw schema.
    pub schema: &'static Schema,
    catalog: Option<&'static Catalog>,
    served: Allowlist,
    pure: Pure,
    builtins: fn() -> &'static [Builtin],
    /// The game's Storefront keywords table (`Storefront.GetFileKeywords`), `None` without one:
    /// then the method is not served (404).
    keywords: fn() -> Option<&'static [(String, i32)]>,
    /// The game's own stubbed hosts, after the shared ones.
    pub stubs: Stubs,
    /// How many method ids the game's permission table holds (Logon, GetPermissionsTable).
    permission_ids: usize,
    /// The game's `GameSettings.GetGameSettings` values (FH3's [`super::fh3::GAME_SETTINGS_FILE`]);
    /// `None` for a game without the method.
    game_settings: Option<&'static serde_json::Value>,
    /// The game's shared-content uploads whose format no validator reads: kept as sent, never
    /// handed out ([`super::opaque`]); FH2's are all checked (none here).
    opaque: &'static [super::opaque::Opaque],
}

/// No method served (a game data without a Horizon table).
fn none(_: bool, _: &str, _: &str) -> Option<Served> {
    None
}

/// No Pure reply.
fn no_pure(
    _: &GameData,
    _: bool,
    _: &str,
    _: &str,
    _: &serde_json::Value,
) -> Option<serde_json::Value> {
    None
}

/// No built-in drivatars (a game without their table).
fn no_builtins() -> &'static [Builtin] {
    &[]
}

/// No keywords table.
fn no_keywords() -> Option<&'static [(String, i32)]> {
    None
}

/// FH2's keywords: the process's game data's [`super::storefront::KEYWORDS_FILE`].
fn fh2_keywords() -> Option<&'static [(String, i32)]> {
    Some(super::storefront::FILE_KEYWORDS.as_slice())
}

/// FH3's keywords: its own folder's [`super::fh3::KEYWORDS_FILE`] when the folder lists it
/// ([`load_fh3`]); `None` before, or without the table.
fn fh3_keywords() -> Option<&'static [(String, i32)]> {
    FH3_LOADED.get()?.keywords.as_deref()
}

/// FH3's built-in drivatars: its own folder's [`super::fh3::BUILTIN_TABLE`], read with FH3's
/// schema and catalog by [`load_fh3`]; none before, or when the folder lists no table.
fn fh3_builtins() -> &'static [Builtin] {
    FH3_LOADED.get().map_or(&[], |l| l.builtins.as_slice())
}

/// A game's loaded data, `None` before it is loaded.
type Loader = fn() -> Option<&'static GameData>;

/// Each Horizon game's data by its code.
const LOADERS: [(&str, Loader); 2] = [
    (fi_domain::FH2, fh2_loaded),
    (fi_domain::FH3, GameData::fh3),
];

fn fh2_loaded() -> Option<&'static GameData> {
    Some(GameData::fh2())
}

static FH2: OnceLock<GameData> = OnceLock::new();
/// FH3's game data as [`load_fh3`] read it from one folder, kept whole: two loads at once never
/// mix two folders' files.
struct Fh3Loaded {
    schema: Schema,
    settings: serde_json::Value,
    catalog: Catalog,
    builtins: Vec<Builtin>,
    keywords: Option<Vec<(String, i32)>>,
}

static FH3_LOADED: OnceLock<Fh3Loaded> = OnceLock::new();
static FH3: OnceLock<GameData> = OnceLock::new();

impl GameData {
    /// FH2's, from the process's game data directory. Panics (as `Schema::fh2` does) when that
    /// directory was not checked: the game plane checks it at open, before any FH2 session.
    pub fn fh2() -> &'static GameData {
        FH2.get_or_init(|| GameData {
            game: fi_domain::FH2,
            schema: Schema::fh2(),
            catalog: Some(Catalog::fh2()),
            served: forza::served,
            pure: forza::pure,
            builtins: super::drivatars::builtins,
            keywords: fh2_keywords,
            stubs: &[],
            permission_ids: forza::PERMISSION_IDS,
            game_settings: None,
            opaque: &[],
        })
    }

    /// FH3's, once [`load_fh3`] read its schema, settings and catalog; `None` before.
    pub fn fh3() -> Option<&'static GameData> {
        let loaded = FH3_LOADED.get()?;
        let (schema, settings, catalog) = (&loaded.schema, &loaded.settings, &loaded.catalog);
        Some(FH3.get_or_init(|| GameData {
            game: fi_domain::FH3,
            schema,
            catalog: Some(catalog),
            served: super::fh3::served,
            pure: super::fh3::pure,
            builtins: fh3_builtins,
            keywords: fh3_keywords,
            stubs: super::stubs::FH3,
            permission_ids: super::fh3::PERMISSION_IDS,
            game_settings: Some(settings),
            opaque: super::fh3::OPAQUE,
        }))
    }

    /// The data of `game`'s Horizon dispatch ([`LOADERS`]); a game without a row takes FH2's (the
    /// test titles behave as FH2, `GameRules::of`); 503 when the game's data is not loaded.
    pub fn of(game: &str) -> Result<&'static GameData, ApiError> {
        let load = LOADERS
            .iter()
            .find(|(code, _)| *code == game)
            .map_or(fh2_loaded as Loader, |(_, f)| *f);
        load().ok_or_else(ApiError::unavailable)
    }

    /// A game's data with its schema alone: no tables and nothing served through the Horizon
    /// table (FM5's, for its stored handlers' context).
    pub fn schema_only(game: &'static str, schema: &'static Schema) -> GameData {
        GameData {
            game,
            schema,
            catalog: None,
            served: none,
            pure: no_pure,
            builtins: no_builtins,
            keywords: no_keywords,
            stubs: &[],
            permission_ids: forza::PERMISSION_IDS,
            game_settings: None,
            opaque: &[],
        }
    }

    /// How this game's Forza RPC answers `(xls, short, method)`: a dropped surface's empty success
    /// ([`super::dropped`]) first, then the game's allowlist; `None`: not served (also
    /// `Storefront.GetFileKeywords` of a game without a keywords table).
    pub fn served(&self, xls: bool, short: &str, method: &str) -> Option<Served> {
        if let Some(how) = super::dropped::answer(xls, short, method) {
            return Some(Served::Empty(how));
        }
        if super::storefront::is_keywords(xls, short, method) && self.keywords().is_none() {
            return None;
        }
        (self.served)(xls, short, method)
    }

    /// The game's Storefront keywords (`(text, bucket)` in id order), `None` without a table.
    pub fn keywords(&self) -> Option<&'static [(String, i32)]> {
        (self.keywords)()
    }

    /// The reply of a [`Served::Pure`] method of this game; `None` for any other (or when the game
    /// lacks the table it needs).
    pub fn pure(
        &self,
        xls: bool,
        short: &str,
        method: &str,
        params: &serde_json::Value,
    ) -> Option<serde_json::Value> {
        (self.pure)(self, xls, short, method, params)
    }

    /// How many method ids the game's permission table holds.
    pub fn permission_ids(&self) -> usize {
        self.permission_ids
    }

    /// The game's `GameSettings.GetGameSettings` values, `None` for a game without them.
    pub fn game_settings(&self) -> Option<&'static serde_json::Value> {
        self.game_settings
    }

    /// The row of `(xls, short, method)` in the game's opaque uploads ([`super::opaque`]).
    pub fn opaque(
        &self,
        xls: bool,
        short: &str,
        method: &str,
    ) -> Option<&'static super::opaque::Opaque> {
        super::opaque::find(self.opaque, xls, short, method)
    }

    /// The game's built-in drivatars (FH2's from its table; none for a game without one).
    pub fn builtins(&self) -> &'static [Builtin] {
        (self.builtins)()
    }

    /// The game's catalog; 503 when this game has none yet (its handlers are not served).
    pub fn catalog(&self) -> Result<&'static Catalog, ApiError> {
        self.catalog.ok_or_else(ApiError::unavailable)
    }
}

/// Checks the game data folder `dir` (its manifest and every listed file) and reads the schema
/// `file` from it. The error names the file relative to `dir`, never a path (SERVER.md: no path
/// in the console's lines).
pub fn read_schema(dir: &Path, file: &str) -> Result<Schema, String> {
    let text = read_checked(dir, file)?;
    Schema::from_json(&text).map_err(|e| format!("{file} is not valid: {e}"))
}

/// Checks the game data folder `dir` (its manifest and every listed file) and reads `file`; the
/// error names the file relative to `dir`, never a path.
fn read_checked(dir: &Path, file: &str) -> Result<String, String> {
    let root = dir.display().to_string();
    let named = |e: fi_gamedata::Error| {
        let f = e.file().strip_prefix(&root).unwrap_or(e.file());
        format!("{} {}", f.trim_start_matches(['/', '\\']), e.problem())
    };
    let d = fi_gamedata::Dir::open(dir).map_err(named)?;
    d.verify().map_err(named)?;
    d.read(file).map_err(named)
}

/// Checks FH3's game data in `dir` and keeps, for this process, its schema
/// ([`fi_xtsw::FH3_SCHEMA_FILE`], which takes integer ids in its guid fields: FH3 retyped FH2's
/// i32 club ids as guids), its `GetGameSettings` values ([`super::fh3::GAME_SETTINGS_FILE`], a
/// non-empty object) and its catalog ([`super::fh3::CATALOG_FILE`], built from the install's
/// game database as FH2's), and its built-in drivatars when the folder lists their table
/// ([`super::fh3::BUILTIN_TABLE`], with FH3's own schema and catalog), and its Storefront
/// keywords when the folder lists them ([`super::fh3::KEYWORDS_FILE`]: a listed table that is not
/// valid refuses the folder; without it `GetFileKeywords` is not served). The first loaded wins;
/// every call checks its folder, so a server serving FH3 does not start without them.
pub fn load_fh3(dir: &Path) -> Result<(), String> {
    let schema = read_schema(dir, fi_xtsw::FH3_SCHEMA_FILE)?.with_integer_guids();
    let file = super::fh3::GAME_SETTINGS_FILE;
    let settings = forza::economy_from_json(&read_checked(dir, file)?)
        .map_err(|e| format!("{file} is not valid: {e}"))?;
    let file = super::fh3::CATALOG_FILE;
    let catalog = Catalog::from_json(&read_checked(dir, file)?)
        .map_err(|e| format!("{file} is not valid: {e}"))?;
    let table = super::fh3::BUILTIN_TABLE;
    let builtins = match fi_gamedata::Dir::open(dir) {
        Ok(d) => super::drivatars::builtins_in(&d, table, &schema, &catalog),
        Err(e) => {
            // The file name and the problem only, never a path.
            tracing::warn!(table, problem = %e.problem(), "built-in drivatars left out");
            Vec::new()
        }
    };
    let file = super::fh3::KEYWORDS_FILE;
    let keywords = if fi_gamedata::Dir::open(dir).is_ok_and(|d| d.names().any(|n| n == file)) {
        let list = super::storefront::keywords_from_json(&read_checked(dir, file)?)
            .map_err(|e| format!("{file} is not valid: {e}"))?;
        Some(list)
    } else {
        None
    };
    let _ = FH3_LOADED.set(Fh3Loaded {
        schema,
        settings,
        catalog,
        builtins,
        keywords,
    });
    Ok(())
}
