// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-only; see LICENSE and NOTICE.
//! The FH3 world's connection side and its capture log, driven with synthetic datagrams
//! (the spec's vectors V1-V5 as the client sends them), synthetic XUIDs and loopback addresses.

use std::{
    net::SocketAddr,
    sync::{Arc, Mutex},
};

use super::{
    Fh3World, capture,
    codec::{Body, Message, Packet, PacketBuilder, Registry},
    server::{self, Server},
};
use crate::{
    core::game::{Admit, GameEvent, GameWorld, Send},
    fh2::codec::fields::FieldValue,
};

const X1: u64 = 1_000_000_000_000_101;
const X2: u64 = 1_000_000_000_000_102;

#[derive(Default)]
struct Gate {
    denied: Mutex<Vec<u64>>,
    proving: Mutex<Vec<u64>>,
}

impl Admit for Gate {
    fn allowed(&self, xuid: u64, _from: SocketAddr, _kind: u8, _mono: u64) -> bool {
        !self.denied.lock().unwrap().contains(&xuid)
            && !self.proving.lock().unwrap().contains(&xuid)
    }
    fn proof_expected(&self, xuid: u64, _mono: u64) -> bool {
        self.proving.lock().unwrap().contains(&xuid)
    }
}

fn addr(port: u16) -> SocketAddr {
    SocketAddr::from(([127, 0, 0, 1], port))
}

fn s(text: &[u8]) -> FieldValue {
    FieldValue::Str(text.to_vec())
}

fn u(v: u32) -> FieldValue {
    FieldValue::U(v)
}

fn msg(id: u8, v: Vec<FieldValue>) -> Message {
    Message {
        id,
        body: Body::Fields(v),
    }
}

/// A client packet: `messages` with their classes, sequenced as `id`, acking `ack`.
fn packet(id: u16, ack: u16, messages: Vec<(Message, u8)>) -> Vec<u8> {
    let reg = Registry::fh3();
    let mut b = PacketBuilder::new(ack, 0);
    for (m, class) in &messages {
        b.push(&reg, m, *class).unwrap();
    }
    b.finish(id, None).unwrap()
}

fn open(xuid: u64, version: &[u8], title: &[u8], conn: u32) -> Message {
    msg(
        1,
        vec![
            FieldValue::U64(xuid),
            s(version),
            FieldValue::S(0),
            u(0),
            s(title),
            FieldValue::S(0),
            u(conn),
        ],
    )
}

fn open_ok(xuid: u64) -> Vec<u8> {
    packet(
        0,
        0xfffe,
        vec![(
            open(xuid, server::PROTOCOL_VERSION, server::GAME_TITLE, 1),
            2,
        )],
    )
}

struct Lab {
    server: Server,
    gate: Arc<Gate>,
}

impl Lab {
    fn new() -> Lab {
        crate::log::mute();
        let gate = Arc::new(Gate::default());
        Lab {
            server: Server::new(gate.clone(), 12, false),
            gate,
        }
    }

    fn receive(&mut self, data: &[u8], from: SocketAddr, now: u64) -> Vec<Vec<u8>> {
        self.server.receive(data, from, now);
        std::mem::take(&mut self.server.out)
            .into_iter()
            .map(|s: Send| {
                assert_eq!(s.to, from);
                s.data
            })
            .collect()
    }
}

