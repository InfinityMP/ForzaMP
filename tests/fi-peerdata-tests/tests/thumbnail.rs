//! Livery thumbnails' safe re-encode (OD-253 B3c, CR-S138; T-S2.md §8.11): synthetic PNGs built
//! in code (no game file). The opt-in test reads real previews from `FI_OD253_THUMBS_DIR`
//! (private, never in Git) and prints counts only.

use fi_peerdata::{THUMBNAIL_MAX, Thumb, fit, livery_thumbnail, resize};
use fi_peerdata_tests::{PNG_SIGNATURE, idat_of, ihdr, png_chunk, png_raw, rgba_png};
use miniz_oxide::deflate::compress_to_vec_zlib;
use std::time::{Duration, Instant};

/// The chunk types of a PNG, in order.
fn chunks(png: &[u8]) -> Vec<String> {
    assert_eq!(png[..8], PNG_SIGNATURE);
    let mut out = Vec::new();
    let mut at = 8;
    while at + 12 <= png.len() {
        let len = u32::from_be_bytes(png[at..at + 4].try_into().unwrap()) as usize;
        out.push(String::from_utf8_lossy(&png[at + 4..at + 8]).into_owned());
        at += 12 + len;
    }
    assert_eq!(at, png.len());
    out
}

/// Decodes a PNG with the reference crate: (width, height, colour type, RGBA pixels).
fn decode(png: &[u8]) -> (u32, u32, png::ColorType, Vec<u8>) {
    let mut r = png::Decoder::new(std::io::Cursor::new(png))
        .read_info()
        .unwrap();
    let mut buf = vec![0; r.output_buffer_size().unwrap()];
    let info = r.next_frame(&mut buf).unwrap();
    buf.truncate(info.buffer_size());
    let rgba = match info.color_type {
        png::ColorType::Rgba => buf,
        png::ColorType::Rgb => buf
            .as_chunks::<3>()
            .0
            .iter()
            .flat_map(|p| [p[0], p[1], p[2], 255])
            .collect(),
        other => panic!("{other:?}"),
    };
    (info.width, info.height, info.color_type, rgba)
}

fn reason(data: &[u8], field: Thumb) -> &'static str {
    livery_thumbnail(data, field).unwrap_err().reason
}

#[test]
fn a_game_sized_preview_round_trips_to_the_same_pixels_deterministically() {
    let (input, pixels) = rgba_png(816, 459, &[]);
    assert!(input.len() <= THUMBNAIL_MAX, "{}", input.len());
    let out = livery_thumbnail(&input, Thumb::Big).unwrap();
    assert!(out.len() <= THUMBNAIL_MAX);
    assert_eq!(chunks(&out).first().unwrap(), "IHDR");
    assert!(
        chunks(&out)
            .iter()
            .all(|c| ["IHDR", "IDAT", "IEND"].contains(&c.as_str()))
    );
    let (w, h, colour, got) = decode(&out);
    assert_eq!((w, h, colour), (816, 459, png::ColorType::Rgba));
    assert_eq!(got, pixels);
    // Deterministic, and a fixed point: our own output re-encodes to itself.
    assert_eq!(livery_thumbnail(&input, Thumb::Big).unwrap(), out);
    assert_eq!(livery_thumbnail(&out, Thumb::Big).unwrap(), out);
    // The small field.
    let (small, px) = rgba_png(192, 108, &[]);
    let (w, h, _, got) = decode(&livery_thumbnail(&small, Thumb::Small).unwrap());
    assert_eq!((w, h), (192, 108));
    assert_eq!(got, px);
}

#[test]
fn an_opaque_picture_is_rgb_and_downscaled_ones_come_back_at_the_games_size() {
    let opaque = |w: u32, h: u32| {
        png_raw(
            &ihdr(w, h, 8, 2, 0),
            &[],
            &idat_of(w, h, 3, |x, y| vec![(x / 8) as u8, (y / 4) as u8, 7]),
        )
    };
    // The hook's 75 % fit of a big preview: stretched back (aspect within 1 px).
    let out = livery_thumbnail(&opaque(612, 344), Thumb::Big).unwrap();
    let (w, h, colour, px) = decode(&out);
    assert_eq!((w, h, colour), (816, 459, png::ColorType::Rgb));
    assert!(px.as_chunks::<4>().0.iter().all(|p| p[3] == 255));
    // A square picture: fitted and letterboxed with transparent bars (so RGBA).
    assert_eq!(fit(400, 400, 816, 459), (178, 0, 459, 459));
    assert_eq!(fit(612, 344, 816, 459), (0, 0, 816, 459));
    let out = livery_thumbnail(&opaque(400, 400), Thumb::Big).unwrap();
    let (w, h, colour, px) = decode(&out);
    assert_eq!((w, h, colour), (816, 459, png::ColorType::Rgba));
    assert_eq!(px[3], 0, "the bar is transparent");
    assert_eq!(px[(200 * 816 + 408) * 4 + 3], 255, "the picture is opaque");
    // Small: 96 × 54 comes back 192 × 108.
    let out = livery_thumbnail(&opaque(96, 54), Thumb::Small).unwrap();
    assert_eq!(decode(&out).0, 192);
    // A uniform picture resizes to the same colour (the resampler's weights sum to one).
    let flat = vec![[10u8, 200, 30, 255]; 48 * 27].concat();
    let big = resize(48, 27, &flat, 816, 459);
    assert!(
        big.as_chunks::<4>()
            .0
            .iter()
            .all(|p| *p == [10, 200, 30, 255])
    );
    assert_eq!(resize(48, 27, &flat, 816, 459), big);
}

