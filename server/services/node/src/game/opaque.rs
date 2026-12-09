//! A game's shared-content uploads whose format no validator of the server reads (DESIGN.md §5.5:
//! uploads are untrusted; S-FH3-5): its versioned liveries and vinyl groups, kept as sent and
//! handed to nobody. The game's own table of them is data ([`super::data::GameData::opaque`],
//! FH3's [`super::fh3::OPAQUE`]; FH2 lists none, its uploads are `fi_peerdata`'s).
//!
//! - **Create**: the blob field is 1 to the kind's cap ([`Item::cap`]; else Xls error 1, nothing
//!   kept), hashed off the writer ([`check`]); the item is the caller's, minted an id at random
//!   as FH2's (`super::liveries::mint_id`, never reused), a replay (the same fact id) answering
//!   the id it minted. A livery's bytes are one `livery_blob` row by SHA-256 and its row a
//!   `game_livery`, a vinyl group a `game_layer_group`, both with rules version
//!   [`UNCHECKED`] (0): no `fi_peerdata` rule passed, so FH2's re-check before serving (rules
//!   version below `fi_peerdata::RULES_VERSION`) would refuse it too. The per-player caps are
//!   FH2's: a livery past `fi_store::area::liveries::MAX_PLAYER_BYTES` (the player's design
//!   bytes) or past the game store file's soft limit (`super::storefront::full`) is refused (Xls
//!   error 1), the player's oldest past `MAX_PER_PLAYER` taken off; a vinyl group past the soft
//!   limit is refused, the player's oldest past `super::storefront::MAX_VERSIONS` dropped.
//!   Thumbnails are not kept (their format is not checked either).
//! - **Delete**: the caller's own item of that id is taken off (a livery keeps its row with no
//!   design, so its id is never minted again; a vinyl group's row goes).
//! - **Retrieve**: Xls error 1 for every id, the owner's too (existence never leaks): no such
//!   bytes are ever handed out.
//!
//! No share of such an item is served (`Storefront*.Create` stays 404), so no `storefront_file`
//! row names one and every listing (`Search*Files`, `GetMyFileList`, `GetCuratedContent`, ...)
//! leaves them out. The purge of a player (`fi_store::Db::purge_player`) takes them with FH2's
//! rows of the same tables.

use super::errors::ApiError;
use super::forza::{Reply, XlsError};
use super::liveries::{MAX_NAME_CHARS, mint_id};
use super::local::sql_xuid;
use super::rpc::Ctx;
use fi_peerdata::{Refusal, unhex};
use fi_store::Db;
use fi_store::area::liveries as area;
use rusqlite::{OptionalExtension, params};
use serde_json::{Value as Json, json};

/// The rules version an opaque upload is kept under: none passed.
pub const UNCHECKED: u32 = 0;

/// What an opaque upload is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Item {
    /// A versioned livery (`game_livery`, its bytes in `livery_blob`).
    Livery,
    /// A versioned vinyl group (`game_layer_group`).
    Group,
}

impl Item {
    /// The largest blob kept: FH2's caps of the same items (the replies' `data` capacities).
    pub fn cap(self) -> usize {
        match self {
            Item::Livery => fi_peerdata::MAX_LIVERY,
            Item::Group => fi_peerdata::content::MAX_LAYER_GROUP,
        }
    }

    fn table(self) -> &'static str {
        match self {
            Item::Livery => "game_livery",
            Item::Group => "game_layer_group",
        }
    }
}

/// What a method does with its item.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    /// Keeps a new item.
    Create,
    /// Takes the caller's own item off.
    Delete,
    /// Asks for an item's bytes: never answered with them.
    Retrieve,
}

/// One method of a game's opaque table.
#[derive(Clone, Copy, Debug)]
pub struct Opaque {
    /// The class's short name.
    pub short: &'static str,
    /// The method.
    pub method: &'static str,
    /// The item.
    pub item: Item,
    /// What it does.
    pub op: Op,
    /// The request's blob field (Create).
    pub data: &'static str,
    /// The request's name field (Create).
    pub name: &'static str,
    /// The id field: Create's reply, Delete's and Retrieve's request.
    pub id: &'static str,
}

/// The row of `(xls, short, method)` in `table`; never an Xls class.
pub fn find(
    table: &'static [Opaque],
    xls: bool,
    short: &str,
    method: &str,
) -> Option<&'static Opaque> {
    if xls {
        return None;
    }
    table
        .iter()
        .find(|o| o.short == short && o.method == method)
}

/// A Create's checked blob: its bytes and their SHA-256.
#[derive(Clone, Debug)]
pub struct Blob {
    /// The bytes as sent.
    pub data: Vec<u8>,
    /// Their SHA-256.
    pub sha256: [u8; 32],
}

/// A Create's blob checked (off the writer): hex of 1 to [`Item::cap`] bytes, its SHA-256; the
/// hex text is refused by its length before anything is decoded.
pub fn check(row: &Opaque, params: &Json) -> Result<Blob, Refusal> {
    const SIZE: Refusal = Refusal {
        reason: "an opaque upload's size",
    };
    let text = params[row.data].as_str().unwrap_or("");
    if text.is_empty() || text.len() > row.item.cap().saturating_mul(2) {
        return Err(SIZE);
    }
    let data = unhex(text).ok_or(Refusal {
        reason: "an opaque upload is not hex",
    })?;
    if data.is_empty() || data.len() > row.item.cap() {
        return Err(SIZE);
    }
    let sha256 = fi_auth::sha256(&data);
    Ok(Blob { data, sha256 })
}

