//! The seat API (SEAT_API.md; OD-253, CR-S148..S150): MKWMP's `/seat/v1`, `/privacy` and `/ping`
//! over fi-registry, with the **[FI]** differences of §0. Every refusal is the nested
//! `{"error": {code, message}}` envelope with a bare code ([`SeatError`]); every answer carrying a
//! token, a friends list or a report is `no-store`. Logs carry name keys and report ids
//! only: never a token, session key, hash, address or report text.

use super::identity::Visit;
use super::{App, ClientHash, Me, bearer};
use crate::error::SeatError;
use crate::hub::{EndReason, PlayerRoute};
use axum::body::Body;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use fi_protocol::seat::{self as st, FRIENDS_MAX, FRIENDS_WAIT_SECS, PRESENCE_TTL_MS, SeatCode};
use fi_registry::report::ReportError;
use serde::de::DeserializeOwned;
use std::time::Duration;

pub(super) fn no_store<T: serde::Serialize>(status: StatusCode, body: &T) -> Response {
    let mut r = (status, Json(body)).into_response();
    r.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    r
}

fn cors(mut r: Response) -> Response {
    r.headers_mut().insert(
        header::ACCESS_CONTROL_ALLOW_ORIGIN,
        HeaderValue::from_static("*"),
    );
    r
}

/// The body as `T`: over 16 KiB 413 `TOO_LARGE`; not the route's shape 422 `REQUEST_INVALID`;
/// not complete within 15 s 400 `REQUEST_INVALID` (SEAT_API.md §1 "Connections").
pub(super) async fn body<T: DeserializeOwned>(body: Body) -> Result<T, SeatError> {
    let bytes = super::collect(body, st::BODY_MAX_BYTES).await?;
    serde_json::from_slice(&bytes).map_err(|e| SeatError::invalid(&super::field_of(&e), false))
}

fn reads(app: &App, ip: &str) -> Result<(), SeatError> {
    let now = app.now();
    app.take_seat(|b| b.reads.take(ip, now))
}

// ---- status, ping, privacy ----------------------------------------------------------------------

/// `GET /ping` → 204 (no limit).
pub(super) async fn ping() -> StatusCode {
    StatusCode::NO_CONTENT
}

/// `GET /seat/v1/status` (§8).
pub(super) async fn status(
    State(app): State<App>,
    Extension(ClientHash(ip)): Extension<ClientHash>,
    Extension(reached): Extension<super::Reached>,
    headers: HeaderMap,
) -> Result<Response, SeatError> {
    reads(&app, &ip)?;
    let s = app.settings();
    // Owner 2026-11-23 "Use the address the player used": with no `public_address`, the host
    // this request reached (SEAT review I5) with the UDP port, never 0.0.0.0 (v1.5 §8).
    let lobby_endpoint = crate::config::udp_endpoint(
        s,
        headers.get(header::HOST).and_then(|h| h.to_str().ok()),
        reached.local,
    );
    let (boot_id, counts, lobbies) = {
        let mut hub = app.hub();
        hub.sweep_seats(app.now());
        (hub.epoch.clone(), hub.seat_counts(), hub.lobby_counts())
    };
    let status = st::SeatStatus {
        boot_id,
        name: app.name(),
        lobby_endpoint,
        seats_total: counts.total,
        seated: counts.seated,
        queued: counts.queued,
        lobbies,
        privacy: st::SeatPrivacy {
            version: app.privacy().version.clone(),
        },
        games: s.games.clone(),
        udp_port: s.udp_port,
        protocol: st::PROTOCOL,
        features: s.features.clone(),
        host_key: s.host_key.clone(),
        identity: app.identity().issuer().to_owned(),
    };
    Ok(cors(no_store(StatusCode::OK, &status)))
}

/// `GET /privacy` (§6.1): the Markdown, `ETag` = the quoted version, 304 on a match.
pub(super) async fn privacy_text(
    State(app): State<App>,
    Extension(ClientHash(ip)): Extension<ClientHash>,
    headers: HeaderMap,
) -> Result<Response, SeatError> {
    reads(&app, &ip)?;
    let policy = app.privacy();
    let etag = format!("\"{}\"", policy.version);
    let hit = headers
        .get(header::IF_NONE_MATCH)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| {
            v.split(',').any(|t| {
                let t = t.trim();
                t == "*" || t.trim_start_matches("W/") == etag
            })
        });
    let mut r = if hit {
        StatusCode::NOT_MODIFIED.into_response()
    } else {
        let mut r = (StatusCode::OK, policy.text.clone()).into_response();
        r.headers_mut().insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("text/markdown; charset=utf-8"),
        );
        r
    };
    let h = r.headers_mut();
    if let Ok(v) = HeaderValue::from_str(&etag) {
        h.insert(header::ETAG, v);
    }
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    h.insert(
        header::ACCESS_CONTROL_EXPOSE_HEADERS,
        HeaderValue::from_static("ETag"),
    );
    Ok(cors(r))
}

