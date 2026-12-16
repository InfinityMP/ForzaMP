//! Today's handlers of the four free-roam hosts (a copy of `fi_surfaces::game::freeroam`'s
//! `gameserver`, `mpsd` and `smartmatch`, MATCHMAKING_API.md §4a), over the in-memory [`Store`]
//! and the caller's lobby instead of SQL and worlds. The answers are byte for byte the
//! platform's: the emulated services' own statuses (200, 201, 204, 404 `{}`) with an `ETag`, and
//! the refusals `GAME.NOT_SERVED` (404), `REQUEST.INVALID` (400), `REQUEST.TOO_LARGE` (413) and
//! 503 `SERVICE.UNAVAILABLE` `Retry-After: 5` for a FreeRoam ticket with no world for the caller.
//!
//! "The caller's world" (§4a) is the caller's lobby: the one it hosts (`127.0.0.1:<port>`), the
//! one it holds a seat in (the host's address hint, or the Official Lobby's address), and for a
//! seatless caller's FreeRoam ticket the §7.1 placement ([`World::for_ticket`]). There is no
//! automatic choice and no fixed fallback world (OD-144: one behaviour). The platform's private
//! official worlds (CR-S96) and official group worlds (OD-213) have no counterpart on the VM.

use super::doc::{self, CARMEET_HOPPER, FREEROAM_HOPPER, Me, ROADTRIP_HOPPER, SessionProfile};
use super::store::{Ended, SessionKey, Store, is_invite_name, key_part};
use crate::error::ApiError;
use crate::hub::InGameSession;
use fi_protocol::ErrorCode;
use serde_json::{Value, json};
use std::net::SocketAddr;

/// Largest body, and largest session document once merged (serialized).
pub const MAX_DOC: usize = 128 << 10;

/// The game server directory.
pub const GAMESERVERDS: &str = "gameserverds";
/// The game server manager (clusters).
pub const GAMESERVERMS: &str = "gameserverms";
/// The multiplayer session directory.
pub const SESSIONDIRECTORY: &str = "sessiondirectory";
/// SmartMatch.
pub const MOMATCH: &str = "momatch";
/// SmartMatch under FH3's host name (the session profile's `smartmatch_host`).
pub const SMARTMATCH: &str = "smartmatch";

/// How a world was chosen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Via {
    /// The caller hosts it.
    Hosting,
    /// The caller holds a seat in it.
    Seat,
    /// §7.1: in-game matchmaking placed the caller in an Official Lobby just now.
    Placed,
}

/// Where the caller's game connects.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Route {
    /// The address the game is handed.
    pub addr: SocketAddr,
    /// The lobby.
    pub lobby_id: String,
    /// How it was chosen.
    pub via: Via,
}

/// What the handlers need of the caller's lobby state.
pub trait World {
    /// Whether the caller hosts or holds a seat (the forward's gate, LOBBY_API.md §8).
    fn seated(&self) -> bool;
    /// The caller's current world: the lobby it hosts, else the one it is seated in.
    fn current(&mut self) -> Option<Route>;
    /// A ticket's world: the current one (its reservation gets its arrival), else the §7.1
    /// placement into an open official lobby of `activity` (`freeroam`, `carmeet` or `roadtrip`);
    /// a refusal (the `lobby.request` bucket) is the caller's. A seat in an open lobby of another
    /// activity stays for now: the route is the lobby [`World::take_ticket`] would move it to.
    fn for_ticket(&mut self, activity: &str) -> Result<Option<Route>, ApiError>;
    /// The game reads its found ticket and leaves its old world next: a seat in an open lobby of
    /// another activity moves to one of `activity`. `false`: none has a free seat now, the seat
    /// stays.
    fn take_ticket(&mut self, activity: &str) -> Result<bool, ApiError>;
    /// The lobby new rows belong to.
    fn lobby(&self) -> Option<String>;
    /// The game's own private session create (SEAT_API.md §15.7, CR-S174): the caller leads a new
    /// private lobby and holds a new seat in it before the write is stored; a refusal (no spare,
    /// the `lobby_act` bucket) is the caller's and changes nothing.
    fn private_create(&mut self, session: InGameSession) -> Result<(), ApiError>;
    /// Whether `key` is the in-game session of the private lobby the caller holds a seat in.
    fn shares(&self, key: &SessionKey) -> bool;
    /// The caller left that lobby in game: its seat ends (`left`); `deleted`: the creator
    /// deleted the session, which the lobby no longer names.
    fn left_in_game(&mut self, deleted: bool);
}

/// The caller, as the VM session names it for its game.
#[derive(Clone, Debug)]
pub struct Caller {
    /// The session's game.
    pub game: String,
    /// The profile id for that game (the owner of its sessions and tickets).
    pub profile_id: uuid::Uuid,
    /// The XUID for that game.
    pub xuid: i64,
    /// The registered name.
    pub gamertag: String,
    /// The VM session (the device token is stable for it).
    pub sid: uuid::Uuid,
}

