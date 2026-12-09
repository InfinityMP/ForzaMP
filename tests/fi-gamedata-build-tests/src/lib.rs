//! Synthetic fixtures of fi-gamedata-build: an install made in code, no byte of the game.
//!
//! - [`exe`]: a PE32+ shaped like the game's web-service registrations (static initializers,
//!   0x60-byte descriptors, a method stub with its RUNTIME_FUNCTION, class strings);
//! - [`gamedb`]: an SQLite game database with every table and column the extractors read, small
//!   pages, enough rows for interior pages and text long enough for overflow pages;
//! - [`lsb2`] and [`zip`]: a `Tracks.str` table inside a stored or deflated zip;
//! - [`install`]: the three laid out as an Azimuth game folder.
//! - [`default_cache`]: a `media/drivatarglobalcache/DefaultCache.bin` shaped like the game's
//!   (version 4, native 9,808-byte records plus 8 bytes), with made-up names and XUIDs.

#![allow(missing_docs)]

use std::path::Path;

pub const BASE: u64 = 0x1_4000_0000;
const TEXT_VA: u32 = 0x1000;
const RDATA_VA: u32 = 0x2000;
const PDATA_VA: u32 = 0x4000;
const TEXT_SZ: usize = 0x1000;
const RDATA_SZ: usize = 0x2000;
const PDATA_SZ: usize = 0x200;

struct Rdata {
    b: Vec<u8>,
    at: usize,
}

impl Rdata {
    fn put(&mut self, data: &[u8], align: usize) -> u64 {
        let a = (self.at + align - 1) & !(align - 1);
        self.b[a..a + data.len()].copy_from_slice(data);
        self.at = a + data.len();
        BASE + u64::from(RDATA_VA) + a as u64
    }
    fn s(&mut self, text: &str) -> u64 {
        let mut v = text.as_bytes().to_vec();
        v.push(0);
        self.put(&v, 1)
    }
}

#[allow(clippy::too_many_arguments)]
fn entry(
    kind: u64,
    name: u64,
    offset: u64,
    cap_off: u64,
    size: u64,
    r#ref: u64,
    elem: u64,
    flags: u64,
) -> Vec<u8> {
    [
        kind, name, offset, 0, 0, 0, cap_off, 0, size, r#ref, elem, flags,
    ]
    .iter()
    .flat_map(|q| q.to_le_bytes())
    .collect()
}

const NONE: u64 = 0x7FFF_FFFF;

/// The instruction order of the synthetic executable's static type initializers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Init {
    /// FH2's and FM5's (VC11): `lea rdx, [desc]; lea rcx, [cell]; mov r8d, n; jmp reg`.
    Vc11,
    /// FH3's (VC14): `mov r8d, n; lea rdx, [desc]; lea rcx, [cell]; jmp reg`.
    Vc14,
}

/// The synthetic executable: types `Item`, `ForzaUserGetThing_Parameters`/`_Results` (a stub of
/// `Forza.WebServices.User`), `ForzaClubJoin_Parameters` (named only), one bad registration and
/// one initializer of another target.
pub fn exe() -> Vec<u8> {
    exe_with(Init::Vc11)
}

