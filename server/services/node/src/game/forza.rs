// Copied from fi-surfaces src/game/proxy/forza.rs at fork e7566ea and trimmed to the local
// server (OD-253 B3a debt: shared game-plane code, moved to one crate when fi-surfaces'
// SQL path is deleted, SERVER_PLAN.md §5). Reply builders are unchanged, so the bytes the
// game reads are the production ones (world-tests compares them).
//! The Forza RPC methods served (SER-M3 step 4; the free set PV1-Q11, OD-34), which deployment
//! serves which ([`served`], the one allowlist), and their replies as pure functions of the player
//! and the decoded `_Parameters`, ported from the Beta's
//! `server/src/forza.rs` (`handle` :111-293, `user_logon` :480-528, `user_data` :531-548,
//! `permissions` :474). The storage half of the stored methods is `super::rpc`; these builders
//! are what the golden replay checks. The dropped surfaces (`super::dropped`) are answered before
//! this allowlist is read.
//!
//! Replies are `_Results` as JSON; the codec (`fi_xtsw`, lenient JSON → value) fills every field
//! a builder leaves out with zero, empty, false or the default datetime, as the Beta's did.

use serde_json::{Value as Json, json};

/// The player card the game reports (`fi_db::gameplane::Card` in production).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Card {
    /// `currentCareerLevel` (stored from 0; the game shows level + 1).
    pub career_level: u32,
    /// `currentBadgeId`.
    pub badge_id: u16,
    /// `currentPlayerTitleId`.
    pub player_title_id: u16,
}

/// A player's Car Club fields (`fi_db::clubs::Badge` in production). The default (no club, not
/// taking invites) is what rows of other players show; the caller's own is [`NO_CLUB`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Badge {
    /// `(clubId, clubTag, roleInClub)`; `None` outside a club.
    pub club: Option<(i32, String, i16)>,
    /// `acceptsClubInvites`.
    pub accepts_invites: bool,
}

/// Every player's own Car Club fields since the Car Clubs were dropped (owner, 2026-12-04): no
/// club, and invites taken as a player without a club setting always was, so the Logon's and
/// UserData's bytes are those of a player never in a club. Club rows kept from before are not read.
pub const NO_CLUB: Badge = Badge {
    club: None,
    accepts_invites: true,
};

/// How often the game polls Notifications.RetrieveForUser (it also honours `nextRetrieveSeconds`).
pub const POLL_SECONDS: i64 = super::dropped::INBOX_POLL_SECONDS;

/// An instant as the game's reader parses it (production's `boards::game_time`): the
/// Storefront's times, FH3's `KeepAlive` clock.
pub fn game_time(at: fi_domain::UnixMs) -> Json {
    let wire = fi_protocol::instant::format_unix_ms(at.millis()).unwrap_or_default();
    let text = match wire.get(..23) {
        Some(head) => format!("{head}Z"),
        None => wire,
    };
    if fi_xtsw::valid_datetime(&text) {
        Json::String(text)
    } else {
        Json::Null
    }
}

/// The gamertag fields of the game hold 15 characters (UTF-16 units), like Xbox's.
pub const GAME_TAG_CHARS: usize = 15;

/// The language of server texts (`X-Fh2-Lang`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lang {
    /// English (the default).
    En,
    /// Brazilian Portuguese.
    PtBr,
}

impl Lang {
    /// From `X-Fh2-Lang`: any `pt` tag is pt-BR, anything else English.
    pub fn from_header(value: Option<&str>) -> Lang {
        match value.map(|v| v.trim().to_ascii_lowercase()) {
            Some(v) if v.starts_with("pt") => Lang::PtBr,
            _ => Lang::En,
        }
    }
}

/// The player as the replies show them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Player {
    /// XUID.
    pub xuid: u64,
    /// The gamertag as the game shows it (at most [`GAME_TAG_CHARS`]).
    pub gamertag: String,
    /// The card last reported.
    pub card: Card,
}

/// An Xls error answer (status 2, HRESULT `0x80510000 | code`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct XlsError {
    /// The code.
    pub code: u32,
    /// English, for the game's log.
    pub message: &'static str,
}

