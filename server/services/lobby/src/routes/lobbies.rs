//! The v1.5 lobby and invite routes (SEAT_API.md §15, §16; CR-S158, CR-S159): the presence bearer,
//! `X-Fi-Game` on every route, the seat
//! envelope with bare codes, `no-store` on every answer carrying a seat. The hub keeps the state
//! (hub/lobbies.rs); here are the header, auth, body rules, buckets and the registry's friendship
//! reads (lock order: registry, then hub, never both). Logs carry lobby ids only.

use super::App;
use super::seat::{
    Origin, Poll, Since, body, game_header, game_required, hold, lobby_seat, no_store,
};
use crate::error::SeatError;
use crate::hub::{Invited, Joined, Who, private_activity};
use axum::Extension;
use axum::body::Body;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;
use fi_protocol::seat::{self as st, SeatCode};
use fi_registry::name_key;

/// The English message of a lobby or invite refusal (shown to the player; INVITES.md's keys are
/// the client's).
fn refusal(code: SeatCode) -> SeatError {
    let message = match code {
        SeatCode::SessionRequired => "load your game to access lobbies",
        SeatCode::LobbyNotFound => "that lobby is closed or the player is not in it",
        SeatCode::LobbyLimit => "this server runs as many lobbies as it can",
        SeatCode::PinUnknown => "no private lobby has this PIN",
        SeatCode::PrivateNotServed => "this game has no private lobbies",
        SeatCode::OwnLobby => "this is your own lobby",
        SeatCode::InLobby => "already in that lobby",
        SeatCode::Barred => "you were removed from that lobby",
        SeatCode::LobbyFull => "that lobby is full",
        SeatCode::InviteOnly => "this private lobby is invite only",
        SeatCode::FriendsOnly => "only the leader's friends can ask to join",
        SeatCode::RequestOpen => "you asked already",
        SeatCode::RequestLimit => "that lobby has too many open requests",
        SeatCode::NotLeader => "only the private lobby's leader can do that",
        SeatCode::NoLobby => "join a lobby first",
        SeatCode::NotFriend => "you can invite only your friends",
        SeatCode::PendingLimit => "you have too many pending invites",
        SeatCode::InviteNotFound => "that invite expired",
        SeatCode::InviteExpired => "that invite expired",
        SeatCode::RequestGone => "that request is gone",
        SeatCode::RequestElsewhere => "that player joined another lobby",
        SeatCode::NotAllowed => "that player can no longer join",
        SeatCode::GameMismatch => "X-Fi-Game is not this lobby's game",
        SeatCode::ServiceUnavailable => return SeatError::unavailable(),
        _ => "refused",
    };
    SeatError::new(code, message)
}

/// The caller of a lobby route: the game header first, then the presence.
fn caller(app: &App, headers: &HeaderMap) -> Result<(super::Me, String, Who), SeatError> {
    let game = game_header(app, headers, true)?.ok_or_else(game_required)?;
    let me = app.me(headers)?;
    let who = Who::of(&me.profile, &game, "").ok_or_else(SeatError::storage)?;
    Ok((me, game, who))
}

/// The caller holds a seated game session of `game` (§14).
fn seated(app: &App, key: &str, game: &str) -> bool {
    let hub = app.hub();
    hub.has_seat_session(key) && hub.session_game(key).as_deref() == Some(game)
}

fn act(app: &App, key: &str) -> Result<(), SeatError> {
    let now = app.now();
    app.take_seat(|b| b.lobby_act.take(key, now))
}

/// A private lobby's `name` (§15.1): at most 32 characters, no control characters; blank = none.
fn lobby_name(name: Option<String>) -> Result<Option<String>, SeatError> {
    match name {
        None => Ok(None),
        Some(n) if n.trim().is_empty() => Ok(None),
        Some(n) if n.chars().count() <= st::LOBBY_NAME_MAX && !n.chars().any(char::is_control) => {
            Ok(Some(n))
        }
        Some(_) => Err(SeatError::invalid("name", true)),
    }
}

fn who_can_join(w: Option<String>) -> Result<Option<&'static str>, SeatError> {
    match w {
        None => Ok(None),
        Some(w) => st::WHO_CAN_JOIN
            .iter()
            .find(|x| **x == w)
            .copied()
            .map(Some)
            .ok_or_else(|| SeatError::invalid("whoCanJoin", true)),
    }
}