/// [`exe`] with its initializers in `order` (both orders are 25 bytes, so the layout and every
/// address but the initializers' bytes are the same).
pub fn exe_with(order: Init) -> Vec<u8> {
    let mut rd = Rdata {
        b: vec![0; RDATA_SZ],
        at: 0x10,
    };
    let mut cells = std::collections::BTreeMap::new();
    let mut cell = |rd: &mut Rdata, name: &str| {
        *cells
            .entry(name.to_string())
            .or_insert_with(|| rd.put(&[0; 8], 8))
    };
    let mut types: Vec<(u64, u64, u32)> = Vec::new();
    let item = cell(&mut rd, "Item");
    let mut typ = |rd: &mut Rdata, cell_va: u64, name: &str, size: u64, fields: Vec<Vec<u8>>| {
        let n = fields.len() as u32;
        let mut data: Vec<u8> = fields.concat();
        let nm = rd.s(name);
        data.extend(entry(0x0C, nm, 0, 0, size, 0, 0, 0));
        let desc = rd.put(&data, 16);
        types.push((cell_va, desc, n));
    };
    let (id, label) = (rd.s("id"), rd.s("label"));
    typ(
        &mut rd,
        item,
        "Item",
        16,
        vec![
            entry(0x03, id, 0, 0, 4, 0, 0, 0),
            entry(0x09, label, 4, NONE, 12, 0, 0, 0),
        ],
    );
    let item_name = rd.s("Item");
    let elem_item = rd.put(&entry(0x0C, item_name, 0, 0, 16, item, 0, 0), 8);
    let params = cell(&mut rd, "ForzaUserGetThing_Parameters");
    let results = cell(&mut rd, "ForzaUserGetThing_Results");
    let join = cell(&mut rd, "ForzaClubJoin_Parameters");
    let bad = cell(&mut rd, "Bad");
    let (name, items, blob, odd, ok, club) = (
        rd.s("name"),
        rd.s("items"),
        rd.s("blob"),
        rd.s("odd"),
        rd.s("ok"),
        rd.s("club"),
    );
    typ(
        &mut rd,
        params,
        "ForzaUserGetThing_Parameters",
        0x40,
        vec![
            entry(0x09, name, 0, NONE, 66, 0, 0, 0),
            entry(0x0E, items, 8, NONE, 160, 0, elem_item, 2),
            entry(0x14, blob, 16, NONE, 512, 0, 0, 0),
            entry(0x08, odd, 24, 0, 4, 0, 0, 0),
        ],
    );
    typ(
        &mut rd,
        results,
        "ForzaUserGetThing_Results",
        1,
        vec![entry(0x11, ok, 0, 0, 1, 0, 0, 0)],
    );
    typ(
        &mut rd,
        join,
        "ForzaClubJoin_Parameters",
        16,
        vec![entry(0x12, club, 0, 0, 16, 0, 0, 0)],
    );
    let bad_name = rd.s("Bad");
    let bad_desc = rd.put(&entry(0x0A, bad_name, 0, 0, 1, 0, 0, 0), 16);
    types.push((bad, bad_desc, 0));
    let cls_user = rd.s("Forza.WebServices.User, Forza.WebServices");
    rd.s("Forza.WebServices.Club, Forza.WebServices");
    let get = rd.s("GetThing");

    let mut text = vec![0xCCu8; TEXT_SZ];
    let mut t = 0x10usize;
    let registrar = i64::from(TEXT_VA) + 0xF00;
    let code = |text: &mut Vec<u8>, t: &mut usize, b: &[u8]| {
        text[*t..*t + b.len()].copy_from_slice(b);
        *t += b.len();
    };
    let rel = |target: u64, next: i64| (target as i64 - BASE as i64 - next) as i32;
    let init = |text: &mut Vec<u8>, t: &mut usize, cell_va: u64, desc: u64, n: u32, target: i64| {
        let i = i64::from(TEXT_VA) + *t as i64;
        let mut b = Vec::new();
        match order {
            Init::Vc11 => {
                b.extend([0x48, 0x8D, 0x15]);
                b.extend(rel(desc, i + 7).to_le_bytes());
                b.extend([0x48, 0x8D, 0x0D]);
                b.extend(rel(cell_va, i + 14).to_le_bytes());
                b.extend([0x41, 0xB8]);
                b.extend(n.to_le_bytes());
            }
            Init::Vc14 => {
                b.extend([0x41, 0xB8]);
                b.extend(n.to_le_bytes());
                b.extend([0x48, 0x8D, 0x15]);
                b.extend(rel(desc, i + 13).to_le_bytes());
                b.extend([0x48, 0x8D, 0x0D]);
                b.extend(rel(cell_va, i + 20).to_le_bytes());
            }
        }
        b.push(0xE9);
        b.extend(((target - (i + 25)) as i32).to_le_bytes());
        b.extend([0xCC; 3]);
        code(text, t, &b);
    };
    for &(c, d, n) in &types {
        init(&mut text, &mut t, c, d, n, registrar);
    }
    init(&mut text, &mut t, item, types[0].1, 2, registrar + 0x40);
    t = (t + 0x40) & !0xF;
    let start = TEXT_VA + t as u32;
    code(&mut text, &mut t, &[0x55]);
    for target in [cls_user, get, params, results] {
        let i = i64::from(TEXT_VA) + t as i64;
        let mut b = vec![0x48, 0x8D, 0x05];
        b.extend(rel(target, i + 7).to_le_bytes());
        code(&mut text, &mut t, &b);
    }
    code(&mut text, &mut t, &[0xC3]);
    let end = TEXT_VA + t as u32;
    let mut pdata = vec![0u8; PDATA_SZ];
    pdata[0..4].copy_from_slice(&start.to_le_bytes());
    pdata[4..8].copy_from_slice(&end.to_le_bytes());

    // Headers: DOS stub, PE signature, file header, PE32+ optional header, three sections.
    let mut h = vec![0u8; 0x400];
    h[0..2].copy_from_slice(b"MZ");
    h[0x3C..0x40].copy_from_slice(&0x80u32.to_le_bytes());
    h[0x80..0x84].copy_from_slice(b"PE\0\0");
    h[0x84..0x86].copy_from_slice(&0x8664u16.to_le_bytes());
    h[0x86..0x88].copy_from_slice(&3u16.to_le_bytes());
    h[0x94..0x96].copy_from_slice(&0xF0u16.to_le_bytes());
    let opt = 0x98;
    h[opt..opt + 2].copy_from_slice(&0x20Bu16.to_le_bytes());
    h[opt + 24..opt + 32].copy_from_slice(&BASE.to_le_bytes());
    h[opt + 32..opt + 36].copy_from_slice(&0x1000u32.to_le_bytes());
    h[opt + 36..opt + 40].copy_from_slice(&0x200u32.to_le_bytes());
    h[opt + 56..opt + 60].copy_from_slice(&0x5000u32.to_le_bytes());
    h[opt + 60..opt + 64].copy_from_slice(&0x400u32.to_le_bytes());
    let sec = opt + 0xF0;
    let raws = [
        (".text", TEXT_VA, TEXT_SZ, 0x400usize),
        (".rdata", RDATA_VA, RDATA_SZ, 0x1400),
        (".pdata", PDATA_VA, PDATA_SZ, 0x3400),
    ];
    for (k, (name, va, size, raw)) in raws.iter().enumerate() {
        let at = sec + 40 * k;
        h[at..at + name.len()].copy_from_slice(name.as_bytes());
        let vsize = if *name == ".pdata" { 12 + 1 } else { *size };
        h[at + 8..at + 12].copy_from_slice(&(vsize as u32).to_le_bytes());
        h[at + 12..at + 16].copy_from_slice(&va.to_le_bytes());
        h[at + 16..at + 20].copy_from_slice(&(*size as u32).to_le_bytes());
        h[at + 20..at + 24].copy_from_slice(&(*raw as u32).to_le_bytes());
    }
    [h, text, rd.b, pdata].concat()
}

