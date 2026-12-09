// Ported from fi-surfaces src/game/proxy/universe/drivatars.rs at fork af6522e (OD-254 M2 S6):
// the reply builders and the upload checks are unchanged, so the bytes the game reads are
// production's (fi-node-tests/tests/drivatars.rs compares them with fi-surfaces' builders); the
// storage half is `fi_store::area::drivatars`. Profile modes, their integrity baselines and modded
// sessions are gone (DESIGN.md §5.3).
//! The drivatars of every player of the server (DESIGN.md §5.3 "Drivatars of other players";
//! production: `fi_surfaces::game::proxy::universe::drivatars` over `fi_db::drivatars`):
//! `Drivatar.SaveDrivatarInformation`, `GetDrivatarInformationForRace`, `GetDrivatarsForCache`.
//! Others get only **trained** drivatars ([`trained`]) whose owner has real progression
//! (`fi_store::area::drivatars`: an XP total above 0), and a drivatar without it is left out
//! instead of defaulted (BUG-0001). `wristbandLevel` is an **XP total** the game turns into the
//! name tag's level with its own curve (a small number shows as level 1): a real player's own XP
//! total (the caller's too; without one, its bucket's shipped value in a car, else the one nearest
//! [`DEFAULT_WRISTBAND`], [`default_wristband`]), a built-in's the value it shipped with.
//!
//! - **Save**: the upload (`info`, `curveTypes`, `segmentInformation`) is checked before it is
//!   stored, because it reaches other players' games ([`upload_of`]: every number within the
//!   bounds of [`MAX_TIME`], [`MAX_VARIANCE`], [`MAX_MEAN`], [`MAX_OTHER`]; a segment on a track
//!   the catalog does not list, or an id out of range, dropped; at most [`MAX_CURVES`] and
//!   [`MAX_SEGMENTS`] valid ones kept), [`trained`] decided, and stored in the game's own encoding
//!   (the SaveDrivatarInformation parameters, [`encode_model`]) in place of the caller's drivatar,
//!   after the request's fact, so a replayed request id writes nothing. An untrained upload is
//!   stored too: its owner's races keep training from it. The checks run before the job is
//!   queued (DESIGN.md §7.4).
//! - **Race**: up to [`MAX_FOR_RACE`] other players' drivatars for `bucketId` (above 0: the
//!   owner's most-raced garage car of that bucket; 0 or below, "any": the most-raced bucketed
//!   car; else the game's own pick), `cachedDrivatars` left out unless also in
//!   `cachedDrivatarsNewCars`, each at the **caller's** `skillSelection` (clamped to
//!   `0..=`[`MAX_SKILL_LEVEL`]); `playerData` the caller's own stored drivatar, trained or not,
//!   else the Beta's minimal one, with `UserSkillLevel` = `skillSelection` and the race's
//!   `wristbandLevel` (above).
//! - **Cache**: up to [`MAX_FOR_CACHE`] drivatars: first [`CACHE_PER_SKILL`] built-ins of each
//!   shipped skill at their own skill ([`cache_floor`]), then real ones (any bucket, `BucketId`
//!   0, at the caller's own difficulty, `assists[0].aiDiff`, clamped; [`DEFAULT_SKILL`] when it
//!   synced none), then more built-ins at random up to the asked count.
//! - Replies stay within a byte budget ([`RACE_BUDGET`], [`CACHE_BUDGET`]): the store stops at
//!   it (each drivatar counted as its stored model plus [`RACING_OVERHEAD`]) and [`race_reply`] /
//!   [`cache_reply`] check the exact encoded size; trailing drivatars are dropped, none is cut.
//! - The caller's friends (the registry's, read before the job: [`super::social::friends`]) come
//!   first with `IsFriend` true, then everyone else; the registry's banned players are never
//!   offered ([`super::social::hidden`], production's `VISIBLE`). `LiveryId` and `TuneId` are 0
//!   (the car's own paint).
//! - **Built-in drivatars** (OD-254 built-in drivatars, owner 2026-11-24; this replaces OD-130's
//!   "nothing is invented"): a race is filled after the real ones up to `numberOfDrivatars`, and
//!   the cache floored and filled (above), with the game's own offline AI models
//!   ([`builtins`]: `fi_gamedata_build::drivatars::TABLE` of the operator's game data, absent
//!   when the install had no `DefaultCache.bin`), each checked with the uploads' bounds
//!   ([`builtin_model`]; an invalid one is dropped). They never carry the shipped names or ids: a
//!   stable generated gamertag ([`builtin_gamertag`]), **`Xuid` 0** on the wire (the game shows a
//!   drivatar's name from an Xbox profile lookup keyed by XUID and the record's `GamerTag` only
//!   as a fallback; with XUID 0 it takes its offline path and shows the `GamerTag` at once,
//!   where lookups were seen to stop after a few minutes and leave built-ins blank; the cost is
//!   that the game cannot list a built-in in `cachedDrivatars`, so a grid may repeat one), the
//!   game's car pick, `IsFriend` false, and the **shipped `wristbandLevel`
//!   unchanged**. In a race they take the request's skill as real drivatars do and come from the
//!   shipped `skillSelection` (any skill beyond 0..=[`BUILTIN_MAX_SKILL`]), in a car the window
//!   nearest the caller's bucket wristband, sampled at random ([`pick_builtins`]);
//!   `cachedDrivatars` can no longer name one, so none is skipped on that account. The reserved
//!   range [`BUILTIN_XUID_BASE`]`..+`[`BUILTIN_XUIDS`] (below every online profile's) is kept
//!   only so a profile lookup of an older reply's XUID still answers the generated name
//!   ([`fallback_gamertag`]). In the cache they keep their shipped skill. A generated name
//!   equal to a real one of the same reply, or the caller's, is left out. The budgets hold:
//!   trailing built-ins that do not fit are dropped. The game replaces its own built-in set with
//!   the cache reply, so the cache is never empty while the table holds models.

use super::errors::ApiError;
use super::forza::{self, Reply, Served};
use super::local::sql_xuid;
use super::rpc::Ctx;
use super::social::Before;
use fi_gamedb::Catalog;
use fi_lobby::game::GameCaller;
use fi_store::Db;
use fi_store::area::drivatars::{self as store, Candidate, GAME_PICKS_CAR, Own, Upload, Wanted};
use fi_xtsw::{Limits, Schema, decode_params, encode_params, encode_results, ok_envelope};
use serde_json::{Map, Value as Json, json};
use std::collections::HashSet;
use std::sync::OnceLock;
use uuid::Uuid;

pub use fi_store::area::drivatars::{MAX_CURVES, MAX_MODEL_BYTES, MAX_SEGMENTS};

