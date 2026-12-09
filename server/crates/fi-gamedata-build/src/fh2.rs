//! `extract_fh2.py`: the FH2 catalog, the parts shop's prices and the livery shape ids, from the
//! install's `gamedbRC.slt` and the `Tracks.str` table of its stringtable zips.

use crate::pyjson::{Style, Value, dumps, round_int, round_to};
use crate::sqlite::{Db, Row, Val};
use std::cmp::Ordering;
use std::collections::HashMap;

/// `split_words`: 'AstonMartin' -> 'Aston Martin', 'SupraRZ' -> 'Supra RZ', 'Dino246' -> 'Dino 246'.
pub fn split_words(text: &str) -> String {
    let c: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len() + 4);
    for i in 0..c.len() {
        if i > 0 && c[i] != ' ' && c[i - 1] != ' ' {
            let (cur, prev) = (c[i], c[i - 1]);
            let nxt = c.get(i + 1).copied();
            let upper = cur.is_uppercase();
            if (upper && prev.is_lowercase())
                || (upper && prev.is_uppercase() && nxt.is_some_and(char::is_lowercase))
                || (is_digit(cur) && prev.is_alphabetic())
                || (cur.is_alphabetic() && is_digit(prev) && upper)
            {
                out.push(' ');
            }
        }
        out.push(c[i]);
    }
    out
}

/// `str.isdigit` of one character: exact for ASCII (the game's names); a non-ASCII numeric
/// character counts too (Python's rule differs only for a few: fractions, letter numerals).
fn is_digit(c: char) -> bool {
    c.is_ascii_digit() || (!c.is_ascii() && c.is_numeric())
}

/// `model_from_media`: 'TOY_SupraRZ_98' -> 'Supra RZ'.
pub fn model_from_media(media: &str) -> String {
    let mut parts: Vec<&str> = media.split('_').collect();
    if parts.len() > 1 {
        parts.remove(0);
    }
    if parts.len() > 1
        && let Some(last) = parts.last()
        && last.chars().count() <= 2
        && !last.is_empty()
        && last.chars().all(is_digit)
    {
        parts.pop();
    }
    split_words(&parts.join(" "))
}

/// Most UTF-16 units one text of a `.str` table holds before its NUL.
pub const MAX_TEXT_UNITS: usize = 4096;

/// Most bytes one `.str` table may cost to read: every text scanned (twice its units, its NUL
/// included) once per distinct offset, plus each entry's own copy and [`ENTRY_COST`].
pub const MAX_TABLE_COST: usize = 16 << 20;

/// What each entry of a `.str` table costs besides its text (its key and map slot).
pub const ENTRY_COST: usize = 32;

/// The texts of a `.str` table read under [`MAX_TABLE_COST`]: each offset decoded once.
struct Texts<'t> {
    table: &'t [u8],
    start: usize,
    unit: usize,
    seen: HashMap<usize, String>,
    cost: usize,
}

