//! Bounded structure checks of the blobs a player uploads and the server later hands to other
//! players' games: a car livery design (`OnlineProfile.UpdateLivery`), and ([`content`]) vinyl
//! groups and tunes. The ghost recordings' checks went with the ghosts (owner, 2026-12-04).
//!
//! A livery's `data` is the game's chunked zlib container (`{u32 packed, u32 raw, zlib}`..., the
//! form `C_livery` is stored in), never a bare design: the Storefront inflates it before reading
//! the design, and bare bytes inflate to nothing there (T-S2 §8.6).
//!
//! The game reads them with length-prefixed readers that size their buffers from the prefixes
//! before reading, so one crafted number can make another player's game allocate gigabytes, loop
//! for billions of steps or read outside its buffer. These checks walk every byte in the order the
//! game reads it, with checked arithmetic, and refuse a blob the walk does not take exactly to its
//! end or whose numbers break the bounds below.
//!
//! Two checks read the game data directory (`FI_GAME_DATA_DIR`): a layer's shape id must be one of
//! `fh2/livery-shapes.json` and the design's own car one of the car catalog. Without them every
//! design is refused (fail closed).
//!
//! Every bound is either what the game's own reader requires (a magic, a version, a length that
//! must fit in what is left, an id of its own tables) or a cap far above what the game writes, so
//! a design the game produced passes. Nothing is rendered.
//!
//! A livery thumbnail is never passed on as sent: [`livery_thumbnail`] checks, decodes and encodes
//! it again (LOCAL_SERVER.md §3 "Thumbnails").
//!
//! [`livery_upload`] is the route's whole parameter check; a caller maps
//! a [`Refusal`] to its own answer.

/// The version of every rule a friend's pool row passes before it is kept: the row schema and bounds
/// of LOCAL_SERVER.md §3, this crate's ghost and livery checks, and the game-data tables they read.
///
/// Bump it by one on every change to any of those rules. The local server stores it as each kept
/// row's `validator_version` and re-validates rows saved under another value (LOCAL_SERVER.md §3a).
/// 2 (OD-253 B3b review): ghost sections inflate within 1 MiB, peer scores carry the boards'
/// ceilings, livery thumbnails are refused. 3 (OD-253 B3c, CR-S138): livery thumbnails are kept as
/// this crate's own re-encode at the game's preview size ([`livery_thumbnail`], T-S2.md §8.11).
/// 4 (OD-253 B3d, CR-S140): the thumbnail cap is the game's 409,600 B, input and output.
/// 5 (OD-253 B3f, CR-S144): a livery's car must be in the catalog, in i16 and not 1215
/// (T-S2.md §8.12). 6 (OD-254 M2 S4): vinyl groups and tunes are checked too ([`content`]); the
/// forzamp-server stores it as each stored upload's `validator_version` and re-checks a row kept
/// under an older one before serving it (DESIGN.md §5.5).
pub const RULES_VERSION: u32 = 6;

pub mod content;
mod thumbnail;
pub use thumbnail::{
    DECODER_ALLOWANCE, THUMBNAIL_MAX, Thumb, fit, livery_thumbnail, resize, thumbnail_encode,
    thumbnail_header, thumbnail_pixels,
};

use miniz_oxide::inflate::decompress_to_vec_zlib_with_limit;
use serde_json::Value as Json;

/// The largest livery design kept (the schema's `max_len` of `UpdateLivery.data`).
pub const MAX_LIVERY: usize = 524_288;

/// The longest string a design's header may carry. The game resizes the string to the declared
/// count before reading it; the string is a short label.
pub const LIVERY_STRING_MAX: u32 = 1024;

/// The most parameter entries a design may declare. The game resizes its vector to the count
/// (16 bytes an entry) before reading; real designs carry 18.
pub const LIVERY_PARAMS_MAX: u32 = 4096;