/// The class.
pub const CLASS: &str = "Forza.WebServices.Drivatar";
/// SaveDrivatarInformation.
pub const SAVE: &str = "SaveDrivatarInformation";
/// GetDrivatarInformationForRace.
pub const RACE: &str = "GetDrivatarInformationForRace";
/// GetDrivatarsForCache.
pub const CACHE: &str = "GetDrivatarsForCache";

/// The most drivatars of a race grid (`numberOfDrivatars` is clamped to it).
pub const MAX_FOR_RACE: usize = 64;

/// The most drivatars of one cache request: the game asks 120 and holds no more (a longer reply
/// fails to read and the game keeps no cache at all).
pub const MAX_FOR_CACHE: usize = 120;

/// The built-ins of each shipped skill (0..=[`BUILTIN_MAX_SKILL`]) every cache reply starts
/// with: the game keeps the cache on disk and races offline from its difficulty's records only.
pub const CACHE_PER_SKILL: usize = 12;

/// The smallest window of built-ins nearest the caller's wristband a race samples from (else
/// four times the room).
pub const NEAR_WINDOW: usize = 40;

/// The largest GetDrivatarInformationForRace reply, envelope included.
pub const RACE_BUDGET: usize = 512 << 10;

/// The largest GetDrivatarsForCache reply, envelope included.
pub const CACHE_BUDGET: usize = 1 << 20;

/// What a served DrivatarRacingInfo takes beyond its stored model (gamertag of up to 15
/// characters, ids, levels): an upper bound, checked against the encoder by a test.
pub const RACING_OVERHEAD: usize = 64;

/// The highest `UserSkillLevel` served for another player's drivatar.
pub const MAX_SKILL_LEVEL: i64 = 7;

/// The cache's `UserSkillLevel` when the caller never synced a difficulty (the game's default).
pub const DEFAULT_SKILL: i64 = 1;

/// The largest observation time or clock (`*Time` fields) stored, in the game's seconds.
pub const MAX_TIME: f64 = 1.0e7;

/// The largest variance (`*Variance` fields) stored.
pub const MAX_VARIANCE: f64 = 100.0;

/// The largest magnitude of a mean (`*Mean` fields) stored.
pub const MAX_MEAN: f64 = 10.0;

/// The largest magnitude of any other number of a model (the `lineSelector*` weights).
pub const MAX_OTHER: f64 = 100.0;

/// The largest `localSegmentId` stored (an assumption: no captured upload carried a segment).
pub const MAX_SEGMENT_ID: i64 = 9_999;

/// The largest `curveTypeId` stored (an assumption: no captured upload carried a curve).
pub const MAX_CURVE_TYPE: i64 = 255;

/// The observation times of a BaseDrivatarInfo.
pub const BASE_TIMES: [&str; 4] = [
    "timeRatioTime",
    "cornerCuttingTime",
    "goingWideTime",
    "goingOffTime",
];

/// DrivatarInfo's own observation times.
pub const INFO_TIMES: [&str; 4] = [
    "blockingTime",
    "sideswipeTime",
    "temperamentTime",
    "racingLineOffsetTime",
];

/// The numbers of a BaseDrivatarInfo, in the schema's order.
pub const BASE_FIELDS: [&str; 9] = [
    "timeRatioMean",
    "timeRatioVariance",
    "timeRatioTime",
    "cornerCuttingMean",
    "cornerCuttingTime",
    "goingWideMean",
    "goingWideTime",
    "goingOffMean",
    "goingOffTime",
];

/// The numbers of a DrivatarInfo besides its `base`, in the schema's order.
pub const INFO_FIELDS: [&str; 20] = [
    "blockingMean",
    "blockingTime",
    "sideswipeMean",
    "sideswipeTime",
    "temperamentMean",
    "temperamentTime",
    "lastUpdateTime",
    "lineSelectorRelativeSpeed",
    "lineSelectorTimeToCollision",
    "lineSelectorDistanceToCollision",
    "lineSelectorDistanceToGrass",
    "lineSelectorOutOfBounds",
    "lineSelectorOffTrack",
    "lineSelectorCar",
    "lineSelectorOffLine",
    "lineSelectorOutsidePass",
    "lineSelectorChangePassSides",
    "racingLineOffsetMean",
    "racingLineOffsetVariance",
    "racingLineOffsetTime",
];

/// How `(xls, class, method)` is answered; `None`: not this module's.
pub fn served(xls: bool, short: &str, method: &str) -> Option<Served> {
    match (xls, short, method) {
        (false, "Drivatar", SAVE | RACE | CACHE) => Some(Served::Store),
        _ => None,
    }
}

/// Whether one of this module's methods only reads (`super::rpc::reads`): the race and the
/// cache.
pub fn reads(method: &str) -> bool {
    matches!(method, RACE | CACHE)
}

/// Whether the method needs the caller's friends ([`super::social::friends`]): a race or a
/// cache that asks for any drivatar.
pub fn wants_friends(method: &str, params: &Json) -> bool {
    match method {
        RACE => count(params, MAX_FOR_RACE) > 0,
        CACHE => count(params, MAX_FOR_CACHE) > 0,
        _ => false,
    }
}

/// What a Drivatar method needs from outside the game store, read before its job is queued
/// (DESIGN.md §7.4): the caller's friends and the game's banned players for a race or the cache
/// ([`wants_friends`]), the checked upload for a save ([`upload_of`]).
pub fn before(
    lobby: &fi_lobby::App,
    caller: &GameCaller,
    method: &str,
    params: &Json,
) -> Result<Before, ApiError> {
    let mut out = Before::default();
    let data = super::data::GameData::of(&caller.game)?;
    if wants_friends(method, params) {
        out.friends = super::social::friends(lobby, caller)?;
        out.hidden = super::social::hidden(lobby, caller)?;
    }
    if method == SAVE {
        out.drivatar = Some(upload_of(data, params.clone()).ok_or_else(|| {
            // The checked model always encodes: this is a server bug, not the game's.
            tracing::error!("a checked drivatar model does not encode");
            ApiError::unavailable()
        })?);
    }
    Ok(out)
}

/// A stored method of this module on the job's connection, with what [`before`] read.
pub fn stored(
    store: &mut Db,
    ctx: &Ctx,
    method: &str,
    params: Json,
    before: &Before,
) -> Result<Reply, ApiError> {
    match method {
        SAVE => save(store, ctx, before.drivatar.as_ref()),
        RACE => race(store, ctx, &params, &before.friends, &before.hidden),
        CACHE => cache(store, ctx, &params, &before.friends, &before.hidden),
        _ => Err(super::not_served(
            "drivatars",
            Some("Drivatar"),
            Some(method),
        )),
    }
}