impl Caller {
    fn owner(&self) -> String {
        self.profile_id.to_string()
    }

    fn me(&self) -> Me {
        Me {
            xuid: self.xuid,
            gamertag: doc::game_tag(Some(&self.gamertag), self.xuid),
            device_token: doc::device_token(self.sid, self.profile_id),
            title_id: SessionProfile::of(&self.game).title_id,
        }
    }
}

/// One forwarded request.
#[derive(Clone, Copy, Debug)]
pub struct Request<'a> {
    /// `{host}` of the forward (one of `fi_protocol::lobby::FREEROAM_HOSTS`).
    pub host: &'a str,
    /// Upper-case method.
    pub method: &'a str,
    /// The path, with its leading `/`.
    pub path: &'a str,
    /// The body.
    pub body: &'a [u8],
}

/// An emulated service's own answer.
#[derive(Clone, Debug, PartialEq)]
pub enum Answer {
    /// JSON with its `ETag`.
    Json {
        /// Status.
        status: u16,
        /// Body (server-only fields still in; the route strips them).
        body: Value,
        /// The `ETag` value (a session's revision).
        etag: i64,
    },
    /// 204, no body.
    NoContent,
}

fn json_answer(status: u16, body: Value, etag: i64) -> Answer {
    Answer::Json { status, body, etag }
}

/// The service's own 404: no such session or ticket for the caller.
fn missing() -> Answer {
    json_answer(404, json!({}), 0)
}

fn full_host(host: &str) -> String {
    format!("{host}.xboxlive.com")
}

/// 404 `GAME.NOT_SERVED {host, …}` (the full host name, as the platform answers it).
fn not_served(host: &str, extra: Option<(&str, &str)>) -> ApiError {
    let mut details = json!({ "host": full_host(host) });
    if let Some((k, v)) = extra {
        details[k] = json!(v);
    }
    ApiError::new(ErrorCode::GameNotServed).details(details)
}

fn too_large() -> ApiError {
    ApiError::new(ErrorCode::RequestTooLarge)
}

fn check_storable(d: &Value) -> Result<(), ApiError> {
    doc::storable(d, MAX_DOC).map_err(|e| match e {
        doc::Unstorable::Nul => ApiError::invalid("body"),
        doc::Unstorable::TooLarge => too_large(),
    })
}

fn segments(path: &str) -> Vec<&str> {
    path.split('/').filter(|s| !s.is_empty()).collect()
}

/// Whether a seatless caller may make this request (LOBBY_API.md §7.1): SmartMatch (the
/// placement ticket and its polls), the stateless game server directory, the sessions listing
/// the game's own ticket sessions (the profile's [`doc::TicketTemplates`]; FH2: `_qos`), which
/// it writes before it asks for a ticket, and its party sessions (`party_templates`; FH3:
/// `LobbySession`), which it writes before those.
fn seatless_ok(req: &Request<'_>, p: &SessionProfile) -> bool {
    match req.host {
        MOMATCH | GAMESERVERDS => true,
        SMARTMATCH => p.smartmatch_host,
        SESSIONDIRECTORY => {
            let parts = segments(req.path);
            let listing = req.method == "GET"
                && parts
                    .last()
                    .is_some_and(|p| p.eq_ignore_ascii_case("sessions"));
            let session_of = |matches: &dyn Fn(&str) -> bool| {
                parts.len() == 6
                    && parts[2].eq_ignore_ascii_case("sessiontemplates")
                    && matches(parts[3])
                    && parts[4].eq_ignore_ascii_case("sessions")
            };
            let ticket_session = session_of(&|t| p.ticket_templates.matches(t));
            let party_session = session_of(&|t| p.is_party(t));
            listing || ticket_session || party_session || is_handles_query(req, p)
        }
        _ => false,
    }
}

/// A request on the activity handles (`POST /handles`, `POST /handles/query`,
/// `DELETE /handles/{id}`), for a game whose profile answers them.
fn is_handles_query(req: &Request<'_>, p: &SessionProfile) -> bool {
    let parts = segments(req.path);
    let handles = parts
        .first()
        .is_some_and(|x| x.eq_ignore_ascii_case("handles"));
    p.handles_query
        && handles
        && match (req.method, parts.len()) {
            ("POST", 1) => true,
            ("POST", 2) => parts[1].eq_ignore_ascii_case("query"),
            ("DELETE", 2) => !parts[1].eq_ignore_ascii_case("query"),
            _ => false,
        }
}