// ---- profiles -----------------------------------------------------------------------------------

/// `DELETE /seat/v1/profiles/{name}` (§3.3): erases what this server keeps of the token's player, a
/// banned one included; their presences, seat session and lobby side end.
pub(super) async fn self_delete(
    State(app): State<App>,
    Extension(visit): Extension<Visit>,
    Path(name): Path<String>,
    raw: Body,
) -> Result<Response, SeatError> {
    let b: st::IdentitySignIn = body(raw).await?;
    let gone = app.erase_account(&name, &b.identity_token, &visit).await?;
    let now = app.now();
    let Some(gone) = gone else {
        return Err(SeatError::new(
            SeatCode::ProfileNotFound,
            "this server keeps nothing of you",
        ));
    };
    app.hub().end_name(&gone.key, EndReason::SignOut, now);
    tracing::info!(name = %gone.key, "profile deleted by its owner");
    // Then its game rows (DESIGN.md §7.3): the registry row is gone first.
    app.profile_erased(gone.ids.iter().map(|g| g.xuid).collect())
        .await;
    Ok(StatusCode::NO_CONTENT.into_response())
}

// ---- presence -----------------------------------------------------------------------------------

/// `POST /seat/v1/presence` (§4.1).
pub(super) async fn sign_in(
    State(app): State<App>,
    Extension(visit): Extension<Visit>,
    raw: Body,
) -> Result<Response, SeatError> {
    let who: st::IdentitySignIn = body(raw).await?;
    let now = app.now();
    app.take_seat(|bk| bk.presence_ip.take(&visit.hash, now))?;
    let (profile, credential) = app.check_token(&who.identity_token, &visit).await?;
    let now = app.now();
    let token = app
        .hub()
        .sign_in(&profile.key, &credential, now)
        .ok_or_else(SeatError::unavailable)?;
    let answer = st::PresenceAnswer {
        token,
        name: profile.gamertag.clone(),
        ttl_ms: PRESENCE_TTL_MS,
        profiles: profile.vm_profiles(),
    };
    Ok(no_store(StatusCode::OK, &answer))
}

/// `DELETE /seat/v1/presence` (idempotent).
pub(super) async fn sign_out(State(app): State<App>, headers: HeaderMap) -> StatusCode {
    if let Some(t) = bearer(&headers) {
        let now = app.now();
        app.hub().end_presence(t, now);
    }
    StatusCode::NO_CONTENT
}

// ---- friends ------------------------------------------------------------------------------------

#[derive(serde::Deserialize)]
pub(super) struct Since {
    pub(super) since: Option<u64>,
}

/// CR-S176: the profile's XUID (decimal) for one game.
fn xuid_for(p: &fi_registry::Profile, game: &str) -> Option<String> {
    p.ids
        .iter()
        .find(|g| g.game == game)
        .map(|g| g.xuid.to_string())
}