fn save(store: &mut Db, ctx: &Ctx, upload: Option<&Upload>) -> Result<Reply, ApiError> {
    let upload = upload.ok_or_else(ApiError::unavailable)?;
    // Recorded first: a replayed request id writes nothing.
    if ctx.record(store)? {
        store::save(
            store.conn(),
            sql_xuid(ctx.caller.xuid),
            upload,
            ctx.fact_id().as_bytes(),
            Some(ctx.caller.session.as_bytes()),
            ctx.now_ms,
        )?;
    }
    Ok(Ok(json!({})))
}

/// The caller's own side of a grid: its registered gamertag and its stored drivatar.
fn own_of(store: &Db, ctx: &Ctx) -> Result<(i64, String, Own), ApiError> {
    let xuid = sql_xuid(ctx.caller.xuid);
    Ok((
        xuid,
        ctx.caller.gamertag.clone(),
        store::own(store.conn(), xuid)?,
    ))
}

fn race(
    store: &mut Db,
    ctx: &Ctx,
    params: &Json,
    friends: &[i64],
    hidden: &[i64],
) -> Result<Reply, ApiError> {
    let bucket = params["bucketId"].as_i64().unwrap_or(0);
    // `useCacheOnly` (a request field FH3 added; FH2 never sends it): the game races the
    // drivatars it already holds, so none is added.
    let limit = if params["useCacheOnly"].as_bool() == Some(true) {
        0
    } else {
        count(params, MAX_FOR_RACE)
    };
    let skill_selection = params["skillSelection"].as_i64().unwrap_or(0);
    let (xuid, name, own) = own_of(store, ctx)?;
    let (schema, catalog) = (ctx.data.schema, ctx.data.catalog()?);
    let pool = ctx.data.builtins();
    // In a car (bucket above 0) the caller's wristband is its bucket's shipped value, and the
    // grid's built-ins come nearest it; Free Roam and car meets send 0: no near filter.
    let near = (bucket > 0).then(|| bucket_wristband(pool, bucket));
    let empty = race_reply(
        schema,
        player_data(
            schema,
            xuid,
            Some(&name),
            &own,
            bucket,
            skill_selection,
            // A real player's own XP total: the game shows its own level from it.
            own.wristband
                .filter(|w| *w > 0)
                .unwrap_or_else(|| near.unwrap_or_else(|| default_wristband(pool))),
        ),
        Vec::new(),
        ctx.now_ms,
    );
    let allowed = allowed_cars(catalog, params);
    // A race restricted to cars of which the catalog holds none: no other player's drivatar
    // (none could bring an allowed car, and the game's own pick might break the restriction).
    let restricted_out = allowed.as_ref().is_some_and(Vec::is_empty);
    let cars = allowed.unwrap_or_else(|| cars_for(catalog, bucket));
    let skip = skipped(params);
    let others = if restricted_out {
        Vec::new()
    } else {
        store::candidates(
            store.conn(),
            &Wanted {
                viewer: xuid,
                friends,
                cars: &cars,
                skip: &skip,
                hidden,
                limit,
                budget: RACE_BUDGET.saturating_sub(encoded_size(schema, RACE, &empty)),
                overhead: RACING_OVERHEAD,
            },
        )?
    };
    let skill = skill_level(skill_selection);
    let mut infos: Vec<Json> = others
        .iter()
        .filter_map(|c| racing_info(schema, c, bucket, skill, c.wristband))
        .collect();
    let real = infos.len();
    let taken = taken_names(&others, &name);
    let skip_set: HashSet<i64> = skip.iter().copied().collect();
    let shipped_skill = (0..=BUILTIN_MAX_SKILL)
        .contains(&skill_selection)
        .then_some(skill_selection);
    infos.extend(
        pick_builtins(
            pool,
            shipped_skill,
            near,
            limit.saturating_sub(real),
            &skip_set,
            &taken,
            random_seed(),
        )
        .into_iter()
        .map(|b| builtin_info(b, skill)),
    );
    let mut reply = empty;
    reply["drivatarInfos"] = Json::Array(fit(schema, RACE, &reply, infos, RACE_BUDGET));
    // Counts only: the reads write nothing, so this line is their trace.
    let served = reply["drivatarInfos"].as_array().map_or(0, Vec::len);
    tracing::info!(
        method = RACE,
        asked = limit,
        real,
        builtin = served.saturating_sub(real),
        served,
        "drivatars served"
    );
    Ok(Ok(reply))
}

fn cache(
    store: &mut Db,
    ctx: &Ctx,
    params: &Json,
    friends: &[i64],
    hidden: &[i64],
) -> Result<Reply, ApiError> {
    let limit = count(params, MAX_FOR_CACHE);
    let (xuid, name, own) = own_of(store, ctx)?;
    let (schema, catalog) = (ctx.data.schema, ctx.data.catalog()?);
    let pool = ctx.data.builtins();
    let seed = random_seed();
    // First a floor of shipped drivatars of every skill, at their own skill and level: the game
    // keeps the cache on disk and draws an offline race from its difficulty's records only.
    let caller_taken: HashSet<String> =
        std::iter::once(forza::game_tag(&name).to_lowercase()).collect();
    let floor = cache_floor(pool, limit, &caller_taken, seed);
    let floor_infos: Vec<Json> = floor.iter().copied().map(builtin_cache_info).collect();
    let floor_size = encoded_size(schema, CACHE, &json!({ "drivatarInfos": floor_infos }));
    let others = store::candidates(
        store.conn(),
        &Wanted {
            viewer: xuid,
            friends,
            cars: &bucketed_cars(catalog),
            skip: &[],
            hidden,
            limit: limit.saturating_sub(floor.len()),
            budget: CACHE_BUDGET.saturating_sub(floor_size),
            overhead: RACING_OVERHEAD,
        },
    )?;
    let skill = own
        .difficulty
        .map_or(DEFAULT_SKILL, |d| skill_level(i64::from(d)));
    // A floor built-in named as a real one of the reply is left out (the fill takes its place).
    let taken = taken_names(&others, &name);
    let mut infos: Vec<Json> = floor
        .iter()
        .zip(floor_infos)
        .filter(|(b, _)| !taken.contains(&builtin_gamertag(b.index).to_lowercase()))
        .map(|(_, i)| i)
        .collect();
    let kept = infos.len();
    let real_infos: Vec<Json> = others
        .iter()
        .filter_map(|c| racing_info(schema, c, 0, skill, c.wristband))
        .collect();
    let real = real_infos.len();
    infos.extend(real_infos);
    // Then more shipped ones, at random, up to the asked count.
    let used: HashSet<usize> = floor.iter().map(|b| b.index).collect();
    let rest: Vec<&Builtin> = pool
        .iter()
        .filter(|b| !used.contains(&b.index))
        .filter(|b| !taken.contains(&builtin_gamertag(b.index).to_lowercase()))
        .collect();
    let room = limit.saturating_sub(kept + real);
    infos.extend(
        sample(rest, room, mix(seed ^ 0xf111))
            .into_iter()
            .map(builtin_cache_info),
    );
    let reply = cache_reply(schema, infos);
    // Counts only: the reads write nothing, so this line is their trace.
    let served = reply["drivatarInfos"].as_array().map_or(0, Vec::len);
    tracing::info!(
        method = CACHE,
        asked = limit,
        real,
        builtin = served.saturating_sub(real),
        served,
        "drivatars served"
    );
    Ok(Ok(reply))
}