/// An LSB2 string table of `(key, text)`.
pub fn lsb2(strings: &[(u16, &str)]) -> Vec<u8> {
    let mut out = b"LSB2".to_vec();
    out.resize(0x28, 0);
    out.extend((strings.len() as u32).to_le_bytes());
    let mut texts: Vec<u16> = Vec::new();
    let mut entries = Vec::new();
    for (k, s) in strings {
        entries.extend(k.to_le_bytes());
        entries.extend((texts.len() as u32).to_le_bytes());
        texts.extend(s.encode_utf16());
        texts.push(0);
    }
    out.extend(entries);
    out.extend([0u8; 6]);
    out.extend(texts.iter().flat_map(|u| u.to_le_bytes()));
    out
}

/// A keyed string table of `(key, text)` (the format whose first word is
/// `fi_gamedata_build::fh2::KEYED_VERSION`: 32-bit keys, byte offsets into the UTF-16 texts).
pub fn keyed(strings: &[(u32, &str)]) -> Vec<u8> {
    let mut out = fi_gamedata_build::fh2::KEYED_VERSION.to_le_bytes().to_vec();
    out.resize(0x14, 0);
    out.extend((strings.len() as u32).to_le_bytes());
    let mut texts: Vec<u8> = Vec::new();
    for (k, s) in strings {
        out.extend(k.to_le_bytes());
        out.extend((texts.len() as u32).to_le_bytes());
        texts.extend(s.encode_utf16().chain([0]).flat_map(u16::to_le_bytes));
    }
    out.extend(texts);
    out
}

/// A made-up table hash in the high word of the synthetic FH3 references ([`fh3_ref`]).
pub const FH3_TABLE_HASH: u64 = 0x1234_5678;

/// A synthetic FH3 string reference: `_&` and the decimal of the table hash and `key`.
pub fn fh3_ref(key: u32) -> String {
    format!("_&{}", (FH3_TABLE_HASH << 32) | u64::from(key))
}

/// The keys of the synthetic FH3 track names ([`fh3_install`]): tracks 10, 11 and 14.
pub const FH3_TRACK_KEYS: [(i64, u32); 3] =
    [(10, 0x0101_0A0A), (11, 0x0202_0707), (14, 0x0303_0909)];

/// CRC-32 (IEEE).
pub fn crc32(data: &[u8]) -> u32 {
    fi_gamedata_build::zip::crc32(data)
}

/// A zip of `(name, bytes)` members, deflated or stored.
pub fn zip(members: &[(&str, &[u8])], deflate: bool) -> Vec<u8> {
    let (mut out, mut cd) = (Vec::new(), Vec::new());
    for (name, data) in members {
        let packed = if deflate {
            miniz_oxide::deflate::compress_to_vec(data, 6)
        } else {
            data.to_vec()
        };
        let method: u16 = if deflate { 8 } else { 0 };
        let local = out.len() as u32;
        let crc = crc32(data);
        let common = |v: &mut Vec<u8>| {
            v.extend(20u16.to_le_bytes());
            v.extend(0u16.to_le_bytes());
            v.extend(method.to_le_bytes());
            v.extend([0u8; 4]);
            v.extend(crc.to_le_bytes());
            v.extend((packed.len() as u32).to_le_bytes());
            v.extend((data.len() as u32).to_le_bytes());
            v.extend((name.len() as u16).to_le_bytes());
            v.extend(0u16.to_le_bytes());
        };
        out.extend(0x0403_4B50u32.to_le_bytes());
        common(&mut out);
        out.extend(name.as_bytes());
        out.extend(&packed);
        cd.extend(0x0201_4B50u32.to_le_bytes());
        cd.extend(20u16.to_le_bytes());
        common(&mut cd);
        // comment length, disk, internal and external attributes
        cd.extend([0u8; 10]);
        cd.extend(local.to_le_bytes());
        cd.extend(name.as_bytes());
    }
    let at = out.len() as u32;
    out.extend(&cd);
    out.extend(0x0605_4B50u32.to_le_bytes());
    out.extend([0u8; 4]);
    out.extend((members.len() as u16).to_le_bytes());
    out.extend((members.len() as u16).to_le_bytes());
    out.extend((cd.len() as u32).to_le_bytes());
    out.extend(at.to_le_bytes());
    out.extend(0u16.to_le_bytes());
    out
}

/// The 44 parts tables, in PartEnum order.
pub use fi_gamedata_build::fh2::PART_TABLES;

