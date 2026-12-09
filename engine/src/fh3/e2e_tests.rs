// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-only; see LICENSE and NOTICE.
//! FH3 end to end on this machine: a public-profile server opens a world of game `fh3` with the
//! `world.open` the platform sends, and a client on a real UDP socket proves its source through
//! the real grant and FIUP path, then sends the spec's OpenConnection vector and gets the
//! OpenConnectionResponse back. The server's public socket is a real one bound by `net`; the
//! pump between it and the server is the runtime's job done by hand (receive, `datagram`,
//! send what `take_datagrams` holds). Synthetic key, XUIDs and grant ids; 127.0.0.1 only.

use std::{net::UdpSocket, time::Duration};

use serde_json::{Value, json};

use super::codec::{Body, Packet, Registry};
use crate::{
    control::{ConnId, Transport},
    core::{
        BoundWorld, Config, Io, PUBLIC_SOCKET, Profile, Server, SockId, fiup, grant,
        keys::{KeyRing, encode_base64},
    },
    fh2::codec::fields::FieldValue,
    net::{self, BindFailure},
};

const SEED: [u8; 32] = [7; 32];
const KID: &str = "test-k1";
const CONN: ConnId = 1;
const VM: &str = "sao-1";
const W1: &str = "4f1c2a6e-1b2d-4c3e-8f40-5a6b7c8d9e01";
const G1: &str = "6d1f0c2e-0a3b-4c5d-8e6f-7a8b9c0d1e21";
const SUB: &str = "0b1c2d3e-4f50-4617-8829-3a4b5c6d7e81";
/// The V1 vector's XUID (0x0123456789ABCDEF), which the grant must name.
const XUID: u64 = 0x0123_4567_89AB_CDEF;
const S0: u64 = 1_798_000_000_000;
const NOW: i64 = (S0 / 1000) as i64;
const PROOF_KEY: [u8; 32] = [9; 32];
const V1: &str = "0000feff0000000001330081f7e6d5c4b3a291001022a21a1a1818181800000000408cd8c2cee6d0d2e0000000000200000000";

struct NoIo;

impl Io for NoIo {
    fn bind_world(&mut self, _port: u16) -> Result<BoundWorld, BindFailure> {
        Err(BindFailure::Other) // the public profile binds no world socket
    }
    fn release_world(&mut self, _sock: SockId) {}
    fn memory_used_bytes(&self) -> u64 {
        0
    }
    fn cpu_ms(&self) -> Option<u64> {
        None
    }
    fn rss_bytes(&self) -> Option<u64> {
        None
    }
}

fn sign(claims: &str) -> (String, String) {
    use ed25519_dalek::Signer;
    let mut message = b"fi-relay-grant-v1\n".to_vec();
    message.extend_from_slice(claims.as_bytes());
    let sig = ed25519_dalek::SigningKey::from_bytes(&SEED).sign(&message);
    (
        encode_base64(claims.as_bytes()),
        encode_base64(&sig.to_bytes()),
    )
}

fn unhex(s: &str) -> Vec<u8> {
    (0..s.len() / 2)
        .map(|i| u8::from_str_radix(&s[2 * i..2 * i + 2], 16).unwrap())
        .collect()
}

/// The server's side of the wire: its real socket and the hand-run runtime loop.
struct Wire {
    server: Server,
    io: NoIo,
    socket: UdpSocket,
}

impl Wire {
    fn request(&mut self, now: u64, req: Value) -> Value {
        self.server.request(&mut self.io, now, CONN, &req)
    }

    /// Takes one datagram off the real socket into the server, then sends what it answers.
    fn pump(&mut self, now: u64) {
        let mut buf = [0u8; 2048];
        let (n, from) = self
            .socket
            .recv_from(&mut buf)
            .expect("a datagram for the server");
        self.server
            .datagram(&mut self.io, now, PUBLIC_SOCKET, from, &buf[..n]);
        for d in self.server.take_datagrams() {
            self.socket.send_to(&d.data, d.to).unwrap();
        }
    }
}

fn recv(client: &UdpSocket) -> Vec<u8> {
    let mut buf = [0u8; 2048];
    let n = client.recv(&mut buf).expect("a datagram for the client");
    buf[..n].to_vec()
}