fn lists(app: &App, me: &Me, game: Option<&str>) -> Result<st::FriendLists, SeatError> {
    let rows = app.registry().friends(&me.profile.key)?;
    let caller = me.profile.key.as_str();
    let (cursor, states, lobbies, mut doing) = {
        let hub = app.hub();
        let mut states = std::collections::HashMap::new();
        let mut lobbies = std::collections::HashMap::new();
        // CR-S173: what each playing friend is doing.
        let mut doing = std::collections::HashMap::new();
        for row in &rows {
            let k = &row.other.key;
            let (rank, state) = if row.other.banned {
                (2u8, "offline")
            } else if hub.playing(k) {
                (0, "playing")
            } else if hub.online(k) {
                (1, "online")
            } else {
                (2, "offline")
            };
            states.insert(k.clone(), (rank, state));
            if rank == 0
                && let Some(a) = hub.friend_activity(k)
            {
                doing.insert(
                    k.clone(),
                    st::FriendActivity {
                        game: a.game,
                        mode: a.mode,
                        since: fi_protocol::instant::format_unix_ms(a.since_ms).unwrap_or_default(),
                    },
                );
            }
            if !row.other.banned
                && let Some(l) = hub.friend_lobby(k, caller)
            {
                lobbies.insert(k.clone(), l);
            }
        }
        (hub.cursor(), states, lobbies, doing)
    };
    // An open lobby is joined directly; a private one shows only when its leader is the caller's
    // friend (or the friend itself) and lets friends ask (`whoCanJoin: friends`; §5.1).
    let mut visible = std::collections::HashMap::new();
    {
        let r = app.registry();
        for (k, l) in lobbies {
            let shown = match &l.leader {
                None => Some("open"),
                Some(_) if !l.friends_may_ask => None,
                Some(h) if h == caller => None,
                Some(h) if h == &k || r.are_friends(caller, h)? => Some("request"),
                Some(_) => None,
            };
            if let Some(joinable) = shown {
                visible.insert(
                    k,
                    st::FriendLobbyRef {
                        lobby_id: l.id,
                        game: l.game,
                        kind: l.kind.into(),
                        activity: l.activity,
                        joinable: joinable.into(),
                    },
                );
            }
        }
    }
    let mut friends: Vec<(u8, String, st::FriendEntry)> = Vec::new();
    for row in rows {
        let k = row.other.key.clone();
        let (rank, state) = states.get(&k).copied().unwrap_or((2, "offline"));
        friends.push((
            rank,
            k.clone(),
            st::FriendEntry {
                name: row.other.gamertag.clone(),
                state: state.into(),
                profiles: row.other.vm_profiles(),
                xuid: game.and_then(|g| xuid_for(&row.other, g)),
                playing: doing.remove(&k),
                lobby: visible.remove(&k),
            },
        ));
    }
    friends.sort_by(|a, b| (a.0, &a.1).cmp(&(b.0, &b.1)));
    friends.truncate(FRIENDS_MAX);
    Ok(st::FriendLists {
        cursor,
        friends: friends.into_iter().map(|(_, _, f)| f).collect(),
    })
}

/// Which long-poll of a token (one open poll each).
#[derive(Clone, Copy)]
pub(super) enum Poll {
    Friends,
    Lobby,
    Invites,
}

/// Holds a `?since=<cursor>` request until the cursor moves, the presence ends, a newer poll of
/// the same kind and token starts, or 25 s pass (§5.1); then refreshes the presence.
pub(super) async fn hold(app: &App, token: &str, since: u64, kind: Poll) {
    let (generation, notify) = {
        let mut hub = app.hub();
        let g = match kind {
            Poll::Friends => hub.begin_friends_poll(token),
            Poll::Lobby => hub.begin_lobby_poll(token),
            Poll::Invites => hub.begin_invites_poll(token),
        };
        (g, hub.friends_notifier())
    };
    let deadline = tokio::time::Instant::now() + Duration::from_secs(FRIENDS_WAIT_SECS);
    loop {
        let notified = notify.notified();
        tokio::pin!(notified);
        notified.as_mut().enable();
        {
            let hub = app.hub();
            let current = match kind {
                Poll::Friends => hub.friends_poll_current(token, generation),
                Poll::Lobby => hub.lobby_poll_current(token, generation),
                Poll::Invites => hub.invites_poll_current(token, generation),
            };
            if hub.cursor() != since || !hub.presence_live(token) || !current {
                break;
            }
        }
        if tokio::time::timeout_at(deadline, notified).await.is_err() {
            break;
        }
    }
    // The long-poll keeps the presence alive across the wait (§4.2).
    let now = app.now();
    let _ = app.hub().touch(token, now);
}

/// `GET /seat/v1/friends[?since=<cursor>]` (§5.1): with the current cursor, held until it
/// changes (at most 25 s); a second poll of the same token answers the first at once.
pub(super) async fn friends(
    State(app): State<App>,
    headers: HeaderMap,
    Query(q): Query<Since>,
) -> Result<Response, SeatError> {
    let game = game_header(&app, &headers, false)?;
    let me = app.me(&headers)?;
    let now = app.now();
    app.take_seat(|b| b.friends_get.take(&me.token, now))?;
    if let Some(since) = q.since {
        hold(&app, &me.token, since, Poll::Friends).await;
    }
    let l = lists(&app, &me, game.as_deref())?;
    Ok(no_store(StatusCode::OK, &l))
}

