//! The car liveries on the game store, every player's (production:
//! `fi_surfaces::game::proxy::liveries` over `fi_db::liveries`; SERVER.md §9):
//!
//! - **UpdateLivery**: checked off the writer ([`check_design`], [`super::rpc`]):
//!   `fi_peerdata::livery_upload` (production's `UpdateLivery` validation, the game's chunked zlib
//!   container only, walked complete), a car the game can name ([`livery_car_ok`]), the name cut
//!   to [`MAX_NAME_CHARS`] and the design's SHA-256. No bytes: acknowledged, nothing kept. A
//!   refusal is answered as production answers a blocked upload: acknowledged and not stored, so
//!   the `CreateVersionedLivery` that follows finds no design and answers Xls error 1 (the game
//!   keeps no id on the car). The same answer past the player's byte quota
//!   (`fi_store::area::liveries::MAX_PLAYER_BYTES`, production's account quota) and past the
//!   server's soft limit on `game.sqlite` (`super::storefront::game_soft_limit`). A kept design is
//!   the caller's draft of its `(name, carId)`, its bytes one `livery_blob` row by SHA-256 with
//!   the rules version it passed; the player keeps its newest
//!   `fi_store::area::liveries::MAX_DRAFTS` drafts.
//! - **CreateVersionedLivery**: the caller's draft becomes a livery whose id is minted at random
//!   ([`mint_livery_id`], DESIGN A18: a foreign id a save brings is a miss, never another
//!   player's design) and never reused; a replay (the same fact id) answers the id it minted. Its
//!   `LiveryThumbnail` is kept as the server's re-encode (`fi_peerdata::livery_thumbnail`) when
//!   it passes, within 64 KiB of input. No draft: Xls error 1. Past
//!   `fi_store::area::liveries::MAX_PER_PLAYER` visible liveries the player's oldest one no
//!   shared file names is taken off (row kept, design dropped), as production drops its oldest.
//! - **RemoveReferenceToVersionedLivery**: the caller's own livery of that id is taken off (its
//!   row stays with `hidden_at` and no design, so the id is never minted again), unless a
//!   storefront file shares it (production's `remove_unshared_in`).
//! - **RetrieveVersionedLiveryById** ([`retrieve`]): any visible player's livery of the server
//!   by id ("each sees the other's livery"; a banned player's only to itself, production's
//!   `VISIBLE`); unknown, removed, or a design kept under older rules that the current
//!   `fi_peerdata` refuses: Xls error 1 (existence never leaks). The rows are read in a read job;
//!   the re-check and the thumbnail's re-encode run off the store's threads (DESIGN.md §7.4).
//!   Without its thumbnail (`returnThumbnail` false) it is the Storefront's download and counts
//!   one download of the file sharing it (FH2-S17, once per player, never the owner's) in a write
//!   job after that ([`reads`]).
//!
//! **Thumbnails served**: `liveryThumbnail` is the server's re-encode of the livery's share
//! preview or kept `CreateVersionedLivery` thumbnail ([`thumbnail_of`], `fi_peerdata`'s
//! pipeline), never the sender's bytes; `liveryThumbnailSmall` is `""` (no source has one).

use super::errors::ApiError;
use super::forza::{self, Reply, XlsError};
use super::local::sql_xuid;
use super::rpc::Ctx;
use super::storefront::{self as sf, Checked};
use fi_gamedb::{Catalog, gates};
use fi_store::Db;
use fi_store::area::liveries as area;
use rusqlite::{OptionalExtension, params};
use serde_json::{Value as Json, json};

/// The largest thumbnail input kept (hex is twice as long).
pub const MAX_THUMBNAIL: usize = 64 * 1024;

/// The longest design name kept (production's `fi_db::liveries::MAX_NAME_CHARS`).
pub const MAX_NAME_CHARS: usize = 64;