impl<'t> Texts<'t> {
    fn new(table: &'t [u8], start: usize, unit: usize) -> Texts<'t> {
        Texts {
            table,
            start,
            unit,
            seen: HashMap::new(),
            cost: 0,
        }
    }

    fn charge(&mut self, bytes: usize) -> Result<(), String> {
        self.cost = self.cost.saturating_add(bytes);
        if self.cost > MAX_TABLE_COST {
            return Err(format!(
                "costs more than {MAX_TABLE_COST} bytes to read (too many or too long texts)"
            ));
        }
        Ok(())
    }

    /// The NUL-terminated UTF-16 text at `offset` (in units of `unit` bytes from the texts'
    /// start); an offset past the table or a text without its NUL within [`MAX_TEXT_UNITS`] is
    /// an error.
    fn at(&mut self, offset: usize) -> Result<String, String> {
        let at = offset
            .checked_mul(self.unit)
            .and_then(|o| o.checked_add(self.start))
            .filter(|a| *a < self.table.len())
            .ok_or_else(|| "has a text past its end".to_owned())?;
        if let Some(text) = self.seen.get(&at) {
            let text = text.clone();
            self.charge(ENTRY_COST + text.len())?;
            return Ok(text);
        }
        let mut units = Vec::new();
        let mut i = at;
        loop {
            let Some(b) = self.table.get(i..i + 2) else {
                return Err("has a text without its terminating NUL".into());
            };
            let u = u16::from_le_bytes([b[0], b[1]]);
            if u == 0 {
                break;
            }
            if units.len() == MAX_TEXT_UNITS {
                return Err(format!("has a text longer than {MAX_TEXT_UNITS} units"));
            }
            units.push(u);
            i += 2;
        }
        self.charge(2 * (units.len() + 1))?;
        let text: String = char::decode_utf16(units)
            .map(|r| r.unwrap_or(char::REPLACEMENT_CHARACTER))
            .collect();
        self.charge(ENTRY_COST + text.len())?;
        self.seen.insert(at, text.clone());
        Ok(text)
    }
}

/// The strings of an LSB2 `.str` table by key (`lsb2`): its count at 0x28, `(u16 key, u32
/// offset in units)` entries from 0x2C, six bytes, then the NUL-terminated UTF-16 texts. A
/// truncated table, a text past its end or without its NUL, one longer than [`MAX_TEXT_UNITS`]
/// or a table costing more than [`MAX_TABLE_COST`] to read is an error.
pub fn lsb2(table: &[u8]) -> Result<HashMap<u16, String>, String> {
    if !table.starts_with(b"LSB2") || table.len() < 0x2C {
        return Err("is not an LSB2 table".into());
    }
    let count = u32::from_le_bytes([table[0x28], table[0x29], table[0x2A], table[0x2B]]) as usize;
    let texts = count
        .checked_mul(6)
        .and_then(|n| n.checked_add(0x2C + 6))
        .filter(|t| *t <= table.len())
        .ok_or_else(|| "has entries past its end".to_owned())?;
    let mut reader = Texts::new(table, texts, 2);
    let mut out = HashMap::new();
    for i in 0..count {
        let e = 0x2C + 6 * i;
        let key = u16::from_le_bytes([table[e], table[e + 1]]);
        let offset =
            u32::from_le_bytes([table[e + 2], table[e + 3], table[e + 4], table[e + 5]]) as usize;
        out.insert(key, reader.at(offset)?);
    }
    Ok(out)
}

/// `str_key`: the low 16 bits of a `_&<digits>` reference.
pub fn str_key(reference: &str) -> Option<u16> {
    ref_key(reference).map(|k| k as u16)
}

/// The low 32 bits of a `_&<digits>` reference (the number taken modulo 2^32).
pub fn ref_key(reference: &str) -> Option<u32> {
    let digits = reference.strip_prefix("_&")?;
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let mut v: u32 = 0;
    for b in digits.bytes() {
        v = v.wrapping_mul(10).wrapping_add(u32::from(b - b'0'));
    }
    Some(v)
}

/// The version word that opens a keyed `.str` table ([`keyed`]).
pub const KEYED_VERSION: u32 = 0x0002_0300;

/// The strings of a keyed `.str` table by key: the version word ([`KEYED_VERSION`]), the count at
/// 0x14, then `(u32 key, u32 byte offset)` entries from 0x18 and the NUL-terminated UTF-16 texts
/// after them. The same errors as [`lsb2`].
pub fn keyed(table: &[u8]) -> Result<HashMap<u32, String>, String> {
    let word = |at: usize| {
        table
            .get(at..at + 4)
            .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    };
    if word(0) != Some(KEYED_VERSION) {
        return Err("is not a keyed table".into());
    }
    let count = word(0x14).ok_or("is truncated")? as usize;
    let texts = count
        .checked_mul(8)
        .and_then(|n| n.checked_add(0x18))
        .filter(|end| *end <= table.len())
        .ok_or_else(|| "has entries past its end".to_owned())?;
    let mut reader = Texts::new(table, texts, 1);
    let mut out = HashMap::new();
    for i in 0..count {
        let (Some(key), Some(offset)) = (word(0x18 + 8 * i), word(0x1C + 8 * i)) else {
            return Err("has entries past its end".into());
        };
        out.insert(key, reader.at(offset as usize)?);
    }
    Ok(out)
}

/// One language's `Tracks.str`: an LSB2 table (16-bit keys: a reference's low 16 bits, [`lsb2`])
/// or a keyed one (32-bit keys: its low 32 bits, [`keyed`]). The table's own first bytes decide.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Strings {
    wide: bool,
    texts: HashMap<u32, String>,
}