#[test]
fn an_fh3_world_answers_an_open_connection_over_udp_after_the_proof() {
    crate::log::mute();
    let timeout = Some(Duration::from_secs(5));
    let socket = net::bind_public("127.0.0.1:0".parse().unwrap())
        .unwrap()
        .socket;
    socket.set_read_timeout(timeout).unwrap();
    let client = UdpSocket::bind("127.0.0.1:0").unwrap();
    client.set_read_timeout(timeout).unwrap();
    let game = client.local_addr().unwrap();
    client.connect(socket.local_addr().unwrap()).unwrap();

    let mut c = Config::new(Profile::Public);
    let public = ed25519_dalek::SigningKey::from_bytes(&SEED).verifying_key();
    c.keys = KeyRing::parse(&format!("{KID}:{}", encode_base64(public.as_bytes()))).unwrap();
    c.games = crate::registered_games(Default::default());
    c.public_socket = true;
    let mut server = Server::new(c, 1, 0);
    server.connect(CONN, Transport::Unix);
    let mut w = Wire {
        server,
        io: NoIo,
        socket,
    };
    let r = w.request(
        0,
        json!({"id": 1, "op": "hello", "proto": 1, "controller": {"kind": "vm", "version": "1.0.0"}}),
    );
    assert_eq!(r["ok"], true, "{r}");

    // the platform's world.open for FH3: no voice, no races, proof required
    let r = w.request(
        0,
        json!({"worldId": W1, "id": 2, "op": "world.open", "game": "fh3",
            "host": {"kind": "official", "vmId": VM}, "activity": "freeroam",
            "maxPlayers": 12, "requireProof": true}),
    );
    assert_eq!(r["ok"], true, "{r}");
    let r = w.request(
        0,
        json!({"id": 3, "op": "world.context", "worldId": W1, "serverTimeMs": S0,
            "world": {"id": W1, "game": "fh3", "host": {"official": VM}}}),
    );
    assert_eq!(r["leaseUntilMs"], S0 + 45_000, "{r}");

    // the grant: signed claims for this world and the client's real source address
    let claims = format!(
        r#"{{"v":1,"kid":"{KID}","grant":"{G1}","world":"{W1}","sub":"{SUB}","xuid":"{XUID}","tier":"free","host":{{"official":"{VM}"}},"role":"joiner","iat":{},"exp":{}}}"#,
        NOW - 1,
        NOW + 59
    );
    let (c64, sig) = sign(&claims);
    let punch = json!({"grantId": G1, "xuid": XUID.to_string(), "kicked": false,
        "transport": "direct", "endpoint": {"ip": "127.0.0.1", "port": game.port()},
        "relay": {"claims": c64, "signature": sig,
                  "udpProof": {"version": 1, "key": encode_base64(&PROOF_KEY)}}});
    let r = w.request(
        20,
        json!({"id": 4, "op": "world.admission", "worldId": W1, "serverTimeMs": S0 + 20,
            "punches": [punch]}),
    );
    assert_eq!(r["admitted"], 1, "{r}");
    assert_eq!(r["proofGrants"], 1, "{r}");

    // an OpenConnection before the proof has no world on the public socket
    client.send(&unhex(V1)).unwrap();
    w.pump(25);
    assert_eq!(w.server.stats.unrouted_dropped, 1);

    // FIUP: hello, challenge, response, ack, over the real sockets
    let header = fiup::header(
        grant::uuid_bytes(G1).unwrap(),
        grant::uuid_bytes(W1).unwrap(),
        fiup::official_host_tag(VM),
        XUID,
    );
    client
        .send(&fiup::joiner::hello(&header, 0, [5; 16], &PROOF_KEY))
        .unwrap();
    w.pump(30);
    let challenge = recv(&client);
    assert!(challenge.starts_with(b"FIUP"));
    client
        .send(&fiup::joiner::response(&challenge, &PROOF_KEY))
        .unwrap();
    w.pump(40);
    assert!(recv(&client).starts_with(b"FIUP"), "the ack");

    // the proven source's OpenConnection reaches the fh3 world and is answered (V2)
    client.send(&unhex(V1)).unwrap();
    w.pump(2000);
    let answer = recv(&client);
    assert_eq!(
        answer,
        unhex("00000000000000000119008000000000100000000000000000")
    );
    let p = Packet::decode(&answer, &Registry::fh3(), false).unwrap();
    assert_eq!(p.messages[0].id, 0);
    let Body::Fields(f) = &p.messages[0].body else {
        panic!()
    };
    // sender conn 1, echo 0, reason 0, the client's conn 1 as peer, x 0
    assert_eq!(f[2], FieldValue::U(0));
    assert_eq!(f[3], FieldValue::U(1));

    // the world counts the peer as handshaking until its ResponseAck
    let st = w.request(2010, json!({"id": 5, "op": "world.status", "worldId": W1}));
    assert_eq!(st["ok"], true, "{st}");
}

// ----- two clients ---------------------------------------------------------------------------

const G2: &str = "6d1f0c2e-0a3b-4c5d-8e6f-7a8b9c0d1e22";

/// A client's FH3 side: its socket, its packet ids and what it has acknowledged.
struct Fh3Client {
    sock: UdpSocket,
    next_id: u16,
    rx: crate::fh2::codec::reliable::ReceiveState,
}

