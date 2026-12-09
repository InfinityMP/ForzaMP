// The reply builders (`lightweight`, `heavyweight`, `for_owner`, `keywords`), the keyword list and
// its checks, the car filters and the text cleaning are copied from fi-surfaces
// src/game/proxy/universe/storefront.rs and inbox.rs (`clean_text`) at fork e7566ea, the filters,
// ordering, marks and limits from fi-db src/storefront.rs (OD-253 B3a debt: shared game-plane code,
// moved to one crate when fi-surfaces' SQL path is deleted, SERVER_PLAN.md §5). Builders are
// unchanged, so the bytes the game reads are the production ones (node-tests compares them).
//! The Storefront of every player of the server (production:
//! `fi_surfaces::game::proxy::universe::storefront` over `fi_db::storefront`; SERVER.md §9,
//! DESIGN.md §5.3, GAME_PLATFORM.md §3a "Storefront"): designs, vinyl groups and tunes.
//!
//! **Sharing** (`StorefrontLivery` / `StorefrontLayerGroup` / `StorefrontTuning.Create`): one of
//! the caller's own versioned liveries (with its design, a car the game can name and a design the
//! current `fi_peerdata` passes: T-S2.md §8.6-8.7), vinyl groups or tunes; the car and layers are
//! the item's, a tune keeps its search fields (`meta`). A re-share of the same item updates its
//! header, as production; a file taken off by reports stays off, and so does another item of the
//! same player with the same content. At most [`MAX_SHARED`] files per player.
//!
//! **Browsing** reads every player's files (`Search*Files`, `GetCuratedContent` most used first
//! and the caller's own last, `GetFileHeavyWeightData`, `GetFileDataIfShared`);
//! `GetMyFileList` and the owner's edits only the caller's. A file taken off by reports is
//! shown to its owner alone (under review). A banned player's files, groups and tunes are shown,
//! retrieved and marked by nobody else (production's `VISIBLE`, the registry's `banned_xuids`
//! read before the job: `super::social::before`); its rows are kept and come back with an unban.
//!
//! **Previews.** The owner sees its own preview as it sent it; another player's file shows the
//! server's re-encode of it (`fi_peerdata::livery_thumbnail`; a livery's through
//! `super::liveries::thumbnail_of`), never the sender's bytes, and only when the preview passed
//! the pipeline at share time (`preview_version`). A vinyl group's thumbnail likewise. The
//! re-encodes and the re-checks of a retrieve run off the store's threads, between a read job
//! and the write job counting the download ([`heavy`], [`retrieve_group`], [`retrieve_tune`]).
//!
//! **Marks** (production's `mark_in`): likes, uses, views, downloads and reports count once per
//! player and file, never on the player's own file or one taken off; a download is a full
//! retrieve of the shared item (`RetrieveVersionedLayerGroupById`, `RetrieveVersionedTuneById`,
//! `RetrieveVersionedLiveryById` without its thumbnail) or `AddReferenceTo*`; the
//! [`STRIKES_TO_REMOVE`]th report takes the file off. Follows are kept per follower XUID for a
//! creator the server has served (never oneself).
//!
//! **Libraries and versions** (`OnlineProfile` vinyl groups and car setups; `ContentVersioning`
//! groups and tunes): as production (caps [`MAX_GROUP_DRAFTS`], [`MAX_SETUPS`], the newest
//! [`MAX_VERSIONS`] unshared versions of each kind), ids minted at random as the liveries'
//! (`super::liveries::mint_id`), a replay answering the id it minted.
//!
//! **Uploads are untrusted** (DESIGN.md §5.5): every vinyl group, setup, tune, preview and
//! thumbnail is checked by `fi_peerdata` before it is stored ([`check`], run off the writer by
//! [`super::rpc`]); each stored row records the rules version it passed and a row kept under
//! older rules is checked again before another player is handed it.
//!
//! **Soft limit** (DESIGN.md §7.6): past [`game_soft_limit`] bytes of its game store file
//! (`game.sqlite`, `game-fh3.sqlite`: each file on its own) every new
//! upload of this module, of `super::liveries` and of `super::opaque` is refused as a blocked
//! upload is (a warning logged); marks, follows, edits and play go on.
//!
//! Not here: production's per-profile rate limits (429 buckets) and the moderator routes; no
//! integrity car gates (OD-253 Q10).

use super::drivatars;
use super::errors::ApiError;
use super::forza::{self, Badge, Reply, Served, XlsError, game_time};
use super::liveries::{self, Design};
use super::local::sql_xuid;
use super::rpc::Ctx;
use fi_domain::UnixMs;
use fi_gamedb::Catalog;
use fi_peerdata::Refusal;
use fi_store::Db;
use fi_xtsw::truncate_utf16;
use rusqlite::{OptionalExtension, params};
use serde_json::{Value as Json, json};
use std::collections::HashMap;
use std::sync::atomic::{AtomicI64, Ordering};

/// `Storefront.*` methods served (production's list).
pub const STOREFRONT: [&str; 20] = [
    "AddFavoriteUser",
    "BatchIncrementViews",
    "ChangeFileDescription",
    "ChangeFileTitle",
    "GetCuratedContent",
    "GetFileDataIfShared",
    "GetFileHeavyWeightData",
    "GetFileKeywords",
    "GetMyFileList",
    "IncrementLikes",
    "IncrementUsage",
    "IncrementViews",
    "RemoveFavoriteUser",
    "RemoveFile",
    "ReportContent",
    "SearchLayerGroupFiles",
    "SearchLiveryFiles",
    "SearchTuningFiles",
    "SynchronizeSharedFiles",
    "ToggleFollowedCreator",
];

/// `ContentVersioning.*` methods served here (the livery ones are `super::liveries`', but
/// `AddReferenceToVersionedLivery`; production's list).
pub const VERSIONING: [&str; 10] = [
    "AddReferenceToVersionedLayerGroup",
    "AddReferenceToVersionedLivery",
    "AddReferenceToVersionedTune",
    "CreateVersionedLayerGroup",
    "CreateVersionedTune",
    "CreateVersionedTuneFromStructs",
    "RemoveReferenceToVersionedLayerGroup",
    "RemoveReferenceToVersionedTune",
    "RetrieveVersionedLayerGroupById",
    "RetrieveVersionedTuneById",
];

/// `OnlineProfile.*` library methods served (production's list).
pub const LIBRARY: [&str; 8] = [
    "DeleteCarSetup",
    "DeleteLivery",
    "DeleteLiveryGroup",
    "RenameCarSetup",
    "RenameLivery",
    "RenameLiveryGroup",
    "UpdateCarSetup",
    "UpdateLiveryGroup",
];

/// `fileHeader.Type` of a design (seen in `StorefrontLivery.Create`).
pub const FILE_TYPE_LIVERY: i32 = 2;
/// A title's length, characters (the Beta's).
pub const TITLE_CHARS: usize = 16;
/// A description's length, characters (the Beta's).
pub const DESCRIPTION_CHARS: usize = 256;
/// A search's length when the game asks for none (the Beta's).
pub const DEFAULT_SEARCH: i64 = 50;
/// The most files one search, list or detail answers.
pub const MAX_RESULTS: i64 = 200;
/// The most files one `GetFileHeavyWeightData` answers (each carries its preview).
pub const MAX_HEAVY: usize = 100;
/// The files of one `GetFileHeavyWeightData` that carry their preview (the rest answer an empty
/// `PreviewPayload`): 12, a page of the game's grid.
pub const MAX_PREVIEWS: usize = 12;
/// Files one profile shares (production's `fi_db::storefront::MAX_SHARED`).
pub const MAX_SHARED: i64 = 100;
/// The largest preview kept (production's `MAX_PREVIEW`, the schema's `PreviewPayload`).
pub const MAX_PREVIEW: usize = 409_600;
/// A search text's length, characters (production's `MAX_SEARCH_CHARS`).
pub const MAX_SEARCH_CHARS: usize = 64;
/// Vinyl groups in one player's library (production's `MAX_GROUP_DRAFTS`).
pub const MAX_GROUP_DRAFTS: i64 = 200;
/// Car setups in one player's library (production's `MAX_SETUPS`).
pub const MAX_SETUPS: i64 = 300;
/// Versioned vinyl groups or tunes one player keeps of each kind besides the shared ones
/// (production's `MAX_VERSIONS`).
pub const MAX_VERSIONS: i64 = 100;
/// Reports from different players that take a file off (production's `STRIKES_TO_REMOVE`).
pub const STRIKES_TO_REMOVE: i64 = 3;
/// The longest library or version name kept (production's `MAX_NAME_CHARS`).
pub const MAX_NAME_CHARS: usize = fi_peerdata::content::NAME_CHARS_MAX;
/// The default per-server soft limit on `game.sqlite` (DESIGN.md §7.6: 4 GiB). SERVER.md §5 has
/// no `server.toml` key for it yet: the process uses this unless [`set_game_soft_limit`] is
/// called.
pub const GAME_SOFT_LIMIT_BYTES: i64 = 4 * 1024 * 1024 * 1024;

static SOFT_LIMIT: AtomicI64 = AtomicI64::new(GAME_SOFT_LIMIT_BYTES);

/// The process's soft limit on `game.sqlite`, bytes ([`GAME_SOFT_LIMIT_BYTES`] by default).
pub fn game_soft_limit() -> i64 {
    SOFT_LIMIT.load(Ordering::Relaxed)
}

/// Sets the process's soft limit on `game.sqlite` (a future setting; tests).
pub fn set_game_soft_limit(bytes: i64) {
    SOFT_LIMIT.store(bytes.max(0), Ordering::Relaxed);
}

/// Whether the game store file of `store` is past the soft limit (each file on its own); past it
/// a warning is logged.
pub fn full(store: &Db) -> Result<bool, ApiError> {
    let bytes = fi_store::area::storefront::game_bytes(store.conn())?;
    let limit = game_soft_limit();
    if bytes > limit {
        tracing::warn!(
            bytes,
            limit,
            "game.sqlite is past its soft limit: an upload refused"
        );
        return Ok(true);
    }
    Ok(false)
}

