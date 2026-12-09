//! `gamedata build --game fm5` (OD-253 B3d, B4g open question 1) writes an FM5-only directory with
//! no FH2 install-derived file, and the FH2 game data check of forzamp-server's game plane refuses
//! it (FM5 is not served in OD-254 M1; its check returns with M2). One test: the check sets the
//! process's game data directory once.

use fi_gamedata_build_tests as fx;
use std::ffi::OsString;

#[test]
fn an_fm5_only_directory_is_built_and_the_fh2_check_refuses_it() {
    let tmp = tempfile::tempdir().unwrap();
    let game = tmp.path().join("game");
    let mount = fx::install(&game, 10, false);
    std::fs::write(mount.join("AppxManifest.xml"), r#"<x TitleId="7B35D917"/>"#).unwrap();
    let out = tmp.path().join("out");
    let args: Vec<OsString> = [
        "build",
        "--game",
        "fm5",
        "--game-dir",
        game.to_str().unwrap(),
        "--out",
        out.to_str().unwrap(),
    ]
    .iter()
    .map(Into::into)
    .collect();
    let opts = fi_gamedata_build::parse_args(&args).unwrap();
    fi_gamedata_build::build(&opts).expect("the FM5 build succeeds");
    assert!(out.join("fm5/xtsw-schema.json").is_file());
    for fh2_only in [
        "fh2/xtsw-schema.json",
        "fh2/catalog.json",
        "fh2/livery-shapes.json",
    ] {
        assert!(!out.join(fh2_only).exists(), "{fh2_only}");
    }
    let fh2 = fi_node::game::check_game_data(&out).unwrap_err();
    assert!(fh2.contains("fh2/"), "{fh2}");
}