impl Strings {
    /// The strings of a `.str` table in either format; an error for another format or a table
    /// [`lsb2`] or [`keyed`] refuses.
    pub fn parse(table: &[u8]) -> Result<Strings, String> {
        if table.starts_with(b"LSB2") {
            let texts = lsb2(table)?
                .into_iter()
                .map(|(k, v)| (u32::from(k), v))
                .collect();
            return Ok(Strings { wide: false, texts });
        }
        Ok(Strings {
            wide: true,
            texts: keyed(table)?,
        })
    }

    /// The text a `_&<digits>` reference names.
    pub fn get(&self, reference: &str) -> Option<&String> {
        let key = ref_key(reference)?;
        let key = if self.wide { key } else { key & 0xFFFF };
        self.texts.get(&key)
    }
}

/// A key equal for values Python's dict holds equal (`3 == 3.0`).
fn key(v: &Val) -> String {
    match v {
        Val::Null => "n".into(),
        Val::Int(i) => format!("i{i}"),
        Val::Real(f) if f.fract() == 0.0 && f.abs() < 9.0e18 => format!("i{}", *f as i64),
        Val::Real(f) => format!("r{}", f.to_bits()),
        Val::Text(s) => format!("t{s}"),
        Val::Blob(b) => format!("b{}", crate::hex(b)),
    }
}

/// A database value as JSON.
fn json(v: &Val, what: &str) -> Result<Value, String> {
    Ok(match v {
        Val::Null => Value::Null,
        Val::Int(i) => Value::Int(i128::from(*i)),
        Val::Real(f) if f.is_finite() => Value::Float(*f),
        Val::Real(_) => return Err(format!("{what} is not a finite number")),
        Val::Text(s) => Value::Str(s.clone()),
        Val::Blob(_) => return Err(format!("{what} is a BLOB")),
    })
}

fn text<'v>(v: &'v Val, what: &str) -> Result<&'v str, String> {
    match v {
        Val::Text(s) => Ok(s),
        _ => Err(format!("{what} is not text")),
    }
}

/// Python's `int(x)` of a number.
fn int(v: &Val, what: &str) -> Result<Value, String> {
    match v {
        Val::Int(i) => Ok(Value::Int(i128::from(*i))),
        Val::Real(f) if f.is_finite() => Ok(Value::Int(f.trunc() as i128)),
        _ => Err(format!("{what} is not a number")),
    }
}

/// `int(round(x * 1000))`.
pub fn pi_of(v: &Val, what: &str) -> Result<Value, String> {
    match v {
        Val::Int(i) => Ok(Value::Int(i128::from(*i) * 1000)),
        Val::Real(f) => round_int(f * 1000.0)
            .map(Value::Int)
            .ok_or_else(|| format!("{what} is out of range")),
        _ => Err(format!("{what} is not a number")),
    }
}

/// `round((mph or 0.0) * 0.44704, 3)`.
pub fn mps_of(mph: Option<f64>) -> Value {
    Value::Float(round_to(mph.unwrap_or(0.0) * 0.44704, 3))
}

fn mph(v: &Val, what: &str) -> Result<Option<f64>, String> {
    if !v.truthy() {
        return Ok(None);
    }
    v.num()
        .map(Some)
        .ok_or_else(|| format!("{what} is not a number"))
}

