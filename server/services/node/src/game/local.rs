//! Each player's own stored methods on the game store, keyed by the caller's XUID (production:
//! `fi_surfaces::game::proxy::rpc` over `fi_db::gameplane`): Logon, GetUserData and FH3's
//! GetUserDatas (every player outside any Car Club, [`forza::NO_CLUB`]: the clubs are dropped),
//! the card, the profile and tables syncs, Reconcile. No profile modes, integrity gates, baselines or guardrails (OD-253 Q10, DESIGN.md
//! §5.3): a sync is stored as sent and every write is idempotent by the request's fact id.
//! [`player_of`] is how one player's answers name another: the registered gamertag the game
//! plane recorded (`game_player`) and the card from that player's own Logon.

use super::drivatars;
use super::errors::ApiError;
use super::forza::{self, Card, Player, Reply};
use super::rpc::{Ctx, TRANSACTIONS_KEPT};
use super::target;
use fi_store::Db;
use rusqlite::{OptionalExtension, params};
use serde_json::{Map, Value as Json, json};
use uuid::Uuid;

/// Most UserData one `Xls.User.GetUserDatas` answers: the most friends a Logon carries
/// (`loginData.friendXuids`).
pub const MAX_USER_DATAS: usize = 1100;

/// A XUID as SQLite stores it.
pub fn sql_xuid(xuid: u64) -> i64 {
    i64::try_from(xuid).unwrap_or(i64::MAX)
}

/// The caller as the replies show them: the session's XUID and registered gamertag (cut to what
/// the game shows), the card last reported.
pub fn player(store: &Db, ctx: &Ctx) -> Result<Player, ApiError> {
    Ok(Player {
        xuid: ctx.caller.xuid,
        gamertag: forza::game_tag(&ctx.caller.gamertag),
        card: card(store, ctx.caller.xuid)?,
    })
}

/// Another player of the server as the replies show them: the gamertag recorded when the game
/// plane last served it (else a generated name), its card as it last reported it.
pub fn player_of(store: &Db, xuid: u64) -> Result<Player, ApiError> {
    let name = store.player_name(xuid)?;
    Ok(Player {
        xuid,
        gamertag: name
            .map(|n| forza::game_tag(&n))
            .unwrap_or_else(|| drivatars::fallback_gamertag(xuid)),
        card: card(store, xuid)?,
    })
}

/// The card `xuid` last reported (zeros before its first Logon).
pub fn card(store: &Db, xuid: u64) -> Result<Card, ApiError> {
    let row = store
        .conn()
        .query_row(
            "SELECT career_level, badge_id, player_title_id FROM game_logon WHERE xuid = ?1",
            params![sql_xuid(xuid)],
            |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, i64>(2)?,
                ))
            },
        )
        .optional()?;
    Ok(row.map_or(Card::default(), |(l, b, t)| Card {
        career_level: u32::try_from(l).unwrap_or(0),
        badge_id: u16::try_from(b).unwrap_or(0),
        player_title_id: u16::try_from(t).unwrap_or(0),
    }))
}

fn set_card(
    store: &mut Db,
    ctx: &Ctx,
    card: Card,
    title: Option<i32>,
    logon: bool,
) -> Result<(), ApiError> {
    let session = ctx.caller.session.as_bytes().to_vec();
    store.conn().execute(
        "INSERT INTO game_logon (xuid, career_level, badge_id, player_title_id, title_version,
             last_session_id, first_logon_at, last_logon_at, updated_at)
         VALUES (?8, ?1, ?2, ?3, ?4, ?5, ?6, ?6, ?7)
         ON CONFLICT (xuid) DO UPDATE SET career_level = excluded.career_level,
             badge_id = excluded.badge_id, player_title_id = excluded.player_title_id,
             title_version = coalesce(excluded.title_version, title_version),
             last_session_id = excluded.last_session_id,
             last_logon_at = coalesce(excluded.last_logon_at, last_logon_at),
             updated_at = excluded.updated_at",
        params![
            i64::from(card.career_level),
            i64::from(card.badge_id),
            i64::from(card.player_title_id),
            title,
            session,
            logon.then_some(ctx.now_ms),
            ctx.now_ms,
            sql_xuid(ctx.caller.xuid)
        ],
    )?;
    Ok(())
}