/// The caller's seat as a `SeatAnswer` body.
fn seat_answer(app: &App, origin: &Origin, key: &str) -> Result<st::LobbySeat, SeatError> {
    let (id, kind, activity, facts) = app
        .hub()
        .seat_of_name(key)
        .ok_or_else(|| refusal(SeatCode::LobbyNotFound))?;
    Ok(lobby_seat(app, origin, &id, kind, &activity, facts))
}

/// The header's game must be the game of the lobby the caller sits in (§14).
fn same_game(app: &App, key: &str, game: &str) -> Result<(), SeatError> {
    match app.hub().lobby_of_name(key) {
        Some((_, g, _)) if g != game => Err(refusal(SeatCode::GameMismatch)),
        _ => Ok(()),
    }
}

/// `GET /seat/v1/lobbies` (§15.1): this game's open lobbies.
pub(super) async fn list(
    State(app): State<App>,
    headers: HeaderMap,
) -> Result<Response, SeatError> {
    let (me, game, _) = caller(&app, &headers)?;
    let now = app.now();
    app.take_seat(|b| b.lobby_list.take(&me.token, now))?;
    let lobbies = app.hub().open_lobbies(&game);
    Ok(no_store(
        StatusCode::OK,
        &st::LobbyList {
            lobbies,
            generated_at: now.div_euclid(1000),
        },
    ))
}

/// `POST /seat/v1/lobbies {name?, whoCanJoin?, capacity?}` (§15) → 201: a private lobby the
/// caller leads, on an engine spare.
pub(super) async fn create(
    State(app): State<App>,
    Extension(reached): Extension<super::Reached>,
    headers: HeaderMap,
    raw: Body,
) -> Result<Response, SeatError> {
    let b: st::LobbyCreate = body(raw).await?;
    let (me, game, who) = caller(&app, &headers)?;
    let name = lobby_name(b.name)?;
    let wcj = who_can_join(b.who_can_join)?.unwrap_or("friends");
    if let Some(c) = b.capacity
        && !(st::SEATS_MIN..=fi_domain::GameRules::of(&game).max_players).contains(&c)
    {
        return Err(SeatError::invalid("capacity", true));
    }
    let key = me.profile.key.clone();
    if !seated(&app, &key, &game) {
        return Err(refusal(SeatCode::SessionRequired));
    }
    act(&app, &key)?;
    let now = app.now();
    let lobby = app
        .hub()
        .create_private(who, &game, name, wcj, b.capacity, now)
        .map_err(refusal)?;
    let seat = seat_answer(&app, &Origin::of(&headers, &reached), &key)?;
    Ok(no_store(
        StatusCode::CREATED,
        &st::LobbyCreated { lobby, seat },
    ))
}