/// The activity handles: set (one per caller, replacing its earlier one), query by owner XUID
/// (each with its session's related info), delete. Nothing else is published.
fn handles(
    store: &mut Store,
    req: &Request<'_>,
    caller: &Caller,
    p: &SessionProfile,
    now: i64,
) -> Result<Answer, ApiError> {
    let parts = segments(req.path);
    let owner = caller.owner();
    if req.method == "DELETE" {
        store.drop_handle(&owner, parts[1]);
        return Ok(Answer::NoContent);
    }
    if req.body.len() > MAX_DOC {
        return Err(too_large());
    }
    let body: Value = serde_json::from_slice(req.body).map_err(|_| ApiError::invalid("body"))?;
    if !body["type"]
        .as_str()
        .is_some_and(|t| t.eq_ignore_ascii_case("activity"))
    {
        return Err(ApiError::invalid("type"));
    }
    if parts.len() == 2 {
        let xuids: Vec<String> = body["owners"]["xuids"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|x| match x {
                        Value::String(s) => Some(s.clone()),
                        Value::Number(n) => Some(n.to_string()),
                        _ => None,
                    })
                    .take(100)
                    .collect()
            })
            .unwrap_or_default();
        let results: Vec<Value> = store
            .handles_of(&xuids)
            .into_iter()
            .map(|mut h| {
                h["relatedInfo"] = related_info(store, caller, p, &h["sessionRef"], now);
                h
            })
            .collect();
        return Ok(json_answer(200, json!({ "results": results }), 1));
    }
    let r = &body["sessionRef"];
    let (Some(scid), Some(template), Some(name)) = (
        r["scid"].as_str(),
        r["templateName"].as_str(),
        r["name"].as_str(),
    ) else {
        return Err(ApiError::invalid("sessionRef"));
    };
    SessionKey::new(&caller.game, scid, template, name)
        .ok_or_else(|| ApiError::invalid("sessionRef"))?;
    let handle = json!({
        "id": uuid::Uuid::new_v4().to_string(),
        "type": "activity",
        "version": 1,
        "sessionRef": { "scid": scid, "templateName": template, "name": name },
        "titleId": p.title_id,
        "ownerXuid": caller.xuid.to_string(),
        "createTime": doc::iso_ms(now),
    });
    store
        .set_handle(&owner, handle.clone())
        .map_err(|_| ApiError::unavailable())?;
    Ok(json_answer(201, handle, 1))
}

/// A handle's `relatedInfo`: its session's visibility, join restriction and member counts.
fn related_info(store: &Store, caller: &Caller, p: &SessionProfile, r: &Value, now: i64) -> Value {
    let key = SessionKey::new(
        &caller.game,
        r["scid"].as_str().unwrap_or_default(),
        r["templateName"].as_str().unwrap_or_default(),
        r["name"].as_str().unwrap_or_default(),
    );
    let Some(d) = key.and_then(|k| store.live(&k, now)).map(|s| &s.doc) else {
        return json!({ "closed": true, "membersCount": 0 });
    };
    json!({
        "visibility": d["constants"]["system"]["visibility"].as_str().unwrap_or("open"),
        "joinRestriction": d["properties"]["system"]["joinRestriction"].as_str().unwrap_or("none"),
        "closed": false,
        "maxMembersCount": d["constants"]["system"]["maxMembersCount"].as_i64().unwrap_or(i64::from(p.max_members)),
        "membersCount": d["membersInfo"]["count"].as_i64().unwrap_or(0),
    })
}

/// A ticket session's reply that still has no SmartMatch result carries a `nextTimer` a second
/// ahead ([`doc::awaits_result`]), so the game reads it again; other answers are left as they are.
fn polled(answer: Answer, p: &SessionProfile, key: &SessionKey, now: i64) -> Answer {
    match answer {
        Answer::Json {
            status,
            mut body,
            etag,
        } if (status == 200 || status == 201)
            && body.get("members").is_some()
            && doc::awaits_result(p, &key.template, &key.name, &body) =>
        {
            doc::set_poll_timer(&mut body, now);
            Answer::Json { status, body, etag }
        }
        other => other,
    }
}

/// A session document reply with its root `changeNumber` (the session's change number, which rises
/// with each revision and across server restarts), for a game whose profile writes it; other
/// answers (listings, handles, 204, 404) are left as they are.
fn numbered(
    answer: Answer,
    p: &SessionProfile,
    store: &Store,
    req: &Request<'_>,
    caller: &Caller,
    now: i64,
) -> Answer {
    match answer {
        Answer::Json {
            status,
            mut body,
            etag,
        } if p.change_number && etag > 0 && body.get("members").is_some() => {
            let parts = segments(req.path);
            let change = (parts.len() >= 6)
                .then(|| SessionKey::new(&caller.game, parts[1], parts[3], parts[5]))
                .flatten()
                .and_then(|k| store.change_of(&k, now))
                .unwrap_or(etag);
            if let Some(o) = body.as_object_mut() {
                o.insert("changeNumber".into(), Value::from(change));
            }
            Answer::Json { status, body, etag }
        }
        other => other,
    }
}