/// The game data file of the Storefront keywords.
pub const KEYWORDS_FILE: &str = "fh2/storefront-keywords.json";

/// Storefront keywords: (text, bucket), the Beta's list. Bucket 0 fills KEYWORD 1 (what the file
/// is), 1 fills KEYWORD 2 (its style). Ids are the position + 1, kept stable: shared files store
/// them. The texts are the game's own (Storefront.str), so the list is the game data's
/// [`KEYWORDS_FILE`] (`{"keywords": [[text, bucket], ...]}`, in id order), read once; every file
/// type gets the same list.
pub static FILE_KEYWORDS: fi_gamedata::Lazy<Vec<(String, i32)>> =
    fi_gamedata::Lazy::new(|| fi_gamedata::parse(KEYWORDS_FILE, keywords_from_json));

/// The keywords of a keywords JSON: a non-empty list of `[text, bucket]`, bucket 0 or 1.
pub fn keywords_from_json(text: &str) -> Result<Vec<(String, i32)>, String> {
    #[derive(serde::Deserialize)]
    struct Raw {
        keywords: Vec<(String, i32)>,
    }
    let raw: Raw = serde_json::from_str(text).map_err(|e| e.to_string())?;
    if raw.keywords.is_empty()
        || raw
            .keywords
            .iter()
            .any(|(k, b)| k.is_empty() || !(0..=1).contains(b))
    {
        return Err("keywords must be a non-empty list of [text, 0 or 1]".to_owned());
    }
    Ok(raw.keywords)
}

/// Whether `(xls, class, method)` is this module's.
pub fn served(xls: bool, short: &str, method: &str) -> Option<Served> {
    match (xls, short, method) {
        (false, "Storefront", m) if STOREFRONT.contains(&m) => Some(Served::Store),
        (false, "StorefrontLivery" | "StorefrontLayerGroup" | "StorefrontTuning", "Create") => {
            Some(Served::Store)
        }
        (false, "ContentVersioning", m) if VERSIONING.contains(&m) => Some(Served::Store),
        (false, "OnlineProfile", m) if LIBRARY.contains(&m) => Some(Served::Store),
        _ => None,
    }
}

/// A shared item's kind (production's `fi_db::storefront::Kind`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A design (`game_livery`).
    Livery,
    /// A vinyl group (`game_layer_group`).
    Group,
    /// A tune (`game_tune`).
    Tune,
}

impl Kind {
    /// `storefront_file.kind`.
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Livery => "livery",
            Kind::Group => "group",
            Kind::Tune => "tune",
        }
    }

    fn column(self) -> &'static str {
        match self {
            Kind::Livery => "livery_id",
            Kind::Group => "group_id",
            Kind::Tune => "tune_id",
        }
    }

    fn of(s: &str) -> Kind {
        match s {
            "group" => Kind::Group,
            "tune" => Kind::Tune,
            _ => Kind::Livery,
        }
    }
}

/// A vinyl group `UpdateLiveryGroup` keeps, checked off the writer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Group {
    /// The cleaned name ([`MAX_NAME_CHARS`]).
    pub name: String,
    /// Its declared layer count.
    pub number_of_layers: i16,
    /// Its bytes.
    pub data: Vec<u8>,
}

/// An upload checked by `fi_peerdata` before the write job is queued ([`check`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Checked {
    /// `UpdateLivery` ([`liveries::check_design`]).
    Design(Result<Option<Design>, Refusal>),
    /// `CreateVersionedLivery`: the thumbnail's re-encode, when it passes.
    LiveryThumbnail(Option<Vec<u8>>),
    /// `Storefront*.Create`: whether the preview passes the thumbnail pipeline.
    Preview(bool),
    /// `UpdateLiveryGroup`.
    Group(Result<Option<Group>, Refusal>),
    /// `CreateVersionedLayerGroup`: whether the thumbnail passes the pipeline.
    GroupThumbnail(bool),
    /// `UpdateCarSetup`, `CreateVersionedTuneFromStructs`: the car and both structs.
    Tune(Result<(), Refusal>),
}

/// Whether a picture passes `fi_peerdata`'s thumbnail pipeline (so others may get its
/// re-encode).
fn picture_ok(bytes: &[u8]) -> bool {
    !bytes.is_empty()
        && bytes.len() <= MAX_PREVIEW
        && fi_peerdata::livery_thumbnail(bytes, fi_peerdata::Thumb::Big).is_ok()
}

/// Whether the method uploads something [`check`] checks.
pub fn checks(xls: bool, short: &str, method: &str) -> bool {
    !xls && matches!(
        (short, method),
        (
            "OnlineProfile",
            "UpdateLivery" | "UpdateLiveryGroup" | "UpdateCarSetup"
        ) | (
            "ContentVersioning",
            "CreateVersionedLivery"
                | "CreateVersionedLayerGroup"
                | "CreateVersionedTuneFromStructs"
        ) | (
            "StorefrontLivery" | "StorefrontLayerGroup" | "StorefrontTuning",
            "Create"
        )
    )
}

/// The `fi_peerdata` checks of an upload (bounded work: one container walk, one thumbnail
/// decode and encode, one tree walk), run before its write job is queued; `None` for a method
/// that uploads nothing ([`checks`]).
pub fn check(
    data: &super::data::GameData,
    xls: bool,
    short: &str,
    method: &str,
    params: &Json,
) -> Option<Checked> {
    if !checks(xls, short, method) {
        return None;
    }
    Some(match (short, method) {
        ("OnlineProfile", "UpdateLivery") => Checked::Design(liveries::check_design(data, params)),
        ("ContentVersioning", "CreateVersionedLivery") => {
            Checked::LiveryThumbnail(liveries::check_thumbnail(params))
        }
        ("OnlineProfile", "UpdateLiveryGroup") => {
            Checked::Group(fi_peerdata::content::layer_group_upload(params).map(|g| {
                g.map(|g| Group {
                    name: text(&Json::from(g.name), MAX_NAME_CHARS),
                    number_of_layers: g.number_of_layers,
                    data: g.data,
                })
            }))
        }
        ("ContentVersioning", "CreateVersionedLayerGroup") => {
            Checked::GroupThumbnail(picture_ok(&blob(&params["thumbnail"])))
        }
        ("OnlineProfile", "UpdateCarSetup") | ("ContentVersioning", _) => {
            Checked::Tune(fi_peerdata::content::tune(
                i64_of(&params["carId"]),
                &params["installedParts"],
                &params["tuning"],
            ))
        }
        _ => Checked::Preview(picture_ok(&blob(&params["previewData"]))),
    })
}

fn err(message: &'static str) -> XlsError {
    XlsError { code: 1, message }
}

fn i32_of(v: &Json) -> i32 {
    v.as_i64().and_then(|n| i32::try_from(n).ok()).unwrap_or(-1)
}

fn i64_of(v: &Json) -> i64 {
    v.as_i64().unwrap_or(-1)
}

/// A positive filter value, else `None` ("any").
fn filter(v: &Json) -> Option<i64> {
    v.as_i64().filter(|n| *n > 0)
}

/// A list's length: the asked one above 0, else `default`, at most `max`.
fn wanted(v: &Json, default: i64, max: i64) -> i64 {
    v.as_i64().filter(|n| *n > 0).unwrap_or(default).min(max)
}

fn invisible(c: char) -> bool {
    matches!(
        u32::from(c),
        0x061C
            | 0x115F
            | 0x1160
            | 0x180E
            | 0x200B..=0x200F
            | 0x202A..=0x202E
            | 0x2060..=0x206F
            | 0x3164
            | 0xFEFF
            | 0xFFA0
            | 0xFFF9..=0xFFFB
            | 0xE0000..=0xE007F
    )
}

/// Player text as others see it (the Beta's `clean_text`): whitespace as single spaces, no control
/// (NUL included) or invisible characters ([`invisible`]), at most `max` characters.
pub fn clean_text(text: &str, max: usize) -> String {
    let kept: String = text
        .chars()
        .map(|c| if c.is_whitespace() { ' ' } else { c })
        .filter(|c| !c.is_control() && !invisible(*c))
        .collect();
    kept.split(' ')
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(max)
        .collect()
}

/// Player text kept and shown to others: cleaned to at most `chars` characters and UTF-16 units.
pub fn text(v: &Json, chars: usize) -> String {
    truncate_utf16(&clean_text(v.as_str().unwrap_or(""), chars), chars).to_owned()
}

/// A blob of the call (hex in the decoded tree), or empty.
fn blob(v: &Json) -> Vec<u8> {
    v.as_str().and_then(fi_peerdata::unhex).unwrap_or_default()
}

/// A keyword id a file keeps: one of [`FILE_KEYWORDS`] of `bucket`, else 0.
pub fn keyword_id(v: &Json, bucket: i32) -> i16 {
    let id = v.as_i64().unwrap_or(0);
    let ok = usize::try_from(id - 1)
        .ok()
        .and_then(|i| FILE_KEYWORDS.get(i))
        .is_some_and(|k| k.1 == bucket);
    if ok {
        i16::try_from(id).unwrap_or(0)
    } else {
        0
    }
}

/// Whether `(xls, short, method)` is `Storefront.GetFileKeywords`: served only for a game whose
/// data holds a keywords table (`super::data::GameData::keywords`), 404 for any other.
pub fn is_keywords(xls: bool, short: &str, method: &str) -> bool {
    (xls, short, method) == (false, "Storefront", "GetFileKeywords")
}

/// `GetFileKeywords`' reply from a game's keywords table `table` ([`FILE_KEYWORDS`] for FH2):
/// `maxKeywordResults` of them when positive, else all.
pub fn file_keywords(table: &[(String, i32)], params: &Json) -> Json {
    let max = params["maxKeywordResults"]
        .as_u64()
        .filter(|n| *n > 0)
        .map_or(table.len(), |n| usize::try_from(n).unwrap_or(usize::MAX));
    keywords(table, max)
}

