//! Forza Horizon 3's Forza RPC allowlist and its Pure replies (OD-254 FH3): the boot path's stub
//! methods (S-FH3-2), answered from their parameters alone over FH3's own schema
//! (`super::data::GameData::fh3`); then (S-FH3-3) the Logon, the card and profile methods and the
//! boot path's other methods whose wire is FH2's, each answered by FH2's own handler over FH3's
//! game data and FH3's own store file (`game-fh3.sqlite`), and `GameSettings.GetGameSettings`;
//! then (S-FH3-5) the drivatars and the Storefront; then (S-FH3-8) `Storefront.GetFileKeywords`
//! from FH3's own keywords table ([`KEYWORDS_FILE`], 404 without it). Every other FH3 method is
//! 404 `GAME.NOT_SERVED`.
//!
//! The dropped surfaces (owner, 2026-12-04, [`super::dropped`]) are answered before this table
//! is read: FH3's inbox, boards, rivals, ghosts, Car Clubs, compare stats, payout and gameplay
//! log answer an empty success whenever FH3's schema names them. FH2's allowlist is
//! [`super::forza::served`]; no FH2 handler answers an FH3 method this table does not list.
//!
//! Replies are `_Results` as JSON; the codec fills what a reply leaves out with zero, empty, false
//! or the default datetime, so an empty object is a valid answer of any method. A reply naming a
//! player writes FH2's UserData (`super::forza::user_data_in`): FH3's schema decides how each
//! field is written (its `clubId` is a guid: FH3's schema takes integer ids in guid fields,
//! `fi_xtsw::Schema::with_integer_guids`, so the club's integer id goes in Data1), and UserData's
//! three fields FH3 appended take the codec's default: `currentDriverModelId` 0, `region` 0 and `licensePlate` empty (FH3: inferred, confirm in live
//! capture C1). So do the Logon reply's `SecurityId` (the nil guid), `featuredUserEntries` and
//! `pushNotificationTags` (empty) (FH3: inferred, confirm in live capture C1).

use super::data::GameData;
use super::forza::Served;
use super::opaque::{Item, Op, Opaque};
use fi_domain::UnixMs;
use serde_json::{Value as Json, json};

/// How often the game is told to send `Xls.Utils.KeepAlive` (seconds).
pub const KEEP_ALIVE_SECONDS: i64 = 60;

/// A method of the allowlist: `(Xls class, class short name, method)`.
pub type Method = (bool, &'static str, &'static str);

/// The methods FH2's stored handlers answer for FH3 too, on FH3's own store file: the Logon (its
/// card and UserData), the card, the player's own and other players' UserData, the profile and
/// tables syncs (stored as sent, schema-driven) and Reconcile (`super::local`); the drivatars
/// (`super::drivatars`, S-FH3-5: FH3's model is FH2's `info` without the curve and segment
/// lists, which its schema dropped; the race request's `allowedCars`, `xuidsToExclude`,
/// `fetchCarsForCachedDrivatars` and `useCacheOnly` are read, `bucketId` is gone (any car);
/// `WristbandLevel` is spelled as FH3's schema spells it; `TotalCredits`, `TotalXP`,
/// `TotalSkills` and `UserData` take the codec's defaults. FH3: inferred, confirm in live
/// capture C1); the Storefront (`super::storefront`).
pub const STORED: &[Method] = &[
    (false, "User", "Logon"),
    (true, "User", "GetUserData"),
    (true, "User", "GetUserDatas"),
    (false, "User", "SetPlayerCardInfo"),
    (false, "OnlineProfile", "UpdateAll"),
    (false, "OnlineProfile", "UpdateAllTables"),
    (true, "Transaction", "Reconcile"),
    (false, "Drivatar", "SaveDrivatarInformation"),
    (false, "Drivatar", "GetDrivatarInformationForRace"),
    (false, "Drivatar", "GetDrivatarsForCache"),
    (false, "Storefront", "SearchLiveryFiles"),
    (false, "Storefront", "SearchLayerGroupFiles"),
    (false, "Storefront", "SearchTuningFiles"),
    (false, "Storefront", "GetCuratedContent"),
    (false, "Storefront", "GetMyFileList"),
    (false, "Storefront", "GetFileDataIfShared"),
    (false, "Storefront", "GetFileHeavyWeightData"),
    (false, "Storefront", "IncrementLikes"),
    (false, "Storefront", "ReportContent"),
    (false, "Storefront", "ToggleFollowedCreator"),
    (false, "Storefront", "AddFavoriteUser"),
    (false, "Storefront", "RemoveFavoriteUser"),
    (false, "Storefront", "RemoveFile"),
    (false, "Storefront", "ChangeFileTitle"),
    (false, "Storefront", "ChangeFileDescription"),
    (false, "Storefront", "SynchronizeSharedFiles"),
];