/// One forwarded request at `now` (Unix ms).
pub fn handle(
    store: &mut Store,
    world: &mut dyn World,
    req: &Request<'_>,
    caller: &Caller,
    now: i64,
) -> Result<Answer, ApiError> {
    let p = SessionProfile::of(&caller.game);
    if !world.seated() && !seatless_ok(req, p) {
        return Err(ApiError::unavailable());
    }
    match req.host {
        GAMESERVERDS => directory(req, p),
        GAMESERVERMS => clusters(store, world, req, caller, p, now),
        SESSIONDIRECTORY => sessions(store, world, req, caller, p, now)
            .map(|a| numbered(a, p, store, req, caller, now)),
        // SmartMatch of the games whose profile has it (FH2: car meet, Road Trip, its hoppers).
        MOMATCH if p.smartmatch => smartmatch(store, world, req, caller, p, now),
        SMARTMATCH if p.smartmatch && p.smartmatch_host => {
            smartmatch(store, world, req, caller, p, now)
        }
        _ => Err(not_served(req.host, None)),
    }
}

// ---- gameserverds, gameserverms ---------------------------------------------------------------

/// The game server directory: the paths the profile declares ([`SessionProfile::directory`]; FH2,
/// FM5: `…/variants`, `/qosservers`; FH3: `…/deployments`, `/xplatqosservers`), any other 404.
fn directory(req: &Request<'_>, p: &SessionProfile) -> Result<Answer, ApiError> {
    match doc::directory_answer(p.directory, req.path) {
        Some(doc::Directory::Variants) => Ok(json_answer(200, doc::variants(p), 1)),
        Some(doc::Directory::QosServers) => Ok(json_answer(200, doc::qos_servers(p), 1)),
        Some(doc::Directory::Deployments) => Ok(json_answer(200, doc::deployments(p), 1)),
        None => Err(not_served(req.host, None)),
    }
}

fn clusters(
    store: &mut Store,
    world: &mut dyn World,
    req: &Request<'_>,
    caller: &Caller,
    p: &SessionProfile,
    now: i64,
) -> Result<Answer, ApiError> {
    if req.method != "POST" || !req.path.ends_with("/clusters") {
        return Err(not_served(req.host, None));
    }
    if req.body.len() > MAX_DOC {
        return Err(too_large());
    }
    let body: Value = serde_json::from_slice(req.body).unwrap_or(Value::Null);
    let session = body["sessionId"].as_str().unwrap_or("");
    let last = session.rsplit('/').next().unwrap_or("");
    let addr = world.current().map(|r| r.addr);
    let owner = caller.owner();
    if let Some(name) = key_part(last)
        && let Some(key) = store.own_named(&caller.game, &owner, &name, now)
        && let Some(s) = store.live(&key, now)
    {
        let mut session = s.doc.clone();
        let location = doc::location_of(&session, p);
        doc::set_server(&mut session, doc::server_entry(addr, &location));
        check_storable(&session)?;
        store
            .save(&key, &owner, None, session, false, now)
            .map_err(|_| ApiError::unavailable())?;
    }
    Ok(json_answer(200, doc::cluster(addr, p), 1))
}

// ---- sessiondirectory --------------------------------------------------------------------------

