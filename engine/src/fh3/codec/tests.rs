// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-only; see LICENSE and NOTICE.
//! The codec against the spec's twelve synthetic vectors (E-nerdcore §7.3) and its tables.
//! The vectors were built from the spec's layouts, not captured from a game.

use super::{
    BitRun, BitWriter, CodecError, Message, Packet, PacketBuilder, PacketHeader, Tail,
    object::{MSG_OBJECT_CREATE, MSG_OBJECT_DELETE, OWNER_BITS, ObjectMessage},
    registry::{Body, BodyKind, FH3_MESSAGES, MAX_MESSAGE_ID, Registry},
};
use crate::fh2::codec::{
    fields::{Field, FieldValue, fixed_bits},
    object::{KeyKind, ObjectKey},
};

const XUID: u64 = 0x0123_4567_89AB_CDEF;

fn unhex(s: &str) -> Vec<u8> {
    (0..s.len() / 2)
        .map(|i| u8::from_str_radix(&s[2 * i..2 * i + 2], 16).unwrap())
        .collect()
}

fn reg() -> Registry {
    Registry::fh3()
}

fn own(id: u32) -> ObjectKey {
    ObjectKey {
        kind: KeyKind::Own,
        id,
    }
}

fn fields(m: &Message) -> &[FieldValue] {
    match &m.body {
        Body::Fields(v) => v,
        other => panic!("not a field body: {other:?}"),
    }
}

fn s(text: &str) -> FieldValue {
    FieldValue::Str(text.as_bytes().to_vec())
}

/// A packet of one message sent like the engine does: built, closed with `id`.
fn build(ack: u16, ack_bits: u32, id: u16, msgs: &[(u8, Vec<FieldValue>, u8)]) -> Vec<u8> {
    let reg = reg();
    let mut b = PacketBuilder::new(ack, ack_bits);
    for (mid, values, class) in msgs {
        let m = Message {
            id: *mid,
            body: Body::Fields(values.clone()),
        };
        b.push(&reg, &m, *class).unwrap();
    }
    b.finish(id, None).unwrap()
}

/// Decodes and checks the datagram re-encodes to the same bytes.
fn decode_exact(bytes: &[u8]) -> Packet {
    let p = Packet::decode(bytes, &reg(), false).unwrap();
    assert!(matches!(p.tail, Tail::Voice(_)), "{:?}", p.tail);
    assert_eq!(p.encode(&reg()).unwrap(), bytes);
    p
}

const V1: &str = "0000feff0000000001330081f7e6d5c4b3a291001022a21a1a1818181800000000408cd8c2cee6d0d2e0000000000200000000";

#[test]
fn v1_client_open_connection() {
    let bytes = unhex(V1);
    assert_eq!((bytes.len(), 401usize.div_ceil(8)), (51, 51));
    let h = PacketHeader::parse(&bytes).unwrap();
    assert_eq!((h.id, h.ack, h.ack_bits), (0, 0xfffe, 0));
    assert_eq!((h.count, h.checksummed, h.size), (1, false, 51));
    // the connect-only window accepts it
    let p = Packet::decode(&bytes, &reg(), true).unwrap();
    assert_eq!(p.messages.len(), 1);
    assert_eq!(p.messages[0].id, 1);
    assert_eq!(
        fields(&p.messages[0]),
        [
            FieldValue::U64(XUID),
            s("DD540000"),
            FieldValue::S(0),
            FieldValue::U(0),
            s("Flagship"),
            FieldValue::S(0),
            FieldValue::U(1),
        ]
    );
    assert_eq!(p.encode(&reg()).unwrap(), bytes);
}

fn response(sender: u32, echo: u32, reason: u32, peer: u32, x: u32) -> Vec<FieldValue> {
    [sender, echo, reason, peer, x]
        .into_iter()
        .map(FieldValue::U)
        .collect()
}

#[test]
fn v2_server_open_connection_response() {
    let bytes = build(0, 0, 0, &[(0, response(1, 0, 0, 1, 0), 2)]);
    assert_eq!(
        bytes,
        unhex("00000000000000000119008000000000100000000000000000")
    );
    assert_eq!(bytes.len(), 25);
    let p = decode_exact(&bytes);
    assert_eq!(fields(&p.messages[0]), response(1, 0, 0, 1, 0).as_slice());
}

