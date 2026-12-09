// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-only; see LICENSE and NOTICE.
//! The join and the presence rules (spec §join), driven with synthetic clients: each rule of the
//! brief has its test, and one run has two clients see each other (the car object before its
//! predictions).

use std::{collections::BTreeMap, net::SocketAddr, sync::Arc};

use super::{
    codec::{
        BitRun, BitWriter, Body, Message, Packet, PacketBuilder, Registry,
        object::ObjectMessage,
        synced::{Kind, schema},
    },
    server::{self, Server},
};
use crate::{
    core::game::Admit,
    fh2::codec::{
        fields::FieldValue,
        object::{KeyKind, ObjectKey},
        reliable::ReceiveState,
    },
};

struct Open;

impl Admit for Open {
    fn allowed(&self, _xuid: u64, _from: SocketAddr, _kind: u8, _mono: u64) -> bool {
        true
    }
    fn proof_expected(&self, _xuid: u64, _mono: u64) -> bool {
        false
    }
}

const X: [u64; 3] = [
    1_000_000_000_000_201,
    1_000_000_000_000_202,
    1_000_000_000_000_203,
];

fn addr(i: usize) -> SocketAddr {
    SocketAddr::from(([127, 0, 0, 1], 6000 + i as u16))
}

/// A synthetic client: its endpoint, ids and what it has received.
struct Client {
    addr: SocketAddr,
    /// The server's, from its Response.
    server_conn: u32,
    next_id: u16,
    rx: ReceiveState,
}

type Out = Vec<(SocketAddr, Packet)>;

struct Lab {
    server: Server,
    clients: Vec<Client>,
    now: u64,
    /// Every datagram the server sent, decoded, in order.
    log: Out,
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

fn obj(o: ObjectMessage) -> Message {
    Message {
        id: o.message_id(),
        body: Body::Object(o),
    }
}

fn plain(id: u32) -> ObjectKey {
    ObjectKey {
        kind: KeyKind::Own,
        id,
    }
}

/// A variable's value as its raw bits (an integer in at most 32 bits, or the 64-bit `v`).
fn val(router: u8, id: u32, v: u64) -> (u32, BitRun) {
    let var = schema(router, 0).unwrap().var(id).unwrap();
    let mut w = BitWriter::new();
    match var.kind {
        Kind::Bits(64) => w.write_u64(v).unwrap(),
        Kind::Bits(n) => w.write(v as u32, n as u8).unwrap(),
        Kind::Str { .. } => panic!("a string"),
    }
    (id, w.into_run())
}

fn payload(router: u8, vars: &[(u32, BitRun)]) -> BitRun {
    let map: BTreeMap<u32, BitRun> = vars.iter().cloned().collect();
    schema(router, 0).unwrap().encode(map.iter()).unwrap()
}

fn player_payload(xuid: u64, extra: &[(u32, BitRun)]) -> BitRun {
    let mut vars = vec![val(1, 61, xuid)];
    vars.extend_from_slice(extra);
    payload(1, &vars)
}

fn create(router: u8, id: u32, seq: u8, p: BitRun) -> Message {
    obj(ObjectMessage::Create {
        router,
        key: plain(id),
        type_index: 0,
        seq,
        payload: p,
    })
}

/// A CarPredictionFull body for the car `id`: zeros, the stamp last.
fn car_full(id: u32, stamp: u32) -> Message {
    let BodyKindFields(layout) = BodyKindFields::of(22);
    let mut v = vec![FieldValue::Key(plain(id))];
    for f in layout {
        use crate::fh2::codec::fields::Field;
        v.push(match f {
            Field::U(_) => u(0),
            Field::S(_) => FieldValue::S(0),
            Field::Vec3 => FieldValue::Vec3([0; 3]),
            other => panic!("{other:?}"),
        });
    }
    *v.last_mut().unwrap() = u(stamp);
    msg(22, v)
}

struct BodyKindFields(&'static [crate::fh2::codec::fields::Field]);

impl BodyKindFields {
    fn of(id: u8) -> BodyKindFields {
        match super::codec::registry::FH3_MESSAGES[usize::from(id)].body {
            super::codec::registry::BodyKind::Fields(l) => BodyKindFields(l),
            _ => panic!(),
        }
    }
}

impl Lab {
    fn new(leader: bool) -> Lab {
        crate::log::mute();
        Lab {
            server: Server::new(Arc::new(Open), 12, leader),
            clients: Vec::new(),
            now: 1000,
            log: Vec::new(),
        }
    }

    /// Decodes what the server sent since the last call, updating each client's acks.
    fn collect(&mut self) -> Out {
        let reg = Registry::fh3();
        let mut out = Vec::new();
        for s in std::mem::take(&mut self.server.out) {
            let p = Packet::decode(&s.data, &reg, false).unwrap();
            if let Some(c) = self.clients.iter_mut().find(|c| c.addr == s.to) {
                c.rx.accept(p.id);
            }
            out.push((s.to, p));
        }
        self.log.extend(out.clone());
        out
    }

    fn send(&mut self, c: usize, msgs: Vec<Message>) -> Out {
        let reg = Registry::fh3();
        let cl = &mut self.clients[c];
        let (ack, bits) = cl.rx.ack();
        let mut b = PacketBuilder::new(ack, bits);
        for m in &msgs {
            let class = reg.get(m.id).unwrap().send_class();
            b.push(&reg, m, class).unwrap();
        }
        let id = if b.needs_ack() {
            cl.next_id += 1;
            cl.next_id - 1
        } else {
            0xffff
        };
        let data = b.finish(id, None).unwrap();
        let from = cl.addr;
        self.now += 5;
        self.server.receive(&data, from, self.now);
        self.collect()
    }

    /// Opens and acks a connection of client `i` (its attempt id `conn`); what the server sent
    /// after the ack.
    fn connect_with(&mut self, i: usize, conn: u32) -> Out {
        self.clients.push(Client {
            addr: addr(i),
            server_conn: 0,
            next_id: 0,
            rx: ReceiveState::new(),
        });
        let c = self.clients.len() - 1;
        let open = open_message(X[i], conn);
        let out = self.send(c, vec![open]);
        let (_, p) = out.iter().find(|(a, _)| *a == addr(i)).unwrap();
        let Body::Fields(f) = &p.messages[0].body else {
            panic!()
        };
        assert_eq!(
            (&f[2], &f[3]),
            (&u(0), &u(conn)),
            "accepted, the client's id echoed"
        );
        let FieldValue::U(server_conn) = f[0] else {
            panic!()
        };
        self.clients[c].server_conn = server_conn;
        self.send(
            c,
            vec![msg(0, vec![u(conn), u(0), u(7), u(server_conn), u(0)])],
        )
    }

    fn connect(&mut self, i: usize) -> Out {
        self.connect_with(i, 1)
    }

    /// Everything of `out` sent to client `i`, as messages.
    fn to(out: &Out, i: usize) -> Vec<&Message> {
        out.iter()
            .filter(|(a, _)| *a == addr(i))
            .flat_map(|(_, p)| p.messages.iter())
            .collect()
    }
}

fn open_message(xuid: u64, conn: u32) -> Message {
    msg(
        1,
        vec![
            FieldValue::U64(xuid),
            FieldValue::Str(server::PROTOCOL_VERSION.to_vec()),
            FieldValue::S(0),
            u(0),
            FieldValue::Str(server::GAME_TITLE.to_vec()),
            FieldValue::S(0),
            u(conn),
        ],
    )
}

fn creates<'a>(msgs: &[&'a Message]) -> Vec<&'a ObjectMessage> {
    msgs.iter()
        .filter_map(|m| match &m.body {
            Body::Object(o) => Some(o),
            _ => None,
        })
        .collect()
}

