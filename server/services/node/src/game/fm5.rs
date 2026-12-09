// Copied from fi-surfaces src/game/proxy/fm5.rs at fork e7566ea (OD-253 B3a debt: shared
// game-plane module, moved to one crate when fi-surfaces' SQL path is deleted, SERVER_PLAN §5).
// The allowlist, `body_limit` and the reply builders (`logon2`, `hoppers`, `pure`, `best_scores`,
// `submit_reply`) are production's unchanged; `stored` and `answer` are
// rewritten on the game store (fi-node-tests/tests/fm5.rs compares the bytes with fi-surfaces').
//! Forza Motorsport 5's game plane on the game store (GAME_PLATFORM.md §3a "Forza Motorsport 5";
//! OD-206, CR-S97; served when the server has FM5's game data, `--game-dir fm5=<Mount>`): its own
//! allowlist over its own schema, so nothing of FH2's Forza RPC can answer it. A session's game
//! picks this table through its `GameRules` (`fi_domain::game::Proxy::Fm5`), never its name.
//!
//! Every RPC here answers from its name alone but `User.Logon2`, which records the logon on the
//! game store's `game_logon` and answers its tables checkpoint, and the career and scores of M7
//! (CR-S104): `OnlineProfile.UpdateAll` and `UpdateAllTables` stored as FH2's are
//! ([`super::local`]: `game_profile`, `game_profile_table`, the checkpoint in `game_logon`).
//! The leaderboards are dropped (owner, 2026-12-04, [`super::dropped`]): `Scoreboard.SubmitScore`
//! is acknowledged and not kept, `GetBestScores` answers the game's own reset, and the inbox and
//! the other dropped surfaces answer empty. Every row is keyed by the session's
//! XUID, so every player of the server keeps their own career beside the others'. Production's
//! `profile_progress` projection has no counterpart (no dashboard reads it). The Xbox Live JSON
//! hosts and the stubs are the game plane's [`super::live`] and [`super::stubs`] (production's as
//! a free request sees them), plus `eds.xboxlive.com`'s field list. The free-roam hosts are
//! dispatched before this module; `momatch` is refused here before the body is read (no
//! SmartMatch for FM5, FM5_LOBBIES.md §3).
//!
//! FM5's schema comes from FM5's own game data folder (`gamedata/fm5/`, [`load_schema`]), not the
//! process's FH2 folder.

use super::errors::ApiError;
use super::forza::{self, Lang, Player, Reply, XlsError};
use super::rpc::{self, Ctx, class_key};
use super::{FREE_ROAM_BODY, GameRequest, JSON_BODY, live, local, not_served, stubs};
use crate::Node;
use axum::response::Response;
use fi_store::Db;
use fi_store::area::fm5 as area;
use fi_xtsw::{Schema, decode_params};
use rusqlite::params;
use serde_json::{Value as Json, json};
use std::path::Path;
use std::sync::OnceLock;

/// The SmartMatch host, never served for FM5.
pub const MOMATCH: &str = "momatch.xboxlive.com";

/// The free-roam hosts FM5 uses (private races in the lobby hub, CR-S99).
const FREE_ROAM: [&str; 3] = [
    "gameserverds.xboxlive.com",
    "gameserverms.xboxlive.com",
    "sessiondirectory.xboxlive.com",
];

/// The Xbox media catalog host, asked for its field list at logon.
pub const EDS_HOST: &str = "eds.xboxlive.com";

/// FM5's GSI set (production's `FM5_SESSION.gsi_set`).
pub const GSI_SET: &str = "00000000-0000-0000-0000-00000000f503";
/// The members of an FM5 session (production's `FM5_SESSION.max_members`).
pub const MAX_MEMBERS: u32 = 16;

pub use area::Best;

/// FM5's schema, read from its own game data folder ([`load_schema`]).
static SCHEMA: OnceLock<Schema> = OnceLock::new();

/// Checks FM5's game data in `dir` (its manifest and [`fi_xtsw::FM5_SCHEMA_FILE`]) and keeps its
/// schema for this process (the first schema loaded wins; every call checks its folder). The
/// error names the file, never a path.
pub fn load_schema(dir: &Path) -> Result<(), String> {
    let schema = super::data::read_schema(dir, fi_xtsw::FM5_SCHEMA_FILE)?;
    let _ = SCHEMA.set(schema);
    Ok(())
}