/// `GET /seat/v1/lobby[?since=<cursor>]` (§5.3, CR-S154; v1.5 §15.4): the caller's lobby roster
/// with its own seat, including one the game's own matchmaking placed (§15.6). Game-scoped: the
/// header is required, but selects nothing (a name holds at most one lobby seat).
pub(super) async fn lobby(
    State(app): State<App>,
    Extension(reached): Extension<super::Reached>,
    headers: HeaderMap,
    Query(q): Query<Since>,
) -> Result<Response, SeatError> {
    let game = game_header(&app, &headers, true)?.ok_or_else(game_required)?;
    let me = app.me(&headers)?;
    let now = app.now();
    app.take_seat(|b| b.lobby_get.take(&me.token, now))?;
    if let Some(since) = q.since {
        hold(&app, &me.token, since, Poll::Lobby).await;
    }
    let caller = me.profile.key.clone();
    let now = app.now();
    let (cursor, view, ended) = {
        let hub = app.hub();
        (
            hub.cursor(),
            hub.roster(&caller),
            hub.roster_ended(&caller, now),
        )
    };
    let server_time = fi_protocol::instant::format_unix_ms(now).unwrap_or_default();
    let ended = ended.map(|e| st::SeatEnded {
        lobby_id: e.lobby_id,
        reason: e.reason.into(),
        by: e.by.map(Into::into),
        at: e.at_ms.div_euclid(1000),
    });
    let Some(view) = view else {
        return Ok(no_store(
            StatusCode::OK,
            &st::LobbyRoster {
                cursor,
                in_lobby: false,
                lobby_id: None,
                name: None,
                kind: None,
                activity: None,
                capacity: None,
                leader: None,
                who_can_join: None,
                pin: None,
                players: Vec::new(),
                seat: None,
                ended,
                server_time,
            },
        ));
    };
    let mut players = Vec::with_capacity(view.players.len());
    {
        let r = app.registry();
        for (k, gamertag) in view.players {
            let state = if k == caller {
                "none"
            } else {
                match r.relation(&caller, &k)? {
                    fi_registry::Relation::Friends => "friend",
                    _ => "none",
                }
            };
            let xuid = r.profile(&k)?.and_then(|p| xuid_for(&p, &game));
            players.push(st::RosterPlayer {
                xuid,
                is_you: k == caller,
                gamertag,
                friend_state: state.into(),
            });
        }
    }
    let origin = Origin::of(&headers, &reached);
    let seat = view
        .seat
        .map(|f| lobby_seat(&app, &origin, &view.id, view.kind, &view.activity, f));
    Ok(no_store(
        StatusCode::OK,
        &st::LobbyRoster {
            cursor,
            in_lobby: true,
            lobby_id: Some(view.id),
            name: view.name,
            kind: Some(view.kind.into()),
            activity: Some(view.activity),
            capacity: Some(view.capacity),
            leader: view.leader,
            who_can_join: view.who_can_join.map(Into::into),
            pin: view.pin,
            players,
            seat,
            ended: None,
            server_time,
        },
    ))
}

/// A seat answer's `LobbySeat` (§15.4): the hub's facts plus the UDP endpoint the player reached.
pub(super) fn lobby_seat(
    app: &App,
    origin: &Origin,
    lobby_id: &str,
    kind: &str,
    activity: &str,
    f: crate::hub::SeatFacts,
) -> st::LobbySeat {
    let settings = app.settings();
    let route = app.hub().player_route(lobby_id, &f.name, origin.client);
    let (udp_endpoint, udp_candidates) = match (route, settings.relay_port) {
        (Some(PlayerRoute::Own(port)), _) => (format!("127.0.0.1:{port}"), Vec::new()),
        (Some(PlayerRoute::Via(at)), Some(port)) => (origin.relay(settings, port), at),
        _ => (origin.udp(settings), Vec::new()),
    };
    st::LobbySeat {
        lobby_id: lobby_id.to_owned(),
        game: f.game,
        kind: kind.to_owned(),
        activity: activity.to_owned(),
        state: f.state.into(),
        grant_id: f.grant_id,
        udp_key: f.udp_key,
        udp_endpoint,
        udp_candidates,
        host_xuid: f.host_xuid,
        expires_at: f.expires_ms.map(|ms| ms.div_euclid(1000)),
        game_session: f
            .game_session
            .map(|(scid, template_name, name)| st::GameSessionRef {
                scid,
                template_name,
                name,
            }),
    }
}

