//! What the server does differently per game (CR-S97; owner, 2026-11-07: "drawn well-defined lines
//! between behaviors on how to server should act depending on the ticket being used"). Every
//! per-game decision reads [`GameRules`] for the ticket's or the profile's game; no code compares a
//! game code anywhere else. The table is GAME_PLATFORM.md "Per-game behaviour".

use crate::{PoolName, PoolRouting};

/// Forza Horizon 2's game code.
pub const FH2: &str = "fh2";

/// Forza Motorsport 5's game code (OD-206).
pub const FM5: &str = "fm5";

/// Forza Horizon 3's game code (OD-254 FH3).
pub const FH3: &str = "fh3";

/// Which pool a session of the game is admitted to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pools {
    /// By the account's tier ([`PoolRouting`], `FI_POOL_ROUTING`).
    ByTier,
    /// One pool named after the game, for every tier.
    Own,
}

/// Which allowlist and schema answer the game's proxied requests.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Proxy {
    /// The Horizon dispatch: free roam, the Forza RPC over the game's own schema, tables and
    /// allowlist (FH2's, FH3's), the Xbox Live hosts and the stubs.
    Horizon,
    /// FM5's own allowlist over FM5's schema (`fi_surfaces::game::proxy::fm5`).
    Fm5,
}

/// Which free-roam session profile answers the game's `sessiondirectory`, `gameserverds` and
/// `gameserverms` requests (`fi_surfaces::game::freeroam`, FM5_LOBBIES.md §3).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Session {
    /// FH2's: contract 105, its GSI set, 12 members, SmartMatch, car meets and Road Trip.
    Fh2,
    /// FM5's: contract 104, its GSI set, 16 members, private races only (CR-S99).
    Fm5,
    /// FH3's (OD-254 FH3, S-FH3-2): contract 105, its own service config, GSI set and session
    /// templates, FH2's Active block.
    Fh3,
}

/// The most seats any game's world has (the largest [`GameRules::max_players`]).
pub const MAX_SEATS: u32 = 16;

/// One game's server behaviour.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GameRules {
    /// The game code.
    pub code: &'static str,
    /// Where its sessions are admitted.
    pub pools: Pools,
    /// Whether its sessions take the content scan (CONTENT_API.md).
    pub content_scan: bool,
    /// Whether it is closed unless a pool of it accepts sessions: no profile is created and players
    /// are not shown it (`/launcher/v1/info`, `/core/v1/status`).
    pub open_with_pool: bool,
    /// The proxied requests' table.
    pub proxy: Proxy,
    /// An official world's `activity` (CR-S99, FM5_LOBBIES.md §1); a subset of
    /// `fi_protocol::matchmaking::OFFICIAL_ACTIVITY_KINDS`.
    pub official_activities: &'static [&'static str],
    /// The activities a private create (`POST /mm/v1/join {private: true}`) may name.
    pub private_activities: &'static [&'static str],
    /// The seats of one world (`maxPlayers` ceiling, the `world` checks).
    pub max_players: u32,
    /// Whether its official Worlds keep pool worlds for cheat-flagged sessions (CR-S103,
    /// WORLDS_OFFICIAL.md §14): FH2 only; a flagged session of another game has no lobby while
    /// its flag lasts.
    pub pool_worlds: bool,
    /// The free-roam session profile.
    pub session: Session,
    /// The game store file of the server's data folder its game rows live in (OD-254 FH3: FH2's
    /// and FM5's share `game.sqlite`, FH3 has its own, so no cross-player list mixes two Horizon
    /// games; one schema in every file).
    pub store: &'static str,
}

/// The game store file of FH2 and FM5 (and of any game without its own).
pub const GAME_STORE: &str = "game.sqlite";

/// FH3's own game store file.
pub const FH3_STORE: &str = "game-fh3.sqlite";

/// FH2: everything the platform was built for.
pub const FH2_RULES: GameRules = GameRules {
    code: FH2,
    pools: Pools::ByTier,
    content_scan: true,
    open_with_pool: false,
    proxy: Proxy::Horizon,
    official_activities: &["freeroam", "carmeet", "roadtrip"],
    private_activities: &["freeroam", "roadtrip"],
    max_players: 12,
    pool_worlds: true,
    session: Session::Fh2,
    store: GAME_STORE,
};

/// FM5 for now (OD-206 working shape for T1 and T2): no content scan, one pool, its own proxy
/// table.
pub const FM5_RULES: GameRules = GameRules {
    code: FM5,
    pools: Pools::Own,
    content_scan: false,
    open_with_pool: true,
    proxy: Proxy::Fm5,
    official_activities: &["race"],
    private_activities: &["race"],
    max_players: 16,
    pool_worlds: false,
    session: Session::Fm5,
    store: GAME_STORE,
};

/// FH3 (OD-254 FH3, S-FH3-1): FH2's Horizon dispatch over FH3's own game data, by tier as FH2.
/// No content scan (none exists for FH3); its own free-roam session
/// profile (S-FH3-2: its Active block is FH2's, SmartMatch on with any hopper, CR-S185); official
/// and private free roam, the only activity FH3 has (no car meet, Road Trip or race).
pub const FH3_RULES: GameRules = GameRules {
    code: FH3,
    pools: Pools::ByTier,
    content_scan: false,
    open_with_pool: false,
    proxy: Proxy::Horizon,
    official_activities: &["freeroam"],
    private_activities: &["freeroam"],
    max_players: 12,
    pool_worlds: false,
    session: Session::Fh3,
    store: FH3_STORE,
};

