//! `extract_fh2_packs.py`: the cars of the installed car packs, merged over the base catalog by
//! the server (`fh2/packs.json`).

use crate::pyjson::{Style, Value, dumps, loads, round_int};
use crate::{Error, Input, read_bounded};
use std::collections::BTreeMap;
use std::path::Path;

/// The largest pack JSON file read.
pub const MAX_JSON: u64 = 32 << 20;
/// The most pack folders read.
pub const MAX_PACKS: usize = 4096;

const X_CLASS: i128 = 6;
const X_PI: i128 = 999;

fn load(path: &Path, rel: String, inputs: &mut Vec<Input>) -> Result<Value, Error> {
    let bytes = read_bounded(path, MAX_JSON)?;
    inputs.push(Input::of(rel, &bytes));
    let text = String::from_utf8(bytes).map_err(|_| Error::file(path, "is not UTF-8"))?;
    loads(&text).map_err(|e| Error::file(path, format!("is not JSON: {e}")))
}

/// `for_fh2`: false when the manifest's `games` is present and does not list `fh2` (car packs are
/// FH2 mods).
fn for_fh2(m: &Value) -> bool {
    match m.get("games") {
        None | Some(Value::Null) => true,
        Some(Value::List(games)) => games.contains(&Value::str("fh2")),
        Some(_) => false,
    }
}

/// `origin_of`: the cars' origin label (`pack.game`) from the pack id's marker: "FM6", "FM5", or
/// "" (unknown).
fn origin_of(pack_id: &str) -> &'static str {
    if pack_id.contains("fm6") {
        "FM6"
    } else if pack_id.contains("fm5") {
        "FM5"
    } else {
        ""
    }
}

fn int_key(v: Option<&Value>, what: &str) -> Result<i128, String> {
    match v {
        Some(Value::Int(i)) => Ok(*i),
        _ => Err(format!("{what} is not an integer")),
    }
}

fn str_key(reference: Option<&Value>) -> Result<Option<u16>, String> {
    match reference {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Str(s)) => Ok(crate::fh2::str_key(s)),
        Some(v) if !v.truthy() => Ok(None),
        Some(_) => Err("a string reference is not text".into()),
    }
}

struct Pack {
    id: String,
    version: Option<Value>,
    tables: Value,
    strings: Value,
}

fn text(p: &Pack, table: &str, reference: Option<&Value>, what: &str) -> Result<Value, String> {
    let key = str_key(reference)?;
    let value = key.and_then(|k| p.strings.get(table).and_then(|t| t.get(&k.to_string())));
    match value {
        Some(v) if v.truthy() => Ok(v.clone()),
        _ => {
            let shown = match reference {
                Some(Value::Str(s)) => format!("'{s}'"),
                _ => "None".into(),
            };
            Err(format!("{}: unresolved {what} {shown}", p.id))
        }
    }
}

fn inserts<'v>(tables: &'v Value, table: &str) -> &'v [Value] {
    match tables.get(table).and_then(|t| t.get("insert")) {
        Some(Value::List(rows)) => rows,
        _ => &[],
    }
}

/// A relative path that stays inside its folder.
fn plain_relative(name: &str) -> bool {
    let p = Path::new(name);
    !name.is_empty()
        && p.components()
            .all(|c| matches!(c, std::path::Component::Normal(_)))
}

/// The packs of a packs folder, read and parsed (`extract_fh2_packs.py`'s first loop).
pub struct Packs {
    dir: std::path::PathBuf,
    packs: Vec<Pack>,
    warnings: Vec<String>,
}

