//! `extract_schema.py`: the Forza.WebServices (Xls, bin/xtsw) type schema of a game executable
//! (FH2's, FM5's or FH3's), read the way the Python tool reads it: static type initializers, their
//! descriptor tables, the method stubs that reference a class string, and names inferred from
//! the type names. Only names, kinds and capacities leave the executable.

use crate::pe::Pe;
use crate::pyjson::{Style, Value, dumps};
use std::collections::HashMap;

const BASE: i128 = 0x1_4000_0000;
const ENTRY: i128 = 0x60;
const NONE: i128 = 0x7FFF_FFFF;

const KINDS: [(u32, &str); 16] = [
    (0x00, "u8"),
    (0x01, "i16"),
    (0x02, "u16"),
    (0x03, "i32"),
    (0x04, "u32"),
    (0x05, "i64"),
    (0x06, "u64"),
    (0x07, "f32"),
    (0x09, "string"),
    (0x0C, "struct"),
    (0x0E, "array"),
    (0x10, "datetime"),
    (0x11, "bool"),
    (0x12, "guid"),
    (0x13, "f64"),
    (0x14, "blob"),
];

fn kind_name(k: u32) -> Option<&'static str> {
    KINDS.iter().find(|(c, _)| *c == k).map(|(_, n)| *n)
}

fn kind_or_unknown(k: u32) -> String {
    kind_name(k).map_or_else(|| format!("unknown_{k:#x}"), str::to_string)
}

fn hex(v: i128) -> String {
    if v < 0 {
        format!("-{:#x}", -v)
    } else {
        format!("{v:#x}")
    }
}

/// A map that keeps first-insertion order (a Python dict).
struct Ordered<K, V> {
    keys: Vec<K>,
    map: HashMap<K, V>,
}

impl<K: std::hash::Hash + Eq + Clone, V> Ordered<K, V> {
    fn new() -> Self {
        Ordered {
            keys: Vec::new(),
            map: HashMap::new(),
        }
    }
    fn insert(&mut self, k: K, v: V) {
        if self.map.insert(k.clone(), v).is_none() {
            self.keys.push(k);
        }
    }
    fn entry_or(&mut self, k: K, v: impl FnOnce() -> V) -> &mut V {
        if !self.map.contains_key(&k) {
            self.keys.push(k.clone());
            self.map.insert(k.clone(), v());
        }
        self.map.get_mut(&k).expect("inserted")
    }
    fn get(&self, k: &K) -> Option<&V> {
        self.map.get(k)
    }
    fn iter(&self) -> impl Iterator<Item = (&K, &V)> {
        self.keys.iter().map(|k| (k, &self.map[k]))
    }
}

/// One compiler's static type initializer: four instructions that load the descriptors, the
/// type's cell and the field count, then jump to the registrar. Offsets are from the first byte.
struct Shape {
    /// Bytes that must be at these offsets (opcodes and ModRM bytes); the first is scanned for.
    fixed: &'static [(usize, &'static [u8])],
    /// The whole sequence's length.
    len: usize,
    /// The descriptors' rip-relative displacement: (its offset, the next instruction's offset).
    desc: (usize, usize),
    /// The cell's rip-relative displacement.
    cell: (usize, usize),
    /// The `mov r8d, n` immediate's offset.
    n: usize,
    /// The jump's displacement.
    jump: (usize, usize),
}

/// The initializer shapes the extractor reads (data, not a game switch): FH2's and FM5's (VC11)
/// `lea rdx, [desc]; lea rcx, [cell]; mov r8d, n; jmp reg` and FH3's (VC14)
/// `mov r8d, n; lea rdx, [desc]; lea rcx, [cell]; jmp reg`.
const SHAPES: [Shape; 2] = [
    Shape {
        fixed: &[
            (0, b"\x48\x8d\x15"),
            (7, b"\x48\x8d\x0d"),
            (14, b"\x41\xb8"),
            (20, b"\xe9"),
        ],
        len: 25,
        desc: (3, 7),
        cell: (10, 14),
        n: 16,
        jump: (21, 25),
    },
    Shape {
        fixed: &[
            (6, b"\x48\x8d\x15"),
            (0, b"\x41\xb8"),
            (13, b"\x48\x8d\x0d"),
            (20, b"\xe9"),
        ],
        len: 25,
        desc: (9, 13),
        cell: (16, 20),
        n: 2,
        jump: (21, 25),
    },
];