/// `GetFileKeywords`' list: the first `max` of `table`.
pub fn keywords(table: &[(String, i32)], max: usize) -> Json {
    let list: Vec<Json> = table
        .iter()
        .enumerate()
        .take(max)
        .map(|(i, (k, bucket))| json!({ "Keyword": k, "KeywordId": i + 1, "Bucket": bucket }))
        .collect();
    json!({ "keywords": list })
}

/// The cars a search's make and model name, from the game's catalog with the known car packs'
/// cars (`None`: any car).
pub fn cars_of(catalog: &Catalog, make: Option<i64>, model: Option<i64>) -> Option<Vec<i32>> {
    let to = |id: i64| i32::try_from(id).ok();
    match (make, model) {
        (None, None) => None,
        (None, Some(model)) => Some(to(model).into_iter().collect()),
        (Some(make), model) => Some(
            catalog
                .all_cars()
                .filter(|c| c.make_id == make && model.is_none_or(|m| m == c.id))
                .filter_map(|c| to(c.id))
                .collect(),
        ),
    }
}

/// The cars of a class, from the game's catalog (known car packs' cars included).
pub fn class_cars(catalog: &Catalog, class: i64) -> Vec<i32> {
    catalog
        .all_cars()
        .filter(|c| c.class_id == class)
        .filter_map(|c| i32::try_from(c.id).ok())
        .collect()
}

/// A file's popularity score: `3 × uses + 2 × downloads + likes` (production's
/// `popularity_score`, FH2-S17).
pub fn popularity_score(likes: i32, uses: i32, downloads: i32) -> i64 {
    let n = |v: i32| i64::from(v.max(0));
    3 * n(uses) + 2 * n(downloads) + n(likes)
}

/// The score each star of `PopularityRating` needs (production's `POPULARITY_STEPS`).
pub const POPULARITY_STEPS: [i64; 5] = [1, 6, 18, 48, 120];

/// `PopularityRating`, 0 to 5 stars (production's `popularity_rating`).
pub fn popularity_rating(likes: i32, uses: i32, downloads: i32) -> i64 {
    let score = popularity_score(likes, uses, downloads);
    POPULARITY_STEPS.iter().filter(|t| score >= **t).count() as i64
}

/// A shared file as the reader sees it (production's `fi_db::storefront::File`, keyed by the
/// owner's XUID).
#[derive(Clone, Debug, PartialEq)]
pub struct File {
    /// `contentFileId`.
    pub id: i32,
    /// What it shares.
    pub kind: Kind,
    /// The owner's XUID.
    pub xuid: u64,
    /// The owner's name (the gamertag search's prefix).
    pub owner_name: String,
    /// `fileHeader.Type`.
    pub file_type: i32,
    /// The shared versioned item.
    pub item_id: i64,
    /// The car (-1 for a vinyl group).
    pub car_id: i32,
    /// Title.
    pub title: String,
    /// Description.
    pub description: String,
    /// `KeywordOne`.
    pub keyword_one: i16,
    /// `KeywordTwo`.
    pub keyword_two: i16,
    /// Layers of the shared design or group.
    pub layers: i16,
    /// A tune's search fields (`{}` otherwise).
    pub meta: Json,
    /// Downloads.
    pub downloads: i32,
    /// Likes.
    pub likes: i32,
    /// Uses.
    pub uses: i32,
    /// Taken off by reports (shown to its owner as under review).
    pub removed: bool,
    /// When shared.
    pub created_at: UnixMs,
    /// Another player's file, not the reader's.
    pub peer: bool,
}

/// The creators of a list of files: their UserData and whether the reader follows them
/// (production's `Creators`, keyed by XUID).
pub struct Creators {
    /// UserData by XUID.
    pub users: HashMap<u64, Json>,
    /// The creators followed.
    pub followed: Vec<u64>,
}

impl Creators {
    fn user(&self, f: &File) -> Json {
        self.users
            .get(&f.xuid)
            .cloned()
            .unwrap_or_else(|| json!({}))
    }

    fn follows(&self, f: &File) -> bool {
        self.followed.contains(&f.xuid)
    }
}

/// `PopularityRating`: 0 to 5 stars from likes, uses and downloads ([`popularity_rating`]).
fn rating(f: &File) -> i64 {
    popularity_rating(f.likes, f.uses, f.downloads)
}

/// `Ordinal`: the livery's car id (`Data_Car.Id`, i16). INTENTIONAL DIVERGENCE from production,
/// which serves 0 (T-S2.md §8.12): the game names and renders a Storefront livery's car from this
/// field, so 0 shows "DLC Car" and downloads as car 0. `VersionedLiveryData.carId` is unchanged.
/// A row is only ever stored or listed with a valid car ([`super::liveries::livery_car_ok`]).
fn ordinal(f: &File) -> i16 {
    // A vinyl group has no car (-1): 0, as production.
    i16::try_from(f.car_id).ok().filter(|c| *c > 0).unwrap_or(0)
}

/// ForzaStorefrontFileLightweightData (search results, curated content).
pub fn lightweight(f: &File, c: &Creators) -> Json {
    json!({
        "Id": f.id,
        "PopularityRating": rating(f),
        "Creator": c.user(f),
        "IsCreatorFollowed": c.follows(f),
        "SubmissionTime": game_time(f.created_at),
        "Ordinal": ordinal(f),
        "MethodObtained": 0,
    })
}

/// ForzaStorefrontFile (details, preview and the content to download).
pub fn heavyweight(f: &File, c: &Creators, preview: Option<&[u8]>) -> Json {
    json!({
        "Id": f.id,
        "Type": f.file_type,
        "Title": f.title,
        "Description": f.description,
        "SubmissionTime": game_time(f.created_at),
        "Owner": c.user(f),
        "PayloadSize": 0,
        "PreviewPayload": preview.map(fi_xtsw::hex).unwrap_or_default(),
        "Ordinal": ordinal(f),
        "IsUnderReview": f.removed,
        "VersionedContentId": f.item_id,
        "PopularityRating": rating(f),
        "IsCreatorFollowed": c.follows(f),
    })
}

/// ForzaStorefrontFileInfoForOwner (GetMyFileList).
pub fn for_owner(f: &File) -> Json {
    let n = |v: i32| u32::try_from(v).unwrap_or(0);
    json!({
        "Id": f.id,
        "Title": f.title,
        "Description": f.description,
        "SubmissionTime": game_time(f.created_at),
        "IsUnderReview": f.removed,
        "VersionedContentId": f.item_id,
        "PopularityRating": rating(f),
        "DownloadCount": n(f.downloads),
        "LikeCount": n(f.likes),
        "UseCount": n(f.uses),
    })
}

/// A search (`Search*Files`, `GetCuratedContent`, `GetMyFileList`); `None` and 0 mean "any"
/// (production's `fi_db::storefront::Query`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Query<'a> {
    /// The kind.
    pub kind: Option<Kind>,
    /// `fileType`.
    pub file_type: Option<i32>,
    /// Only the viewer's own files (`GetMyFileList`; removed ones included).
    pub own: bool,
    /// Only these cars (the model, and every car of the make).
    pub cars: Option<Vec<i32>>,
    /// A class: a file of a car of `class_cars`, or a tune whose `meta.ClassId` is it.
    pub class_id: Option<i64>,
    /// The cars of `class_id` (from the game's catalog).
    pub class_cars: Vec<i32>,
    /// `KeywordOneId`.
    pub keyword_one: Option<i16>,
    /// `KeywordTwoId`.
    pub keyword_two: Option<i16>,
    /// A tune's track (`meta.TrackId`; a file without one matches every track).
    pub track_id: Option<i64>,
    /// At most this many layers.
    pub max_layers: Option<i16>,
    /// In the title or description (case-insensitive).
    pub text: &'a str,
    /// The owner's name starts with it (case-insensitive).
    pub gamertag: &'a str,
    /// Most used first (`GetCuratedContent`), the viewer's own last; newest first otherwise.
    pub popular: bool,
    /// At most this many.
    pub limit: i64,
}

impl Query<'_> {
    /// Whether `f` matches (production's `files_in` conditions).
    pub fn matches(&self, f: &File) -> bool {
        let bounded = |s: &str| {
            s.trim()
                .chars()
                .take(MAX_SEARCH_CHARS)
                .collect::<String>()
                .to_lowercase()
        };
        let text = bounded(self.text);
        let tag = bounded(self.gamertag);
        let meta_class = f.meta["ClassId"].as_i64();
        let meta_track = f.meta["TrackId"].as_i64().unwrap_or(0);
        self.kind.is_none_or(|k| f.kind == k)
            && self.file_type.is_none_or(|t| f.file_type == t)
            && (!self.own || !f.peer)
            && (self.own || !f.removed)
            && self.cars.as_ref().is_none_or(|c| c.contains(&f.car_id))
            && self
                .class_id
                .is_none_or(|c| self.class_cars.contains(&f.car_id) || meta_class == Some(c))
            && self.keyword_one.is_none_or(|k| f.keyword_one == k)
            && self.keyword_two.is_none_or(|k| f.keyword_two == k)
            && self
                .track_id
                .is_none_or(|t| meta_track == 0 || meta_track == t)
            && self.max_layers.is_none_or(|n| f.layers <= n)
            && (text.is_empty()
                || f.title.to_lowercase().contains(&text)
                || f.description.to_lowercase().contains(&text))
            && (tag.is_empty() || f.owner_name.to_lowercase().starts_with(&tag))
    }
}

/// The files of `all` that match `q`, at most `q.limit`: newest first (then the higher id), or
/// with `popular` the most used first, the viewer's own last (production's order).
pub fn select(all: Vec<File>, q: &Query<'_>) -> Vec<File> {
    let mut files: Vec<File> = all.into_iter().filter(|f| q.matches(f)).collect();
    if q.popular {
        files.sort_by(|a, b| {
            let score = |f: &File| popularity_score(f.likes, f.uses, f.downloads);
            (!a.peer)
                .cmp(&!b.peer)
                .then(score(b).cmp(&score(a)))
                .then(b.created_at.cmp(&a.created_at))
                .then(a.id.cmp(&b.id))
        });
    } else {
        files.sort_by(|a, b| b.created_at.cmp(&a.created_at).then(b.id.cmp(&a.id)));
    }
    files.truncate(usize::try_from(q.limit.clamp(0, 500)).unwrap_or(0));
    files
}

