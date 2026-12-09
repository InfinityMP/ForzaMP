//! FH2's built-in drivatars (OD-254 built-in drivatars, 2026-11-24): the models of the game's own
//! offline AI, `media/drivatarglobalcache/DefaultCache.bin`, written as the local table
//! [`TABLE`] so the server can fill race grids and the free-roam cache when few players' drivatars
//! exist. Only the **model** and its two levels are read (`Segments`, `Curves`, `UserInfo`,
//! `UserSkillLevel`, `wristbandLevel`: the game turns the last into the level on the name tag
//! itself, so a built-in keeps it): the records' gamertags, XUIDs and ids are never read, so none
//! of them reaches the table. The table is game-derived: it exists only in the operator's game data folder, never
//! in the published `server/gamedata/` tree.
//!
//! The file is a `u32` version ([`VERSION`]), a `u32` count, then `count` native
//! `DrivatarRacingInfo` records ([`RECORD`] bytes, little-endian) of [`STRIDE`] bytes each. The
//! offsets below are the schema's (`fh2/xtsw-schema.json` `types`); the two array element counts
//! ([`SEGMENT_COUNT`], [`CURVE_COUNT`]) are the executable's field descriptors' count offsets.

use crate::pyjson::{Style, Value, dumps};

/// The table's name in the game data folder.
pub const TABLE: &str = "fh2/drivatars-builtin.json";
/// The cache file, relative to the install's Mount folder.
pub const SOURCE: &str = "media/drivatarglobalcache/DefaultCache.bin";
/// The only cache version read.
pub const VERSION: u32 = 4;
/// The largest cache file read.
pub const MAX_FILE: u64 = 16 << 20;
/// The most records read.
pub const MAX_RECORDS: usize = 1024;
/// A native `DrivatarRacingInfo`.
pub const RECORD: usize = 9808;
/// A record and its 8 trailing bytes.
pub const STRIDE: usize = 9816;
/// `Segments`: the first SegmentInfo.
pub const SEGMENTS: usize = 80;
/// `Segments`' element count (u32).
pub const SEGMENT_COUNT: usize = 76;
/// `Segments`' capacity.
pub const MAX_SEGMENTS: usize = 200;
/// A native SegmentInfo.
pub const SEGMENT: usize = 44;
/// `Curves`: the first CurveInfo.
pub const CURVES: usize = 8884;
/// `Curves`' element count (u32).
pub const CURVE_COUNT: usize = 8880;
/// `Curves`' capacity.
pub const MAX_CURVES: usize = 20;
/// A native CurveInfo.
pub const CURVE: usize = 40;
/// `UserInfo` (DrivatarInfo).
pub const USER_INFO: usize = 9684;
/// `UserSkillLevel` (i32).
pub const SKILL: usize = 9800;
/// `wristbandLevel` (u32, a car value the game shows as a level: 25 distinct ones, each skill
/// listing every one).
pub const WRISTBAND: usize = 9804;

/// BaseDrivatarInfo's f32 fields, in order (36 bytes).
pub const BASE_FIELDS: [&str; 9] = [
    "timeRatioMean",
    "timeRatioVariance",
    "timeRatioTime",
    "cornerCuttingMean",
    "cornerCuttingTime",
    "goingWideMean",
    "goingWideTime",
    "goingOffMean",
    "goingOffTime",
];

/// DrivatarInfo's f32 fields after its `base`, in order (80 bytes).
pub const INFO_FIELDS: [&str; 20] = [
    "blockingMean",
    "blockingTime",
    "sideswipeMean",
    "sideswipeTime",
    "temperamentMean",
    "temperamentTime",
    "lastUpdateTime",
    "lineSelectorRelativeSpeed",
    "lineSelectorTimeToCollision",
    "lineSelectorDistanceToCollision",
    "lineSelectorDistanceToGrass",
    "lineSelectorOutOfBounds",
    "lineSelectorOffTrack",
    "lineSelectorCar",
    "lineSelectorOffLine",
    "lineSelectorOutsidePass",
    "lineSelectorChangePassSides",
    "racingLineOffsetMean",
    "racingLineOffsetVariance",
    "racingLineOffsetTime",
];