/// FH3's shared-content uploads whose format no validator reads (S-FH3-5): its liveries' body
/// is a newer version than FH2's validator reads, its vinyl groups' and thumbnails' formats are
/// not checked; each kept as sent under the per-player caps and never handed out
/// ([`super::opaque`]). No share of them is served (`StorefrontLivery.Create`,
/// `StorefrontLayerGroup.Create` stay 404), so the Storefront's listings above, FH2's handlers
/// over FH3's own store file, never name one. Tunes (`CreateVersionedTune`,
/// `RetrieveVersionedTuneById`, `DeleteVersionedTune`, `StorefrontTuning.Create`) are not served:
/// their parts struct is a type FH3's schema leaves unresolved. Photos and replays are not
/// served, as for FH2.
pub const OPAQUE: &[Opaque] = &[
    Opaque {
        short: "ContentVersioning",
        method: "CreateVersionedLivery",
        item: Item::Livery,
        op: Op::Create,
        data: "liveryData",
        name: "fileName",
        id: "versionedLiveryId",
    },
    Opaque {
        short: "ContentVersioning",
        method: "DeleteVersionedLivery",
        item: Item::Livery,
        op: Op::Delete,
        data: "",
        name: "",
        id: "versionedLiveryId",
    },
    Opaque {
        short: "ContentVersioning",
        method: "RetrieveVersionedLiveryById",
        item: Item::Livery,
        op: Op::Retrieve,
        data: "",
        name: "",
        id: "versionedLiveryId",
    },
    Opaque {
        short: "ContentVersioning",
        method: "CreateVersionedLayerGroup",
        item: Item::Group,
        op: Op::Create,
        data: "data",
        name: "fileName",
        id: "versionedLayerGroupId",
    },
    Opaque {
        short: "ContentVersioning",
        method: "DeleteVersionedLayerGroup",
        item: Item::Group,
        op: Op::Delete,
        data: "",
        name: "",
        id: "versionedLayerGroupId",
    },
    Opaque {
        short: "ContentVersioning",
        method: "RetrieveVersionedLayerGroupById",
        item: Item::Group,
        op: Op::Retrieve,
        data: "",
        name: "",
        id: "versionedLayerGroupId",
    },
];

/// The Pure methods whose wire is FH2's: FH2's own replies ([`super::forza::pure`]) over FH3's
/// data.
pub const REUSED_PURE: &[Method] = &[
    (false, "User", "GetPermissionsTable"),
    (false, "User", "RetrieveOnlineCredits"),
    (false, "User", "GetOwnedProducts"),
    (false, "Hopper", "GetPlayerSkills"),
    (true, "User", "SetFriends"),
    (false, "Storefront", "GetLiveriesForDrivatar"),
    (false, "Storefront", "GetFeaturedLiveriesForRandomCars"),
];

fn listed(table: &[Method], xls: bool, short: &str, method: &str) -> bool {
    table
        .iter()
        .any(|&(x, s, m)| x == xls && s == short && m == method)
}

/// FH3's allowlist: how `(Xls class, short class name, method)` is answered; `None`: not served.
pub fn served(xls: bool, short: &str, method: &str) -> Option<Served> {
    if listed(STORED, xls, short, method)
        || super::opaque::find(OPAQUE, xls, short, method).is_some()
    {
        return Some(Served::Store);
    }
    let pure = listed(REUSED_PURE, xls, short, method)
        || (xls, short, method) == (false, "GameSettings", "GetGameSettings")
        || super::storefront::is_keywords(xls, short, method)
        || own_reply(xls, short, method).is_some();
    pure.then_some(Served::Pure)
}

/// The reply of one of [`served`]'s Pure methods; `None` for any other.
pub fn pure(data: &GameData, xls: bool, short: &str, method: &str, params: &Json) -> Option<Json> {
    if listed(REUSED_PURE, xls, short, method) {
        return super::forza::pure(data, xls, short, method, params);
    }
    if (xls, short, method) == (false, "GameSettings", "GetGameSettings") {
        return game_settings(data);
    }
    if super::storefront::is_keywords(xls, short, method) {
        return data
            .keywords()
            .map(|table| super::storefront::file_keywords(table, params));
    }
    own_reply(xls, short, method)
}

