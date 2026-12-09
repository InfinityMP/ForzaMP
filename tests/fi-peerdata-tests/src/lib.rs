//! Synthetic ghosts and livery designs in the shapes the game writes (OD-253, T-S2 §2 and §7.2),
//! built in code: no game file, capture or player data. `fi-peerdata` walks the designs (the
//! ghosts' checks went with the ghosts, owner 2026-12-04; the ghost builders stay for the load
//! generator, `node-load`). The tests are in tests/.

use miniz_oxide::deflate::compress_to_vec_zlib;

pub mod golden;

fn u32le(v: &mut Vec<u8>, n: u32) {
    v.extend_from_slice(&n.to_le_bytes());
}

fn f32le(v: &mut Vec<u8>, x: f32) {
    v.extend_from_slice(&x.to_le_bytes());
}

fn len32(n: usize) -> u32 {
    u32::try_from(n).unwrap()
}

// ---- ghosts ----

/// One section chunk declaring `raw_len` over `packed` as it is (for framing cases).
pub fn chunk(raw_len: u32, packed: &[u8]) -> Vec<u8> {
    let mut v = Vec::new();
    u32le(&mut v, len32(packed.len()));
    u32le(&mut v, raw_len);
    v.extend_from_slice(packed);
    v
}

/// A section as the game writes it: `raw` zlib-compressed in chunks of at most `chunk_raw` bytes
/// (`None`: one chunk). An empty `raw` is an empty section.
pub fn section(raw: &[u8], chunk_raw: Option<usize>) -> Vec<u8> {
    let size = chunk_raw.unwrap_or(raw.len().max(1));
    raw.chunks(size)
        .flat_map(|c| chunk(len32(c.len()), &compress_to_vec_zlib(c, 6)))
        .collect()
}

/// A ghost file: `{u32 init length, u32 data length, init, data}` over two finished sections.
pub fn ghost_of(init: &[u8], data: &[u8]) -> Vec<u8> {
    ghost_declaring(len32(init.len()), len32(data.len()), &[init, data].concat())
}

/// A ghost file whose header declares `init` and `data` whatever follows.
pub fn ghost_declaring(init: u32, data: u32, rest: &[u8]) -> Vec<u8> {
    let mut v = Vec::new();
    u32le(&mut v, init);
    u32le(&mut v, data);
    v.extend_from_slice(rest);
    v
}

/// A replay packet `{f32 time, u8 kind byte, body, u32 body length}`.
pub fn packet(time: f32, kind: u8, body: &[u8]) -> Vec<u8> {
    packet_trailing(time, kind, body, len32(body.len()))
}

/// A replay packet whose trailer says `trailer`.
pub fn packet_trailing(time: f32, kind: u8, body: &[u8], trailer: u32) -> Vec<u8> {
    let mut v = Vec::new();
    f32le(&mut v, time);
    v.push(kind);
    v.extend_from_slice(body);
    u32le(&mut v, trailer);
    v
}

/// A replay init stream in the real shape: a leading `u32`, then `u32`-counted strings.
pub fn init_stream() -> Vec<u8> {
    let mut v = Vec::new();
    u32le(&mut v, 1);
    for s in ["synthetic-build", "Easy", "Assists"] {
        u32le(&mut v, len32(s.len()));
        v.extend_from_slice(s.as_bytes());
    }
    v
}

/// Where an inflated init section holds the ghost's track id (a `u32`, little-endian).
pub const GHOST_INIT_TRACK_AT: usize = 115;

/// Where an inflated init section holds the ghost's car id (a `u32`, little-endian; a live FH2
/// Rivals ghost, OD-254 M2).
pub const GHOST_INIT_CAR_AT: usize = 3208;

