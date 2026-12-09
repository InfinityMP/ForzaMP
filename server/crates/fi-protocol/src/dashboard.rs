//! The play dashboard's internal reads (DASHBOARD_API.md, CR-S82, OD-168): `/internal/dashboard/v1`
//! on the platform's second listener, read only by `apps/play`'s server. Wire shapes only; the
//! queries live in `fi_db::dashboard`, the handlers in `fi_surfaces::dashboard`. The TypeScript
//! mirror is `packages/contracts/src/dashboard.ts`.
//!
//! No shape here carries an XUID, an account id, a Discord user id, an e-mail or an address
//! (DASHBOARD_API.md §1): people are keyed by their plain name, lobbies by `worldId`.

use serde::{Deserialize, Serialize};

/// The header every request carries (constant-time compared with `FI_DASHBOARD_KEY`).
pub const KEY_HEADER: &str = crate::headers::FI_DASHBOARD_KEY;
/// `GET /lobbies` without `limit`.
pub const LOBBIES_DEFAULT_LIMIT: u32 = 50;
/// The largest `limit` of `GET /lobbies`.
pub const LOBBIES_MAX_LIMIT: u32 = 100;

/// `Live.lobbies`: the lobbies `GET /lobbies` can list (open, unexpired, audience `everyone`, no
/// allow-list, not in the pineapple pool), full ones included.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveLobbies {
    /// Every listed lobby of the game.
    pub open: u64,
}

/// `GET /live`: the game's live aggregates.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Live {
    /// When read (RFC 3339 UTC, the database clock).
    pub at: String,
    /// The game (`fh2`).
    pub game: String,
    /// Admitted, unexpired, non-dedicated play sessions.
    pub online: u64,
    /// The listed lobbies.
    pub lobbies: LiveLobbies,
    /// The game's online capacity (`null`: unlimited).
    pub capacity: Option<i32>,
}

/// `Lobby.host`: the host's public card. Absent when the host is not listed on the dashboard
/// (hidden, banned, inactive, `social_hidden_at` or `web_listed = false`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LobbyHost {
    /// The plain name (OD-120).
    pub name: String,
    /// The linked Discord account's global name, else its username (DB-Q2); absent when unlinked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub discord_name: Option<String>,
    /// A Discord avatar exists (the site builds `/img/avatar/<name>.webp`).
    pub avatar: bool,
}

/// One lobby of `GET /lobbies`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Lobby {
    /// The world id (lowercase UUID; the launcher's `forzamp-horizon://join/<worldId>`).
    pub world_id: String,
    /// The world's name.
    pub name: String,
    /// The host's card, when listed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host: Option<LobbyHost>,
    /// Seated players (the host counts unless the world is dedicated).
    pub players: i32,
    /// Seats.
    pub max_players: i32,
    /// No seat to offer (seated, reserved and invited seats fill it): listed greyed out (DB-Q7).
    pub full: bool,
    /// `freeroam` | `roadtrip`.
    pub activity: String,
    /// The host's coarse region, when located.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region: Option<String>,
    /// A modded world (display only: any mod set joins, T-1110-NOMODMATCH).
    pub mods: bool,
    /// A dedicated world.
    pub dedicated: bool,
    /// When it opened (RFC 3339 UTC).
    pub created_at: String,
}

/// `GET /lobbies`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LobbyList {
    /// Not full first, then most players, then newest.
    pub items: Vec<Lobby>,
}

/// A car (a stat row's, a garage's, a creation's, the catalog's).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BoardCar {
    /// The game's car id.
    pub id: i32,
    /// The catalog's name ("Toyota 2000 GT 1969").
    pub name: String,
    /// The class letter of its `car_class_id` (`D` to `X`, `R`).
    pub class: String,
    /// The display PI (608).
    pub pi: i64,
}

/// Players per page of `GET /players` (DASHBOARD_API.md §4).
pub const PLAYERS_PAGE_SIZE: u32 = 25;
/// The last page of `GET /players`.
pub const PLAYERS_MAX_PAGE: u32 = 100;
/// The shortest `q` of `GET /players`.
pub const PLAYERS_QUERY_MIN: usize = 2;
/// The longest `q` of `GET /players`.
pub const PLAYERS_QUERY_MAX: usize = 15;
/// The largest avatar `GET /media/avatar/{name}` relays, in bytes.
pub const AVATAR_MAX_BYTES: usize = 524_288;