/// Writes a synthetic game database at `path`: 1 KiB pages, `cars` cars.
pub fn gamedb(path: &Path, cars: usize) -> rusqlite::Result<()> {
    let db = rusqlite::Connection::open(path)?;
    db.execute_batch(
        "PRAGMA page_size = 1024;
         CREATE TABLE List_CarMake ([ID] INTEGER PRIMARY KEY, [DisplayName] TEXT, [IconPathBase] TEXT);
         CREATE TABLE Data_Car ([Id] INTEGER PRIMARY KEY, [Year] INT, [MakeID] INT, [DisplayName] TEXT,
           [MediaName] TEXT, [ClassID] INT, [CarClassModifier] REAL, [PerformanceIndex] REAL,
           [TopSpeed-mph] REAL, [BaseCost] INT, [Notes] TEXT);
         CREATE TABLE CarClasses ([Id] INTEGER PRIMARY KEY, [MaxPerformanceIndex] REAL,
           [MaxDisplayPerformanceIndex] INT, [BadgeTexturePathPrefix] TEXT);
         CREATE TABLE Data_Car_Buckets ([CarId] INTEGER PRIMARY KEY, [CarBucket] INT, [BucketHero] INT);
         CREATE TABLE AnthemEventRaces ([AnthemEventRaceId] INTEGER PRIMARY KEY, [TrackId] INT, [NumLaps] INT);
         CREATE TABLE AnthemOnlineEvents ([AnthemOnlineEventId] INTEGER PRIMARY KEY, [TrackId] INT, [NumLaps] INT);
         CREATE TABLE Tracks ([id] INTEGER PRIMARY KEY, [DisplayName] TEXT, [MediaName] TEXT, [Length] INT,
           [IsReverse] INT, [UseCrossCountryAI] INT, [IsRealWorld]);
         CREATE TABLE Perks ([Id] INTEGER PRIMARY KEY, [Cost] INT, [Modifier] REAL);
         CREATE TABLE IEAutoShowCars ([CarId] INTEGER PRIMARY KEY, [ColourId] INT);
         CREATE TABLE Livery_VinylsDecals ([ID] INTEGER PRIMARY KEY, [Path] TEXT);
         CREATE TABLE Livery_Decals ([ID] INTEGER PRIMARY KEY, [Filename] TEXT);
         CREATE INDEX cars_by_make ON Data_Car (MakeID);",
    )?;
    db.execute_batch("BEGIN")?;
    for (id, base) in [
        (1, "AstonMartin"),
        (2, "Toyota"),
        (3, "McLaren"),
        (4, "Alfa Romeo"),
    ] {
        db.execute(
            "INSERT INTO List_CarMake VALUES (?1, 'x', ?2)",
            rusqlite::params![id, base],
        )?;
    }
    let medias = [
        "TOY_SupraRZ_98",
        "ALF_Dino246",
        "AST_DB5",
        "MCL_F1GTR_97_123",
        "XYZ",
        "MCL_P1_13",
    ];
    for i in 0..cars {
        let id = 100 + i as i64 * 3;
        let pi = 0.1 + (i % 997) as f64 * 0.0009; // ties and near-ties at x.5 thousandths
        let top: rusqlite::types::Value = match i % 4 {
            0 => rusqlite::types::Value::Null,
            1 => rusqlite::types::Value::Real(100.0), // integral: stored as an integer, read back as REAL
            2 => rusqlite::types::Value::Real(155.3 + i as f64 / 7.0),
            _ => rusqlite::types::Value::Integer(0),
        };
        let notes = if i % 50 == 0 {
            "n".repeat(3000 + i)
        } else {
            String::new()
        };
        db.execute(
            "INSERT INTO Data_Car VALUES (?1, ?2, ?3, 'x', ?4, ?5, 1.0, ?6, ?7, ?8, ?9)",
            rusqlite::params![
                id,
                1960 + (i % 60) as i64,
                1 + (i % 5) as i64,
                medias[i % medias.len()],
                (i % 7) as i64,
                pi,
                top,
                if i % 3 == 0 { 25_000.75 } else { 1000.0 },
                notes
            ],
        )?;
    }
    for (id, prefix, max) in [
        (0, "CLASS_D", 300),
        (1, "CLASS_C", 400),
        (6, "CLASS_X", 999),
        (7, "NOCLASS_CLASS_R", 999),
    ] {
        db.execute(
            "INSERT INTO CarClasses VALUES (?1, 1.5, ?2, ?3)",
            rusqlite::params![id, max, prefix],
        )?;
    }
    for i in 0..40i64 {
        db.execute(
            "INSERT INTO Data_Car_Buckets VALUES (?1, ?2, ?3)",
            rusqlite::params![100 + i * 3, i % 4, i64::from(i % 5 == 0)],
        )?;
    }
    let mut race = 0;
    for (tid, laps, n) in [
        (10, 3, 2),
        (10, 2, 2),
        (11, 1, 5),
        (11, 4, 1),
        (12, 5, 1),
        (13, 2, 3),
    ] {
        for _ in 0..n {
            race += 1;
            db.execute(
                "INSERT INTO AnthemEventRaces VALUES (?1, ?2, ?3)",
                rusqlite::params![race, tid, laps],
            )?;
        }
    }
    db.execute(
        "INSERT INTO AnthemOnlineEvents VALUES (1, 13, 6), (2, 14, NULL), (3, 15, 1)",
        [],
    )?;
    for (id, display, length, rev, cross) in [
        (10, "_&65546", 1200, 0, 0),
        (11, "_&7", 3000, 1, 1),
        (12, "", 0, 0, 0),
        (13, "literal", 50, 0, 1),
        (14, "_&99", 70, 1, 0),
    ] {
        db.execute(
            "INSERT INTO Tracks VALUES (?1, ?2, 'TRK', ?3, ?4, ?5, NULL)",
            rusqlite::params![id, display, length, rev, cross],
        )?;
    }
    for (id, cost) in [(1, 5.0), (2, 12.0), (3, 7.5)] {
        db.execute(
            "INSERT INTO Perks VALUES (?1, ?2, 0.5)",
            rusqlite::params![id, cost],
        )?;
    }
    db.execute(
        "INSERT INTO IEAutoShowCars VALUES (103, 1), (100, 2), (106, 3)",
        [],
    )?;
    for i in 0..300i64 {
        db.execute("INSERT INTO Livery_VinylsDecals VALUES (?1, 'p')", [i * 2])?;
    }
    for i in 0..120i64 {
        db.execute("INSERT INTO Livery_Decals VALUES (?1, 'f')", [i * 5])?;
    }
    for (e, table) in PART_TABLES.iter().enumerate() {
        db.execute_batch(&format!(
            "CREATE TABLE \"{table}\" ([Id] INTEGER PRIMARY KEY, [Price] INT, [Mass] REAL)"
        ))?;
        for k in 0..(e % 5) as i64 {
            db.execute(
                &format!("INSERT INTO \"{table}\" VALUES (?1, ?2, 1.0)"),
                rusqlite::params![k * 10 + 1, k * 1000],
            )?;
        }
    }
    db.execute_batch("COMMIT")?;
    Ok(())
}