/// The games a player can create a profile of.
pub const GAMES: [GameRules; 3] = [FH2_RULES, FM5_RULES, FH3_RULES];

impl GameRules {
    /// The rules of a game a player may name, `None` for any other code.
    pub fn known(code: &str) -> Option<&'static GameRules> {
        GAMES.iter().find(|g| g.code == code)
    }

    /// The rules of a stored game: a known game's, FH2's for any other (the test titles of the
    /// suites behave as FH2 did before this table).
    pub fn of(code: &str) -> &'static GameRules {
        Self::known(code).unwrap_or(&FH2_RULES)
    }

    /// Every game store file, each once, the shared [`GAME_STORE`] first (the data folder holds
    /// them all; a backup carries them all).
    pub fn store_files() -> Vec<&'static str> {
        let mut out: Vec<&'static str> = vec![GAME_STORE];
        for g in &GAMES {
            if !out.contains(&g.store) {
                out.push(g.store);
            }
        }
        out
    }

    /// The codes of the games that are closed without an accepting pool.
    pub fn open_with_pool_codes() -> Vec<&'static str> {
        GAMES
            .iter()
            .filter(|g| g.open_with_pool)
            .map(|g| g.code)
            .collect()
    }

    /// The pool a session of this game is admitted to, for an account of `vip` tier.
    pub fn pool(&self, routing: &PoolRouting, vip: bool) -> PoolName {
        match self.pools {
            Pools::Own => PoolName::new(self.code).expect("a game code is a pool name"),
            Pools::ByTier => if vip { &routing.vip } else { &routing.free }.clone(),
        }
    }

    /// Whether an official world of this game may run `activity`.
    pub fn official_activity(&self, activity: &str) -> bool {
        self.official_activities.contains(&activity)
    }

    /// Whether a private create of this game may name `activity`.
    pub fn private_activity(&self, activity: &str) -> bool {
        self.private_activities.contains(&activity)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fh2_keeps_every_behaviour_and_unknown_codes_follow_it() {
        let r = PoolRouting::mvp();
        let fh2 = GameRules::of(FH2);
        assert_eq!(fh2.pool(&r, true), r.vip);
        assert_eq!(fh2.pool(&r, false), r.free);
        assert!(fh2.content_scan && !fh2.open_with_pool);
        assert_eq!(fh2.proxy, Proxy::Horizon);
        assert_eq!(GameRules::of("t0123456789"), &FH2_RULES);
        assert!(fh2.official_activity("carmeet") && !fh2.official_activity("race"));
        assert!(fh2.private_activity("roadtrip") && !fh2.private_activity("carmeet"));
        assert_eq!((fh2.max_players, fh2.session), (12, Session::Fh2));
        assert!(GameRules::known("t0123456789").is_none());
    }

    #[test]
    fn fm5_has_its_own_pool() {
        let r = PoolRouting::mvp();
        let fm5 = GameRules::of(FM5);
        for vip in [true, false] {
            assert_eq!(fm5.pool(&r, vip).as_str(), FM5);
        }
        assert!(!fm5.content_scan && fm5.open_with_pool);
        assert_eq!(fm5.proxy, Proxy::Fm5);
        assert_eq!(GameRules::open_with_pool_codes(), [FM5]);
        assert!(fm5.official_activity("race") && !fm5.official_activity("freeroam"));
        assert!(fm5.private_activity("race") && !fm5.private_activity("roadtrip"));
        assert_eq!((fm5.max_players, fm5.session), (16, Session::Fm5));
        assert_eq!(GAMES.iter().map(|g| g.max_players).max(), Some(MAX_SEATS));
    }

    #[test]
    fn fh3_takes_the_horizon_dispatch_without_a_content_scan_or_activities() {
        let fh3 = GameRules::known(FH3).expect("fh3 is a known game");
        assert_eq!(GameRules::of(FH3), &FH3_RULES);
        assert_eq!(fh3.proxy, Proxy::Horizon);
        assert_eq!(fh3.pools, Pools::ByTier);
        assert!(!fh3.content_scan && !fh3.open_with_pool);
        // CR-S185: FH3 runs official free roam worlds and the private one, nothing else
        assert!(fh3.official_activity("freeroam") && fh3.private_activity("freeroam"));
        for a in ["carmeet", "roadtrip", "race"] {
            assert!(!fh3.official_activity(a) && !fh3.private_activity(a), "{a}");
        }
        assert_eq!((fh3.max_players, fh3.session), (12, Session::Fh3));
        assert_eq!(GameRules::open_with_pool_codes(), [FM5]);
        assert_eq!(fh3.store, FH3_STORE);
    }

    #[test]
    fn fh3_keeps_its_own_store_file_and_the_others_share_one() {
        assert_eq!(GameRules::of(FH2).store, GAME_STORE);
        assert_eq!(GameRules::of(FM5).store, GAME_STORE);
        assert_eq!(GameRules::of("t0123456789").store, GAME_STORE);
        assert_eq!(GameRules::store_files(), [GAME_STORE, FH3_STORE]);
    }
}