/// A synthetic init stream of `len` bytes (a counting pattern) naming `track` at
/// [`GHOST_INIT_TRACK_AT`] and `cars` at [`GHOST_INIT_CAR_AT`], where `len` leaves room for them.
pub fn init_naming(len: usize, track: u32, cars: [u32; 2]) -> Vec<u8> {
    let mut v: Vec<u8> = (0..len).map(|i| (i % 251) as u8).collect();
    let mut put = |at: usize, n: u32| {
        if let Some(s) = v.get_mut(at..at + 4) {
            s.copy_from_slice(&n.to_le_bytes());
        }
    };
    put(GHOST_INIT_TRACK_AT, track);
    put(GHOST_INIT_CAR_AT, cars[0]);
    // The second slot of the OD-253 samples, no longer read (a live ghost holds another field).
    put(3699, cars[1]);
    v
}

/// A valid ghost whose init section is `init`, in 4 KiB chunks as the game writes it.
pub fn ghost_with_init(init: &[u8]) -> Vec<u8> {
    ghost_of(
        &section(init, Some(4096)),
        &section(&data_stream(1, 2, 20), None),
    )
}

/// A replay data stream: `keyframes` keyframes, each followed by `updates` updates of the four
/// sub-kinds real streams carry, times rising from 0.
pub fn data_stream(seed: u8, keyframes: usize, updates: usize) -> Vec<u8> {
    let mut v = Vec::new();
    let mut t = 0.0f32;
    for k in 0..keyframes {
        let mut body = Vec::new();
        u32le(&mut body, 2);
        body.extend([2 << 3, seed, k as u8, 0, 0, 0, 0]);
        body.extend([4 << 3 | 2, 1, 2, 3]);
        v.extend(packet(t, 1, &body));
        v.extend(packet(t, 0, &[1, 0, 2, seed, 0, 0, 0]));
        for (i, (sub, size)) in [(0u8, 23usize), (4, 7), (5, 31), (7, 26)]
            .into_iter()
            .cycle()
            .take(updates)
            .enumerate()
        {
            t += 0.016;
            let body: Vec<u8> = (0..size).map(|j| (i + j) as u8 ^ seed).collect();
            v.extend(packet(t, sub << 3 | 2, &body));
        }
    }
    v
}

/// A valid ghost: the init stream and a data stream, each one zlib chunk.
pub fn ghost(seed: u8, keyframes: usize, updates: usize) -> Vec<u8> {
    ghost_of(
        &section(&init_stream(), None),
        &section(&data_stream(seed, keyframes, updates), None),
    )
}

// ---- liveries ----

/// A layer tree node.
#[derive(Clone, Debug)]
pub enum Node {
    /// A group and its children.
    Group(Group),
    /// A layer.
    Layer(Layer),
}

/// A group node.
#[derive(Clone, Debug)]
pub struct Group {
    /// Position x, y and scale.
    pub floats: [f32; 3],
    /// Its angle.
    pub angle: f32,
    /// Its flags (0x01: a u64 id follows; 0x10: one more f32).
    pub flags: u8,
    /// Its children.
    pub children: Vec<Node>,
    /// The bitmap's declared byte count (`None`: `(children + 7) / 8`).
    pub bitmap_count: Option<u32>,
}

impl Default for Group {
    fn default() -> Self {
        Self {
            floats: [0.0, 0.0, 1.0],
            angle: 0.0,
            flags: 0,
            children: Vec::new(),
            bitmap_count: None,
        }
    }
}

/// A layer node.
#[derive(Clone, Debug)]
pub struct Layer {
    /// Its version (≥ 2: nothing more is written).
    pub version: u8,
    /// Its shape id.
    pub shape: u16,
    /// Its angle.
    pub angle: f32,
    /// Position x, y, scale x, y and the last f32.
    pub floats: [f32; 5],
}

impl Default for Layer {
    fn default() -> Self {
        Self {
            version: 1,
            shape: 101,
            angle: 45.0,
            floats: [10.0, -20.0, 1.5, 1.5, 0.5],
        }
    }
}