/// `numberOfDrivatars` clamped to `0..=max`.
pub fn count(params: &Json, max: usize) -> usize {
    let n = params["numberOfDrivatars"].as_i64().unwrap_or(0);
    usize::try_from(n.max(0)).unwrap_or(0).min(max)
}

/// A difficulty as another player's drivatar is served it: `0..=`[`MAX_SKILL_LEVEL`].
pub fn skill_level(difficulty: i64) -> i64 {
    difficulty.clamp(0, MAX_SKILL_LEVEL)
}

/// The garage cars a drivatar may bring to a race of `bucket`: above 0, the bucket's cars (none
/// for a bucket the catalog does not list); 0 or below ("any"), every bucketed car. One whose
/// garage holds none of them brings [`GAME_PICKS_CAR`] (the game's pick).
pub fn cars_for(catalog: &Catalog, bucket: i64) -> Vec<i64> {
    if bucket > 0 {
        catalog.bucket_cars(bucket).to_vec()
    } else {
        bucketed(catalog)
    }
}

fn bucketed(catalog: &Catalog) -> Vec<i64> {
    catalog
        .cars()
        .map(|c| c.id)
        .filter(|id| catalog.bucket_of(*id).is_some())
        .collect()
}

/// Every car of `catalog` (the session's game's) that races in a bucket: the cache's cars.
pub fn bucketed_cars(catalog: &Catalog) -> Vec<i64> {
    bucketed(catalog)
}

/// The XUIDs a race leaves out, at most [`store::MAX_SKIPPED`] (the store honours no more):
/// first `cachedDrivatars` (the game already holds them and their car) unless in
/// `cachedDrivatarsNewCars` (FH2's) or `fetchCarsForCachedDrivatars` is true (FH3's: it asks
/// their cars again, so they may come back), then `xuidsToExclude` (a request field FH3 added;
/// at most [`store::MAX_SKIPPED`] read), so a long exclusion list never pushes a cached one out.
pub fn skipped(params: &Json) -> Vec<i64> {
    let ids = |k: &str, max: usize| {
        params[k]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(Json::as_u64)
                    .take(max)
                    .collect::<Vec<u64>>()
            })
            .unwrap_or_default()
    };
    let new_cars: HashSet<u64> = ids("cachedDrivatarsNewCars", usize::MAX)
        .into_iter()
        .collect();
    let refetch = params["fetchCarsForCachedDrivatars"].as_bool() == Some(true);
    let cached = ids("cachedDrivatars", usize::MAX)
        .into_iter()
        .filter(|x| !refetch && !new_cars.contains(x));
    cached
        .chain(ids("xuidsToExclude", store::MAX_SKIPPED))
        .filter_map(|x| i64::try_from(x).ok())
        .take(store::MAX_SKIPPED)
        .collect()
}

/// The most `allowedCars` read of one race request.
pub const MAX_ALLOWED_CARS: usize = 4096;

/// The cars a race allows when the request lists them (`allowedCars`, a request field FH3 added
/// in place of FH2's `bucketId`): those of the session's catalog, at most [`MAX_ALLOWED_CARS`]
/// read; `None` when the request lists none (the bucket decides). An empty list back means the
/// request listed cars of which the catalog holds none: the race then serves no other player's
/// drivatar.
pub fn allowed_cars(catalog: &Catalog, params: &Json) -> Option<Vec<i64>> {
    let listed = params["allowedCars"].as_array().filter(|a| !a.is_empty())?;
    let mut cars: Vec<i64> = listed
        .iter()
        .take(MAX_ALLOWED_CARS)
        .filter_map(Json::as_i64)
        .filter(|id| catalog.car(*id).is_some())
        .collect();
    cars.sort_unstable();
    cars.dedup();
    Some(cars)
}

fn positive(v: &Json) -> bool {
    v.as_f64().is_some_and(|x| x.is_finite() && x > 0.0)
}

fn base_trained(base: &Json) -> bool {
    BASE_TIMES.iter().any(|k| positive(&base[*k]))
}

/// Whether a drivatar holds trained data: any observation time above 0, of the model
/// (`info.base`'s [`BASE_TIMES`], `info`'s [`INFO_TIMES`]) or of any curve or segment (their
/// `base`'s). The game's defaults and `lastUpdateTime` (a clock) say nothing about training.
pub fn trained(info: &Json, curves: &[Json], segments: &[Json]) -> bool {
    base_trained(&info["base"])
        || INFO_TIMES.iter().any(|k| positive(&info[*k]))
        || curves
            .iter()
            .chain(segments)
            .any(|e| base_trained(&e["base"]))
}

/// One number of a model within its field's bounds: a `*Time` within `0..=`[`MAX_TIME`], a
/// `*Variance` within `0..=`[`MAX_VARIANCE`], a `*Mean` within ±[`MAX_MEAN`], anything else
/// within ±[`MAX_OTHER`]; absent or non-finite: 0.
pub fn bounded_number(field: &str, v: &Json) -> f64 {
    let x = v.as_f64().filter(|x| x.is_finite()).unwrap_or(0.0);
    let (low, high) = if field.ends_with("Time") {
        (0.0, MAX_TIME)
    } else if field.ends_with("Variance") {
        (0.0, MAX_VARIANCE)
    } else if field.ends_with("Mean") {
        (-MAX_MEAN, MAX_MEAN)
    } else {
        (-MAX_OTHER, MAX_OTHER)
    };
    x.clamp(low, high)
}

fn numbers(fields: &[&str], v: &Json) -> Map<String, Json> {
    fields
        .iter()
        .map(|k| ((*k).to_owned(), json!(bounded_number(k, &v[*k]))))
        .collect()
}

/// A BaseDrivatarInfo with exactly its schema fields, each bounded.
fn checked_base(v: &Json) -> Json {
    Json::Object(numbers(&BASE_FIELDS, v))
}

/// A DrivatarInfo with exactly its schema fields, each bounded.
pub fn checked_info(v: &Json) -> Json {
    let mut out = numbers(&INFO_FIELDS, v);
    out.insert("base".into(), checked_base(&v["base"]));
    Json::Object(out)
}

