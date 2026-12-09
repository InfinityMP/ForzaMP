//! The stringtable readers are bounded (S-FH3-4 review; FH2's LSB2 reader had the same flaw
//! before): hostile `Tracks.str` tables (a million keys on one offset, a text without its NUL,
//! offsets past the end, a text past the length cap) are refused in bounded time and memory, and
//! a bad table makes the build fail naming the file, so `forzamp-server` refuses the game
//! (`gamesRefused`: `build_failed`) instead of aborting. Synthetic tables only.

use fi_gamedata_build::fh2::{self, KEYED_VERSION, MAX_TEXT_UNITS, Strings};
use fi_gamedata_build_tests as fx;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// A keyed table of raw `(key, byte offset)` entries over `texts`.
fn keyed_raw(entries: &[(u32, u32)], texts: &[u8]) -> Vec<u8> {
    let mut out = KEYED_VERSION.to_le_bytes().to_vec();
    out.resize(0x14, 0);
    out.extend((entries.len() as u32).to_le_bytes());
    for (k, o) in entries {
        out.extend(k.to_le_bytes());
        out.extend(o.to_le_bytes());
    }
    out.extend(texts);
    out
}

/// An LSB2 table of raw `(key, unit offset)` entries over `texts`.
fn lsb2_raw(entries: &[(u16, u32)], texts: &[u8]) -> Vec<u8> {
    let mut out = b"LSB2".to_vec();
    out.resize(0x28, 0);
    out.extend((entries.len() as u32).to_le_bytes());
    for (k, o) in entries {
        out.extend(k.to_le_bytes());
        out.extend(o.to_le_bytes());
    }
    out.extend([0u8; 6]);
    out.extend(texts);
    out
}

fn utf16(text: &str, nul: bool) -> Vec<u8> {
    let mut units: Vec<u16> = text.encode_utf16().collect();
    if nul {
        units.push(0);
    }
    units.iter().flat_map(|u| u.to_le_bytes()).collect()
}

/// `f` refuses its table within a second.
fn refused_quickly<T: std::fmt::Debug>(
    what: &str,
    f: impl FnOnce() -> Result<T, String>,
) -> String {
    let t = Instant::now();
    let e = f().expect_err(what);
    assert!(
        t.elapsed() < Duration::from_secs(1),
        "{what}: {:?}",
        t.elapsed()
    );
    e
}

#[test]
fn well_formed_tables_still_read() {
    let k = fh2::keyed(&fx::keyed(&[(7, "Seven"), (9, ""), (11, "Eleven")])).unwrap();
    assert_eq!(
        (k[&7].as_str(), k[&9].as_str(), k[&11].as_str()),
        ("Seven", "", "Eleven")
    );
    let l = fh2::lsb2(&fx::lsb2(&[(10, "Coast Road"), (7, "Long")])).unwrap();
    assert_eq!((l[&10].as_str(), l[&7].as_str()), ("Coast Road", "Long"));
    // Many keys sharing one text are fine within the budget (decoded once).
    let shared: Vec<(u32, u32)> = (0..10_000).map(|k| (k, 0)).collect();
    let k = fh2::keyed(&keyed_raw(&shared, &utf16("Shared", true))).unwrap();
    assert_eq!(k.len(), 10_000);
    let s = Strings::parse(&fx::keyed(&[(0x0101_0A0A, "Wide")])).unwrap();
    assert_eq!(s.get(&fx::fh3_ref(0x0101_0A0A)).unwrap(), "Wide");
}

#[test]
fn a_million_keys_on_one_offset_are_refused() {
    let many: Vec<(u32, u32)> = (0..1_000_000).map(|k| (k, 0)).collect();
    let text = utf16(&"x".repeat(MAX_TEXT_UNITS), true);
    let e = refused_quickly("keyed", || fh2::keyed(&keyed_raw(&many, &text)));
    assert!(e.contains("costs more than"), "{e}");
    let many: Vec<(u16, u32)> = (0..1_000_000u32).map(|k| (k as u16, 0)).collect();
    let e = refused_quickly("lsb2", || fh2::lsb2(&lsb2_raw(&many, &text)));
    assert!(e.contains("costs more than"), "{e}");
    // Short texts too: each entry costs its slot.
    let many: Vec<(u32, u32)> = (0..1_000_000).map(|k| (k, 0)).collect();
    let e = refused_quickly("keyed short", || {
        fh2::keyed(&keyed_raw(&many, &utf16("", true)))
    });
    assert!(e.contains("costs more than"), "{e}");
}