const FILE_COLUMNS: &str = "f.id, f.kind, f.file_type, coalesce(f.livery_id, f.group_id, f.tune_id), \
     f.car_id, f.title, f.description, f.keyword_one, f.keyword_two, f.layers, f.meta, \
     f.downloads, f.likes, f.uses, f.removed_at IS NOT NULL, f.created_at, f.xuid, p.gamertag";

/// The shared files whose item is still there (a livery with its design, a group or tune not
/// taken off): the caller's only (`own`), else every player's but the banned ones' (`hidden`;
/// the caller's own always).
fn shared_files(store: &Db, ctx: &Ctx, own: bool, hidden: &[i64]) -> Result<Vec<File>, ApiError> {
    let me = ctx.caller.xuid;
    let sql = format!(
        "SELECT {FILE_COLUMNS} FROM storefront_file f
           LEFT JOIN game_livery l ON l.id = f.livery_id
           LEFT JOIN game_layer_group g ON g.id = f.group_id
           LEFT JOIN game_tune t ON t.id = f.tune_id
           LEFT JOIN game_player p ON p.xuid = f.xuid
          WHERE (?1 IS NULL OR f.xuid = ?1)
            AND (f.xuid = ?2 OR f.xuid NOT IN (SELECT value FROM json_each(?3)))
            AND ((f.kind = 'livery' AND l.xuid = f.xuid AND l.blob_sha256 IS NOT NULL)
              OR (f.kind = 'group' AND g.xuid = f.xuid AND g.hidden_at IS NULL)
              OR (f.kind = 'tune' AND t.xuid = f.xuid AND t.hidden_at IS NULL))"
    );
    let mut stmt = store.conn().prepare(&sql)?;
    let rows = stmt.query_map(
        params![
            own.then_some(sql_xuid(me)),
            sql_xuid(me),
            liveries::hidden_list(hidden)
        ],
        |r| {
            let xuid = u64::try_from(r.get::<_, i64>(16)?).unwrap_or(0);
            let owner_name = if xuid == me {
                ctx.caller.gamertag.clone()
            } else {
                r.get::<_, Option<String>>(17)?
                    .unwrap_or_else(|| drivatars::fallback_gamertag(xuid))
            };
            let meta: String = r.get(10)?;
            Ok(File {
                id: r.get(0)?,
                kind: Kind::of(&r.get::<_, String>(1)?),
                xuid,
                owner_name,
                file_type: r.get(2)?,
                item_id: r.get(3)?,
                car_id: r.get(4)?,
                title: r.get(5)?,
                description: r.get(6)?,
                keyword_one: r.get(7)?,
                keyword_two: r.get(8)?,
                layers: r.get(9)?,
                meta: serde_json::from_str(&meta).unwrap_or_else(|_| json!({})),
                downloads: r.get(11)?,
                likes: r.get(12)?,
                uses: r.get(13)?,
                removed: r.get(14)?,
                created_at: UnixMs::from_millis(r.get(15)?),
                peer: xuid != me,
            })
        },
    )?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// The creators of `files`: each one's UserData (the caller's own card, the others' as they
/// reported it), no Car Club; and which of them the caller follows.
fn creators(store: &Db, ctx: &Ctx, files: &[File]) -> Result<Creators, ApiError> {
    let mut ids: Vec<u64> = files.iter().map(|f| f.xuid).collect();
    ids.sort_unstable();
    ids.dedup();
    let mut users = HashMap::new();
    for id in &ids {
        let player = if *id == ctx.caller.xuid {
            super::local::player(store, ctx)?
        } else {
            super::local::player_of(store, *id)?
        };
        users.insert(*id, forza::user_data_in(&player, &Badge::default()));
    }
    let mut followed = Vec::new();
    let mut stmt = store
        .conn()
        .prepare("SELECT 1 FROM storefront_follow WHERE xuid = ?1 AND creator_xuid = ?2")?;
    for id in ids {
        let Ok(x) = i64::try_from(id) else { continue };
        if stmt
            .query_row(params![sql_xuid(ctx.caller.xuid), x], |_| Ok(()))
            .optional()?
            .is_some()
        {
            followed.push(id);
        }
    }
    Ok(Creators { users, followed })
}

/// The file ids of a call (`fileIds`), at most `max`.
fn file_ids(params: &Json, max: usize) -> Vec<i32> {
    params["fileIds"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_i64().and_then(|n| i32::try_from(n).ok()))
                .take(max)
                .collect()
        })
        .unwrap_or_default()
}

/// A file's preview as stored ([`raw_preview`]), re-encoded off the store's threads by
/// [`preview_of`].
enum Raw {
    /// No preview the reader may see.
    None,
    /// The reader's own file: its preview as it sent it.
    Own(Vec<u8>),
    /// Another player's file: a preview that passed the pipeline at share time.
    Peer(Vec<u8>),
    /// Another player's livery: its share preview and kept thumbnail.
    Livery(Option<Vec<u8>>, Option<Vec<u8>>),
}