/// Xls error 1 (the game keeps no id), as FH2's missing design.
fn refused() -> XlsError {
    XlsError {
        code: 1,
        message: "content not kept",
    }
}

fn id_reply(field: &str, id: i64) -> Reply {
    let mut m = serde_json::Map::new();
    m.insert(field.to_owned(), json!(id));
    Ok(Json::Object(m))
}

/// One of the table's methods on the writer, with [`check`]'s result for a Create.
pub fn stored(
    store: &mut Db,
    ctx: &Ctx,
    row: &Opaque,
    params: &Json,
    checked: Option<Result<Blob, Refusal>>,
) -> Result<Reply, ApiError> {
    let xuid = sql_xuid(ctx.caller.xuid);
    match row.op {
        Op::Retrieve => Ok(Err(refused())),
        Op::Delete => {
            let id = params[row.id].as_i64().unwrap_or(0);
            match row.item {
                Item::Livery => {
                    let own: bool = store
                        .conn()
                        .query_row(
                            "SELECT 1 FROM game_livery WHERE id = ?1 AND xuid = ?2",
                            params![id, xuid],
                            |_| Ok(()),
                        )
                        .optional()?
                        .is_some();
                    if own {
                        area::take_off(store.conn(), id, ctx.now_ms)?;
                    }
                }
                Item::Group => {
                    store.conn().execute(
                        "DELETE FROM game_layer_group WHERE id = ?1 AND xuid = ?2",
                        params![id, xuid],
                    )?;
                }
            }
            Ok(Ok(json!({})))
        }
        Op::Create => {
            let fact = ctx.fact_id();
            let minted: Option<i64> = store
                .conn()
                .query_row(
                    &format!("SELECT id FROM {} WHERE fact_id = ?1", row.item.table()),
                    params![fact.as_bytes().as_slice()],
                    |r| r.get(0),
                )
                .optional()?;
            if let Some(id) = minted {
                return Ok(id_reply(row.id, id));
            }
            let blob = match checked {
                Some(Ok(b)) => b,
                Some(Err(r)) => {
                    tracing::info!(rpc = %ctx.label, reason = r.reason, "an opaque upload refused");
                    return Ok(Err(refused()));
                }
                None => {
                    tracing::error!(rpc = %ctx.label, "an opaque upload reached the writer unchecked");
                    return Err(ApiError::unavailable());
                }
            };
            if super::storefront::full(store)? {
                return Ok(Err(refused()));
            }
            let name: String = params[row.name]
                .as_str()
                .unwrap_or("")
                .chars()
                .take(MAX_NAME_CHARS)
                .collect();
            let layers = params["numberOfLayers"]
                .as_i64()
                .unwrap_or(0)
                .clamp(0, i64::from(i16::MAX));
            let Some(id) = mint_id(store, row.item.table())? else {
                return Err(ApiError::unavailable());
            };
            let size = i64::try_from(blob.data.len()).unwrap_or(i64::MAX);
            match row.item {
                Item::Livery => {
                    let car = params["carId"].as_i64().unwrap_or(-1);
                    let tx = store.savepoint()?;
                    let named = area::player_names(&tx, xuid, &blob.sha256)?;
                    if !named
                        && area::player_bytes(&tx, xuid)?.saturating_add(size)
                            > area::MAX_PLAYER_BYTES
                    {
                        return Ok(Err(refused()));
                    }
                    area::keep_blob(&tx, &blob.sha256, &blob.data, UNCHECKED, ctx.now_ms)?;
                    tx.execute(
                        "INSERT INTO game_livery (id, xuid, name, car_id, number_of_layers,
                             blob_sha256, session_id, fact_id, created_at)
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                        params![
                            id,
                            xuid,
                            name,
                            car,
                            layers,
                            blob.sha256.as_slice(),
                            ctx.caller.session.as_bytes().as_slice(),
                            fact.as_bytes().as_slice(),
                            ctx.now_ms
                        ],
                    )?;
                    area::cap_liveries(&tx, xuid, ctx.now_ms)?;
                    tx.commit()?;
                }
                Item::Group => {
                    let tx = store.savepoint()?;
                    tx.execute(
                        "INSERT INTO game_layer_group (id, xuid, name, number_of_layers, data,
                             validator_version, thumbnail, thumbnail_version, fact_id, created_at)
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6, NULL, NULL, ?7, ?8)",
                        params![
                            id,
                            xuid,
                            name,
                            layers,
                            blob.data,
                            UNCHECKED,
                            fact.as_bytes().as_slice(),
                            ctx.now_ms
                        ],
                    )?;
                    tx.execute(
                        "DELETE FROM game_layer_group WHERE id IN (
                             SELECT v.id FROM game_layer_group v WHERE v.xuid = ?1
                                AND NOT EXISTS (SELECT 1 FROM storefront_file f WHERE f.group_id = v.id)
                              ORDER BY v.created_at DESC, v.id DESC LIMIT -1 OFFSET ?2)",
                        params![xuid, super::storefront::MAX_VERSIONS],
                    )?;
                    tx.commit()?;
                }
            }
            tracing::info!(rpc = %ctx.label, size, "an opaque upload kept (never served)");
            Ok(id_reply(row.id, id))
        }
    }
}
