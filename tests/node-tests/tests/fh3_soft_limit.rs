//! The soft limit covers each game store file on its own (S-FH3-1b): a full `game-fh3.sqlite`
//! refuses FH3's uploads and leaves FH2's (`game.sqlite`) alone, and the other way round. Its own
//! test binary: the limit is the process's (`fi_node::game::storefront::set_game_soft_limit`).

mod common;

use common::data_dir;
use fi_node::game::GamePlane;
use fi_node::game::storefront as sf;
use std::collections::BTreeMap;
use std::path::PathBuf;

/// The file's size in bytes, as the limit measures it (its pages).
async fn bytes(plane: &GamePlane, game: &str) -> i64 {
    plane
        .read(game, |db| {
            Ok(fi_store::area::storefront::game_bytes(db.conn())?)
        })
        .await
        .unwrap()
}

#[tokio::test]
async fn each_game_file_is_measured_against_the_soft_limit_on_its_own() {
    let tmp = tempfile::tempdir().unwrap();
    let mount = fi_gamedata_build_tests::fh3_install(&tmp.path().join("mount"));
    let fh3 = tmp.path().join("fh3-gamedata");
    fi_gamedata_build::build(&fi_gamedata_build::Options {
        game: fi_gamedata_build::Game::Fh3,
        game_dir: mount,
        out: fh3.clone(),
        packs: None,
        pt_br: None,
    })
    .unwrap();
    let gamedata: BTreeMap<String, PathBuf> =
        [("fh2".to_owned(), data_dir()), ("fh3".to_owned(), fh3)].into();
    let plane = GamePlane::open(&tmp.path().join("game.sqlite"), &gamedata).unwrap();
    // FH3's file grows well past FH2's.
    plane
        .write("fh3", |db| {
            for k in 0..20_000u32 {
                let mut id = [7u8; 16];
                id[..4].copy_from_slice(&k.to_be_bytes());
                db.record_fact(&id, 1)?;
            }
            Ok(())
        })
        .await
        .unwrap();
    let (fh2, fh3) = (bytes(&plane, "fh2").await, bytes(&plane, "fh3").await);
    assert!(fh3 > fh2, "{fh3} > {fh2}");
    let full = |game: &'static str| {
        let plane = &plane;
        async move { plane.write(game, |db| sf::full(db)).await.unwrap() }
    };
    // Between the two: FH3's file is past it, FH2's is not.
    sf::set_game_soft_limit((fh2 + fh3) / 2);
    assert!(full("fh3").await);
    assert!(!full("fh2").await);
    // FM5 shares FH2's file.
    assert!(!full("fm5").await);
    // Under both: neither.
    sf::set_game_soft_limit(fh3 * 2);
    assert!(!full("fh3").await && !full("fh2").await);
    sf::set_game_soft_limit(sf::GAME_SOFT_LIMIT_BYTES);
}