/// An integer id within `0..=max`, else `None`.
fn id(v: &Json, max: i64) -> Option<i64> {
    v.as_i64().filter(|n| (0..=max).contains(n))
}

/// A SegmentInfo as stored: on a track of the catalog, `localSegmentId` within
/// `0..=`[`MAX_SEGMENT_ID`], its `base` bounded; else `None` (dropped).
pub fn checked_segment(catalog: &Catalog, v: &Json) -> Option<Json> {
    let track = v["trackId"]
        .as_i64()
        .filter(|t| catalog.track(*t).is_some())?;
    let segment = id(&v["localSegmentId"], MAX_SEGMENT_ID)?;
    Some(json!({"base": checked_base(&v["base"]), "localSegmentId": segment, "trackId": track}))
}

/// A CurveInfo as stored: `curveTypeId` within `0..=`[`MAX_CURVE_TYPE`], its `base` bounded;
/// else `None` (dropped).
pub fn checked_curve(v: &Json) -> Option<Json> {
    let curve = id(&v["curveTypeId"], MAX_CURVE_TYPE)?;
    Some(json!({"base": checked_base(&v["base"]), "curveTypeId": curve}))
}

fn list(v: Option<Json>) -> Vec<Json> {
    match v {
        Some(Json::Array(items)) => items,
        _ => Vec::new(),
    }
}

/// A drivatar model as the replies use it (DrivatarInfo, CurveInfo and SegmentInfo lists).
#[derive(Clone, Debug, PartialEq)]
pub struct Model {
    /// DrivatarInfo.
    pub info: Json,
    /// CurveInfo list.
    pub curves: Json,
    /// SegmentInfo list.
    pub segments: Json,
}

/// A model in the game's encoding, as stored: the SaveDrivatarInformation parameters it came in.
pub fn encode_model(schema: &Schema, m: &Model) -> Option<Vec<u8>> {
    let params = json!({"info": m.info, "curveTypes": m.curves, "segmentInformation": m.segments});
    encode_params(schema, CLASS, SAVE, &params).ok()
}

/// A stored model back; `None` when the bytes do not decode (the drivatar is then left out).
pub fn decode_model(schema: &Schema, bytes: &[u8]) -> Option<Model> {
    let mut p = decode_params(schema, CLASS, SAVE, bytes).ok()?.into_json();
    Some(Model {
        info: p["info"].take(),
        curves: p["curveTypes"].take(),
        segments: p["segmentInformation"].take(),
    })
}

/// A SaveDrivatarInformation as stored (see the module): the model checked against the bounds,
/// invalid curves and segments dropped, the first valid [`MAX_CURVES`] and [`MAX_SEGMENTS`]
/// kept, whether it is [`trained`], and the game's encoding of it; `None` only if that encoding
/// fails (a server bug).
pub fn upload_of(data: &super::data::GameData, params: Json) -> Option<Upload> {
    let mut p = match params {
        Json::Object(map) => map,
        _ => Map::new(),
    };
    let info = checked_info(&p.remove("info").unwrap_or(Json::Null));
    let catalog = data.catalog().ok()?;
    let sent_curves = list(p.remove("curveTypes"));
    let sent_segments = list(p.remove("segmentInformation"));
    let valid_curves: Vec<Json> = sent_curves.iter().filter_map(checked_curve).collect();
    let valid_segments: Vec<Json> = sent_segments
        .iter()
        .filter_map(|s| checked_segment(catalog, s))
        .collect();
    let dropped = (
        sent_curves.len() - valid_curves.len(),
        sent_segments.len() - valid_segments.len(),
    );
    if dropped != (0, 0) {
        // Counts only: the bounds of ids are assumptions until a device shows the game's.
        tracing::debug!(
            dropped_curves = dropped.0,
            dropped_segments = dropped.1,
            "drivatar upload: invalid curves or segments left out"
        );
    }
    let curves: Vec<Json> = valid_curves.into_iter().take(MAX_CURVES).collect();
    let segments: Vec<Json> = valid_segments.into_iter().take(MAX_SEGMENTS).collect();
    let trained = trained(&info, &curves, &segments);
    let model = encode_model(
        data.schema,
        &Model {
            info,
            curves: Json::Array(curves),
            segments: Json::Array(segments),
        },
    )?;
    Some(Upload { model, trained })
}

fn bounded(list: &Json, max: usize) -> Json {
    Json::Array(
        list.as_array()
            .map(|a| a.iter().take(max).cloned().collect())
            .unwrap_or_default(),
    )
}

/// The `wristbandLevel` served when the game data lists no built-in drivatar: about a
/// Lamborghini Huracan's value, as the reference server's default. The field is a car value the
/// game turns into the name tag's level with its own curve (a small number shows as level 1).
pub const DEFAULT_WRISTBAND: u32 = 240_000;

/// The distinct shipped `wristbandLevel`s of `pool`, ascending (25 in the game's table).
pub fn wristbands(pool: &[Builtin]) -> Vec<u32> {
    let mut w: Vec<u32> = pool.iter().map(|b| b.wristband).collect();
    w.sort_unstable();
    w.dedup();
    w
}

/// The caller's `wristbandLevel` in a race of car-value `bucket` (above 0: the car it drives
/// now): the bucket-th of the ascending shipped values ([`wristbands`]), the index clamped to the
/// list; [`DEFAULT_WRISTBAND`] without built-ins.
pub fn bucket_wristband(pool: &[Builtin], bucket: i64) -> u32 {
    let w = wristbands(pool);
    let last = w.len().saturating_sub(1);
    let at = usize::try_from(bucket.max(0))
        .unwrap_or(usize::MAX)
        .min(last);
    w.get(at).copied().unwrap_or(DEFAULT_WRISTBAND)
}

/// The caller's `wristbandLevel` out of a car (bucket 0): the shipped value nearest
/// [`DEFAULT_WRISTBAND`] (the reference server's new player, made from that template), or the
/// default without built-ins.
pub fn default_wristband(pool: &[Builtin]) -> u32 {
    wristbands(pool)
        .into_iter()
        .min_by_key(|w| w.abs_diff(DEFAULT_WRISTBAND))
        .unwrap_or(DEFAULT_WRISTBAND)
}