impl Node {
    fn write(&self, v: &mut Vec<u8>) {
        match self {
            Node::Layer(l) => {
                v.push(l.version);
                if l.version >= 2 {
                    return;
                }
                v.extend_from_slice(&l.shape.to_le_bytes());
                f32le(v, l.angle);
                for x in l.floats {
                    f32le(v, x);
                }
                u32le(v, 0xff80_4020);
            }
            Node::Group(g) => {
                for x in g.floats {
                    f32le(v, x);
                }
                f32le(v, g.angle);
                v.push(g.flags);
                if g.flags & 0x01 != 0 {
                    v.extend_from_slice(&0x0d25_3000_0000_0001u64.to_le_bytes());
                }
                if g.flags & 0x10 != 0 {
                    f32le(v, 0.25);
                }
                let n = g.children.len();
                v.extend_from_slice(&u16::try_from(n).unwrap().to_le_bytes());
                let mut bits = vec![0u8; n.div_ceil(8)];
                for (i, c) in g.children.iter().enumerate() {
                    if matches!(c, Node::Group(_)) {
                        bits[i / 8] |= 1 << (i % 8);
                    }
                }
                u32le(v, g.bitmap_count.unwrap_or(len32(bits.len())));
                v.extend_from_slice(&bits);
                for c in &g.children {
                    c.write(v);
                }
            }
        }
    }
}

/// An optional part (`CLiveryColor`) after its presence flag.
#[derive(Clone, Debug)]
pub struct Part {
    /// Its three floats.
    pub floats: [f32; 3],
    /// Its shader string.
    pub string: Vec<u8>,
    /// The string's declared count (`None`: its length).
    pub string_count: Option<u32>,
}

impl Default for Part {
    fn default() -> Self {
        Self {
            floats: [0.5, 1.0, 0.0],
            string: Vec::new(),
            string_count: None,
        }
    }
}

impl Part {
    fn write(&self, v: &mut Vec<u8>) {
        // Its version.
        v.push(1);
        for c in [0xff00_00ffu32, 0x00ff_00ff] {
            v.push(1);
            u32le(v, c);
        }
        for x in self.floats {
            v.push(1);
            f32le(v, x);
        }
        u32le(v, 3);
        u32le(v, 0);
        v.push(0);
        u32le(v, self.string_count.unwrap_or(len32(self.string.len())));
        v.extend_from_slice(&self.string);
    }
}

/// A catalog car (the Toyota 2000GT).
pub const CAR: u32 = 247;

/// A livery design, field by field in the game's read order (`vlrc` header, `yrvl` body). The
/// default is a valid version-5 design in the real shape: 18 parameter entries, six side trees
/// (one group with two layers on the first side), all twenty parts present.
#[derive(Clone, Debug)]
pub struct Design {
    /// The header's version (the game writes 1).
    pub outer_version: u32,
    /// The design's own car (header `+0x94`; a catalog car).
    pub car: u32,
    /// The header's string.
    pub string: Vec<u8>,
    /// Its declared count (`None`: its length).
    pub string_count: Option<u32>,
    /// The body's version.
    pub body_version: u32,
    /// The parameter entries `(kind, param, value)` (version 3 and later).
    pub params: Vec<(u8, u16, f32)>,
    /// The parameter count (`None`: the entries').
    pub params_count: Option<u32>,
    /// The six side trees (each a root group).
    pub sides: [Group; 6],
    /// The layer blob's magic.
    pub blob_magic: [u8; 4],
    /// Bytes after the trees, inside the blob.
    pub blob_trailing: Vec<u8>,
    /// The layer blob's declared length (`None`: its length).
    pub blob_len: Option<u32>,
    /// The six side layer counts (`None`: each side's layer nodes).
    pub side_counts: Option<[u32; 6]>,
    /// The id set.
    pub ids: Vec<u64>,
    /// Its declared count (`None`: its length).
    pub id_count: Option<u32>,
    /// The bool after the id set.
    pub flag: u8,
    /// The twenty optional parts (`None`: absent).
    pub parts: Vec<Option<Part>>,
    /// A presence byte to write in place of part `n`'s (index, byte).
    pub part_flag: Option<(usize, u8)>,
    /// The two bools of version 2 and later.
    pub late_flags: [u8; 2],
    /// Bytes after the design.
    pub trailing: Vec<u8>,
}

fn layers_in(g: &Group) -> u32 {
    g.children
        .iter()
        .map(|c| match c {
            Node::Group(g) => layers_in(g),
            Node::Layer(_) => 1,
        })
        .sum()
}