/// Lays out a synthetic FH2 install's `Mount` folder at `root` (the folder holding the
/// executable, `--game-dir`); with `br`, also the pt-BR stringtable `br.zip`. Returns `root`.
pub fn install(root: &Path, cars: usize, br: bool) -> std::path::PathBuf {
    let mount = root.to_path_buf();
    let st = mount.join("media/stripped/stringtables");
    std::fs::create_dir_all(&st).expect("folders");
    std::fs::write(mount.join(fi_gamedata_build::EXECUTABLE), exe()).expect("exe");
    gamedb(&mount.join("media/stripped/gamedbRC.slt"), cars).expect("gamedb");
    let en = lsb2(&[(10, "Coast Road"), (7, "Long \"Way\"\u{e9}"), (99, "")]);
    std::fs::write(
        st.join("EN.zip"),
        zip(&[("Other.str", b"x"), ("Tracks.str", &en)], true),
    )
    .expect("EN.zip");
    if br {
        let pt = lsb2(&[(10, "Estrada da Costa"), (7, "Caminho \u{1F697}")]);
        std::fs::write(st.join("br.zip"), zip(&[("Tracks.str", &pt)], false)).expect("br.zip");
    }
    mount
}

/// The FH3 title id of an `AppxManifest.xml`.
pub const FH3_TITLE: &str = "4CE1DFAB";

/// Writes a synthetic FH3 game database at `path`: [`gamedb`]'s, its career races in FH3's
/// `CareerRaces` (no `AnthemEventRaces`), three more online events (track 10 over 3 laps twice,
/// track 12 over 2) and its track names as FH3's 64-bit references ([`fh3_ref`],
/// [`FH3_TRACK_KEYS`]); a file already at `path` is replaced.
pub fn fh3_gamedb(path: &Path, cars: usize) -> rusqlite::Result<()> {
    // Laid out again over an earlier one: a fresh file.
    let _ = std::fs::remove_file(path);
    gamedb(path, cars)?;
    let db = rusqlite::Connection::open(path)?;
    db.execute_batch(
        "ALTER TABLE AnthemEventRaces RENAME TO CareerRaces;
         INSERT INTO AnthemOnlineEvents VALUES (4, 10, 3), (5, 10, 3), (6, 12, 2);",
    )?;
    for (track, key) in FH3_TRACK_KEYS {
        db.execute(
            "UPDATE Tracks SET DisplayName = ?2 WHERE id = ?1",
            rusqlite::params![track, fh3_ref(key)],
        )?;
    }
    Ok(())
}