#[test]
fn v3_client_response_ack() {
    let bytes = build(0, 0, 1, &[(0, response(1, 0, 7, 1, 0), 2)]);
    assert_eq!(
        bytes,
        unhex("010000000000000001190080000000001e0000000000000000")
    );
    let p = decode_exact(&bytes);
    assert_eq!(p.id, 1);
    assert_eq!(fields(&p.messages[0])[2], FieldValue::U(7));
}

#[test]
fn v4_unsequenced_ping() {
    let bytes = build(1, 1, 0xffff, &[(2, vec![FieldValue::S(1000)], 4)]);
    assert_eq!(bytes, unhex("ffff01000100000001100002f4010000"));
    let p = decode_exact(&bytes);
    assert_eq!((p.id, p.ack, p.ack_bits), (0xffff, 1, 1));
    assert_eq!(fields(&p.messages[0]), [FieldValue::S(1000)]);
}

#[test]
fn v5_unsequenced_pong() {
    let bytes = build(
        1,
        1,
        0xffff,
        &[(5, vec![FieldValue::S(1000), FieldValue::S(2000)], 4)],
    );
    assert_eq!(bytes, unhex("ffff01000100000001140005f4010000e8030000"));
    let p = decode_exact(&bytes);
    assert_eq!(
        fields(&p.messages[0]),
        [FieldValue::S(1000), FieldValue::S(2000)]
    );
}

#[test]
fn v6_time_sync_and_sync_done() {
    let bytes = build(
        1,
        1,
        1,
        &[
            (3, vec![FieldValue::U(1), FieldValue::U(5000)], 2),
            (6, vec![FieldValue::U(0)], 1),
        ],
    );
    assert_eq!(
        bytes,
        unhex("0100010001000000021700830000c40900000300000000")
    );
    let p = decode_exact(&bytes);
    assert_eq!(p.messages.iter().map(|m| m.id).collect::<Vec<_>>(), [3, 6]);
    assert_eq!(
        fields(&p.messages[0]),
        [FieldValue::U(1), FieldValue::U(5000)]
    );
}

fn payload(vars: &[(u32, u8, u32, u8)]) -> BitRun {
    let mut w = BitWriter::new();
    for (id, id_bits, value, bits) in vars {
        w.write(*id, *id_bits).unwrap();
        w.write(*value, *bits).unwrap();
    }
    w.into_run()
}

fn object_packet(id: u16, m: ObjectMessage, class: u8) -> Vec<u8> {
    let reg = reg();
    let mut b = PacketBuilder::new(1, 1);
    let msg = Message {
        id: m.message_id(),
        body: Body::Object(m),
    };
    b.push(&reg, &msg, class).unwrap();
    b.finish(id, None).unwrap()
}

#[test]
fn v7_object_create_console_synced() {
    // ConsoleSynced: 4-bit variable ids; var 5 RenderReady and var 10 SessionEntryFinalised
    let create = ObjectMessage::Create {
        router: 3,
        key: own(1),
        type_index: 0,
        seq: 1,
        payload: payload(&[(5, 4, 1, 1), (10, 4, 1, 1)]),
    };
    let bytes = object_packet(2, create.clone(), 1);
    assert_eq!(bytes, unhex("02000100010000000112008941204001a81a"));
    let p = decode_exact(&bytes);
    assert_eq!(p.messages[0].id, MSG_OBJECT_CREATE);
    assert_eq!(p.messages[0].body, Body::Object(create));
    let Body::Object(ObjectMessage::Create { payload, .. }) = &p.messages[0].body else {
        panic!()
    };
    assert_eq!(payload.len(), 10);
    let mut r = payload.reader();
    for var in [5, 10] {
        assert_eq!((r.read(4).unwrap(), r.read_bool().unwrap()), (var, true));
    }
}

#[test]
fn v8_object_delete() {
    let delete = ObjectMessage::Delete {
        router: 3,
        key: own(1),
        seq: 2,
    };
    let bytes = object_packet(3, delete.clone(), 1);
    assert_eq!(bytes, unhex("0300010001000000010f0087414000"));
    let p = decode_exact(&bytes);
    assert_eq!(p.messages[0].id, MSG_OBJECT_DELETE);
    assert_eq!(p.messages[0].body, Body::Object(delete));
}