struct Image {
    img: Vec<u8>,
    text: (usize, usize),
    rdata: (usize, usize),
    funcs: Vec<(i128, i128)>,
}

/// Python's `bytes.find(sub, start, end)`.
fn find(b: &[u8], sub: &[u8], start: usize, end: usize) -> Option<usize> {
    let end = end.min(b.len());
    if start >= end || end - start < sub.len() {
        return None;
    }
    b[start..end]
        .windows(sub.len())
        .position(|w| w == sub)
        .map(|p| p + start)
}

/// The Python string of latin-1 bytes.
fn latin1(b: &[u8]) -> String {
    b.iter().map(|&c| char::from(c)).collect()
}

/// `str.isprintable` of a latin-1 string.
fn printable(s: &str) -> bool {
    s.chars().all(|c| {
        let c = c as u32;
        !(c < 0x20 || (0x7F..=0xA0).contains(&c) || c == 0xAD)
    })
}

fn xid_start(c: char) -> bool {
    let u = c as u32;
    c.is_ascii_alphabetic()
        || matches!(u, 0xAA | 0xB5 | 0xBA)
        || (0xC0..=0xFF).contains(&u) && u != 0xD7 && u != 0xF7
}

/// `str.isidentifier` of a latin-1 string.
fn identifier(s: &str) -> bool {
    let mut it = s.chars();
    let Some(first) = it.next() else { return false };
    (first == '_' || xid_start(first))
        && it.all(|c| c == '_' || c.is_ascii_digit() || c as u32 == 0xB7 || xid_start(c))
}

impl Image {
    fn new(pe: Pe) -> Result<Image, String> {
        let text = pe.section(".text")?;
        let rdata = pe.section(".rdata")?;
        let (pva, psz) = pe.section(".pdata")?;
        let img = pe.image;
        let mut funcs = Vec::new();
        let mut i = 0usize;
        while (i as i128) < psz as i128 - 12 {
            let b = u32_le(&img, pva + i)?;
            let e = u32_le(&img, pva + i + 4)?;
            u32_le(&img, pva + i + 8)?;
            if b != 0 {
                funcs.push((BASE + i128::from(b), BASE + i128::from(e)));
            }
            i += 12;
        }
        funcs.sort();
        Ok(Image {
            img,
            text,
            rdata,
            funcs,
        })
    }

    fn off(&self, va: i128, n: usize) -> Result<usize, String> {
        let o = va - BASE;
        if o < 0 || o as u128 + n as u128 > self.img.len() as u128 {
            return Err(format!("reads {va:#x} outside the image"));
        }
        Ok(o as usize)
    }

    fn u64(&self, va: i128) -> Result<i128, String> {
        let o = self.off(va, 8)?;
        let mut b = [0u8; 8];
        b.copy_from_slice(&self.img[o..o + 8]);
        Ok(i128::from(u64::from_le_bytes(b)))
    }

    /// `cstr`; `Ok(None)` is Python's ValueError (no NUL after it).
    fn cstr(&self, va: i128) -> Result<Option<String>, String> {
        let o = self.off(va, 0)?;
        Ok(self.img[o..]
            .iter()
            .position(|&c| c == 0)
            .map(|n| latin1(&self.img[o..o + n])))
    }

    fn valid(&self, va: i128) -> bool {
        BASE <= va && va < BASE + self.img.len() as i128
    }

    fn func_of(&self, a: i128) -> Option<(i128, i128)> {
        let i = self.funcs.partition_point(|f| f.0 <= a);
        let f = *self.funcs.get(i.checked_sub(1)?)?;
        (f.0 <= a && a < f.1).then_some(f)
    }

    fn byte(&self, at: usize) -> Result<u8, String> {
        self.img
            .get(at)
            .copied()
            .ok_or_else(|| "a scan reads past the image".to_string())
    }

    fn i32_at(&self, at: usize) -> Result<i128, String> {
        Ok(i128::from(u32_le(&self.img, at)? as i32))
    }