// ---- reports ------------------------------------------------------------------------------------

fn report_refusal(e: ReportError) -> SeatError {
    match e {
        ReportError::SelfName => SeatError::new(SeatCode::ReportSelf, "you can't report yourself"),
        ReportError::Invalid => SeatError::new(
            SeatCode::ReportInvalid,
            format!("reason: one of {}", st::REPORT_REASONS.join(", ")),
        ),
        ReportError::Unknown => {
            SeatError::new(SeatCode::ReportUnknown, "no player has that gamertag")
        }
        ReportError::Active => SeatError::new(
            SeatCode::ReportActive,
            "you already have a report waiting for review; withdraw it first",
        ),
        ReportError::NotFound => SeatError::new(
            SeatCode::ReportNotFound,
            "you have no report waiting for review",
        ),
        ReportError::Store(e) => e.into(),
    }
}

/// `GET /seat/v1/reports` (§7).
pub(super) async fn report_get(
    State(app): State<App>,
    headers: HeaderMap,
) -> Result<Response, SeatError> {
    let me = app.me(&headers)?;
    let now = app.now();
    app.take_seat(|b| b.report_get.take(&me.token, now))?;
    let report = app.registry().report_open(&me.profile)?;
    Ok(no_store(StatusCode::OK, &st::ReportAnswer { report }))
}

/// `POST /seat/v1/reports` (§7): tries count, refused ones included.
pub(super) async fn report_file(
    State(app): State<App>,
    Extension(ClientHash(ip)): Extension<ClientHash>,
    headers: HeaderMap,
    raw: Body,
) -> Result<Response, SeatError> {
    let me = app.me(&headers)?;
    let f: st::ReportFile = body(raw).await?;
    let now = app.now();
    let key = me.profile.key.clone();
    app.take_seat(|b| {
        if let Some(w) = b
            .report_file
            .exceeded(&key, now)
            .max(b.report_file_ip.exceeded(&ip, now))
        {
            return Err(w);
        }
        b.report_file.hit(&key, now);
        b.report_file_ip.hit(&ip, now);
        Ok(())
    })?;
    let report = app
        .registry()
        .report_file(
            &me.profile,
            &f.name,
            f.reason.trim(),
            f.details.as_deref().unwrap_or(""),
            now,
        )
        .map_err(report_refusal)?;
    tracing::info!(report = report.id, "report filed");
    Ok(no_store(
        StatusCode::CREATED,
        &st::ReportAnswer {
            report: Some(report),
        },
    ))
}