/// The stored preview of file `f` (read inside the job; nothing decoded).
fn raw_preview(store: &Db, f: &File) -> Result<Raw, ApiError> {
    if f.peer && f.kind == Kind::Livery {
        let (share, kept) = liveries::thumbnail_sources(store, f.item_id)?;
        return Ok(Raw::Livery(share, kept));
    }
    let p: Option<(Vec<u8>, Option<i64>)> = store
        .conn()
        .query_row(
            "SELECT preview, preview_version FROM storefront_file
              WHERE id = ?1 AND preview IS NOT NULL",
            params![f.id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    Ok(match p {
        Some((p, _)) if !f.peer => Raw::Own(p),
        Some((p, Some(_))) => Raw::Peer(p),
        _ => Raw::None,
    })
}

/// The preview its reader is shown (outside any job): the owner its own as sent; another player
/// the server's re-encode (a livery's through [`liveries::thumbnail_of`]), never the sender's
/// bytes.
fn preview_of(raw: Raw) -> Option<Vec<u8>> {
    match raw {
        Raw::None => None,
        Raw::Own(p) => Some(p),
        Raw::Peer(p) => fi_peerdata::livery_thumbnail(&p, fi_peerdata::Thumb::Big).ok(),
        Raw::Livery(share, kept) => {
            let big = liveries::thumbnail_of(share, kept);
            (!big.is_empty()).then_some(big)
        }
    }
}

/// `GetFileHeavyWeightData`: the files, their stored previews and creators read in a read job;
/// the previews re-encoded off the store's threads (DESIGN.md §7.4).
pub async fn heavy(
    game: &super::GamePlane,
    ctx: &Ctx,
    params: &Json,
    hidden: &[i64],
) -> Result<Reply, ApiError> {
    let ids = file_ids(params, MAX_HEAVY);
    let (job_ctx, hidden) = (ctx.clone(), hidden.to_vec());
    let (files, raws, c) = game
        .read(&ctx.caller.game, move |store| {
            let all = shared_files(store, &job_ctx, false, &hidden)?;
            // As asked, unknown ones left out; a removed file only to its owner.
            let files: Vec<File> = ids
                .iter()
                .filter_map(|id| {
                    all.iter()
                        .find(|f| f.id == *id && (!f.peer || !f.removed))
                        .cloned()
                })
                .collect();
            let mut raws = Vec::new();
            for f in files.iter().take(MAX_PREVIEWS) {
                raws.push((f.id, raw_preview(store, f)?));
            }
            let c = creators(store, &job_ctx, &files)?;
            Ok((files, raws, c))
        })
        .await?;
    let previews: HashMap<i32, Vec<u8>> = tokio::task::spawn_blocking(move || {
        raws.into_iter()
            .filter_map(|(id, r)| preview_of(r).map(|p| (id, p)))
            .collect()
    })
    .await
    .map_err(|_| ApiError::unavailable())?;
    let list: Vec<Json> = files
        .iter()
        .map(|f| heavyweight(f, &c, previews.get(&f.id).map(Vec::as_slice)))
        .collect();
    Ok(Ok(json!({ "fileData": list })))
}

/// A versioned vinyl group as [`retrieve_group`] reads it.
type GroupRow = (i64, String, i64, Vec<u8>, i64, Option<Vec<u8>>, Option<i64>);

/// `RetrieveVersionedLayerGroupById`: the row read in a read job ([`readable`]); a group kept
/// under older rules checked again and the thumbnail re-encoded off the store's threads; the
/// download counted in a write job after that.
pub async fn retrieve_group(
    game: &super::GamePlane,
    ctx: &Ctx,
    params: &Json,
    hidden: &[i64],
) -> Result<Reply, ApiError> {
    const MISSING: &str = "no such vinyl group";
    let id = i64_of(&params["versionedLayerGroupId"]);
    let me = sql_xuid(ctx.caller.xuid);
    let list = liveries::hidden_list(hidden);
    let row: Option<GroupRow> = game
        .read(&ctx.caller.game, move |store| {
            Ok(store
                .conn()
                .query_row(
                    &format!(
                        "SELECT v.xuid, v.name, v.number_of_layers, v.data, v.validator_version,
                                v.thumbnail, v.thumbnail_version
                           FROM game_layer_group v WHERE v.id = ?1 AND {}",
                        readable("group_id")
                    ),
                    params![id, me, list],
                    |r| {
                        Ok((
                            r.get(0)?,
                            r.get(1)?,
                            r.get(2)?,
                            r.get(3)?,
                            r.get(4)?,
                            r.get(5)?,
                            r.get(6)?,
                        ))
                    },
                )
                .optional()?)
        })
        .await?;
    let Some((owner, name, layers, data, version, thumb, thumb_ok)) = row else {
        return Ok(Err(err(MISSING)));
    };
    let own = owner == me;
    let seen = tokio::task::spawn_blocking(move || {
        if !own
            && version < i64::from(fi_peerdata::RULES_VERSION)
            && fi_peerdata::content::layer_group(&data, layers).is_err()
        {
            tracing::info!(group = id, "a vinyl group kept under older rules refused");
            return None;
        }
        let thumbnail = match (thumb, thumb_ok) {
            (Some(t), _) if own => t,
            (Some(t), Some(_)) => {
                fi_peerdata::livery_thumbnail(&t, fi_peerdata::Thumb::Big).unwrap_or_default()
            }
            _ => Vec::new(),
        };
        Some((data, thumbnail))
    })
    .await
    .map_err(|_| ApiError::unavailable())?;
    let Some((data, thumbnail)) = seen else {
        return Ok(Err(err(MISSING)));
    };
    count_download(game, ctx, Kind::Group, id, hidden).await?;
    Ok(Ok(json!({ "versionedLayerGroupData": {
        "name": name,
        "numberOfLayers": layers,
        "creatorXuid": u64::try_from(owner).unwrap_or(0),
        "data": fi_xtsw::hex(&data),
        "thumbnailData": fi_xtsw::hex(&thumbnail),
    } })))
}

/// A versioned tune as [`retrieve_tune`] reads it, with its creator's recorded name.
type TuneRow = (i64, i64, i64, String, String, i64, Option<String>);

/// `RetrieveVersionedTuneById`: the row read in a read job ([`readable`]); its trees parsed and,
/// kept under older rules, checked again off the store's threads; the download counted in a
/// write job after that.
pub async fn retrieve_tune(
    game: &super::GamePlane,
    ctx: &Ctx,
    params: &Json,
    hidden: &[i64],
) -> Result<Reply, ApiError> {
    const MISSING: &str = "no such tune";
    let id = i64_of(&params["versionedTuneId"]);
    let me = sql_xuid(ctx.caller.xuid);
    let list = liveries::hidden_list(hidden);
    let row: Option<TuneRow> = game
        .read(&ctx.caller.game, move |store| {
            let row: Option<(i64, i64, i64, String, String, i64)> = store
                .conn()
                .query_row(
                    &format!(
                        "SELECT v.xuid, v.car_id, v.binary_version, v.installed_parts, v.tuning,
                                v.validator_version
                           FROM game_tune v WHERE v.id = ?1 AND {}",
                        readable("tune_id")
                    ),
                    params![id, me, list],
                    |r| {
                        Ok((
                            r.get(0)?,
                            r.get(1)?,
                            r.get(2)?,
                            r.get(3)?,
                            r.get(4)?,
                            r.get(5)?,
                        ))
                    },
                )
                .optional()?;
            let Some((owner, car, binary, parts, tuning, version)) = row else {
                return Ok(None);
            };
            let name = store.player_name(u64::try_from(owner).unwrap_or(0))?;
            Ok(Some((owner, car, binary, parts, tuning, version, name)))
        })
        .await?;
    let Some((owner, car, binary, parts, tuning, version, name)) = row else {
        return Ok(Err(err(MISSING)));
    };
    let seen = tokio::task::spawn_blocking(move || {
        let parts: Json = serde_json::from_str(&parts).unwrap_or_else(|_| json!({}));
        let tuning: Json = serde_json::from_str(&tuning).unwrap_or_else(|_| json!({}));
        if owner != me
            && version < i64::from(fi_peerdata::RULES_VERSION)
            && fi_peerdata::content::tune(car, &parts, &tuning).is_err()
        {
            tracing::info!(tune = id, "a tune kept under older rules refused");
            return None;
        }
        Some((parts, tuning))
    })
    .await
    .map_err(|_| ApiError::unavailable())?;
    let Some((parts, tuning)) = seen else {
        return Ok(Err(err(MISSING)));
    };
    count_download(game, ctx, Kind::Tune, id, hidden).await?;
    let xuid = u64::try_from(owner).unwrap_or(0);
    let creator = match name {
        Some(n) => forza::game_tag(&n),
        None => drivatars::fallback_gamertag(xuid),
    };
    Ok(Ok(json!({ "versionedTuneData": {
        "CarId": car,
        "BinaryVersion": binary,
        "CreatorName": creator,
        "CreatorXuid": xuid,
        "InstalledParts": parts,
        "Tuning": tuning,
    } })))
}

/// A full retrieve's download of `kind`'s item `id` ([`referenced`]), in a write job of its own.
async fn count_download(
    game: &super::GamePlane,
    ctx: &Ctx,
    kind: Kind,
    id: i64,
    hidden: &[i64],
) -> Result<(), ApiError> {
    let (job_ctx, hidden) = (ctx.clone(), hidden.to_vec());
    game.write_for(&ctx.caller.game, ctx.caller.xuid, move |db| {
        let ctx = job_ctx;
        referenced(db, &ctx, kind, id, &hidden)?;
        Ok(())
    })
    .await
}

/// A player's mark on a file (production's `Mark`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    /// A download.
    Download,
    /// `IncrementLikes`.
    Like,
    /// `IncrementUsage`.
    Use,
    /// `IncrementViews`, `BatchIncrementViews`.
    View,
    /// `ReportContent`: a strike.
    Report,
}

impl Mark {
    fn kind(self) -> &'static str {
        match self {
            Mark::Download => "download",
            Mark::Like => "like",
            Mark::Use => "use",
            Mark::View => "view",
            Mark::Report => "report",
        }
    }

    fn counter(self) -> &'static str {
        match self {
            Mark::Download => "downloads = downloads + 1",
            Mark::Like => "likes = likes + 1",
            Mark::Use => "uses = uses + 1",
            Mark::View => "views = views + 1",
            Mark::Report => "strikes = strikes + 1",
        }
    }
}

/// Counts the caller's `mark` on file `id`, once per player: never on its own file, one taken
/// off or a banned player's (`hidden`). Whether it counted.
fn mark(store: &Db, ctx: &Ctx, id: i32, mark: Mark, hidden: &[i64]) -> Result<bool, ApiError> {
    let me = sql_xuid(ctx.caller.xuid);
    let visible = store
        .conn()
        .query_row(
            "SELECT 1 FROM storefront_file WHERE id = ?1 AND xuid <> ?2 AND removed_at IS NULL
                AND xuid NOT IN (SELECT value FROM json_each(?3))",
            params![id, me, liveries::hidden_list(hidden)],
            |_| Ok(()),
        )
        .optional()?
        .is_some();
    if !visible {
        return Ok(false);
    }
    let new = store.conn().execute(
        "INSERT INTO storefront_mark (xuid, file_id, kind, created_at) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT DO NOTHING",
        params![me, id, mark.kind(), ctx.now_ms],
    )?;
    if new == 0 {
        return Ok(false);
    }
    // `counter()` is a constant.
    let strikes: i64 = store.conn().query_row(
        &format!(
            "UPDATE storefront_file SET {} WHERE id = ?1 RETURNING strikes",
            mark.counter()
        ),
        params![id],
        |r| r.get(0),
    )?;
    if mark == Mark::Report
        && strikes >= STRIKES_TO_REMOVE
        && store.conn().execute(
            "UPDATE storefront_file SET removed_at = ?2 WHERE id = ?1 AND removed_at IS NULL",
            params![id, ctx.now_ms],
        )? == 1
    {
        tracing::info!(file = id, "a storefront file taken off by reports");
    }
    Ok(true)
}

/// A download of the file sharing `kind`'s item `item_id`, when there is one and its owner is not
/// banned (`hidden`; production's `referenced_in`). Whether it counted.
pub fn referenced(
    store: &Db,
    ctx: &Ctx,
    kind: Kind,
    item_id: i64,
    hidden: &[i64],
) -> Result<bool, ApiError> {
    let file: Option<i32> = store
        .conn()
        .query_row(
            &format!(
                "SELECT id FROM storefront_file WHERE {} = ?1 AND removed_at IS NULL",
                kind.column()
            ),
            params![item_id],
            |r| r.get(0),
        )
        .optional()?;
    match file {
        Some(id) => mark(store, ctx, id, Mark::Download, hidden),
        None => Ok(false),
    }
}