#[test]
fn v9_object_create_session_host_synced() {
    // router 6: a 2-bit key, a 3-bit type; SessionHostSynced has 5-bit variable ids
    let create = ObjectMessage::Create {
        router: 6,
        key: own(0),
        type_index: 0,
        seq: 1,
        payload: payload(&[(11, 5, 2, 4), (13, 5, 0, 2)]),
    };
    let bytes = object_packet(4, create.clone(), 1);
    assert_eq!(bytes, unhex("04000100010000000113000903088000963400"));
    let p = decode_exact(&bytes);
    assert_eq!(p.messages[0].body, Body::Object(create));
}

/// The bit offset of every field of a fixed-width layout.
fn offsets(layout: &[Field]) -> Vec<usize> {
    let mut at = 0;
    layout
        .iter()
        .map(|f| {
            let here = at;
            at += fixed_bits(std::slice::from_ref(f)).unwrap();
            here
        })
        .collect()
}

fn layout_of(id: u8) -> &'static [Field] {
    match FH3_MESSAGES[usize::from(id)].body {
        BodyKind::Fields(l) => l,
        BodyKind::Object => panic!("object message"),
    }
}

fn vec3(x: f32, y: f32, z: f32) -> FieldValue {
    FieldValue::Vec3([x.to_bits(), y.to_bits(), z.to_bits()])
}

/// CarPredictionFull's body as the spec's V10 builds it: lead (1, 2, 3), the state's position
/// (10, 20, 30) at body bit 550, the 5-bit universe 4 at bit 752, `a` 0, the stamp.
fn car_full_values() -> Vec<FieldValue> {
    let layout = layout_of(22);
    let off = offsets(layout);
    let mut v = vec![FieldValue::Key(own(3))];
    for f in layout {
        // a zero value of each field's kind
        v.push(match f {
            Field::U(_) => FieldValue::U(0),
            Field::S(_) => FieldValue::S(0),
            Field::Vec3 => vec3(0.0, 0.0, 0.0),
            _ => panic!("{f:?}"),
        });
    }
    // body-bit offsets inside the layout (the layout starts at the lead, bit 0)
    let at = |bit: usize| off.iter().position(|o| *o == bit).unwrap() + 1;
    v[at(0)] = vec3(1.0, 2.0, 3.0);
    let pos = at(550);
    assert_eq!(layout[pos - 1], Field::U(32));
    for (i, x) in [10.0f32, 20.0, 30.0].into_iter().enumerate() {
        v[pos + i] = FieldValue::U(x.to_bits());
    }
    let u5 = at(752);
    assert_eq!(layout[u5 - 1], Field::U(5));
    v[u5] = FieldValue::U(4);
    let stamp = at(809);
    assert_eq!(layout[stamp - 1], Field::U(32));
    v[stamp] = FieldValue::U(0x1122_3344);
    v
}

#[test]
fn v10_car_prediction_full() {
    let layout = layout_of(22);
    assert_eq!(fixed_bits(layout), Some(841));
    let bytes = build(1, 1, 0xffff, &[(22, car_full_values(), 4)]);
    assert_eq!(bytes.len(), 119);
    // 88 header + 7 id + 9 plain key + 841 body bits
    assert_eq!(88 + 7 + 9 + 841, 945);
    let p = decode_exact(&bytes);
    assert_eq!(p.messages[0].id, 22);
    let v = fields(&p.messages[0]);
    assert_eq!(v[0], FieldValue::Key(own(3)));
    assert_eq!(v[1], vec3(1.0, 2.0, 3.0));
    assert_eq!(v.last(), Some(&FieldValue::U(0x1122_3344)));
    // the spec's marked bits: the stamp is the last 32 bits, the position at 550
    let off = offsets(layout);
    assert_eq!(off[layout.len() - 1], 809);
    assert!(off.contains(&550) && off.contains(&752));
}

