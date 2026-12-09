// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-only; see LICENSE and NOTICE.
//! FH3's reading and writing of the message-body field notation: the token set is FH2's
//! ([`Field`], [`FieldValue`]); what differs is the object key, whose owner index is 4 bits
//! here (FH2: 8), so keys and the repeats that may hold them go through this module.

use serde_json::{Value, json};

use super::object::OWNER_BITS;
use crate::fh2::codec::{
    BitReader, BitWriter, CodecError,
    fields::{Field, FieldValue},
    object::{KeyKind, ObjectKey},
};

pub fn read_field(f: &Field, r: &mut BitReader<'_>) -> Result<FieldValue, CodecError> {
    Ok(match *f {
        Field::Key(n) => FieldValue::Key(ObjectKey::read_with_owner(r, n, OWNER_BITS)?),
        Field::Repeat { count_bits, item } => {
            let count = r.read(count_bits)? as usize;
            let mut out = Vec::with_capacity(count.min(r.remaining()));
            for _ in 0..count {
                out.push(read_fields(item, r)?);
            }
            FieldValue::Repeat(out)
        }
        // every other token reads exactly as in FH2
        other => other.read(r)?,
    })
}

pub fn read_fields(layout: &[Field], r: &mut BitReader<'_>) -> Result<Vec<FieldValue>, CodecError> {
    layout.iter().map(|f| read_field(f, r)).collect()
}

pub fn write_field(f: &Field, v: &FieldValue, w: &mut BitWriter) -> Result<(), CodecError> {
    match (*f, v) {
        (Field::Key(n), FieldValue::Key(k)) => k.write_with_owner(w, n, OWNER_BITS),
        (Field::Repeat { count_bits, item }, FieldValue::Repeat(rows)) => {
            let count = u32::try_from(rows.len()).map_err(|_| CodecError::Range)?;
            w.write(count, count_bits)?;
            rows.iter().try_for_each(|row| write_fields(item, row, w))
        }
        (other, v) => other.write(v, w),
    }
}

pub fn write_fields(
    layout: &[Field],
    values: &[FieldValue],
    w: &mut BitWriter,
) -> Result<(), CodecError> {
    if layout.len() != values.len() {
        return Err(CodecError::Layout);
    }
    layout
        .iter()
        .zip(values)
        .try_for_each(|(f, v)| write_field(f, v, w))
}

/// The bits of a layout of fixed-width fields (`None` when any field varies).
pub const fn fixed_bits(layout: &[Field]) -> Option<usize> {
    crate::fh2::codec::fields::fixed_bits(layout)
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    bytes.iter().fold(String::new(), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    })
}

/// A key as `own/3`, `a/3`, `b<owner>/3`, `c/3`.
pub fn key_text(k: &ObjectKey) -> String {
    match k.kind {
        KeyKind::Own => format!("own/{}", k.id),
        KeyKind::A => format!("a/{}", k.id),
        KeyKind::B { owner } => format!("b{owner}/{}", k.id),
        KeyKind::C => format!("c/{}", k.id),
    }
}

/// A JSON view of a decoded field for the capture log: integers as numbers, floats as numbers
/// (a non-finite one as its bit pattern in hex), 64-bit values as decimal strings, byte runs and
/// raw bits as hex, strings lossily as UTF-8.
pub fn to_json(v: &FieldValue) -> Value {
    fn float(bits: u32) -> Value {
        let f = f32::from_bits(bits);
        if f.is_finite() {
            json!(f)
        } else {
            json!(format!("0x{bits:08x}"))
        }
    }
    match v {
        FieldValue::U(x) => json!(x),
        FieldValue::S(x) => json!(x),
        FieldValue::Bool(x) => json!(x),
        FieldValue::F32(b) => float(*b),
        FieldValue::Vec3(b) => json!([float(b[0]), float(b[1]), float(b[2])]),
        FieldValue::U64(x) => json!(x.to_string()),
        FieldValue::Blob64(b) => json!(hex(b)),
        FieldValue::Raw(run) => json!(hex(run.as_bytes())),
        FieldValue::Str(s) => json!(String::from_utf8_lossy(s)),
        FieldValue::Key(k) => json!(key_text(k)),
        FieldValue::Repeat(rows) => Value::Array(
            rows.iter()
                .map(|r| Value::Array(r.iter().map(to_json).collect()))
                .collect(),
        ),
    }
}