/// Lays out a synthetic FH3 `Mount` folder at `root`: the executable with FH3's (VC14)
/// initializer order, an `AppxManifest.xml` naming FH3's title, the game database
/// ([`fh3_gamedb`], 12 cars) and the English stringtable with a keyed `Tracks.str` (all the FH3
/// build reads). Returns `root`.
pub fn fh3_install(root: &Path) -> std::path::PathBuf {
    let st = root.join("media/stripped/stringtables");
    std::fs::create_dir_all(&st).expect("folders");
    fh3_gamedb(&root.join("media/stripped/gamedbRC.slt"), 12).expect("gamedb");
    let en = keyed(&[
        (FH3_TRACK_KEYS[0].1, "Synthetic Coast Circuit"),
        (FH3_TRACK_KEYS[1].1, "Synthetic Ridge Sprint"),
        (FH3_TRACK_KEYS[2].1, ""),
    ]);
    std::fs::write(
        st.join("EN.zip"),
        zip(&[("Other.str", b"x"), ("Tracks.str", &en)], true),
    )
    .expect("EN.zip");
    std::fs::write(
        root.join(fi_gamedata_build::EXECUTABLE),
        exe_with(Init::Vc14),
    )
    .expect("exe");
    std::fs::write(
        root.join("AppxManifest.xml"),
        format!(r#"<Identity/><x TitleId="{FH3_TITLE}"/>"#),
    )
    .expect("AppxManifest.xml");
    root.to_path_buf()
}

/// A synthetic FH3 catalog (`fh3/catalog.json`, the builder's shape) for game data folders written
/// by hand: three made-up cars (classes B, S1 and D), the six classes D to S2, two circuits the
/// Monthly Rivals rotation draws from ([`FH3_CIRCUITS`]), a route and a cross-country circuit.
pub fn fh3_catalog_json() -> String {
    let class =
        |id: i64, name: &str, max: i64| serde_json::json!({ "id": id, "name": name, "maxPi": max });
    let car = |id: i64, class: i64, pi: i64| {
        serde_json::json!({
            "id": id, "year": 2016, "makeId": 1, "make": "Synthetic", "model": format!("Model {id}"),
            "mediaName": format!("SYN_Model{id}_16"), "classId": class, "pi": pi,
            "topSpeedMps": 70.0, "baseCost": 50000,
        })
    };
    serde_json::json!({
        "source": { "file": "gamedbRC.slt", "sha256": "00" },
        "cars": [car(FH3_CARS[0], 2, 650), car(FH3_CARS[1], 4, 850), car(FH3_CARS[2], 0, 420)],
        "classes": [
            class(0, "D", 500), class(1, "C", 600), class(2, "B", 700),
            class(3, "A", 800), class(4, "S1", 900), class(5, "S2", 998),
        ],
        "buckets": [],
        "tracks": [
            { "id": FH3_CIRCUITS[0], "mediaName": "Synthetic", "lengthM": 4100, "reverse": false,
              "names": { "en": "Synthetic Bay Circuit", "pt-BR": "Circuito da Baía Sintética" },
              "circuitLaps": 3 },
            { "id": FH3_CIRCUITS[1], "mediaName": "Synthetic", "lengthM": 3900, "reverse": true,
              "names": { "en": "Synthetic Hill Circuit" }, "circuitLaps": 2 },
            { "id": FH3_ROUTE, "mediaName": "Synthetic", "lengthM": 9000, "reverse": false,
              "names": { "en": "Synthetic Coast Sprint" } },
            { "id": 5004, "mediaName": "Synthetic", "lengthM": 2500, "reverse": false,
              "names": { "en": "Synthetic Dirt Circuit" }, "circuitLaps": 3, "crossCountry": true },
        ],
        "perks": [],
        "starterCars": [],
    })
    .to_string()
}

/// The made-up cars of [`fh3_catalog_json`].
pub const FH3_CARS: [i64; 3] = [3001, 3002, 3003];
/// The made-up road circuits of [`fh3_catalog_json`] (the Monthly Rivals pool).
pub const FH3_CIRCUITS: [i64; 2] = [5001, 5002];
/// The made-up route of [`fh3_catalog_json`].
pub const FH3_ROUTE: i64 = 5003;

/// One record of a synthetic [`default_cache`].
#[derive(Clone, Debug, Default)]
pub struct Shipped {
    pub skill: i32,
    pub time_ratio: f32,
    pub temperament: f32,
    /// `(localSegmentId, trackId)`.
    pub segments: Vec<(i32, i32)>,
    pub curves: Vec<i32>,
    /// A `Segments` count written as is (beyond the capacity when above 200).
    pub segment_count: Option<u32>,
    /// `UserInfo.blockingMean` set to NaN.
    pub nan: bool,
    /// `wristbandLevel` (made up: [`shipped_wristband`] in [`shipped`]).
    pub wristband: u32,
}

/// The made-up gamertag prefix of a synthetic record (`ShippedTag<i>`): never served.
pub const SHIPPED_TAG: &str = "ShippedTag";
/// The made-up XUID of synthetic record `i` is this plus `i`: never served.
pub const SHIPPED_XUID: u64 = 0x0009_0000_5EED_0000;
/// The made-up `wristbandLevel` (a car value) of synthetic record `i` of [`shipped`]: as the game
/// ships them, every skill lists the same 25 distinct values, here `50_000 + 10_000 * k` for
/// `k = i / 5 % 25`.
pub fn shipped_wristband(i: usize) -> u32 {
    50_000 + 10_000 * (i / 5 % 25) as u32
}

/// `n` records as the game ships them: skill `i % 5`, `wristbandLevel`
/// [`shipped_wristband`]`(i)`, no segment, no curve.
pub fn shipped(n: usize) -> Vec<Shipped> {
    (0..n)
        .map(|i| Shipped {
            skill: (i % 5) as i32,
            time_ratio: i as f32 / 1000.0,
            temperament: 0.5,
            wristband: shipped_wristband(i),
            ..Shipped::default()
        })
        .collect()
}

/// A DefaultCache.bin of `records`: version 4, a count, then each record (9,808 bytes, the
/// native DrivatarRacingInfo layout of the schema) and 8 trailing bytes. Names, XUIDs and ids
/// are filled with made-up values a reader must never pass on.
pub fn default_cache(records: &[Shipped]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend(4u32.to_le_bytes());
    out.extend((records.len() as u32).to_le_bytes());
    for (i, r) in records.iter().enumerate() {
        let mut b = vec![0u8; 9816];
        let put = |b: &mut Vec<u8>, at: usize, bytes: &[u8]| {
            b[at..at + bytes.len()].copy_from_slice(bytes)
        };
        let name: Vec<u8> = format!("{SHIPPED_TAG}{i}")
            .encode_utf16()
            .take(15)
            .flat_map(u16::to_le_bytes)
            .collect();
        put(&mut b, 0, &name);
        put(&mut b, 40, &(SHIPPED_XUID + i as u64).to_le_bytes());
        put(&mut b, 48, &(-1i32).to_le_bytes());
        put(&mut b, 56, &(-1i64).to_le_bytes());
        put(&mut b, 64, &(-1i64).to_le_bytes());
        let count = r.segment_count.unwrap_or(r.segments.len() as u32);
        put(&mut b, 76, &count.to_le_bytes());
        for slot in 0..200 {
            put(&mut b, 80 + slot * 44 + 36, &(-1i32).to_le_bytes());
        }
        for (j, (local, track)) in r.segments.iter().enumerate() {
            let at = 80 + j * 44;
            put(&mut b, at, &1.25f32.to_le_bytes());
            put(&mut b, at + 36, &local.to_le_bytes());
            put(&mut b, at + 40, &track.to_le_bytes());
        }
        put(&mut b, 8880, &(r.curves.len() as u32).to_le_bytes());
        for (j, c) in r.curves.iter().enumerate() {
            let at = 8884 + j * 40;
            put(&mut b, at + 8, &3.0f32.to_le_bytes());
            put(&mut b, at + 36, &c.to_le_bytes());
        }
        put(&mut b, 9684, &r.time_ratio.to_le_bytes());
        let blocking = if r.nan { f32::NAN } else { 0.0 };
        put(&mut b, 9684 + 36, &blocking.to_le_bytes());
        put(&mut b, 9684 + 52, &r.temperament.to_le_bytes());
        put(&mut b, 9800, &r.skill.to_le_bytes());
        put(&mut b, 9804, &r.wristband.to_le_bytes());
        out.extend(b);
    }
    out
}

/// Writes a [`default_cache`] of `records` into the install at `mount`.
pub fn put_default_cache(mount: &Path, records: &[Shipped]) {
    let dir = mount.join("media/drivatarglobalcache");
    std::fs::create_dir_all(&dir).expect("folder");
    std::fs::write(dir.join("DefaultCache.bin"), default_cache(records)).expect("DefaultCache.bin");
}

/// The install's own pt-BR stringtable (bare `--pt-br`).
pub fn br_zip(mount: &Path) -> std::path::PathBuf {
    mount.join("media/stripped/stringtables/br.zip")
}

/// `tools/gamedata/build.py` of the pinned server.
pub fn build_py() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../gamedata/tools/build.py")
}