fn sorted(mut rows: Vec<Row>, by: &[(usize, bool)]) -> Vec<Row> {
    rows.sort_by(|a, b| {
        for &(i, desc) in by {
            let o = a[i].cmp_sql(&b[i]);
            let o = if desc { o.reverse() } else { o };
            if o != Ordering::Equal {
                return o;
            }
        }
        Ordering::Equal
    });
    rows
}

fn source(digest: &str) -> Value {
    Value::dict([
        ("file", Value::str("gamedbRC.slt")),
        ("sha256", Value::str(digest)),
    ])
}

/// `extract_fh2.py <slt> <EN.zip> [<pt-BR zip>]`: the catalog JSON of a Horizon game's database.
/// `names` are the `Tracks.str` tables by language (`en`, then `pt-BR`); `circuits` the tables
/// of races (`TrackId`, `NumLaps`) a circuit's lap count is read from, the last one winning
/// ([`crate::Game::circuit_tables`]).
pub fn catalog(
    db: &Db,
    digest: &str,
    names: &[(&str, Strings)],
    circuits: &[&str],
) -> Result<String, String> {
    let mut makes: HashMap<String, String> = HashMap::new();
    for r in db.select("List_CarMake", &["ID", "IconPathBase"])? {
        makes.insert(
            key(&r[0]),
            split_words(text(&r[1], "List_CarMake.IconPathBase")?),
        );
    }
    let rows = db.select(
        "Data_Car",
        &[
            "Id",
            "Year",
            "MakeID",
            "MediaName",
            "ClassID",
            "PerformanceIndex",
            "TopSpeed-mph",
            "BaseCost",
        ],
    )?;
    let mut cars = Vec::new();
    for r in sorted(rows, &[(0, false)]) {
        let media = text(&r[3], "Data_Car.MediaName")?;
        cars.push(Value::dict([
            ("id", json(&r[0], "Data_Car.Id")?),
            ("year", json(&r[1], "Data_Car.Year")?),
            ("makeId", json(&r[2], "Data_Car.MakeID")?),
            (
                "make",
                Value::str(makes.get(&key(&r[2])).cloned().unwrap_or_default()),
            ),
            ("model", Value::str(model_from_media(media))),
            ("mediaName", Value::str(media)),
            ("classId", json(&r[4], "Data_Car.ClassID")?),
            ("pi", pi_of(&r[5], "Data_Car.PerformanceIndex")?),
            ("topSpeedMps", mps_of(mph(&r[6], "Data_Car.TopSpeed-mph")?)),
            ("baseCost", int(&r[7], "Data_Car.BaseCost")?),
        ]));
    }
    let mut classes = Vec::new();
    let rows = db.select(
        "CarClasses",
        &["Id", "BadgeTexturePathPrefix", "MaxDisplayPerformanceIndex"],
    )?;
    for r in sorted(rows, &[(0, false)]) {
        classes.push(Value::dict([
            ("id", json(&r[0], "CarClasses.Id")?),
            (
                "name",
                Value::str(
                    text(&r[1], "CarClasses.BadgeTexturePathPrefix")?.replacen("CLASS_", "", 1),
                ),
            ),
            (
                "maxPi",
                json(&r[2], "CarClasses.MaxDisplayPerformanceIndex")?,
            ),
        ]));
    }
    let mut buckets = Vec::new();
    let rows = db.select("Data_Car_Buckets", &["CarId", "CarBucket", "BucketHero"])?;
    for r in sorted(rows, &[(1, false), (2, true), (0, false)]) {
        buckets.push(Value::dict([
            ("carId", json(&r[0], "Data_Car_Buckets.CarId")?),
            ("bucket", json(&r[1], "Data_Car_Buckets.CarBucket")?),
            ("hero", Value::Bool(r[2].truthy())),
        ]));
    }
    // Circuits: per track, the lap count (> 1) most of its rows use, ties to the larger count of
    // laps; the later table's over the earlier's (`ORDER BY TrackId, COUNT(*), NumLaps`, last wins).
    let mut circuit_laps: HashMap<String, Val> = HashMap::new();
    for &table in circuits {
        let mut groups: Vec<(Val, Val, usize)> = Vec::new();
        for r in db.select(table, &["TrackId", "NumLaps"])? {
            if matches!(r[1], Val::Null) || r[1].cmp_sql(&Val::Int(1)) != Ordering::Greater {
                continue;
            }
            match groups.iter_mut().find(|g| {
                g.0.cmp_sql(&r[0]) == Ordering::Equal && g.1.cmp_sql(&r[1]) == Ordering::Equal
            }) {
                Some(g) => g.2 += 1,
                None => groups.push((r[0].clone(), r[1].clone(), 1)),
            }
        }
        groups.sort_by(|a, b| {
            a.0.cmp_sql(&b.0)
                .then(a.2.cmp(&b.2))
                .then(a.1.cmp_sql(&b.1))
        });
        for (tid, laps, _) in groups {
            circuit_laps.insert(key(&tid), laps);
        }
    }
    let mut tracks = Vec::new();
    let rows = db.select(
        "Tracks",
        &[
            "id",
            "MediaName",
            "Length",
            "IsReverse",
            "DisplayName",
            "UseCrossCountryAI",
        ],
    )?;
    for r in sorted(rows, &[(0, false)]) {
        let reference = match &r[4] {
            v if !v.truthy() => None,
            v => Some(text(v, "Tracks.DisplayName")?),
        };
        let mut track = vec![
            ("id".to_string(), json(&r[0], "Tracks.id")?),
            ("mediaName".into(), json(&r[1], "Tracks.MediaName")?),
            ("lengthM".into(), json(&r[2], "Tracks.Length")?),
            ("reverse".into(), Value::Bool(r[3].truthy())),
        ];
        let mut langs = Vec::new();
        for (lang, table) in names {
            if let Some(k) = reference
                && let Some(name) = table.get(k)
                && !name.is_empty()
            {
                langs.push(((*lang).to_string(), Value::str(name.clone())));
            }
        }
        track.push(("names".into(), Value::Dict(langs)));
        if let Some(laps) = circuit_laps.get(&key(&r[0])) {
            track.push(("circuitLaps".into(), json(laps, "NumLaps")?));
        }
        if r[5].truthy() {
            track.push(("crossCountry".into(), Value::Bool(true)));
        }
        tracks.push(Value::Dict(track));
    }
    let mut perks = Vec::new();
    for r in sorted(db.select("Perks", &["Id", "Cost"])?, &[(0, false)]) {
        perks.push(Value::dict([
            ("id", json(&r[0], "Perks.Id")?),
            ("cost", int(&r[1], "Perks.Cost")?),
        ]));
    }
    let mut starters: Vec<Val> = Vec::new();
    for r in sorted(db.select("IEAutoShowCars", &["CarId"])?, &[(0, false)]) {
        if starters
            .last()
            .is_none_or(|l| l.cmp_sql(&r[0]) != Ordering::Equal)
        {
            starters.push(r[0].clone());
        }
    }
    let starters = starters
        .iter()
        .map(|v| json(v, "IEAutoShowCars.CarId"))
        .collect::<Result<_, _>>()?;
    let out = Value::dict([
        ("source", source(digest)),
        ("cars", Value::List(cars)),
        ("classes", Value::List(classes)),
        ("buckets", Value::List(buckets)),
        ("tracks", Value::List(tracks)),
        ("perks", Value::List(perks)),
        ("starterCars", Value::List(starters)),
    ]);
    Ok(dumps(&out, Style::indented(true, false)) + "\n")
}