fn ids_of(router: u8, p: &BitRun) -> Vec<u32> {
    schema(router, 0)
        .unwrap()
        .decode(p)
        .unwrap()
        .into_iter()
        .map(|(id, _)| id)
        .collect()
}

#[test]
fn the_connect_echoes_the_clients_attempt_id_not_a_constant() {
    let mut lab = Lab::new(false);
    lab.connect_with(0, 7);
    // the server's id differs from the client's and ConnectionSyncDone repeats it
    let out = lab.log.clone();
    let done = Lab::to(&out, 0)
        .into_iter()
        .find(|m| m.id == 6)
        .expect("ConnectionSyncDone");
    assert_eq!(done.body, Body::Fields(vec![u(lab.clients[0].server_conn)]));
}

#[test]
fn a_connected_client_gets_the_sync_the_host_and_the_weather() {
    let mut lab = Lab::new(false);
    let out = lab.connect(0);
    let msgs = Lab::to(&out, 0);
    // unsequenced TimeSync (round 0) and ConnectionSyncDone in one packet
    let sync = out
        .iter()
        .find(|(_, p)| p.messages.iter().any(|m| m.id == 3))
        .unwrap();
    assert_eq!(sync.1.id, 0xffff);
    assert_eq!(
        sync.1.messages[0].body,
        Body::Fields(vec![u(0), u(lab.now as u32)])
    );
    // the host object, router 6 type 0, plain key 0: the spec's V9 payload (LobbyType 2,
    // PrivacyMode 0); and the weather of universe 29 with WaitingForSettings 0
    let objs = creates(&msgs);
    assert_eq!(objs.len(), 2);
    let ObjectMessage::Create {
        router,
        key,
        type_index,
        payload: host,
        ..
    } = objs[0]
    else {
        panic!()
    };
    assert_eq!((*router, *key, *type_index), (6, plain(0), 0));
    let mut w = BitWriter::new();
    for (id, bits, v, vb) in [(11u32, 5u8, 2u32, 4u8), (13, 5, 0, 2)] {
        w.write(id, bits).unwrap();
        w.write(v, vb).unwrap();
    }
    assert_eq!(*host, w.into_run());
    let ObjectMessage::Create {
        router,
        key,
        type_index,
        payload: weather,
        ..
    } = objs[1]
    else {
        panic!()
    };
    assert_eq!((*router, *key, *type_index), (10, plain(0), 0));
    let mut w = BitWriter::new();
    w.write(7, 5).unwrap();
    w.write(0, 1).unwrap();
    w.write(8, 5).unwrap();
    w.write(29, 5).unwrap();
    assert_eq!(*weather, w.into_run());
    assert_eq!(lab.server.synced(), 1);
}

#[test]
fn the_three_lobby_options_objects_are_never_sent() {
    let mut lab = Lab::new(false);
    lab.connect(0);
    lab.send(0, vec![create(1, 1, 0, player_payload(X[0], &[]))]);
    lab.send(0, vec![msg(98, vec![])]);
    lab.connect(1);
    lab.send(1, vec![msg(98, vec![])]);
    for (_, p) in &lab.log {
        for m in &p.messages {
            if let Body::Object(ObjectMessage::Create {
                router, type_index, ..
            }) = &m.body
            {
                assert!(
                    *router != 6 || *type_index == 0,
                    "GameOptions, SessionOptions or BlueprintEventData sent"
                );
            }
        }
    }
}

#[test]
fn ping_pong_and_the_third_leg() {
    let mut lab = Lab::new(false);
    lab.connect(0);
    let out = lab.send(0, vec![msg(2, vec![FieldValue::S(1234)])]);
    let pong = Lab::to(&out, 0).into_iter().find(|m| m.id == 5).unwrap();
    assert_eq!(
        pong.body,
        Body::Fields(vec![FieldValue::S(1234), FieldValue::S(lab.now as i32)])
    );
    // a Pong with a non-zero echo is answered with Pong(0, its clock)
    let out = lab.send(
        0,
        vec![msg(5, vec![FieldValue::S(99), FieldValue::S(4321)])],
    );
    let leg = Lab::to(&out, 0).into_iter().find(|m| m.id == 5).unwrap();
    assert_eq!(
        leg.body,
        Body::Fields(vec![FieldValue::S(0), FieldValue::S(4321)])
    );
    // Pong(0, clock) is not answered
    let out = lab.send(0, vec![msg(5, vec![FieldValue::S(0), FieldValue::S(5)])]);
    assert!(Lab::to(&out, 0).iter().all(|m| m.id != 5));
}