/// `DELETE /seat/v1/reports` (§7; never gated).
pub(super) async fn report_withdraw(
    State(app): State<App>,
    headers: HeaderMap,
) -> Result<Response, SeatError> {
    let me = app.me(&headers)?;
    let now = app.now();
    app.take_seat(|b| b.report_withdraw.take(&me.profile.key, now))?;
    app.registry()
        .report_withdraw(&me.profile)
        .map_err(report_refusal)?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

// ---- game sessions (v1.5, §10) ------------------------------------------------------------------

/// The `X-Fi-Game` header (§1): `None` when absent; a value outside the catalog 400
/// `GAME_INVALID`; with `scoped`, a catalog id this server does not serve 409 `GAME_NOT_SERVED`.
pub(crate) fn game_header(
    app: &App,
    headers: &HeaderMap,
    scoped: bool,
) -> Result<Option<String>, SeatError> {
    let Some(v) = headers.get(fi_protocol::headers::LOBBY_GAME) else {
        return Ok(None);
    };
    let g = v
        .to_str()
        .ok()
        .filter(|g| st::GAMES.contains(g))
        .ok_or_else(|| SeatError::new(SeatCode::GameInvalid, "X-Fi-Game is not a known game"))?;
    if scoped && !app.settings().games.iter().any(|s| s == g) {
        return Err(SeatError::new(
            SeatCode::GameNotServed,
            "this server does not serve that game",
        ));
    }
    Ok(Some(g.to_owned()))
}

/// 400 `GAME_REQUIRED`.
pub(crate) fn game_required() -> SeatError {
    SeatError::new(SeatCode::GameRequired, "X-Fi-Game is required")
}

/// The game plane's 401 `SESSION_NOT_FOUND` (SERVER.md §9).
pub(crate) fn session_unknown() -> SeatError {
    let mut e = session_gone();
    e.status = Some(401);
    e
}

fn session_gone() -> SeatError {
    SeatError::new(SeatCode::SessionNotFound, "session not found or expired")
}

/// A session id's shape (§10.1: 32 lower-case hex); anything else is no session, before any
/// bucket or lookup (SEAT review I2).
fn session_id_ok(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// A stored session found by its key and still alive: not past its sliding 24 h, its profile not
/// gone, banned or another account's (those end it for good, §10.4). `None` = `SESSION_NOT_FOUND`.
fn live_session(
    app: &App,
    key: &str,
    now: i64,
) -> Result<
    Option<(
        fi_registry::game_session::StoredSession,
        fi_registry::Profile,
    )>,
    SeatError,
> {
    let hash = fi_auth::sha256(key.as_bytes());
    let mut r = app.registry();
    let Some(s) = r.session_by_key(&hash)? else {
        return Ok(None);
    };
    let ttl = i64::try_from(st::SESSION_KEY_TTL_MS).unwrap_or(i64::MAX);
    let profile = r.profile(&s.name_key)?;
    let credential = r.credential(&s.name_key)?;
    let alive = now - s.last_used_ms <= ttl;
    match profile {
        Some(p) if alive && !p.banned && credential.as_deref() == Some(s.credential.as_str()) => {
            Ok(Some((s, p)))
        }
        _ => {
            r.session_delete(&s.id)?;
            drop(r);
            app.hub().session_end(&s.id);
            Ok(None)
        }
    }
}

/// The session's seat, heard at `now`, and the counts, as the answer shows them.
fn heard(
    app: &App,
    s: &fi_registry::game_session::StoredSession,
    now: i64,
) -> Result<(crate::hub::SeatState, crate::hub::SeatCounts), SeatError> {
    let (state, counts) = {
        let mut hub = app.hub();
        let state = hub.session_heard(&s.id, &s.name_key, &s.game, now);
        (state, hub.seat_counts())
    };
    app.registry().session_touch(&s.id, now)?;
    Ok((state, counts))
}

/// `game_caller` of the game plane (crate::game): the key's live session for `game`, heard.
pub(crate) fn caller_of_key(
    app: &App,
    key: &str,
    game: &str,
    now: i64,
) -> Result<crate::game::GameCaller, SeatError> {
    let (s, profile) = live_session(app, key, now)?.ok_or_else(session_unknown)?;
    if s.game != game {
        return Err(SeatError::new(
            SeatCode::GameMismatch,
            "X-Fi-Game is not this session's game",
        ));
    }
    let ids = profile.game(&s.game).ok_or_else(session_unknown)?;
    match heard(app, &s, now)?.0 {
        crate::hub::SeatState::Seated => {}
        crate::hub::SeatState::Queued { lapsed: false, .. } => {
            return Err(SeatError::new(
                SeatCode::SessionQueued,
                "this session waits in the queue for a seat",
            ));
        }
        crate::hub::SeatState::Queued { lapsed: true, .. } => {
            return Err(SeatError::new(
                SeatCode::SessionLapsed,
                "this session's seat lapsed and the server is full: it waits in the queue",
            ));
        }
    }
    let session = uuid::Uuid::try_parse(&s.id).unwrap_or_default();
    Ok(crate::game::GameCaller {
        session_id: s.id.clone(),
        session,
        key: s.name_key.clone(),
        gamertag: profile.gamertag.clone(),
        game: s.game.clone(),
        xuid: ids.xuid,
        profile_id: ids.profile_id.clone(),
    })
}

/// Where the player reached the server: the `Host`, the local address, https behind a trusted
/// proxy.
pub(super) struct Origin {
    host: Option<String>,
    local: Option<std::net::SocketAddr>,
    https: bool,
    client: std::net::IpAddr,
}

impl Origin {
    /// The server's UDP endpoint as the player reached it.
    fn udp(&self, settings: &crate::config::Settings) -> String {
        crate::config::udp_endpoint(settings, self.host.as_deref(), self.local)
    }

    /// The relay, on the same host.
    pub(super) fn relay(&self, settings: &crate::config::Settings, port: u16) -> String {
        let at = self.udp(settings);
        let host = at.rsplit_once(':').map_or(at.as_str(), |(h, _)| h);
        format!("{host}:{port}")
    }

    pub(super) fn of(headers: &HeaderMap, reached: &super::Reached) -> Self {
        Self {
            host: headers
                .get(header::HOST)
                .and_then(|h| h.to_str().ok())
                .map(str::to_owned),
            local: reached.local,
            https: reached.default_port == 443,
            client: reached.client.0,
        }
    }
}

fn session_view(
    app: &App,
    s: &fi_registry::game_session::StoredSession,
    profile: &fi_registry::Profile,
    state: crate::hub::SeatState,
    counts: crate::hub::SeatCounts,
    origin: &Origin,
    key: Option<String>,
) -> st::GameSession {
    let settings = app.settings();
    let (state, position, next) = match state {
        crate::hub::SeatState::Seated => ("seated", None, st::SESSION_HEARTBEAT_MS),
        crate::hub::SeatState::Queued { position, .. } => {
            ("queued", Some(position), st::QUEUE_POLL_MS)
        }
    };
    let ids = profile.game(&s.game);
    st::GameSession {
        boot_id: app.epoch(),
        session_id: s.id.clone(),
        name: profile.gamertag.clone(),
        game: s.game.clone(),
        state: state.into(),
        position,
        seats_total: counts.total,
        seats_free: counts.total.saturating_sub(counts.seated),
        queued: counts.queued,
        next_poll_ms: next,
        session_key: key,
        game_base: crate::config::game_base(
            settings,
            origin.host.as_deref(),
            origin.local,
            origin.https,
        ),
        udp_endpoint: origin.udp(settings),
        xuid: ids.map(|g| g.xuid.to_string()).unwrap_or_default(),
        profile_id: ids.map(|g| g.profile_id.clone()).unwrap_or_default(),
        server_time: fi_protocol::instant::format_unix_ms(app.now()).unwrap_or_default(),
    }
}

/// `POST /seat/v1/sessions {identityToken}` with `X-Fi-Game` → 201 (§10.4's order). A create by a
/// player who already holds a session takes it over: a new key, the old one ended, the seat kept
/// ("the newest create wins").
pub(super) async fn session_create(
    State(app): State<App>,
    Extension(visit): Extension<Visit>,
    Extension(reached): Extension<super::Reached>,
    headers: HeaderMap,
    raw: Body,
) -> Result<Response, SeatError> {
    let who: st::IdentitySignIn = body(raw).await?;
    let game = game_header(&app, &headers, true)?.ok_or_else(game_required)?;
    let now = app.now();
    if !crate::config::is_private_source(visit.ip) {
        app.take_seat(|bk| bk.join_ip.take(&visit.hash, now))?;
    }
    let (profile, credential) = app.check_token(&who.identity_token, &visit).await?;
    if profile.game(&game).is_none() {
        return Err(SeatError::storage());
    }
    let (id, key) = match (fi_auth::random_bytes::<16>(), fi_auth::random_bytes::<32>()) {
        (Ok(i), Ok(k)) => (fi_auth::hex(&i), fi_auth::hex(&k)),
        _ => return Err(SeatError::unavailable()),
    };
    let now = app.now();
    let row = fi_registry::game_session::StoredSession {
        id: id.clone(),
        name_key: profile.key.clone(),
        game: game.clone(),
        credential,
        created_ms: now,
        last_used_ms: now,
    };
    let ended = app
        .registry()
        .session_insert(&row, &fi_auth::sha256(key.as_bytes()))?;
    let made = {
        let mut hub = app.hub();
        hub.session_create(&id, &profile.key, &game, &ended, now)
            .map(|state| (state, hub.seat_counts()))
    };
    let (state, counts) = match made {
        Ok(x) => x,
        Err(crate::hub::SeatRefusal::QueueFull) => {
            app.registry().session_delete(&id)?;
            let mut e = SeatError::new(SeatCode::QueueFull, "the server and its queue are full");
            e.retry_after = Some(30);
            return Err(e);
        }
    };
    if !ended.is_empty() {
        tracing::info!(name = %profile.key, "a game session was taken over by a new create");
    }
    let view = session_view(
        &app,
        &row,
        &profile,
        state,
        counts,
        &Origin::of(&headers, &reached),
        Some(key),
    );
    Ok(no_store(StatusCode::CREATED, &view))
}

/// The heartbeat's and end's session: the id's shape and the key first (SEAT review I2), then
/// the stored row, then the header's game.
pub(super) fn session_of(
    app: &App,
    headers: &HeaderMap,
    id: &str,
    now: i64,
) -> Result<
    (
        fi_registry::game_session::StoredSession,
        fi_registry::Profile,
    ),
    SeatError,
> {
    let key = bearer(headers).unwrap_or("").to_owned();
    if !session_id_ok(id) || key.is_empty() {
        return Err(session_gone());
    }
    let (s, p) = live_session(app, &key, now)?.ok_or_else(session_gone)?;
    if s.id != id {
        return Err(session_gone());
    }
    let game = game_header(app, headers, false)?.ok_or_else(game_required)?;
    if game != s.game {
        return Err(SeatError::new(
            SeatCode::GameMismatch,
            "X-Fi-Game is not this session's game",
        ));
    }
    Ok((s, p))
}

/// `GET /seat/v1/sessions/{id}` (bearer session key, `X-Fi-Game`): the heartbeat.
pub(super) async fn session_poll(
    State(app): State<App>,
    Extension(reached): Extension<super::Reached>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Response, SeatError> {
    let now = app.now();
    let (s, profile) = session_of(&app, &headers, &id, now)?;
    app.take_seat(|b| b.poll.take(&s.id, now))?;
    let (state, counts) = heard(&app, &s, now)?;
    let view = session_view(
        &app,
        &s,
        &profile,
        state,
        counts,
        &Origin::of(&headers, &reached),
        None,
    );
    Ok(no_store(StatusCode::OK, &view))
}

/// `PUT /seat/v1/sessions/{id}/activity {mode}` (bearer session key, `X-Fi-Game`; §10.6,
/// CR-S173): the session as the heartbeat, the `poll` bucket, the mode, then heard and stored in
/// memory (at most one change per `ACTIVITY_MIN_MS`; the same mode is a no-op).
pub(super) async fn session_activity(
    State(app): State<App>,
    headers: HeaderMap,
    Path(id): Path<String>,
    raw: Body,
) -> Result<StatusCode, SeatError> {
    let now = app.now();
    let (s, _) = session_of(&app, &headers, &id, now)?;
    app.take_seat(|b| b.poll.take(&s.id, now))?;
    let b: st::ActivityReport = body(raw).await?;
    if !st::PLAYING_MODES.contains(&b.mode.as_str()) {
        return Err(SeatError::invalid("mode", true));
    }
    heard(&app, &s, now)?;
    match app.hub().report_mode(&s.id, &b.mode, now) {
        crate::hub::ModeReport::Set | crate::hub::ModeReport::Unchanged => {
            Ok(StatusCode::NO_CONTENT)
        }
        crate::hub::ModeReport::TooSoon(ms) => Err(SeatError::rate_limited(
            u64::try_from(ms).unwrap_or(1).div_ceil(1000),
        )),
    }
}

/// `PUT /seat/v1/sessions/{id}/identity {identityToken}` (bearer session key, `X-Fi-Game`): the
/// player's fresh token.
pub(super) async fn session_identity(
    State(app): State<App>,
    Extension(visit): Extension<Visit>,
    headers: HeaderMap,
    Path(id): Path<String>,
    raw: Body,
) -> Result<StatusCode, SeatError> {
    let now = app.now();
    let (s, _) = session_of(&app, &headers, &id, now)?;
    app.take_seat(|b| b.poll.take(&s.id, now))?;
    let b: st::IdentitySignIn = body(raw).await?;
    app.refresh_token(&s.name_key, &s.credential, &b.identity_token, &visit)
        .await?;
    heard(&app, &s, now)?;
    Ok(StatusCode::NO_CONTENT)
}

/// `DELETE /seat/v1/sessions/{id}` (bearer session key, `X-Fi-Game`; idempotent: a wrong key or
/// id is 204 too).
pub(super) async fn session_end(
    State(app): State<App>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<StatusCode, SeatError> {
    let now = app.now();
    match session_of(&app, &headers, &id, now) {
        Ok((s, _)) => {
            app.registry().session_delete(&s.id)?;
            let mut hub = app.hub();
            hub.session_end(&s.id);
            // SEAT_API.md v1.5 §10.4: ending a session ends its lobby seat (`left`).
            hub.leave_seat(&s.name_key, "released", "left", now);
            Ok(StatusCode::NO_CONTENT)
        }
        Err(e) if e.code == SeatCode::SessionNotFound => Ok(StatusCode::NO_CONTENT),
        Err(e) => Err(e),
    }
}