/// Runs `build.py --out <out> --fh2 <mount> [--pt-br <zip>] [--packs <packs>]` with `python`
/// (one with pefile); panics when it fails.
pub fn run_python(
    python: &str,
    mount: &Path,
    out: &Path,
    pt_br: Option<&Path>,
    packs: Option<&Path>,
) {
    let mut cmd = std::process::Command::new(python);
    cmd.arg("-I")
        .arg(build_py())
        .arg("--out")
        .arg(out)
        .arg("--fh2")
        .arg(mount);
    if let Some(zip) = pt_br {
        cmd.arg("--pt-br").arg(zip);
    }
    if let Some(p) = packs {
        cmd.arg("--packs").arg(p);
    }
    let status = cmd.status().expect("python runs");
    assert!(status.success(), "build.py failed");
}

/// Every file under `root` but dot files, relative and sorted, with its bytes.
pub fn tree(root: &Path) -> Vec<(String, Vec<u8>)> {
    fn walk(root: &Path, dir: &Path, out: &mut Vec<(String, Vec<u8>)>) {
        for e in std::fs::read_dir(dir).expect("readable") {
            let e = e.expect("entry");
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') {
                continue;
            }
            let p = e.path();
            if p.is_dir() {
                walk(root, &p, out);
            } else {
                let rel = p
                    .strip_prefix(root)
                    .expect("inside")
                    .to_string_lossy()
                    .replace('\\', "/");
                out.push((rel, std::fs::read(&p).expect("readable")));
            }
        }
    }
    let mut out = Vec::new();
    walk(root, root, &mut out);
    out.sort();
    out
}

/// Asserts two trees are byte-for-byte equal, naming the first differing file.
pub fn assert_same_tree(python: &Path, rust: &Path) -> usize {
    let b = tree(rust);
    let a = tree(python);
    let names = |t: &[(String, Vec<u8>)]| t.iter().map(|(n, _)| n.clone()).collect::<Vec<_>>();
    assert_eq!(names(&a), names(&b), "the two trees list different files");
    for ((n, x), (_, y)) in a.iter().zip(&b) {
        assert!(x == y, "{n} differs between Python and Rust");
    }
    a.len()
}

fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().expect("parent")).expect("folders");
    std::fs::write(path, text).expect("written");
}

/// Synthetic car packs under `dir` (as the launcher copies them: one folder per pack):
/// - `a`: ZephyrSkies-like: an fm6 id, no `games` (an FH2 mod): origin FM6; its database in `db/`;
/// - `b`: `games: ["fh2"]`, an id with no fm5/fm6 marker (origin ""), a numeric version;
/// - `commons`: no `games`, makes only (its makes count);
/// - `nogame`: an fm5 id and `game: "FM6"`: the id gives the origin (FM5), `game` is ignored;
/// - `other`: `games: ["fm5"]` (skipped whole, one warning; its car would collide);
/// - `several`: `games: ["fm5", "fm6"]` (skipped whole, one warning);
/// - `not-a-pack`: no mod.json.
pub fn packs(dir: &Path) {
    write(
        &dir.join("a/mod.json"),
        r#"{"id": "zs-fm6-a", "version": "1.0.5", "database": "db/d.json"}"#,
    );
    write(
        &dir.join("a/db/d.json"),
        r#"{"tables": {"Data_Car": {"insert": [
             {"Id": 9001, "Year": 1969, "MakeID": 900, "DisplayName": "_&2", "MediaName": "T_One", "ClassID": 3, "PerformanceIndex": 0.6125, "TopSpeed-mph": 155.3, "BaseCost": 25000.9},
             {"Id": 9000, "Year": 2001.0, "MakeID": 2, "DisplayName": "_&3", "MediaName": "T_Two", "ClassID": 7, "PerformanceIndex": 0.5, "TopSpeed-mph": 0, "BaseCost": 1},
             {"Id": 9002, "Year": 1990, "MakeID": 900, "DisplayName": "_&2", "MediaName": "T_Three", "ClassID": 2, "PerformanceIndex": 1, "BaseCost": 3}]}}}"#,
    );
    write(
        &dir.join("a/strings.json"),
        "{\"languages\": {\"EN\": {\"Data_Car\": {\"2\": \"One\", \"3\": \"Tw\u{f6}\\n\u{1F697}\"}}}}",
    );
    write(
        &dir.join("b/mod.json"),
        r#"{"id": "custom-other", "games": ["fh2"], "version": 2}"#,
    );
    write(
        &dir.join("b/database.json"),
        r#"{"tables": {"Data_Car": {"insert": [{"Id": 9100, "Year": 2015, "MakeID": 900, "DisplayName": "_&1", "MediaName": "T_Six", "ClassID": 6, "PerformanceIndex": 0.9995, "TopSpeed-mph": 1e-7, "BaseCost": 100}]}}}"#,
    );
    write(
        &dir.join("b/strings.json"),
        r#"{"languages": {"EN": {"Data_Car": {"1": "Six"}}}}"#,
    );
    write(
        &dir.join("commons/mod.json"),
        r#"{"id": "commons", "version": "1.0.0"}"#,
    );
    write(
        &dir.join("commons/database.json"),
        r#"{"tables": {"List_CarMake": {"insert": [{"ID": 900, "DisplayName": "_&65536001"}]}}}"#,
    );
    write(
        &dir.join("commons/strings.json"),
        "{\"languages\": {\"EN\": {\"List_CarMake\": {\"1\": \"M\u{e4}ke \\\"q\\\"\"}}}}",
    );
    write(
        &dir.join("nogame/mod.json"),
        r#"{"id": "fm5-nogame", "game": "FM6", "version": "1.0.0"}"#,
    );
    write(
        &dir.join("nogame/database.json"),
        r#"{"tables": {"Data_Car": {"insert": [{"Id": 9200, "Year": 2015, "MakeID": 900, "DisplayName": "_&1", "MediaName": "T_N", "ClassID": 6, "PerformanceIndex": 0.5, "BaseCost": 100}]}}}"#,
    );
    write(
        &dir.join("nogame/strings.json"),
        r#"{"languages": {"EN": {"Data_Car": {"1": "N"}}}}"#,
    );
    write(
        &dir.join("other/mod.json"),
        r#"{"id": "fm5-other", "game": "FM5", "games": ["fm5"], "version": "1"}"#,
    );
    write(
        &dir.join("other/database.json"),
        r#"{"tables": {"Data_Car": {"insert": [{"Id": 9001, "Year": 2015, "MakeID": 900, "DisplayName": "_&1", "MediaName": "T_O", "ClassID": 6, "PerformanceIndex": 0.5, "BaseCost": 100}]}}}"#,
    );
    write(
        &dir.join("several/mod.json"),
        r#"{"id": "several", "games": ["fm5", "fm6"], "version": "1"}"#,
    );
    write(
        &dir.join("several/database.json"),
        r#"{"tables": {"Data_Car": {"insert": [{"Id": 9001, "Year": 2015, "MakeID": 900, "DisplayName": "_&1", "MediaName": "T_S", "ClassID": 6, "PerformanceIndex": 0.5, "BaseCost": 100}]}}}"#,
    );
    std::fs::create_dir_all(dir.join("not-a-pack")).expect("folder");
}