/// FM5's schema; 503 when this process has not loaded it (FM5 is not served then).
fn schema() -> Result<&'static Schema, ApiError> {
    SCHEMA.get().ok_or_else(ApiError::unavailable)
}

static DATA: OnceLock<super::data::GameData> = OnceLock::new();

/// FM5's game data for the stored handlers' [`Ctx`]: its schema, no Horizon table.
fn data() -> Result<&'static super::data::GameData, ApiError> {
    let schema = schema()?;
    Ok(DATA.get_or_init(|| super::data::GameData::schema_only(fi_domain::FM5, schema)))
}

/// How a served method is answered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Answer {
    /// Records the logon ([`logon2`]).
    Logon,
    /// Stores the online profile ([`stored`]).
    Profile,
    /// Stores the profile's tables and their checkpoint ([`stored`]).
    Tables,
    /// A score acknowledged and not kept (the leaderboards are dropped, [`super::dropped`]).
    Submit,
    /// [`forza::permissions_table`].
    Permissions,
    /// The inbox, empty ([`super::dropped`]).
    Notifications,
    /// Xls error 6: no transaction reply is kept yet.
    Reconcile,
    /// The private-race hopper ([`hoppers`]).
    Hoppers,
    /// No best: the game's own reset ([`best_scores`]; the leaderboards are dropped).
    BestScores,
    /// The `_Results` type with every field at its default.
    Empty,
}

/// The allowlist: `(class key, method, answer)`, every method the LAN lab saw the game call.
const SERVED: &[(&str, &str, Answer)] = &[
    ("Forza.WebServices.User", "Logon2", Answer::Logon),
    (
        "Forza.WebServices.User",
        "GetPermissionsTable",
        Answer::Permissions,
    ),
    ("Forza.WebServices.User", "GetContentAd", Answer::Empty),
    ("Forza.WebServices.User", "GetOwnedProducts", Answer::Empty),
    (
        "Forza.WebServices.User",
        "RetrieveOnlineCredits",
        Answer::Empty,
    ),
    (
        "Forza.WebServices.User",
        "GetForzaAssetCounts",
        Answer::Empty,
    ),
    (
        "Forza.WebServices.Drivatar",
        "GetDrivatarsForCache",
        Answer::Empty,
    ),
    (
        "Forza.WebServices.Drivatar",
        "GetDrivatarInformationForTrack",
        Answer::Empty,
    ),
    (
        "Forza.WebServices.Drivatar",
        "SaveDrivatarInformation",
        Answer::Empty,
    ),
    (
        "Forza.WebServices.DailyCreditBonus",
        "GetPayout",
        Answer::Empty,
    ),
    (
        "Forza.WebServices.OnlineProfile",
        "UpdateAll",
        Answer::Profile,
    ),
    (
        "Forza.WebServices.OnlineProfile",
        "UpdateAllTables",
        Answer::Tables,
    ),
    ("Forza.WebServices.GameplayLog", "Write", Answer::Empty),
    (
        "Forza.WebServices.Storefront",
        "GetFileKeywords",
        Answer::Empty,
    ),
    (
        "Forza.WebServices.Storefront",
        "GetMyFileList",
        Answer::Empty,
    ),
    (
        "Forza.WebServices.Scoreboard",
        "GetBestScores",
        Answer::BestScores,
    ),
    (
        "Forza.WebServices.Scoreboard",
        "GetTimeTrials",
        Answer::Empty,
    ),
    ("Forza.WebServices.Scoreboard", "GetRival", Answer::Empty),
    (
        "Forza.WebServices.Scoreboard",
        "SubmitScore",
        Answer::Submit,
    ),
    (
        "Forza.WebServices.Scoreboard",
        "DownloadFile",
        Answer::Empty,
    ),
    (
        "Forza.WebServices.ContentVersioning",
        "CreateVersionedTuneFromStructs",
        Answer::Empty,
    ),
    ("Forza.WebServices.Hopper", "GetList", Answer::Hoppers),
    ("Forza.WebServices.Hopper", "GetPlayerSkills", Answer::Empty),
    // R11, a fresh career (2026-11-07): acknowledged, nothing stored. `CreateVersionedLivery`
    // stays a 404, which the game took.
    (
        "Forza.WebServices.OnlineProfile",
        "UpdateLivery",
        Answer::Empty,
    ),
    (
        "Forza.WebServices.Drivatar",
        "GetDrivatarInformationForRace",
        Answer::Empty,
    ),
    ("Forza.WebServices.User", "SetPlayerCardInfo", Answer::Empty),
    ("Xls.WebServices.User", "SetFriends", Answer::Empty),
    (
        "Xls.WebServices.Notifications",
        "RetrieveForUser",
        Answer::Notifications,
    ),
    (
        "Xls.WebServices.Notifications",
        "StartNewSession",
        Answer::Empty,
    ),
    (
        "Xls.WebServices.Transaction",
        "Reconcile",
        Answer::Reconcile,
    ),
];

