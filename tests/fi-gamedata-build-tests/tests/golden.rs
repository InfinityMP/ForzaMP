//! Opt-in golden run over a real install (`FI_REAL_GAME_DIR`: the install's `Mount` folder, the
//! one holding forza_durango_release_final.exe; skipped when unset). `FI_REAL_PT_BR`: `install`
//! (bare `--pt-br`, the install's br.zip) or a pt-BR stringtable zip, given to both sides. With `FI_GAMEDATA_PYTHON` (a Python with pefile) the whole
//! directory is compared with build.py's; with `FI_GAMEDATA_GOLDEN_DIR` (a directory build.py
//! wrote from the same install) every file both hold is compared. Game files never enter Git.

use fi_gamedata_build::{Game, Options, PtBr, build};
use fi_gamedata_build_tests as fx;

fn var(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.is_empty())
}

#[test]
fn a_real_install_builds_what_python_builds() {
    let Some(game) = var("FI_REAL_GAME_DIR") else {
        eprintln!("FI_REAL_GAME_DIR unset: skipped");
        return;
    };
    let game = std::path::PathBuf::from(game);
    let tmp = tempfile::tempdir().unwrap();
    let rs = tmp.path().join("rs");
    let pt_br = var("FI_REAL_PT_BR").map(|v| match v.as_str() {
        "install" => PtBr::Install,
        zip => PtBr::Zip(zip.into()),
    });
    let pt_br_zip = match &pt_br {
        Some(PtBr::Install) => Some(fx::br_zip(&game)),
        Some(PtBr::Zip(z)) => Some(z.clone()),
        None => None,
    };
    build(&Options {
        game: Game::Fh2,
        game_dir: game.clone(),
        out: rs.clone(),
        packs: var("FI_REAL_PACKS_DIR").map(Into::into),
        pt_br,
    })
    .unwrap();
    if let Some(py) = var("FI_GAMEDATA_PYTHON") {
        let out = tmp.path().join("py");
        let packs = var("FI_REAL_PACKS_DIR").map(std::path::PathBuf::from);
        fx::run_python(&py, &game, &out, pt_br_zip.as_deref(), packs.as_deref());
        let n = fx::assert_same_tree(&out, &rs);
        eprintln!("{n} files byte-equal to build.py");
    }
    if let Some(golden) = var("FI_GAMEDATA_GOLDEN_DIR") {
        let golden = std::path::PathBuf::from(golden);
        let mut same = 0;
        for (name, bytes) in fx::tree(&rs) {
            if name == "manifest.json" {
                continue;
            }
            if let Ok(want) = std::fs::read(golden.join(&name)) {
                assert!(want == bytes, "{name} differs from {}", golden.display());
                same += 1;
            }
        }
        eprintln!("{same} files byte-equal to {}", golden.display());
    }
}

/// Opt-in: `FI_REAL_FM5_DIR` (a real FM5 `Mount` folder) builds `fm5/xtsw-schema.json`; with
/// `FI_GAMEDATA_GOLDEN_DIR` (a directory holding the official `fm5/xtsw-schema.json`) the two are
/// byte-equal (the extractor's shape table keeps FM5's output). Nothing of the install is kept.
#[test]
fn a_real_fm5_install_builds_its_known_schema() {
    let Some(game) = var("FI_REAL_FM5_DIR") else {
        eprintln!("FI_REAL_FM5_DIR unset: skipped");
        return;
    };
    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path().join("fm5");
    build(&Options {
        game: Game::Fm5,
        game_dir: game.into(),
        out: out.clone(),
        packs: None,
        pt_br: None,
    })
    .unwrap();
    let name = "fm5/xtsw-schema.json";
    let ours = std::fs::read(out.join(name)).unwrap();
    if let Some(golden) = var("FI_GAMEDATA_GOLDEN_DIR") {
        let want = std::fs::read(std::path::Path::new(&golden).join(name)).unwrap();
        assert!(want == ours, "{name} differs from {golden}");
        eprintln!("{name} byte-equal to {golden} ({} bytes)", ours.len());
    }
}