/// How a stat row is shown (§4); the server sends the contract's units (`temperature` °C, `load`
/// N, both converted from the game's storage).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StatFormat {
    /// An integer count.
    Int,
    /// Credits.
    Credits,
    /// Seconds.
    Duration,
    /// Metres.
    Distance,
    /// Metres per second.
    Speed,
    /// 0-100.
    Percent,
    /// A plain decimal average.
    Average,
    /// A car (`StatRow.car`).
    Car,
    /// A radio station (`StatRow.station` when named).
    Radio,
    /// g.
    Gforce,
    /// °C.
    Temperature,
    /// Newtons.
    Load,
    /// Metres.
    Stroke,
    /// `n / of`.
    Of,
}

impl StatFormat {
    /// The format of a layout row's name (`fi_gamedb::stats`).
    pub fn parse(text: &str) -> Option<StatFormat> {
        serde_json::from_value(serde_json::Value::String(text.to_owned())).ok()
    }
}

/// One row of a Statistics tab.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StatRow {
    /// The layout's stable key (the site's label key).
    pub key: String,
    /// How it is shown.
    pub format: StatFormat,
    /// In the format's unit (a car id for `car`, a station id for `radio`).
    pub value: f64,
    /// `of`: the game's total.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub of: Option<i64>,
    /// `car`: the car.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub car: Option<BoardCar>,
    /// `radio`: the station's name (absent for "None", which is the site's copy).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub station: Option<String>,
}

/// One Statistics tab with at least one row.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StatTab {
    /// `general`, `online`, `drivatar`, `discovery`, `single-player`, `skills`, `records`,
    /// `storm-island`.
    pub tab: String,
    /// In the game's display order.
    pub rows: Vec<StatRow>,
}

/// A player's public card.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlayerCard {
    /// The plain name (OD-120).
    pub name: String,
    /// The linked Discord account's global name, else its username (DB-Q2).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub discord_name: Option<String>,
    /// A Discord avatar exists.
    pub avatar: bool,
    /// The driver level the game shows, 1 to 999, from the XP total; absent without XP.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub level: Option<u32>,
    /// The XP total (the online profile's, else the Logon's); absent without XP.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub xp: Option<u64>,
    /// An active play session now.
    pub online: bool,
    /// The latest of the last logon, presence and session end (RFC 3339 UTC).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_seen_at: Option<String>,
    /// The opaque profile ref (§5.1): snapshot files only, never on a live route or a page.
    #[serde(default, rename = "ref", skip_serializing_if = "Option::is_none")]
    pub ref_: Option<String>,
}

/// `GET /players?game&q&sort&page`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlayerList {
    /// Listed profiles matching.
    pub total: u64,
    /// The page (1 to 100).
    pub page: u32,
    /// At most 25.
    pub rows: Vec<PlayerCard>,
}

/// `GET /players/{name}?game`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlayerProfile {
    /// The card.
    pub card: PlayerCard,
    /// Profile created (RFC 3339 UTC).
    pub since: String,
    /// The Statistics tabs with rows.
    pub tabs: Vec<StatTab>,
}

/// `fm5/profiles/<lower(name)>.json` (§5.3, CR-S109): one listed Forza Motorsport 5 career.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Fm5Career {
    /// The card (`level`/`xp` are the career's `profile_progress`, as the
    /// game sent them, never FH2's curve).
    pub card: PlayerCard,
    /// Career created (RFC 3339 UTC).
    pub since: String,
    /// The stored progress; every absent number is omitted.
    pub progress: Fm5Progress,
}

/// An FM5 career's `profile_progress` numbers (GAME_PLATFORM.md §3a "Career and scores (M7)").
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Fm5Progress {
    /// `playerRaceHistory[0].level`, as the game sends it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub level: Option<u32>,
    /// `playerRaceHistory[0].xp`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub xp: Option<u64>,
    /// `playerHistory[0].credits`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub credits: Option<u64>,
    /// The stored `garageCars` rows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cars: Option<u32>,
}