/// The longest shader-parameter string of an optional part (the game resizes it to the count
/// before reading; real ones are empty).
pub const LIVERY_PART_STRING_MAX: u32 = 256;

/// The deepest group nesting of a design's layer tree (the root group of a side is depth 1; real
/// designs nest 2 deep).
pub const LIVERY_DEPTH_MAX: usize = 16;

/// The most nodes (groups and layers) a design's layer tree may hold: the game's traversal keeps a
/// heap stack per open group, so this caps its growth (real designs hold tens of nodes; the
/// editor's own layer cap is in the low thousands).
pub const LIVERY_NODES_MAX: usize = 8192;

/// The largest angle magnitude a design may carry. The game normalises angles with `while a < 0
/// { a += 360 }` / `while a > 360 { a -= 360 }` when it writes a design back, which never ends for
/// an infinite angle or one where adding 360 no longer changes it; within this bound it takes at
/// most a few thousand steps (real angles are 0 to 360).
pub const LIVERY_ANGLE_MAX: f32 = 1.0e6;

/// The most bytes a livery container may inflate to: the game reads an inflated design back only
/// up to this size (`0x1409b8390`, T-S2 §8.6).
pub const LIVERY_RAW_MAX: usize = 0x8_0000;

/// The largest chunk the game's decompression stream accepts.
pub const CHUNK_RAW_MAX: u32 = 0x07FF_FFFF;

/// The most packed bytes the game's decompression stream accepts for a chunk of `raw` bytes:
/// `floor(raw * 1.001) + 12` (zlib's old `compressBound`, `0x141204760`).
pub const fn chunk_packed_max(raw: u32) -> u64 {
    raw as u64 + raw as u64 / 1000 + 12
}

/// The newest design body version the game reads.
const BODY_VERSION_MAX: u32 = 5;

/// The parameter-entry kind that must close a design's parameter vector (else the game empties it).
const PARAMS_END_KIND: u8 = 0x13;

/// The car sides a design counts layers on (and walks a group tree for).
const SIDES: usize = 6;

/// The optional parts after a design's id set.
const OPTIONAL_PARTS: usize = 20;

/// The game data file of the ids a livery layer may name.
pub const LIVERY_SHAPES_FILE: &str = "fh2/livery-shapes.json";

/// The shape ids, sorted (`{"ids": [...], "source": {...}}`).
static SHAPES: fi_gamedata::Lazy<Vec<u16>> = fi_gamedata::Lazy::new(|| {
    fi_gamedata::parse(LIVERY_SHAPES_FILE, |text| {
        let v: Json = serde_json::from_str(text).map_err(|e| e.to_string())?;
        let mut ids = v["ids"]
            .as_array()
            .ok_or("no ids")?
            .iter()
            .map(|i| {
                i.as_u64()
                    .and_then(|n| u16::try_from(n).ok())
                    .ok_or("an id is not a u16")
            })
            .collect::<Result<Vec<u16>, _>>()?;
        ids.sort_unstable();
        Ok::<_, String>(ids)
    })
});

/// Why a blob is refused: a fixed reason for logs, never a value of the blob.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Refusal {
    /// What failed, in a few words.
    pub reason: &'static str,
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.reason)
    }
}

impl std::error::Error for Refusal {}

const fn refuse(reason: &'static str) -> Refusal {
    Refusal { reason }
}

/// The bytes of a hex string (the decoded JSON of a `blob`); `None` for anything else.
pub fn unhex(text: &str) -> Option<Vec<u8>> {
    let (pairs, rest) = text.as_bytes().as_chunks::<2>();
    if !rest.is_empty() {
        return None;
    }
    let nibble = |c: u8| {
        char::from(c)
            .to_digit(16)
            .and_then(|d| u8::try_from(d).ok())
    };
    pairs
        .iter()
        .map(|&[hi, lo]| Some(nibble(hi)? << 4 | nibble(lo)?))
        .collect()
}

