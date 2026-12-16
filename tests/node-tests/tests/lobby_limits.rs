//! OD-254 M2 lobby limits (CR-S175, SERVER.md §5): `max_lobbies` defaults to `-1`, no lobby count
//! limit; then the engine's `--max-worlds` comes from the player capacity (one lobby per player plus
//! one spare per activity), never the old fixed 4.

use fi_node::engine::{EngineArgs, max_worlds};
use fi_node::settings::{KEYS, max_lobbies};

#[test]
fn max_lobbies_is_minus_one_by_default_and_accepts_a_ceiling() {
    let default = KEYS.iter().find(|(k, _)| *k == "max_lobbies").unwrap().1;
    assert_eq!(default, "-1");
    assert_eq!(max_lobbies(None), Ok(None));
    assert_eq!(max_lobbies(Some(-1)), Ok(None));
    assert_eq!(max_lobbies(Some(1)), Ok(Some(1)));
    assert_eq!(max_lobbies(Some(4)), Ok(Some(4)));
    assert_eq!(max_lobbies(Some(1024)), Ok(Some(1024)));
    for bad in [0, -2, 1025, i64::MAX, i64::MIN] {
        let e = max_lobbies(Some(bad)).unwrap_err();
        assert_eq!(
            e, "server.toml max_lobbies: -1 (no limit) or 1-1024",
            "{bad}"
        );
    }
}

#[test]
fn with_no_limit_the_engine_gets_a_world_per_player_plus_the_spares() {
    // capacity 16 (the default), freeroam, carmeet, roadtrip, race: 16 + 4 = 20, so a 5th lobby
    // and every one after it opens while players are under the capacity.
    assert_eq!(max_worlds(None, 16, 4), 20);
    assert!(max_worlds(None, 16, 4) > 4);
    assert_eq!(max_worlds(None, 1, 2), 3);
    // CAPACITY_MAX 1000 fits under the engine's own maximum
    assert_eq!(
        max_worlds(None, fi_protocol::seat::CAPACITY_MAX, 4),
        fi_protocol::seat::CAPACITY_MAX + 4
    );
    assert_eq!(max_worlds(None, u32::MAX, 4), 1024);
    // a set ceiling is the engine's --max-worlds as it is
    assert_eq!(max_worlds(Some(4), 1000, 4), 4);
    assert_eq!(max_worlds(Some(1), 16, 4), 1);
}

#[test]
fn the_agent_child_is_started_with_that_max_worlds() {
    let args = EngineArgs {
        exe: "forzamp-server".into(),
        server_url: "http://127.0.0.1:8140".into(),
        vm_id: "local".into(),
        any_http: false,
        announce_seconds: None,
        key_file: "/srv/forzamp/keys/agent.key".into(),
        bind: "0.0.0.0:8140".into(),
        control: "/srv/forzamp/engine.sock".into(),
        activities: vec!["freeroam", "carmeet", "roadtrip", "race"],
        max_worlds: max_worlds(None, 16, 4),
        catalog: None,
    };
    let argv = args.argv();
    assert!(argv.contains(&"--max-worlds=20".to_owned()), "{argv:?}");
    // The agent's parse, its 20 × 52 + 20 MB default budget and the engine's own parser at the
    // largest value (1024) are lobby-engine's unit tests (agent::config).
    let big = EngineArgs {
        max_worlds: max_worlds(None, fi_protocol::seat::CAPACITY_MAX, 4),
        ..args
    };
    assert!(big.argv().contains(&"--max-worlds=1004".to_owned()));
}

fn games(l: &[&str]) -> Vec<String> {
    l.iter().map(|g| (*g).to_owned()).collect()
}

/// CR-S185: the engine's activities are the served games' own `GameRules`; an FH3-only server has
/// an engine (its free roam spare), a server with no game with official activities has none.
#[test]
fn the_engine_runs_the_activities_of_the_served_games() {
    use fi_node::engine::activities_of;
    let (names, spares) = activities_of(&games(&["fh2", "fm5", "fh3"]), true);
    assert_eq!(names, ["freeroam", "carmeet", "roadtrip", "race"]);
    assert_eq!(spares, 5, "FH2's three, FM5's race, FH3's free roam");
    // no catalog: no Road Trip
    let (names, spares) = activities_of(&games(&["fh2"]), false);
    assert_eq!((names, spares), (vec!["freeroam", "carmeet"], 2));
    // FH3 alone: an engine with one spare (host.rs spawns it when the list is not empty)
    let (names, spares) = activities_of(&games(&["fh3"]), false);
    assert_eq!((names, spares), (vec!["freeroam"], 1));
    // FM5 alone, as before
    assert_eq!(activities_of(&games(&["fm5"]), false).0, ["race"]);
    // nothing served, or a game nobody knows: no engine
    assert!(activities_of(&[], true).0.is_empty());
    assert!(activities_of(&games(&["zz"]), true).0.is_empty());
}