#[test]
fn v11_car_prediction_invisible() {
    let values = vec![
        FieldValue::Key(own(3)),
        vec3(1.0, 2.0, 3.0),
        FieldValue::U(0),
        FieldValue::U(0),
        FieldValue::U(4),
        FieldValue::U(0x1122_3344),
    ];
    let bytes = build(1, 1, 0xffff, &[(14, values.clone(), 4)]);
    assert_eq!(
        bytes,
        unhex("ffff010001000000011f000e060000803f0000004000004040408866442200")
    );
    assert_eq!(fixed_bits(layout_of(14)), Some(137));
    let p = decode_exact(&bytes);
    assert_eq!(fields(&p.messages[0]), values.as_slice());
}

#[test]
fn v12_checksum_framing() {
    let bytes = unhex("ffff010001000000811600050002f4010000ba4f24b4");
    let h = PacketHeader::parse(&bytes).unwrap();
    assert!(h.checksummed);
    assert_eq!((h.count, h.size), (1, 22));
    let p = decode_exact(&bytes);
    assert!(p.checksummed);
    assert_eq!(p.messages[0].id, 2);
    assert_eq!(fields(&p.messages[0]), [FieldValue::S(1000)]);
    // the CRC is zlib's crc32 of the five message bytes
    assert_eq!(super::packet::crc32(&bytes[13..18]), 0xb424_4fba);
    // a flipped CRC bit ends the packet at that message
    let mut bad = bytes.clone();
    bad[21] ^= 1;
    let p = Packet::decode(&bad, &reg(), false).unwrap();
    assert!(p.messages.is_empty());
    assert!(matches!(
        p.tail,
        Tail::Unparsed {
            error: CodecError::Checksum,
            ..
        }
    ));
}

#[test]
fn table_has_106_rows_in_id_order() {
    assert_eq!(FH3_MESSAGES.len(), 106);
    assert_eq!(MAX_MESSAGE_ID, 105);
    for (i, spec) in FH3_MESSAGES.iter().enumerate() {
        assert_eq!(usize::from(spec.id), i, "{}", spec.name);
    }
    let names: Vec<_> = FH3_MESSAGES[..7].iter().map(|m| m.name).collect();
    assert_eq!(
        names,
        [
            "OpenConnectionResponse",
            "OpenConnection",
            "Ping",
            "TimeSync",
            "CloseConnection",
            "Pong",
            "ConnectionSyncDone"
        ]
    );
    assert_eq!(FH3_MESSAGES[22].name, "CarPredictionFull");
    assert_eq!(FH3_MESSAGES[105].name, "ClientTrafficStationary");
}

#[test]
fn spec_body_sizes() {
    // the five server traffic bodies keep their sizes (314, 200, 72, 330, 185)
    for (id, bits) in [(16, 314), (19, 200), (104, 72), (103, 330), (100, 185)] {
        assert_eq!(
            fixed_bits(layout_of(id)),
            Some(bits),
            "{}",
            FH3_MESSAGES[id as usize].name
        );
    }
    // car prediction: Full 841 after its key, Min 226, Invisible 137, Copter 128, AiSimulation 721
    for (id, bits) in [(22, 841), (21, 226), (14, 137), (20, 128), (18, 721)] {
        assert_eq!(
            fixed_bits(layout_of(id)),
            Some(bits),
            "{}",
            FH3_MESSAGES[id as usize].name
        );
    }
    // the car state alone is 681 bits (65 fields) inside Full
    assert_eq!(841 - 96 - 64, 681);
    assert_eq!(layout_of(22).len(), 1 + 65 + 2);
}

#[test]
fn routed_keys_and_unverified_notes() {
    for id in [14u8, 17, 18, 20, 21, 22, 37, 63, 95] {
        assert_eq!(FH3_MESSAGES[usize::from(id)].routed, Some(7), "{id}");
    }
    for id in [46u8, 48, 51, 54, 57, 60, 67, 73, 79] {
        assert_eq!(FH3_MESSAGES[usize::from(id)].routed, Some(2), "{id}");
    }
    let marked: Vec<u8> = FH3_MESSAGES
        .iter()
        .filter(|m| m.unverified.is_some())
        .map(|m| m.id)
        .collect();
    assert_eq!(marked, [11, 13]);
}