/// The caller's own item of `kind` that may be shared: its layers and car (-1 for a group).
fn own_item(
    store: &Db,
    ctx: &Ctx,
    kind: Kind,
    item_id: i64,
) -> Result<Option<(i64, i64)>, ApiError> {
    let me = sql_xuid(ctx.caller.xuid);
    Ok(match kind {
        Kind::Livery => {
            let row: Option<(i64, i64, Vec<u8>)> = store
                .conn()
                .query_row(
                    "SELECT l.number_of_layers, l.car_id, b.data FROM game_livery l
                       JOIN livery_blob b ON b.sha256 = l.blob_sha256
                      WHERE l.id = ?1 AND l.xuid = ?2 AND l.hidden_at IS NULL",
                    params![item_id, me],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .optional()?;
            let Some((layers, car, data)) = row else {
                return Ok(None);
            };
            // The Storefront names the car from `Ordinal`: a car the game cannot name is never
            // shared; only a container fi-peerdata passes now is ever listed (T-S2.md §8.6-8.7).
            if !liveries::livery_car_ok(ctx.data.catalog()?, car) {
                tracing::info!("a storefront share of a livery with an unusable car");
                return Ok(None);
            }
            if let Err(r) = fi_peerdata::livery_design(&data) {
                tracing::info!(reason = r.reason, "a storefront share of a refused design");
                return Ok(None);
            }
            Some((layers, car))
        }
        Kind::Group => store
            .conn()
            .query_row(
                "SELECT number_of_layers, -1 FROM game_layer_group
                  WHERE id = ?1 AND xuid = ?2 AND hidden_at IS NULL",
                params![item_id, me],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?,
        Kind::Tune => store
            .conn()
            .query_row(
                "SELECT 0, car_id FROM game_tune WHERE id = ?1 AND xuid = ?2 AND hidden_at IS NULL",
                params![item_id, me],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?,
    })
}

/// Whether the caller has a file taken off by reports sharing the same content as `kind`'s item
/// `item_id` (production's `taken_off_content_in`).
fn taken_off_content(store: &Db, ctx: &Ctx, kind: Kind, item_id: i64) -> Result<bool, ApiError> {
    let sql = match kind {
        Kind::Livery => {
            "SELECT 1 FROM game_livery me JOIN game_livery o ON o.xuid = ?2
                AND o.blob_sha256 = me.blob_sha256
               JOIN storefront_file f ON f.livery_id = o.id AND f.removed_at IS NOT NULL
              WHERE me.id = ?1 LIMIT 1"
        }
        Kind::Group => {
            "SELECT 1 FROM game_layer_group me JOIN game_layer_group o ON o.xuid = ?2
                AND o.data = me.data
               JOIN storefront_file f ON f.group_id = o.id AND f.removed_at IS NOT NULL
              WHERE me.id = ?1 LIMIT 1"
        }
        Kind::Tune => {
            "SELECT 1 FROM game_tune me JOIN game_tune o ON o.xuid = ?2 AND o.car_id = me.car_id
                AND o.installed_parts = me.installed_parts AND o.tuning = me.tuning
               JOIN storefront_file f ON f.tune_id = o.id AND f.removed_at IS NOT NULL
              WHERE me.id = ?1 LIMIT 1"
        }
    };
    Ok(store
        .conn()
        .query_row(sql, params![item_id, sql_xuid(ctx.caller.xuid)], |_| Ok(()))
        .optional()?
        .is_some())
}

/// `Storefront*.Create`: shares the caller's own item (see the module doc).
fn share(
    store: &mut Db,
    ctx: &Ctx,
    kind: Kind,
    params: &Json,
    item_id: i64,
    meta: &Json,
    checked: Option<Checked>,
) -> Result<Reply, ApiError> {
    let missing = match kind {
        Kind::Livery => "no such livery",
        Kind::Group => "no such vinyl group",
        Kind::Tune => "no such tune",
    };
    let Some((layers, car_id)) = own_item(store, ctx, kind, item_id)? else {
        return Ok(Err(err(missing)));
    };
    const TAKEN_OFF: &str = "this file was taken off the storefront after reports";
    if taken_off_content(store, ctx, kind, item_id)? {
        return Ok(Err(err(TAKEN_OFF)));
    }
    let header = &params["fileHeader"];
    let title = text(&header["Title"], TITLE_CHARS);
    let description = text(&header["Description"], DESCRIPTION_CHARS);
    let preview = blob(&params["previewData"]);
    let preview = (!preview.is_empty() && preview.len() <= MAX_PREVIEW).then_some(preview);
    // Checked before the job was queued (`super::rpc::answer`): the writer never decodes.
    let Some(Checked::Preview(passed)) = checked else {
        tracing::error!("a storefront share reached the writer unchecked");
        return Err(ApiError::unavailable());
    };
    let preview_version = passed.then_some(fi_peerdata::RULES_VERSION);
    let (k1, k2) = (
        keyword_id(&header["KeywordOne"], 0),
        keyword_id(&header["KeywordTwo"], 1),
    );
    let meta_text = meta.to_string();
    let column = kind.column();
    let existing: Option<(i32, Option<i64>)> = store
        .conn()
        .query_row(
            &format!("SELECT id, removed_at FROM storefront_file WHERE {column} = ?1"),
            params![item_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    if let Some((id, removed)) = existing {
        if removed.is_some() {
            return Ok(Err(err(TAKEN_OFF)));
        }
        store.conn().execute(
            "UPDATE storefront_file SET title = ?2, description = ?3, keyword_one = ?4,
                 keyword_two = ?5, meta = ?6, preview = coalesce(?7, preview),
                 preview_version = CASE WHEN ?7 IS NULL THEN preview_version ELSE ?8 END
              WHERE id = ?1",
            params![
                id,
                title,
                description,
                k1,
                k2,
                meta_text,
                preview,
                preview_version
            ],
        )?;
        return Ok(Ok(json!({ "contentFileId": id })));
    }
    if full(store)? {
        return Ok(Err(err("the server's storage is full")));
    }
    let shared: i64 = store.conn().query_row(
        "SELECT count(*) FROM storefront_file WHERE xuid = ?1",
        params![sql_xuid(ctx.caller.xuid)],
        |r| r.get(0),
    )?;
    if shared >= MAX_SHARED {
        return Ok(Err(err("too many shared files")));
    }
    let token = ctx.fact_id();
    store.conn().execute(
        &format!(
            "INSERT INTO storefront_file (xuid, kind, {column}, file_type, car_id, title,
                 description, keyword_one, keyword_two, layers, meta, preview, preview_version,
                 created_at, preview_token)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)"
        ),
        params![
            sql_xuid(ctx.caller.xuid),
            kind.as_str(),
            item_id,
            i32_of(&header["Type"]),
            car_id,
            title,
            description,
            k1,
            k2,
            layers.max(0),
            meta_text,
            preview,
            preview_version,
            ctx.now_ms,
            token.as_bytes().as_slice()
        ],
    )?;
    let id = store.conn().last_insert_rowid();
    let Some(id) = i32::try_from(id).ok() else {
        // Never reached in practice (rowids follow the largest live id).
        return Ok(Err(err("too many shared files")));
    };
    tracing::info!(file = id, kind = kind.as_str(), "a storefront file shared");
    Ok(Ok(json!({ "contentFileId": id })))
}

/// Follows (or stops following) `xuid`: a player the server has served, never oneself.
fn follow(store: &mut Db, ctx: &Ctx, xuid: i64, on: bool) -> Result<(), ApiError> {
    let Ok(x) = u64::try_from(xuid) else {
        return Ok(());
    };
    if x == ctx.caller.xuid {
        return Ok(());
    }
    let me = sql_xuid(ctx.caller.xuid);
    if on {
        if store.player_name(x)?.is_none() {
            return Ok(());
        }
        store.conn().execute(
            "INSERT INTO storefront_follow (xuid, creator_xuid, created_at) VALUES (?1, ?2, ?3)
             ON CONFLICT DO NOTHING",
            params![me, xuid, ctx.now_ms],
        )?;
    } else {
        store.conn().execute(
            "DELETE FROM storefront_follow WHERE xuid = ?1 AND creator_xuid = ?2",
            params![me, xuid],
        )?;
    }
    Ok(())
}

/// A search of `kind` (`Search*Files`).
fn search(
    store: &Db,
    ctx: &Ctx,
    kind: Kind,
    params: &Json,
    hidden: &[i64],
) -> Result<Reply, ApiError> {
    let s = &params["searchParameters"];
    let catalog = ctx.data.catalog()?;
    let class_id = filter(&s["ClassId"]);
    let q = Query {
        kind: Some(kind),
        cars: cars_of(catalog, filter(&s["MakeId"]), filter(&s["ModelId"])),
        class_id,
        class_cars: class_id.map_or_else(Vec::new, |c| class_cars(catalog, c)),
        keyword_one: filter(&s["KeywordOneId"]).and_then(|k| i16::try_from(k).ok()),
        keyword_two: filter(&s["KeywordTwoId"]).and_then(|k| i16::try_from(k).ok()),
        track_id: filter(&s["TrackId"]),
        max_layers: filter(&s["NumberOfLayers"]).and_then(|k| i16::try_from(k).ok()),
        text: s["ManualSearchKeywords"].as_str().unwrap_or(""),
        gamertag: s["GamerTag"].as_str().unwrap_or(""),
        limit: wanted(&params["maxFiles"], DEFAULT_SEARCH, MAX_RESULTS),
        ..Query::default()
    };
    let files = select(shared_files(store, ctx, false, hidden)?, &q);
    let c = creators(store, ctx, &files)?;
    let results: Vec<Json> = files.iter().map(|f| lightweight(f, &c)).collect();
    Ok(Ok(json!({ "searchResults": results })))
}

/// A replayed create's id (the same fact id), from `table`.
fn replayed(store: &Db, ctx: &Ctx, table: &'static str) -> Result<Option<i64>, ApiError> {
    Ok(store
        .conn()
        .query_row(
            &format!("SELECT id FROM {table} WHERE fact_id = ?1"),
            params![ctx.fact_id().as_bytes().as_slice()],
            |r| r.get(0),
        )
        .optional()?)
}

/// Drops the caller's oldest versions of `table` past [`MAX_VERSIONS`] that no file shares
/// (production's `prune_in`).
fn prune(store: &Db, ctx: &Ctx, table: &'static str, column: &'static str) -> Result<(), ApiError> {
    store.conn().execute(
        &format!(
            "DELETE FROM {table} WHERE id IN (
                 SELECT v.id FROM {table} v WHERE v.xuid = ?1
                    AND NOT EXISTS (SELECT 1 FROM storefront_file f WHERE f.{column} = v.id)
                  ORDER BY v.created_at DESC, v.id DESC LIMIT -1 OFFSET ?2)"
        ),
        params![sql_xuid(ctx.caller.xuid), MAX_VERSIONS],
    )?;
    Ok(())
}

/// A versioned id's reply `{field: id}`.
fn id_reply(field: &str, id: i64) -> Reply {
    let mut m = serde_json::Map::new();
    m.insert(field.to_owned(), json!(id));
    Ok(Json::Object(m))
}

/// The condition of a versioned item `v` (`column` of `storefront_file`) another player may read:
/// not taken off, no file sharing it taken off by reports, its owner not banned (`?3`, a JSON
/// list); the owner (`?2`) always.
fn readable(column: &str) -> String {
    format!(
        "(v.xuid = ?2 OR (v.hidden_at IS NULL AND NOT EXISTS (SELECT 1 FROM storefront_file sf
            WHERE sf.{column} = v.id AND sf.removed_at IS NOT NULL)
            AND v.xuid NOT IN (SELECT value FROM json_each(?3))))"
    )
}

