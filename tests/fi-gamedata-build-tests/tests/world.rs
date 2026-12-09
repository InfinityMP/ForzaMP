//! `gamedata build` (fi-gamedata-build): argument and install errors, and a directory it builds
//! passes the game data check forzamp-server's game plane runs at start
//! (`fi_node::game::check_game_data`; one test: the check sets the process's game data directory
//! once).

use fi_gamedata_build_tests as fx;
use std::ffi::OsString;

fn args(v: &[&str]) -> Vec<OsString> {
    v.iter().map(Into::into).collect()
}

#[test]
fn the_build_makes_what_the_game_plane_accepts() {
    assert!(fi_gamedata_build::parse_args(&args(&["build", "--game", "fh3"])).is_err());
    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path().join("out");
    let none = tmp.path().join("none");
    let missing = fi_gamedata_build::parse_args(&args(&[
        "build",
        "--game",
        "fh2",
        "--game-dir",
        none.to_str().unwrap(),
        "--out",
        out.to_str().unwrap(),
    ]))
    .unwrap();
    assert!(fi_gamedata_build::build(&missing).is_err());
    let game = tmp.path().join("game");
    fx::install(&game, 200, true);
    let ok = fi_gamedata_build::parse_args(&args(&[
        "build",
        "--game",
        "fh2",
        "--game-dir",
        game.to_str().unwrap(),
        "--out",
        out.to_str().unwrap(),
    ]))
    .unwrap();
    fi_gamedata_build::build(&ok).expect("the build succeeds");
    fi_node::game::check_game_data(&out).expect("the game plane accepts the built directory");
}