#[test]
fn refusals_come_in_the_games_order() {
    let mut lab = Lab::new(false);
    let reason = |lab: &mut Lab, i: usize, xuid: u64, v: &[u8], t: &[u8]| {
        lab.clients.push(Client {
            addr: addr(i),
            server_conn: 0,
            next_id: 0,
            rx: ReceiveState::new(),
        });
        let c = lab.clients.len() - 1;
        let open = msg(
            1,
            vec![
                FieldValue::U64(xuid),
                FieldValue::Str(v.to_vec()),
                FieldValue::S(0),
                u(0),
                FieldValue::Str(t.to_vec()),
                FieldValue::S(0),
                u(3),
            ],
        );
        let out = lab.send(c, vec![open]);
        let (_, p) = out.iter().find(|(a, _)| *a == addr(i)).unwrap();
        let Body::Fields(f) = &p.messages[0].body else {
            panic!()
        };
        assert_eq!(f[3], u(3), "the client's id echoed");
        f[2].clone()
    };
    let (v, t) = (server::PROTOCOL_VERSION, server::GAME_TITLE);
    // a zero XUID is 4 whatever else is wrong
    assert_eq!(reason(&mut lab, 0, 0, b"x", b"y"), u(4));
    assert_eq!(reason(&mut lab, 1, X[0], b"DD540001", t), u(1));
    assert_eq!(reason(&mut lab, 2, X[0], v, b"Other"), u(2));
    // version is checked before title
    assert_eq!(reason(&mut lab, 3, X[0], b"x", b"y"), u(1));
    // kicked is checked before version
    lab.connect(0);
    assert_eq!(lab.server.kick(X[0]), 1);
    assert_eq!(reason(&mut lab, 4, X[0], b"x", b"y"), u(3));
    assert_eq!(reason(&mut lab, 5, X[0], v, t), u(3));
}

#[test]
fn a_full_world_is_5_and_a_higher_attempt_id_is_a_reconnect() {
    let mut lab = Lab::new(false);
    lab.server = Server::new(Arc::new(Open), 1, false);
    lab.connect_with(0, 4);
    // a second player in a world of one: 5
    lab.clients.push(Client {
        addr: addr(1),
        server_conn: 0,
        next_id: 0,
        rx: ReceiveState::new(),
    });
    let out = lab.send(1, vec![open_message(X[1], 1)]);
    let Body::Fields(f) = &Lab::to(&out, 1)[0].body else {
        panic!()
    };
    assert_eq!(f[2], u(5));
    // the same endpoint with a higher attempt id is a fresh attempt: 0 echoing the new id
    lab.clients[0].next_id = 5;
    let out = lab.send(0, vec![open_message(X[0], 9)]);
    let Body::Fields(f) = &Lab::to(&out, 0)[0].body else {
        panic!()
    };
    assert_eq!((&f[2], &f[3]), (&u(0), &u(9)));
    assert_eq!(lab.server.synced(), 0, "the new attempt starts over");
}

#[test]
fn close_needs_both_ids_and_a_kick_is_reason_4() {
    let mut lab = Lab::new(false);
    lab.connect_with(0, 5);
    let sc = lab.clients[0].server_conn;
    // wrong ids: ignored
    lab.send(0, vec![msg(4, vec![u(sc + 1), u(3), u(5)])]);
    lab.send(0, vec![msg(4, vec![u(sc), u(3), u(6)])]);
    assert_eq!(lab.server.synced(), 1);
    lab.send(0, vec![msg(4, vec![u(sc), u(3), u(5)])]);
    assert_eq!(lab.server.synced(), 0);
    // a kick sends reason 4 with the ids the client checks
    lab.connect_with(1, 8);
    let sc = lab.clients[1].server_conn;
    lab.server.kick(X[1]);
    let out = lab.collect();
    let close = Lab::to(&out, 1).into_iter().find(|m| m.id == 4).unwrap();
    assert_eq!(close.body, Body::Fields(vec![u(8), u(4), u(sc)]));
}

#[test]
fn finalise_answers_with_the_consoles_kind_c_update() {
    let mut lab = Lab::new(false);
    lab.connect(0);
    lab.send(0, vec![create(3, 5, 7, payload(3, &[val(3, 5, 1)]))]);
    let out = lab.send(0, vec![msg(98, vec![])]);
    let objs = creates(&Lab::to(&out, 0));
    let ObjectMessage::Update {
        router,
        key,
        seq,
        payload: p,
    } = objs[0]
    else {
        panic!("{objs:?}")
    };
    assert_eq!((*router, key.kind, key.id), (3, KeyKind::C, 5));
    assert_eq!(*seq, 0, "a write into the client's own object starts at 0");
    let mut w = BitWriter::new();
    w.write(10, 4).unwrap();
    w.write_bool(true).unwrap();
    assert_eq!(*p, w.into_run());
    // only once: a second finalise sends none
    let out = lab.send(0, vec![msg(98, vec![])]);
    assert!(creates(&Lab::to(&out, 0)).is_empty());
}

#[test]
fn a_finalise_before_the_console_waits_for_it() {
    let mut lab = Lab::new(false);
    lab.connect(0);
    let out = lab.send(0, vec![msg(98, vec![])]);
    assert!(creates(&Lab::to(&out, 0)).is_empty());
    let out = lab.send(0, vec![create(3, 2, 0, payload(3, &[]))]);
    let objs = creates(&Lab::to(&out, 0));
    assert!(matches!(objs[0], ObjectMessage::Update { router: 3, .. }));
}

#[test]
fn a_clients_player_is_relayed_as_kind_b_with_server_owned_variables_stripped() {
    let mut lab = Lab::new(false);
    lab.connect(0);
    lab.connect(1);
    // the client claims IsLeader (215): server-owned, so it never reaches the others
    let p = player_payload(X[0], &[val(1, 1, 29), val(1, 215, 1)]);
    let out = lab.send(0, vec![create(1, 4, 3, p)]);
    let objs = creates(&Lab::to(&out, 1));
    let ObjectMessage::Create {
        router,
        key,
        type_index,
        seq,
        payload: relayed,
    } = objs[0]
    else {
        panic!("{objs:?}")
    };
    assert_eq!(
        (*router, *type_index, *seq),
        (1, 0, 0),
        "the first message of the object to this receiver"
    );
    assert_eq!(key.kind, KeyKind::B { owner: 0 });
    assert_eq!(key.id, 4);
    assert_eq!(ids_of(1, relayed), [1, 61]);
    // nothing goes back to the sender
    assert!(Lab::to(&out, 0).iter().all(|m| m.id != 9));
    // an update is relayed with its sequence; a player naming another XUID is not
    let out = lab.send(
        0,
        vec![obj(ObjectMessage::Update {
            router: 1,
            key: plain(4),
            seq: 4,
            payload: payload(1, &[val(1, 1, 5)]),
        })],
    );
    let objs = creates(&Lab::to(&out, 1));
    assert!(matches!(objs[0], ObjectMessage::Update { seq: 1, .. }));
    let out = lab.send(1, vec![create(1, 9, 0, player_payload(X[0], &[]))]);
    assert!(creates(&Lab::to(&out, 0)).is_empty(), "another seat's XUID");
    assert_eq!(lab.server.dropped, 1);
}

