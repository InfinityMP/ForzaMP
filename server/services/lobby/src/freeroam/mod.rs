//! The free-roam hosts' shared state on the VM (LOBBY_API.md §8, §7.1): the game's
//! `gameserverds`, `gameserverms`, `sessiondirectory` (MPSD) and `momatch` (SmartMatch) calls,
//! which the local server forwards as `ANY /vm/v1/freeroam/{host}/{path}`, answered by today's
//! handlers (MATCHMAKING_API.md §4a) over an in-memory store keyed by lobby.
//!
//! | Module | What |
//! | --- | --- |
//! | [`doc`] | The documents (a copy of `fi_surfaces::game::freeroam::doc`) |
//! | [`store`] | Sessions, tickets and the two routing facts, in memory |
//! | [`handlers`] | The four hosts' requests over a [`handlers::World`] (the caller's lobby) |
//!
//! `fi_surfaces::game::freeroam` keeps serving the platform unchanged until the OD-253 cutover;
//! this is a copy, not a shared library, so the platform's behaviour cannot move with it.

pub mod doc;
pub mod handlers;
pub mod store;

use serde_json::json;
use store::{SessionKey, Store};

/// FH2's service config id (title 0x1A96545B), of its car meet invite sessions (each game's is
/// its [`doc::SessionProfile::invite`]).
pub const INVITE_SCID: &str = doc::FH2_INVITE_SCID;
/// The template of FH2's invite sessions.
pub const INVITE_TEMPLATE: &str = doc::FH2_INVITE_TEMPLATE;
/// The longest session name the game's car meet field carries.
pub const INVITE_NAME_MAX: usize = 64;

/// One invited player: XUID and the gamertag the game shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Invited {
    /// XUID.
    pub xuid: i64,
    /// The registered name (cut to the game's 15 characters here).
    pub gamertag: Option<String>,
}

/// The document of a car meet invite session (MATCHMAKING_API.md §3.8, the platform's
/// `freeroam::invite::create_owned`): every invited player an inactive, unreserved member, its
/// server `world` (each member then reads its own route). `official` marks an Official Lobby's
/// group session (each member sees only its own host claim).
pub fn invite_doc(
    game: &str,
    world: Option<std::net::SocketAddr>,
    members: &[Invited],
    official: bool,
    now: i64,
) -> serde_json::Value {
    let stamp = doc::iso_ms(now);
    let profile = doc::SessionProfile::of(game);
    let mut session = doc::new_target_session(profile, uuid::Uuid::new_v4(), &stamp);
    if official {
        session[doc::FI_OFFICIAL] = json!(true);
    }
    session["constants"]["custom"] = json!({
        "hopperId": 0,
        "EnableFullArbitration": true,
        "gameServerPlatform": {
            "gameVariantId": profile.invite.game_variant,
            "gsiSetId": profile.invite.gsi_set,
            "maxAllowedPlayers": profile.invite.max_players,
        },
    });
    session["properties"]["system"]["joinRestriction"] = json!("none");
    session["properties"]["system"]["readRestriction"] = json!("none");
    for m in members {
        let me = doc::Me {
            xuid: m.xuid,
            gamertag: doc::game_tag(m.gamertag.as_deref(), m.xuid),
            device_token: String::new(),
            title_id: profile.title_id,
        };
        doc::invite(&mut session, &me, &stamp);
    }
    let location = doc::location_of(&session, profile);
    doc::set_server(&mut session, doc::server_entry(world, &location));
    doc::count_members(&mut session);
    session
}

/// Creates lobby `lobby`'s car meet invite session for `members`, owned by `owner` (a profile
/// id), its server `world` (the owner's own route); the lobby's earlier invite sessions end,
/// whoever owned them. Returns its key; `None` when `lobby` is not a UUID or the store is full.
#[allow(clippy::too_many_arguments)]
pub fn create_invite(
    store: &mut Store,
    game: &str,
    owner: &str,
    lobby: &str,
    world: Option<std::net::SocketAddr>,
    members: &[Invited],
    official: bool,
    now: i64,
) -> Option<SessionKey> {
    let lobby_uuid = uuid::Uuid::parse_str(lobby).ok()?;
    let prefix = store::invite_prefix(&lobby_uuid);
    // The prefix and lobby id take 47 characters; 16 random hex characters end it at 63.
    let suffix = uuid::Uuid::new_v4().simple().to_string();
    let name = format!("{prefix}{}", &suffix[16..]);
    let invite = doc::SessionProfile::of(game).invite;
    let key = SessionKey::new(game, invite.scid, invite.template, &name)?;
    let session = invite_doc(game, world, members, official, now);
    doc::storable(&session, handlers::MAX_DOC).ok()?;
    store.end_with_prefix(game, &prefix, now);
    if store.live(&key, now).is_some() {
        return None;
    }
    store
        .save(&key, owner, Some(lobby.to_owned()), session, true, now)
        .ok()?;
    Some(key)
}