    fn rip_leas(&self) -> Result<Vec<(i128, i128)>, String> {
        let (va, sz) = self.text;
        let end = (va + sz).saturating_sub(7);
        let mut out = Vec::new();
        let mut i = va;
        while let Some(j) = find(&self.img, b"\x8d", i + 1, end) {
            i = j;
            let rex = self.byte(i - 1)?;
            let modrm = self.byte(i + 1)?;
            if (rex == 0x48 || rex == 0x4C) && (modrm & 0xC7) == 0x05 {
                let disp = self.i32_at(i + 2)?;
                out.push((BASE + i as i128 - 1, BASE + i as i128 + 6 + disp));
            }
        }
        Ok(out)
    }

    /// Every type initializer of `.text` in any of [`SHAPES`]' instruction orders, by address:
    /// `[(cell, descriptors, n, target)]`.
    fn initializers(&self) -> Result<Vec<(i128, i128, i128, i128)>, String> {
        let (va, sz) = self.text;
        let b = &self.img;
        let end = (va + sz).min(b.len());
        let mut found = Vec::new();
        for shape in SHAPES {
            let (first, rest) = shape.fixed.split_first().ok_or("an empty shape")?;
            let mut i = va;
            while let Some(j) = find(b, first.1, i + 1, end) {
                i = j;
                let Some(at) = j.checked_sub(first.0) else {
                    continue;
                };
                if at + shape.len > b.len()
                    || !rest
                        .iter()
                        .all(|(o, bytes)| b.get(at + o..at + o + bytes.len()) == Some(*bytes))
                {
                    continue;
                }
                let rel = |(disp, next): (usize, usize)| -> Result<i128, String> {
                    Ok(BASE + (at + next) as i128 + self.i32_at(at + disp)?)
                };
                let desc = rel(shape.desc)?;
                let cell = rel(shape.cell)?;
                let n = i128::from(u32_le(b, at + shape.n)?);
                let target = rel(shape.jump)?;
                found.push((at, (cell, desc, n, target)));
            }
        }
        // One list in address order, whichever shape matched (the registrar's tie rule reads it).
        found.sort_by_key(|f| f.0);
        found.dedup_by_key(|f| f.0);
        Ok(found.into_iter().map(|f| f.1).collect())
    }

    fn entry(&self, e: i128) -> Result<Entry, String> {
        let mut q = [0i128; 12];
        for (k, slot) in q.iter_mut().enumerate() {
            *slot = self.u64(e + 8 * k as i128)?;
        }
        let name = if self.valid(q[1]) {
            Some(
                self.cstr(q[1])?
                    .ok_or_else(|| format!("the name at {:#x} has no NUL", q[1]))?,
            )
        } else {
            None
        };
        Ok(Entry {
            kind: (q[0] & 0xFFFF_FFFF) as u32,
            name,
            offset: q[2],
            cap_off: q[6],
            size: q[8],
            r#ref: q[9],
            elem: q[10],
            flags: q[11] & 0xFFFF_FFFF,
        })
    }
}

fn u32_le(b: &[u8], at: usize) -> Result<u32, String> {
    b.get(at..at + 4)
        .map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
        .ok_or_else(|| "a read past the image".to_string())
}

struct Entry {
    kind: u32,
    name: Option<String>,
    offset: i128,
    cap_off: i128,
    size: i128,
    r#ref: i128,
    elem: i128,
    flags: i128,
}

fn name_value(n: &Option<String>) -> Value {
    n.as_ref().map_or(Value::Null, |s| Value::Str(s.clone()))
}

fn type_ref(e: &Entry, cell_name: &Ordered<i128, String>) -> Value {
    let mut kind = kind_or_unknown(e.kind);
    let mut ty = None;
    if e.kind == 0x0C {
        match cell_name.get(&e.r#ref) {
            Some(n) => ty = Some(n.clone()),
            None => kind = format!("unresolved_{}", e.name.as_deref().unwrap_or("None")),
        }
    }
    let mut d = vec![
        ("kind".to_string(), Value::Str(kind)),
        ("size".into(), Value::Int(e.size)),
    ];
    if let Some(t) = ty {
        d.push(("type".into(), Value::Str(t)));
    }
    Value::Dict(d)
}

