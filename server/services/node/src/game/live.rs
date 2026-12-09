//! The Xbox Live JSON hosts (production: `fi_surfaces::game::proxy::live`; the shapes are its
//! shapes):
//!
//! - `profile.xboxlive.com` settings: the caller's registered gamertag, another player's as the
//!   game plane recorded it (`game_player`) or a friend's (the registry), else a generated name;
//!   an absolute picture URL; `…/people/People` and `social.xboxlive.com` `…/people`: the
//!   caller's accepted friends with a profile for its game ([`fi_lobby::App::game_friends`],
//!   `registry.sqlite`), oldest friendship first, only for the caller's own graph (`me` or its
//!   own XUID); never a favorite (the registry keeps none);
//! - `client-strings.xboxlive.com` `…/strings/validate`: everything passes;
//! - `userpresence.xboxlive.com`: the caller's writes acknowledged (presence lives in the seat
//!   service); `…/groups/People` the friends' presence (online when signed in or in a game
//!   session); one player's presence: the caller online, a friend as above, anyone else offline;
//! - [`super::gamerpic::HOST`]: the generated picture.

use super::drivatars;
use super::errors::ApiError;
use super::forza::{self, Lang};
use super::{GameRequest, gamerpic};
use crate::Node;
use axum::http::{HeaderValue, Method, StatusCode, header};
use axum::response::{IntoResponse, Response};
use fi_lobby::game::{FriendPresence, GameCaller};
use serde_json::{Value as Json, json};

/// The hosts [`answer`] may answer.
pub const HOSTS: [&str; 5] = [
    "profile.xboxlive.com",
    "social.xboxlive.com",
    "client-strings.xboxlive.com",
    "userpresence.xboxlive.com",
    gamerpic::HOST,
];

/// The profile settings answered (production's `KNOWN_SETTINGS`).
pub const KNOWN_SETTINGS: [&str; 7] = [
    "Gamertag",
    "GameDisplayName",
    "AppDisplayName",
    "AccountTier",
    "Gamerscore",
    "GameDisplayPicRaw",
    "AppDisplayPicRaw",
];

/// Friends answered per list (the seat service's `FRIENDS_MAX`).
pub const MAX_FRIENDS: usize = fi_protocol::seat::FRIENDS_MAX;

/// Users answered per profile-settings request.
pub const MAX_USERS: usize = 256;
/// Strings validated per request.
pub const MAX_STRINGS: usize = 100;

fn wanted_settings<'a>(names: impl Iterator<Item = &'a str>) -> Vec<&'static str> {
    let mut out: Vec<&'static str> = Vec::new();
    for name in names {
        if let Some(known) = KNOWN_SETTINGS.iter().find(|k| **k == name)
            && !out.contains(known)
        {
            out.push(known);
        }
    }
    out
}

/// A JSON answer, 200.
pub fn json_response(body: &Json) -> Response {
    let mut r = (StatusCode::OK, body.to_string()).into_response();
    r.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json; charset=utf-8"),
    );
    r
}

fn path_xuid(path: &str) -> Option<u64> {
    let start = path.find("xuid(")? + 5;
    let end = path[start..].find(')')? + start;
    path[start..end].parse().ok()
}

fn query_param<'q>(query: Option<&'q str>, name: &str) -> Option<&'q str> {
    query?
        .split('&')
        .find_map(|kv| kv.strip_prefix(name)?.strip_prefix('='))
}

/// The text of a rich presence id.
pub fn rich_presence_text(lang: Lang) -> &'static str {
    match lang {
        Lang::En => "Playing",
        Lang::PtBr => "Jogando",
    }
}

fn profile_user(xuid: u64, known: Option<&str>, wanted: &[&str]) -> Json {
    let tag = known
        .map(str::to_owned)
        .unwrap_or_else(|| drivatars::fallback_gamertag(xuid));
    let settings: Vec<Json> = wanted
        .iter()
        .map(|name| {
            let value = match *name {
                "Gamertag" | "GameDisplayName" | "AppDisplayName" => tag.clone(),
                "AccountTier" => "Gold".into(),
                "Gamerscore" => "0".into(),
                "GameDisplayPicRaw" | "AppDisplayPicRaw" => gamerpic::url_for(xuid),
                _ => String::new(),
            };
            json!({ "id": name, "value": value })
        })
        .collect();
    let id = xuid.to_string();
    json!({ "id": id, "hostId": id, "settings": settings, "isSponsoredUser": false })
}