#[test]
fn a_joiner_gets_the_players_in_as_a_snapshot_without_their_cars() {
    let mut lab = Lab::new(false);
    lab.connect(0);
    lab.send(
        0,
        vec![
            create(1, 4, 3, player_payload(X[0], &[val(1, 1, 29)])),
            create(3, 6, 1, payload(3, &[val(3, 5, 1)])),
            create(2, 8, 0, payload(2, &[val(2, 0, 7)])),
        ],
    );
    lab.send(
        0,
        vec![obj(ObjectMessage::Update {
            router: 1,
            key: plain(4),
            seq: 4,
            payload: payload(1, &[val(1, 0, 11)]),
        })],
    );
    let out = lab.connect(1);
    let objs = creates(&Lab::to(&out, 1));
    // host, weather, then the player and the console of client 0 (no car), kind B owner 0
    assert_eq!(objs.len(), 4, "{objs:?}");
    let ObjectMessage::Create {
        router,
        key,
        seq,
        payload: p,
        ..
    } = objs[2]
    else {
        panic!()
    };
    assert_eq!((*router, key.kind, key.id), (1, KeyKind::B { owner: 0 }, 4));
    assert_eq!(*seq, 0, "the first message of the object to this joiner");
    // every variable ever sent, merged: the update's variable 0 too
    assert_eq!(ids_of(1, p), [0, 1, 61]);
    assert!(matches!(objs[3], ObjectMessage::Create { router: 3, .. }));
}

#[test]
fn the_leader_is_is_leader_var_215_server_owned() {
    let mut lab = Lab::new(true);
    lab.connect(0);
    let out = lab.send(0, vec![create(1, 4, 3, player_payload(X[0], &[]))]);
    // the leader's own object gets var 215 = 1 as a kind C update
    let objs = creates(&Lab::to(&out, 0));
    let ObjectMessage::Update {
        router,
        key,
        payload: p,
        ..
    } = objs[0]
    else {
        panic!("{objs:?}")
    };
    assert_eq!((*router, key.kind, key.id), (1, KeyKind::C, 4));
    let mut w = BitWriter::new();
    w.write(215, 8).unwrap();
    w.write_bool(true).unwrap();
    assert_eq!(*p, w.into_run());
    assert_eq!(lab.server.leader_xuid(), Some(X[0]));
    // a joiner's snapshot of the leader carries the flag; the joiner is no leader
    lab.connect(1);
    let out = lab.send(
        1,
        vec![create(1, 5, 0, player_payload(X[1], &[val(1, 215, 1)]))],
    );
    let to0 = creates(&Lab::to(&out, 0));
    let ObjectMessage::Create { payload: p, .. } = to0[0] else {
        panic!()
    };
    assert_eq!(ids_of(1, p), [61], "the claim is stripped");
    assert_eq!(lab.server.leader_xuid(), Some(X[0]));
    let snap = lab
        .log
        .iter()
        .flat_map(|(a, p)| p.messages.iter().map(move |m| (*a, m)))
        .filter(|(a, _)| *a == addr(1))
        .find_map(|(_, m)| match &m.body {
            Body::Object(ObjectMessage::Create {
                router: 1,
                key,
                payload,
                ..
            }) if key.kind == (KeyKind::B { owner: 0 }) => Some(payload.clone()),
            _ => None,
        })
        .expect("the leader's snapshot");
    assert_eq!(ids_of(1, &snap), [61, 215]);
    // the leader leaves: the other leads, its own object told first
    let sc = lab.clients[0].server_conn;
    let out = lab.send(0, vec![msg(4, vec![u(sc), u(3), u(1)])]);
    let to1 = creates(&Lab::to(&out, 1));
    assert!(matches!(to1[0], ObjectMessage::Delete { router: 1, .. }));
    let ObjectMessage::Update {
        key, payload: p, ..
    } = to1[1]
    else {
        panic!("{to1:?}")
    };
    assert_eq!((key.kind, key.id), (KeyKind::C, 5));
    let mut w = BitWriter::new();
    w.write(215, 8).unwrap();
    w.write_bool(true).unwrap();
    assert_eq!(*p, w.into_run());
    assert_eq!(lab.server.leader_xuid(), Some(X[1]));
}

#[test]
fn a_public_world_has_no_leader_until_it_becomes_private() {
    let mut lab = Lab::new(false);
    lab.connect(0);
    let out = lab.send(0, vec![create(1, 4, 3, player_payload(X[0], &[]))]);
    assert!(creates(&Lab::to(&out, 0)).is_empty());
    assert_eq!(lab.server.leader_xuid(), None);
    lab.server.set_private();
    let out = lab.collect();
    let objs = creates(&Lab::to(&out, 0));
    // the host's PrivacyMode 1, then the leader flag
    let ObjectMessage::Update {
        router, payload: p, ..
    } = objs[0]
    else {
        panic!("{objs:?}")
    };
    assert_eq!(*router, 6);
    let mut w = BitWriter::new();
    w.write(13, 5).unwrap();
    w.write(1, 2).unwrap();
    assert_eq!(*p, w.into_run());
    assert!(matches!(objs[1], ObjectMessage::Update { router: 1, .. }));
    assert_eq!(lab.server.leader_xuid(), Some(X[0]));
}