/// The tables checkpoint `xuid` last synced.
pub fn tables_tran_id(store: &Db, xuid: u64) -> Result<Option<i32>, ApiError> {
    Ok(store
        .conn()
        .query_row(
            "SELECT tables_tran_id FROM game_logon WHERE xuid = ?1",
            params![sql_xuid(xuid)],
            |r| r.get::<_, Option<i64>>(0),
        )
        .optional()?
        .flatten()
        .and_then(|n| i32::try_from(n).ok()))
}

/// Keeps a reconcilable method's reply under its transaction id (a ring per player).
pub fn keep_reply(store: &mut Db, ctx: &Ctx, id: Uuid, body: &[u8]) -> Result<(), ApiError> {
    let x = sql_xuid(ctx.caller.xuid);
    let tx = store.savepoint()?;
    let next: i64 = tx.query_row(
        "SELECT coalesce(max(slot), -1) + 1 FROM game_transaction WHERE xuid = ?1",
        params![x],
        |r| r.get(0),
    )?;
    tx.execute(
        "INSERT INTO game_transaction (xuid, slot, transaction_id, method, reply, session_id,
             created_at)
         VALUES (?7, ?1, ?2, ?3, ?4, ?5, ?6) ON CONFLICT (xuid, transaction_id) DO NOTHING",
        params![
            next,
            id.as_bytes().as_slice(),
            ctx.label,
            body,
            ctx.caller.session.as_bytes().as_slice(),
            ctx.now_ms,
            x
        ],
    )?;
    tx.execute(
        "DELETE FROM game_transaction WHERE xuid = ?1 AND slot <= ?2",
        params![x, next - TRANSACTIONS_KEPT],
    )?;
    tx.commit()?;
    Ok(())
}

fn merge(into: &mut Map<String, Json>, from: Map<String, Json>) {
    for (k, v) in from {
        into.insert(k, v);
    }
}

/// Whether one of this module's methods only reads ([`super::rpc::reads`]).
pub fn reads(xls: bool, short: &str, method: &str) -> bool {
    matches!(
        (xls, short, method),
        (true, "User", "GetUserData" | "GetUserDatas") | (true, "Transaction", "Reconcile")
    )
}