fn unhex(s: &str) -> Vec<u8> {
    (0..s.len() / 2)
        .map(|i| u8::from_str_radix(&s[2 * i..2 * i + 2], 16).unwrap())
        .collect()
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

#[test]
fn open_connection_is_answered_with_the_specs_response() {
    let mut lab = Lab::new();
    // V1 names the synthetic XUID 0x0123456789ABCDEF
    let v1 = unhex(
        "0000feff0000000001330081f7e6d5c4b3a291001022a21a1a1818181800000000408cd8c2cee6d0d2e0000000000200000000",
    );
    let out = lab.receive(&v1, addr(5000), 10);
    // V2: id 0, ack 0, sender 1, echo 0, reason 0, peer 1, x 0
    assert_eq!(
        out,
        vec![unhex("00000000000000000119008000000000100000000000000000")]
    );
    assert_eq!(lab.server.handshaking(), 1);
    assert_eq!(lab.server.synced(), 0);
}

#[test]
fn response_ack_connects_and_is_acknowledged() {
    let mut lab = Lab::new();
    lab.receive(&open_ok(X1), addr(5000), 0);
    // V3: the client's Response with reason 7, its own sender and the server's as peer
    let v3 = packet(1, 0, vec![(msg(0, vec![u(1), u(0), u(7), u(1), u(0)]), 2)]);
    assert_eq!(
        v3,
        unhex("010000000000000001190080000000001e0000000000000000")
    );
    let out = lab.receive(&v3, addr(5000), 20);
    // the unsequenced sync completion, then the world's objects in a sequenced packet that acks
    // the client's id 1
    assert_eq!(out.len(), 2);
    let sync = Packet::decode(&out[0], &Registry::fh3(), false).unwrap();
    assert_eq!(sync.id, 0xffff);
    assert_eq!(
        sync.messages.iter().map(|m| m.id).collect::<Vec<_>>(),
        [3, 6]
    );
    let objects = Packet::decode(&out[1], &Registry::fh3(), false).unwrap();
    assert_eq!((objects.id, objects.ack), (1, 1));
    assert_eq!(lab.server.synced(), 1);
    assert_eq!(
        std::mem::take(&mut lab.server.events),
        vec![GameEvent::PeerSynced {
            xuid: X1,
            engine: "fh3",
            peer: 0
        }]
    );
}

#[test]
fn ping_is_answered_with_a_pong() {
    let mut lab = Lab::new();
    lab.receive(&open_ok(X1), addr(5000), 0);
    // V4 as a sequenced packet, so that the pong carries the ack of it
    let ping = packet(1, 0, vec![(msg(2, vec![FieldValue::S(1000)]), 4)]);
    let out = lab.receive(&ping, addr(5000), 77);
    let p = Packet::decode(&out[0], &Registry::fh3(), false).unwrap();
    assert_eq!((p.id, p.ack), (0xffff, 1));
    assert_eq!(p.messages[0].id, 5);
    assert_eq!(
        p.messages[0].body,
        Body::Fields(vec![FieldValue::S(1000), FieldValue::S(77)])
    );
}

#[test]
fn refusals_carry_the_specs_reasons() {
    let mut lab = Lab::new();
    let reply = |lab: &mut Lab, from, version: &[u8], title: &[u8], xuid, conn| {
        let data = packet(0, 0xfffe, vec![(open(xuid, version, title, conn), 2)]);
        let out = lab.receive(&data, from, 0);
        let p = Packet::decode(&out[0], &Registry::fh3(), false).unwrap();
        let Body::Fields(f) = &p.messages[0].body else {
            panic!()
        };
        (p.ack, f.clone())
    };
    let (ack, f) = reply(&mut lab, addr(1), b"DD540001", server::GAME_TITLE, X1, 9);
    assert_eq!(ack, 0);
    // reason 1 (version), the client's conn echoed as peer
    assert_eq!((&f[2], &f[3]), (&u(1), &u(9)));
    let (_, f) = reply(&mut lab, addr(1), server::PROTOCOL_VERSION, b"Other", X1, 9);
    assert_eq!(f[2], u(2));
    assert_eq!(lab.server.handshaking(), 0, "a refusal seats nobody");
    // the same XUID from another proven endpoint replaces its dead seat (no reason 3)
    lab.receive(&open_ok(X1), addr(2), 0);
    let out = lab.receive(&open_ok(X1), addr(3), 0);
    assert_eq!(out.len(), 1);
    assert_eq!(lab.server.handshaking(), 1);
}

#[test]
fn a_full_world_refuses_with_5() {
    let mut lab = Lab::new();
    lab.server = Server::new(lab.gate.clone(), 1, false);
    lab.receive(&open_ok(X1), addr(1), 0);
    let out = lab.receive(&open_ok(X2), addr(2), 0);
    let p = Packet::decode(&out[0], &Registry::fh3(), false).unwrap();
    let Body::Fields(f) = &p.messages[0].body else {
        panic!()
    };
    assert_eq!(f[2], u(5));
}

#[test]
fn admission_gates_the_open_and_a_proof_releases_it() {
    let mut lab = Lab::new();
    lab.gate.denied.lock().unwrap().push(X1);
    assert!(lab.receive(&open_ok(X1), addr(1), 0).is_empty());
    assert_eq!(lab.server.dropped, 1);
    // a held open is answered once the proof arrives
    lab.gate.proving.lock().unwrap().push(X2);
    assert!(lab.receive(&open_ok(X2), addr(2), 0).is_empty());
    assert_eq!(lab.server.handshaking(), 1);
    lab.gate.proving.lock().unwrap().clear();
    lab.server.tick(100);
    let out = std::mem::take(&mut lab.server.out);
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].to, addr(2));
}