/// A DrivatarRacingInfo.
#[allow(clippy::too_many_arguments)]
fn info(
    gamertag: String,
    friend: bool,
    xuid: i64,
    car: i64,
    bucket: i64,
    model: &Model,
    skill: i64,
    level: u32,
) -> Json {
    json!({
        "GamerTag": gamertag,
        "IsFriend": friend,
        "Xuid": xuid,
        "CarId": car,
        // The car's own paint and tune.
        "LiveryId": 0,
        "TuneId": 0,
        // The game's pick goes with BucketId 0, as in its shipped cache.
        "BucketId": if car == GAME_PICKS_CAR { 0 } else { bucket.max(0) },
        "Segments": bounded(&model.segments, MAX_SEGMENTS),
        "Curves": bounded(&model.curves, MAX_CURVES),
        "UserInfo": model.info,
        "UserSkillLevel": skill,
        "wristbandLevel": level,
    })
}

/// Another player's drivatar in a race of `bucket` (0 for the cache) at `skill` (the caller's
/// difficulty, already within `0..=`[`MAX_SKILL_LEVEL`]) and `wristband` (its owner's XP total);
/// `None` when its stored model does not decode.
pub fn racing_info(
    schema: &Schema,
    c: &Candidate,
    bucket: i64,
    skill: i64,
    wristband: u32,
) -> Option<Json> {
    let Some(model) = decode_model(schema, &c.model) else {
        tracing::warn!("a stored drivatar model does not decode");
        return None;
    };
    Some(info(
        forza::game_tag(&c.name),
        c.friend,
        c.xuid,
        c.car_id,
        bucket,
        &model,
        skill,
        wristband,
    ))
}

/// The race's `playerData`: the caller's own drivatar with no car (as the Beta's); without a
/// stored drivatar (or one that does not decode), the Beta's minimal `{GamerTag, Xuid,
/// UserSkillLevel}`. Either way `UserSkillLevel` = `skillSelection` and `wristbandLevel` =
/// `wristband` (the race's: [`bucket_wristband`] in a car, else [`default_wristband`]). `name`
/// `None`: a generated gamertag.
pub fn player_data(
    schema: &Schema,
    xuid: i64,
    name: Option<&str>,
    own: &Own,
    bucket: i64,
    skill_selection: i64,
    wristband: u32,
) -> Json {
    let gamertag = match name {
        Some(name) => forza::game_tag(name),
        None => fallback_gamertag(u64::try_from(xuid).unwrap_or(0)),
    };
    match own.model.as_deref().and_then(|m| decode_model(schema, m)) {
        Some(model) => info(
            gamertag,
            false,
            xuid,
            0,
            bucket,
            &model,
            skill_selection,
            wristband,
        ),
        None => json!({
            "GamerTag": gamertag,
            "Xuid": xuid,
            "UserSkillLevel": skill_selection,
            "wristbandLevel": wristband,
        }),
    }
}

/// `currentTime` as the game's reader parses it (`YYYY-MM-DDTHH:MM:SS.mmmZ`).
pub fn current_time(millis: i64) -> String {
    fi_protocol::instant::format_unix_ms(millis)
        .and_then(|t| t.get(..23).map(|t| format!("{t}Z")))
        .filter(|t| fi_xtsw::valid_datetime(t))
        .unwrap_or_else(|| fi_xtsw::DEFAULT_DATETIME.to_owned())
}

/// The size of `reply` as answered (envelope included); `usize::MAX` if it does not encode.
fn encoded_size(schema: &Schema, method: &str, reply: &Json) -> usize {
    encode_results(schema, CLASS, method, reply).map_or(usize::MAX, |b| ok_envelope(&b).len())
}

/// The leading `infos` whose reply, `empty` (the reply without them) plus each one's encoded
/// DrivatarRacingInfo and the envelope, stays within `budget` bytes. The xtsw encoding is
/// positional with a fixed-width count, so the reply's size is exactly that sum. An info that
/// does not encode is left out.
fn fit(schema: &Schema, method: &str, empty: &Json, infos: Vec<Json>, budget: usize) -> Vec<Json> {
    let mut used = encoded_size(schema, method, empty);
    let mut out = Vec::with_capacity(infos.len());
    for mut info in infos {
        spell_wristband(schema, &mut info);
        let Ok(bytes) = schema.encode("DrivatarRacingInfo", &info, &Limits::RESULTS) else {
            continue;
        };
        if used.saturating_add(bytes.len()) > budget {
            break;
        }
        used += bytes.len();
        out.push(info);
    }
    out
}

/// How the schema's DrivatarRacingInfo spells the record's `wristbandLevel` (FH3's schema says
/// `WristbandLevel`); the schema decides, the builders write FH2's spelling.
pub fn wristband_key(schema: &Schema) -> Option<&str> {
    schema
        .type_def("DrivatarRacingInfo")?
        .fields
        .iter()
        .map(|f| f.name.as_str())
        .find(|n| n.eq_ignore_ascii_case(WRISTBAND))
}

/// FH2's spelling of the field, the one [`info`] writes.
const WRISTBAND: &str = "wristbandLevel";

/// Renames `info`'s [`WRISTBAND`] to the schema's spelling ([`wristband_key`]); unchanged when
/// the schema spells it as FH2 does or has no such field.
fn spell_wristband(schema: &Schema, info: &mut Json) {
    let Some(key) = wristband_key(schema).filter(|k| *k != WRISTBAND) else {
        return;
    };
    if let Some(map) = info.as_object_mut()
        && let Some(v) = map.remove(WRISTBAND)
    {
        map.insert(key.to_owned(), v);
    }
}

/// GetDrivatarInformationForRace, within [`RACE_BUDGET`].
pub fn race_reply(schema: &Schema, mut player: Json, infos: Vec<Json>, now_millis: i64) -> Json {
    spell_wristband(schema, &mut player);
    let mut reply = json!({
        "playerData": player,
        "drivatarInfos": [],
        "currentTime": current_time(now_millis),
    });
    reply["drivatarInfos"] = Json::Array(fit(schema, RACE, &reply, infos, RACE_BUDGET));
    reply
}

/// GetDrivatarsForCache, within [`CACHE_BUDGET`].
pub fn cache_reply(schema: &Schema, infos: Vec<Json>) -> Json {
    let empty = json!({ "drivatarInfos": [] });
    json!({ "drivatarInfos": fit(schema, CACHE, &empty, infos, CACHE_BUDGET) })
}

/// The first XUID of the built-in drivatars (OD-254 built-in drivatars): `0x0008_D000_0000_0000`,
/// below every online profile's ([`fi_domain::xuid::BETA_FLOOR`], which `fi_domain::Xuid`
/// refuses at or under, so no registration can ever hold one) and below Xbox Live's `0x0009…`
/// range. Record `i` of the table is `BUILTIN_XUID_BASE + i`.
pub const BUILTIN_XUID_BASE: u64 = 0x0008_D000_0000_0000;

/// The `Xuid` a built-in drivatar carries on the wire: 0, the game's offline path (see
/// [`builtin_info`]).
pub const BUILTIN_WIRE_XUID: i64 = 0;