/// FH3's own Pure replies (the boot stubs, S-FH3-2).
fn own_reply(xls: bool, short: &str, method: &str) -> Option<Json> {
    Some(match (xls, short, method) {
        // The service pump: the next poll, and the server's clock (a valid datetime, or the game
        // rejects the reply). It backs off up to 120 s on a failure, so it is answered.
        (true, "Utils", "KeepAlive") => json!({
            "nextPollSeconds": KEEP_ALIVE_SECONDS,
            "systemTimeUTC": super::forza::game_time(UnixMs::from_millis(super::now_ms())),
        }),
        // FH3: inferred, confirm in live capture C1 (Silver account restrictions by the name; no
        // flag set).
        (true, "Utils", "GetSilverPermissionFlags") => json!({ "flags": 0 }),
        // FH3: inferred, confirm in live capture C1 (an empty `osVersionData` passes the check).
        (false, "GameSettings", "GetMinOSVersion") => json!({}),
        // Online entry (by the name): nobody is banned from multiplayer here (a banned profile
        // has no game session at all).
        (false, "User", "CheckUserForMPBan") => json!({ "isMPBanned": false }),
        // No #Forzathon or promotion running.
        (false, "TimedPromotion", "GetTimedPromotionData") => json!({ "timedPromotionData": [] }),
        (false, "TimedPromotion", "GetCurrentPromotionDiscountData") => json!({}),
        // A hired drivatar's status (no results): acknowledged, not kept (no line-up is served).
        (false, "Drivatar", "UpdateHiredStatus") => json!({}),
        // The Storefront's counters and stats: no FH3 file is ever listed (`OPAQUE`), so there is
        // nothing to count and every count is zero.
        (
            false,
            "Storefront",
            "IncrementDownloads" | "BatchIncrementDownloads" | "IncrementUsageByXuids",
        ) => json!({}),
        (false, "Storefront", "GetShowroomStats") => json!({}),
        (false, "Storefront", "GetFollowedCreators") => json!({ "followedCreators": [] }),
        // No trending cars in the Autoshow.
        (false, "AutoShow", "GetTrendingCars") => json!({ "carIds": [] }),
        _ => return None,
    })
}

/// The game data file of `GameSettings.GetGameSettings`' values (published, as FH2's
/// [`super::forza::ECONOMY_SETTINGS_FILE`]).
pub const GAME_SETTINGS_FILE: &str = "fh3/game-settings.json";

/// The game data file of FH3's Storefront keywords (`Storefront.GetFileKeywords`, published, as
/// FH2's [`super::storefront::KEYWORDS_FILE`] and in its shape). Optional: a folder without it
/// does not serve the method (`super::data::GameData::served`).
pub const KEYWORDS_FILE: &str = "fh3/storefront-keywords.json";

/// The game data file of FH3's catalog (cars, classes, buckets, tracks and their circuits' laps),
/// built from the install's game database as FH2's `fi_gamedb::CATALOG_FILE`.
pub const CATALOG_FILE: &str = "fh3/catalog.json";

/// The game data file of FH3's built-in drivatars, read (when the folder lists it) with FH3's own
/// schema and catalog, as FH2's `fi_gamedata_build::drivatars::TABLE` is with FH2's; an FH3
/// folder holds none today (the install ships no offline drivatar cache), so FH3 serves only its
/// players' drivatars.
pub const BUILTIN_TABLE: &str = "fh3/drivatars-builtin.json";

/// How many method ids FH3's permission table holds (its MethodPermission list's capacity).
pub const PERMISSION_IDS: usize = 0x100;

/// `GameSettings.GetGameSettings`: FH3's replacement of FH2's `User.GetEconomySettings`, plus the
/// discounts that left FH3's Logon: the values of [`GAME_SETTINGS_FILE`] (`data`'s). The game uses
/// what the server sends instead of its own values, so these are the game's own, as FH2's; zeros
/// would zero the rewards. FH3: inferred, confirm in live capture C1 (every value of the file).
fn game_settings(data: &GameData) -> Option<Json> {
    data.game_settings()
        .map(|settings| json!({ "gameSettings": settings }))
}