#[test]
fn every_layout_round_trips() {
    // a zero-valued body of every field message encodes and decodes to itself
    fn zero(f: &Field) -> FieldValue {
        match f {
            Field::U(_) => FieldValue::U(0),
            Field::S(_) => FieldValue::S(0),
            Field::Bool => FieldValue::Bool(false),
            Field::F32 => FieldValue::F32(0),
            Field::Vec3 => FieldValue::Vec3([0; 3]),
            Field::U64 => FieldValue::U64(0),
            Field::Blob64 => FieldValue::Blob64(vec![0; 8]),
            Field::Raw(n) => FieldValue::Raw(
                BitRun::from_bytes(&vec![0; usize::from(*n).div_ceil(8)], usize::from(*n)).unwrap(),
            ),
            Field::Str(_) => FieldValue::Str(b"ab".to_vec()),
            Field::Key(_) => FieldValue::Key(ObjectKey {
                kind: KeyKind::B { owner: 11 },
                id: 5,
            }),
            Field::Repeat { item, .. } => {
                FieldValue::Repeat(vec![item.iter().map(zero).collect(); 2])
            }
        }
    }
    let reg = reg();
    for spec in &FH3_MESSAGES {
        let BodyKind::Fields(layout) = spec.body else {
            continue;
        };
        let mut values = Vec::new();
        if spec.routed.is_some() {
            values.push(FieldValue::Key(own(1)));
        }
        values.extend(layout.iter().map(zero));
        let m = Message {
            id: spec.id,
            body: Body::Fields(values),
        };
        let mut w = BitWriter::new();
        m.write(&reg, &mut w)
            .unwrap_or_else(|e| panic!("{}: {e}", spec.name));
        let run = w.into_run();
        let mut r = run.reader();
        let back =
            Message::read(&reg, &mut r, false).unwrap_or_else(|e| panic!("{}: {e}", spec.name));
        assert_eq!(back, m, "{}", spec.name);
        assert_eq!(r.remaining(), 0, "{}", spec.name);
    }
}

#[test]
fn kind_b_key_has_a_four_bit_owner() {
    let key = ObjectKey {
        kind: KeyKind::B { owner: 9 },
        id: 4,
    };
    let mut w = BitWriter::new();
    key.write_with_owner(&mut w, 7, OWNER_BITS).unwrap();
    // two flags, 7 id bits, 4 owner bits
    assert_eq!(w.len(), 13);
    let run = w.into_run();
    assert_eq!(
        ObjectKey::read_with_owner(&mut run.reader(), 7, OWNER_BITS).unwrap(),
        key
    );
    // an owner of 16 or more does not fit
    let wide = ObjectKey {
        kind: KeyKind::B { owner: 16 },
        id: 4,
    };
    assert!(
        wide.write_with_owner(&mut BitWriter::new(), 7, OWNER_BITS)
            .is_err()
    );
}

#[test]
fn ids_above_105_and_non_connect_ids_are_refused() {
    let reg = reg();
    let mut w = BitWriter::new();
    w.write(106, 7).unwrap();
    let run = w.into_run();
    assert_eq!(
        Message::read(&reg, &mut run.reader(), false),
        Err(CodecError::MessageId(106))
    );
    // a car message in the connect-only window
    let bytes = build(1, 1, 0xffff, &[(22, car_full_values(), 4)]);
    let p = Packet::decode(&bytes, &reg, true).unwrap();
    assert!(p.messages.is_empty());
    assert!(matches!(
        p.tail,
        Tail::Unparsed {
            msg_id: Some(22),
            error: CodecError::Unparsed(22),
            ..
        }
    ));
}

#[test]
fn needs_updates_walks_single_type_routers_only() {
    let reg = reg();
    let m = Message {
        id: 13,
        body: Body::Object(ObjectMessage::NeedsUpdates {
            router: 3,
            key: own(2),
            entries: vec![(false, false, 5), (false, false, 11)],
        }),
    };
    let mut w = BitWriter::new();
    m.write(&reg, &mut w).unwrap();
    let run = w.into_run();
    assert_eq!(Message::read(&reg, &mut run.reader(), false).unwrap(), m);
    // router 6 holds four types: the id width is not known
    let mut w = BitWriter::new();
    w.write(13, 7).unwrap();
    w.write(6, 5).unwrap();
    w.write(0, 8).unwrap();
    let run = w.into_run();
    assert_eq!(
        Message::read(&reg, &mut run.reader(), false),
        Err(CodecError::Unparsed(13))
    );
}