/// The size of the built-in drivatars' XUID range (more than the table ever lists).
pub const BUILTIN_XUIDS: u64 = 0x1_0000;

/// The highest skill a built-in model was shipped with (25 models each of 0..=4).
pub const BUILTIN_MAX_SKILL: i64 = 4;

/// The most models read from the built-in table.
pub const MAX_BUILTINS: usize = 1024;

/// One built-in drivatar: its position in the table (its name and XUID derive from it), its
/// shipped skill and `wristbandLevel`, and its checked model.
#[derive(Clone, Debug, PartialEq)]
pub struct Builtin {
    /// The record's position in the table.
    pub index: usize,
    /// Its shipped `UserSkillLevel`.
    pub skill: i64,
    /// Its shipped `wristbandLevel` (a car value; the game shows it as the name tag's level).
    pub wristband: u32,
    /// Its model, as the uploads' checks keep it.
    pub model: Model,
}

/// Whether every number of `v` named in `fields` is finite and within its field's bounds
/// ([`bounded_number`]), so checking it changes nothing.
fn numbers_in_bounds(fields: &[&str], v: &Json) -> bool {
    fields.iter().all(|k| {
        v[*k]
            .as_f64()
            .is_some_and(|x| x.is_finite() && bounded_number(k, &v[*k]) == x)
    })
}

/// A built-in model checked as an upload is ([`upload_of`]'s bounds, ids and catalog tracks,
/// [`MAX_CURVES`], [`MAX_SEGMENTS`], [`MAX_MODEL_BYTES`] encoded): `None` (dropped) when any
/// part would be clamped or dropped, so a served model is exactly the shipped one.
pub fn builtin_model(schema: &Schema, catalog: &Catalog, entry: &Json) -> Option<Model> {
    let info = &entry["info"];
    let curves = entry["curveTypes"].as_array()?;
    let segments = entry["segmentInformation"].as_array()?;
    if !numbers_in_bounds(&INFO_FIELDS, info)
        || !numbers_in_bounds(&BASE_FIELDS, &info["base"])
        || curves.len() > MAX_CURVES
        || segments.len() > MAX_SEGMENTS
    {
        return None;
    }
    let curves = curves
        .iter()
        .map(|c| numbers_in_bounds(&BASE_FIELDS, &c["base"]).then(|| checked_curve(c))?)
        .collect::<Option<Vec<_>>>()?;
    let segments = segments
        .iter()
        .map(|s| {
            numbers_in_bounds(&BASE_FIELDS, &s["base"]).then(|| checked_segment(catalog, s))?
        })
        .collect::<Option<Vec<_>>>()?;
    let model = Model {
        info: checked_info(info),
        curves: Json::Array(curves),
        segments: Json::Array(segments),
    };
    let bytes = encode_model(schema, &model)?;
    (bytes.len() <= MAX_MODEL_BYTES).then_some(model)
}

/// The built-in table's text as served: every valid model ([`builtin_model`]) with its position,
/// shipped skill and `wristbandLevel` (an entry without one, from an older builder, is left
/// out), at most [`MAX_BUILTINS`]; `Err` when the text is not the table.
pub fn parse_builtins(
    schema: &Schema,
    catalog: &Catalog,
    text: &str,
) -> Result<Vec<Builtin>, String> {
    let v: Json = serde_json::from_str(text).map_err(|e| format!("is not JSON: {e}"))?;
    let list = v["drivatars"]
        .as_array()
        .ok_or("holds no \"drivatars\" list")?;
    Ok(list
        .iter()
        .take(MAX_BUILTINS)
        .enumerate()
        .filter_map(|(index, e)| {
            let skill = e["skill"].as_i64()?;
            let wristband = e["wristbandLevel"]
                .as_u64()
                .and_then(|w| u32::try_from(w).ok())?;
            Some(Builtin {
                index,
                skill,
                wristband,
                model: builtin_model(schema, catalog, e)?,
            })
        })
        .collect())
}

/// FH2's built-in drivatars (the process's game data, FH2's: its table, schema and catalog;
/// [`super::data::GameData::builtins`] hands them to FH2's sessions), read once: none when the
/// folder lists no [`fi_gamedata_build::drivatars::TABLE`] (an install without
/// `DefaultCache.bin`) or it does not read (a warning).
pub fn builtins() -> &'static [Builtin] {
    static BUILTINS: OnceLock<Vec<Builtin>> = OnceLock::new();
    BUILTINS.get_or_init(|| {
        let Ok(dir) = fi_gamedata::dir() else {
            return Vec::new();
        };
        let fh2 = super::data::GameData::fh2();
        let Ok(catalog) = fh2.catalog() else {
            return Vec::new();
        };
        builtins_in(
            dir,
            fi_gamedata_build::drivatars::TABLE,
            fh2.schema,
            catalog,
        )
    })
}

/// A game's built-in drivatars from its own game data folder `dir`: the table `name` read with
/// that game's `schema` and `catalog` (a segment is kept only on a track of the game's own
/// catalog); none when the folder does not list the table or it does not read (a warning).
pub fn builtins_in(
    dir: &fi_gamedata::Dir,
    name: &str,
    schema: &Schema,
    catalog: &Catalog,
) -> Vec<Builtin> {
    if !dir.names().any(|n| n == name) {
        return Vec::new();
    }
    let parsed = dir
        .read(name)
        .map_err(|e| e.to_string())
        .and_then(|t| parse_builtins(schema, catalog, &t));
    match parsed {
        Ok(list) => {
            tracing::info!(
                table = name,
                valid = list.len(),
                "built-in drivatars loaded"
            );
            list
        }
        Err(e) => {
            tracing::warn!(table = name, error = %e, "built-in drivatars left out");
            Vec::new()
        }
    }
}

/// splitmix64: the stable mix of a record's index, and the request's random stream.
fn mix(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9e37_79b9_7f4a_7c15);
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^ (x >> 31)
}

const BUILTIN_FIRST: [&str; 30] = [
    "Swift", "Rapid", "Silent", "Brave", "Crimson", "Golden", "Iron", "Lucky", "Wild", "Neon",
    "Rusty", "Sunny", "Cosmic", "Frozen", "Turbo", "Smooth", "Fierce", "Mellow", "Dusty",
    "Electric", "Hidden", "Noble", "Quick", "Stormy", "Velvet", "Amber", "Bold", "Clever",
    "Daring", "Misty",
];

const BUILTIN_SECOND: [&str; 30] = [
    "Falcon", "Comet", "Badger", "Otter", "Raven", "Tiger", "Piston", "Rocket", "Lynx", "Mustang",
    "Cobra", "Bison", "Panda", "Hornet", "Gecko", "Viper", "Pelican", "Marlin", "Wolf", "Drifter",
    "Rider", "Sparrow", "Ember", "Phoenix", "Bandit", "Fox", "Heron", "Jaguar", "Kestrel", "Orca",
];