fn served(class: &str, method: &str) -> Option<(&'static str, Answer)> {
    let key = class_key(class);
    SERVED
        .iter()
        .find(|(c, m, _)| *c == key && *m == method)
        .map(|(c, _, answer)| (*c, *answer))
}

/// The body limit of a request, from what its headers name, or its refusal before the body is read
/// (as [`super::body_limit`], over this module's allowlist).
pub fn body_limit(
    host: &str,
    class: Option<&str>,
    method: Option<&str>,
) -> Result<usize, ApiError> {
    match (class, method) {
        (Some(class), Some(method)) => served(class, method)
            .map(|(key, _)| rpc::body_cap(key, method))
            .ok_or_else(|| not_served(host, Some(class_key(class)), Some(method))),
        // No SmartMatch for FM5 (FM5_LOBBIES.md §3).
        _ if host == MOMATCH => Err(not_served(host, None, None)),
        // Answered by the lobby hub, within its cap.
        _ if FREE_ROAM.contains(&host) => Ok(FREE_ROAM_BODY),
        _ if live::HOSTS.contains(&host)
            || stubs::for_host(&[], host).is_some()
            || host == EDS_HOST =>
        {
            Ok(JSON_BODY)
        }
        _ => Err(not_served(host, None, None)),
    }
}

/// `User.Logon2`'s reply (response spec §1): every permission present, valid discount datetimes,
/// at most 6 notification categories; the checkpoint is the stored one, else 0, never the client's
/// `transactionCount`.
pub fn logon2(player: &Player, tables_tran_id: Option<i32>) -> Json {
    json!({
        "responseData": {
            "isProfileValid": true,
            "lastOnlineProfileUpdateAllTablesTranId": tables_tran_id.unwrap_or(0),
            "permissions": forza::permissions(forza::PERMISSION_IDS),
            "featureAreasBanMask": 0,
            "userFlags": 0,
            "upsellOfferId": 0,
            "upsellText": "",
            "vipOfferIds": [],
            "userData": {
                "qwXuid": player.xuid,
                "wzGamerTag": player.gamertag,
                "flags": 0,
                "clanId": 0,
                "clanTag": "",
                "roleInClan": 0,
                "currentCareerLevel": player.card.career_level,
                "currentBadgeId": player.card.badge_id,
                "currentPlayerTitleId": player.card.player_title_id,
            },
            "notificationNonce": 1,
            "notificationPollIntervalSeconds": 30,
            "defaultFriendsPollIntervalSeconds": 60,
            "maxFriendsPollIntervalSeconds": 300,
            "notificationCategories": [],
            "gameplayLogConfig": { "Enabled": false, "FlushInterval": 0, "Throttle": "" },
            "carsToUnshareFromGame": [],
            "defaultTimeoutMs": 30000,
            "defaultContentTimeoutMs": 40000,
            "defaultInGameTimeoutMs": 30000,
            "makeDiscounts": [],
            "carDiscounts": [],
            "makePartsDiscounts": [],
            "carPartsDiscounts": [],
        }
    })
}