fn u32_at(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

fn i32_at(b: &[u8], at: usize) -> i32 {
    i32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

fn f32_at(b: &[u8], at: usize) -> Option<Value> {
    let x = f32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]]);
    x.is_finite().then(|| Value::Float(f64::from(x)))
}

fn numbers(b: &[u8], at: usize, fields: &[&str]) -> Option<Vec<(String, Value)>> {
    fields
        .iter()
        .enumerate()
        .map(|(i, k)| Some(((*k).to_owned(), f32_at(b, at + 4 * i)?)))
        .collect()
}

fn base(b: &[u8], at: usize) -> Option<Value> {
    Some(Value::Dict(numbers(b, at, &BASE_FIELDS)?))
}

/// One record's model, or `None` when a count is beyond its capacity or a number is not finite.
fn model(r: &[u8]) -> Option<Value> {
    let segments = usize::try_from(u32_at(r, SEGMENT_COUNT)).ok()?;
    let curves = usize::try_from(u32_at(r, CURVE_COUNT)).ok()?;
    if segments > MAX_SEGMENTS || curves > MAX_CURVES {
        return None;
    }
    let mut info = vec![("base".to_owned(), base(r, USER_INFO)?)];
    info.extend(numbers(r, USER_INFO + 36, &INFO_FIELDS)?);
    let curve_list = (0..curves)
        .map(|i| {
            let at = CURVES + i * CURVE;
            Some(Value::dict([
                ("base", base(r, at)?),
                ("curveTypeId", Value::Int(i32_at(r, at + 36).into())),
            ]))
        })
        .collect::<Option<Vec<_>>>()?;
    let segment_list = (0..segments)
        .map(|i| {
            let at = SEGMENTS + i * SEGMENT;
            Some(Value::dict([
                ("base", base(r, at)?),
                ("localSegmentId", Value::Int(i32_at(r, at + 36).into())),
                ("trackId", Value::Int(i32_at(r, at + 40).into())),
            ]))
        })
        .collect::<Option<Vec<_>>>()?;
    Some(Value::dict([
        ("skill", Value::Int(i32_at(r, SKILL).into())),
        ("wristbandLevel", Value::Int(u32_at(r, WRISTBAND).into())),
        ("info", Value::Dict(info)),
        ("curveTypes", Value::List(curve_list)),
        ("segmentInformation", Value::List(segment_list)),
    ]))
}

/// What [`table`] read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Table {
    /// The table's text (one line of JSON and a newline).
    pub json: String,
    /// The records written.
    pub written: usize,
    /// The records left out (a count beyond capacity or a number that is not finite).
    pub skipped: usize,
}

/// The table of a DefaultCache.bin: `{"version", "drivatars": [{"skill", "wristbandLevel",
/// "info", "curveTypes", "segmentInformation"}, ...]}` in record order, names and ids never read. `Err` when
/// the file is not a version-[`VERSION`] cache of whole records.
pub fn table(cache: &[u8]) -> Result<Table, String> {
    if cache.len() < 8 {
        return Err("is shorter than its header".into());
    }
    let version = u32_at(cache, 0);
    if version != VERSION {
        return Err(format!("is version {version}, not {VERSION}"));
    }
    let count = usize::try_from(u32_at(cache, 4)).unwrap_or(usize::MAX);
    if count > MAX_RECORDS {
        return Err(format!("lists more than {MAX_RECORDS} drivatars"));
    }
    // The last record may come without its trailing bytes.
    let need = match count {
        0 => 8,
        n => 8 + (n - 1) * STRIDE + RECORD,
    };
    if cache.len() < need {
        return Err(format!("holds fewer bytes than its {count} drivatars"));
    }
    let mut list = Vec::with_capacity(count);
    for i in 0..count {
        let at = 8 + i * STRIDE;
        if let Some(m) = model(&cache[at..at + RECORD]) {
            list.push(m);
        }
    }
    let written = list.len();
    let v = Value::dict([
        ("version", Value::Int(version.into())),
        ("drivatars", Value::List(list)),
    ]);
    Ok(Table {
        json: dumps(&v, Style::COMPACT) + "\n",
        written,
        skipped: count - written,
    })
}