/// A little-endian cursor that never reads past its slice.
struct Cursor<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Cursor<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, at: 0 }
    }

    fn left(&self) -> usize {
        self.bytes.len() - self.at
    }

    fn take(&mut self, n: usize, why: &'static str) -> Result<&'a [u8], Refusal> {
        let end = self
            .at
            .checked_add(n)
            .filter(|&e| e <= self.bytes.len())
            .ok_or(refuse(why))?;
        let s = &self.bytes[self.at..end];
        self.at = end;
        Ok(s)
    }

    fn u8(&mut self, why: &'static str) -> Result<u8, Refusal> {
        Ok(self.take(1, why)?[0])
    }

    fn u16(&mut self, why: &'static str) -> Result<u16, Refusal> {
        let b = self.take(2, why)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }

    fn u32(&mut self, why: &'static str) -> Result<u32, Refusal> {
        let b = self.take(4, why)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    /// A finite `f32`.
    fn f32(&mut self, why: &'static str) -> Result<f32, Refusal> {
        let v = f32::from_bits(self.u32(why)?);
        if v.is_finite() {
            Ok(v)
        } else {
            Err(refuse(why))
        }
    }

    /// A finite angle within [`LIVERY_ANGLE_MAX`].
    fn angle(&mut self, why: &'static str) -> Result<(), Refusal> {
        if self.f32(why)?.abs() <= LIVERY_ANGLE_MAX {
            Ok(())
        } else {
            Err(refuse(why))
        }
    }

    /// A bool as the game writes it: one byte, 0 or 1.
    fn flag(&mut self, why: &'static str) -> Result<bool, Refusal> {
        match self.u8(why)? {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(refuse(why)),
        }
    }

    fn magic(&mut self, m: &[u8; 4], why: &'static str) -> Result<(), Refusal> {
        if self.take(4, why)? == m {
            Ok(())
        } else {
            Err(refuse(why))
        }
    }

    /// A `u32` count of `size`-byte items that must fit in what is left.
    fn items(&mut self, size: u64, why: &'static str) -> Result<(u32, &'a [u8]), Refusal> {
        let n = self.u32(why)?;
        let bytes = u64::from(n)
            .checked_mul(size)
            .and_then(|b| usize::try_from(b).ok())
            .ok_or(refuse(why))?;
        Ok((n, self.take(bytes, why)?))
    }

    /// A `u32`-counted string of at most `max` bytes that fits.
    fn string(&mut self, max: u32, why: &'static str) -> Result<&'a [u8], Refusal> {
        let n = self.u32(why)?;
        if n > max {
            return Err(refuse(why));
        }
        self.take(usize::try_from(n).map_err(|_| refuse(why))?, why)
    }

    fn end(&self, why: &'static str) -> Result<(), Refusal> {
        if self.left() == 0 {
            Ok(())
        } else {
            Err(refuse(why))
        }
    }
}

// ---- liveries ----

/// How [`livery_design`] walked a design.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DesignWalk {
    /// The design's layer count (the sum of its per-side counts, as the game counts it).
    pub number_of_layers: Option<i16>,
    /// Whether the walk reached the design's end: always `true` on `Ok` (a walk that stops short
    /// is a refusal).
    pub complete: bool,
}

/// A layer node: `{u8 version, then (version < 2) u16 shape (one of [`LIVERY_SHAPES_FILE`]), f32 angle, 2 x f32 position,
/// 2 x f32 scale, f32, u32 colour}`.
fn layer_node(c: &mut Cursor<'_>) -> Result<(), Refusal> {
    const WHY: &str = "livery layer";
    if c.u8(WHY)? >= 2 {
        return Ok(());
    }
    let shape = c.u16(WHY)?;
    let shapes = SHAPES.load().map_err(|_| refuse("livery game data"))?;
    if shapes.binary_search(&shape).is_err() {
        return Err(refuse("livery layer shape"));
    }
    c.angle("livery layer angle")?;
    for _ in 0..5 {
        c.f32("livery layer float")?;
    }
    c.u32(WHY)?;
    Ok(())
}

/// A group node's header: `{2 x f32 position, f32 scale, f32 angle, u8 flags, u64 if flags & 1,
/// f32 if flags & 0x10, u16 children, bitmap {u32 byte count = (children + 7) / 8, bytes}}`; the children's
/// kinds (bit set: group).
fn group_node(c: &mut Cursor<'_>) -> Result<Vec<bool>, Refusal> {
    const WHY: &str = "livery group";
    for _ in 0..3 {
        c.f32("livery group float")?;
    }
    c.angle("livery group angle")?;
    let flags = c.u8(WHY)?;
    // The group's id, read when its flags say so (the game's `flags & 1`).
    if flags & 0x01 != 0 {
        c.take(8, WHY)?;
    }
    if flags & 0x10 != 0 {
        c.f32("livery group float")?;
    }
    let children = usize::from(c.u16(WHY)?);
    let bitmap = c.u32("livery group bitmap")?;
    if usize::try_from(bitmap).ok() != Some(children.div_ceil(8)) {
        return Err(refuse("livery group bitmap"));
    }
    let bits = c.take(children.div_ceil(8), "livery group bitmap")?;
    Ok((0..children)
        .map(|i| bits[i / 8] & (1 << (i % 8)) != 0)
        .collect())
}

/// The layer blob: `gyvl`, then six group trees (one per side), walked iteratively in the game's
/// order (each group's children in turn, depth first) within [`LIVERY_DEPTH_MAX`] and
/// [`LIVERY_NODES_MAX`], exactly to the blob's end.
fn layer_tree(blob: &[u8]) -> Result<(), Refusal> {
    let mut c = Cursor::new(blob);
    c.magic(b"gyvl", "livery layers magic")?;
    let mut nodes = 0usize;
    for _ in 0..SIDES {
        // Each open group: its children's kinds still to read, in order.
        let mut stack: Vec<std::vec::IntoIter<bool>> = Vec::new();
        let mut next_is_group = Some(true);
        loop {
            match next_is_group {
                Some(true) => {
                    nodes += 1;
                    if nodes > LIVERY_NODES_MAX || stack.len() >= LIVERY_DEPTH_MAX {
                        return Err(refuse("livery layers too many"));
                    }
                    stack.push(group_node(&mut c)?.into_iter());
                }
                Some(false) => {
                    nodes += 1;
                    if nodes > LIVERY_NODES_MAX {
                        return Err(refuse("livery layers too many"));
                    }
                    layer_node(&mut c)?;
                }
                None => {}
            }
            next_is_group = None;
            while let Some(top) = stack.last_mut() {
                if let Some(kind) = top.next() {
                    next_is_group = Some(kind);
                    break;
                }
                stack.pop();
            }
            if next_is_group.is_none() {
                break;
            }
        }
    }
    c.end("livery layers trailing bytes")
}

/// An optional part (`CLiveryColor`): `{u8 version, 2 x {bool, u32 colour}, 3 x {bool, f32}, u32,
/// u32, bool, shader string of at most [`LIVERY_PART_STRING_MAX`] printable ASCII bytes}`.
fn optional_part(c: &mut Cursor<'_>) -> Result<(), Refusal> {
    const WHY: &str = "livery part";
    c.u8(WHY)?;
    for _ in 0..2 {
        c.flag(WHY)?;
        c.u32(WHY)?;
    }
    for _ in 0..3 {
        c.flag(WHY)?;
        c.f32("livery part float")?;
    }
    c.u32(WHY)?;
    c.u32(WHY)?;
    c.flag(WHY)?;
    let s = c.string(LIVERY_PART_STRING_MAX, "livery part string")?;
    if s.iter().all(|b| (0x20..0x7f).contains(b)) {
        Ok(())
    } else {
        Err(refuse("livery part string"))
    }
}

/// Inflates a livery container as the game's decompression stream reads it: at least one chunk
/// `{u32 packed, u32 raw, zlib}`, the chunks tiling the bytes exactly; each `raw` at most
/// [`CHUNK_RAW_MAX`], each `packed` at most [`chunk_packed_max`] of it and within what is left;
/// each chunk inflating to exactly its `raw`; all of them to 1 to [`LIVERY_RAW_MAX`] bytes. A bare
/// design fails at its first chunk header (`vlrc` read as a packed length).
fn inflate_livery(data: &[u8]) -> Result<Vec<u8>, Refusal> {
    const WHY: &str = "livery chunk";
    let mut c = Cursor::new(data);
    let mut out = Vec::new();
    if c.left() == 0 {
        return Err(refuse(WHY));
    }
    while c.left() > 0 {
        let packed = c.u32(WHY)?;
        let raw = c.u32(WHY)?;
        if raw > CHUNK_RAW_MAX || u64::from(packed) > chunk_packed_max(raw) {
            return Err(refuse(WHY));
        }
        let raw = usize::try_from(raw).map_err(|_| refuse(WHY))?;
        if out
            .len()
            .checked_add(raw)
            .is_none_or(|t| t > LIVERY_RAW_MAX)
        {
            return Err(refuse("livery size"));
        }
        let packed = usize::try_from(packed).map_err(|_| refuse(WHY))?;
        let z = c.take(packed, WHY)?;
        let inflated =
            decompress_to_vec_zlib_with_limit(z, raw).map_err(|_| refuse("livery inflate"))?;
        if inflated.len() != raw {
            return Err(refuse("livery inflate"));
        }
        out.extend_from_slice(&inflated);
    }
    if out.is_empty() {
        return Err(refuse("livery size"));
    }
    Ok(out)
}

/// The structure checks of a livery (`UpdateLivery.data`, the bytes other players' games read
/// back from `RetrieveVersionedLiveryById`): the container `inflate_livery` takes apart (chunked
/// zlib, 1 to [`LIVERY_RAW_MAX`] bytes inflated), then the inflated design, every byte in the
/// game's read order:
///
/// - header: magic `vlrc`, version 1 (the only one written), two `u32`, the design's car (a car of
///   the catalog, never compared with `carId`) and a byte, a string of
///   at most [`LIVERY_STRING_MAX`] bytes that fits;
/// - body: magic `yrvl`, version at most 5, a `u64`; from version 3 at most
///   [`LIVERY_PARAMS_MAX`] parameter entries `{u8 kind, u16, finite f32}`, the last of kind 0x13;
///   the layer blob (1 byte to what is left, its tree walked by `layer_tree`); from version 4 a
///   magic; six side counts summing to at most `i16::MAX`; an id set of `u64`s that fits; a
///   magic; a bool; twenty optional parts (a 0/1 flag, then the part); from version 2 two bools;
///   a magic; then nothing more. Every float is finite and every angle within
///   [`LIVERY_ANGLE_MAX`].
pub fn livery_design(data: &[u8]) -> Result<DesignWalk, Refusal> {
    design_walk(&inflate_livery(data)?)
}

/// The walk of an inflated design ([`livery_design`]'s list).
fn design_walk(design: &[u8]) -> Result<DesignWalk, Refusal> {
    let mut c = Cursor::new(design);
    c.magic(b"vlrc", "livery magic")?;
    if c.u32("livery version")? != 1 {
        return Err(refuse("livery version"));
    }
    c.take(8, "livery header")?;
    // The design's own car: the game loads it when the requester names no car.
    let car = c.u32("livery car")?;
    let catalog = fi_gamedb::Catalog::try_fh2().map_err(|_| refuse("livery game data"))?;
    if catalog.car(i64::from(car)).is_none() {
        return Err(refuse("livery car"));
    }
    c.take(1, "livery header")?;
    c.string(LIVERY_STRING_MAX, "livery string")?;
    c.magic(b"yrvl", "livery body magic")?;
    let version = c.u32("livery body version")?;
    if version > BODY_VERSION_MAX {
        return Err(refuse("livery body version"));
    }
    c.take(8, "livery body")?;
    if version >= 3 {
        let params = c.u32("livery parameters")?;
        if params > LIVERY_PARAMS_MAX {
            return Err(refuse("livery parameters"));
        }
        let mut last = PARAMS_END_KIND;
        for _ in 0..params {
            last = c.u8("livery parameters")?;
            c.u16("livery parameters")?;
            c.f32("livery parameter value")?;
        }
        if last != PARAMS_END_KIND {
            return Err(refuse("livery parameters end"));
        }
    }
    let blob = c.u32("livery layers")?;
    let blob = usize::try_from(blob).map_err(|_| refuse("livery layers"))?;
    if blob == 0 {
        return Err(refuse("livery layers"));
    }
    layer_tree(c.take(blob, "livery layers")?)?;
    if version > 3 {
        c.magic(b"yrvl", "livery body magic")?;
    }
    let mut layers = 0u64;
    for _ in 0..SIDES {
        layers += u64::from(c.u32("livery layer counts")?);
    }
    let layers = i16::try_from(layers).map_err(|_| refuse("livery layer counts"))?;
    c.items(8, "livery ids")?;
    if version > 3 {
        c.magic(b"yrvl", "livery body magic")?;
    }
    c.flag("livery flags")?;
    for _ in 0..OPTIONAL_PARTS {
        if c.flag("livery parts")? {
            optional_part(&mut c)?;
        }
    }
    if version > 1 {
        c.flag("livery flags")?;
        c.flag("livery flags")?;
    }
    if version > 3 {
        c.magic(b"yrvl", "livery body magic")?;
    }
    c.end("livery trailing bytes")?;
    Ok(DesignWalk {
        number_of_layers: Some(layers),
        complete: true,
    })
}

/// What an `UpdateLivery` keeps, from [`livery_upload`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LiveryUpload<'a> {
    /// The design's name (empty when absent).
    pub name: &'a str,
    /// The car (-1 when absent or out of range).
    pub car_id: i32,
    /// The design's layer count: the design's own (the declared `numberOfLayers` must not be
    /// negative).
    pub number_of_layers: i16,
    /// The design's container as sent, 1 to [`MAX_LIVERY`] bytes.
    pub data: Vec<u8>,
    /// [`DesignWalk::complete`].
    pub complete: bool,
}