#[test]
fn hostile_ancillary_chunks_never_reach_the_output() {
    let text = png_chunk(b"tEXt", b"Comment\0<script>alert(1)</script>", false);
    let ztxt = png_chunk(b"zTXt", &[b'k', 0, 0, 0xff, 0xff, 0xff], false);
    let itxt = png_chunk(b"iTXt", &[0xff; 64], false);
    let private = png_chunk(b"prVt", &[0x41; 4096], false);
    let phys = png_chunk(b"pHYs", &[0, 0, 0x0b, 0x13, 0, 0, 0x0b, 0x13, 1], false);
    let iccp = png_chunk(b"iCCP", b"x\0\0garbage-not-zlib", false);
    let (input, pixels) = rgba_png(816, 459, &[text, ztxt, itxt, private, phys, iccp]);
    let out = livery_thumbnail(&input, Thumb::Big).unwrap();
    assert_eq!(
        chunks(&out)
            .into_iter()
            .filter(|c| c != "IDAT")
            .collect::<Vec<_>>(),
        ["IHDR", "IEND"]
    );
    assert!(!out.windows(8).any(|w| w == b"<script>"));
    assert_eq!(decode(&out).3, pixels);
}

#[test]
fn anything_else_is_refused() {
    let (good, _) = rgba_png(64, 36, &[]);
    // Size.
    assert_eq!(reason(&[], Thumb::Big), "thumbnail size");
    let (huge, _) = rgba_png(
        64,
        36,
        &[png_chunk(b"prVt", &vec![0; THUMBNAIL_MAX], false)],
    );
    assert_eq!(reason(&huge, Thumb::Big), "thumbnail size");
    // Signature.
    let mut sig = good.clone();
    sig[1] = b'Q';
    assert_eq!(reason(&sig, Thumb::Big), "thumbnail not a PNG");
    assert_eq!(reason(b"burG\x01\0\0\0", Thumb::Big), "thumbnail not a PNG");
    let mut jpeg = vec![0xFF, 0xD8, 0xFF, 0xE0];
    jpeg.extend_from_slice(&[0; 64]);
    assert_eq!(reason(&jpeg, Thumb::Big), "thumbnail not a PNG");
    // IHDR: truncated, not first, wrong length, bad CRC.
    assert_eq!(reason(&good[..20], Thumb::Big), "thumbnail not a PNG");
    let mut short = PNG_SIGNATURE.to_vec();
    short.extend(png_chunk(b"IHDR", &ihdr(64, 36, 8, 6, 0)[..12], false));
    short.extend(png_chunk(b"IEND", &[], false));
    assert_eq!(reason(&short, Thumb::Big), "thumbnail IHDR not first");
    let mut later = PNG_SIGNATURE.to_vec();
    later.extend(png_chunk(b"pHYs", &[0; 9], false));
    later.extend_from_slice(&good[8..]);
    assert_eq!(reason(&later, Thumb::Big), "thumbnail IHDR not first");
    let mut crc = good.clone();
    crc[8 + 8 + 12] ^= 1;
    assert_eq!(reason(&crc, Thumb::Big), "thumbnail IHDR crc");
    // Dimensions: over the field's side, zero.
    for (w, h, field) in [
        (817, 459, Thumb::Big),
        (816, 817, Thumb::Big),
        (193, 108, Thumb::Small),
        (0, 459, Thumb::Big),
        (4096, 4096, Thumb::Big),
    ] {
        let p = png_raw(
            &ihdr(w, h, 8, 6, 0),
            &[],
            &compress_to_vec_zlib(&[0; 16], 6),
        );
        assert_eq!(reason(&p, field), "thumbnail dimensions", "{w}x{h}");
    }
    // Formats the game's decoder refuses, and interlace.
    for (depth, colour, interlace) in [(16, 6, 0), (8, 3, 0), (8, 0, 0), (8, 4, 0), (8, 6, 1)] {
        let p = png_raw(
            &ihdr(64, 36, depth, colour, interlace),
            &[],
            &compress_to_vec_zlib(&[0; 16], 6),
        );
        assert_eq!(
            reason(&p, Thumb::Big),
            "thumbnail IHDR fields",
            "{depth}/{colour}/{interlace}"
        );
    }
    // Truncated and corrupt image data.
    let idat = idat_of(64, 36, 4, |x, y| vec![x as u8, y as u8, 1, 255]);
    let cut = png_raw(&ihdr(64, 36, 8, 6, 0), &[], &idat[..idat.len() / 2]);
    assert_eq!(reason(&cut, Thumb::Big), "thumbnail image data");
    let mut bad = idat.clone();
    bad[10] ^= 0x5a;
    bad[11] ^= 0xa5;
    let corrupt = png_raw(&ihdr(64, 36, 8, 6, 0), &[], &bad);
    assert!(livery_thumbnail(&corrupt, Thumb::Big).is_err());
    let mut file_cut = good.clone();
    file_cut.truncate(good.len() - 20);
    assert!(livery_thumbnail(&file_cut, Thumb::Big).is_err());
    // An animated PNG.
    let actl = png_chunk(b"acTL", &[0, 0, 0, 1, 0, 0, 0, 0], false);
    let fctl = png_chunk(
        b"fcTL",
        &[
            0, 0, 0, 0, 0, 0, 0, 64, 0, 0, 0, 36, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 1, 0, 0,
        ],
        false,
    );
    let apng = png_raw(&ihdr(64, 36, 8, 6, 0), &[actl, fctl], &idat);
    assert_eq!(reason(&apng, Thumb::Big), "thumbnail animated");
}

