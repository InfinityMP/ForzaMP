//! The Forza RPC (`bin/xtsw`), as production's `fi_surfaces::game::proxy::rpc` answers it: the
//! method looked up in the session's game's schema and allowlist ([`GameData`]: FH2's
//! [`forza::served`], FH3's own), the body within its cap, a dropped surface answered empty
//! ([`super::dropped`]) before anything else, the parameters decoded, the reply built and encoded in its envelope (an Xls error is a 200 with
//! the error envelope, as the game expects). Stored methods run on the game store's writer (one
//! `BEGIN IMMEDIATE` transaction each), or on a read-only connection when [`reads`] says they
//! only read ([`Ctx`]: the caller's XUID keys every row); `X-TransactionId` replies of the
//! reconcilable methods are kept for
//! `Transaction.Reconcile` (`game_transaction`, a ring of [`TRANSACTIONS_KEPT`]).

use super::data::GameData;
use super::errors::ApiError;
use super::forza::{self, Lang, Reply, Served, XlsError};
use super::{GameRequest, not_served, target};
use crate::Node;
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use fi_lobby::game::GameCaller;
use fi_store::Db;
use fi_xtsw::{Schema, decode_params, encode_results, error_envelope, ok_envelope};
use serde_json::Value as Json;
use uuid::Uuid;

/// The `bin/xtsw` media type.
pub const XTSW: &str = "bin/xtsw";

/// The largest body of a served method unless [`LARGE_BODIES`] says otherwise.
pub const RPC_BODY: usize = 1 << 20;

/// `UpdateLivery`'s cap: the largest design and its other fields.
pub const UPDATE_LIVERY_BODY: usize = fi_peerdata::MAX_LIVERY + 4096;

const LARGE_BODIES: &[(&str, &str, usize)] = &[
    (
        "Forza.WebServices.OnlineProfile",
        "UpdateLivery",
        UPDATE_LIVERY_BODY,
    ),
    // A shared design carries its preview (up to 400 KiB) and an admin texture beside the header
    // (production's cap, OD-138, CR-S74).
    ("Forza.WebServices.StorefrontLivery", "Create", 2 * RPC_BODY),
];

/// Kept transaction replies per player.
pub const TRANSACTIONS_KEPT: i64 = 64;

/// `Forza.WebServices.User, Forza.WebServices` → `Forza.WebServices.User`.
pub fn class_key(class: &str) -> &str {
    class.split(',').next().unwrap_or(class).trim()
}

/// A served Forza RPC.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rpc<'a> {
    /// The class without its assembly.
    pub key: &'a str,
    /// The method.
    pub method: &'a str,
    /// An `Xls.` class.
    pub xls: bool,
    /// The class's last segment.
    pub short: &'a str,
    /// How it is answered.
    pub served: Served,
}

/// The served RPC the headers name in `data`'s game; `None` when its schema lacks it or its
/// allowlist does not serve it.
pub fn lookup<'a>(data: &GameData, class: &'a str, method: &'a str) -> Option<Rpc<'a>> {
    let key = class_key(class);
    let short = key.rsplit('.').next().unwrap_or(key);
    let xls = key.starts_with("Xls.");
    data.schema.method(key, method)?;
    let served = data.served(xls, short, method)?;
    Some(Rpc {
        key,
        method,
        xls,
        short,
        served,
    })
}

/// The largest body accepted for `key.method`.
pub fn body_cap(key: &str, method: &str) -> usize {
    LARGE_BODIES
        .iter()
        .find(|(c, m, _)| *c == key && *m == method)
        .map_or(RPC_BODY, |(_, _, cap)| (*cap).min(super::MAX_BODY))
}

/// What a stored handler sees besides its parameters.
#[derive(Clone)]
pub struct Ctx {
    /// The caller (its game session).
    pub caller: GameCaller,
    /// `Class.Method`.
    pub label: String,
    /// `X-Fh2-Request-Id`.
    pub request_id: String,
    /// `X-Fh2-Lang`.
    pub lang: Lang,
    /// Now, Unix ms.
    pub now_ms: i64,
    /// The session's game's schema and tables.
    pub data: &'static GameData,
}

impl Ctx {
    /// The request's fact id (`target::fact_id`): stable across a replay.
    pub fn fact_id(&self) -> Uuid {
        target::fact_id(self.caller.session, &self.label, &self.request_id)
    }

    /// Records the request's fact; `false` when it was recorded already (a replay).
    pub fn record(&self, store: &mut Db) -> Result<bool, ApiError> {
        Ok(store.record_fact(self.fact_id().as_bytes(), self.now_ms)?)
    }