/// The hourly snapshot's format version (`manifest.json` `version`, DASHBOARD_API.md §5).
pub const SNAPSHOT_VERSION: u32 = 1;
/// The snapshots kept (`current` and the two before it).
pub const SNAPSHOTS_KEPT: usize = 3;
/// The largest snapshot written, in bytes (512 MiB).
pub const SNAPSHOT_MAX_BYTES: u64 = 512 * 1024 * 1024;

/// `manifest.json` (§5).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotManifest {
    /// [`SNAPSHOT_VERSION`].
    pub version: u32,
    /// When generated (RFC 3339 UTC).
    pub generated_at: String,
    /// `generatedAt` + the interval (an estimate: the scheduler runs one job at a time).
    pub next_at: String,
    /// The job's interval in seconds.
    pub interval_secs: u64,
    /// The game codes written.
    pub games: Vec<String>,
}

/// `<game>/players.json` (§5): every listed profile.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotPlayers {
    /// By name.
    pub rows: Vec<PlayerCard>,
}

/// The length of a profile ref (§5.1): the first 22 characters of the HMAC's base64url.
pub const REF_LENGTH: usize = 22;

/// One profile of `GET /listed` (§5.1).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListedProfile {
    /// The opaque ref (server-side only).
    #[serde(rename = "ref")]
    pub ref_: String,
    /// The current lower-case plain name.
    pub name: String,
}

/// `GET /listed?game` (§5.1): every profile of the game listed on the website now.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListedProfiles {
    /// By name.
    pub profiles: Vec<ListedProfile>,
    /// The opaque ids of every shared creation shown now (§7 "As built").
    pub creations: Vec<String>,
}

/// One car of a garage (§7).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GarageCar {
    /// The car (catalog name, stock class and display PI).
    pub car: BoardCar,
    /// Races in it (`numRaces`).
    pub races: u64,
}

/// A creation's author (§7).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreationAuthor {
    /// The plain name.
    pub name: String,
    /// The opaque ref (§5.1): snapshot files only.
    #[serde(default, rename = "ref", skip_serializing_if = "Option::is_none")]
    pub ref_: Option<String>,
}

/// A creation shared to the game's storefront (§7).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Creation {
    /// Opaque: base64url(HMAC(creation_key, "fi-dashboard-creation-v2:" || storefront id)), 22
    /// characters, `creation_key` a sub-key of FI_DASHBOARD_KEY (§5.1 "As built"). Never the
    /// storefront id.
    pub id: String,
    /// `livery` | `group` | `tune`.
    pub kind: String,
    /// The title.
    pub title: String,
    /// The description, when not empty.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// The creation's car, when it has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub car: Option<BoardCar>,
    /// The author.
    pub author: CreationAuthor,
    /// Downloads.
    pub downloads: u64,
    /// Likes.
    pub likes: u64,
    /// Uses.
    pub uses: u64,
    /// Shared (RFC 3339 UTC).
    pub created_at: String,
    /// A preview image is served (`GET /media/creation/{id}?file`).
    pub preview: bool,
    /// The storefront id: **server-only**, in snapshot files for the preview lookup (sent back as
    /// `?file=`), stripped by the site like refs and never sent to a browser.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<i32>,
}

/// `fh2/profiles/<lower(name)>.garage.json` (§7).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlayerGarage {
    /// By class, then PI, then name.
    pub cars: Vec<GarageCar>,
    /// The player's own shared creations, newest first.
    pub creations: Vec<Creation>,
}

/// `fh2/creations.json` (§7): every shared creation, newest first.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotCreations {
    /// Newest first.
    pub rows: Vec<Creation>,
}

/// A catalog car's pack (§7.1): absent for a base-game car.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CarPack {
    /// The pack's `mod.json` id ("fm5-zs-retro-supercars-pack").
    pub id: String,
    /// The game the pack's cars come from ("FM5", "FM6").
    pub game: String,
}

/// One listed profile that has the car in its garage (§7.1).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CarOwner {
    /// The plain name.
    pub name: String,
    /// Races in the car (`numRaces`).
    pub races: u64,
    /// The profile's opaque ref (§5.1), snapshot files only.
    #[serde(rename = "ref", default, skip_serializing_if = "Option::is_none")]
    pub ref_: Option<String>,
}