fn int<T: TryFrom<i64>>(params: &Json, field: &str) -> Option<T> {
    params[field].as_i64().and_then(|n| T::try_from(n).ok())
}

/// The design of an `UpdateLivery` (`{name, carId, numberOfLayers, data, …}`) or its refusal;
/// `Ok(None)`: no bytes (absent, empty or not hex), acknowledged and nothing kept.
pub fn livery_upload(params: &Json) -> Result<Option<LiveryUpload<'_>>, Refusal> {
    let data = params["data"].as_str().and_then(unhex).unwrap_or_default();
    if data.is_empty() {
        return Ok(None);
    }
    if data.len() > MAX_LIVERY {
        return Err(refuse("a livery holds 1 to 524288 bytes"));
    }
    let walk = livery_design(&data)?;
    let declared: i16 = int(params, "numberOfLayers").unwrap_or(0);
    if declared < 0 {
        return Err(refuse("livery layer count"));
    }
    Ok(Some(LiveryUpload {
        name: params["name"].as_str().unwrap_or(""),
        car_id: int(params, "carId").unwrap_or(-1),
        number_of_layers: walk.number_of_layers.unwrap_or(declared),
        data,
        complete: walk.complete,
    }))
}

const _: () = assert!(MAX_LIVERY == 524_288, "the refusal's text names the cap");