/// PartEnum -> gamedb table, as the parts shop resolves it (`PART_TABLES`).
pub const PART_TABLES: [&str; 44] = [
    "List_UpgradeEngine",
    "List_UpgradeDrivetrain",
    "List_UpgradeCarBody",
    "List_UpgradeMotor",
    "List_UpgradeBrakes",
    "List_UpgradeSpringDamper",
    "List_UpgradeAntiSwayFront",
    "List_UpgradeAntiSwayRear",
    "List_UpgradeTireCompound",
    "List_UpgradeRearWing",
    "List_UpgradeRimSizeFront",
    "List_UpgradeRimSizeRear",
    "List_UpgradeEngineCamshaft",
    "List_UpgradeEngineValves",
    "List_UpgradeEngineDisplacement",
    "List_UpgradeEnginePistonsCompression",
    "List_UpgradeEngineFuelSystem",
    "List_UpgradeEngineIgnition",
    "List_UpgradeEngineExhaust",
    "List_UpgradeEngineIntake",
    "List_UpgradeEngineFlywheel",
    "List_UpgradeEngineManifold",
    "List_UpgradeEngineRestrictorPlate",
    "List_UpgradeEngineOilCooling",
    "List_UpgradeEngineTurboSingle",
    "List_UpgradeEngineTurboTwin",
    "List_UpgradeEngineTurboQuad",
    "List_UpgradeEngineCSC",
    "List_UpgradeEngineDSC",
    "List_UpgradeEngineIntercooler",
    "List_UpgradeDrivetrainClutch",
    "List_UpgradeDrivetrainTransmission",
    "List_UpgradeDrivetrainDriveline",
    "List_UpgradeDrivetrainDifferential",
    "List_UpgradeCarBodyFrontBumper",
    "List_UpgradeCarBodyRearBumper",
    "List_UpgradeCarBodyHood",
    "List_UpgradeCarBodySideSkirt",
    "List_UpgradeCarBodyTireWidthFront",
    "List_UpgradeCarBodyTireWidthRear",
    "List_UpgradeCarBodyWeight",
    "List_UpgradeCarBodyChassisStiffness",
    "List_UpgradeMotorParts",
    "List_Wheels",
];