/// The caller's accepted friends with a profile for its game, oldest friendship first (ties by
/// XUID; production's order, as `super::social::friends`), at most [`MAX_FRIENDS`]; empty when
/// the registry cannot be read (logged).
fn friends(node: &Node, caller: &GameCaller) -> Vec<FriendPresence> {
    match node.lobby.game_friends(caller) {
        Ok(mut list) => {
            list.sort_by_key(|f| (f.updated_ms, f.xuid));
            list.truncate(MAX_FRIENDS);
            list
        }
        Err(_) => {
            tracing::warn!("the friends read for the game failed");
            Vec::new()
        }
    }
}

/// Whether a friends request is about the caller's own graph: `me` or its own XUID.
fn own_graph(path: &str, me: u64) -> bool {
    path.contains("/users/me/") || path_xuid(path) == Some(me)
}

/// The gamertag of `x` as the caller's answers name it: the caller's own, a friend's, else the
/// one the game plane recorded for that player.
async fn name_of(
    node: &Node,
    caller: &GameCaller,
    friends: &[FriendPresence],
    ids: Vec<u64>,
) -> Result<Vec<(u64, Option<String>)>, ApiError> {
    let me = (caller.xuid, caller.gamertag.clone());
    let known: Vec<(u64, String)> = friends
        .iter()
        .map(|f| (f.xuid, f.gamertag.clone()))
        .chain(std::iter::once(me))
        .collect();
    node.game
        .read(&caller.game, move |store| {
            let mut out = Vec::with_capacity(ids.len());
            for x in ids {
                let name = match known.iter().find(|(k, _)| *k == x) {
                    Some((_, n)) => Some(n.clone()),
                    None => store.player_name(x)?,
                };
                out.push((x, name));
            }
            Ok(out)
        })
        .await
}

/// The title a presence record names: the session's game.
fn title(game: &str) -> (&'static str, &'static str) {
    match game {
        "fm5" => ("2067126551", "Forza Motorsport 5"),
        _ => ("446059611", "Forza Horizon 2"),
    }
}

/// One player's userpresence record: online with the title and its rich presence, else `Offline`.
pub fn presence_record(xuid: u64, online: bool, game: &str, lang: Lang, at_ms: i64) -> Json {
    if !online {
        return json!({ "xuid": xuid.to_string(), "state": "Offline" });
    }
    json!({
        "xuid": xuid.to_string(),
        "state": "Online",
        "devices": [{
            "type": "XboxOne",
            "titles": [{
                "id": title(game).0,
                "name": title(game).1,
                "placement": "Full",
                "state": "Active",
                "lastModified": fi_protocol::instant::format_unix_ms(at_ms).unwrap_or_default(),
                "activity": { "richPresence": rich_presence_text(lang) },
            }],
        }],
    })
}