#[test]
fn a_car_is_created_for_the_other_client_before_its_predictions() {
    let mut lab = Lab::new(false);
    for (i, xuid) in X.iter().take(2).enumerate() {
        lab.connect(i);
        lab.send(i, vec![create(1, 1, 0, player_payload(*xuid, &[]))]);
        lab.send(i, vec![msg(98, vec![])]);
    }
    // the first client's car object, then its prediction, in one datagram
    let out = lab.send(
        0,
        vec![
            create(2, 3, 0, payload(2, &[val(2, 0, 9)])),
            car_full(3, 100),
        ],
    );
    let msgs = Lab::to(&out, 1);
    let ids: Vec<u8> = msgs.iter().map(|m| m.id).collect();
    assert_eq!(ids, [9, 22], "the car's create, then its CarPredictionFull");
    let Body::Object(ObjectMessage::Create { router, key, .. }) = &msgs[0].body else {
        panic!()
    };
    assert_eq!((*router, key.kind, key.id), (2, KeyKind::B { owner: 0 }, 3));
    // the prediction carries the identical key, body unchanged
    let Body::Fields(f) = &msgs[1].body else {
        panic!()
    };
    assert_eq!(f[0], FieldValue::Key(*key));
    assert_eq!(f.last(), Some(&u(100)));
    // nothing of the car goes back to its owner
    assert!(Lab::to(&out, 0).iter().all(|m| m.id != 22 && m.id != 9));
    // a prediction of a car that has no object is dropped
    let before = lab.server.dropped;
    let out = lab.send(0, vec![car_full(77, 1)]);
    assert!(Lab::to(&out, 1).is_empty());
    assert_eq!(lab.server.dropped, before + 1);
}

#[test]
fn a_late_joiner_gets_the_car_object_at_its_finalise_and_its_last_prediction_after_the_acks() {
    let mut lab = Lab::new(false);
    lab.connect(0);
    lab.send(0, vec![create(1, 1, 0, player_payload(X[0], &[]))]);
    lab.send(0, vec![msg(98, vec![])]);
    lab.send(
        0,
        vec![
            create(2, 3, 0, payload(2, &[val(2, 0, 9)])),
            car_full(3, 100),
        ],
    );
    lab.connect(1);
    lab.send(1, vec![create(1, 1, 0, player_payload(X[1], &[]))]);
    // before the finalise the car is held back
    assert!(Lab::to(&lab.log.clone(), 1).iter().all(|m| !matches!(
        &m.body,
        Body::Object(ObjectMessage::Create { router: 2, .. })
    )));
    lab.log.clear();
    let out = lab.send(1, vec![msg(98, vec![])]);
    let msgs = Lab::to(&out, 1);
    let car = msgs
        .iter()
        .position(|m| {
            matches!(
                &m.body,
                Body::Object(ObjectMessage::Create { router: 2, .. })
            )
        })
        .expect("the car's create at the finalise");
    assert!(
        msgs.iter().all(|m| m.id != 22),
        "the prediction waits for the release's acknowledgements"
    );
    // the harness acked the release when it decoded it; the client's next datagram tells the
    // server, which then sends the car's last prediction, one tick newer
    let out = lab.send(1, vec![msg(2, vec![FieldValue::S(1)])]);
    let pred = Lab::to(&out, 1)
        .into_iter()
        .find(|m| m.id == 22)
        .expect("the last prediction");
    let Body::Fields(f) = &pred.body else {
        panic!()
    };
    assert_eq!(f.last(), Some(&u(101)));
    assert_eq!(
        f[0],
        FieldValue::Key(ObjectKey {
            kind: KeyKind::B { owner: 0 },
            id: 3
        })
    );
    let _ = car;
}
#[test]
fn a_leaving_player_is_deleted_for_the_others() {
    let mut lab = Lab::new(false);
    lab.connect(0);
    lab.connect(1);
    lab.send(0, vec![create(1, 4, 3, player_payload(X[0], &[]))]);
    let sc = lab.clients[0].server_conn;
    let out = lab.send(0, vec![msg(4, vec![u(sc), u(3), u(1)])]);
    let objs = creates(&Lab::to(&out, 1));
    let ObjectMessage::Delete { router, key, .. } = objs[0] else {
        panic!("{objs:?}")
    };
    assert_eq!((*router, key.kind, key.id), (1, KeyKind::B { owner: 0 }, 4));
}

#[test]
fn needs_updates_of_a_transfer_object_is_sized_by_its_type() {
    let lab = Lab::new(false);
    let lookup = lab.server.type_lookup(None);
    let a = |id| ObjectKey {
        kind: KeyKind::A,
        id,
    };
    // GameOptionsSynced, BlueprintEventDataSynced, SessionOptionsSynced; the world's host
    assert_eq!(lookup(6, &a(0)), Some(1));
    assert_eq!(lookup(6, &a(1)), Some(3));
    assert_eq!(lookup(6, &a(2)), Some(2));
    assert_eq!(lookup(6, &plain(0)), Some(0));
    assert_eq!(lookup(9, &plain(0)), None);
}

#[test]
fn unacknowledged_reliable_packets_are_sent_again() {
    let mut lab = Lab::new(false);
    lab.connect(0);
    lab.log.clear();
    // the client never acks the join's sequenced packets: after the resend age they go again
    let before = lab.log.len();
    lab.now += 3000;
    lab.server.tick(lab.now);
    lab.collect();
    let again = lab.log.len() > before
        && lab.log.iter().any(|(_, p)| {
            p.messages.iter().any(|m| {
                matches!(
                    &m.body,
                    Body::Object(ObjectMessage::Create { router: 6, .. })
                )
            })
        });
    assert!(again, "the host object is sent again");
}

#[test]
fn the_responses_x_is_the_peers_owner_index() {
    let mut lab = Lab::new(false);
    for (i, xuid) in X.iter().enumerate() {
        lab.clients.push(Client {
            addr: addr(i),
            server_conn: 0,
            next_id: 0,
            rx: ReceiveState::new(),
        });
        let out = lab.send(i, vec![open_message(*xuid, 1)]);
        let Body::Fields(f) = &Lab::to(&out, i)[0].body else {
            panic!()
        };
        assert_eq!(f[4], u(i as u32), "x of seat {i}");
    }
}