/// Inserts a versioned tune from its parts; its id.
#[allow(clippy::too_many_arguments)]
fn insert_tune(
    store: &Db,
    ctx: &Ctx,
    car: i64,
    name: &str,
    binary_version: i64,
    parts: &str,
    tuning: &str,
    version: i64,
) -> Result<Option<i64>, ApiError> {
    let Some(id) = liveries::mint_id(store, "game_tune")? else {
        return Ok(None);
    };
    store.conn().execute(
        "INSERT INTO game_tune (id, xuid, car_id, name, binary_version, installed_parts, tuning,
             validator_version, fact_id, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        params![
            id,
            sql_xuid(ctx.caller.xuid),
            car,
            name,
            binary_version,
            parts,
            tuning,
            version,
            ctx.fact_id().as_bytes().as_slice(),
            ctx.now_ms
        ],
    )?;
    prune(store, ctx, "game_tune", "tune_id")?;
    Ok(Some(id))
}

/// Whether a method of this module ([`served`]) only reads ([`super::rpc::reads`]). The full
/// retrieves of a group or tune count a download, so they write.
pub fn reads(short: &str, method: &str) -> bool {
    short == "Storefront"
        && matches!(
            method,
            "GetFileKeywords"
                | "SearchLiveryFiles"
                | "SearchLayerGroupFiles"
                | "SearchTuningFiles"
                | "GetCuratedContent"
                | "GetFileHeavyWeightData"
                | "GetMyFileList"
                | "GetFileDataIfShared"
                | "SynchronizeSharedFiles"
        )
}