/// One of this module's methods.
pub fn stored(
    store: &mut Db,
    ctx: &Ctx,
    xls: bool,
    short: &str,
    method: &str,
    params: Json,
) -> Result<Reply, ApiError> {
    Ok(match (xls, short, method) {
        (false, "User", "Logon") => {
            set_card(
                store,
                ctx,
                forza::logon_card(&params),
                forza::logon_title_version(&params),
                true,
            )?;
            let p = player(store, ctx)?;
            Ok(forza::logon(
                &p,
                &forza::NO_CLUB,
                tables_tran_id(store, ctx.caller.xuid)?,
                &params,
                ctx.lang,
                ctx.data.permission_ids(),
            ))
        }
        (true, "User", "GetUserData") => {
            Ok(forza::get_user_data(&player(store, ctx)?, &forza::NO_CLUB))
        }
        // FH3's (its schema alone has it): the UserData of each XUID asked for, the caller's own
        // as GetUserData's, another player's as the server last saw it (a generated name for a
        // XUID it never served), none in a Car Club.
        (true, "User", "GetUserDatas") => {
            let asked = params["xuids"].as_array().map_or(&[][..], Vec::as_slice);
            let wanted = params["numberOfUsers"]
                .as_u64()
                .and_then(|n| usize::try_from(n).ok())
                .filter(|n| *n > 0)
                .unwrap_or(asked.len());
            let mut players = Vec::new();
            for xuid in asked
                .iter()
                .filter_map(Json::as_u64)
                .take(wanted.min(MAX_USER_DATAS))
            {
                let p = if xuid == ctx.caller.xuid {
                    player(store, ctx)?
                } else {
                    player_of(store, xuid)?
                };
                players.push((p, forza::NO_CLUB));
            }
            Ok(forza::get_user_datas(&players))
        }
        (false, "User", "SetPlayerCardInfo") => {
            set_card(store, ctx, forza::card_of(&params), None, false)?;
            Ok(json!({}))
        }
        (false, "OnlineProfile", "UpdateAll") => {
            if ctx.record(store)? {
                let update = match params {
                    Json::Object(map) => map,
                    _ => Map::new(),
                };
                let stored: Option<String> = store
                    .conn()
                    .query_row(
                        "SELECT data FROM game_profile WHERE xuid = ?1",
                        params![sql_xuid(ctx.caller.xuid)],
                        |r| r.get(0),
                    )
                    .optional()?;
                let mut merged = stored
                    .and_then(|s| serde_json::from_str::<Map<String, Json>>(&s).ok())
                    .unwrap_or_default();
                merge(&mut merged, update);
                store.conn().execute(
                    "INSERT INTO game_profile (xuid, data, updated_at) VALUES (?3, ?1, ?2)
                     ON CONFLICT (xuid) DO UPDATE SET data = excluded.data,
                         updated_at = excluded.updated_at, row_version = row_version + 1",
                    params![
                        Json::Object(merged).to_string(),
                        ctx.now_ms,
                        sql_xuid(ctx.caller.xuid)
                    ],
                )?;
            }
            Ok(forza::updated())
        }
        (false, "OnlineProfile", "UpdateAllTables") => {
            let tran = params["transactionId"].as_i64();
            if ctx.record(store)? {
                let tables = forza::table_updates(params);
                let x = sql_xuid(ctx.caller.xuid);
                let tx = store.savepoint()?;
                for t in tables {
                    let old: Option<String> = tx
                        .query_row(
                            "SELECT data FROM game_profile_table WHERE xuid = ?1 AND name = ?2",
                            params![x, t.name],
                            |r| r.get(0),
                        )
                        .optional()?;
                    let mut rows = old
                        .and_then(|s| serde_json::from_str::<Map<String, Json>>(&s).ok())
                        .unwrap_or_default();
                    for d in &t.deletes {
                        rows.remove(d);
                    }
                    merge(&mut rows, t.rows);
                    tx.execute(
                        "INSERT INTO game_profile_table (xuid, name, data, updated_at)
                         VALUES (?4, ?1, ?2, ?3)
                         ON CONFLICT (xuid, name) DO UPDATE SET data = excluded.data,
                             updated_at = excluded.updated_at",
                        params![t.name, Json::Object(rows).to_string(), ctx.now_ms, x],
                    )?;
                }
                if let Some(tran) = tran {
                    tx.execute(
                        "INSERT INTO game_logon (xuid, tables_tran_id, updated_at) VALUES (?3, ?1, ?2)
                         ON CONFLICT (xuid) DO UPDATE SET tables_tran_id = excluded.tables_tran_id",
                        params![tran, ctx.now_ms, x],
                    )?;
                }
                tx.commit()?;
            }
            Ok(forza::updated())
        }
        (true, "Transaction", "Reconcile") => {
            let kept: Option<Vec<u8>> = match params["transactionId"]
                .as_str()
                .and_then(target::transaction_id)
            {
                Some(id) => store
                    .conn()
                    .query_row(
                        "SELECT reply FROM game_transaction WHERE xuid = ?1 AND transaction_id = ?2",
                        params![sql_xuid(ctx.caller.xuid), id.as_bytes().as_slice()],
                        |r| r.get(0),
                    )
                    .optional()?,
                None => None,
            };
            forza::reconcile(kept.as_deref())
        }
        _ => return Err(super::not_served("local", Some(short), Some(method))),
    })
}