/// `extract_fh2.py --parts`: one compact line per PartEnum.
pub fn parts(db: &Db, digest: &str) -> Result<String, String> {
    let mut prices: Vec<(String, String)> = Vec::new();
    for (e, table) in PART_TABLES.iter().enumerate() {
        let mut list = Vec::new();
        for r in sorted(db.select(table, &["Id", "Price"])?, &[(0, false)]) {
            list.push(Value::List(vec![json(&r[0], "Id")?, int(&r[1], "Price")?]));
        }
        prices.push((e.to_string(), dumps(&Value::List(list), Style::COMPACT)));
    }
    prices.sort();
    let mut lines = vec!["{".to_string(), " \"partPrices\": {".to_string()];
    let n = prices.len();
    for (i, (k, v)) in prices.into_iter().enumerate() {
        let tail = if i + 1 < n { "," } else { "" };
        lines.push(format!(
            "  {}: {v}{tail}",
            dumps(&Value::Str(k), Style::COMPACT)
        ));
    }
    lines.push(" },".into());
    lines.push(format!(
        " \"source\": {}",
        dumps(&source(digest), Style::INLINE_SORTED)
    ));
    lines.push("}".into());
    Ok(lines.join("\n") + "\n")
}

/// `extract_fh2.py --livery-shapes`: the sorted union of the vinyl and decal ids.
pub fn livery_shapes(db: &Db, digest: &str) -> Result<String, String> {
    let mut ids: Vec<Val> = Vec::new();
    for table in ["Livery_VinylsDecals", "Livery_Decals"] {
        ids.extend(
            db.select(table, &["ID"])?
                .into_iter()
                .map(|mut r| r.remove(0)),
        );
    }
    ids.sort_by(|a, b| a.cmp_sql(b));
    ids.dedup_by(|a, b| key(a) == key(b));
    let ids = ids
        .iter()
        .map(|v| json(v, "ID"))
        .collect::<Result<_, _>>()?;
    Ok(format!(
        "{{\n \"ids\": {},\n \"source\": {}\n}}\n",
        dumps(&Value::List(ids), Style::COMPACT),
        dumps(&source(digest), Style::INLINE_SORTED)
    ))
}
