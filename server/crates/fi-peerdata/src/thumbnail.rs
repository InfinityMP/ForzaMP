//! Livery thumbnails: the safe re-encode (OD-253 B3c, CR-S138; the cap CR-S140; owner "Share, with a safe
//! re-encode"; the game's limits: T-S2.md §8.11). A peer's thumbnail never reaches another game as
//! the sender's bytes: it is checked, decoded within a budget, resized to the game's own preview
//! size and encoded again here, and only that output is kept (LOCAL_SERVER.md §3 "Thumbnails").
//!
//! FH2's own `CreateVersionedLivery` sends no thumbnail; the pool's come from the hook's share
//! path (the save's `bigThumb.png`, 816 × 459, and `smallThumb.png`, 192 × 108, fitted by the hook
//! to at most 190,000 B by downscaling, so their size varies). The game's decoder (WIC) takes any
//! size and allocates width × height × 4, so the exact size is this rule's.
//!
//! The pipeline, per field ([`Thumb::Big`] → `liveryThumbnail`, [`Thumb::Small`] →
//! `liveryThumbnailSmall`), each step refusing before the next one costs anything:
//!
//! 1. 1 to [`THUMBNAIL_MAX`] bytes; the exact PNG signature; `IHDR` first, length 13, its CRC
//!    right; bit depth 8, colour type 6 (RGBA) or 2 (RGB), compression 0, filter 0, interlace 0;
//!    width and height each 1 to the field's side ([`Thumb::side_max`]: 816 or 192), so the pixel
//!    budget (width × height × 4) is bounded before anything is inflated. Other chunks (the game
//!    writes `pHYs`) are allowed and discarded.
//! 2. Decoded (`png`) with an allocation budget of width × height × 4 plus [`DECODER_ALLOWANCE`],
//!    text and ICC chunks ignored, an animated PNG (`acTL`) refused, corrupt or truncated image
//!    data refused; only the first image is inflated, up to its last row.
//! 3. Resized to exactly the field's size ([`Thumb::size`]) by [`resize`]: bilinear, in integer
//!    arithmetic (deterministic); a picture whose aspect differs by more than 1 px from the
//!    field's is fitted inside it and letterboxed with transparent pixels.
//! 4. Encoded 8-bit, non-interlaced, `IHDR`/`IDAT`/`IEND` only, colour type 2 when every alpha is
//!    255 else 6, at the highest compression with the pinned crate's adaptive filter: same
//!    pixels, same bytes.
//! 5. An output over [`THUMBNAIL_MAX`] is refused.

use crate::Refusal;
use std::io::Cursor;

/// The largest thumbnail, before and after the re-encode (`LIVERY_THUMBNAIL_BYTES_MAX`): the game's
/// own field ceiling (T-S2.md §8.11; owner 2026-11-21 "Raise to 409,600", CR-S140).
pub const THUMBNAIL_MAX: usize = 409_600;

/// What the decoder may allocate beyond the RGBA pixels: its row buffers and inflate window.
pub const DECODER_ALLOWANCE: usize = 1 << 20;

const SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n'];

/// Which of a livery's two thumbnails.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Thumb {
    /// `liveryThumbnail`: the save's `bigThumb.png`, 816 × 459.
    Big,
    /// `liveryThumbnailSmall`: the save's `smallThumb.png`, 192 × 108.
    Small,
}

impl Thumb {
    /// The game's own size of the field (width, height), what the output always is.
    pub fn size(self) -> (u32, u32) {
        match self {
            Thumb::Big => (816, 459),
            Thumb::Small => (192, 108),
        }
    }

    /// The largest width and the largest height an input may have.
    pub fn side_max(self) -> u32 {
        self.size().0
    }
}

fn refuse(reason: &'static str) -> Refusal {
    Refusal { reason }
}