fn field_json(im: &Image, f: &Entry, cell_name: &Ordered<i128, String>) -> Result<Value, String> {
    let k = f.kind;
    let mut d = vec![
        ("name".to_string(), name_value(&f.name)),
        ("kind".into(), Value::Str(kind_or_unknown(k))),
        ("offset".into(), Value::Int(f.offset)),
        ("size".into(), Value::Int(f.size)),
    ];
    if f.flags != 0 {
        d.push(("flags".into(), Value::Int(f.flags)));
    }
    if k == 0x0C {
        let t = cell_name
            .get(&f.r#ref)
            .cloned()
            .unwrap_or_else(|| format!("?{}", hex(f.r#ref)));
        d.push(("type".into(), Value::Str(t)));
    } else if k == 0x09 {
        if f.cap_off == NONE {
            let v = if f.size != 0 {
                Value::Int(f.size.div_euclid(2) - 1)
            } else {
                Value::Null
            };
            d.push(("max_chars".into(), v));
        }
    } else if k == 0x0E || k == 0x14 {
        let mut elem_size = None;
        if k == 0x0E {
            let elem = type_ref(&im.entry(f.elem)?, cell_name);
            if let Some(Value::Int(s)) = elem.get("size") {
                elem_size = Some(*s);
            }
            d.push(("elem".into(), elem));
        }
        if f.cap_off == NONE && f.size != 0 {
            if k == 0x0E {
                let es = elem_size.unwrap_or(0);
                let v = if es != 0 {
                    Value::Int(f.size.div_euclid(es))
                } else {
                    Value::Null
                };
                d.push(("max_count".into(), v));
            } else {
                d.push(("max_len".into(), Value::Int(f.size)));
            }
        }
    }
    Ok(Value::Dict(d))
}

struct Method {
    source: String,
    params: Option<String>,
    results: Option<String>,
}

struct Service {
    class_name: String,
    methods: Ordered<String, Method>,
}

/// The HTTP verbs a call stub names beside its method.
const HTTP_VERBS: [&str; 5] = ["GET", "POST", "PUT", "DELETE", "PATCH"];

/// `extract_schema.py <exe> <out>`: the schema JSON (no trailing newline). `source` is the
/// executable's file name.
pub fn schema(exe: &[u8], source: &str) -> Result<String, String> {
    let im = Image::new(Pe::parse(exe)?)?;
    let found = im.initializers()?;
    // registration_target: the most common jump target, the first seen on a tie.
    let mut counts: Ordered<i128, usize> = Ordered::new();
    for f in &found {
        *counts.entry_or(f.3, || 0) += 1;
    }
    let mut reg = None::<(i128, usize)>;
    for (t, c) in counts.iter() {
        if reg.is_none_or(|(_, best)| *c > best) {
            reg = Some((*t, *c));
        }
    }
    let reg = reg
        .ok_or("no type initializer found: not a supported executable")?
        .0;
    let mut regs: Ordered<i128, (i128, i128)> = Ordered::new();
    for &(cell, desc, n, t) in &found {
        if t == reg {
            regs.insert(cell, (desc, n));
        }
    }
    // build_types
    let mut cell_name: Ordered<i128, String> = Ordered::new();
    let mut problems = Vec::new();
    for (cell, (desc, n)) in regs.iter() {
        let t = im.entry(desc + n * ENTRY)?;
        match (kind_name(t.kind), t.name) {
            (Some(_), Some(name)) => cell_name.insert(*cell, name),
            _ => problems.push(Value::Str(hex(*cell))),
        }
    }
    let mut types: HashMap<String, Value> = HashMap::new();
    for (cell, (desc, n)) in regs.iter() {
        if cell_name.get(cell).is_none() {
            continue;
        }
        let t = im.entry(desc + n * ENTRY)?;
        let mut fields = Vec::new();
        let mut k = 0;
        while k < *n {
            fields.push(field_json(&im, &im.entry(desc + k * ENTRY)?, &cell_name)?);
            k += 1;
        }
        let name = t.name.clone().unwrap_or_default();
        types.insert(
            name,
            Value::dict([
                ("kind", Value::str(kind_or_unknown(t.kind))),
                ("size", Value::Int(t.size)),
                ("fields", Value::List(fields)),
            ]),
        );
    }
    // build_services
    let mut by_func: Ordered<i128, Vec<(i128, i128)>> = Ordered::new();
    for (a, t) in im.rip_leas()? {
        if let Some(f) = im.func_of(a) {
            by_func.entry_or(f.0, Vec::new).push((a, t));
        }
    }
    let mut services: Ordered<String, Service> = Ordered::new();
    let mut unmatched = Vec::new();
    for (fstart, refs) in by_func.iter() {
        let mut refs = refs.clone();
        refs.sort();
        let (mut strs, mut cells) = (Vec::new(), Vec::new());
        for (_, t) in refs {
            if let Some(n) = cell_name.get(&t) {
                cells.push(n.clone());
            } else if im.valid(t) {
                let Some(s) = im.cstr(t)? else { continue };
                if printable(&s) && s.chars().count() < 120 {
                    strs.push(s);
                }
            }
        }
        let cls: Vec<&String> = strs
            .iter()
            .filter(|s| s.ends_with(", Forza.WebServices") || s.ends_with(", Xls.WebServices"))
            .collect();
        if cls.len() != 1 {
            continue;
        }
        let full = cls[0].clone();
        let params: Vec<&String> = cells
            .iter()
            .filter(|c| c.ends_with("_Parameters"))
            .collect();
        let results: Vec<&String> = cells.iter().filter(|c| c.ends_with("_Results")).collect();
        let methods: Vec<&String> = strs
            .iter()
            .filter(|s| **s != full && identifier(s))
            .collect();
        let key = full.split(',').next().unwrap_or_default().to_string();
        let short = key.rsplit('.').next().unwrap_or_default().to_string();
        let mut meth = None;
        for m in &methods {
            for p in params.iter().chain(results.iter()) {
                if p.ends_with(&format!("{short}{m}_Parameters"))
                    || p.ends_with(&format!("{short}{m}_Results"))
                {
                    meth = Some((*m).clone());
                }
            }
        }
        if meth.is_none() && methods.len() == 1 {
            meth = Some(methods[0].clone());
        }
        // A stub without type cells whose strings are one HTTP verb and one name: a method that
        // takes no parameters and returns no results.
        let names: Vec<&&String> = methods
            .iter()
            .filter(|m| !HTTP_VERBS.contains(&m.as_str()))
            .collect();
        if meth.is_none() && cells.is_empty() && methods.len() == 2 && names.len() == 1 {
            meth = Some((*names[0]).clone());
        }
        let Some(meth) = meth else {
            unmatched.push(Value::dict([
                ("func", Value::Str(hex(*fstart))),
                ("class", Value::Str(full.clone())),
                (
                    "strings",
                    Value::List(methods.iter().map(|s| Value::Str((*s).clone())).collect()),
                ),
                (
                    "cells",
                    Value::List(cells.iter().map(|s| Value::Str(s.clone())).collect()),
                ),
            ]));
            continue;
        };
        let svc = services.entry_or(key, || Service {
            class_name: full.clone(),
            methods: Ordered::new(),
        });
        svc.methods.insert(
            meth,
            Method {
                source: format!("stub {}", hex(*fstart)),
                params: params.first().map(|s| (*s).clone()),
                results: results.first().map(|s| (*s).clone()),
            },
        );
    }
    // class_strings, sorted (Python iterates a set; its order only matters on an ambiguity).
    let mut classes = std::collections::BTreeSet::new();
    let (va, sz) = im.rdata;
    for suffix in [&b", Forza.WebServices\0"[..], &b", Xls.WebServices\0"[..]] {
        let mut i = va;
        while let Some(j) = find(&im.img, suffix, i + 1, va + sz) {
            i = j;
            let lo = va.min(i);
            let s = im.img[lo..i]
                .iter()
                .rposition(|&c| c == 0)
                .map_or(0, |p| lo + p + 1);
            classes.insert(latin1(&im.img[s..i + suffix.len() - 1]));
        }
    }
    infer_by_name(&mut services, &types, &classes);
    // Output.
    let mut kinds = Vec::new();
    for (k, v) in KINDS {
        kinds.push((format!("{k:#x}"), Value::str(v)));
    }
    let mut svc_keys: Vec<&String> = services.keys.iter().collect();
    svc_keys.sort();
    let mut svc_out = Vec::new();
    for k in svc_keys {
        let s = &services.map[k];
        let mut names: Vec<&String> = s.methods.keys.iter().collect();
        names.sort();
        let methods = names
            .into_iter()
            .map(|n| {
                let m = &s.methods.map[n];
                let opt =
                    |o: &Option<String>| o.as_ref().map_or(Value::Null, |s| Value::Str(s.clone()));
                (
                    n.clone(),
                    Value::dict([
                        ("source", Value::Str(m.source.clone())),
                        ("params", opt(&m.params)),
                        ("results", opt(&m.results)),
                    ]),
                )
            })
            .collect();
        svc_out.push((
            k.clone(),
            Value::dict([
                ("className", Value::Str(s.class_name.clone())),
                ("methods", Value::Dict(methods)),
            ]),
        ));
    }
    let mut type_keys: Vec<String> = types.keys().cloned().collect();
    type_keys.sort();
    let types_out = type_keys.into_iter().map(|k| {
        let v = types.remove(&k).unwrap_or(Value::Null);
        (k, v)
    });
    let out = Value::dict([
        ("source", Value::str(source)),
        ("kinds", Value::Dict(kinds)),
        ("services", Value::Dict(svc_out)),
        ("types", Value::Dict(types_out.collect())),
        ("unresolved_registrations", Value::List(problems)),
        ("unmatched_stubs", Value::List(unmatched)),
    ]);
    Ok(dumps(&out, Style::indented(false, true)))
}

/// infer_by_name's best match: (prefix, short name, method, candidates).
type Best<'a> = (&'a str, &'a String, String, &'a Vec<(String, String)>);

fn infer_by_name(
    services: &mut Ordered<String, Service>,
    types: &HashMap<String, Value>,
    classes: &std::collections::BTreeSet<String>,
) {
    let mut known = std::collections::HashSet::new();
    for (_, s) in services.iter() {
        for (_, m) in s.methods.iter() {
            known.extend(m.params.clone());
            known.extend(m.results.clone());
        }
    }
    let mut by_short: Ordered<String, Vec<(String, String)>> = Ordered::new();
    for full in classes {
        let key = full.split(',').next().unwrap_or_default().to_string();
        let short = key.rsplit('.').next().unwrap_or_default().to_string();
        by_short.entry_or(short, Vec::new).push((key, full.clone()));
    }
    let mut names: Vec<&String> = types.keys().collect();
    names.sort();
    for t in names {
        if known.contains(t) {
            continue;
        }
        for (suf, params) in [("_Parameters", true), ("_Results", false)] {
            let Some(stem) = t.strip_suffix(suf) else {
                continue;
            };
            let mut best: Option<Best<'_>> = None;
            for prefix in ["ForzaWebServices", "Forza", "WebServices", ""] {
                let Some(rest) = stem.strip_prefix(prefix) else {
                    continue;
                };
                for (short, cands) in by_short.iter() {
                    let n = short.chars().count();
                    if rest.starts_with(short.as_str())
                        && rest.chars().count() > n
                        && rest.chars().nth(n).is_some_and(char::is_uppercase)
                        && best.as_ref().is_none_or(|b| n > b.1.chars().count())
                    {
                        best = Some((prefix, short, rest[short.len()..].to_string(), cands));
                    }
                }
                if best.is_some() {
                    break;
                }
            }
            let Some((prefix, _, meth, cands)) = best else {
                continue;
            };
            let ns = if prefix.starts_with("Forza") {
                "Forza"
            } else {
                "Xls"
            };
            let pick: Vec<&(String, String)> =
                cands.iter().filter(|c| c.0.starts_with(ns)).collect();
            let (key, full) = pick.first().copied().unwrap_or(&cands[0]).clone();
            let svc = services.entry_or(key, || Service {
                class_name: full,
                methods: Ordered::new(),
            });
            let m = svc.methods.entry_or(meth, || Method {
                source: "name".into(),
                params: None,
                results: None,
            });
            let slot = if params {
                &mut m.params
            } else {
                &mut m.results
            };
            if slot.is_none() {
                *slot = Some(t.clone());
            }
        }
    }
}
