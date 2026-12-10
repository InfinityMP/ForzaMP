//! Forza Horizon 2's level curve, the one of its economy numbers the server still reads (the driver
//! level of an XP total). Game-derived values (OD-32: this private repository may hold them, they
//! never ship), read by the RE machine from the game's files and code (register CR-S24):
//!
//! - the level curve, `PlayerXPLevels.xml` in `media/GameTunableSettings.zip`, as the game's parser
//!   builds its table (`0x14032b900`): within a band, step `k` (from 0, restarting in each band)
//!   costs `XPPerLevel + (k + 1) x XPIncreasePerLevel`. Yellow, 14 levels of 15,000 XP; Green, Blue,
//!   Pink, Orange, Purple, Red, Turquoise, Bronze and Silver, 15 levels of 20,000 XP each; Gold, 850
//!   levels from 20,000 XP with an increase of 300 (its first step 20,300). The driver level, from
//!   0, is the number of steps whose cumulative XP is at most `Main/XP` (the game shows it plus
//!   one): level 1 at 15,000, 14 at 210,000, 149 at 2,910,000, 150 at 2,930,300, 151 at
//!   2,950,900, and the table's last, 999, at 128,412,500 ([`struct@LEVEL_CURVE`]). ProfileData
//!   `Main/Level` is **not** that level (2026-10-31, a genuine career: `Main/Level` 0 at
//!   223,773 XP, shown in game as driver level 15, and 1 at 232,284): it reads as the steps done
//!   inside the current band, equal to the driver level only in Yellow (where the RE's earlier
//!   saves all were). So the server derives a save's level from its XP
//!   (`fi_saves::gates::with_driver_level`). A profile sync's `playerRaceHistory[0].level` is the
//!   same in-band step (0 at 228,874 XP, 1 at 230,494 and 232,194), so its level is derived from
//!   the XP too (`crate::gates::driver_level`) and no reported level is checked against the XP.
//!
//! The numbers are the game data's [`ECONOMY_FILE`] (`FI_GAME_DATA_DIR`), never compiled in.

use fi_gamedata::Lazy;
use serde::Deserialize;

/// The game data file of the economy numbers.
pub const ECONOMY_FILE: &str = "fh2/economy.json";

/// A run of level-ups on the XP curve: `steps` level-ups, the `k`-th of them (from 0, restarting
/// in each band) costing `xp_per_level + (k + 1) · increase_per_level` XP, as FH2's
/// `PlayerXPLevels.xml` parser builds its table.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LevelBand {
    /// Level-ups in the band.
    pub steps: i64,
    /// The band's `XPPerLevel`.
    pub xp_per_level: i64,
    /// The band's `XPIncreasePerLevel` (0 for a flat band).
    pub increase_per_level: i64,
}

/// The game's level curve: the level a total XP reaches, as the game stores it (the level-ups
/// whose cumulative XP is at most the XP). After the last band the level stops.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LevelCurve {
    /// The bands, in order from level 0.
    pub bands: Vec<LevelBand>,
}

impl LevelCurve {
    fn costs(&self) -> impl Iterator<Item = i64> + '_ {
        self.bands.iter().flat_map(|b| {
            (0..b.steps.max(0)).map(move |k| {
                b.xp_per_level
                    .saturating_add(b.increase_per_level.saturating_mul(k + 1))
                    .max(1)
            })
        })
    }

    /// The level `xp` reaches: how many level-ups, band after band, its total covers.
    pub fn level_of(&self, xp: i64) -> i64 {
        let mut level = 0;
        let mut needed: i64 = 0;
        for cost in self.costs() {
            needed = needed.saturating_add(cost);
            if needed > xp {
                return level;
            }
            level += 1;
        }
        level
    }

    /// The total XP the last level-up needs (where the curve ends).
    pub fn top_xp(&self) -> i64 {
        self.costs().fold(0i64, i64::saturating_add)
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawEconomy {
    level_curve: Vec<LevelBand>,
}

/// The level curve of an economy JSON (`levelCurve` bands in order; its other numbers are not
/// read).
pub fn from_json(text: &str) -> Result<LevelCurve, String> {
    let raw: RawEconomy = serde_json::from_str(text).map_err(|e| e.to_string())?;
    if raw.level_curve.is_empty() || raw.level_curve.iter().any(|b| b.steps <= 0) {
        return Err("levelCurve needs bands of at least one step".to_owned());
    }
    Ok(LevelCurve {
        bands: raw.level_curve,
    })
}

/// FH2's level curve: the game data's [`ECONOMY_FILE`], read once; dereferencing panics with the
/// game data's error, which a process that checked it at start never sees.
pub static LEVEL_CURVE: Lazy<LevelCurve> =
    Lazy::new(|| fi_gamedata::parse(ECONOMY_FILE, from_json));

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_curve_matches_what_the_game_stores() {
        // The RE's checkpoints and its checks over real saves (numbers only): 19,706 -> 1,
        // 100,717 -> 6, 101,927 -> 6, 110,484 -> 7 (all in Yellow, where `Main/Level` happens to be
        // the driver level).
        for (xp, level) in [
            (0, 0),
            (14_999, 0),
            (15_000, 1),
            (19_706, 1),
            (100_717, 6),
            (101_927, 6),
            (110_484, 7),
            (209_999, 13),
            (210_000, 14),
            (223_773, 14),
            (229_999, 14),
            (230_000, 15),
            (232_284, 15),
            (2_909_999, 148),
            (2_910_000, 149),
            (2_930_299, 149),
            (2_930_300, 150),
            (2_950_899, 150),
            (2_950_900, 151),
            (128_412_499, 998),
            (128_412_500, 999),
        ] {
            assert_eq!(LEVEL_CURVE.level_of(xp), level, "{xp}");
        }
        // The owner's career (2026-10-31, numbers only): 223,773 XP is shown in game as
        // driver level 15, i.e. stored level 14 plus one; 232,284 XP is stored level 15 (16 in
        // game). Its `Main/Level` read 0 and 1 there: the steps done inside Green (from 210,000),
        // not the driver level.
        assert_eq!(LEVEL_CURVE.level_of(223_773) + 1, 15);
        assert_eq!(
            LEVEL_CURVE.level_of(223_773) - LEVEL_CURVE.level_of(210_000),
            0
        );
        assert_eq!(
            LEVEL_CURVE.level_of(232_284) - LEVEL_CURVE.level_of(210_000),
            1
        );
        assert_eq!(LEVEL_CURVE.top_xp(), 128_412_500);
        // The table ends at 999, the game's level limit (the gates' MAX_LEVEL).
        assert_eq!(LEVEL_CURVE.level_of(crate::gates::MAX_XP), 999);
        assert_eq!(crate::gates::MAX_LEVEL, 999);
    }
}