fn sessions(
    store: &mut Store,
    world: &mut dyn World,
    req: &Request<'_>,
    caller: &Caller,
    p: &SessionProfile,
    now: i64,
) -> Result<Answer, ApiError> {
    let parts = segments(req.path);
    if is_handles_query(req, p) {
        return handles(store, req, caller, p, now);
    }
    if !parts
        .first()
        .is_some_and(|p| p.eq_ignore_ascii_case("serviceconfigs"))
    {
        return Err(not_served(req.host, None));
    }
    // FM5 names its own service config only (FM5_LOBBIES.md §3); FH2 any, as the Beta.
    if let Some(scid) = parts.get(1)
        && !p.accepts_scid(scid)
    {
        return Err(not_served(req.host, None));
    }
    // FM5's leave (`DELETE …/sessions/{name}/members/me`): the caller's `members.me` null.
    if p.member_leave_path
        && req.method == "DELETE"
        && parts.len() == 8
        && parts[2].eq_ignore_ascii_case("sessiontemplates")
        && parts[4].eq_ignore_ascii_case("sessions")
        && parts[6].eq_ignore_ascii_case("members")
        && parts[7].eq_ignore_ascii_case("me")
    {
        let key = SessionKey::new(&caller.game, parts[1], parts[3], parts[5])
            .ok_or_else(|| ApiError::invalid("path"))?;
        let leave = br#"{"members":{"me":null}}"#;
        let named = (parts[1], parts[3], parts[5]);
        return write(store, world, caller, p, &key, named, leave, true, now)
            .map(|_| Answer::NoContent);
    }
    // The sessions a user is in: always none (an earlier run's sessions made the game try to
    // rejoin them at start).
    if req.method == "GET"
        && parts
            .last()
            .is_some_and(|p| p.eq_ignore_ascii_case("sessions"))
    {
        return Ok(json_answer(200, json!({ "results": [] }), 1));
    }
    if parts.len() != 6
        || !parts[2].eq_ignore_ascii_case("sessiontemplates")
        || !parts[4].eq_ignore_ascii_case("sessions")
    {
        return Err(not_served(req.host, None));
    }
    let key = SessionKey::new(&caller.game, parts[1], parts[3], parts[5])
        .ok_or_else(|| ApiError::invalid("path"))?;
    let owner = caller.owner();
    match req.method {
        "GET" => {
            if let Some((mut d, revision)) = store.read_own(&key, &owner, now) {
                let mut revision = revision;
                if p.is_party(&key.template)
                    && doc::drop_passed_timer(&mut d, now)
                    && p.change_number
                {
                    // The read after a party write: the stored session loses its timer and its
                    // revision rises once, so this read returns the next number and the next
                    // one the same.
                    if let Some(r) = store.set_doc(&key, &owner, d.clone(), now) {
                        revision = r;
                    }
                }
                return Ok(polled(json_answer(200, d, revision), p, &key, now));
            }
            if let Some((mut d, revision)) = store.read_invite(&key, caller.xuid, now) {
                as_seen_by(world, caller, p, &mut d);
                return Ok(json_answer(200, d, revision));
            }
            if world.shares(&key) {
                return shared_read(store, world, caller, p, &key, now);
            }
            Ok(missing())
        }
        "DELETE" => {
            let shared = world.shares(&key);
            Ok(match store.end(&key, &owner, now) {
                Ended::Foreign => missing(),
                Ended::Ended => {
                    if shared {
                        world.left_in_game(true);
                    }
                    Answer::NoContent
                }
                Ended::Missing => Answer::NoContent,
            })
        }
        "PUT" | "POST" => {
            if req.body.len() > MAX_DOC {
                return Err(too_large());
            }
            let named = (parts[1], parts[3], parts[5]);
            write(store, world, caller, p, &key, named, req.body, false, now)
                .map(|a| polled(a, p, &key, now))
        }
        _ => Err(not_served(req.host, None)),
    }
}

/// `PUT`/`POST …/sessions/{name}`: merge into the caller's session (created when it does not
/// exist), fill a game session's server, count the members. `leave_only`: FM5's member leave,
/// which never creates a session. `named`: (scid, template, name) as the path named them.
///
/// The game's own private session create (`doc::is_private_create` on a new session) makes the
/// caller's private lobby first (SEAT_API.md §15.7), so the stored session belongs to it and its
/// server is that lobby's. A leave (`members.me: null`) of the in-game session of the caller's
/// private lobby ends the caller's seat there.
#[allow(clippy::too_many_arguments)]
fn write(
    store: &mut Store,
    world: &mut dyn World,
    caller: &Caller,
    p: &SessionProfile,
    key: &SessionKey,
    named: (&str, &str, &str),
    body: &[u8],
    leave_only: bool,
    now: i64,
) -> Result<Answer, ApiError> {
    let raw: &[u8] = if body.is_empty() { b"{}" } else { body };
    let Ok(Value::Object(body)) = serde_json::from_slice::<Value>(raw) else {
        return Err(ApiError::invalid("body"));
    };
    let wants_me = body
        .get("members")
        .and_then(|m| m.get("me"))
        .is_some_and(Value::is_object);
    let leaving = body
        .get("members")
        .and_then(|m| m.get("me"))
        .is_some_and(Value::is_null);
    let owner = caller.owner();
    let existing = store.live(key, now).cloned();
    let shared = world.shares(key);
    if leave_only && existing.is_none() {
        if shared {
            world.left_in_game(false);
        }
        return Ok(Answer::NoContent);
    }
    if let Some(e) = &existing
        && e.owner != owner
    {
        let member = doc::member_of(&e.doc, caller.xuid).is_some();
        if shared {
            if leaving && !member {
                world.left_in_game(false);
                return Ok(missing());
            }
            let mut e = e.clone();
            if !member {
                // A lobby member's first write: added as an inactive member, as at a first read.
                doc::invite(&mut e.doc, &caller.me(), &doc::iso_ms(now));
            }
            let answer = member_write(store, world, caller, p, key, e, body, now)?;
            if leaving {
                world.left_in_game(false);
            }
            return Ok(answer);
        }
        if is_invite_name(&key.name) && member {
            return member_write(store, world, caller, p, key, e.clone(), body, now);
        }
        return Ok(missing());
    }
    let created = existing.is_none();
    if created && !leave_only && doc::is_private_create(p, &key.template, &key.name, &body) {
        world.private_create(InGameSession {
            key: key.clone(),
            scid: named.0.to_owned(),
            template: named.1.to_owned(),
            name: named.2.to_owned(),
        })?;
    }
    let stamp = doc::iso_ms(now);
    let mut session = match existing {
        Some(e) => e.doc,
        None => doc::new_session(p, uuid::Uuid::new_v4(), &stamp),
    };
    let me = if wants_me {
        caller.me()
    } else {
        Me {
            xuid: caller.xuid,
            gamertag: String::new(),
            device_token: String::new(),
            title_id: p.title_id,
        }
    };
    doc::apply_write(&mut session, body, &me, &stamp);
    if p.is_party(&key.template) {
        // A party session never gets a server; its timer makes the game read it once more.
        doc::clear_server(&mut session);
        doc::set_party_timer(&mut session, now);
    } else if doc::is_car_meet_ticket_session(p, &key.template, &session) {
        // A car meet ticket session never gets a server.
        doc::clear_server(&mut session);
    } else if let Some(location) = doc::needs_server(&session, p) {
        let route = world.current();
        doc::set_server(
            &mut session,
            doc::server_entry(route.map(|r| r.addr), &location),
        );
    }
    doc::count_members(&mut session);
    check_storable(&session)?;
    let revision = store
        .save(key, &owner, world.lobby(), session.clone(), created, now)
        .map_err(|_| ApiError::unavailable())?;
    if leaving && shared {
        world.left_in_game(false);
    }
    Ok(json_answer(
        if created { 201 } else { 200 },
        session,
        revision,
    ))
}