/// A builder's answer: `_Results` JSON or an Xls error.
pub type Reply = Result<Json, XlsError>;

/// How a served method is answered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Served {
    /// From the parameters alone ([`pure`]).
    Pure,
    /// With the profile's stored state (`super::rpc`).
    Store,
    /// A dropped surface's empty success ([`super::dropped`]): no store, no lobby.
    Empty(super::dropped::Empty),
}

/// The game plane's allowlist of the Forza RPC (SERVER.md §9): how
/// `(Xls class, short class name, method)` is answered; `None`: not served (`GAME.NOT_SERVED`,
/// which the hook turns into its offline 503). The production allowlist minus what is not ported
/// (vinyl groups and tunes), with the liveries (`super::liveries`), the Storefront and its
/// libraries (`super::storefront`) and the drivatars (`super::drivatars`) over every player's rows
/// of the game store. The dropped surfaces
/// (`super::dropped`) are answered before this table is read.
pub fn served(xls: bool, short: &str, method: &str) -> Option<Served> {
    use Served::{Pure, Store};
    Some(match (xls, short, method) {
        (false, "User", "Logon") => Store,
        (true, "User", "GetUserData") => Store,
        (false, "User", "SetPlayerCardInfo") => Store,
        (false, "OnlineProfile", "UpdateAll" | "UpdateAllTables") => Store,
        (true, "Transaction", "Reconcile") => Store,
        (xls, short, method) if super::liveries::is_livery(xls, short, method) => Store,
        (xls, short, method) if super::storefront::served(xls, short, method).is_some() => Store,
        (xls, short, method) if super::drivatars::served(xls, short, method).is_some() => Store,
        (xls, short, method) if super::liveries::curated(xls, short, method).is_some() => Pure,
        (false, "User", "GetPermissionsTable")
        | (false, "User", "GetEconomySettings")
        | (false, "User", "RetrieveOnlineCredits")
        | (false, "User", "GetOwnedProducts")
        | (false, "Hopper", "GetPlayerSkills")
        | (true, "User", "SetFriends") => Pure,
        _ => return None,
    })
}

/// Whether the game reconciles the method's transactions (Xls `Transaction.Reconcile`), so a
/// request of it with `X-TransactionId` keeps its reply: `User.RetrieveOnlineCredits` (credits the
/// service grants), the only method the Beta's captures show with a transaction id (137 requests,
/// every one of them). Any other method's transaction id is not stored, and a Reconcile of it
/// answers Xls error 6.
pub fn reconcilable(xls: bool, short: &str, method: &str) -> bool {
    matches!(
        (xls, short, method),
        (false, "User", "RetrieveOnlineCredits")
    )
}

/// The reply of a [`Served::Pure`] method over `data`'s game; `None` for any other (or when the
/// game lacks the table it needs).
pub fn pure(
    data: &super::data::GameData,
    xls: bool,
    short: &str,
    method: &str,
    params: &Json,
) -> Option<Json> {
    if let Some(curated) = super::liveries::curated(xls, short, method) {
        return Some(curated);
    }
    Some(match (xls, short, method) {
        (false, "User", "GetPermissionsTable") => permissions_table(data.permission_ids()),
        (false, "User", "GetEconomySettings") => economy_settings(),
        // Transactional (X-TransactionId): credits granted by the service. None yet.
        (false, "User", "RetrieveOnlineCredits") => json!({ "credit": 0 }),
        // No products: an empty `ownedProducts` (the codec fills what a reply leaves out).
        (false, "User", "GetOwnedProducts") => json!({}),
        // The matchmaking skill a car meet ticket asks for first (capture 2026-10-30, the
        // only method the game called that was refused): every requested player at the skill the
        // game itself sends when unanswered, on its current team (OD-144).
        (false, "Hopper", "GetPlayerSkills") => player_skills(params),
        // The friends the console knows (from social.xboxlive.com, i.e. ours): nothing to keep.
        (true, "User", "SetFriends") => json!({}),
        _ => return None,
    })
}