impl Default for Design {
    fn default() -> Self {
        let mut params: Vec<(u8, u16, f32)> =
            (0..17).map(|i| (i as u8 % 5, i, i as f32 * 0.25)).collect();
        params.push((0x13, 0, 0.0));
        let mut sides: [Group; 6] = Default::default();
        sides[0].children = vec![Node::Group(Group {
            children: vec![Node::Layer(Layer::default()), Node::Layer(Layer::default())],
            ..Group::default()
        })];
        Self {
            outer_version: 1,
            car: CAR,
            string: b"Synthetic".to_vec(),
            string_count: None,
            body_version: 5,
            params,
            params_count: None,
            sides,
            blob_magic: *b"gyvl",
            blob_trailing: Vec::new(),
            blob_len: None,
            side_counts: None,
            ids: Vec::new(),
            id_count: None,
            flag: 0,
            parts: vec![Some(Part::default()); 20],
            part_flag: None,
            late_flags: [0; 2],
            trailing: Vec::new(),
        }
    }
}

impl Design {
    /// The layer blob.
    pub fn blob(&self) -> Vec<u8> {
        let mut v = self.blob_magic.to_vec();
        for g in &self.sides {
            Node::Group(g.clone()).write(&mut v);
        }
        v.extend_from_slice(&self.blob_trailing);
        v
    }

    /// The layers the trees hold.
    pub fn layers(&self) -> u32 {
        self.sides.iter().map(layers_in).sum()
    }

    /// The design's bytes.
    pub fn bytes(&self) -> Vec<u8> {
        let mut v = b"vlrc".to_vec();
        u32le(&mut v, self.outer_version);
        for n in [7, 3, self.car] {
            u32le(&mut v, n);
        }
        v.push(0);
        u32le(
            &mut v,
            self.string_count.unwrap_or(len32(self.string.len())),
        );
        v.extend_from_slice(&self.string);
        v.extend_from_slice(b"yrvl");
        u32le(&mut v, self.body_version);
        v.extend_from_slice(&0x0102_0304_0506_0708u64.to_le_bytes());
        if self.body_version >= 3 {
            u32le(
                &mut v,
                self.params_count.unwrap_or(len32(self.params.len())),
            );
            for &(k, p, x) in &self.params {
                v.push(k);
                v.extend_from_slice(&p.to_le_bytes());
                f32le(&mut v, x);
            }
        }
        let blob = self.blob();
        u32le(&mut v, self.blob_len.unwrap_or(len32(blob.len())));
        v.extend_from_slice(&blob);
        if self.body_version > 3 {
            v.extend_from_slice(b"yrvl");
        }
        let counts = self
            .side_counts
            .unwrap_or_else(|| std::array::from_fn(|i| layers_in(&self.sides[i])));
        for n in counts {
            u32le(&mut v, n);
        }
        u32le(&mut v, self.id_count.unwrap_or(len32(self.ids.len())));
        for id in &self.ids {
            v.extend_from_slice(&id.to_le_bytes());
        }
        if self.body_version > 3 {
            v.extend_from_slice(b"yrvl");
        }
        v.push(self.flag);
        for (i, p) in self.parts.iter().enumerate() {
            match (self.part_flag, p) {
                (Some((n, byte)), _) if n == i => v.push(byte),
                (_, Some(p)) => {
                    v.push(1);
                    p.write(&mut v);
                }
                (_, None) => v.push(0),
            }
        }
        if self.body_version > 1 {
            v.extend_from_slice(&self.late_flags);
        }
        if self.body_version > 3 {
            v.extend_from_slice(b"yrvl");
        }
        v.extend_from_slice(&self.trailing);
        v
    }
}

/// A valid design whose first side holds `layers` layers in one group.
pub fn design(layers: usize) -> Vec<u8> {
    let mut d = Design::default();
    d.sides[0].children = vec![Node::Group(Group {
        children: vec![Node::Layer(Layer::default()); layers],
        ..Group::default()
    })];
    d.bytes()
}

/// The `C_livery` container of a design: one chunk `{u32 compressed, u32 raw, zlib}`.
pub fn container(design: &[u8]) -> Vec<u8> {
    chunk(len32(design.len()), &compress_to_vec_zlib(design, 6))
}