/// Reads every pack of `packs_dir` (folders in name order holding a `mod.json`); each file read
/// is added to `inputs` as `<pack>/<file>`.
pub fn read(packs_dir: &Path, inputs: &mut Vec<Input>) -> Result<Packs, Error> {
    let shown = |e: String| Error::file(packs_dir, e);
    let mut names = Vec::new();
    for entry in std::fs::read_dir(packs_dir)
        .map_err(|e| Error::file(packs_dir, format!("cannot be read: {e}")))?
    {
        let entry = entry.map_err(|e| Error::file(packs_dir, format!("cannot be read: {e}")))?;
        let name = entry
            .file_name()
            .into_string()
            .map_err(|_| shown("holds a name that is not UTF-8".into()))?;
        names.push(name);
        if names.len() > MAX_PACKS {
            return Err(shown(format!("holds more than {MAX_PACKS} entries")));
        }
    }
    names.sort();
    let mut packs = Vec::new();
    let mut warnings = Vec::new();
    for name in names {
        let root = packs_dir.join(&name);
        let mod_path = root.join("mod.json");
        if !mod_path.is_file() {
            continue;
        }
        let m = load(&mod_path, format!("{name}/mod.json"), inputs)?;
        if !for_fh2(&m) {
            let games = dumps(m.get("games").unwrap_or(&Value::Null), Style::INLINE_SORTED);
            warnings.push(format!(
                "pack {name}: skipped, its mod.json games {games} do not include fh2"
            ));
            continue;
        }
        let id = match m.get("id") {
            Some(Value::Str(s)) => s.clone(),
            _ => return Err(Error::file(&mod_path, "has no string id")),
        };
        let db_name = match m.get("database") {
            Some(Value::Str(s)) if !s.is_empty() => s.clone(),
            Some(v) if v.truthy() => {
                return Err(Error::file(&mod_path, "has a database that is not a path"));
            }
            _ => "database.json".into(),
        };
        if !plain_relative(&db_name) {
            return Err(Error::file(
                &mod_path,
                "names a database outside its folder",
            ));
        }
        let db_path = root.join(&db_name);
        let tables = if db_path.is_file() {
            load(&db_path, format!("{name}/{db_name}"), inputs)?
                .get("tables")
                .cloned()
                .ok_or_else(|| Error::file(&db_path, "has no tables"))?
        } else {
            Value::Dict(Vec::new())
        };
        let strings_path = root.join("strings.json");
        let strings = if strings_path.is_file() {
            load(&strings_path, format!("{name}/strings.json"), inputs)?
                .get("languages")
                .ok_or_else(|| Error::file(&strings_path, "has no languages"))?
                .get("EN")
                .cloned()
                .unwrap_or(Value::Dict(Vec::new()))
        } else {
            Value::Dict(Vec::new())
        };
        packs.push(Pack {
            id,
            version: m.get("version").cloned(),
            tables,
            strings,
        });
    }
    Ok(Packs {
        dir: packs_dir.to_path_buf(),
        packs,
        warnings,
    })
}