/// One catalog car, its stock stats and its listed owners (§7.1).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogCar {
    /// The car (catalog name, stock class and display PI).
    pub car: BoardCar,
    /// The make's display name ("Aston Martin").
    pub make: String,
    /// Model year.
    pub year: i64,
    /// Stock top speed, km/h (rounded).
    pub top_speed_kph: u32,
    /// `Data_Car.BaseCost`, credits, when the catalog has it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_cost: Option<i64>,
    /// The car pack, for a pack car.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pack: Option<CarPack>,
    /// Listed owners, most races first, then name.
    pub owners: Vec<CarOwner>,
}

/// `fh2/cars.json` (§7.1): every catalog car (base game, then packs, each by class, PI,
/// name) with their listed owners.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotCars {
    /// Base-game cars first, then pack cars.
    pub cars: Vec<CatalogCar>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_wire_shapes_are_camel_case_and_skip_absent_keys() {
        let live = Live {
            at: "2026-11-01T12:00:00.000000Z".into(),
            game: "fh2".into(),
            online: 3,
            lobbies: LiveLobbies { open: 2 },
            capacity: None,
        };
        assert_eq!(
            serde_json::to_value(&live).unwrap(),
            json!({"at": "2026-11-01T12:00:00.000000Z", "game": "fh2", "online": 3,
                "lobbies": {"open": 2}, "capacity": null})
        );
        let lobby = Lobby {
            world_id: "0192f0c4-0000-7000-8000-000000000001".into(),
            name: "Cruise".into(),
            host: Some(LobbyHost {
                name: "Alex".into(),
                discord_name: None,
                avatar: false,
            }),
            players: 1,
            max_players: 8,
            full: false,
            activity: "freeroam".into(),
            region: None,
            mods: false,
            dedicated: false,
            created_at: "2026-11-01T12:00:00.000000Z".into(),
        };
        assert_eq!(
            serde_json::to_value(&lobby).unwrap(),
            json!({"worldId": "0192f0c4-0000-7000-8000-000000000001", "name": "Cruise",
                "host": {"name": "Alex", "avatar": false}, "players": 1, "maxPlayers": 8,
                "full": false, "activity": "freeroam", "mods": false, "dedicated": false,
                "createdAt": "2026-11-01T12:00:00.000000Z"})
        );
        let hidden = Lobby {
            host: None,
            ..lobby
        };
        assert!(serde_json::to_value(&hidden).unwrap().get("host").is_none());
    }
}

/// Private map catalog event; geometry and timing are versioned native asset-adapter output.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExploreEvent {
    /// Stable map event key.
    pub id: String,
    /// Localized/catalog display name.
    pub name: String,
    /// Game event family.
    pub r#type: String,
    /// Region key.
    pub region: String,
    /// The event's route (track) id.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub track_id: Option<i32>,
    /// Native asset adapter's selected-event geometry (not in the catalog index).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub geometry: Option<serde_json::Value>,
    /// Other versioned adapter metadata (anchor, disciplines, timing, grid, lengthM).
    #[serde(flatten)]
    pub metadata: std::collections::BTreeMap<String, serde_json::Value>,
}

/// Game-independent map image metadata; native projection fields belong to the asset adapter.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ExploreRegion {
    /// Region key.
    pub id: String,
    /// Local map texture asset path.
    pub image: String,
    /// Image dimensions and validated/native projection metadata.
    #[serde(flatten)]
    pub metadata: std::collections::BTreeMap<String, serde_json::Value>,
}

/// Private map index consumed by SSR; includes no unselected event geometry or replay.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExploreCatalog {
    /// Asset-adapter schema revision.
    pub schema_version: u32,
    /// Registered game code.
    pub game: String,
    /// Game title.
    pub title: String,
    /// Map image/projection metadata.
    pub regions: Vec<ExploreRegion>,
    /// Compact pin/event metadata.
    pub events: Vec<ExploreEvent>,
    /// Versioned native road-overlay asset data.
    pub roads: serde_json::Value,
    /// Car labels from the game's catalog.
    pub car_names: std::collections::BTreeMap<String, String>,
}

/// Localized names from installed game stringtables (CR-S95).
pub type AssetNames = std::collections::BTreeMap<String, String>;