/// A lobby member's read of its private lobby's in-game session (SEAT_API.md §15.7): added as an
/// inactive member at its first read (a write of the creator's session), then shown as an invite
/// session's member sees it (its own route, itself first).
fn shared_read(
    store: &mut Store,
    world: &mut dyn World,
    caller: &Caller,
    p: &SessionProfile,
    key: &SessionKey,
    now: i64,
) -> Result<Answer, ApiError> {
    let Some(s) = store.live(key, now).cloned() else {
        return Ok(missing());
    };
    let mut d = s.doc;
    let mut revision = s.revision;
    if doc::member_of(&d, caller.xuid).is_none() {
        doc::invite(&mut d, &caller.me(), &doc::iso_ms(now));
        doc::count_members(&mut d);
        check_storable(&d)?;
        revision = store
            .save(key, &s.owner, None, d.clone(), false, now)
            .map_err(|_| ApiError::unavailable())?;
    }
    as_seen_by(world, caller, p, &mut d);
    Ok(json_answer(200, d, revision))
}

/// Most bytes of a member's own `properties.custom` in an invite session.
const MEMBER_CUSTOM_MAX: usize = 4096;

/// A member's write to a car meet invite session it does not own (§3.8): from its own
/// `members.me`, its `properties.system` and `custom` and its `constants.system` but the identity;
/// its gamertag and device token are the server's. The owner keeps the session.
#[allow(clippy::too_many_arguments)]
fn member_write(
    store: &mut Store,
    world: &mut dyn World,
    caller: &Caller,
    p: &SessionProfile,
    key: &SessionKey,
    existing: super::store::Session,
    body: serde_json::Map<String, Value>,
    now: i64,
) -> Result<Answer, ApiError> {
    let sent = body
        .get("members")
        .and_then(|m| m.get("me"))
        .cloned()
        .unwrap_or(Value::Null);
    let me = caller.me();
    let mut session = existing.doc;
    let stamp = doc::iso_ms(now);
    let leaving = body
        .get("members")
        .and_then(|m| m.get("me"))
        .is_some_and(Value::is_null);
    if leaving {
        let mut only_me = serde_json::Map::new();
        only_me.insert("members".into(), json!({ "me": null }));
        doc::apply_write(&mut session, only_me, &me, &stamp);
    } else if sent.is_object() {
        let mut system = serde_json::Map::new();
        if let Some(sent_system) = sent["properties"]["system"].as_object()
            && Value::Object(sent_system.clone()).to_string().len() <= MEMBER_CUSTOM_MAX
        {
            system = sent_system.clone();
        }
        system.retain(|field, v| match field.as_str() {
            "active" | "ready" => v.is_boolean(),
            _ => true,
        });
        let mut properties = json!({ "system": system });
        let custom = &sent["properties"]["custom"];
        if custom.is_object() && custom.to_string().len() <= MEMBER_CUSTOM_MAX {
            properties["custom"] = custom.clone();
        }
        let mut entry = json!({ "properties": properties });
        if let Some(constants) = sent["constants"]["system"].as_object()
            && Value::Object(constants.clone()).to_string().len() <= MEMBER_CUSTOM_MAX
        {
            let mut constants = constants.clone();
            constants.remove("xuid");
            constants.remove("index");
            entry["constants"] = json!({ "system": constants });
        }
        let mut only_me = serde_json::Map::new();
        only_me.insert("members".into(), json!({ "me": entry }));
        doc::apply_write(&mut session, only_me, &me, &stamp);
        if let Some(index) = doc::member_of(&session, caller.xuid)
            && let Some(slot) = session["members"].get_mut(&index)
        {
            slot["gamertag"] = json!(me.gamertag);
            slot["deviceToken"] = json!(me.device_token);
        }
    }
    // A member claiming the host role: kept as that member's own claim, shown back only in its
    // own view; the Lobby Engine hosts the session.
    if let Some(claim) = body
        .get("properties")
        .and_then(|p| p.get("system"))
        .and_then(|s| s.get("host"))
        .and_then(Value::as_str)
        .filter(|h| h.len() <= 64)
    {
        session[doc::FI_HOST_CLAIMS][caller.xuid.to_string()] = json!(claim);
    }
    doc::count_members(&mut session);
    check_storable(&session)?;
    let revision = store
        .save(key, &existing.owner, None, session.clone(), false, now)
        .map_err(|_| ApiError::unavailable())?;
    let location = doc::location_of(&session, p);
    let route = world.current();
    doc::set_server(
        &mut session,
        doc::server_entry(route.map(|r| r.addr), &location),
    );
    doc::reader_first(&mut session, caller.xuid);
    doc::fill_member_addresses(&mut session, Some(caller.xuid));
    Ok(json_answer(200, session, revision))
}