/// The width and height of a thumbnail that passes step 1.
pub fn thumbnail_header(data: &[u8], field: Thumb) -> Result<(u32, u32), Refusal> {
    if data.is_empty() || data.len() > THUMBNAIL_MAX {
        return Err(refuse("thumbnail size"));
    }
    if data.len() < 8 + 25 || data[..8] != SIGNATURE {
        return Err(refuse("thumbnail not a PNG"));
    }
    let chunk = &data[8..8 + 25];
    let be = |b: &[u8]| u32::from_be_bytes([b[0], b[1], b[2], b[3]]);
    if be(&chunk[0..4]) != 13 || &chunk[4..8] != b"IHDR" {
        return Err(refuse("thumbnail IHDR not first"));
    }
    let mut crc = crc32fast::Hasher::new();
    crc.update(&chunk[4..21]);
    if crc.finalize() != be(&chunk[21..25]) {
        return Err(refuse("thumbnail IHDR crc"));
    }
    let body = &chunk[8..21];
    let (w, h) = (be(&body[0..4]), be(&body[4..8]));
    let side = 1..=field.side_max();
    if !side.contains(&w) || !side.contains(&h) {
        return Err(refuse("thumbnail dimensions"));
    }
    if body[8] != 8 || !matches!(body[9], 2 | 6) || body[10] != 0 || body[11] != 0 || body[12] != 0
    {
        return Err(refuse("thumbnail IHDR fields"));
    }
    Ok((w, h))
}

/// A thumbnail's pixels as 8-bit RGBA, row after row (steps 1-2).
pub fn thumbnail_pixels(data: &[u8], field: Thumb) -> Result<(u32, u32, Vec<u8>), Refusal> {
    let (w, h) = thumbnail_header(data, field)?;
    let px = (w as usize) * (h as usize);
    let mut decoder = png::Decoder::new_with_limits(
        Cursor::new(data),
        png::Limits {
            bytes: px * 4 + DECODER_ALLOWANCE,
        },
    );
    decoder.set_transformations(png::Transformations::IDENTITY);
    decoder.set_ignore_text_chunk(true);
    decoder.set_ignore_iccp_chunk(true);
    let mut reader = decoder
        .read_info()
        .map_err(|_| refuse("thumbnail header unreadable"))?;
    if reader.info().animation_control().is_some() {
        return Err(refuse("thumbnail animated"));
    }
    let size = reader
        .output_buffer_size()
        .filter(|n| *n <= px * 4)
        .ok_or_else(|| refuse("thumbnail budget"))?;
    let mut buf = vec![0u8; size];
    let out = reader
        .next_frame(&mut buf)
        .map_err(|_| refuse("thumbnail image data"))?;
    let channels = match out.color_type {
        png::ColorType::Rgb => 3,
        png::ColorType::Rgba => 4,
        _ => return Err(refuse("thumbnail image data")),
    };
    if out.width != w
        || out.height != h
        || out.bit_depth != png::BitDepth::Eight
        || out.line_size != (w as usize) * channels
        || buf.len() < px * channels
    {
        return Err(refuse("thumbnail image data"));
    }
    let mut pixels = Vec::with_capacity(px * 4);
    for p in buf[..px * channels].chunks_exact(channels) {
        pixels.extend_from_slice(&[p[0], p[1], p[2], if channels == 4 { p[3] } else { 255 }]);
    }
    Ok((w, h, pixels))
}

/// The region of a `tw × th` target that a `sw × sh` picture fills (x, y, width, height): the
/// whole target when the aspect-kept fit is within 1 px of it, else the fit, centred.
pub fn fit(sw: u32, sh: u32, tw: u32, th: u32) -> (u32, u32, u32, u32) {
    let (sw64, sh64, tw64, th64) = (u64::from(sw), u64::from(sh), u64::from(tw), u64::from(th));
    let (fw, fh) = if sw64 * th64 <= tw64 * sh64 {
        ((sw64 * th64 + sh64 / 2) / sh64, th64)
    } else {
        (tw64, (sh64 * tw64 + sw64 / 2) / sw64)
    };
    let (fw, fh) = (fw.clamp(1, tw64) as u32, fh.clamp(1, th64) as u32);
    if tw - fw <= 1 && th - fh <= 1 {
        (0, 0, tw, th)
    } else {
        ((tw - fw) / 2, (th - fh) / 2, fw, fh)
    }
}

