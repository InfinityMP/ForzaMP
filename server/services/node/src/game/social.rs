// Ported from fi-surfaces src/game/proxy/universe/social.rs at fork af6522e (OD-254 M2 S6); the
// friend set is the registry's (DESIGN.md §7.3).
//! Friends inside the game (DESIGN.md §5.3 "Friends inside the game"; production:
//! `fi_surfaces::game::proxy::universe::social` over `fi_db::friends`): the one friend set the
//! friend-aware reads take ([`friends`]: the drivatars friend-first) and the banned players
//! nobody else is shown ([`hidden`]), read for a method by [`before`].
//!
//! A friend is an accepted friendship of `registry.sqlite` (SEAT_API.md §5) whose other side has
//! a profile for the caller's game and is not banned ([`fi_lobby::App::game_friends`]), oldest
//! friendship first (production's order), at most the registry's 100. The set is read once per
//! request, before the game store's job is queued: no transaction spans both files (DESIGN.md
//! §7.3, §7.4).

use super::errors::ApiError;
use super::local::sql_xuid;
use fi_lobby::game::GameCaller;
use fi_store::area::drivatars::Upload;
use serde_json::Value as Json;

/// What a Drivatar, livery or Storefront method needs from outside the game store, read
/// before its job is queued (DESIGN.md §7.4).
#[derive(Debug, Default)]
pub struct Before {
    /// The caller's friends' XUIDs ([`friends`]), when the method uses them.
    pub friends: Vec<i64>,
    /// The game's banned players ([`hidden`]), when the method shows other players' drivatars,
    /// liveries or Storefront files.
    pub hidden: Vec<i64>,
    /// A SaveDrivatarInformation's checked upload (`super::drivatars::upload_of`).
    pub drivatar: Option<Upload>,
}

/// The caller's friends as the game plane takes them (the module's rule): their XUIDs for the
/// caller's game, oldest friendship first (ties by XUID).
pub fn friends(lobby: &fi_lobby::App, caller: &GameCaller) -> Result<Vec<i64>, ApiError> {
    let mut list = lobby
        .game_friends(caller)
        .map_err(|_| ApiError::unavailable())?;
    list.sort_by_key(|f| (f.updated_ms, f.xuid));
    Ok(list.into_iter().map(|f| sql_xuid(f.xuid)).collect())
}

/// The game's banned players (the registry's `banned_xuids`): nobody else is offered their
/// drivatars (production's `VISIBLE`); their rows are kept and come back with an unban.
pub fn hidden(lobby: &fi_lobby::App, caller: &GameCaller) -> Result<Vec<i64>, ApiError> {
    Ok(lobby
        .registry()
        .banned_xuids(&caller.game)
        .map_err(|_| ApiError::unavailable())?
        .into_iter()
        .map(sql_xuid)
        .collect())
}

/// [`Before`] of a Drivatar, livery or Storefront method (`super::rpc::answer`); the
/// default for any other.
pub fn before(
    lobby: &fi_lobby::App,
    caller: &GameCaller,
    xls: bool,
    short: &str,
    method: &str,
    params: &Json,
) -> Result<Before, ApiError> {
    if super::drivatars::served(xls, short, method).is_some() {
        return super::drivatars::before(lobby, caller, method, params);
    }
    // Liveries and Storefront files of banned players are nobody else's to see (production's
    // `VISIBLE` in `fi_db::storefront` and `fi_db::liveries`).
    if super::liveries::is_livery(xls, short, method)
        || super::storefront::served(xls, short, method).is_some()
    {
        return Ok(Before {
            hidden: hidden(lobby, caller)?,
            ..Before::default()
        });
    }
    Ok(Before::default())
}