/// `POST /seat/v1/lobbies/{lobbyId}/join` (§15.2, §15.3): 200 a seat, or 202 an ask.
pub(super) async fn join(
    State(app): State<App>,
    Extension(reached): Extension<super::Reached>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Response, SeatError> {
    let (me, game, who) = caller(&app, &headers)?;
    let key = me.profile.key.clone();
    act(&app, &key)?;
    let is_seated = seated(&app, &key, &game);
    // The friendship is the registry's, read outside the hub's lock; the hub section checks that
    // the leader is still the one checked, else the new leader is checked and the join retried.
    let mut leader = app.hub().leader_of(&id);
    let mut tries = 0;
    let joined = loop {
        let leader_friend = match &leader {
            Some(l) => app.registry().are_friends(&key, l)?,
            None => false,
        };
        let now = app.now();
        let joined = app
            .hub()
            .join_lobby(
                &id,
                who.clone(),
                &game,
                is_seated,
                (leader.as_deref(), leader_friend),
                now,
            )
            .map_err(refusal)?;
        match joined {
            Joined::Recheck(now_leader) if tries < 3 => {
                tries += 1;
                leader = Some(now_leader);
            }
            // The leadership keeps changing under the join: refused as a friends-only lobby.
            Joined::Recheck(_) => return Err(refusal(SeatCode::FriendsOnly)),
            other => break other,
        }
    };
    match joined {
        Joined::Seat => {
            let seat = seat_answer(&app, &Origin::of(&headers, &reached), &key)?;
            Ok(no_store(StatusCode::OK, &st::SeatAnswer { seat }))
        }
        Joined::Asked(request) => Ok(no_store(StatusCode::ACCEPTED, &st::JoinAsked { request })),
        Joined::Recheck(_) => Err(refusal(SeatCode::FriendsOnly)),
    }
}

/// `POST /seat/v1/lobby/pin {pin}` → 200: a seat in the private lobby of that PIN. The PIN is
/// enough by itself; only misses count against `lobby_pin`, so a typo never locks a good PIN out.
pub(super) async fn join_pin(
    State(app): State<App>,
    Extension(reached): Extension<super::Reached>,
    Extension(super::ClientHash(ip)): Extension<super::ClientHash>,
    headers: HeaderMap,
    raw: Body,
) -> Result<Response, SeatError> {
    let b: st::LobbyPinJoin = body(raw).await?;
    if !st::pin_format_ok(&b.pin.0) {
        return Err(SeatError::invalid("pin", true));
    }
    let (me, game, who) = caller(&app, &headers)?;
    if private_activity(&game).is_none() {
        return Err(refusal(SeatCode::PrivateNotServed));
    }
    let key = me.profile.key.clone();
    if !seated(&app, &key, &game) {
        return Err(refusal(SeatCode::SessionRequired));
    }
    act(&app, &key)?;
    let now = app.now();
    {
        let mut hub = app.hub();
        let k = &mut hub.buckets;
        let spent = k
            .pin_global
            .exceeded("*", now)
            .or_else(|| k.pin_name.exceeded(&key, now))
            .or_else(|| k.pin_ip.exceeded(&ip, now));
        if let Some(wait) = spent {
            return Err(SeatError::rate_limited(wait));
        }
        if let Err(code) = hub.join_by_pin(&b.pin, who, &game, now) {
            if code == SeatCode::PinUnknown {
                let k = &mut hub.buckets;
                k.pin_global.hit("*", now);
                k.pin_name.hit(&key, now);
                k.pin_ip.hit(&ip, now);
            }
            return Err(refusal(code));
        }
    }
    let seat = seat_answer(&app, &Origin::of(&headers, &reached), &key)?;
    Ok(no_store(StatusCode::OK, &st::SeatAnswer { seat }))
}

/// `PATCH /seat/v1/lobby {name?, whoCanJoin?}` (§15.5; the leader).
pub(super) async fn patch(
    State(app): State<App>,
    headers: HeaderMap,
    raw: Body,
) -> Result<Response, SeatError> {
    let b: st::LobbyPatch = body(raw).await?;
    let (me, game, _) = caller(&app, &headers)?;
    let name = lobby_name(b.name)?;
    let wcj = who_can_join(b.who_can_join)?;
    let key = me.profile.key.clone();
    same_game(&app, &key, &game)?;
    act(&app, &key)?;
    let lobby = app.hub().patch_lobby(&key, name, wcj).map_err(refusal)?;
    Ok(no_store(StatusCode::OK, &st::LobbyAnswer { lobby }))
}

/// `DELETE /seat/v1/lobby` (§15.5): leave; idempotent.
pub(super) async fn leave(
    State(app): State<App>,
    headers: HeaderMap,
) -> Result<StatusCode, SeatError> {
    let (me, _, _) = caller(&app, &headers)?;
    let now = app.now();
    app.hub().leave(&me.profile.key, now);
    Ok(StatusCode::NO_CONTENT)
}

/// `DELETE /seat/v1/lobby/players/{gamertag}` (§15.5; the leader's kick).
pub(super) async fn kick(
    State(app): State<App>,
    headers: HeaderMap,
    Path(gamertag): Path<String>,
) -> Result<StatusCode, SeatError> {
    let (me, game, _) = caller(&app, &headers)?;
    let key = me.profile.key.clone();
    same_game(&app, &key, &game)?;
    act(&app, &key)?;
    let now = app.now();
    app.hub()
        .kick_player(&key, &name_key(&gamertag), &app.keys().grant, now)
        .map_err(refusal)?;
    Ok(StatusCode::NO_CONTENT)
}

/// `POST /seat/v1/lobby/requests/{requestId} {allow}` (§16.4; the leader).
pub(super) async fn answer(
    State(app): State<App>,
    headers: HeaderMap,
    Path(rid): Path<String>,
    raw: Body,
) -> Result<StatusCode, SeatError> {
    let b: st::RequestDecision = body(raw).await?;
    let (me, game, _) = caller(&app, &headers)?;
    let key = me.profile.key.clone();
    same_game(&app, &key, &game)?;
    act(&app, &key)?;
    // The friendship is the registry's, read outside the hub's lock; the hub section checks the
    // caller still leads the lobby and the ask is still this asker's.
    let asker = app.hub().ask_of(&key, &rid).map_err(refusal)?;
    let asker_friend = b.allow && app.registry().are_friends(&key, &asker)?;
    let now = app.now();
    app.hub()
        .answer_ask(&key, &rid, b.allow, (&asker, asker_friend), now)
        .map_err(refusal)?;
    Ok(StatusCode::NO_CONTENT)
}

/// `GET /seat/v1/invites[?since=<cursor>]` (§16.1): the inbox, held up to 25 s on the current
/// cursor (one open inbox poll per token).
pub(super) async fn inbox(
    State(app): State<App>,
    headers: HeaderMap,
    Query(q): Query<Since>,
) -> Result<Response, SeatError> {
    let (me, game, _) = caller(&app, &headers)?;
    let now = app.now();
    app.take_seat(|b| b.invites_get.take(&me.token, now))?;
    if let Some(since) = q.since {
        hold(&app, &me.token, since, Poll::Invites).await;
    }
    let now = app.now();
    let inbox = app.hub().inbox(&me.profile.key, &game, now);
    Ok(no_store(StatusCode::OK, &inbox))
}

/// The friend of `key` who has the profile `to_key` here (key, gamertag); `Err` when nobody has it.
fn friend_here(
    app: &App,
    key: &str,
    to_key: &str,
) -> Result<Result<Option<(String, String)>, ()>, SeatError> {
    let r = app.registry();
    Ok(match r.profile(to_key)? {
        None => Err(()),
        Some(p) if !p.banned && to_key != key && r.are_friends(key, to_key)? => {
            Ok(Some((p.key, p.gamertag)))
        }
        Some(_) => Ok(None),
    })
}

/// The friend of `key` named `to_key` (key, gamertag). One who never played here is known by name
/// alone, from the Identity Provider; a profile here is a friend by its account, never by its name,
/// which may have been another's.
async fn invitee(
    app: &App,
    key: &str,
    to_key: &str,
) -> Result<Option<(String, String)>, SeatError> {
    if let Ok(Some(friend)) = friend_here(app, key, to_key)? {
        return Ok(Some(friend));
    }
    // Friends since a moment ago, or no longer.
    app.friends_again(key).await;
    Ok(friend_here(app, key, to_key)?.unwrap_or_else(|()| {
        let name = app.identity().friend_named(key, to_key)?;
        Some((to_key.to_owned(), name))
    }))
}

/// `POST /seat/v1/invites {name}` (§16.2): 201 a new invite, 200 the same pending one.
pub(super) async fn send(
    State(app): State<App>,
    headers: HeaderMap,
    raw: Body,
) -> Result<Response, SeatError> {
    let b: st::InviteSend = body(raw).await?;
    let (me, game, who) = caller(&app, &headers)?;
    let key = me.profile.key.clone();
    let now = app.now();
    app.take_seat(|bk| bk.invite_send.take(&key, now))?;
    let to_key = name_key(&b.name);
    let to = invitee(&app, &key, &to_key).await?;
    let in_game = seated(&app, &to_key, &game);
    let sent = app
        .hub()
        .send_invite(&who, &game, to, in_game, now)
        .map_err(refusal)?;
    Ok(match sent {
        Invited::Created(invite) => no_store(StatusCode::CREATED, &st::InviteAnswer { invite }),
        Invited::Pending(invite) => no_store(StatusCode::OK, &st::InviteAnswer { invite }),
    })
}

/// `POST /seat/v1/invites/{inviteId}/accept` (§16.3) → 200 the seat.
pub(super) async fn accept(
    State(app): State<App>,
    Extension(reached): Extension<super::Reached>,
    headers: HeaderMap,
    Path(invite_id): Path<String>,
) -> Result<Response, SeatError> {
    let (me, game, who) = caller(&app, &headers)?;
    let key = me.profile.key.clone();
    if !seated(&app, &key, &game) {
        return Err(refusal(SeatCode::SessionRequired));
    }
    act(&app, &key)?;
    let now = app.now();
    app.hub()
        .accept_invite_id(&who, &invite_id, &game, now)
        .map_err(refusal)?;
    let seat = seat_answer(&app, &Origin::of(&headers, &reached), &key)?;
    Ok(no_store(StatusCode::OK, &st::SeatAnswer { seat }))
}

/// `POST /seat/v1/invites/{inviteId}/decline` (§16.3) → 204 (an unknown id too).
pub(super) async fn decline(
    State(app): State<App>,
    headers: HeaderMap,
    Path(invite_id): Path<String>,
) -> Result<StatusCode, SeatError> {
    let (me, _, _) = caller(&app, &headers)?;
    app.hub().decline_invite(&me.profile.key, &invite_id);
    Ok(StatusCode::NO_CONTENT)
}
