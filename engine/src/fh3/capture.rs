// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-only; see LICENSE and NOTICE.
//! The capture log of an FH3 world: every datagram the world gets or sends, decoded to one
//! `fh3.datagram` line: header, then per message its id, name, size in bits, fields and (for a
//! layout the spec leaves inferred) an `unverified` note.
//!
//! DEV CAPTURE BUILD: every line carries the whole raw datagram as hex, XUIDs included, which the
//! log policy forbids in a release. The decoded 64-bit fields are still shown as `"<u64>"`. The
//! raw hex must go, or sit behind a flag, before any release.

use serde_json::{Map, Value, json};

use super::codec::{
    BitWriter, Message, Packet, PacketHeader, Registry, Tail, fields::to_json,
    object::ObjectMessage, registry::Body,
};
use crate::{
    fh2::codec::fields::FieldValue,
    log::{self, Level},
    log_ids::FH3_DATAGRAM,
};

/// Most payload bytes of an object message shown in a line.
const PAYLOAD_SHOWN: usize = 64;

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    bytes.iter().fold(String::new(), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    })
}

fn field_json(v: &FieldValue) -> Value {
    match v {
        FieldValue::U64(_) => json!("<u64>"),
        FieldValue::Repeat(rows) => Value::Array(
            rows.iter()
                .map(|r| Value::Array(r.iter().map(field_json).collect()))
                .collect(),
        ),
        other => to_json(other),
    }
}

fn object_json(m: &ObjectMessage) -> Value {
    let key = super::codec::fields::key_text(&m.key());
    let payload = |p: &crate::fh2::codec::BitRun| {
        let shown = &p.as_bytes()[..p.as_bytes().len().min(PAYLOAD_SHOWN)];
        json!({"bits": p.len(), "hex": hex(shown)})
    };
    match m {
        ObjectMessage::Delete { router, seq, .. } => {
            json!({"router": router, "key": key, "seq": seq})
        }
        ObjectMessage::TransferOwnership { router, seq, .. } => {
            json!({"router": router, "key": key, "seq": seq})
        }
        ObjectMessage::Create {
            router,
            type_index,
            seq,
            payload: p,
            ..
        } => {
            json!({"router": router, "key": key, "type": type_index, "seq": seq, "payload": payload(p)})
        }
        ObjectMessage::GrantOwnership {
            router,
            seq,
            payload: p,
            ..
        }
        | ObjectMessage::Update {
            router,
            seq,
            payload: p,
            ..
        } => json!({"router": router, "key": key, "seq": seq, "payload": payload(p)}),
        ObjectMessage::RequestOwnership {
            router, type_index, ..
        } => json!({"router": router, "key": key, "type": type_index}),
        ObjectMessage::NeedsUpdates {
            router, entries, ..
        } => json!({
            "router": router,
            "key": key,
            "vars": entries.iter().map(|(_, _, id)| *id).collect::<Vec<_>>(),
        }),
    }
}

/// The size in bits of a decoded message on the wire without checksum framing.
fn message_bits(reg: &Registry, m: &Message) -> Option<usize> {
    let mut w = BitWriter::new();
    m.write(reg, &mut w).ok()?;
    Some(w.len())
}

fn message_json(reg: &Registry, m: &Message) -> Value {
    let spec = reg.get(m.id);
    let mut o = Map::new();
    o.insert("id".into(), json!(m.id));
    o.insert("name".into(), json!(spec.map_or("?", |s| s.name)));
    o.insert("bits".into(), json!(message_bits(reg, m)));
    match &m.body {
        Body::Fields(v) => {
            o.insert(
                "fields".into(),
                Value::Array(v.iter().map(field_json).collect()),
            );
        }
        Body::Object(obj) => {
            o.insert("object".into(), object_json(obj));
        }
    }
    if let Some(note) = spec.and_then(|s| s.unverified) {
        o.insert("unverified".into(), json!(note));
    }
    Value::Object(o)
}

/// The `fh3.datagram` line's fields for one datagram.
pub fn describe(reg: &Registry, data: &[u8]) -> Map<String, Value> {
    let mut o = Map::new();
    o.insert("size".into(), json!(data.len()));
    o.insert("raw".into(), json!(hex(data)));
    if let Some(h) = PacketHeader::peek(data) {
        o.insert(
            "header".into(),
            json!({
                "id": h.id, "ack": h.ack, "ackBits": h.ack_bits, "count": h.count,
                "checksummed": h.checksummed, "size": h.size,
            }),
        );
    }
    match Packet::decode(data, reg, false) {
        Ok(p) => {
            o.insert(
                "messages".into(),
                Value::Array(p.messages.iter().map(|m| message_json(reg, m)).collect()),
            );
            match p.tail {
                Tail::Voice(v) if v.len() >= 8 => {
                    o.insert("trailerBits".into(), json!(v.len()));
                }
                Tail::Voice(_) => {}
                Tail::Unparsed {
                    msg_id,
                    error,
                    rest,
                    ..
                } => {
                    let name = msg_id.and_then(|i| reg.get(i)).map(|s| s.name);
                    o.insert(
                        "unparsed".into(),
                        json!({
                            "id": msg_id, "name": name, "error": error.to_string(),
                            "restBits": rest.len(),
                        }),
                    );
                }
            }
        }
        Err(e) => {
            o.insert("error".into(), json!(e.to_string()));
        }
    }
    o
}

/// Logs one datagram at info level: `dir` is `"in"` or `"out"`, `peer` the sender's engine
/// index when it has one.
pub fn log_datagram(reg: &Registry, dir: &str, peer: Option<u8>, data: &[u8]) {
    if !log::enabled(Level::Info) {
        return;
    }
    let mut line = log::info(FH3_DATAGRAM).field("dir", dir);
    if let Some(p) = peer {
        line = line.field("peer", p);
    }
    for (k, v) in describe(reg, data) {
        line = line.field(&k, v);
    }
    line.emit();
}

/// A one-off note for a datagram the world drops before decoding.
pub fn log_dropped(dir: &str, why: &str, size: usize) {
    if log::enabled(Level::Info) {
        log::info(FH3_DATAGRAM)
            .field("dir", dir)
            .field("size", size)
            .field("dropped", why)
            .emit();
    }
}

/// A per-peer statistics line (the keepalive's round trip): not one per packet.
pub fn log_peer(peer: u8, rtt_ms: Option<u32>, pings: u32, pongs: u32) {
    if log::enabled(Level::Info) {
        log::info(FH3_DATAGRAM)
            .field("dir", "stat")
            .field("peer", peer)
            .field("rttMs", rtt_ms)
            .field("pings", pings)
            .field("pongs", pongs)
            .emit();
    }
}