    /// Whether the request's fact was recorded already (a replay of a request that did what it
    /// asked), without recording it.
    pub fn seen(&self, store: &Db) -> Result<bool, ApiError> {
        Ok(store.conn().query_row(
            "SELECT EXISTS (SELECT 1 FROM fact WHERE id = ?1)",
            rusqlite::params![self.fact_id().as_bytes().as_slice()],
            |r| r.get(0),
        )?)
    }
}

/// The header of an answered envelope (status, code), kept on the response for the request's
/// log line ([`super::serve`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct XtswAnswer {
    /// The header's status (0 success, 2 an Xls error).
    pub status: u32,
    /// The header's code.
    pub code: u32,
}

/// HTTP 200 `bin/xtsw`.
pub fn xtsw_response(body: Vec<u8>) -> Response {
    let word = |i: usize| {
        body.get(i..i + 4)
            .and_then(|b| <[u8; 4]>::try_from(b).ok())
            .map_or(0, u32::from_be_bytes)
    };
    let answer = XtswAnswer {
        status: word(0),
        code: word(4),
    };
    let mut response = (StatusCode::OK, body).into_response();
    response
        .headers_mut()
        .insert(header::CONTENT_TYPE, HeaderValue::from_static(XTSW));
    response.extensions_mut().insert(answer);
    response
}

/// The envelope of a reply encoded with `schema` (the session's game's, [`GameData::schema`];
/// FM5's own, [`super::fm5`]).
pub fn envelope_with(
    schema: &Schema,
    class: &str,
    method: &str,
    reply: Reply,
) -> Result<Vec<u8>, ApiError> {
    match reply {
        Ok(results) => match encode_results(schema, class, method, &results) {
            Ok(bytes) => Ok(ok_envelope(&bytes)),
            Err(e) => {
                tracing::error!(class, method, error = %e, "reply does not encode");
                Err(ApiError::unavailable())
            }
        },
        Err(XlsError { code, message }) => Ok(error_envelope(code, message)),
    }
}

/// Whether the game says it encrypted the body (`X-Encryption: true`).
fn encrypted(headers: &axum::http::HeaderMap) -> bool {
    headers
        .get("x-encryption")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.trim().eq_ignore_ascii_case("true"))
}