/// `Hopper.GetList` (FM5_LOBBIES.md §3): one category with one hopper, FM5's GSI set as
/// `cloudGsiSetPattern`, named in the player's language.
pub fn hoppers(lang: Lang) -> Json {
    let (hopper, category_text, hopper_text) = match lang {
        Lang::En => (
            "Private race",
            "Races on ForzaMP",
            "Invite your friends to a private race.",
        ),
        Lang::PtBr => (
            "Corrida privada",
            "Corridas no ForzaMP",
            "Convide seus amigos para uma corrida privada.",
        ),
    };
    json!({
        "hopperCategories": [{
            "id": 1, "name": "FORZAMP", "description": category_text, "imageId": 0, "hopperStartIndex": 0,
        }],
        "hoppers": [{
            "id": 1,
            "name": hopper,
            "description": hopper_text,
            "cloudGsiSetPattern": GSI_SET,
            "matchHopperMapping": "defaultTemplate",
            "playerCount": MAX_MEMBERS,
            "payoutModifier": 1.0,
            "hideTrueSkill": true,
            "maxPartySize": 1,
            "gameOptionCount": 1,
            "intermissionTimeSeconds": 30,
            "votingTimeSeconds": 20,
            "launchTimeSeconds": 15,
            "minPlayersToLaunch": 1,
        }],
    })
}

/// The reply of a method answered from its name alone (and the request's language).
fn pure(answer: Answer, lang: Lang) -> Option<Reply> {
    match answer {
        Answer::Logon | Answer::Profile | Answer::Tables => None,
        Answer::Submit => Some(Ok(super::dropped::reply(super::dropped::Empty::Score))),
        Answer::BestScores => Some(Ok(best_scores(None, None))),
        Answer::Hoppers => Some(Ok(hoppers(lang))),
        Answer::Permissions => Some(Ok(forza::permissions_table(forza::PERMISSION_IDS))),
        Answer::Notifications => Some(Ok(super::dropped::reply(super::dropped::Empty::Inbox))),
        Answer::Reconcile => Some(Err(XlsError {
            code: 6,
            message: "unknown transaction",
        })),
        Answer::Empty => Some(Ok(json!({}))),
    }
}

/// The game's own per-race reset of a time best (response spec §11.1, R10): `f32::MAX`, not clean.
const NO_TIME: Best = Best {
    score: f32::MAX,
    is_clean: false,
};
/// The reset of a drift best: 0.0, not clean.
const NO_DRIFT: Best = Best {
    score: 0.0,
    is_clean: false,
};

/// `Scoreboard.GetBestScores` (response spec §11.6): the stored best time and drift score for the
/// key, each else the game's own reset.
pub fn best_scores(time: Option<Best>, drift: Option<Best>) -> Json {
    let one = |b: Best| json!({ "score": b.score, "isClean": b.is_clean });
    json!({
        "timeScore": one(time.unwrap_or(NO_TIME)),
        "driftScore": one(drift.unwrap_or(NO_DRIFT)),
    })
}

/// `Scoreboard.SubmitScore`'s reply: the request's `scoreId` and no file upload.
pub fn submit_reply(score_id: uuid::Uuid) -> Json {
    json!({ "scoreId": score_id.to_string(), "uploadFiles": false })
}

/// Records the logon's card and title version (production's `gameplane::record_logon_in`) and
/// answers the stored tables checkpoint.
fn record_logon(store: &mut Db, ctx: &Ctx, params: &Json) -> Result<Option<i32>, ApiError> {
    let card = forza::logon_card(params);
    store.conn().execute(
        "INSERT INTO game_logon (xuid, career_level, badge_id, player_title_id, title_version,
             last_session_id, first_logon_at, last_logon_at, updated_at)
         VALUES (?7, ?1, ?2, ?3, ?4, ?5, ?6, ?6, ?6)
         ON CONFLICT (xuid) DO UPDATE SET career_level = excluded.career_level,
             badge_id = excluded.badge_id, player_title_id = excluded.player_title_id,
             title_version = coalesce(excluded.title_version, title_version),
             last_session_id = excluded.last_session_id,
             first_logon_at = coalesce(first_logon_at, excluded.first_logon_at),
             last_logon_at = excluded.last_logon_at, updated_at = excluded.updated_at",
        params![
            i64::from(card.career_level),
            i64::from(card.badge_id),
            i64::from(card.player_title_id),
            forza::logon_title_version(params),
            ctx.caller.session.as_bytes().as_slice(),
            ctx.now_ms,
            local::sql_xuid(ctx.caller.xuid)
        ],
    )?;
    local::tables_tran_id(store, ctx.caller.xuid)
}