#[test]
fn close_and_quiet_peers_leave() {
    let mut lab = Lab::new();
    let connect = |lab: &mut Lab, a: SocketAddr, x: u64| {
        lab.receive(&open_ok(x), a, 0);
        lab.receive(
            &packet(
                1,
                0,
                vec![(msg(0, vec![u(1), u(0), u(7), u(lab_conn(x)), u(0)]), 2)],
            ),
            a,
            0,
        );
        std::mem::take(&mut lab.server.events);
    };
    fn lab_conn(x: u64) -> u32 {
        if x == X1 { 1 } else { 2 }
    }
    connect(&mut lab, addr(1), X1);
    connect(&mut lab, addr(2), X2);
    assert_eq!(lab.server.synced(), 2);
    let close = packet(2, 0, vec![(msg(4, vec![u(1), u(0), u(1)]), 2)]);
    lab.receive(&close, addr(1), 5);
    assert_eq!(
        std::mem::take(&mut lab.server.events),
        vec![GameEvent::PeerLeft {
            xuid: X1,
            engine: "fh3",
            peer: 0,
            reason: "close"
        }]
    );
    lab.server.tick(server::QUIET_MS + 10);
    assert_eq!(lab.server.synced(), 0);
    assert!(matches!(
        lab.server.events[0],
        GameEvent::PeerLeft {
            reason: "timeout",
            ..
        }
    ));
}

#[test]
fn kick_and_close_all_send_a_close() {
    let mut lab = Lab::new();
    lab.receive(&open_ok(X1), addr(1), 0);
    assert_eq!(lab.server.kick(X1), 1);
    let out = std::mem::take(&mut lab.server.out);
    let p = Packet::decode(&out[0].data, &Registry::fh3(), false).unwrap();
    assert_eq!(p.messages[0].id, 4);
    lab.receive(&open_ok(X2), addr(2), 0);
    lab.server.close_all();
    assert_eq!(std::mem::take(&mut lab.server.out).len(), 1);
    assert!(lab.server.is_idle());
}

#[test]
fn the_world_glue_answers_and_drops_hook_frames() {
    crate::log::mute();
    let gate = Arc::new(Gate::default());
    let mut w = Fh3World {
        server: Server::new(gate, 12, false),
        activity: Some("freeroam"),
        is_player: true,
        host_xuid: X1,
    };
    let mut out = Vec::new();
    w.receive(&open_ok(X1), addr(1), 0, &mut out);
    assert_eq!(out.len(), 1);
    assert_eq!(w.handshaking(), 1);
    assert!(w.next_tick(crate::core::Profile::Private, 0).is_some());
    assert_eq!(w.spec(), serde_json::json!({"activity": "freeroam"}));
    assert_eq!(w.state()["engines"], serde_json::json!({"fh3": 0}));
    let before = w.dropped();
    // a hook side-channel frame is not FH3
    let mut framed = vec![0, 1, 0, 0, 0x21, 0x12, 0xa4, 0x42];
    framed.extend([0u8; 12]);
    assert!(crate::stun::is_framed(&framed));
    w.receive(&framed, addr(9), 1, &mut out);
    assert_eq!(w.dropped(), before + 1);
}

#[test]
fn the_capture_decodes_a_datagram_into_id_name_size_and_fields() {
    let reg = Registry::fh3();
    let v1 = unhex(
        "0000feff0000000001330081f7e6d5c4b3a291001022a21a1a1818181800000000408cd8c2cee6d0d2e0000000000200000000",
    );
    let d = capture::describe(&reg, &v1);
    assert_eq!(d["size"], 51);
    assert_eq!(d["header"]["ack"], 0xfffe);
    let m = &d["messages"][0];
    assert_eq!(
        (m["id"].clone(), m["name"].clone()),
        (1.into(), "OpenConnection".into())
    );
    // 401 bits in all, 88 of them the header
    assert_eq!(m["bits"], 313);
    // the XUID is not shown
    assert_eq!(m["fields"][0], "<u64>");
    assert_eq!(m["fields"][1], "DD540000");
    // the whole datagram is in the line (dev capture build)
    assert_eq!(d["raw"], hex(&v1));
    // a field value in a plain message
    let ping = packet(0xffff, 0, vec![(msg(2, vec![FieldValue::S(5)]), 4)]);
    assert_eq!(
        capture::describe(&reg, &ping)["messages"][0]["fields"][0],
        5
    );
    // a body that does not decode keeps the raw datagram
    let mut bad = unhex("ffff010001000000011f000e060000803f0000004000004040408866442200");
    bad.truncate(20);
    let d = capture::describe(&reg, &bad);
    assert!(
        d.contains_key("error") || d.contains_key("unparsed"),
        "{d:?}"
    );
    assert!(d.contains_key("raw"));
}