/// Answers one Forza RPC.
pub async fn answer(
    node: &Node,
    req: &GameRequest<'_>,
    class: &str,
    method: &str,
) -> Result<Response, ApiError> {
    let data = GameData::of(&req.caller.game)?;
    let rpc = lookup(data, class, method)
        .ok_or_else(|| not_served(req.host, Some(class_key(class)), Some(method)))?;
    let Rpc {
        key,
        xls,
        short,
        served,
        ..
    } = rpc;
    if req.body.len() > body_cap(key, method) {
        return Err(ApiError::too_large());
    }
    // A dropped surface: its empty success, before the body is decoded or a store is touched.
    if let Served::Empty(how) = served {
        return Ok(xtsw_response(envelope_with(
            data.schema,
            key,
            method,
            Ok(super::dropped::reply(how)),
        )?));
    }
    let params = decode_params(data.schema, key, method, req.body)
        .map_err(|e| {
            // A body the game encrypted (its second provider unpatched) never decodes: say so.
            if encrypted(req.headers) {
                tracing::info!(
                    rpc = %format!("{key}.{method}"),
                    "an encrypted body (X-Encryption: true) refused"
                );
                return ApiError::invalid(
                    "body",
                    format!("the body of {key}.{method} is encrypted (X-Encryption: true)"),
                );
            }
            ApiError::invalid(
                "body",
                format!("the body does not decode as {key}.{method}: {e}"),
            )
        })?
        .into_json();
    let keep = req
        .headers
        .get("x-transactionid")
        .and_then(|v| v.to_str().ok())
        .and_then(target::transaction_id)
        .filter(|_| forza::reconcilable(xls, short, method));
    if served == Served::Pure && keep.is_none() {
        let reply = data
            .pure(xls, short, method, &params)
            .ok_or_else(ApiError::unavailable)?;
        return Ok(xtsw_response(envelope_with(
            data.schema,
            key,
            method,
            Ok(reply),
        )?));
    }
    // An untrusted upload is checked (and hashed) here, off the async threads and before its
    // write job is queued: the writer does no validation (DESIGN.md §5.5, §7.4).
    // A game's upload of a format no validator reads (`super::opaque`): sized and hashed here,
    // kept by its own handler and never handed out; FH2's checks and retrieves do not see it.
    let opaque = data.opaque(xls, short, method);
    let (params, opaque_checked) = match opaque {
        Some(row) if row.op == super::opaque::Op::Create => {
            let row = *row;
            tokio::task::spawn_blocking(move || {
                let checked = super::opaque::check(&row, &params);
                (params, Some(checked))
            })
            .await
            .map_err(|_| ApiError::unavailable())?
        }
        _ => (params, None),
    };
    let (params, checked) = if opaque.is_none() && super::storefront::checks(xls, short, method) {
        let (s, m) = (short.to_owned(), method.to_owned());
        tokio::task::spawn_blocking(move || {
            let checked = super::storefront::check(data, xls, &s, &m, &params);
            (params, checked)
        })
        .await
        .map_err(|_| ApiError::unavailable())?
    } else {
        (params, None)
    };
    let ctx = Ctx {
        caller: req.caller.clone(),
        label: format!("{key}.{method}"),
        request_id: req.request_id.to_owned(),
        lang: req.lang,
        now_ms: super::now_ms(),
        data,
    };
    // A kept reply is a write; otherwise the method's own module says whether it only reads.
    let on_reader = keep.is_none()
        && match opaque {
            Some(row) => row.op == super::opaque::Op::Retrieve,
            None => reads(xls, short, method, &params),
        };
    // What a Drivatar, livery or Storefront method needs (friends, the banned players, a checked
    // drivatar).
    let social = super::social::before(&node.lobby, req.caller, xls, short, method, &params)?;
    // The methods that hand out stored bytes another player sent: read in one job, hashed,
    // re-checked and re-encoded off the store's threads (DESIGN.md §5.5, §7.4), a download
    // counted in a second.
    if keep.is_none() && !xls && opaque.is_none() {
        let deferred = match (short, method) {
            ("ContentVersioning", "RetrieveVersionedLiveryById") => {
                Some(super::liveries::retrieve(&node.game, &ctx, &params, &social.hidden).await?)
            }
            ("ContentVersioning", "RetrieveVersionedLayerGroupById") => Some(
                super::storefront::retrieve_group(&node.game, &ctx, &params, &social.hidden)
                    .await?,
            ),
            ("ContentVersioning", "RetrieveVersionedTuneById") => Some(
                super::storefront::retrieve_tune(&node.game, &ctx, &params, &social.hidden).await?,
            ),
            ("Storefront", "GetFileHeavyWeightData") => {
                Some(super::storefront::heavy(&node.game, &ctx, &params, &social.hidden).await?)
            }
            _ => None,
        };
        if let Some(reply) = deferred {
            return Ok(xtsw_response(envelope_with(
                data.schema,
                key,
                method,
                reply,
            )?));
        }
    }
    let xuid = ctx.caller.xuid;
    let (key, short, method) = (key.to_owned(), short.to_owned(), method.to_owned());
    let job = move |store: &mut Db| {
        let reply = match served {
            Served::Pure => Ok(data
                .pure(xls, &short, &method, &params)
                .ok_or_else(ApiError::unavailable)?),
            Served::Empty(how) => Ok(super::dropped::reply(how)),
            Served::Store => match opaque {
                Some(row) => super::opaque::stored(store, &ctx, row, &params, opaque_checked)?,
                None => stored(store, &ctx, xls, &short, &method, params, checked, &social)?,
            },
        };
        let body = envelope_with(data.schema, &key, &method, reply)?;
        if let Some(id) = keep {
            super::local::keep_reply(store, &ctx, id, &body)?;
        }
        Ok(body)
    };
    let body = if on_reader {
        node.game.read(&req.caller.game, job).await?
    } else {
        node.game.write_for(&req.caller.game, xuid, job).await?
    };
    Ok(xtsw_response(body))
}

/// Whether a stored method only reads (it runs on a read-only connection, [`super::GamePlane::read`]);
/// every other one runs on the writer. Each module answers for its own methods, as [`stored`]
/// dispatches them; a write statement in a method listed here fails (`SQLITE_READONLY`).
pub fn reads(xls: bool, short: &str, method: &str, params: &Json) -> bool {
    if super::drivatars::served(xls, short, method).is_some() {
        return super::drivatars::reads(method);
    }
    if super::liveries::is_livery(xls, short, method) {
        return super::liveries::reads(method, params);
    }
    if super::storefront::served(xls, short, method).is_some() {
        return super::storefront::reads(short, method);
    }
    super::local::reads(xls, short, method)
}

#[allow(clippy::too_many_arguments)]
fn stored(
    store: &mut Db,
    ctx: &Ctx,
    xls: bool,
    short: &str,
    method: &str,
    params: Json,
    checked: Option<super::storefront::Checked>,
    social: &super::social::Before,
) -> Result<Reply, ApiError> {
    if super::drivatars::served(xls, short, method).is_some() {
        return super::drivatars::stored(store, ctx, method, params, social);
    }
    if super::liveries::is_livery(xls, short, method) {
        return super::liveries::stored(store, ctx, method, params, checked);
    }
    if super::storefront::served(xls, short, method).is_some() {
        return super::storefront::stored(
            store,
            ctx,
            short,
            method,
            params,
            checked,
            &social.hidden,
        );
    }
    super::local::stored(store, ctx, xls, short, method, params)
}