/// The generated gamertag of the table's record `index`: an adjective, a noun and a number, at
/// most 15 characters (the number shortened, then dropped, when the words are long). The
/// (adjective, noun) pair is distinct for each of the first 900 indices (a stride coprime with
/// 900 walks every pair once), so the names are too.
pub fn builtin_gamertag(index: usize) -> String {
    let pairs = BUILTIN_FIRST.len() * BUILTIN_SECOND.len();
    let slot = (index % pairs) * 7 % pairs;
    let first = BUILTIN_FIRST[slot % BUILTIN_FIRST.len()];
    let second = BUILTIN_SECOND[slot / BUILTIN_FIRST.len()];
    let n = 10 + mix(index as u64) % 90;
    let mut tag = format!("{first}{second}{n}");
    if tag.chars().count() > 15 {
        tag = format!("{first}{second}{}", n % 10);
    }
    if tag.chars().count() > 15 {
        tag = format!("{first}{second}");
    }
    forza::game_tag(&tag)
}

/// The XUID of the table's record `index` ([`BUILTIN_XUID_BASE`]).
pub fn builtin_xuid(index: usize) -> i64 {
    let x = BUILTIN_XUID_BASE + (index as u64 % BUILTIN_XUIDS);
    sql_xuid(x)
}

/// Whether a XUID is a built-in drivatar's ([`BUILTIN_XUID_BASE`]).
pub fn is_builtin_xuid(xuid: u64) -> bool {
    (BUILTIN_XUID_BASE..BUILTIN_XUID_BASE + BUILTIN_XUIDS).contains(&xuid)
}

/// The gamertag of a built-in drivatar's XUID (the name its cache reply shows), `None` for any
/// other XUID.
pub fn builtin_name(xuid: u64) -> Option<String> {
    is_builtin_xuid(xuid)
        .then(|| builtin_gamertag(usize::try_from(xuid - BUILTIN_XUID_BASE).unwrap_or(0)))
}

/// The name shown for a XUID with no recorded gamertag: a built-in drivatar's own, else a
/// generated one.
pub fn fallback_gamertag(xuid: u64) -> String {
    builtin_name(xuid).unwrap_or_else(|| forza::generated_gamertag(xuid))
}

/// A request's random seed.
fn random_seed() -> u64 {
    let b = Uuid::new_v4().into_bytes();
    u64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]])
}

/// Up to `n` of `items` at random (`seed`), in a random order (a partial Fisher-Yates shuffle).
pub fn sample<T>(mut items: Vec<T>, n: usize, seed: u64) -> Vec<T> {
    let mut state = seed;
    let n = n.min(items.len());
    for i in 0..n {
        state = mix(state);
        let left = (items.len() - i) as u64;
        let j = i + usize::try_from(state % left).unwrap_or(0);
        items.swap(i, j);
    }
    items.truncate(n);
    items
}

/// Up to `n` of `pool` for a race (the reference server's `Pool`): none whose XUID is in `skip`
/// or whose name (case-insensitive) is in `taken`; with `skill` (a shipped one, 0..=
/// [`BUILTIN_MAX_SKILL`]) only those of the shipped skill nearest it, else any; with `near` (the
/// caller's wristband in a car) the window of the max(4n, [`NEAR_WINDOW`]) whose shipped
/// `wristbandLevel` is nearest it (ties in table order); then a random sample of the window
/// (`seed`), in a random order.
pub fn pick_builtins<'a>(
    pool: &'a [Builtin],
    skill: Option<i64>,
    near: Option<u32>,
    n: usize,
    skip: &HashSet<i64>,
    taken: &HashSet<String>,
    seed: u64,
) -> Vec<&'a Builtin> {
    if n == 0 {
        return Vec::new();
    }
    let mut list: Vec<&Builtin> = pool
        .iter()
        .filter(|b| !skip.contains(&builtin_xuid(b.index)))
        .filter(|b| !taken.contains(&builtin_gamertag(b.index).to_lowercase()))
        .collect();
    if let Some(skill) = skill
        && let Some(best) = list.iter().map(|b| (b.skill - skill).abs()).min()
    {
        list.retain(|b| (b.skill - skill).abs() == best);
    }
    if let Some(near) = near {
        list.sort_by_key(|b| b.wristband.abs_diff(near));
        list.truncate(n.saturating_mul(4).max(NEAR_WINDOW));
    }
    sample(list, n, seed)
}

/// The cache's floor (the reference server's `ForCache`): up to [`CACHE_PER_SKILL`] of each
/// shipped skill 0..=[`BUILTIN_MAX_SKILL`] at random (`seed`), skill by skill, none named in
/// `taken`, at most `limit` in all.
pub fn cache_floor<'a>(
    pool: &'a [Builtin],
    limit: usize,
    taken: &HashSet<String>,
    seed: u64,
) -> Vec<&'a Builtin> {
    let mut out = Vec::new();
    for skill in 0..=BUILTIN_MAX_SKILL {
        let of_skill: Vec<&Builtin> = pool
            .iter()
            .filter(|b| b.skill == skill)
            .filter(|b| !taken.contains(&builtin_gamertag(b.index).to_lowercase()))
            .collect();
        out.extend(sample(
            of_skill,
            CACHE_PER_SKILL,
            mix(seed ^ skill.unsigned_abs()),
        ));
    }
    out.truncate(limit);
    out
}

/// The lowercase names a built-in of a reply may not take: the real ones' and the caller's.
fn taken_names(others: &[Candidate], caller: &str) -> HashSet<String> {
    others
        .iter()
        .map(|c| forza::game_tag(&c.name).to_lowercase())
        .chain(std::iter::once(forza::game_tag(caller).to_lowercase()))
        .collect()
}

/// A built-in drivatar as served ([`info`]): its generated name and `Xuid` 0 (the game then
/// shows the record's `GamerTag` without a profile lookup; it cannot list the drivatar in
/// `cachedDrivatars`, so a grid may repeat one), not a friend, the game's car pick, `skill`, and its shipped `wristbandLevel` unchanged.
pub fn builtin_info(b: &Builtin, skill: i64) -> Json {
    info(
        builtin_gamertag(b.index),
        false,
        BUILTIN_WIRE_XUID,
        GAME_PICKS_CAR,
        0,
        &b.model,
        skill,
        b.wristband,
    )
}

/// A built-in of the cache: [`builtin_info`] at its own shipped skill.
pub fn builtin_cache_info(b: &Builtin) -> Json {
    builtin_info(b, skill_level(b.skill))
}