/// The top of the server's livery id space (production's `SERVER_ID_MASK`).
pub const SERVER_ID_MASK: i64 = 0x3FFF_FFFF_FFFF_FFFF;

/// Whether `(xls, short, method)` is one of the four stored methods.
pub fn is_livery(xls: bool, short: &str, method: &str) -> bool {
    matches!(
        (xls, short, method),
        (false, "OnlineProfile", "UpdateLivery")
            | (
                false,
                "ContentVersioning",
                "CreateVersionedLivery"
                    | "RemoveReferenceToVersionedLivery"
                    | "RetrieveVersionedLiveryById"
            )
    )
}

/// The curated Storefront lists, empty (production's `curated`).
pub fn curated(xls: bool, short: &str, method: &str) -> Option<Json> {
    match (xls, short, method) {
        (false, "Storefront", "GetLiveriesForDrivatar") => Some(json!({ "drivatarLiveries": [] })),
        (false, "Storefront", "GetFeaturedLiveriesForRandomCars") => {
            Some(json!({ "liveryData": [] }))
        }
        _ => None,
    }
}

/// Xls error 1 "no such livery".
pub fn no_such_livery() -> XlsError {
    XlsError {
        code: 1,
        message: "no such livery",
    }
}

/// A car id a livery may carry (T-S2.md §8.12): a `Data_Car.Id` of the catalog (known car packs'
/// cars included), inside i16 (the Storefront's `Ordinal`), and not 1215 (`NUL_Car_00`, which the
/// game always names "DLC Car"). Any other id is refused.
pub fn livery_car_ok(catalog: &Catalog, car: i64) -> bool {
    i16::try_from(car).is_ok() && car != gates::PLACEHOLDER_CAR && catalog.car(car).is_some()
}

/// A design `UpdateLivery` keeps, checked off the writer ([`check_design`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Design {
    /// The name, cut to [`MAX_NAME_CHARS`].
    pub name: String,
    /// The car ([`livery_car_ok`]).
    pub car_id: i32,
    /// The design's own layer count.
    pub number_of_layers: i16,
    /// The container as sent.
    pub data: Vec<u8>,
    /// Its SHA-256.
    pub sha256: [u8; 32],
}

/// `UpdateLivery`'s whole check (bounded: one container walk, one hash): `Ok(None)` no bytes,
/// `Err` a refusal ([`stored`] answers it as a blocked upload).
pub fn check_design(
    data: &super::data::GameData,
    params: &Json,
) -> Result<Option<Design>, fi_peerdata::Refusal> {
    let Some(up) = fi_peerdata::livery_upload(params)? else {
        return Ok(None);
    };
    let Ok(catalog) = data.catalog() else {
        return Err(fi_peerdata::Refusal {
            reason: "livery game data",
        });
    };
    // The Storefront names the car from `Ordinal` (T-S2.md §8.12): a car the game cannot name is
    // refused like a blocked upload.
    if !livery_car_ok(catalog, up.car_id.into()) {
        return Err(fi_peerdata::Refusal { reason: "car" });
    }
    let sha256 = fi_auth::sha256(&up.data);
    Ok(Some(Design {
        name: up.name.chars().take(MAX_NAME_CHARS).collect(),
        car_id: up.car_id,
        number_of_layers: up.number_of_layers,
        data: up.data,
        sha256,
    }))
}

/// `CreateVersionedLivery`'s `LiveryThumbnail` as the server keeps it: the re-encode of an input
/// within [`MAX_THUMBNAIL`] that passes `fi_peerdata::livery_thumbnail`; else nothing.
pub fn check_thumbnail(params: &Json) -> Option<Vec<u8>> {
    let hex = params["LiveryThumbnail"]
        .as_str()
        .filter(|h| !h.is_empty() && h.len() <= 2 * MAX_THUMBNAIL)?;
    let raw = fi_peerdata::unhex(hex)?;
    match fi_peerdata::livery_thumbnail(&raw, fi_peerdata::Thumb::Big) {
        Ok(t) => Some(t),
        Err(r) => {
            tracing::info!(reason = r.reason, "a livery thumbnail not kept");
            None
        }
    }
}