/// One of this module's methods, on the game store; `checked` is [`check`]'s result for it (made
/// before the job was queued), `hidden` the game's banned players.
pub fn stored(
    store: &mut Db,
    ctx: &Ctx,
    short: &str,
    method: &str,
    params: Json,
    checked: Option<Checked>,
    hidden: &[i64],
) -> Result<Reply, ApiError> {
    let me = sql_xuid(ctx.caller.xuid);
    match (short, method) {
        // ------------------------------------------------------------------------- sharing
        ("StorefrontLivery", "Create") => {
            let id = i64_of(&params["liveryDescription"]["base"]["VersionedLiveryId"]);
            share(store, ctx, Kind::Livery, &params, id, &json!({}), checked)
        }
        ("StorefrontLayerGroup", "Create") => {
            let id = i64_of(&params["layerGroupDescription"]["base"]["VersionedLayerGroupId"]);
            share(store, ctx, Kind::Group, &params, id, &json!({}), checked)
        }
        ("StorefrontTuning", "Create") => {
            let d = &params["tuningDescription"]["base"];
            let meta = json!({
                "MakeId": d["MakeId"], "ModelId": d["ModelId"], "ClassId": d["ClassId"],
                "EnvironmentId": d["EnvironmentId"], "TrackId": d["TrackId"],
                "PerformanceIndex": d["PerformanceIndex"],
            });
            let id = i64_of(&d["VersionedTuneId"]);
            share(store, ctx, Kind::Tune, &params, id, &meta, checked)
        }

        // ------------------------------------------------------------------------ browsing
        ("Storefront", "GetFileKeywords") => {
            let table = ctx.data.keywords().unwrap_or(&[]);
            Ok(Ok(file_keywords(table, &params)))
        }
        ("Storefront", "SearchLiveryFiles") => search(store, ctx, Kind::Livery, &params, hidden),
        ("Storefront", "SearchLayerGroupFiles") => search(store, ctx, Kind::Group, &params, hidden),
        ("Storefront", "SearchTuningFiles") => search(store, ctx, Kind::Tune, &params, hidden),
        // RECOMMENDED DESIGNS (ContentType = the file type): every visible file of that type
        // for the car (and track), the most used first, the caller's own last.
        ("Storefront", "GetCuratedContent") => {
            let c = &params["curationParameters"];
            let q = Query {
                file_type: Some(i32_of(&c["ContentType"])),
                cars: filter(&c["CarId"])
                    .and_then(|car| i32::try_from(car).ok())
                    .map(|car| vec![car]),
                track_id: filter(&c["TrackId"]),
                popular: true,
                limit: wanted(&params["maxContentResults"], 20, MAX_RESULTS),
                ..Query::default()
            };
            let files = select(shared_files(store, ctx, false, hidden)?, &q);
            let cr = creators(store, ctx, &files)?;
            let list: Vec<Json> = files.iter().map(|f| lightweight(f, &cr)).collect();
            Ok(Ok(json!({ "curatedContent": list })))
        }
        ("Storefront", "GetMyFileList") => {
            let q = Query {
                file_type: Some(i32_of(&params["fileType"])),
                own: true,
                limit: wanted(&params["maxFiles"], 100, 500),
                ..Query::default()
            };
            let files = select(shared_files(store, ctx, true, hidden)?, &q);
            let list: Vec<Json> = files.iter().map(for_owner).collect();
            Ok(Ok(json!({ "files": list })))
        }
        // Is this content shared? The share screen asks it.
        ("Storefront", "GetFileDataIfShared") => {
            let (item, file_type) = (
                i64_of(&params["versionedItemId"]),
                i32_of(&params["fileType"]),
            );
            let found = shared_files(store, ctx, false, hidden)?
                .into_iter()
                .find(|f| f.item_id == item && f.file_type == file_type && (!f.peer || !f.removed));
            Ok(Ok(match found {
                Some(f) => {
                    let c = creators(store, ctx, std::slice::from_ref(&f))?;
                    json!({ "found": true, "storefrontData": lightweight(&f, &c) })
                }
                None => json!({ "found": false }),
            }))
        }

        // ------------------------------------------------------------------- owner's edits
        ("Storefront", "RemoveFile") => {
            // A file taken off by reports stays (its strikes with it).
            let id = i32_of(&params["fileId"]);
            let gone = store.conn().execute(
                "DELETE FROM storefront_file WHERE id = ?1 AND xuid = ?2 AND removed_at IS NULL",
                params![id, me],
            )?;
            if gone > 0 {
                store.conn().execute(
                    "DELETE FROM storefront_mark WHERE file_id = ?1",
                    params![id],
                )?;
            }
            Ok(Ok(json!({})))
        }
        ("Storefront", "ChangeFileTitle") => {
            let t = text(&params["newTitle"], TITLE_CHARS);
            store.conn().execute(
                "UPDATE storefront_file SET title = ?2 WHERE id = ?1 AND xuid = ?3",
                params![i32_of(&params["fileId"]), t, me],
            )?;
            Ok(Ok(json!({})))
        }
        ("Storefront", "ChangeFileDescription") => {
            let d = text(&params["newDescription"], DESCRIPTION_CHARS);
            store.conn().execute(
                "UPDATE storefront_file SET description = ?2 WHERE id = ?1 AND xuid = ?3",
                params![i32_of(&params["fileId"]), d, me],
            )?;
            Ok(Ok(json!({})))
        }
        // Shared files are kept until their owner removes them: nothing to reconcile.
        ("Storefront", "SynchronizeSharedFiles") => Ok(Ok(json!({}))),

        // ------------------------------------------------------------- counters, follows
        ("Storefront", "IncrementLikes" | "IncrementUsage" | "IncrementViews") => {
            let m = match method {
                "IncrementLikes" => Mark::Like,
                "IncrementUsage" => Mark::Use,
                _ => Mark::View,
            };
            mark(store, ctx, i32_of(&params["fileId"]), m, hidden)?;
            Ok(Ok(json!({})))
        }
        ("Storefront", "BatchIncrementViews") => {
            for id in file_ids(&params, MAX_RESULTS as usize) {
                mark(store, ctx, id, Mark::View, hidden)?;
            }
            Ok(Ok(json!({})))
        }
        // A report is a strike; STRIKES_TO_REMOVE from different players take the file off.
        ("Storefront", "ReportContent") => {
            mark(store, ctx, i32_of(&params["fileId"]), Mark::Report, hidden)?;
            Ok(Ok(json!({})))
        }
        ("Storefront", "AddFavoriteUser") => {
            follow(store, ctx, i64_of(&params["favoriteXuid"]), true)?;
            Ok(Ok(json!({})))
        }
        ("Storefront", "RemoveFavoriteUser") => {
            follow(store, ctx, i64_of(&params["notSoFavoriteXuid"]), false)?;
            Ok(Ok(json!({})))
        }
        ("Storefront", "ToggleFollowedCreator") => {
            let on = params["followCreator"].as_bool().unwrap_or(false);
            follow(store, ctx, i64_of(&params["creatorXuid"]), on)?;
            Ok(Ok(json!({})))
        }

        // ------------------------------------------------------------------------ libraries
        ("OnlineProfile", "UpdateLiveryGroup") => {
            let Some(Checked::Group(group)) = checked else {
                tracing::error!("an UpdateLiveryGroup reached the writer unchecked");
                return Err(ApiError::unavailable());
            };
            let g = match group {
                Ok(Some(g)) if !g.name.is_empty() => g,
                Ok(_) => return Ok(Ok(json!({}))),
                Err(r) => {
                    tracing::info!(reason = r.reason, "a vinyl group refused");
                    return Ok(Ok(json!({})));
                }
            };
            if full(store)? {
                return Ok(Ok(json!({})));
            }
            let kept = store.conn().execute(
                "INSERT INTO game_layer_group_draft (xuid, name, number_of_layers, data,
                     validator_version, updated_at)
                 SELECT ?1, ?2, ?3, ?4, ?5, ?6
                  WHERE EXISTS (SELECT 1 FROM game_layer_group_draft WHERE xuid = ?1 AND name = ?2)
                     OR (SELECT count(*) FROM game_layer_group_draft WHERE xuid = ?1) < ?7
                 ON CONFLICT (xuid, name) DO UPDATE SET
                     number_of_layers = excluded.number_of_layers, data = excluded.data,
                     validator_version = excluded.validator_version,
                     updated_at = excluded.updated_at",
                params![
                    me,
                    g.name,
                    g.number_of_layers,
                    g.data,
                    fi_peerdata::RULES_VERSION,
                    ctx.now_ms,
                    MAX_GROUP_DRAFTS
                ],
            )?;
            if kept == 0 {
                tracing::info!("a vinyl group not kept (a full library)");
            }
            Ok(Ok(json!({})))
        }
        ("OnlineProfile", "DeleteLiveryGroup") => {
            let n = text(&params["name"], MAX_NAME_CHARS);
            store.conn().execute(
                "DELETE FROM game_layer_group_draft WHERE xuid = ?1 AND name = ?2",
                params![me, n],
            )?;
            Ok(Ok(json!({})))
        }
        ("OnlineProfile", "RenameLiveryGroup") => {
            let (from, to) = (
                text(&params["oldName"], MAX_NAME_CHARS),
                text(&params["newName"], MAX_NAME_CHARS),
            );
            if !to.is_empty() && to != from {
                let sp = store.savepoint()?;
                let exists = sp
                    .query_row(
                        "SELECT 1 FROM game_layer_group_draft WHERE xuid = ?1 AND name = ?2",
                        params![me, from],
                        |_| Ok(()),
                    )
                    .optional()?
                    .is_some();
                if exists {
                    sp.execute(
                        "DELETE FROM game_layer_group_draft WHERE xuid = ?1 AND name = ?2",
                        params![me, to],
                    )?;
                    sp.execute(
                        "UPDATE game_layer_group_draft SET name = ?3, updated_at = ?4
                          WHERE xuid = ?1 AND name = ?2",
                        params![me, from, to, ctx.now_ms],
                    )?;
                }
                sp.commit()?;
            }
            Ok(Ok(json!({})))
        }
        ("OnlineProfile", "UpdateCarSetup") => {
            let Some(Checked::Tune(ok)) = checked else {
                tracing::error!("an UpdateCarSetup reached the writer unchecked");
                return Err(ApiError::unavailable());
            };
            if let Err(r) = ok {
                tracing::info!(reason = r.reason, "a car setup refused");
                return Ok(Ok(json!({})));
            }
            let name = text(&params["name"], MAX_NAME_CHARS);
            if name.is_empty() || full(store)? {
                return Ok(Ok(json!({})));
            }
            let car = i64_of(&params["carId"]);
            let kept = store.conn().execute(
                "INSERT INTO game_car_setup (xuid, car_id, name, binary_version, installed_parts,
                     tuning, validator_version, updated_at)
                 SELECT ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8
                  WHERE EXISTS (SELECT 1 FROM game_car_setup
                                 WHERE xuid = ?1 AND car_id = ?2 AND name = ?3)
                     OR (SELECT count(*) FROM game_car_setup WHERE xuid = ?1) < ?9
                 ON CONFLICT (xuid, car_id, name) DO UPDATE SET
                     binary_version = excluded.binary_version,
                     installed_parts = excluded.installed_parts, tuning = excluded.tuning,
                     validator_version = excluded.validator_version,
                     updated_at = excluded.updated_at",
                params![
                    me,
                    car,
                    name,
                    params["binaryVersion"].as_i64().unwrap_or(0),
                    params["installedParts"].to_string(),
                    params["tuning"].to_string(),
                    fi_peerdata::RULES_VERSION,
                    ctx.now_ms,
                    MAX_SETUPS
                ],
            )?;
            if kept == 0 {
                tracing::info!("a car setup not kept (a full library)");
            }
            Ok(Ok(json!({})))
        }
        ("OnlineProfile", "DeleteCarSetup") => {
            let n = text(&params["name"], MAX_NAME_CHARS);
            store.conn().execute(
                "DELETE FROM game_car_setup WHERE xuid = ?1 AND car_id = ?2 AND name = ?3",
                params![me, i64_of(&params["carId"]), n],
            )?;
            Ok(Ok(json!({})))
        }
        ("OnlineProfile", "RenameCarSetup") => {
            let car = i64_of(&params["carId"]);
            let (from, to) = (
                text(&params["oldName"], MAX_NAME_CHARS),
                text(&params["newName"], MAX_NAME_CHARS),
            );
            if !to.is_empty() && to != from {
                let sp = store.savepoint()?;
                let exists = sp
                    .query_row(
                        "SELECT 1 FROM game_car_setup WHERE xuid = ?1 AND car_id = ?2 AND name = ?3",
                        params![me, car, from],
                        |_| Ok(()),
                    )
                    .optional()?
                    .is_some();
                if exists {
                    sp.execute(
                        "DELETE FROM game_car_setup WHERE xuid = ?1 AND car_id = ?2 AND name = ?3",
                        params![me, car, to],
                    )?;
                    sp.execute(
                        "UPDATE game_car_setup SET name = ?4, updated_at = ?5
                          WHERE xuid = ?1 AND car_id = ?2 AND name = ?3",
                        params![me, car, from, to, ctx.now_ms],
                    )?;
                }
                sp.commit()?;
            }
            Ok(Ok(json!({})))
        }
        // The livery library lives in the save; versioned liveries keep their own copy.
        ("OnlineProfile", "DeleteLivery" | "RenameLivery") => Ok(Ok(json!({}))),

        // ---------------------------------------------------------------- versioned content
        ("ContentVersioning", "CreateVersionedLayerGroup") => {
            const MISSING: &str = "no such vinyl group";
            if let Some(id) = replayed(store, ctx, "game_layer_group")? {
                return Ok(id_reply("versionedLayerGroupId", id));
            }
            let name = text(&params["name"], MAX_NAME_CHARS);
            let draft: Option<(i64, Vec<u8>, i64)> = store
                .conn()
                .query_row(
                    "SELECT number_of_layers, data, validator_version FROM game_layer_group_draft
                      WHERE xuid = ?1 AND name = ?2",
                    params![me, name],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .optional()?;
            let Some((layers, data, version)) = draft else {
                return Ok(Err(err(MISSING)));
            };
            if full(store)? {
                return Ok(Err(err(MISSING)));
            }
            let thumbnail = blob(&params["thumbnail"]);
            let thumbnail =
                (!thumbnail.is_empty() && thumbnail.len() <= MAX_PREVIEW).then_some(thumbnail);
            let Some(Checked::GroupThumbnail(passed)) = checked else {
                tracing::error!("a CreateVersionedLayerGroup reached the writer unchecked");
                return Err(ApiError::unavailable());
            };
            let Some(id) = liveries::mint_id(store, "game_layer_group")? else {
                return Err(ApiError::unavailable());
            };
            store.conn().execute(
                "INSERT INTO game_layer_group (id, xuid, name, number_of_layers, data,
                     validator_version, thumbnail, thumbnail_version, fact_id, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                params![
                    id,
                    me,
                    name,
                    layers,
                    data,
                    version,
                    thumbnail,
                    (thumbnail.is_some() && passed).then_some(fi_peerdata::RULES_VERSION),
                    ctx.fact_id().as_bytes().as_slice(),
                    ctx.now_ms
                ],
            )?;
            prune(store, ctx, "game_layer_group", "group_id")?;
            Ok(id_reply("versionedLayerGroupId", id))
        }
        ("ContentVersioning", "CreateVersionedTune") => {
            if let Some(id) = replayed(store, ctx, "game_tune")? {
                return Ok(id_reply("versionedTuneId", id));
            }
            let car = i64_of(&params["carId"]);
            let name = text(&params["name"], MAX_NAME_CHARS);
            let setup: Option<(String, i64, String, String, i64)> = store
                .conn()
                .query_row(
                    "SELECT name, binary_version, installed_parts, tuning, validator_version
                       FROM game_car_setup WHERE xuid = ?1 AND car_id = ?2 AND name = ?3",
                    params![me, car, name],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
                )
                .optional()?;
            let Some((name, binary, parts, tuning, version)) = setup else {
                return Ok(Err(err("no such setup")));
            };
            if full(store)? {
                return Ok(Err(err("no such setup")));
            }
            match insert_tune(store, ctx, car, &name, binary, &parts, &tuning, version)? {
                Some(id) => Ok(id_reply("versionedTuneId", id)),
                None => Err(ApiError::unavailable()),
            }
        }
        ("ContentVersioning", "CreateVersionedTuneFromStructs") => {
            if let Some(id) = replayed(store, ctx, "game_tune")? {
                return Ok(id_reply("versionedTuneId", id));
            }
            let car = i64_of(&params["carId"]);
            let Some(Checked::Tune(ok)) = checked else {
                tracing::error!("a CreateVersionedTuneFromStructs reached the writer unchecked");
                return Err(ApiError::unavailable());
            };
            if let Err(r) = ok {
                tracing::info!(reason = r.reason, "a tune refused");
                return Ok(Err(err("no such setup")));
            }
            if full(store)? {
                return Ok(Err(err("no such setup")));
            }
            let (parts, tuning) = (
                params["installedParts"].to_string(),
                params["tuning"].to_string(),
            );
            let version = i64::from(fi_peerdata::RULES_VERSION);
            match insert_tune(store, ctx, car, "", 0, &parts, &tuning, version)? {
                Some(id) => Ok(id_reply("versionedTuneId", id)),
                None => Err(ApiError::unavailable()),
            }
        }
        ("ContentVersioning", "AddReferenceToVersionedLivery") => {
            referenced(
                store,
                ctx,
                Kind::Livery,
                i64_of(&params["versionedLiveryId"]),
                hidden,
            )?;
            Ok(Ok(json!({})))
        }
        ("ContentVersioning", "AddReferenceToVersionedLayerGroup") => {
            referenced(
                store,
                ctx,
                Kind::Group,
                i64_of(&params["versionedLayerGroupId"]),
                hidden,
            )?;
            Ok(Ok(json!({})))
        }
        ("ContentVersioning", "AddReferenceToVersionedTune") => {
            referenced(
                store,
                ctx,
                Kind::Tune,
                i64_of(&params["versionedTuneId"]),
                hidden,
            )?;
            Ok(Ok(json!({})))
        }
        // Versions are kept by the per-player cap and while shared: nothing to release.
        (
            "ContentVersioning",
            "RemoveReferenceToVersionedLayerGroup" | "RemoveReferenceToVersionedTune",
        ) => Ok(Ok(json!({}))),
        (short, method) => Err(super::not_served("local", Some(short), Some(method))),
    }
}