/// `sw × sh` RGBA pixels resized to exactly `tw × th` ([`fit`], then bilinear in 16.16 fixed
/// point, letterboxed with transparent pixels): deterministic.
pub fn resize(sw: u32, sh: u32, src: &[u8], tw: u32, th: u32) -> Vec<u8> {
    let (ox, oy, fw, fh) = fit(sw, sh, tw, th);
    let mut out = vec![0u8; (tw as usize) * (th as usize) * 4];
    // The source coordinate of a target pixel's centre, 16.16, clamped to the picture.
    let coord = |d: u32, s: u32, f: u32| -> (usize, usize, u64) {
        let num = (((2 * u64::from(d) + 1) * u64::from(s)) << 16) / (2 * u64::from(f));
        let pos = num.saturating_sub(1 << 15);
        let i0 = ((pos >> 16) as u32).min(s - 1);
        let i1 = (i0 + 1).min(s - 1);
        let frac = if i0 == s - 1 { 0 } else { pos & 0xffff };
        (i0 as usize, i1 as usize, frac)
    };
    let xs: Vec<(usize, usize, u64)> = (0..fw).map(|x| coord(x, sw, fw)).collect();
    let stride = sw as usize * 4;
    for y in 0..fh {
        let (y0, y1, fy) = coord(y, sh, fh);
        let row = (oy + y) as usize * tw as usize;
        for (x, &(x0, x1, fx)) in xs.iter().enumerate() {
            let at = (row + ox as usize + x) * 4;
            for c in 0..4 {
                let p = |yy: usize, xx: usize| u64::from(src[yy * stride + xx * 4 + c]);
                let top = p(y0, x0) * (65536 - fx) + p(y0, x1) * fx;
                let bottom = p(y1, x0) * (65536 - fx) + p(y1, x1) * fx;
                let v = (top * (65536 - fy) + bottom * fy + (1 << 31)) >> 32;
                out[at + c] = v.min(255) as u8;
            }
        }
    }
    out
}

/// RGBA pixels encoded with this crate's fixed settings (step 4): RGB when every alpha is 255.
pub fn thumbnail_encode(w: u32, h: u32, rgba: &[u8]) -> Result<Vec<u8>, Refusal> {
    let px = rgba.as_chunks::<4>().0;
    let opaque = px.iter().all(|p| p[3] == 255);
    let rgb: Vec<u8>;
    let (colour, data) = if opaque {
        rgb = px.iter().flat_map(|p| [p[0], p[1], p[2]]).collect();
        (png::ColorType::Rgb, rgb.as_slice())
    } else {
        (png::ColorType::Rgba, rgba)
    };
    let mut out = Vec::new();
    {
        let mut e = png::Encoder::new(&mut out, w, h);
        e.set_color(colour);
        e.set_depth(png::BitDepth::Eight);
        e.set_compression(png::Compression::High);
        e.set_filter(png::Filter::Adaptive);
        let mut writer = e.write_header().map_err(|_| refuse("thumbnail encode"))?;
        writer
            .write_image_data(data)
            .map_err(|_| refuse("thumbnail encode"))?;
        writer.finish().map_err(|_| refuse("thumbnail encode"))?;
    }
    Ok(out)
}

/// The local server's own re-encode of a peer's thumbnail for `field`, or its refusal (the whole
/// pipeline). The caller keeps the livery row and drops a refused thumbnail.
pub fn livery_thumbnail(data: &[u8], field: Thumb) -> Result<Vec<u8>, Refusal> {
    let (w, h, pixels) = thumbnail_pixels(data, field)?;
    let (tw, th) = field.size();
    let sized = if (w, h) == (tw, th) {
        pixels
    } else {
        resize(w, h, &pixels, tw, th)
    };
    let out = thumbnail_encode(tw, th, &sized)?;
    if out.len() > THUMBNAIL_MAX {
        return Err(refuse("thumbnail re-encode size"));
    }
    Ok(out)
}