#[test]
fn a_repeated_open_gets_the_identical_response() {
    let mut lab = Lab::new(false);
    lab.clients.push(Client {
        addr: addr(0),
        server_conn: 0,
        next_id: 0,
        rx: ReceiveState::new(),
    });
    let first = lab.send(0, vec![open_message(X[0], 6)]);
    let again = lab.send(0, vec![open_message(X[0], 6)]);
    let body = |o: &Out| Lab::to(o, 0).into_iter().next().unwrap().body.clone();
    assert_eq!(body(&first), body(&again));
    let Body::Fields(f) = body(&again) else {
        panic!()
    };
    assert_eq!((&f[2], &f[3]), (&u(0), &u(6)));
}

#[test]
fn the_same_xuid_from_a_new_endpoint_takes_the_seat_without_a_kick() {
    let mut lab = Lab::new(false);
    lab.connect(0);
    lab.clients.push(Client {
        addr: addr(5),
        server_conn: 0,
        next_id: 0,
        rx: ReceiveState::new(),
    });
    let out = lab.send(1, vec![open_message(X[0], 1)]);
    // the new endpoint is answered 0; nobody is closed with reason 4
    let reply = out
        .iter()
        .find(|(a, _)| *a == addr(5))
        .map(|(_, p)| p.messages[0].body.clone())
        .unwrap();
    let Body::Fields(f) = reply else { panic!() };
    assert_eq!(f[2], u(0));
    assert_eq!(lab.server.handshaking(), 1);
    assert_eq!(lab.server.synced(), 0);
    for (_, p) in &lab.log {
        for m in &p.messages {
            if let (4, Body::Fields(f)) = (m.id, &m.body) {
                assert_ne!(f[1], u(4), "a close with reason 4 is a kick");
            }
        }
    }
}

/// The sequences client `to` was sent for client 0's player object (key B owner 0, id 4).
fn player_seqs(lab: &Lab, to: usize) -> Vec<u8> {
    lab.log
        .iter()
        .filter(|(a, _)| *a == addr(to))
        .flat_map(|(_, p)| p.messages.iter())
        .filter_map(|m| match &m.body {
            Body::Object(
                ObjectMessage::Create {
                    router: 1,
                    key,
                    seq,
                    ..
                }
                | ObjectMessage::Update {
                    router: 1,
                    key,
                    seq,
                    ..
                },
            ) if key.kind == (KeyKind::B { owner: 0 }) && key.id == 4 => Some(*seq),
            _ => None,
        })
        .collect()
}

#[test]
fn one_gapless_sequence_per_object_and_receiver_covers_relayed_and_injected_writes() {
    let mut lab = Lab::new(true);
    lab.connect(0);
    lab.connect(1);
    // the owner's create (relayed), the leader flag the server injects, then the owner's updates
    // interleaved with the server's own writes
    lab.send(0, vec![create(1, 4, 0, player_payload(X[0], &[]))]);
    let upd = |seq: u8, v: u64| {
        obj(ObjectMessage::Update {
            router: 1,
            key: plain(4),
            seq,
            payload: payload(1, &[val(1, 1, v)]),
        })
    };
    lab.send(0, vec![upd(1, 3)]);
    lab.server.write_leader(0, false);
    lab.server.flush();
    lab.collect();
    lab.send(0, vec![upd(2, 4)]);
    lab.server.write_leader(0, true);
    lab.server.flush();
    lab.collect();
    lab.send(0, vec![upd(3, 5)]);
    assert_eq!(player_seqs(&lab, 1), [0, 1, 2, 3, 4, 5, 6]);
    // a joiner's snapshot starts its own run at 0 and the next write is 1
    lab.connect(2);
    lab.send(0, vec![upd(4, 6)]);
    assert_eq!(player_seqs(&lab, 2), [0, 1]);
    // the server's kind C writes into the owner's own object: 0, 1, 2 for the player
    let own: Vec<u8> = lab
        .log
        .iter()
        .filter(|(a, _)| *a == addr(0))
        .flat_map(|(_, p)| p.messages.iter())
        .filter_map(|m| match &m.body {
            Body::Object(ObjectMessage::Update {
                router: 1,
                key,
                seq,
                ..
            }) if key.kind == KeyKind::C => Some(*seq),
            _ => None,
        })
        .collect();
    assert_eq!(own, [0, 1, 2]);
}

#[test]
fn a_lower_attempt_id_from_the_same_endpoint_is_stale_and_changes_nothing() {
    let mut lab = Lab::new(true);
    lab.connect_with(0, 5);
    lab.send(0, vec![create(1, 4, 0, player_payload(X[0], &[]))]);
    let (synced, dropped) = (lab.server.synced(), lab.server.dropped);
    let leader = lab.server.leader_xuid();
    lab.log.clear();
    lab.clients[0].next_id = 9;
    let out = lab.send(0, vec![open_message(X[0], 3)]);
    // nothing is sent, not even an acknowledgement, and the seat and its objects are as they were
    assert!(out.is_empty() && lab.server.out.is_empty());
    assert_eq!(lab.server.synced(), synced);
    assert_eq!(lab.server.leader_xuid(), leader);
    assert_eq!(lab.server.dropped, dropped + 1);
    // the seat still works: a ping is answered and its objects are still there for a joiner
    let out = lab.send(0, vec![msg(2, vec![FieldValue::S(1)])]);
    assert!(Lab::to(&out, 0).iter().any(|m| m.id == 5));
    let out = lab.connect(1);
    assert!(
        creates(&Lab::to(&out, 1))
            .iter()
            .any(|o| matches!(o, ObjectMessage::Create { router: 1, .. }))
    );
}

// ----- keepalive and the client's object order -------------------------------------------------

fn pings(out: &Out, to: usize) -> Vec<&Packet> {
    out.iter()
        .filter(|(a, p)| *a == addr(to) && p.messages.iter().any(|m| m.id == 2))
        .map(|(_, p)| p)
        .collect()
}