#[test]
fn a_decompression_bomb_is_bounded_by_the_budget() {
    // A tiny image whose IDAT inflates to 64 MiB: only the image's own rows are inflated, so the
    // work stays within the budget; the picture's data is wrong (all zero filter bytes and
    // pixels), so it either decodes to the 4 × 4 picture or is refused, quickly.
    let zeros = vec![0u8; 64 << 20];
    let bomb = compress_to_vec_zlib(&zeros, 10);
    assert!(bomb.len() < THUMBNAIL_MAX, "{}", bomb.len());
    let p = png_raw(&ihdr(4, 4, 8, 6, 0), &[], &bomb);
    let t = Instant::now();
    let r = livery_thumbnail(&p, Thumb::Big);
    assert!(t.elapsed() < Duration::from_secs(5), "{:?}", t.elapsed());
    if let Ok(out) = r {
        assert_eq!(decode(&out).0, 816);
    }
    // The largest picture the field takes, all of it from a small IDAT: within W × H × 4.
    let flat = idat_of(816, 816, 4, |_, _| vec![9, 9, 9, 255]);
    let p = png_raw(&ihdr(816, 816, 8, 6, 0), &[], &flat);
    assert!(p.len() < THUMBNAIL_MAX);
    let out = livery_thumbnail(&p, Thumb::Big).unwrap();
    assert_eq!(decode(&out).0, 816);
}

/// Opt-in: every `*.png` under `FI_OD253_THUMBS_DIR` (real previews, private): names with
/// `small` are the small field, the rest the big one. Prints, per field, counts and sizes only:
/// total, passed, refused by reason, the largest output.
#[test]
fn real_previews_when_given() {
    #[derive(Default)]
    struct Tally {
        total: usize,
        passed: usize,
        refused: std::collections::BTreeMap<&'static str, usize>,
        max_out: usize,
    }
    let Ok(dir) = std::env::var("FI_OD253_THUMBS_DIR") else {
        return;
    };
    let (mut big, mut small) = (Tally::default(), Tally::default());
    let mut stack = vec![std::path::PathBuf::from(dir)];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                stack.push(p);
                continue;
            }
            if p.extension().is_none_or(|x| !x.eq_ignore_ascii_case("png")) {
                continue;
            }
            let name = p.file_name().unwrap().to_string_lossy().to_lowercase();
            let (field, t) = if name.contains("small") {
                (Thumb::Small, &mut small)
            } else {
                (Thumb::Big, &mut big)
            };
            t.total += 1;
            match livery_thumbnail(&std::fs::read(&p).unwrap(), field) {
                Ok(out) => {
                    let (w, h, _, _) = decode(&out);
                    assert_eq!((w, h), field.size());
                    assert!(out.len() <= THUMBNAIL_MAX);
                    t.passed += 1;
                    t.max_out = t.max_out.max(out.len());
                }
                Err(r) => *t.refused.entry(r.reason).or_default() += 1,
            }
        }
    }
    for (label, t) in [("big", &big), ("small", &small)] {
        println!(
            "real previews {label}: {} total, {} passed, refused {:?}, max output {} B",
            t.total, t.passed, t.refused, t.max_out
        );
    }
}