/// A method answered from the game store, on the writer.
fn stored(store: &mut Db, ctx: &Ctx, how: Answer, mut params: Json) -> Result<Json, ApiError> {
    Ok(match how {
        Answer::Logon => {
            let tables = record_logon(store, ctx, &params)?;
            logon2(&local::player(store, ctx)?, tables)
        }
        // The merged profile, as FH2's ([`local::stored`]).
        Answer::Profile => local::stored(store, ctx, false, "OnlineProfile", "UpdateAll", params)?
            .map_err(|_| ApiError::unavailable())?,
        // Rows merged by key per table, `delete<Table>` keys removed, then the checkpoint the next
        // Logon2 answers: as FH2's, but a checkpoint outside i32 is not kept (production).
        Answer::Tables => {
            if params["transactionId"]
                .as_i64()
                .is_some_and(|v| i32::try_from(v).is_err())
                && let Json::Object(map) = &mut params
            {
                map.remove("transactionId");
            }
            local::stored(
                store,
                ctx,
                false,
                "OnlineProfile",
                "UpdateAllTables",
                params,
            )?
            .map_err(|_| ApiError::unavailable())?
        }
        Answer::Submit
        | Answer::BestScores
        | Answer::Permissions
        | Answer::Notifications
        | Answer::Reconcile
        | Answer::Hoppers
        | Answer::Empty => return Err(ApiError::unavailable()),
    })
}

/// Answers one game request of an FM5 session; the caller checked the session, the headers, the body
/// against [`body_limit`] and the foreign XUIDs, and dispatched the free-roam hosts.
pub async fn answer(
    node: &Node,
    req: &GameRequest<'_>,
    class: Option<&str>,
    method: Option<&str>,
) -> Result<Response, ApiError> {
    if let (Some(class), Some(method)) = (class, method) {
        let (key, how) = served(class, method)
            .ok_or_else(|| not_served(req.host, Some(class_key(class)), Some(method)))?;
        let schema = schema()?;
        if let Some(reply) = pure(how, req.lang) {
            return Ok(rpc::xtsw_response(rpc::envelope_with(
                schema, key, method, reply,
            )?));
        }
        let params = match decode_params(schema, key, method, req.body) {
            Ok(v) => v.into_json(),
            // A stored method's body that does not decode keeps its answer by name (the no-best
            // reset, an empty acknowledgement) instead of a 400 the game never saw; nothing is
            // stored. Logon2 is a 400.
            Err(e) if how != Answer::Logon => {
                tracing::warn!(rpc = %format!("{key}.{method}"), error = %e, "FM5 body does not decode; answered by name");
                let fallback = json!({});
                return Ok(rpc::xtsw_response(rpc::envelope_with(
                    schema,
                    key,
                    method,
                    Ok(fallback),
                )?));
            }
            Err(e) => {
                return Err(ApiError::invalid(
                    "body",
                    format!("the body does not decode as {key}.{method}: {e}"),
                ));
            }
        };
        let ctx = Ctx {
            caller: req.caller.clone(),
            label: format!("{key}.{method}"),
            request_id: req.request_id.to_owned(),
            lang: req.lang,
            now_ms: super::now_ms(),
            data: data()?,
        };
        let method = method.to_owned();
        let xuid = ctx.caller.xuid;
        let job = move |store: &mut Db| {
            let reply = stored(store, &ctx, how, params)?;
            rpc::envelope_with(schema, key, &method, Ok(reply))
        };
        let body = node.game.write_for(&req.caller.game, xuid, job).await?;
        return Ok(rpc::xtsw_response(body));
    }
    if let Some(r) = live::answer(node, req).await? {
        return Ok(r);
    }
    if req.host == EDS_HOST && req.path.starts_with("/media/") && req.path.ends_with("/fields") {
        return Ok(live::json_response(&json!({
            "ImpressionGuid": "00000000-0000-0000-0000-000000000000",
            "Fields": "id.name.Availabilities",
        })));
    }
    if let Some(stub) = stubs::for_host(&[], req.host) {
        return Ok(live::json_response(
            &serde_json::from_str(stub).unwrap_or_default(),
        ));
    }
    Err(not_served(req.host, None, None))
}