#[test]
fn a_connected_peer_is_pinged_every_500_ms_and_its_pong_gives_the_round_trip() {
    let mut lab = Lab::new(false);
    lab.connect(0);
    lab.collect();
    // not before the interval
    lab.now += 400;
    lab.server.tick(lab.now);
    assert!(pings(&lab.collect(), 0).is_empty());
    lab.now += 100;
    lab.server.tick(lab.now);
    let out = lab.collect();
    let sent = pings(&out, 0);
    assert_eq!(sent.len(), 1);
    // unsequenced, carrying our clock
    assert_eq!(sent[0].id, 0xffff);
    let clock = lab.now as i32;
    assert_eq!(
        sent[0].messages[0].body,
        Body::Fields(vec![FieldValue::S(clock)])
    );
    // the interval restarts from the ping
    lab.now += 300;
    lab.server.tick(lab.now);
    assert!(pings(&lab.collect(), 0).is_empty());
    // the Pong echoes the clock: the round trip is now minus it (the harness adds 5 ms)
    lab.now += 75;
    lab.send(
        0,
        vec![msg(5, vec![FieldValue::S(clock), FieldValue::S(7)])],
    );
    let first = lab.now as i32 - clock;
    assert_eq!(lab.server.rtt_ms(0), Some(first as u32));
    // the next sample moves it by a tenth of the difference
    lab.now += 125;
    lab.server.tick(lab.now);
    let out = lab.collect();
    let Body::Fields(f) = &pings(&out, 0)[0].messages[0].body else {
        panic!()
    };
    let FieldValue::S(c2) = f[0] else { panic!() };
    lab.now += 195;
    lab.send(0, vec![msg(5, vec![FieldValue::S(c2), FieldValue::S(9)])]);
    let sample = lab.now as i32 - c2;
    let want = first + (sample - first) / 10;
    assert_eq!(lab.server.rtt_ms(0), Some(want as u32));
    // a sample over 10 s is not a round trip
    lab.send(
        0,
        vec![msg(5, vec![FieldValue::S(c2 - 20_000), FieldValue::S(9)])],
    );
    assert_eq!(lab.server.rtt_ms(0), Some(want as u32));
}

#[test]
fn a_peer_that_has_not_acked_its_connection_is_not_pinged() {
    let mut lab = Lab::new(false);
    lab.clients.push(Client {
        addr: addr(0),
        server_conn: 0,
        next_id: 0,
        rx: ReceiveState::new(),
    });
    lab.send(0, vec![open_message(X[0], 1)]);
    lab.now += 2000;
    lab.server.tick(lab.now);
    assert!(pings(&lab.collect(), 0).is_empty());
}

fn upd(seq: u8, v: u64) -> Message {
    obj(ObjectMessage::Update {
        router: 1,
        key: plain(4),
        seq,
        payload: payload(1, &[val(1, 1, v)]),
    })
}

/// The values of variable 1 of the updates client `to` was sent for client 0's player, in order.
fn player_values(lab: &Lab, to: usize) -> Vec<u32> {
    lab.log
        .iter()
        .filter(|(a, _)| *a == addr(to))
        .flat_map(|(_, p)| p.messages.iter())
        .filter_map(|m| match &m.body {
            Body::Object(ObjectMessage::Update {
                router: 1,
                key,
                payload,
                ..
            }) if key.kind == (KeyKind::B { owner: 0 }) && key.id == 4 => {
                let vars = schema(1, 0).unwrap().decode(payload).unwrap();
                vars.iter()
                    .find(|(id, _)| *id == 1)
                    .map(|(_, v)| v.reader().read(5).unwrap())
            }
            _ => None,
        })
        .collect()
}

fn two_with_player(first_seq: u8) -> Lab {
    let mut lab = Lab::new(false);
    lab.connect(0);
    lab.connect(1);
    lab.send(0, vec![create(1, 4, first_seq, player_payload(X[0], &[]))]);
    lab
}

#[test]
fn a_resent_update_in_a_new_packet_is_not_relayed_twice() {
    let mut lab = two_with_player(0);
    lab.send(0, vec![upd(1, 3)]);
    // the client sends it again, as a resend in another packet id
    lab.send(0, vec![upd(1, 3)]);
    lab.send(0, vec![upd(1, 3)]);
    assert_eq!(player_values(&lab, 1), [3]);
    assert_eq!(
        player_seqs(&lab, 1),
        [0, 1],
        "one gapless run, no burnt numbers"
    );
    assert_eq!(lab.server.stale, 2);
    // a resent create is skipped too
    lab.send(0, vec![create(1, 4, 0, player_payload(X[0], &[]))]);
    assert_eq!(player_seqs(&lab, 1), [0, 1]);
    assert_eq!(lab.server.stale, 3);
}

#[test]
fn writes_ahead_wait_for_the_gap_and_are_applied_in_order() {
    let mut lab = two_with_player(0);
    lab.send(0, vec![upd(3, 13)]);
    lab.send(0, vec![upd(2, 12)]);
    assert!(player_values(&lab, 1).is_empty(), "buffered, not applied");
    lab.send(0, vec![upd(1, 11)]);
    assert_eq!(player_values(&lab, 1), [11, 12, 13]);
    assert_eq!(player_seqs(&lab, 1), [0, 1, 2, 3]);
    // 127 ahead waits, 128 ahead is dropped
    lab.send(0, vec![upd(3 + 128, 20)]);
    assert_eq!(lab.server.stale, 1);
    lab.send(0, vec![upd(3 + 127, 21)]);
    assert_eq!(player_values(&lab, 1), [11, 12, 13]);
}

#[test]
fn an_old_or_repeated_sequence_is_dropped() {
    let mut lab = two_with_player(5);
    lab.send(0, vec![upd(6, 1), upd(7, 2), upd(8, 3)]);
    assert_eq!(player_values(&lab, 1), [1, 2, 3]);
    // older than the last applied (8), the last itself, and the invalid 255
    for s in [7, 8, 6, 5, 255] {
        lab.send(0, vec![upd(s, 30)]);
    }
    assert_eq!(player_values(&lab, 1), [1, 2, 3]);
    assert_eq!(lab.server.stale, 5);
}

#[test]
fn the_sequence_wraps_at_255() {
    let mut lab = two_with_player(253);
    lab.send(0, vec![upd(254, 1)]);
    // 254 is followed by 0, then 1
    lab.send(0, vec![upd(1, 3)]);
    assert_eq!(player_values(&lab, 1), [1], "1 waits for 0");
    lab.send(0, vec![upd(0, 2)]);
    assert_eq!(player_values(&lab, 1), [1, 2, 3]);
    // 254 again is now old
    lab.send(0, vec![upd(254, 9)]);
    assert_eq!(player_values(&lab, 1), [1, 2, 3]);
}