/// An invite session as a member reads it: the server entry names the member's own route.
fn as_seen_by(world: &mut dyn World, caller: &Caller, p: &SessionProfile, session: &mut Value) {
    let route = world.current();
    let location = doc::location_of(session, p);
    doc::set_server(session, doc::server_entry(route.map(|r| r.addr), &location));
    doc::reader_first(session, caller.xuid);
    doc::fill_member_addresses(session, Some(caller.xuid));
}

// ---- momatch -----------------------------------------------------------------------------------

fn smartmatch(
    store: &mut Store,
    world: &mut dyn World,
    req: &Request<'_>,
    caller: &Caller,
    p: &SessionProfile,
    now: i64,
) -> Result<Answer, ApiError> {
    let parts = segments(req.path);
    // serviceconfigs, scid, hoppers, hopper [, tickets [, id] | stats]
    if parts.len() < 4
        || parts.len() > 6
        || !parts[0].eq_ignore_ascii_case("serviceconfigs")
        || !parts[2].eq_ignore_ascii_case("hoppers")
    {
        return Err(not_served(req.host, None));
    }
    let (scid, hopper) = (parts[1], parts[3]);
    let what = parts.get(4).map(|p| p.to_ascii_lowercase());
    let owner = caller.owner();
    match (req.method, what.as_deref(), parts.get(5).copied()) {
        ("POST", None, None) => create(store, world, req, caller, p, scid, hopper, now),
        ("GET", Some("stats"), None) => {
            let population =
                key_part(hopper).map_or(0, |h| store.population(&caller.game, &h, now));
            Ok(json_answer(
                200,
                json!({ "name": hopper, "waitTime": 0, "population": population }),
                1,
            ))
        }
        ("GET", Some("tickets"), Some(id)) => {
            let details = uuid::Uuid::parse_str(id)
                .ok()
                .and_then(|id| store.ticket_details(&caller.game, &id.to_string(), &owner, now));
            Ok(match details {
                Some(mut d) => {
                    if !world.take_ticket(activity_of(hopper))? {
                        // The game asks again in a few seconds.
                        d["ticketStatus"] = json!("searching");
                    }
                    json_answer(200, d, 1)
                }
                None => missing(),
            })
        }
        ("DELETE", Some("tickets"), id) => {
            if let Some(Ok(id)) = id.map(uuid::Uuid::parse_str) {
                store.end_ticket(&caller.game, &id.to_string(), &owner, now);
            }
            Ok(Answer::NoContent)
        }
        _ => Err(not_served(req.host, None)),
    }
}

/// The activity a hopper's players meet in: a car meet's, a Road Trip's, else free roam (also any
/// hopper of a game whose lobby is the world).
fn activity_of(hopper: &str) -> &'static str {
    if hopper.eq_ignore_ascii_case(CARMEET_HOPPER) {
        "carmeet"
    } else if hopper.eq_ignore_ascii_case(ROADTRIP_HOPPER) {
        "roadtrip"
    } else {
        "freeroam"
    }
}

