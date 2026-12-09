//! The game surfaces this server no longer serves (owner, 2026-12-04): the leaderboards
//! (`Scoreboard.*`), Monthly Rivals and ghosts, the Car Clubs, the inbox, the compare stats, the
//! daily credit bonus and the gameplay log. Each is still answered, with a success that holds
//! nothing, so the game's boot and menus go on as against an empty service: never a 404, which the hook turns into its offline 503 and the game into an error.
//!
//! One table for every Horizon game ([`answer`]), read before the game's own allowlist
//! (`super::data::GameData::served`): a method the game's schema names and this table lists is
//! [`super::forza::Served::Empty`], whatever the game's allowlist says; FM5's table
//! (`super::fm5`) names the same surfaces with its own rows. Nothing is read from or written to a
//! game store, nothing needs the lobby (friends, bans), and a transaction id is not kept.
//!
//! Kept: the Storefront and its shares, served again (owner, 2026-12-04: players see and share
//! each other's designs and tunes), and every livery and tune lookup and upload of
//! `ContentVersioning` and `OnlineProfile` (free roam shows other players' cars with them).
//!
//! Replies are `_Results` as JSON; the codec fills every field a reply leaves out with zero, empty,
//! false or the default datetime, so `{}` is a valid answer of any method.

use serde_json::{Value as Json, json};

/// How often the game polls the (empty) inbox, seconds: `Notifications.RetrieveForUser`'s and
/// `StartNewSession`'s `nextRetrieveSeconds`, and the Logon's `notificationPollIntervalSeconds`.
/// FM5 took 300 in the LAN lab; the inbox holds nothing, so the poll is rare.
pub const INBOX_POLL_SECONDS: i64 = 300;

/// How a dropped method is answered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Empty {
    /// `{}`: every field at its default.
    Nothing,
    /// A score acknowledged and not kept: a fresh `scoreId`, no file asked for.
    Score,
    /// A score and its recording in one call (FH3), acknowledged and not kept: a fresh `scoreId`.
    ScoreWithGhost,
    /// The inbox: no notification, the next poll in [`INBOX_POLL_SECONDS`].
    Inbox,
    /// The inbox's session: the next poll in [`INBOX_POLL_SECONDS`].
    InboxSession,
}

/// Whether `(Xls class, class short name, method)` is a dropped surface, and how it answers.
pub fn answer(xls: bool, short: &str, method: &str) -> Option<Empty> {
    Some(match (xls, short, method) {
        // Leaderboards, Monthly Rivals and ghosts.
        (false, "Scoreboard", "SubmitScore") => Empty::Score,
        (false, "Scoreboard", "SubmitScoreWithGhost") => Empty::ScoreWithGhost,
        (false, "Scoreboard", _) | (false, "Hopper", "GetGameOptions") => Empty::Nothing,
        // Car Clubs.
        (false, "CarClub", _) | (true, "Club", _) | (true, "User", "AcceptClubInvites") => {
            Empty::Nothing
        }
        // The inbox.
        (true, "Notifications", "RetrieveForUser") => Empty::Inbox,
        (true, "Notifications", "StartNewSession") => Empty::InboxSession,
        (true, "Notifications", _) => Empty::Nothing,
        // Compare stats, the daily credit bonus, the gameplay log.
        (false, "User", "GetCompareStatsForRelatedUsers" | "GetCompareStatsByBucket")
        | (false, "DailyCreditBonus", _)
        | (false, "GameplayLog", _) => Empty::Nothing,
        _ => return None,
    })
}

/// The reply of a dropped method.
pub fn reply(how: Empty) -> Json {
    match how {
        Empty::Nothing => json!({}),
        Empty::Score => {
            json!({ "scoreId": uuid::Uuid::new_v4().to_string(), "uploadFiles": false })
        }
        Empty::ScoreWithGhost => json!({ "scoreId": uuid::Uuid::new_v4().to_string() }),
        Empty::Inbox => json!({ "results": [], "nextRetrieveSeconds": INBOX_POLL_SECONDS }),
        Empty::InboxSession => json!({ "nonce": 1, "nextRetrieveSeconds": INBOX_POLL_SECONDS }),
    }
}