impl Fh3Client {
    /// Sends the messages as one datagram and lets the server take it.
    fn send(&mut self, w: &mut Wire, now: u64, msgs: Vec<super::codec::Message>) {
        let reg = Registry::fh3();
        let (ack, bits) = self.rx.ack();
        let mut b = super::codec::PacketBuilder::new(ack, bits);
        for m in &msgs {
            b.push(&reg, m, reg.get(m.id).unwrap().send_class())
                .unwrap();
        }
        let id = if b.needs_ack() {
            self.next_id += 1;
            self.next_id - 1
        } else {
            0xffff
        };
        self.sock.send(&b.finish(id, None).unwrap()).unwrap();
        w.pump(now);
    }

    /// Everything the server has sent to this client, in order, until it goes quiet.
    fn drain(&mut self) -> Vec<Packet> {
        let reg = Registry::fh3();
        self.sock
            .set_read_timeout(Some(Duration::from_millis(150)))
            .unwrap();
        let mut out = Vec::new();
        let mut buf = [0u8; 2048];
        while let Ok(n) = self.sock.recv(&mut buf) {
            let p = Packet::decode(&buf[..n], &reg, false).unwrap();
            self.rx.accept(p.id);
            out.push(p);
        }
        out
    }
}

fn plain(id: u32) -> crate::fh2::codec::object::ObjectKey {
    crate::fh2::codec::object::ObjectKey {
        kind: crate::fh2::codec::object::KeyKind::Own,
        id,
    }
}

fn create(router: u8, id: u32, vars: &[(u32, crate::fh2::codec::BitRun)]) -> super::codec::Message {
    use super::codec::{Message, object::ObjectMessage, synced::schema};
    let map: std::collections::BTreeMap<_, _> = vars.iter().cloned().collect();
    let o = ObjectMessage::Create {
        router,
        key: plain(id),
        type_index: 0,
        seq: 0,
        payload: schema(router, 0).unwrap().encode(map.iter()).unwrap(),
    };
    Message {
        id: o.message_id(),
        body: Body::Object(o),
    }
}