/// `POST …/hoppers/{hopper}`: a ticket, found at once.
#[allow(clippy::too_many_arguments)]
fn create(
    store: &mut Store,
    world: &mut dyn World,
    req: &Request<'_>,
    caller: &Caller,
    p: &SessionProfile,
    scid: &str,
    hopper: &str,
    now: i64,
) -> Result<Answer, ApiError> {
    let car_meet = hopper.eq_ignore_ascii_case(CARMEET_HOPPER);
    let road_trip = hopper.eq_ignore_ascii_case(ROADTRIP_HOPPER);
    // Car meets and Road Trips meet in the caller's world when it runs them, else in an official
    // lobby of that activity (the 3.x auto-join on a car meet).
    let in_world = car_meet || road_trip || p.any_hopper;
    if !hopper.eq_ignore_ascii_case(FREEROAM_HOPPER) && !in_world {
        return Err(not_served(req.host, Some(("hopper", hopper))));
    }
    if req.body.len() > MAX_DOC {
        return Err(too_large());
    }
    let request: Value = serde_json::from_slice(req.body).unwrap_or(Value::Null);
    if car_meet && request["ticketAttributes"]["Location"].is_null() {
        return Err(not_served(req.host, Some(("hopper", hopper))));
    }
    let reference = &request["ticketSessionRef"];
    let (Some(template), Some(name)) = (
        reference["templateName"].as_str(),
        reference["name"].as_str(),
    ) else {
        return Err(ApiError::invalid("ticketSessionRef"));
    };
    let ticket_scid = reference["scid"].as_str().unwrap_or(scid);
    let ticket_key = SessionKey::new(&caller.game, ticket_scid, template, name)
        .ok_or_else(|| ApiError::invalid("ticketSessionRef"))?;
    let hopper_key = hopper.to_ascii_lowercase();
    let target_template = if car_meet {
        SessionProfile::of(&caller.game).target_template
    } else {
        template
    };
    // One target per player, for every hopper (a shared one was refused by joining games).
    let target_name = format!("fh2inf-{hopper_key}-{}", uuid::Uuid::new_v4().simple());
    let target_key = SessionKey::new(&caller.game, ticket_scid, target_template, &target_name)
        .ok_or_else(|| ApiError::invalid("ticketSessionRef"))?;
    let target_ref =
        json!({ "scid": ticket_scid, "templateName": target_template, "name": target_name });
    let details = json!({
        "ticketStatus": "found",
        "waitTime": 0,
        "preserveSession": request["preserveSession"].clone(),
        "ticketSessionRef": reference.clone(),
        "targetSessionRef": target_ref,
        "ticketAttributes": request["ticketAttributes"].clone(),
    });
    check_storable(&details)?;
    let owner = caller.owner();
    // Everything the request can be refused for comes before routing: a placement takes a seat,
    // which a refused request must never hold.
    if !store.is_live_of(&ticket_key, &owner, now) {
        return Ok(missing());
    }
    // Every ticket is the caller's world when that world runs the hopper's activity, else an
    // official lobby of that activity.
    let route = world.for_ticket(activity_of(hopper))?;
    let Some(route) = route else {
        return Err(ApiError::unavailable());
    };
    let Some(ticket_session) = store.live(&ticket_key, now).filter(|s| s.owner == owner) else {
        return Ok(missing());
    };
    let mut ticket_session = ticket_session.doc.clone();
    let constants =
        ticket_session["properties"]["system"]["matchmaking"]["targetSessionConstants"].clone();
    // FreeRoam and Road Trip: the ticket session says found at once. A car meet's stays as the
    // game wrote it, except a stale `servers.matchmaking` of an earlier ticket, removed.
    let stale_found = car_meet
        && ticket_session
            .get_mut("servers")
            .and_then(Value::as_object_mut)
            .is_some_and(|servers| servers.remove("matchmaking").is_some());
    if !car_meet || stale_found {
        if !car_meet {
            doc::set_found(&mut ticket_session, &target_ref);
        }
        check_storable(&ticket_session)?;
        store
            .save(&ticket_key, &owner, None, ticket_session, false, now)
            .map_err(|_| ApiError::unavailable())?;
    }
    let stamp = doc::iso_ms(now);
    let profile = SessionProfile::of(&caller.game);
    let mut target = doc::new_target_session(profile, uuid::Uuid::new_v4(), &stamp);
    if let (Value::Object(into), Value::Object(from)) = (&mut target["constants"], constants) {
        doc::merge(into, from);
    }
    let location = doc::location_of(&target, profile);
    doc::set_server(&mut target, doc::server_entry(Some(route.addr), &location));
    doc::reserve(&mut target, &caller.me(), &stamp);
    if profile.target_joined {
        doc::mark_joined(&mut target, caller.xuid);
    }
    check_storable(&target)?;
    if store.live(&target_key, now).is_some() {
        // A 128-bit fresh name already alive: refuse rather than overwrite anyone's session.
        return Err(ApiError::unavailable());
    }
    let lobby = Some(route.lobby_id.clone());
    store
        .save(&target_key, &owner, lobby.clone(), target, true, now)
        .map_err(|_| ApiError::unavailable())?;
    let ticket_id = uuid::Uuid::new_v4().to_string();
    store
        .insert_ticket(
            &ticket_id,
            &caller.game,
            &owner,
            &hopper_key,
            details,
            lobby,
            now,
        )
        .map_err(|_| ApiError::unavailable())?;
    Ok(json_answer(
        200,
        json!({ "ticketId": ticket_id, "waitTime": 0 }),
        1,
    ))
}
