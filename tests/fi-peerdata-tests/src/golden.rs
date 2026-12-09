//! The opt-in golden check of real files (tests/golden.rs).

use super::inflate_chunks;
use fi_peerdata::livery_design;
use std::path::{Path, PathBuf};

fn files(dir: &Path, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir).expect("FI_REAL_PEERDATA_DIR readable") {
        let p = e.expect("directory entry").path();
        if p.is_dir() {
            files(&p, out);
        } else {
            out.push(p);
        }
    }
}

fn named(all: &[PathBuf], f: impl Fn(&str) -> bool) -> Vec<&PathBuf> {
    all.iter()
        .filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(&f))
        .collect()
}

/// The golden check of `dir` (tests/golden.rs): panics on the first refusal; returns the designs
/// checked.
pub fn check_real_dir(dir: &Path, layers: Option<i16>) -> usize {
    let mut all = Vec::new();
    files(dir, &mut all);

    let liveries = named(&all, |n| n == "C_livery");
    assert!(
        !liveries.is_empty(),
        "golden: no C_livery below the directory"
    );
    for (i, p) in liveries.iter().enumerate() {
        // Validated as stored: the container is the form UpdateLivery carries (T-S2 §8.6).
        let raw = std::fs::read(p).unwrap();
        let design = inflate_chunks(&raw).expect("C_livery inflates");
        let walk = livery_design(&raw);
        eprintln!(
            "golden: livery {i}: {} B -> {} B, {:?}",
            raw.len(),
            design.len(),
            walk
        );
        let walk = walk.unwrap_or_else(|r| panic!("livery {i} refused: {r}"));
        assert!(walk.complete);
        if let Some(n) = layers {
            assert_eq!(walk.number_of_layers, Some(n), "livery {i} layers");
        }
    }

    liveries.len()
}

/// The opt-in check of a replay corpus directory (tests/golden.rs): every `design-*.bin` in it is
/// a livery container that must pass [`livery_design`] as it is and inflate (its chunks) to the
/// bare design of the same name in `bare`, when given. Returns the designs checked.
pub fn check_replay_dir(dir: &Path, bare: Option<&Path>) -> usize {
    let mut all = Vec::new();
    files(dir, &mut all);
    let designs = named(&all, |n| n.starts_with("design-") && n.ends_with(".bin"));
    assert!(!designs.is_empty(), "replay: no design-*.bin");
    for p in &designs {
        let name = p.file_name().unwrap().to_string_lossy();
        let data = std::fs::read(p).unwrap();
        let walk = livery_design(&data);
        eprintln!("replay: {name}: {} B, {:?}", data.len(), walk);
        let walk = walk.unwrap_or_else(|r| panic!("{name} refused: {r}"));
        assert!(walk.complete);
        if let Some(b) = bare {
            let original = std::fs::read(b.join(&*name)).unwrap();
            assert!(
                inflate_chunks(&data).is_some_and(|d| d == original),
                "{name} does not inflate to its bare design"
            );
        }
    }
    designs.len()
}