#[test]
fn a_text_without_its_nul_or_past_the_end_or_too_long_is_refused() {
    let e = refused_quickly("keyed no NUL", || {
        fh2::keyed(&keyed_raw(&[(1, 0)], &utf16("abc", false)))
    });
    assert!(e.contains("terminating NUL"), "{e}");
    let e = refused_quickly("lsb2 no NUL", || {
        fh2::lsb2(&lsb2_raw(&[(1, 0)], &utf16("abc", false)))
    });
    assert!(e.contains("terminating NUL"), "{e}");
    let e = refused_quickly("keyed past", || {
        fh2::keyed(&keyed_raw(&[(1, 0), (2, 0x7FFF_FFFF)], &utf16("a", true)))
    });
    assert!(e.contains("past its end"), "{e}");
    let e = refused_quickly("lsb2 past", || {
        fh2::lsb2(&lsb2_raw(&[(1, u32::MAX)], &utf16("a", true)))
    });
    assert!(e.contains("past its end"), "{e}");
    // A count of entries beyond the table.
    let mut t = keyed_raw(&[(1, 0)], &utf16("a", true));
    t[0x14..0x18].copy_from_slice(&u32::MAX.to_le_bytes());
    let e = refused_quickly("keyed count", || fh2::keyed(&t));
    assert!(e.contains("past its end"), "{e}");
    let long = utf16(&"y".repeat(MAX_TEXT_UNITS + 1), true);
    let e = refused_quickly("keyed long", || fh2::keyed(&keyed_raw(&[(1, 0)], &long)));
    assert!(e.contains("longer than"), "{e}");
    // Neither format.
    assert!(Strings::parse(b"\x00\x01\x02\x03rest").is_err());
}

#[test]
fn a_bad_tracks_table_refuses_the_game_naming_the_file() {
    let tmp = tempfile::tempdir().unwrap();
    let mount = fx::fh3_install(&tmp.path().join("mount"));
    let bad = keyed_raw(&[(1, 0)], &utf16("unterminated", false));
    std::fs::write(
        mount.join("media/stripped/stringtables/EN.zip"),
        fx::zip(&[("Tracks.str", &bad)], true),
    )
    .unwrap();
    // The builder's error names the zip and the table.
    let e = fi_gamedata_build::build(&fi_gamedata_build::Options {
        game: fi_gamedata_build::Game::Fh3,
        game_dir: mount.clone(),
        out: tmp.path().join("out"),
        packs: None,
        pt_br: None,
    })
    .unwrap_err();
    assert!(
        e.file.ends_with("EN.zip") && e.problem.contains("Tracks.str"),
        "{e}"
    );
    // The server's start: FH3 not served, the failure in its lines, `gamesRefused` build_failed.
    let folder = fi_node::data::Folder {
        dir: tmp.path().join("data"),
    };
    std::fs::create_dir_all(&folder.dir).unwrap();
    let given: BTreeMap<String, PathBuf> = [("fh3".to_owned(), mount)].into();
    let mut lines = Vec::new();
    let (games, _, failed) =
        fi_node::gamedata::resolve(&folder, &given, &BTreeMap::new(), None, &mut lines);
    assert_eq!(failed, 1, "{lines:?}");
    assert!(!games.contains_key("fh3"));
    assert!(lines.iter().any(|l| l.contains("Tracks.str")), "{lines:?}");
    let refused = fi_node::host::refused_games(&games, &given, &BTreeMap::new(), None);
    assert!(
        refused
            .iter()
            .any(|g| g.game == "fh3" && g.reason == "build_failed")
    );
}