/// Private offline game asset catalog shape (GameAssetCar, CR-S95).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GameAssetCar {
    /// Native asset field: id.
    pub id: i32,
    /// Native asset field: year.
    pub year: i32,
    /// Native asset field: make.
    pub make: AssetNames,
    /// Native asset field: model.
    pub model: AssetNames,
    /// Native asset field: media_name.
    pub media_name: String,
    /// Native asset field: class.
    pub r#class: String,
    /// Native asset field: thumbnail.
    pub thumbnail: bool,
    /// Native asset field: installed.
    pub installed: bool,
    /// Native asset field: drivable.
    pub drivable: bool,
}

/// Private offline game asset catalog shape (GameAssetCars, CR-S95).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GameAssetCars {
    /// Native asset field: cars.
    pub cars: Vec<GameAssetCar>,
}

/// Private offline game asset catalog shape (GameAssetRace, CR-S95).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GameAssetRace {
    /// Native asset field: id.
    pub id: i32,
    /// Native asset field: race_id.
    pub race_id: i32,
    /// Native asset field: track_id.
    pub track_id: i32,
    /// Native asset field: order.
    pub order: i32,
    /// Native asset field: series_id.
    pub series_id: i32,
    /// Native asset field: name.
    pub name: AssetNames,
    /// Native asset field: laps.
    pub laps: i32,
    /// Native asset field: drivers.
    pub drivers: i32,
    /// Native asset field: target_class.
    pub target_class: Option<String>,
    /// Uninterpreted native event class value; not the car-class table id.
    pub target_class_id: i32,
    /// Series target performance index, directly from MiniCareers.
    pub target_pi: i32,
    /// Localized native career-event type.
    pub kind: AssetNames,
    /// Original series artwork.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub poster: Option<String>,
    /// Original native event-type artwork.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub type_poster: Option<String>,
    /// Native asset field: career_type_id.
    pub career_type_id: i32,
    /// Native asset field: bonus.
    pub bonus: bool,
}

/// Private offline game asset catalog shape (GameAssetTrack, CR-S95).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GameAssetTrack {
    /// Native asset field: id.
    pub id: i32,
    /// Native asset field: venue_id.
    pub venue_id: i32,
    /// Native asset field: venue.
    pub venue: AssetNames,
    /// Native asset field: name.
    pub name: AssetNames,
    /// Native asset field: media_name.
    pub media_name: String,
    /// Native asset field: ribbon_index.
    pub ribbon_index: i32,
    /// Native asset field: reverse_index.
    pub reverse_index: i32,
    /// Native asset field: reverse.
    pub reverse: bool,
    /// Native asset field: active.
    pub active: bool,
    /// Native asset field: homespace.
    pub homespace: bool,
    /// Native asset field: length_m.
    pub length_m: f64,
    /// Native asset field: real_world.
    pub real_world: bool,
    /// Native asset field: start_line_fraction.
    pub start_line_fraction: f64,
    /// Native asset field: finish_line_fraction.
    pub finish_line_fraction: f64,
    /// Native asset field: events.
    pub events: Vec<GameAssetRace>,
    /// Native asset field: geometry_available.
    pub geometry_available: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    /// Native asset field: map.
    pub map: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    /// Native asset field: outline.
    pub outline: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    /// Native asset field: logo.
    pub logo: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    /// Native asset field: photo.
    pub photo: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    /// Native asset field: geometry.
    pub geometry: Option<serde_json::Value>,
}

/// Private offline game asset catalog shape (GameAssetCatalog, CR-S95).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GameAssetCatalog {
    /// Native asset field: schema_version.
    pub schema_version: u32,
    /// Native asset field: game.
    pub game: String,
    /// Native asset field: title.
    pub title: String,
    /// Native asset field: tracks.
    pub tracks: Vec<GameAssetTrack>,
    /// Native asset field: coverage.
    pub coverage: std::collections::BTreeMap<String, serde_json::Value>,
    /// Native asset field: source.
    pub source: std::collections::BTreeMap<String, serde_json::Value>,
}

/// FH3 Explore asset: an axis-aligned native map frame (CR-S107, FH3_EXPLORE.md).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Fh3AssetBounds {
    /// Native world X at the map's left edge.
    pub min_x: f64,
    /// Native world X at the map's right edge.
    pub max_x: f64,
    /// Native world Z at the map's top edge.
    pub min_z: f64,
    /// Native world Z at the map's bottom edge.
    pub max_z: f64,
}