/// Inflates a chunked container (`C_livery`, a ghost section): `None` when it does not frame or
/// inflate.
pub fn inflate_chunks(bytes: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut at = 0usize;
    while at < bytes.len() {
        let word = |o: usize| -> Option<usize> {
            let b = bytes.get(o..o + 4)?;
            usize::try_from(u32::from_le_bytes([b[0], b[1], b[2], b[3]])).ok()
        };
        let (packed, raw) = (word(at)?, word(at + 4)?);
        let z = bytes.get(at + 8..at.checked_add(8 + packed)?)?;
        let d = miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(z, raw).ok()?;
        if d.len() != raw {
            return None;
        }
        out.extend(d);
        at += 8 + packed;
    }
    Some(out)
}

// ---- thumbnails (CR-S138) ----

/// A raw PNG chunk: length, type, data, CRC (the CRC right unless `bad_crc`).
pub fn png_chunk(kind: &[u8; 4], data: &[u8], bad_crc: bool) -> Vec<u8> {
    let mut v = Vec::new();
    v.extend_from_slice(&len32(data.len()).to_be_bytes());
    v.extend_from_slice(kind);
    v.extend_from_slice(data);
    let mut h = crc32fast::Hasher::new();
    h.update(kind);
    h.update(data);
    let crc = h.finalize() ^ u32::from(bad_crc);
    v.extend_from_slice(&crc.to_be_bytes());
    v
}

/// The PNG signature.
pub const PNG_SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n'];

/// An IHDR body: width, height, bit depth, colour type, interlace.
pub fn ihdr(w: u32, h: u32, depth: u8, colour: u8, interlace: u8) -> Vec<u8> {
    let mut v = Vec::new();
    v.extend_from_slice(&w.to_be_bytes());
    v.extend_from_slice(&h.to_be_bytes());
    v.extend_from_slice(&[depth, colour, 0, 0, interlace]);
    v
}

/// A PNG made of raw chunks: signature, IHDR, `extra` chunks before the image data, one IDAT of
/// `idat` (already zlib), IEND.
pub fn png_raw(header: &[u8], extra: &[Vec<u8>], idat: &[u8]) -> Vec<u8> {
    let mut v = PNG_SIGNATURE.to_vec();
    v.extend(png_chunk(b"IHDR", header, false));
    for c in extra {
        v.extend_from_slice(c);
    }
    v.extend(png_chunk(b"IDAT", idat, false));
    v.extend(png_chunk(b"IEND", &[], false));
    v
}

/// Unfiltered scanlines (filter byte 0 before each row) of `w × h` pixels of `bpp` bytes from
/// `pixel(x, y)`, zlib-compressed.
pub fn idat_of(w: u32, h: u32, bpp: usize, pixel: impl Fn(u32, u32) -> Vec<u8>) -> Vec<u8> {
    let mut raw = Vec::new();
    for y in 0..h {
        raw.push(0);
        for x in 0..w {
            let p = pixel(x, y);
            assert_eq!(p.len(), bpp);
            raw.extend(p);
        }
    }
    compress_to_vec_zlib(&raw, 10)
}

/// A synthetic 8-bit RGBA picture `w × h` (smooth gradients, a varying alpha), as a PNG of raw
/// chunks with `extra` chunks; and its pixels.
pub fn rgba_png(w: u32, h: u32, extra: &[Vec<u8>]) -> (Vec<u8>, Vec<u8>) {
    let px = |x: u32, y: u32| {
        // Smooth (it compresses as a game preview does) and with a varying alpha.
        vec![
            (x / 16) as u8,
            (y / 8) as u8,
            ((x + y) / 32) as u8,
            255 - (x / 128) as u8,
        ]
    };
    let mut pixels = Vec::new();
    for y in 0..h {
        for x in 0..w {
            pixels.extend(px(x, y));
        }
    }
    (
        png_raw(&ihdr(w, h, 8, 6, 0), extra, &idat_of(w, h, 4, px)),
        pixels,
    )
}