/// Answers an Xbox Live JSON request, or `None` when it is not one of these.
pub async fn answer(node: &Node, req: &GameRequest<'_>) -> Result<Option<Response>, ApiError> {
    let (host, path, method) = (req.host, req.path, req.method);
    let caller = req.caller;
    let me = caller.xuid;
    let game = caller.game.as_str();
    let body = || serde_json::from_slice::<Json>(req.body).unwrap_or(Json::Null);
    let reply = match host {
        "profile.xboxlive.com" if path.ends_with("/profile/settings/people/People") => {
            let users: Vec<Json> = if own_graph(path, me) {
                let wanted = wanted_settings(
                    query_param(req.query, "settings")
                        .unwrap_or_default()
                        .split(','),
                );
                friends(node, caller)
                    .iter()
                    .map(|f| profile_user(f.xuid, Some(&forza::game_tag(&f.gamertag)), &wanted))
                    .collect()
            } else {
                Vec::new()
            };
            json!({ "profileUsers": users })
        }
        "profile.xboxlive.com" if path.ends_with("/profile/settings") => {
            let (ids, wanted) = if method == Method::POST {
                let b = body();
                let ids: Vec<u64> = b["userIds"]
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .take(MAX_USERS)
                            .filter_map(|v| match v {
                                Json::String(s) => s.parse().ok(),
                                other => other.as_u64(),
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                let names: Vec<String> = b["settings"]
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .filter_map(|v| v.as_str().map(str::to_owned))
                            .collect()
                    })
                    .unwrap_or_default();
                (ids, wanted_settings(names.iter().map(String::as_str)))
            } else {
                let id = if path.contains("/users/me/") {
                    Some(me)
                } else {
                    path_xuid(path)
                };
                let names = query_param(req.query, "settings").unwrap_or_default();
                (id.into_iter().collect(), wanted_settings(names.split(',')))
            };
            let ids: Vec<u64> = ids.into_iter().take(MAX_USERS).collect();
            let list = friends(node, caller);
            let users: Vec<Json> = name_of(node, caller, &list, ids)
                .await?
                .into_iter()
                .map(|(x, name)| {
                    let tag = name.map(|n| forza::game_tag(&n));
                    profile_user(x, tag.as_deref(), &wanted)
                })
                .collect();
            json!({ "profileUsers": users })
        }
        "social.xboxlive.com" if path.ends_with("/people") => {
            let max = query_param(req.query, "maxItems")
                .and_then(|v| v.parse::<usize>().ok())
                .filter(|n| *n > 0)
                .map_or(MAX_FRIENDS, |n| n.min(MAX_FRIENDS));
            let people: Vec<Json> = if own_graph(path, me) {
                friends(node, caller)
                    .iter()
                    .take(max)
                    .map(|f| {
                        json!({
                            "xuid": f.xuid.to_string(),
                            "isFavorite": false,
                            "isFollowingCaller": true,
                            "socialNetworks": [],
                        })
                    })
                    .collect()
            } else {
                Vec::new()
            };
            json!({ "totalCount": people.len(), "people": people })
        }
        "client-strings.xboxlive.com" if path.ends_with("/strings/validate") => {
            let n = body()["stringstoVerify"]
                .as_array()
                .map(Vec::len)
                .unwrap_or(0)
                .min(MAX_STRINGS);
            let results: Vec<Json> = (0..n)
                .map(|_| json!({ "resultCode": 0, "offendingString": "" }))
                .collect();
            json!({ "verifyStringResult": results })
        }
        "userpresence.xboxlive.com"
            if path.ends_with("/devices/current/titles/current")
                && matches!(*method, Method::POST | Method::PUT | Method::DELETE) =>
        {
            json!({})
        }
        "userpresence.xboxlive.com" if path.ends_with("/groups/People") => {
            if !own_graph(path, me) {
                return Ok(Some(json_response(&Json::Array(Vec::new()))));
            }
            let now = super::now_ms();
            Json::Array(
                friends(node, caller)
                    .iter()
                    .map(|f| presence_record(f.xuid, f.online, game, req.lang, now))
                    .collect(),
            )
        }
        "userpresence.xboxlive.com" if method == Method::GET && path.ends_with(')') => {
            let Some(x) = path_xuid(path) else {
                return Ok(None);
            };
            let now = super::now_ms();
            let on = x == me
                || friends(node, caller)
                    .iter()
                    .any(|f| f.xuid == x && f.online);
            presence_record(x, on, game, req.lang, if on { now } else { 0 })
        }
        gamerpic::HOST if method == Method::GET => {
            let xuid: u64 = query_param(req.query, "xuid")
                .and_then(|v| v.parse().ok())
                .ok_or_else(|| ApiError::invalid("xuid", "the picture's xuid is required"))?;
            let mut r = (StatusCode::OK, gamerpic::identicon(xuid, gamerpic::SIZE)).into_response();
            r.headers_mut()
                .insert(header::CONTENT_TYPE, HeaderValue::from_static("image/png"));
            r.headers_mut().insert(
                header::CACHE_CONTROL,
                HeaderValue::from_static("private, max-age=86400"),
            );
            return Ok(Some(r));
        }
        _ => return Ok(None),
    };
    Ok(Some(json_response(&reply)))
}
