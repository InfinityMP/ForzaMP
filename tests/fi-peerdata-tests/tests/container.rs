//! The livery container (OD-253, T-S2 §8.6): `UpdateLivery.data` is the game's chunked zlib
//! container (`{u32 packed, u32 raw, zlib}`..., as `C_livery` is stored), never a bare design. A
//! bare design made the Storefront inflate 0 bytes and crash; `fi_peerdata::livery_design` must
//! refuse it and accept the container.

use fi_peerdata::{
    CHUNK_RAW_MAX, DesignWalk, LIVERY_RAW_MAX, MAX_LIVERY, chunk_packed_max, livery_design,
    livery_upload,
};
use fi_peerdata_tests::{Design, chunk, container, design, section};
use miniz_oxide::deflate::compress_to_vec_zlib;
use serde_json::json;

fn reason(data: &[u8]) -> &'static str {
    livery_design(data).unwrap_err().reason
}

fn walked(layers: i16) -> DesignWalk {
    DesignWalk {
        number_of_layers: Some(layers),
        complete: true,
    }
}

/// A valid design of exactly `size` bytes (the id set and the header string fill it).
fn design_of(size: usize) -> Vec<u8> {
    let base = Design::default().bytes().len();
    let fill = size - base;
    let d = Design {
        string: [b"Synthetic".as_slice(), &vec![b'a'; fill % 8]].concat(),
        ids: vec![7; fill / 8],
        ..Design::default()
    }
    .bytes();
    assert_eq!(d.len(), size);
    d
}

#[test]
fn a_bare_design_is_refused_at_the_first_chunk() {
    for bare in [Design::default().bytes(), design(26), design(1)] {
        assert_eq!(reason(&bare), "livery chunk");
        let p = json!({"data": hex(&bare)});
        assert_eq!(livery_upload(&p).unwrap_err().reason, "livery chunk");
    }
}

#[test]
fn a_one_chunk_container_passes_as_c_livery_is_stored() {
    let bare = design(26);
    let c = container(&bare);
    // The form the replay-v2 set and C_livery have: {packed, raw}, then zlib level 6.
    assert_eq!(&c[4..8], &u32::try_from(bare.len()).unwrap().to_le_bytes());
    assert_eq!(&c[8..10], &[0x78, 0x9c]);
    assert_eq!(livery_design(&c), Ok(walked(26)));
    let p = json!({"data": hex(&c), "carId": 1435});
    let kept = livery_upload(&p).unwrap().unwrap();
    assert_eq!((kept.data, kept.number_of_layers), (c, 26));
}

#[test]
fn a_many_chunk_container_passes() {
    let bare = design(40);
    for size in [1, 7, 100, 1000] {
        assert_eq!(
            livery_design(&section(&bare, Some(size))),
            Ok(walked(40)),
            "{size}"
        );
    }
    // Stored (level 0) chunks are within the game's bound too.
    let stored = chunk(
        u32::try_from(bare.len()).unwrap(),
        &compress_to_vec_zlib(&bare, 0),
    );
    assert_eq!(livery_design(&stored), Ok(walked(40)));
}

#[test]
fn bytes_after_the_last_chunk_are_refused() {
    let c = container(&design(2));
    for tail in [
        &[0u8][..],
        &[0, 0, 0],
        &[0; 8],
        &[1, 0, 0, 0, 0, 0, 0, 0, 0],
    ] {
        assert!(
            livery_design(&[c.as_slice(), tail].concat()).is_err(),
            "{tail:?}"
        );
    }
    assert_eq!(reason(&[c.as_slice(), &[0, 0, 0]].concat()), "livery chunk");
    // A chunk declaring more packed bytes than are left.
    let mut short = c.clone();
    short.pop();
    assert_eq!(reason(&short), "livery chunk");
}