#[test]
fn a_delete_is_ordered_with_the_updates_and_ends_the_record() {
    let mut lab = two_with_player(0);
    let delete = obj(ObjectMessage::Delete {
        router: 1,
        key: plain(4),
        seq: 2,
    });
    lab.send(0, vec![delete]);
    assert!(
        lab.log
            .iter()
            .flat_map(|(_, p)| p.messages.iter())
            .all(|m| !matches!(&m.body, Body::Object(ObjectMessage::Delete { .. }))),
        "the delete waits for update 1"
    );
    lab.send(0, vec![upd(1, 4)]);
    let kinds: Vec<&str> = Lab::to(&lab.log, 1)
        .iter()
        .filter_map(|m| match &m.body {
            Body::Object(ObjectMessage::Update { router: 1, .. }) => Some("update"),
            Body::Object(ObjectMessage::Delete { router: 1, .. }) => Some("delete"),
            _ => None,
        })
        .collect();
    assert_eq!(kinds, ["update", "delete"]);
    // the object is gone: a later write is ignored
    lab.send(0, vec![upd(3, 5)]);
    assert_eq!(player_values(&lab, 1), [4]);
}

// ----- traffic sync, repeated finalise, the idle drop ----------------------------------------------

fn server_traffic(kind: u32, model: i32, seq: i32) -> Message {
    msg(
        104,
        vec![
            u(kind),
            u(31),
            u(255),
            FieldValue::S(model),
            u(0),
            FieldValue::Bool(false),
            FieldValue::S(seq),
        ],
    )
}

/// The ClientTrafficMessages in `out` for client `i`: (packet id, seq, epoch, type).
fn client_traffic(out: &Out, i: usize) -> Vec<(u16, i32, u32, u32)> {
    out.iter()
        .filter(|(a, _)| *a == addr(i))
        .flat_map(|(_, p)| p.messages.iter().map(move |m| (p.id, m)))
        .filter(|(_, m)| m.id == 101)
        .map(|(id, m)| {
            let Body::Fields(f) = &m.body else { panic!() };
            let (FieldValue::S(seq), FieldValue::U(epoch), FieldValue::U(kind)) =
                (&f[0], &f[6], &f[7])
            else {
                panic!()
            };
            assert_eq!(
                f[1..6],
                [
                    u(31),
                    u(255),
                    FieldValue::S(-1),
                    u(0),
                    FieldValue::Bool(false)
                ]
            );
            (id, *seq, *epoch, *kind)
        })
        .collect()
}

#[test]
fn the_first_server_traffic_message_is_answered_with_type_13_for_every_epoch_in_one_packet() {
    let mut lab = Lab::new(false);
    lab.connect(0);
    lab.connect(1);
    let out = lab.send(0, vec![server_traffic(7, 286, 0)]);
    let t = client_traffic(&out, 0);
    assert_eq!(t.len(), 3);
    assert_eq!(
        t.iter().map(|x| (x.1, x.2, x.3)).collect::<Vec<_>>(),
        [(0, 0, 13), (0, 1, 13), (0, 2, 13)]
    );
    // one reliable (sequenced) packet
    assert!(t.iter().all(|x| x.0 == t[0].0 && x.0 != 0xffff));
    // the rest of the batch, and a resend of it in a new packet, answer nothing more and are
    // never relayed
    let before = lab.server.stale;
    let mut out = lab.send(
        0,
        vec![server_traffic(7, 379, 1), server_traffic(7, 631, 2)],
    );
    out.extend(lab.send(
        0,
        vec![server_traffic(7, 286, 0), server_traffic(7, 379, 1)],
    ));
    assert!(client_traffic(&out, 0).is_empty());
    assert!(Lab::to(&out, 1).iter().all(|m| m.id != 104 && m.id != 101));
    assert_eq!(
        lab.server.stale,
        before + 2,
        "the two resends are recognised"
    );
    // the second client is answered on its own, with its own sequence from 0
    let out = lab.send(1, vec![server_traffic(7, 1, 0)]);
    assert_eq!(
        client_traffic(&out, 1)
            .iter()
            .map(|x| x.1)
            .collect::<Vec<_>>(),
        [0, 0, 0]
    );
}

#[test]
fn a_client_that_never_sends_traffic_gets_the_reply_at_its_finalise_once() {
    let mut lab = Lab::new(false);
    lab.connect(0);
    let out = lab.send(0, vec![msg(98, vec![])]);
    assert_eq!(client_traffic(&out, 0).len(), 3);
    // a traffic message after it does not send it again
    let out = lab.send(0, vec![server_traffic(7, 286, 0)]);
    assert!(client_traffic(&out, 0).is_empty());
}

#[test]
fn a_repeated_finalise_is_answered_once() {
    let mut lab = Lab::new(false);
    lab.connect(0);
    lab.send(0, vec![create(3, 5, 0, payload(3, &[]))]);
    let out = lab.send(0, vec![msg(98, vec![])]);
    let updates = |o: &Out| {
        creates(&Lab::to(o, 0))
            .iter()
            .filter(|m| matches!(m, ObjectMessage::Update { router: 3, .. }))
            .count()
    };
    assert_eq!(updates(&out), 1);
    for _ in 0..3 {
        let out = lab.send(0, vec![msg(98, vec![])]);
        assert_eq!(updates(&out), 0, "variable 10 is not sent again");
        assert!(client_traffic(&out, 0).is_empty());
    }
    assert_eq!(lab.server.stale, 3);
}

#[test]
fn a_peer_silent_for_10_s_is_dropped_and_any_datagram_keeps_it() {
    let mut lab = Lab::new(false);
    lab.connect(0);
    lab.connect(1);
    let start = lab.now;
    // client 1 sends something every few seconds; client 0 nothing
    lab.now = start + 9_000;
    lab.send(1, vec![msg(2, vec![FieldValue::S(1)])]);
    lab.now = start + 10_500;
    lab.server.tick(lab.now);
    lab.collect();
    assert_eq!(lab.server.synced(), 1, "client 0 was silent for over 10 s");
    // our own pings do not count as hearing from the client
    lab.now = start + 19_100;
    lab.server.tick(lab.now);
    assert_eq!(lab.server.synced(), 0);
}