/// `extract_fh2_packs.py <packs dir> <catalog>`: the packs JSON and the warnings, in order (one per
/// pack skipped as another game's: `games` without `fh2`). `base` is the catalog just built.
pub fn extract(packs: &Packs, base: &Value) -> Result<(String, Vec<String>), Error> {
    let packs_dir = packs.dir.as_path();
    let warnings = packs.warnings.clone();
    let packs = &packs.packs;
    let shown = |e: String| Error::file(packs_dir, e);
    let Some(Value::List(base_cars)) = base.get("cars") else {
        return Err(shown("the catalog has no cars".into()));
    };
    let mut stock_makes: BTreeMap<i128, Value> = BTreeMap::new();
    let mut stock_ids = std::collections::BTreeSet::new();
    for c in base_cars {
        if let Some(Value::Int(m)) = c.get("makeId") {
            stock_makes.insert(*m, c.get("make").cloned().unwrap_or(Value::Null));
        }
        if let Some(Value::Int(id)) = c.get("id") {
            stock_ids.insert(*id);
        }
    }
    let mut makes: BTreeMap<i128, Value> = BTreeMap::new();
    for p in packs {
        for row in inserts(&p.tables, "List_CarMake") {
            let make = text(p, "List_CarMake", row.get("DisplayName"), "make").map_err(shown)?;
            let id = int_key(row.get("ID"), "List_CarMake.ID").map_err(shown)?;
            let had = makes.entry(id).or_insert_with(|| make.clone());
            if *had != make {
                return Err(shown(format!("make {id} named two ways")));
            }
        }
    }
    let mut cars: BTreeMap<i128, Value> = BTreeMap::new();
    for p in packs {
        let rows = inserts(&p.tables, "Data_Car");
        let game = origin_of(&p.id);
        if p.version.is_none() && !rows.is_empty() {
            return Err(shown(format!("pack {}: no version", p.id)));
        }
        for row in inserts(&p.tables, "Data_Car") {
            let cid = int_key(row.get("Id"), "Data_Car.Id").map_err(shown)?;
            if stock_ids.contains(&cid) || cars.contains_key(&cid) {
                return Err(shown(format!("pack {}: car {cid} already listed", p.id)));
            }
            let make_id = int_key(row.get("MakeID"), "Data_Car.MakeID").map_err(shown)?;
            let make = makes
                .get(&make_id)
                .or_else(|| stock_makes.get(&make_id))
                .cloned()
                .ok_or_else(|| {
                    shown(format!(
                        "pack {}: car {cid} has unknown make {make_id}",
                        p.id
                    ))
                })?;
            let need = |k: &str| {
                row.get(k)
                    .cloned()
                    .ok_or_else(|| shown(format!("pack {}: car {cid} has no {k}", p.id)))
            };
            let class = need("ClassID")?;
            let pi_raw = need("PerformanceIndex")?;
            let pi = match &pi_raw {
                Value::Int(i) => *i * 1000,
                Value::Bool(b) => i128::from(*b) * 1000,
                Value::Float(f) => {
                    round_int(f * 1000.0).ok_or_else(|| shown("a PI out of range".into()))?
                }
                _ => {
                    return Err(shown(format!(
                        "pack {}: car {cid} PI is not a number",
                        p.id
                    )));
                }
            };
            let class_f = class
                .as_f64()
                .ok_or_else(|| shown(format!("pack {}: car {cid} class is not a number", p.id)))?;
            let (class, pi) =
                if (0.0..=X_CLASS as f64).contains(&class_f) && (1..=X_PI).contains(&pi) {
                    (class, pi)
                } else {
                    (Value::Int(X_CLASS), X_PI)
                };
            let mph = match row.get("TopSpeed-mph") {
                Some(v) if v.truthy() => Some(
                    v.as_f64()
                        .ok_or_else(|| shown("a top speed is not a number".into()))?,
                ),
                _ => None,
            };
            let base_cost = match need("BaseCost")? {
                Value::Int(i) => Value::Int(i),
                Value::Bool(b) => Value::Int(i128::from(b)),
                Value::Float(f) => Value::Int(f.trunc() as i128),
                _ => {
                    return Err(shown(format!(
                        "pack {}: car {cid} cost is not a number",
                        p.id
                    )));
                }
            };
            cars.insert(
                cid,
                Value::dict([
                    ("id", Value::Int(cid)),
                    ("year", need("Year")?),
                    ("makeId", Value::Int(make_id)),
                    ("make", make),
                    (
                        "model",
                        text(p, "Data_Car", row.get("DisplayName"), "model").map_err(shown)?,
                    ),
                    ("mediaName", need("MediaName")?),
                    ("classId", class),
                    ("pi", Value::Int(pi)),
                    ("topSpeedMps", crate::fh2::mps_of(mph)),
                    ("baseCost", base_cost),
                    (
                        "pack",
                        Value::dict([
                            ("id", Value::str(p.id.clone())),
                            ("version", p.version.clone().unwrap_or(Value::Null)),
                            ("game", Value::str(game)),
                        ]),
                    ),
                ]),
            );
        }
    }
    let out = Value::dict([("cars", Value::List(cars.into_values().collect()))]);
    Ok((dumps(&out, Style::indented(true, false)) + "\n", warnings))
}

/// `{"cars": []}`, the packs file of an install without packs.
pub fn empty() -> String {
    dumps(
        &Value::dict([("cars", Value::List(Vec::new()))]),
        Style::indented(false, true),
    ) + "\n"
}