#[test]
fn two_clients_over_udp_see_each_others_car_object_before_its_prediction() {
    use super::codec::{
        Message,
        object::ObjectMessage,
        synced::{bits_value, schema},
    };
    use crate::fh2::codec::{BitWriter, object::KeyKind};
    crate::log::mute();
    let timeout = Some(Duration::from_secs(5));
    let socket = net::bind_public("127.0.0.1:0".parse().unwrap())
        .unwrap()
        .socket;
    socket.set_read_timeout(timeout).unwrap();
    let xuids = [XUID, XUID + 1];
    let grants = [G1, G2];
    let socks: Vec<UdpSocket> = (0..2)
        .map(|_| {
            let s = UdpSocket::bind("127.0.0.1:0").unwrap();
            s.set_read_timeout(timeout).unwrap();
            s.connect(socket.local_addr().unwrap()).unwrap();
            s
        })
        .collect();

    let mut c = Config::new(Profile::Public);
    let public = ed25519_dalek::SigningKey::from_bytes(&SEED).verifying_key();
    c.keys = KeyRing::parse(&format!("{KID}:{}", encode_base64(public.as_bytes()))).unwrap();
    c.games = crate::registered_games(Default::default());
    c.public_socket = true;
    let mut server = Server::new(c, 1, 0);
    server.connect(CONN, Transport::Unix);
    let mut w = Wire {
        server,
        io: NoIo,
        socket,
    };
    let r = w.request(
        0,
        json!({"id": 1, "op": "hello", "proto": 1, "controller": {"kind": "vm", "version": "1.0.0"}}),
    );
    assert_eq!(r["ok"], true, "{r}");
    let r = w.request(
        0,
        json!({"worldId": W1, "id": 2, "op": "world.open", "game": "fh3",
            "host": {"kind": "official", "vmId": VM}, "activity": "freeroam",
            "maxPlayers": 12, "requireProof": true}),
    );
    assert_eq!(r["ok"], true, "{r}");
    w.request(
        0,
        json!({"id": 3, "op": "world.context", "worldId": W1, "serverTimeMs": S0,
            "world": {"id": W1, "game": "fh3", "host": {"official": VM}}}),
    );
    let punches: Vec<Value> = (0..2)
        .map(|i| {
            let port = socks[i].local_addr().unwrap().port();
            let claims = format!(
                r#"{{"v":1,"kid":"{KID}","grant":"{}","world":"{W1}","sub":"{SUB}","xuid":"{}","tier":"free","host":{{"official":"{VM}"}},"role":"joiner","iat":{},"exp":{}}}"#,
                grants[i],
                xuids[i],
                NOW - 1,
                NOW + 59
            );
            let (c64, sig) = sign(&claims);
            json!({"grantId": grants[i], "xuid": xuids[i].to_string(), "kicked": false,
                "transport": "direct", "endpoint": {"ip": "127.0.0.1", "port": port},
                "relay": {"claims": c64, "signature": sig,
                          "udpProof": {"version": 1, "key": encode_base64(&PROOF_KEY)}}})
        })
        .collect();
    let r = w.request(
        20,
        json!({"id": 4, "op": "world.admission", "worldId": W1, "serverTimeMs": S0 + 20,
            "punches": punches}),
    );
    assert_eq!(r["admitted"], 2, "{r}");

    // each client proves its source (FIUP) on its own socket
    for i in 0..2 {
        let header = fiup::header(
            grant::uuid_bytes(grants[i]).unwrap(),
            grant::uuid_bytes(W1).unwrap(),
            fiup::official_host_tag(VM),
            xuids[i],
        );
        socks[i]
            .send(&fiup::joiner::hello(&header, 0, [5; 16], &PROOF_KEY))
            .unwrap();
        w.pump(30);
        let challenge = recv(&socks[i]);
        socks[i]
            .send(&fiup::joiner::response(&challenge, &PROOF_KEY))
            .unwrap();
        w.pump(40);
        assert!(recv(&socks[i]).starts_with(b"FIUP"));
    }

    let mut clients: Vec<Fh3Client> = socks
        .into_iter()
        .map(|sock| Fh3Client {
            sock,
            next_id: 0,
            rx: Default::default(),
        })
        .collect();
    let msg = |id: u8, v: Vec<FieldValue>| Message {
        id,
        body: Body::Fields(v),
    };
    let u = FieldValue::U;
    // the handshake of both, then each one's player and console and its finalise
    for i in 0..2 {
        let open = msg(
            1,
            vec![
                FieldValue::U64(xuids[i]),
                FieldValue::Str(b"DD540000".to_vec()),
                FieldValue::S(0),
                u(0),
                FieldValue::Str(b"Flagship".to_vec()),
                FieldValue::S(0),
                u(1),
            ],
        );
        clients[i].send(&mut w, 2000, vec![open]);
        let reply = clients[i].drain();
        let Body::Fields(f) = &reply[0].messages[0].body else {
            panic!()
        };
        assert_eq!((&f[2], &f[3]), (&u(0), &u(1)));
        let FieldValue::U(server_conn) = f[0] else {
            panic!()
        };
        clients[i].send(
            &mut w,
            2010,
            vec![msg(0, vec![u(1), u(0), u(7), u(server_conn), u(0)])],
        );
        clients[i].drain();
        let mut p = BitWriter::new();
        p.write_u64(xuids[i]).unwrap();
        let xuid_var = crate::fh2::codec::BitRun::from_bytes(p.as_bytes(), 64).unwrap();
        clients[i].send(
            &mut w,
            2020,
            vec![
                create(1, 1, &[(61, xuid_var)]),
                create(3, 2, &[]),
                msg(98, vec![]),
            ],
        );
        clients[i].drain();
    }
    // client 0's car object and its first prediction, in one datagram
    let cvar = match schema(2, 0).unwrap().var(0).unwrap().kind {
        super::codec::synced::Kind::Bits(n) => bits_value(1, n as u8),
        _ => panic!(),
    };
    let layout = match super::codec::registry::FH3_MESSAGES[22].body {
        super::codec::registry::BodyKind::Fields(l) => l,
        _ => panic!(),
    };
    let mut values = vec![FieldValue::Key(plain(3))];
    values.extend(layout.iter().map(|f| match f {
        crate::fh2::codec::fields::Field::U(_) => u(0),
        crate::fh2::codec::fields::Field::S(_) => FieldValue::S(0),
        crate::fh2::codec::fields::Field::Vec3 => FieldValue::Vec3([0; 3]),
        other => panic!("{other:?}"),
    }));
    clients[0].send(
        &mut w,
        3000,
        vec![create(2, 3, &[(0, cvar)]), msg(22, values)],
    );
    // client 1 got the car's create, then its CarPredictionFull; the owner got neither
    let ids: Vec<(u8, bool)> = clients[1]
        .drain()
        .iter()
        .flat_map(|p| p.messages.iter())
        .filter_map(|m| match &m.body {
            Body::Object(ObjectMessage::Create { router: 2, key, .. }) => {
                assert_eq!(key.kind, KeyKind::B { owner: 0 });
                Some((m.id, true))
            }
            _ if m.id == 22 => Some((22, false)),
            _ => None,
        })
        .collect();
    assert_eq!(ids, [(9, true), (22, false)], "create, then prediction");
    assert!(
        clients[0]
            .drain()
            .iter()
            .flat_map(|p| p.messages.iter())
            .all(|m| m.id != 22
                && !matches!(
                    &m.body,
                    Body::Object(ObjectMessage::Create { router: 2, .. })
                ))
    );
}