/// A new versioned id of `table` (`game_livery`, `game_layer_group`, `game_tune`): uniformly
/// random in 1 to [`SERVER_ID_MASK`], never one a row of this server holds (removed ones keep
/// theirs). `None` when the system's randomness fails.
pub fn mint_id(store: &Db, table: &'static str) -> Result<Option<i64>, ApiError> {
    for _ in 0..16 {
        let Ok(bytes) = fi_auth::random_bytes::<8>() else {
            tracing::error!("no system randomness for a versioned id");
            return Ok(None);
        };
        let id = i64::from_be_bytes(bytes) & SERVER_ID_MASK;
        if id == 0 {
            continue;
        }
        // `table` is one of three constants.
        let taken = store
            .conn()
            .query_row(
                &format!("SELECT 1 FROM {table} WHERE id = ?1"),
                params![id],
                |_| Ok(()),
            )
            .optional()?
            .is_some();
        if !taken {
            return Ok(Some(id));
        }
    }
    Ok(None)
}

/// A new versioned livery id ([`mint_id`] of `game_livery`).
pub fn mint_livery_id(store: &Db) -> Result<Option<i64>, ApiError> {
    mint_id(store, "game_livery")
}

/// RetrieveVersionedLiveryById's reply (production's `versioned`), with the two thumbnails as
/// the schema's blobs (hex, as `data`; empty is `""`). `thumbnail` and `thumbnail_small` are the
/// server's own re-encodes, each at most `LIVERY_THUMBNAIL_BYTES_MAX` (the field's 409,600 B).
pub fn versioned(
    car_id: i64,
    layers: i64,
    creator: u64,
    data: &[u8],
    thumbnail: &[u8],
    thumbnail_small: &[u8],
) -> Json {
    json!({ "versionedLiveryData": {
        "profileId": 0,
        "carId": car_id,
        "numberOfLayers": layers,
        "creatorXuid": creator,
        "data": fi_xtsw::hex(data),
        "liveryThumbnail": fi_xtsw::hex(thumbnail),
        "liveryThumbnailSmall": fi_xtsw::hex(thumbnail_small),
    } })
}

/// The first of a share preview and a kept thumbnail that passes the thumbnail pipeline, as its
/// re-encode; empty when none does (decoding: never inside a job of the store).
pub fn thumbnail_of(share: Option<Vec<u8>>, kept: Option<Vec<u8>>) -> Vec<u8> {
    // Each source through the pipeline in turn: a share preview it refuses falls back to the
    // kept one (review B3e).
    [share, kept]
        .into_iter()
        .flatten()
        .find_map(|t| fi_peerdata::livery_thumbnail(&t, fi_peerdata::Thumb::Big).ok())
        .unwrap_or_default()
}

/// A livery's share preview and kept thumbnail, as stored.
pub type Sources = (Option<Vec<u8>>, Option<Vec<u8>>);

/// The two thumbnail sources of livery `id` as stored: the share preview that passed the pipeline
/// at share time, and the kept `CreateVersionedLivery` thumbnail.
pub fn thumbnail_sources(store: &Db, id: i64) -> Result<Sources, ApiError> {
    let share: Option<Vec<u8>> = store
        .conn()
        .query_row(
            "SELECT preview FROM storefront_file WHERE livery_id = ?1 AND removed_at IS NULL
                AND length(preview) > 0 AND preview_version IS NOT NULL",
            params![id],
            |r| r.get(0),
        )
        .optional()?;
    let kept: Option<Vec<u8>> = store
        .conn()
        .query_row(
            "SELECT data FROM game_livery_thumbnail WHERE livery_id = ?1",
            params![id],
            |r| r.get(0),
        )
        .optional()?;
    Ok((share, kept))
}