#[test]
fn the_packed_length_follows_the_games_bound() {
    assert_eq!(chunk_packed_max(0), 12);
    assert_eq!(chunk_packed_max(999), 1011);
    assert_eq!(chunk_packed_max(1000), 1013);
    assert_eq!(chunk_packed_max(2018), 2032);
    assert_eq!(
        chunk_packed_max(CHUNK_RAW_MAX),
        u64::from(CHUNK_RAW_MAX) + u64::from(CHUNK_RAW_MAX) / 1000 + 12
    );
    let bare = design(2);
    let raw = u32::try_from(bare.len()).unwrap();
    let max = usize::try_from(chunk_packed_max(raw)).unwrap();
    // One byte over the bound (zlib then padding) is refused before any inflate.
    let mut z = compress_to_vec_zlib(&bare, 6);
    z.resize(max + 1, 0);
    assert_eq!(reason(&chunk(raw, &z)), "livery chunk");
    // A raw past the stream's chunk cap is refused whatever follows.
    let mut huge = Vec::new();
    huge.extend_from_slice(&8u32.to_le_bytes());
    huge.extend_from_slice(&(CHUNK_RAW_MAX + 1).to_le_bytes());
    huge.extend_from_slice(&[0; 8]);
    assert_eq!(reason(&huge), "livery chunk");
}

#[test]
fn each_chunk_inflates_to_exactly_its_raw_size() {
    let bare = design(2);
    let z = compress_to_vec_zlib(&bare, 6);
    let n = u32::try_from(bare.len()).unwrap();
    for raw in [n - 1, n + 1, n / 2] {
        assert_eq!(reason(&chunk(raw, &z)), "livery inflate", "{raw}");
    }
    // A raw so small that the packed bytes break the bound is a chunk refusal.
    assert_eq!(reason(&chunk(1, &z)), "livery chunk");
    let mut broken = z.clone();
    broken[2] ^= 0xff;
    assert!(livery_design(&chunk(n, &broken)).is_err());
    assert_eq!(reason(&chunk(n, &bare[..64])), "livery inflate");
}

#[test]
fn the_inflated_total_is_1_to_0x80000_bytes() {
    assert_eq!(reason(&[]), "livery chunk");
    assert_eq!(reason(&container(&[])), "livery size");
    assert_eq!(
        reason(&[container(&[]), container(&[])].concat()),
        "livery size"
    );
    // Exactly the cap passes, one chunk or many.
    let full = design_of(LIVERY_RAW_MAX);
    assert_eq!(livery_design(&container(&full)), Ok(walked(2)));
    let many = section(&full, Some(0x1_0000));
    assert!(many.len() <= MAX_LIVERY);
    assert_eq!(livery_design(&many), Ok(walked(2)));
    // One byte over, in one chunk or spread over two, is refused before it is inflated.
    let over = design_of(LIVERY_RAW_MAX + 1);
    assert_eq!(reason(&container(&over)), "livery size");
    assert_eq!(reason(&section(&over, Some(0x4_0000))), "livery size");
    let zeros = vec![0u8; LIVERY_RAW_MAX + 1];
    assert_eq!(reason(&container(&zeros)), "livery size");
}

#[test]
fn the_inflated_design_must_walk_to_its_end() {
    let mut bare = design(2);
    bare.push(0);
    assert_eq!(reason(&container(&bare)), "livery trailing bytes");
    let bare = design(2);
    assert_eq!(
        reason(&container(&bare[..bare.len() - 1])),
        "livery body magic"
    );
    assert_eq!(reason(&container(b"vlrc")), "livery version");
}

/// Noise over a container never panics.
#[test]
fn noise_over_a_container_never_panics() {
    let mut x = 0x0d25_3001_u64;
    let mut next = || {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        x
    };
    let base = section(&design(8), Some(64));
    for _ in 0..10_000 {
        let mut b = base.clone();
        for _ in 0..(next() % 6 + 1) {
            let i = (next() as usize) % b.len();
            b[i] = next() as u8;
        }
        let _ = livery_design(&b);
    }
    for n in 0..base.len() {
        assert!(livery_design(&base[..n]).is_err(), "prefix {n}");
    }
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}
