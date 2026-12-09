//! Opt-in golden check of real files (OD-253, T-S2 §7.1): `FI_REAL_PEERDATA_DIR` names a private
//! directory holding, anywhere below it, one or more
//! `C_livery` containers (its ghost streams are no longer read: the ghosts are dropped). Unset: the test passes
//! without reading anything. It prints verdicts, counts and sizes only, never a value of a file.
//!
//! ```sh
//! FI_REAL_PEERDATA_DIR=<dir> FI_REAL_PEERDATA_LAYERS=26 \
//!   cargo test -p fi-peerdata-tests --test golden -- --nocapture
//! ```
//!
//! - each `C_livery` must pass `livery_design` as stored (the chunked zlib container, the form
//!   `UpdateLivery` carries, T-S2 §8.6) and walk to the end; with `FI_REAL_PEERDATA_LAYERS` set,
//!   its layer count must equal it.

#[test]
fn real_designs_pass() {
    let Some(dir) = std::env::var_os("FI_REAL_PEERDATA_DIR") else {
        eprintln!("golden: FI_REAL_PEERDATA_DIR unset, skipped");
        return;
    };
    let layers: Option<i16> = std::env::var("FI_REAL_PEERDATA_LAYERS")
        .ok()
        .map(|s| s.parse().expect("FI_REAL_PEERDATA_LAYERS is a number"));
    let designs = fi_peerdata_tests::golden::check_real_dir(std::path::Path::new(&dir), layers);
    eprintln!("golden: {designs} designs pass");
}

/// Opt-in: `FI_OD253_REPLAY_DIR` names the private replay corpus of containers (kept
/// out of Git); every `design-*.bin` must pass `livery_design`, and with
/// `FI_OD253_BARE_DIR` (the bare designs of the same names) inflate to its bare design.
///
/// ```sh
/// FI_OD253_REPLAY_DIR=<dir> FI_OD253_BARE_DIR=<dir> \
///   cargo test -p fi-peerdata-tests --test golden -- --nocapture
/// ```
#[test]
fn replay_containers_pass() {
    let Some(dir) = std::env::var_os("FI_OD253_REPLAY_DIR") else {
        eprintln!("replay: FI_OD253_REPLAY_DIR unset, skipped");
        return;
    };
    let bare = std::env::var_os("FI_OD253_BARE_DIR");
    let n = fi_peerdata_tests::golden::check_replay_dir(
        std::path::Path::new(&dir),
        bare.as_deref().map(std::path::Path::new),
    );
    eprintln!("replay: {n} designs pass");
}