fn int(params: &Json, field: &str) -> i64 {
    params[field].as_i64().unwrap_or(-1)
}

/// Whether a retrieve is the Storefront's download (production's `counts_download`): the data
/// alone, `returnThumbnail` false. Absent or true: a car shown in a lobby, never a download.
pub fn counts_download(params: &Json) -> bool {
    params["returnThumbnail"].as_bool() == Some(false)
}

/// Whether a livery method only reads ([`super::rpc::reads`]): a retrieve that is not a download.
pub fn reads(method: &str, params: &Json) -> bool {
    method == "RetrieveVersionedLiveryById" && !counts_download(params)
}

/// What [`retrieve`] reads of a livery in its read job.
struct Found {
    owner: i64,
    car: i64,
    layers: i64,
    data: Vec<u8>,
    version: u32,
    share: Option<Vec<u8>>,
    kept: Option<Vec<u8>>,
}

/// Livery `id` with its design, as the caller (`me`) may see it: its own, or a visible player's
/// (not `hidden`, production's `VISIBLE`), not taken off.
fn found(store: &Db, id: i64, me: i64, hidden: &[i64]) -> Result<Option<Found>, ApiError> {
    let row: Option<(i64, i64, i64, Vec<u8>, u32)> = store
        .conn()
        .query_row(
            "SELECT l.xuid, l.car_id, l.number_of_layers, b.data, b.validator_version
               FROM game_livery l JOIN livery_blob b ON b.sha256 = l.blob_sha256
              WHERE l.id = ?1 AND l.hidden_at IS NULL
                AND (l.xuid = ?2 OR l.xuid NOT IN (SELECT value FROM json_each(?3)))",
            params![id, me, hidden_list(hidden)],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        )
        .optional()?;
    let Some((owner, car, layers, data, version)) = row else {
        return Ok(None);
    };
    let (share, kept) = thumbnail_sources(store, id)?;
    Ok(Some(Found {
        owner,
        car,
        layers,
        data,
        version,
        share,
        kept,
    }))
}

/// The banned players' XUIDs as a JSON list (`json_each`).
pub fn hidden_list(hidden: &[i64]) -> String {
    serde_json::to_string(hidden).unwrap_or_else(|_| "[]".to_owned())
}

/// RetrieveVersionedLiveryById (see the module doc): the rows in a read job; a design kept under
/// older rules checked again and the thumbnail re-encoded off the store's threads; a download
/// counted in a write job after that.
pub async fn retrieve(
    game: &super::GamePlane,
    ctx: &Ctx,
    params: &Json,
    hidden: &[i64],
) -> Result<Reply, ApiError> {
    let id = params["versionedLiveryId"].as_i64().unwrap_or(0);
    let me = sql_xuid(ctx.caller.xuid);
    let list = hidden.to_vec();
    let Some(f) = game
        .read(&ctx.caller.game, move |db| found(db, id, me, &list))
        .await?
    else {
        return Ok(Err(no_such_livery()));
    };
    let seen = tokio::task::spawn_blocking(move || {
        if f.version < fi_peerdata::RULES_VERSION
            && let Err(r) = fi_peerdata::livery_design(&f.data)
        {
            tracing::info!(
                reason = r.reason,
                livery = id,
                "a livery kept under older rules refused"
            );
            return None;
        }
        let big = thumbnail_of(f.share, f.kept);
        Some((f.owner, f.car, f.layers, f.data, big))
    })
    .await
    .map_err(|_| ApiError::unavailable())?;
    let Some((owner, car, layers, data, big)) = seen else {
        return Ok(Err(no_such_livery()));
    };
    if counts_download(params) {
        let (job_ctx, hidden) = (ctx.clone(), hidden.to_vec());
        game.write_for(&ctx.caller.game, ctx.caller.xuid, move |db| {
            let ctx = job_ctx;
            sf::referenced(db, &ctx, sf::Kind::Livery, id, &hidden)?;
            Ok(())
        })
        .await?;
    }
    Ok(Ok(versioned(
        car,
        layers,
        u64::try_from(owner).unwrap_or(0),
        &data,
        &big,
        &[],
    )))
}