/// FH3 Explore asset: one world map (CR-S107).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Fh3AssetRegion {
    /// Region id (`australia`, `mountain`, `island`).
    pub id: String,
    /// Localized region name.
    pub name: AssetNames,
    /// Map image path under the asset base.
    pub image: String,
    /// Logical map width in projection pixels (the file may be smaller).
    pub image_width: u32,
    /// Logical map height in projection pixels.
    pub image_height: u32,
    /// Native world bounds of the map image.
    pub bounds: Fh3AssetBounds,
}

/// FH3 Explore asset: one career race definition of a route (CR-S107).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Fh3AssetRace {
    /// Native race id.
    pub id: i32,
    /// Localized race name.
    pub name: AssetNames,
    /// Localized native race kind.
    pub kind: AssetNames,
    /// Native lap count.
    pub laps: i32,
    /// Native AI driver count.
    pub ai_drivers: i32,
}

/// FH3 Explore asset: one map event or place (CR-S107).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Fh3AssetEvent {
    /// `races:<trackId>` or `<type>:<region>:<entity>`.
    pub id: String,
    /// Event family (`races`, `speed-traps`, `bonus-boards`, ...).
    pub r#type: String,
    /// Region id.
    pub region: String,
    /// Localized name.
    pub name: AssetNames,
    /// Whether `events/<id>.json` holds native geometry.
    pub geometry_available: bool,
    /// Localized description.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<AssetNames>,
    /// Native map position `[x, z]`; absent when unresolved.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub anchor: Option<[f64; 2]>,
    /// Course length in metres.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub length_m: Option<f64>,
    /// Native medal thresholds (`BronzeScore`, ...).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub medals: Option<std::collections::BTreeMap<String, f64>>,
    /// Career race definitions on this route.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub races: Option<Vec<Fh3AssetRace>>,
    /// Native race disciplines of a route (`Scramble`, `CrossCountry`, ...); picks the map icon.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub disciplines: Option<Vec<String>>,
}

/// FH3 Explore asset: an event without a validated native position or geometry (CR-S107).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Fh3AssetUnavailable {
    /// Event id.
    pub id: String,
    /// Why it is not placed.
    pub reason: String,
}

/// FH3 Explore asset: `catalog.json` (CR-S107).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Fh3AssetCatalog {
    /// Catalog schema version (1).
    pub schema_version: u32,
    /// Always `fh3`.
    pub game: String,
    /// Display title.
    pub title: String,
    /// World maps.
    pub regions: Vec<Fh3AssetRegion>,
    /// Map events and places.
    pub events: Vec<Fh3AssetEvent>,
    /// Recovery counts.
    pub coverage: std::collections::BTreeMap<String, serde_json::Value>,
    /// Capability flags; `records` and `ghosts` are false.
    pub capabilities: std::collections::BTreeMap<String, bool>,
    /// Events not placed.
    pub unavailable: Vec<Fh3AssetUnavailable>,
}

/// FH3 Explore asset: one car (CR-S107).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Fh3AssetCar {
    /// Native car id.
    pub id: i32,
    /// Model year.
    pub year: i32,
    /// Localized full name.
    pub name: AssetNames,
    /// Localized make.
    pub make: AssetNames,
    /// Localized model.
    pub model: AssetNames,
    /// Localized class letter.
    pub r#class: AssetNames,
    /// Thumbnail path under the car image store.
    pub thumbnail: String,
    /// Native drivable flag.
    pub drivable: bool,
    /// Native installed flag.
    pub installed: bool,
}

/// FH3 Explore asset: `cars.json` (CR-S107).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Fh3AssetCars {
    /// Always `fh3`.
    pub game: String,
    /// Cars.
    pub cars: Vec<Fh3AssetCar>,
}

/// FH3 Explore asset: `events/<id>.json`, one event and its native geometry (CR-S107).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Fh3AssetEventDetail {
    /// The event.
    pub event: Fh3AssetEvent,
    /// Native geometry, passed to the viewer unchanged.
    pub geometry: serde_json::Value,
}