#[test]
fn needs_updates_is_sized_by_the_objects_type_when_the_reader_knows_it() {
    use super::object::{MSG_NEEDS_UPDATES, object_type};
    let reg = reg();
    // router 6 holds four types; the key was created as GameOptionsSynced (type 1: 10-bit ids)
    let key = own(0);
    let m = Message {
        id: MSG_NEEDS_UPDATES,
        body: Body::Object(ObjectMessage::NeedsUpdates {
            router: 6,
            key,
            entries: vec![(false, false, 700)],
        }),
    };
    let mut w = BitWriter::new();
    // by hand: the writer cannot size it without the type either
    w.write(u32::from(MSG_NEEDS_UPDATES), 7).unwrap();
    w.write(6, 5).unwrap();
    key.write_with_owner(&mut w, 2, OWNER_BITS).unwrap();
    w.write(1, 16).unwrap();
    w.write(0, 2).unwrap();
    w.write(700, object_type(6, 1).unwrap().var_id_bits)
        .unwrap();
    let run = w.into_run();
    assert!(Message::read(&reg, &mut run.reader(), false).is_err());
    let lookup = |router: u8, k: &ObjectKey| (router == 6 && *k == key).then_some(1);
    let back = Message::read_with(&reg, &mut run.reader(), false, &lookup).unwrap();
    assert_eq!(back, m);
}

#[test]
fn client_traffic_message_type_13_matches_the_specs_vectors() {
    // 101: s32 seq, the traffic struct (u5 u8 s14 u8 bool), u2 epoch, u4 type: 81 bits with its id
    let traffic = |epoch: u32, a, b, kind: u32| {
        let m = Message {
            id: 101,
            body: Body::Fields(vec![
                FieldValue::S(0),
                FieldValue::U(a),
                FieldValue::U(b),
                FieldValue::S(-1),
                FieldValue::U(0),
                FieldValue::Bool(false),
                FieldValue::U(epoch),
                FieldValue::U(kind),
            ]),
        };
        let mut w = BitWriter::new();
        m.write(&reg(), &mut w).unwrap();
        assert_eq!(w.len(), 81);
        w.into_bytes()
    };
    assert_eq!(traffic(0, 31, 255, 13), unhex("6500000080ffffff03a001"));
    assert_eq!(traffic(1, 31, 255, 13), unhex("6500000080ffffff03a801"));
    assert_eq!(traffic(2, 31, 255, 13), unhex("6500000080ffffff03b001"));
    // type 0 with b = 0 (the pending count)
    assert_eq!(traffic(0, 31, 0, 0), unhex("65000000800ff0ff030000"));
    // the datagram carrying the first row: id 3, ack 20, ackBits 0x3ffff
    let m = Message {
        id: 101,
        body: Body::Fields(vec![
            FieldValue::S(0),
            FieldValue::U(31),
            FieldValue::U(255),
            FieldValue::S(-1),
            FieldValue::U(0),
            FieldValue::Bool(false),
            FieldValue::U(0),
            FieldValue::U(13),
        ]),
    };
    let mut b = PacketBuilder::new(20, 0x3ffff);
    b.push(&reg(), &m, 1).unwrap();
    assert_eq!(
        b.finish(3, None).unwrap(),
        unhex("03001400ffff03000116006500000080ffffff03a001")
    );
    // the capture's first ServerTrafficMessage: type 7, 31, 255, 286, 0, false, seq 0 (79 bits)
    let m = Message {
        id: 104,
        body: Body::Fields(vec![
            FieldValue::U(7),
            FieldValue::U(31),
            FieldValue::U(255),
            FieldValue::S(286),
            FieldValue::U(0),
            FieldValue::Bool(false),
            FieldValue::S(0),
        ]),
    };
    let mut w = BitWriter::new();
    m.write(&reg(), &mut w).unwrap();
    assert_eq!(w.len(), 79);
    assert_eq!(w.into_bytes(), unhex("e8fbff1e010000000000"));
}