/// Three of the four on the writer (RetrieveVersionedLiveryById is [`retrieve`]); `checked` is
/// [`super::storefront::check`]'s result for the method, made before the job was queued.
pub fn stored(
    store: &mut Db,
    ctx: &Ctx,
    method: &str,
    params: Json,
    checked: Option<Checked>,
) -> Result<Reply, ApiError> {
    let xuid = sql_xuid(ctx.caller.xuid);
    match method {
        "UpdateLivery" => {
            // Checked before the job was queued (`super::rpc::answer`): the writer never decodes.
            let Some(Checked::Design(design)) = checked else {
                tracing::error!("an UpdateLivery reached the writer unchecked");
                return Err(ApiError::unavailable());
            };
            let refused = |store: &Db, why: &'static str| -> Result<Reply, ApiError> {
                // As a blocked upload: acknowledged, nothing kept, the create then Xls 1.
                tracing::info!(reason = why, "a livery upload refused");
                let name: String = params["name"]
                    .as_str()
                    .unwrap_or("")
                    .chars()
                    .take(MAX_NAME_CHARS)
                    .collect();
                let sha: Option<Vec<u8>> = store
                    .conn()
                    .query_row(
                        "DELETE FROM game_livery_draft WHERE xuid = ?1 AND name = ?2
                            AND car_id = ?3 RETURNING blob_sha256",
                        params![xuid, name, int(&params, "carId")],
                        |r| r.get(0),
                    )
                    .optional()?;
                area::release(store.conn(), &sha.into_iter().collect::<Vec<_>>())?;
                Ok(Ok(forza::updated()))
            };
            let up = match design {
                Ok(None) => return Ok(Ok(forza::updated())),
                Err(r) => return refused(&*store, r.reason),
                Ok(Some(up)) => up,
            };
            if sf::full(store)? {
                return refused(&*store, "the server's soft limit");
            }
            let size = i64::try_from(up.data.len()).unwrap_or(i64::MAX);
            if !area::player_names(store.conn(), xuid, &up.sha256)?
                && area::player_bytes(store.conn(), xuid)?.saturating_add(size)
                    > area::MAX_PLAYER_BYTES
            {
                return refused(&*store, "the player's livery quota");
            }
            let sp = store.savepoint()?;
            area::keep_blob(
                &sp,
                &up.sha256,
                &up.data,
                fi_peerdata::RULES_VERSION,
                ctx.now_ms,
            )?;
            let previous: Option<Vec<u8>> = sp
                .query_row(
                    "SELECT blob_sha256 FROM game_livery_draft
                      WHERE xuid = ?1 AND name = ?2 AND car_id = ?3",
                    params![xuid, up.name, up.car_id],
                    |r| r.get(0),
                )
                .optional()?;
            sp.execute(
                "INSERT INTO game_livery_draft (xuid, name, car_id, number_of_layers, blob_sha256,
                     session_id, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                 ON CONFLICT (xuid, name, car_id) DO UPDATE SET
                     number_of_layers = excluded.number_of_layers,
                     blob_sha256 = excluded.blob_sha256,
                     session_id = excluded.session_id, updated_at = excluded.updated_at",
                params![
                    xuid,
                    up.name,
                    up.car_id,
                    up.number_of_layers,
                    up.sha256.as_slice(),
                    ctx.caller.session.as_bytes().as_slice(),
                    ctx.now_ms
                ],
            )?;
            area::release(&sp, &previous.into_iter().collect::<Vec<_>>())?;
            area::prune_drafts(&sp, xuid)?;
            sp.commit()?;
            Ok(Ok(forza::updated()))
        }
        "CreateVersionedLivery" => {
            let fact = ctx.fact_id();
            let minted: Option<i64> = store
                .conn()
                .query_row(
                    "SELECT id FROM game_livery WHERE fact_id = ?1",
                    params![fact.as_bytes().as_slice()],
                    |r| r.get(0),
                )
                .optional()?;
            if let Some(id) = minted {
                return Ok(Ok(json!({ "versionedLiveryId": id })));
            }
            let name: String = params["name"]
                .as_str()
                .unwrap_or("")
                .chars()
                .take(MAX_NAME_CHARS)
                .collect();
            let car = int(&params, "carId");
            let draft: Option<(i64, Vec<u8>)> = store
                .conn()
                .query_row(
                    "SELECT number_of_layers, blob_sha256 FROM game_livery_draft
                     WHERE xuid = ?1 AND name = ?2 AND car_id = ?3",
                    params![xuid, name, car],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;
            let Some((layers, sha)) = draft else {
                return Ok(Err(no_such_livery()));
            };
            let Some(id) = mint_livery_id(store)? else {
                return Err(ApiError::unavailable());
            };
            // Re-encoded before the job was queued (`super::rpc::answer`).
            let Some(Checked::LiveryThumbnail(thumbnail)) = checked else {
                tracing::error!("a CreateVersionedLivery reached the writer unchecked");
                return Err(ApiError::unavailable());
            };
            // Past the soft limit the livery is still made (it names a kept design and adds no
            // design bytes); only its thumbnail is not kept.
            let thumbnail = match thumbnail {
                Some(t) if !sf::full(store)? => Some(t),
                _ => None,
            };
            let tx = store.savepoint()?;
            tx.execute(
                "INSERT INTO game_livery (id, xuid, name, car_id, number_of_layers, blob_sha256,
                     session_id, fact_id, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                params![
                    id,
                    xuid,
                    name,
                    car,
                    layers,
                    sha,
                    ctx.caller.session.as_bytes().as_slice(),
                    fact.as_bytes().as_slice(),
                    ctx.now_ms
                ],
            )?;
            if let Some(thumb) = thumbnail {
                tx.execute(
                    "INSERT INTO game_livery_thumbnail (livery_id, size, format, data,
                         validator_version, created_at) VALUES (?1, ?2, 'png', ?3, ?4, ?5)",
                    params![
                        id,
                        thumb.len() as i64,
                        thumb,
                        fi_peerdata::RULES_VERSION,
                        ctx.now_ms
                    ],
                )?;
            }
            let capped = area::cap_liveries(&tx, xuid, ctx.now_ms)?;
            tx.commit()?;
            tracing::info!(
                xuid = ctx.caller.xuid,
                livery = id,
                capped,
                "a livery created"
            );
            Ok(Ok(json!({ "versionedLiveryId": id })))
        }
        "RemoveReferenceToVersionedLivery" => {
            // Production's `remove_unshared_in`: the caller's own livery goes unless a storefront
            // file shares it (other players' cars may carry its id; it goes with its file's
            // removal and the cap).
            let id = params["versionedLiveryId"].as_i64().unwrap_or(0);
            let own_unshared: bool = store
                .conn()
                .query_row(
                    "SELECT 1 FROM game_livery l WHERE l.id = ?1 AND l.xuid = ?2
                        AND NOT EXISTS (SELECT 1 FROM storefront_file f WHERE f.livery_id = l.id)",
                    params![id, xuid],
                    |_| Ok(()),
                )
                .optional()?
                .is_some();
            if own_unshared {
                area::take_off(store.conn(), id, ctx.now_ms)?;
            }
            Ok(Ok(forza::updated()))
        }
        other => Err(super::not_served(
            "local",
            Some("ContentVersioning"),
            Some(other),
        )),
    }
}