/// The skill the game puts in its car meet ticket when GetPlayerSkills goes unanswered.
pub const DEFAULT_SKILL: i64 = 25;
/// Most players a GetPlayerSkills reply carries (a lobby is 12).
const MAX_SKILLS: usize = 16;

/// GetPlayerSkills' reply: each requested player (at most [`MAX_SKILLS`]) at [`DEFAULT_SKILL`],
/// kept on its current team; no level target.
fn player_skills(params: &Json) -> Json {
    let skills: Vec<Json> = params["playerSkillRequests"]
        .as_array()
        .map(|requests| {
            requests
                .iter()
                .take(MAX_SKILLS)
                .map(|r| {
                    json!({
                        "xuid": r["xuid"].clone(),
                        "skillLevel": DEFAULT_SKILL,
                        "teamIndexRecommendation": r["currentTeamIndex"].as_i64().unwrap_or(0),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    json!({ "playerSkillData": skills, "playerLevelToTarget": 0 })
}

/// How many method ids FH2's permission table holds (its MethodPermission list's capacity); FM5's
/// too. Each game's count is its game data's (`super::data::GameData::permission_ids`).
pub const PERMISSION_IDS: usize = 0x100;

/// The MethodPermission list of GetPermissionsTable and Logon: every id `0..ids` of the game's
/// table, enabled with access 0. The PermissionsLoader asks at boot, and until it gets an answer
/// the game treats the service as down; a method missing from the table reads as access 4
/// ("server unavailable"), and rivals need ids 0x51/0x54/0x59/0x5b to upload times and ghosts.
pub fn permissions(ids: usize) -> Json {
    (0..ids)
        .map(|id| json!({ "methodId": id, "tier": 0, "isEnabled": true, "access": 0 }))
        .collect()
}

/// User.GetPermissionsTable of a game whose table holds `ids` method ids.
pub fn permissions_table(ids: usize) -> Json {
    json!({ "permissions": permissions(ids), "featureAreasBanMask": 0, "userFlags": 0 })
}

/// The game data file of `User.GetEconomySettings`' settings.
pub const ECONOMY_SETTINGS_FILE: &str = "fh2/economy-settings.json";

/// The settings object of [`ECONOMY_SETTINGS_FILE`], read once.
pub static ECONOMY_SETTINGS: fi_gamedata::Lazy<Json> =
    fi_gamedata::Lazy::new(|| fi_gamedata::parse(ECONOMY_SETTINGS_FILE, economy_from_json));

/// The settings of an economy settings JSON: an object.
pub fn economy_from_json(text: &str) -> Result<Json, String> {
    let v: Json = serde_json::from_str(text).map_err(|e| e.to_string())?;
    if v.as_object().is_none_or(|o| o.is_empty()) {
        return Err("the settings must be a non-empty object".to_owned());
    }
    Ok(v)
}

/// User.GetEconomySettings: the game's own offline values (read from its ForzaEconomyModule by the
/// Beta's economy probe, 2026-10-13), so the game data's [`ECONOMY_SETTINGS_FILE`]. The module uses
/// whatever the server sends instead of its own, so these stay identical; zeros would zero the
/// rewards.
pub fn economy_settings() -> Json {
    json!({ "settings": *ECONOMY_SETTINGS })
}

/// The message center's tabs (at most 7), sent in the Logon reply: a page shows nothing until it
/// has categories. A notification's category is `(notificationType >> 8) & 0x7f`.
pub fn categories(lang: Lang) -> Json {
    let list: [(i64, &str, &str, &str, &str); 7] = [
        (
            2,
            "Messages",
            "Messages from other players and the server",
            "Mensagens",
            "Mensagens de outros jogadores e do servidor",
        ),
        (
            4,
            "Rivals",
            "Challenges: friends who beat your times",
            "Rivais",
            "Desafios: amigos que bateram seus tempos",
        ),
        (
            7,
            "Club",
            "Your club's invites, members and notice board",
            "Clube",
            "Convites, membros e mural do seu clube",
        ),
        (
            5,
            "Gifts",
            "Credits, cars and items received",
            "Presentes",
            "Créditos, carros e itens recebidos",
        ),
        (
            3,
            "Rewards",
            "Drivatar and shared content payouts",
            "Recompensas",
            "Pagamentos de drivatar e de conteúdo compartilhado",
        ),
        (1, "News", "ForzaMP news", "Notícias", "Notícias do ForzaMP"),
        (6, "Notices", "Account notices", "Avisos", "Avisos da conta"),
    ];
    list.iter()
        .map(|&(t, en, en_d, pt, pt_d)| {
            let (name, description) = match lang {
                Lang::En => (en, en_d),
                Lang::PtBr => (pt, pt_d),
            };
            json!({ "type": t, "name": name, "description": description, "backgroundImageFileId": 0 })
        })
        .collect()
}

/// The UserData struct (Logon, Xls User.GetUserData, every row naming a player) of a player
/// whose club is not read (boards, drivatars, inbox): no club, not taking invites.
pub fn user_data(player: &Player) -> Json {
    user_data_in(player, &Badge::default())
}

/// The UserData struct with the player's Car Club fields (CR-S70): its club of the reader's mode
/// (`clubId`, `clubTag`, `roleInClub`; 0 and empty outside a club) and `acceptsClubInvites`.
/// `clubTopTierCount` stays 0: the ladder's reward tiers are not served (no owner decision).
pub fn user_data_in(player: &Player, badge: &Badge) -> Json {
    let (club_id, tag, role) = match &badge.club {
        Some((id, tag, role)) => (*id, tag.as_str(), *role),
        None => (0, "", 0),
    };
    json!({
        "qwXuid": player.xuid,
        "wzGamerTag": player.gamertag,
        "flags": 0,
        "clubId": club_id,
        "clubTag": tag,
        "clubTopTierCount": 0,
        "roleInClub": role,
        "acceptsClubInvites": badge.accepts_invites,
        "currentCareerLevel": player.card.career_level,
        "currentBadgeId": player.card.badge_id,
        "currentPlayerTitleId": player.card.player_title_id,
    })
}

/// Xls User.GetUserData.
pub fn get_user_data(player: &Player, badge: &Badge) -> Json {
    json!({ "userData": user_data_in(player, badge) })
}

/// Xls User.GetUserDatas (FH3): each player's UserData, in the order asked.
pub fn get_user_datas(players: &[(Player, Badge)]) -> Json {
    let list: Vec<Json> = players.iter().map(|(p, b)| user_data_in(p, b)).collect();
    json!({ "userDatas": list })
}

/// The card a Logon reports (`loginData`).
pub fn logon_card(params: &Json) -> Card {
    card_of(&params["loginData"])
}

/// The card of a SetPlayerCardInfo (or of `loginData`).
pub fn card_of(v: &Json) -> Card {
    let n = |k: &str| v[k].as_u64().unwrap_or(0);
    Card {
        career_level: u32::try_from(n("currentCareerLevel")).unwrap_or(u32::MAX),
        badge_id: u16::try_from(n("currentBadgeId")).unwrap_or(0),
        player_title_id: u16::try_from(n("currentPlayerTitleId")).unwrap_or(0),
    }
}

/// The game's title version of a Logon (kept for support).
pub fn logon_title_version(params: &Json) -> Option<i32> {
    params["loginData"]["titleVersion"]
        .as_i64()
        .and_then(|v| i32::try_from(v).ok())
}

/// User.Logon: the game repeats it until it succeeds, and nothing else of the Forza services
/// starts before. `tables_tran_id` is the stored checkpoint of the last UpdateAllTables: equal to
/// the client's, it means "nothing to resend"; without one, the client's own count is echoed.
/// `permission_ids`: how many method ids the game's permission table holds.
pub fn logon(
    player: &Player,
    badge: &Badge,
    tables_tran_id: Option<i32>,
    params: &Json,
    lang: Lang,
    permission_ids: usize,
) -> Json {
    let checkpoint = tables_tran_id
        .map(Json::from)
        .unwrap_or_else(|| params["loginData"]["clientProfile"]["transactionCount"].clone());
    json!({
        "responseData": {
            "isProfileValid": true,
            "lastOnlineProfileUpdateAllTablesTranId": checkpoint,
            // The Logon reply replaces the permissions table too.
            "permissions": permissions(permission_ids),
            "featureAreasBanMask": 0,
            "userFlags": 0,
            "upsellOfferId": 0,
            "upsellText": "",
            "vipOfferIds": [],
            "userData": user_data_in(player, badge),
            "notificationNonce": 0,
            "notificationPollIntervalSeconds": POLL_SECONDS,
            "defaultFriendsPollIntervalSeconds": 300,
            "maxFriendsPollIntervalSeconds": 900,
            "notificationCategories": categories(lang),
            "gameplayLogConfig": { "Enabled": false, "FlushInterval": 0, "Throttle": "" },
            "defaultTimeoutMs": 30000,
            "defaultContentTimeoutMs": 60000,
            "defaultInGameTimeoutMs": 15000,
            // FH2's `carsToUnshareFromGame` and discount lists (FH3: gone) are the codec's empty
            // lists; every key here is a field of both games' reply.
        }
    })
}

/// The reply of a successful OnlineProfile.UpdateAll or UpdateAllTables (an empty `_Results`),
/// the same whether the update was stored or refused by a gate: the game cannot tell the two
/// apart.
pub fn updated() -> Json {
    json!({})
}

/// Transaction.Reconcile: the whole kept reply (12-byte header and results), which the game
/// parses as if it had just arrived; without one, Xls error 6 closes the transaction as failed so
/// the game stops asking.
pub fn reconcile(kept: Option<&[u8]>) -> Reply {
    match kept {
        Some(body) => Ok(json!({
            "WebRequestPayload": fi_xtsw::hex(body),
            "cbMaxAvailable": body.len(),
        })),
        None => Err(XlsError {
            code: 6,
            message: "unknown transaction",
        }),
    }
}

/// The numbers of an UpdateAll kept as a `profile_sync` progression fact, from the merged
/// profile, as an accepted sync's (`accepted: true`, `refusal: null`); a sync the integrity gates
/// refuse records it with `accepted: false` and the gate's rule in `refusal` (`super::rpc`).
/// `level` is `playerRaceHistory[0].level` as the game reported it, the in-band step (level-ups
/// inside the current colour band, CR-S81); `driverLevel` is the driver level the XP reaches
/// (`fi_gamedb::gates::driver_level`, null without an XP), the one the gates measure.
pub fn profile_sync_fact(merged: &Json) -> serde_json::Map<String, Json> {
    let history = &merged["playerHistory"][0];
    let race = &merged["playerRaceHistory"][0];
    let top = race["topSpeed"].as_f64().filter(|v| v.is_finite());
    let mut data = serde_json::Map::new();
    data.insert("credits".into(), history["credits"].as_u64().into());
    data.insert("xp".into(), race["xp"].as_u64().into());
    data.insert("level".into(), race["level"].as_u64().into());
    let driver = race["xp"]
        .as_u64()
        .map(|xp| fi_gamedb::gates::driver_level(i64::try_from(xp).unwrap_or(i64::MAX)));
    data.insert("driverLevel".into(), driver.into());
    data.insert("winnings".into(), race["totalWinnings"].as_u64().into());
    data.insert("topSpeedMps".into(), top.into());
    data.insert("accepted".into(), true.into());
    data.insert("refusal".into(), Json::Null);
    data
}

/// One table of an UpdateAllTables: its rows by key and the keys its `delete<Table>` list removes.
#[derive(Clone, Debug, PartialEq)]
pub struct TableUpdate {
    /// The table's name (`garageCars`).
    pub name: String,
    /// Rows by their key (`id`, `Id` or `trackId`; else `#<index>`).
    pub rows: serde_json::Map<String, Json>,
    /// Keys to remove.
    pub deletes: Vec<String>,
}

fn key_text(v: &Json) -> String {
    match v {
        Json::String(s) => s.clone(),
        other => other.to_string(),
    }
}

/// The tables of an UpdateAllTables (the Beta's `apply_tables`): every list field but
/// `transactionId` and the `delete*` lists, with rows or deletions. Takes the decoded parameters
/// by value: the rows move into the result, nothing is copied.
pub fn table_updates(params: Json) -> Vec<TableUpdate> {
    let Json::Object(obj) = params else {
        return Vec::new();
    };
    let (delete_lists, lists): (serde_json::Map<String, Json>, serde_json::Map<String, Json>) =
        obj.into_iter().partition(|(k, _)| k.starts_with("delete"));
    let mut out = Vec::new();
    for (name, value) in lists {
        if name == "transactionId" {
            continue;
        }
        let Json::Array(rows) = value else {
            continue;
        };
        let mut chars = name.chars();
        let delete_key = match chars.next() {
            Some(first) => format!("delete{}{}", first.to_ascii_uppercase(), chars.as_str()),
            None => continue,
        };
        let deletes: Vec<String> = delete_lists
            .get(&delete_key)
            .and_then(Json::as_array)
            .map(|a| a.iter().map(key_text).collect())
            .unwrap_or_default();
        if rows.is_empty() && deletes.is_empty() {
            continue;
        }
        let mut by_key = serde_json::Map::new();
        for (i, row) in rows.into_iter().enumerate() {
            let key = ["id", "Id", "trackId"]
                .iter()
                .find_map(|k| row.get(*k))
                .map(key_text)
                .unwrap_or_else(|| format!("#{i}"));
            by_key.insert(key, row);
        }
        out.push(TableUpdate {
            name,
            rows: by_key,
            deletes,
        });
    }
    out
}

/// The `tables_sync` fact of an UpdateAllTables (EVENTS.md §3.3), as an accepted sync's
/// (`accepted: true`, `refusal: null`); a refused one is recorded with `accepted: false` and the
/// garage gate's rule in `refusal` (`super::rpc`).
pub fn tables_sync_fact(tables: &[TableUpdate]) -> serde_json::Map<String, Json> {
    let mut data = serde_json::Map::new();
    data.insert(
        "tables".into(),
        tables.iter().map(|t| Json::from(t.name.clone())).collect(),
    );
    data.insert(
        "rows".into(),
        tables.iter().map(|t| t.rows.len()).sum::<usize>().into(),
    );
    data.insert("accepted".into(), true.into());
    data.insert("refusal".into(), Json::Null);
    data
}

/// The gamertag the game shows for a plain name (OD-120): the first [`GAME_TAG_CHARS`]
/// characters.
pub fn game_tag(name: &str) -> String {
    name.chars().take(GAME_TAG_CHARS).collect()
}

const NAME_FIRST: &[&str] = &[
    "Apex", "Late", "Neon", "Curb", "Ghost", "Redline", "Slip", "Turbo", "Horizon", "Gravel",
    "Nitro", "Midnight", "Drift", "Torque", "Chrome", "Dusty", "Rapid", "Silent", "Wild", "Lucky",
    "Brave", "Crimson", "Solar", "Rally",
];
const NAME_SECOND: &[&str] = &[
    "Hunter", "Braker", "Rider", "Kisser", "Line", "Rita", "Sam", "Taxi", "Hero", "Grace", "Nico",
    "Mara", "King", "Fox", "Wolf", "Viper", "Pilot", "Comet", "Duke", "Nova", "Rex", "Joy",
    "Blaze", "Storm",
];

/// A stable, readable gamertag for an XUID that is not a player (the game looks up every grid
/// driver; offline AI drivatars get a name), at most [`GAME_TAG_CHARS`].
pub fn generated_gamertag(xuid: u64) -> String {
    let mut h = xuid ^ 0x9e37_79b9_7f4a_7c15;
    h = (h ^ (h >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    h = (h ^ (h >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    h ^= h >> 31;
    let len = |l: usize| u64::try_from(l).unwrap_or(1);
    let a = NAME_FIRST[usize::try_from(h % len(NAME_FIRST.len())).unwrap_or(0)];
    let b = NAME_SECOND[usize::try_from((h >> 16) % len(NAME_SECOND.len())).unwrap_or(0)];
    let n = (h >> 32) % 100;
    let mut tag = format!("{a}{b}{n}");
    tag.truncate(GAME_TAG_CHARS);
    tag
}
