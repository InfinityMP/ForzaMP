// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-only; see LICENSE and NOTICE.
//! The FH3 world's connection side and join (spec §2, §join): it accepts an OpenConnection and
//! answers it, takes the client's ResponseAck, runs the time sync and ConnectionSyncDone, creates
//! the world's own objects, relays the players' objects and car predictions between the clients,
//! answers FinaliseSessionEntry, and logs every datagram decoded ([`super::capture`]). The object
//! rules are in [`presence`].

mod presence;

use std::{collections::BTreeMap, net::SocketAddr, sync::Arc};

use super::{
    capture,
    codec::{
        BitRun, Body, Message, Packet, PacketBuilder, Registry,
        object::{OWNER_BITS, ObjectMessage, TypeLookup},
        packet::UNSEQUENCED,
    },
};
use crate::{
    core::game::{Admit, GameEvent, Send},
    fh2::codec::{
        fields::FieldValue,
        object::{KeyKind, ObjectKey},
        reliable::{ReceiveState, RecvVerdict, SendState},
    },
};

pub const ENGINE: &str = "fh3";
/// The version string of OpenConnection (the game's table header).
pub const PROTOCOL_VERSION: &[u8] = b"DD540000";
/// The title string of OpenConnection.
pub const GAME_TITLE: &[u8] = b"Flagship";

/// OpenConnectionResponse reasons (spec §join.0 b): 0 accepted, 1 version differs, 2 title
/// differs, 3 the XUID is in the kicked list, 4 XUID 0, 5 refused by the accept callback (a full
/// world, inferred), 6 any other refusal, 7 the client's `ResponseAck`.
pub const REASON_OK: u32 = 0;
pub const REASON_VERSION: u32 = 1;
pub const REASON_TITLE: u32 = 2;
pub const REASON_KICKED: u32 = 3;
pub const REASON_NO_XUID: u32 = 4;
pub const REASON_FULL: u32 = 5;
pub const REASON_REFUSED: u32 = 6;
pub const REASON_RESPONSE_ACK: u32 = 7;

/// CloseConnection reasons: 4 is a kick (the receiver reports `0x80600020`); the client's own
/// leave sends 3; any other value is "remote closed".
pub const CLOSE_REMOTE: u32 = 0;
pub const CLOSE_KICKED: u32 = 4;

pub const MSG_OPEN_RESPONSE: u8 = 0;
pub const MSG_OPEN: u8 = 1;
pub const MSG_PING: u8 = 2;
pub const MSG_TIME_SYNC: u8 = 3;
pub const MSG_CLOSE: u8 = 4;
pub const MSG_PONG: u8 = 5;
pub const MSG_SYNC_DONE: u8 = 6;
pub const MSG_CAR_FULL: u8 = 22;
/// ServerTrafficMessage (client to authority) and ClientTrafficMessage (authority to client).
pub const MSG_SERVER_TRAFFIC: u8 = 104;
pub const MSG_CLIENT_TRAFFIC: u8 = 101;
/// The ClientTrafficMessage type that ends the client's wait for the authority's initial traffic
/// state (spec §join.11).
pub const TRAFFIC_READY: u32 = 13;
/// The client's traffic epoch is one of these; it is not known, so each message goes once per epoch.
pub const TRAFFIC_EPOCHS: u32 = 3;
/// The most traffic sequences kept to recognise a resend.
const TRAFFIC_SEEN_MAX: usize = 256;
pub const MSG_FINALISE: u8 = 98;

/// The delivery classes of the game's writers for the connect set (spec §1.4); the time sync and
/// its completion go unsequenced (class 4).
const CLASS_OPEN: u8 = 2;
const CLASS_UNRELIABLE: u8 = 4;
const CLASS_CLOSE: u8 = 2;

/// Sequenced packets kept for acknowledgement per peer.
const MAX_PENDING: usize = 256;
/// A peer that sends nothing for this long (ms) is dropped.
pub const QUIET_MS: u64 = 10_000;
/// An OpenConnection waiting for its grant's proof, and how long it waits (ms).
pub const HELD_MAX: usize = 16;
pub const HOLD_MS: u64 = 10_000;
/// The time sync and ConnectionSyncDone go out this many times at most (every tick) until the
/// client's first sequenced traffic shows they arrived.
const SYNC_SENDS_MAX: u16 = 40;
/// The cars' last predictions wait this long (ms) at most for the release's acknowledgements.
pub const CARS_WAIT_MS: u64 = 10_000;
/// A reliable packet unacknowledged this long (ms) beyond the round trip is sent again.
const RESEND_RTT_MS: u64 = 0;
/// A connected peer is pinged this often (ms), and its statistics logged this often.
pub const PING_MS: u64 = 500;
pub const STAT_MS: u64 = 5_000;
/// A Pong sample over this (ms) is not a round trip.
const RTT_SAMPLE_MAX_MS: u32 = 10_000;

/// Why a peer left, as the control events name it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    Closed,
    Quiet,
    Kicked,
    NotAllowed,
    Doomed,
}

impl Why {
    pub fn as_str(self) -> &'static str {
        match self {
            Why::Closed => "close",
            Why::Quiet => "timeout",
            Why::Kicked => "kicked",
            Why::NotAllowed => "not_allowed",
            Why::Doomed => "doomed",
        }
    }
}

/// One object a client created: what the others hold of it.
#[derive(Debug, Clone)]
pub(crate) struct Obj {
    pub ty: u32,
    /// The last sequence of the server's own writes to the owner (kind C); the first is 0.
    pub auth: Option<u8>,
    /// The last sequence sent to each other peer (by serial) for this object, covering the
    /// owner's relayed messages and the server's own writes alike: one gapless run from 0.
    pub rcv: BTreeMap<u64, u8>,
    /// Every variable the owner ever sent (without the server-owned ones) and the server set.
    pub vars: BTreeMap<u32, BitRun>,
}

impl Obj {
    /// The next sequence of the object for the receiver serial: 0, then +1 modulo 255.
    pub fn next_for(&mut self, serial: u64) -> u8 {
        next_in(&mut self.rcv, serial)
    }

    /// The next sequence of the server's own writes into the owner's copy.
    pub fn next_auth(&mut self) -> u8 {
        let n = self.auth.map_or(0, crate::fh2::codec::object::seq_next);
        self.auth = Some(n);
        n
    }
}

/// The next sequence in a per-receiver counter: 0 the first time, then +1 modulo 255.
pub(crate) fn next_in(map: &mut BTreeMap<u64, u8>, serial: u64) -> u8 {
    let n = map
        .get(&serial)
        .map_or(0, |l| crate::fh2::codec::object::seq_next(*l));
    map.insert(serial, n);
    n
}

struct Peer {
    address: SocketAddr,
    xuid: u64,
    /// Present longer sorts lower.
    serial: u64,
    /// The owner index the others see (0..11).
    index: u8,
    /// Our `senderConn`.
    conn: u32,
    /// The client's `senderConn`, from its Open.
    peer_conn: u32,
    recv: ReceiveState,
    send: SendState<(Message, u8)>,
    /// The client's ResponseAck arrived.
    connected: bool,
    last_heard: u64,
    /// The next time sync round and how many went out.
    sync_round: u16,
    sync_sends: u16,
    sync_confirmed: bool,
    /// FinaliseSessionEntry arrived / its console update went.
    finalise_asked: bool,
    finalised_sent: bool,
    /// The release of the other players' cars was queued; the packets carrying it.
    released: bool,
    release_marker: bool,
    cars_wait: Option<(Vec<u16>, u64)>,
    /// The cars' predictions flow to this peer.
    cars_flowing: bool,
    objects: BTreeMap<(u8, u32), Obj>,
    /// The last `CarPredictionFull` body per car id (without its key).
    last_cars: BTreeMap<u32, Vec<FieldValue>>,
    outbox: Vec<(Message, u8)>,
    ack_due: bool,
    /// The order record of each object the client created, for its own writes (spec §join.10
    /// item 3: the receiver applies an update only when it is the next one).
    inbound: BTreeMap<(u8, u32), presence::Inbound>,
    /// Keepalive and round trip: when the last Ping and the last statistics line went, the
    /// counts, and the smoothed round trip in ms.
    last_ping: u64,
    last_stat: u64,
    pings: u32,
    pongs: u32,
    rtt_ms: Option<u32>,
    /// The traffic reply went; the next ClientTrafficMessage sequence; the sequences of the
    /// client's ServerTrafficMessages already seen.
    traffic_sent: bool,
    traffic_seq: u32,
    traffic_seen: std::collections::BTreeSet<i32>,
}

struct Held {
    from: SocketAddr,
    xuid: u64,
    data: Vec<u8>,
    until: u64,
}

/// What an OpenConnection says (spec §2: `u64 xuid, str version, s32, u2 echo, str title, s32,
/// u32 senderConn`).
pub(crate) struct Open {
    xuid: u64,
    version: Vec<u8>,
    title: Vec<u8>,
    echo: u32,
    sender_conn: u32,
}

pub(crate) fn open_of(m: &Message) -> Option<Open> {
    let (MSG_OPEN, Body::Fields(f)) = (m.id, &m.body) else {
        return None;
    };
    match f.as_slice() {
        [
            FieldValue::U64(xuid),
            FieldValue::Str(version),
            FieldValue::S(_),
            FieldValue::U(echo),
            FieldValue::Str(title),
            FieldValue::S(_),
            FieldValue::U(sender_conn),
        ] => Some(Open {
            xuid: *xuid,
            version: version.clone(),
            title: title.clone(),
            echo: *echo,
            sender_conn: *sender_conn,
        }),
        _ => None,
    }
}

pub(crate) fn fields(id: u8, values: Vec<FieldValue>) -> Message {
    Message {
        id,
        body: Body::Fields(values),
    }
}

pub(crate) fn u(v: u32) -> FieldValue {
    FieldValue::U(v)
}

fn plain(id: u32) -> ObjectKey {
    ObjectKey {
        kind: KeyKind::Own,
        id,
    }
}

/// The world's connection state.
pub struct Server {
    admit: Arc<dyn Admit>,
    reg: Registry,
    max_players: usize,
    peers: Vec<Peer>,
    held: Vec<Held>,
    /// XUIDs kicked (a Close with reason 4 was sent): their next Open is refused with 3.
    kicked: Vec<u64>,
    next_conn: u32,
    next_serial: u64,
    now: u64,
    /// The world's host and weather objects: the last sequence sent to each peer.
    host_rcv: BTreeMap<u64, u8>,
    weather_rcv: BTreeMap<u64, u8>,
    /// A private world has a leader and invite-only privacy (spec §join.7).
    leader_enabled: bool,
    private: bool,
    /// The leader's owner index.
    leader: Option<u8>,
    pub out: Vec<Send>,
    pub events: Vec<GameEvent>,
    pub dropped: u64,
    /// Client object writes dropped by the order filter (resends and stale ones).
    pub stale: u64,
}

impl Server {
    /// `leader_enabled`: the world is a private lobby (a player's own world), so it has a
    /// leader.
    pub fn new(admit: Arc<dyn Admit>, max_players: usize, leader_enabled: bool) -> Server {
        Server {
            admit,
            reg: Registry::fh3(),
            max_players,
            peers: Vec::new(),
            held: Vec::new(),
            kicked: Vec::new(),
            next_conn: 1,
            next_serial: 0,
            now: 0,
            host_rcv: BTreeMap::new(),
            weather_rcv: BTreeMap::new(),
            leader_enabled,
            private: false,
            leader: None,
            out: Vec::new(),
            events: Vec::new(),
            dropped: 0,
            stale: 0,
        }
    }

    pub fn is_idle(&self) -> bool {
        self.peers.is_empty() && self.held.is_empty()
    }

    pub fn synced(&self) -> usize {
        self.peers.iter().filter(|p| p.connected).count()
    }

    pub fn handshaking(&self) -> usize {
        self.peers.iter().filter(|p| !p.connected).count() + self.held.len()
    }

    pub fn xuids(&self) -> Vec<u64> {
        self.peers
            .iter()
            .filter(|p| p.connected)
            .map(|p| p.xuid)
            .collect()
    }

    pub fn occupants(&self, except: u64) -> usize {
        self.peers
            .iter()
            .filter(|p| except == 0 || p.xuid != except)
            .count()
            + self
                .held
                .iter()
                .filter(|h| except == 0 || h.xuid != except)
                .count()
    }

    pub fn leader_xuid(&self) -> Option<u64> {
        let i = self.leader?;
        self.peers.iter().find(|p| p.index == i).map(|p| p.xuid)
    }

    fn position(&self, address: SocketAddr) -> Option<usize> {
        self.peers.iter().position(|p| p.address == address)
    }

    fn allowed(&self, xuid: u64, from: SocketAddr) -> bool {
        self.admit.allowed(xuid, from, 0, self.now)
    }

    fn take_index(&self) -> Option<u8> {
        (0..self.max_players.min(1 << OWNER_BITS) as u8)
            .find(|i| self.peers.iter().all(|p| p.index != *i))
    }

    /// The network clock in ms.
    fn clock(&self) -> u32 {
        self.now as u32
    }

    /// Which type of its router an object key was created as, as the receiver knows it (for the
    /// width of an ObjectNeedsUpdates' entries).
    pub(super) fn type_lookup(
        &self,
        sender: Option<usize>,
    ) -> impl Fn(u8, &ObjectKey) -> Option<u32> + '_ {
        move |router, key| match key.kind {
            KeyKind::Own | KeyKind::C => sender
                .and_then(|s| self.peers[s].objects.get(&(router, key.id)))
                .map(|o| o.ty)
                // the world's own objects: the host object and the weather objects
                .or_else(|| matches!((router, key.id), (6, 0) | (10, _)).then_some(0)),
            KeyKind::B { owner } => self
                .peers
                .iter()
                .find(|p| p.index == owner)
                .and_then(|p| p.objects.get(&(router, key.id)))
                .map(|o| o.ty),
            // the lobby's three transfer objects: GameOptions, BlueprintEventData, SessionOptions
            KeyKind::A if router == 6 => match key.id {
                0 => Some(1),
                1 => Some(3),
                2 => Some(2),
                _ => None,
            },
            KeyKind::A => None,
        }
    }

    // ----- sending ---------------------------------------------------------------------------

    /// Queues a message for the peer; [`Server::flush`] sends the queue in packets.
    fn queue(&mut self, pos: usize, m: Message, class: u8) {
        self.peers[pos].outbox.push((m, class));
    }

    fn queue_object(&mut self, pos: usize, o: ObjectMessage) {
        let id = o.message_id();
        let class = self.reg.get(id).map_or(1, |s| s.send_class());
        self.queue(
            pos,
            Message {
                id,
                body: Body::Object(o),
            },
            class,
        );
    }

    /// Sends the peer's queue now, in as many packets as it takes; an empty queue with an
    /// acknowledgement due sends an empty packet. The ids of the sequenced packets.
    fn flush_peer(&mut self, pos: usize) -> Vec<u16> {
        let msgs = std::mem::take(&mut self.peers[pos].outbox);
        let ack_due = std::mem::take(&mut self.peers[pos].ack_due);
        let mut ids = Vec::new();
        if msgs.is_empty() {
            if ack_due {
                let (ack, bits) = self.peers[pos].recv.ack();
                let b = PacketBuilder::new(ack, bits);
                self.emit(pos, b, Vec::new());
            }
            return ids;
        }
        let (ack, bits) = self.peers[pos].recv.ack();
        let mut b = PacketBuilder::new(ack, bits);
        let mut resend = Vec::new();
        for (m, class) in msgs {
            if b.push(&self.reg, &m, class).is_err() {
                if b.count() == 0 {
                    self.dropped += 1;
                    continue;
                }
                let full = std::mem::replace(&mut b, PacketBuilder::new(ack, bits));
                ids.extend(self.emit(pos, full, std::mem::take(&mut resend)));
                if b.push(&self.reg, &m, class).is_err() {
                    self.dropped += 1;
                    continue;
                }
            }
            if class < crate::fh2::codec::registry::RELIABLE_CLASS_LIMIT {
                resend.push((m, class));
            }
        }
        ids.extend(self.emit(pos, b, resend));
        ids
    }

    pub fn flush(&mut self) {
        for pos in 0..self.peers.len() {
            let ids = self.flush_peer(pos);
            let p = &mut self.peers[pos];
            if std::mem::take(&mut p.release_marker) {
                p.cars_wait = Some((ids, self.now));
            }
        }
        self.check_cars();
    }

    /// Closes a built packet with its id, remembers its resendable messages and sends it.
    fn emit(&mut self, pos: usize, b: PacketBuilder, resend: Vec<(Message, u8)>) -> Option<u16> {
        let sequenced = b.needs_ack();
        let id = if sequenced {
            self.peers[pos].send.next_id()
        } else {
            UNSEQUENCED
        };
        let Ok(data) = b.finish(id, None) else {
            self.dropped += 1;
            return None;
        };
        let p = &mut self.peers[pos];
        if sequenced {
            p.send.on_sent(id, self.now, resend);
        }
        let (index, to) = (p.index, p.address);
        capture::log_datagram(&self.reg, "out", Some(index), &data);
        self.out.push(Send { to, data });
        sequenced.then_some(id)
    }

    /// Sends messages at once in their own packet (the unsequenced time sync, a Close).
    fn send_now(&mut self, pos: usize, messages: Vec<(Message, u8)>) {
        let (ack, bits) = self.peers[pos].recv.ack();
        let mut b = PacketBuilder::new(ack, bits);
        let mut resend = Vec::new();
        for (m, class) in messages {
            if b.push(&self.reg, &m, class).is_err() {
                self.dropped += 1;
                continue;
            }
            if class < crate::fh2::codec::registry::RELIABLE_CLASS_LIMIT {
                resend.push((m, class));
            }
        }
        self.emit(pos, b, resend);
    }

    fn respond(&mut self, pos: usize, open: &Open, reason: u32) {
        // x is the peer's owner index: its id on the server (spec §join.10 item 1)
        let (conn, index) = (self.peers[pos].conn, u32::from(self.peers[pos].index));
        let m = fields(
            MSG_OPEN_RESPONSE,
            vec![
                u(conn),
                u(open.echo),
                u(reason),
                u(open.sender_conn),
                u(index),
            ],
        );
        self.queue(pos, m, CLASS_OPEN);
    }

    /// A refusal for an endpoint that holds no seat: answered from a throwaway receive state
    /// that has seen the Open's packet.
    fn refuse(&mut self, to: SocketAddr, packet_id: u16, open: &Open, reason: u32) {
        let mut seen = ReceiveState::new();
        seen.accept(packet_id);
        let (ack, ack_bits) = seen.ack();
        let conn = self.next_conn;
        let m = fields(
            MSG_OPEN_RESPONSE,
            vec![u(conn), u(open.echo), u(reason), u(open.sender_conn), u(0)],
        );
        let mut b = PacketBuilder::new(ack, ack_bits);
        if b.push(&self.reg, &m, CLASS_OPEN).is_err() {
            return;
        }
        // a refusal to an endpoint that holds no seat: the first sequenced id
        let Ok(data) = b.finish(0, None) else {
            return;
        };
        capture::log_datagram(&self.reg, "out", None, &data);
        self.out.push(Send { to, data });
    }

    // ----- receiving -------------------------------------------------------------------------

    pub fn receive(&mut self, data: &[u8], from: SocketAddr, now: u64) {
        self.now = now;
        let known = self.position(from);
        capture::log_datagram(&self.reg, "in", known.map(|p| self.peers[p].index), data);
        let decoded = {
            let lookup = self.type_lookup(known);
            let lookup: TypeLookup<'_> = &lookup;
            Packet::decode_with(data, &self.reg, false, lookup)
        };
        let Ok(packet) = decoded else {
            self.dropped += 1;
            return;
        };
        let first_open = packet.messages.first().and_then(open_of);
        let mut pos = known;
        // a known endpoint's Open: the same attempt id is a repeat (answered again in `handle`),
        // a higher one a fresh attempt (the old seat goes, the new id is answered with 0), a lower
        // one stale (dropped, no answer, the seat untouched)
        if let (Some(p), Some(open)) = (known, &first_open) {
            let theirs = self.peers[p].peer_conn;
            if open.sender_conn < theirs {
                self.dropped += 1;
                return;
            }
            if open.sender_conn > theirs {
                self.drop_peer(from, Why::Closed);
                pos = None;
            }
        }
        let pos = match pos {
            Some(p) => p,
            None => {
                let Some(open) = first_open.as_ref() else {
                    self.dropped += 1;
                    return;
                };
                match self.admit_open(from, &packet, open, data) {
                    Some(p) => p,
                    None => return,
                }
            }
        };
        if !self.allowed(self.peers[pos].xuid, from) {
            self.dropped += 1;
            self.drop_peer(from, Why::NotAllowed);
            self.flush();
            return;
        }
        let p = &mut self.peers[pos];
        p.last_heard = now;
        let verdict = p.recv.accept(packet.id);
        if matches!(verdict, RecvVerdict::Dropped) {
            self.dropped += 1;
            return;
        }
        if packet.id != UNSEQUENCED {
            p.ack_due = true;
        }
        let outcome = p.send.on_ack(packet.ack, packet.ack_bits);
        if let Some((ids, _)) = p.cars_wait.as_mut() {
            ids.retain(|id| !outcome.acked.iter().any(|a| a.id == *id));
        }
        if matches!(verdict, RecvVerdict::Duplicate) {
            // a repeated packet: only a repeated Open is answered again
            for m in packet.messages.iter().filter(|m| m.id == MSG_OPEN) {
                self.handle(from, m);
            }
        } else {
            if packet.id != UNSEQUENCED
                && packet
                    .messages
                    .iter()
                    .any(|m| !matches!(m.id, MSG_OPEN_RESPONSE | MSG_OPEN))
            {
                // traffic of the joined game: the completion reached it
                self.peers[pos].sync_confirmed = true;
            }
            for m in &packet.messages {
                self.handle(from, m);
                if self.position(from).is_none() {
                    break;
                }
            }
        }
        self.requeue_lost();
        self.flush();
    }

    /// A new endpoint's OpenConnection: seated when the admission allows it, held while its
    /// grant's proof is expected, else dropped. A refusal is answered with its reason, in the
    /// game's own order (spec §join.0 b).
    fn admit_open(
        &mut self,
        from: SocketAddr,
        packet: &Packet,
        open: &Open,
        data: &[u8],
    ) -> Option<usize> {
        if open.xuid == 0 {
            self.refuse(from, packet.id, open, REASON_NO_XUID);
            return None;
        }
        if !self.allowed(open.xuid, from) {
            if self.admit.proof_expected(open.xuid, self.now) {
                self.held.retain(|h| h.from != from);
                if self.held.len() < HELD_MAX {
                    self.held.push(Held {
                        from,
                        xuid: open.xuid,
                        data: data.to_vec(),
                        until: self.now + HOLD_MS,
                    });
                    return None;
                }
            }
            self.dropped += 1;
            return None;
        }
        self.held.retain(|h| h.from != from);
        let reason = if self.kicked.contains(&open.xuid) {
            REASON_KICKED
        } else if open.version != PROTOCOL_VERSION {
            REASON_VERSION
        } else if open.title != GAME_TITLE {
            REASON_TITLE
        } else {
            REASON_OK
        };
        if reason != REASON_OK {
            self.refuse(from, packet.id, open, reason);
            return None;
        }
        // the admission proved this endpoint for this XUID: an older seat of it is dead
        let stale: Vec<SocketAddr> = self
            .peers
            .iter()
            .filter(|p| p.xuid == open.xuid)
            .map(|p| p.address)
            .collect();
        for a in stale {
            self.drop_peer(a, Why::Closed);
        }
        if self.peers.len() >= self.max_players {
            self.refuse(from, packet.id, open, REASON_FULL);
            return None;
        }
        let index = self.take_index()?;
        let conn = self.next_conn;
        self.next_conn = self.next_conn.wrapping_add(1).max(1);
        let serial = self.next_serial;
        self.next_serial += 1;
        self.peers.push(Peer {
            address: from,
            xuid: open.xuid,
            serial,
            index,
            conn,
            peer_conn: open.sender_conn,
            recv: ReceiveState::new(),
            // the first sequenced id is 0 and the first ack is 0xfffe (spec §1.2)
            send: SendState::starting_at(MAX_PENDING, 0),
            connected: false,
            last_heard: self.now,
            sync_round: 0,
            sync_sends: 0,
            sync_confirmed: false,
            finalise_asked: false,
            finalised_sent: false,
            released: false,
            release_marker: false,
            cars_wait: None,
            cars_flowing: false,
            objects: BTreeMap::new(),
            last_cars: BTreeMap::new(),
            outbox: Vec::new(),
            ack_due: false,
            inbound: BTreeMap::new(),
            last_ping: self.now,
            last_stat: self.now,
            pings: 0,
            pongs: 0,
            rtt_ms: None,
            traffic_sent: false,
            traffic_seq: 0,
            traffic_seen: Default::default(),
        });
        // the Open's own message is answered by `handle`, once its packet id is recorded
        Some(self.peers.len() - 1)
    }

    fn handle(&mut self, from: SocketAddr, m: &Message) {
        let Some(pos) = self.position(from) else {
            return;
        };
        if let Some(open) = open_of(m) {
            self.respond(pos, &open, REASON_OK);
            return;
        }
        let f = match &m.body {
            Body::Object(o) => {
                if self.peers[pos].connected {
                    self.client_object(pos, o);
                }
                return;
            }
            Body::Fields(f) => f.as_slice(),
        };
        match (m.id, f) {
            (MSG_OPEN_RESPONSE, [_, _, FieldValue::U(reason), FieldValue::U(peer), _]) => {
                let p = &mut self.peers[pos];
                if *reason == REASON_RESPONSE_ACK && *peer == p.conn && !p.connected {
                    p.connected = true;
                    self.events.push(GameEvent::PeerSynced {
                        xuid: p.xuid,
                        engine: ENGINE,
                        peer: p.index,
                    });
                    self.on_connected(pos);
                }
            }
            (MSG_PING, [FieldValue::S(echo)]) => {
                let clock = self.clock() as i32;
                let pong = fields(MSG_PONG, vec![FieldValue::S(*echo), FieldValue::S(clock)]);
                self.queue(pos, pong, CLASS_UNRELIABLE);
            }
            (MSG_PONG, [FieldValue::S(echoed), FieldValue::S(clock)]) if *echoed != 0 => {
                // the answer to our Ping carries our own clock back: a round trip sample when it is
                // within 0..10 s, smoothed by 10 % (`0x14227c310`)
                let sample = self.clock().wrapping_sub(*echoed as u32);
                let p = &mut self.peers[pos];
                if sample <= RTT_SAMPLE_MAX_MS {
                    p.pongs += 1;
                    p.rtt_ms = Some(match p.rtt_ms {
                        None => sample,
                        Some(r) => (i64::from(r) + (i64::from(sample) - i64::from(r)) / 10) as u32,
                    });
                }
                // the third leg: Pong(0, the clock just received)
                let leg = fields(MSG_PONG, vec![FieldValue::S(0), FieldValue::S(*clock)]);
                self.queue(pos, leg, CLASS_UNRELIABLE);
            }
            (MSG_CLOSE, [FieldValue::U(peer), _, FieldValue::U(sender)]) => {
                let p = &self.peers[pos];
                // ignored unless both ids match (`0x14227a620`)
                if *peer == p.conn && *sender == p.peer_conn {
                    self.drop_peer(from, Why::Closed);
                }
            }
            (MSG_SERVER_TRAFFIC, [.., FieldValue::S(seq)]) => self.server_traffic(pos, *seq),
            (MSG_FINALISE, []) => self.finalise(pos),
            (MSG_CAR_FULL, _) => self.car_prediction(pos, f),
            _ => {}
        }
    }

    /// Sends the time sync round and ConnectionSyncDone, unsequenced, in one packet.
    fn send_sync(&mut self, pos: usize) {
        let p = &mut self.peers[pos];
        let (round, conn) = (p.sync_round, p.conn);
        p.sync_round = p.sync_round.wrapping_add(1);
        p.sync_sends += 1;
        let clock = self.clock();
        let sync = fields(MSG_TIME_SYNC, vec![u(u32::from(round)), u(clock)]);
        let done = fields(MSG_SYNC_DONE, vec![u(conn)]);
        self.send_now(
            pos,
            vec![(sync, CLASS_UNRELIABLE), (done, CLASS_UNRELIABLE)],
        );
    }

    pub fn tick(&mut self, now: u64) {
        self.now = now;
        let held = std::mem::take(&mut self.held);
        for h in held {
            if self.allowed(h.xuid, h.from) {
                self.receive(&h.data, h.from, now);
            } else if now < h.until && self.admit.proof_expected(h.xuid, now) {
                self.held.push(h);
            }
        }
        for pos in 0..self.peers.len() {
            let p = &self.peers[pos];
            if p.connected && !p.sync_confirmed && p.sync_sends < SYNC_SENDS_MAX {
                self.send_sync(pos);
            }
            let lost = self.peers[pos].send.on_timer(now, RESEND_RTT_MS);
            let _ = lost;
            self.keepalive(pos);
        }
        self.requeue_lost();
        let quiet: Vec<SocketAddr> = self
            .peers
            .iter()
            .filter(|p| now.saturating_sub(p.last_heard) > QUIET_MS)
            .map(|p| p.address)
            .collect();
        for a in quiet {
            self.drop_peer(a, Why::Quiet);
        }
        self.flush();
    }

    /// A connected peer gets an unsequenced Ping(clock) every [`PING_MS`], so that the client
    /// always hears from the world (a client that hears nothing for 10 s drops the connection),
    /// and a statistics line every [`STAT_MS`] with its round trip.
    fn keepalive(&mut self, pos: usize) {
        let now = self.now;
        let p = &mut self.peers[pos];
        if !p.connected {
            return;
        }
        if now.saturating_sub(p.last_ping) >= PING_MS {
            p.last_ping = now;
            p.pings += 1;
            let ping = fields(MSG_PING, vec![FieldValue::S(self.clock() as i32)]);
            self.send_now(pos, vec![(ping, CLASS_UNRELIABLE)]);
        }
        let p = &mut self.peers[pos];
        if now.saturating_sub(p.last_stat) >= STAT_MS {
            p.last_stat = now;
            capture::log_peer(p.index, p.rtt_ms, p.pings, p.pongs);
        }
    }

    /// A ServerTrafficMessage from a client: dropped (a client has no handler for it, so it is not
    /// relayed), but a resend of one already seen is counted, and the first of a connection is
    /// the moment the client waits for the authority's initial traffic state.
    fn server_traffic(&mut self, pos: usize, seq: i32) {
        let p = &mut self.peers[pos];
        if !p.traffic_seen.insert(seq) {
            self.stale += 1;
            return;
        }
        if p.traffic_seen.len() > TRAFFIC_SEEN_MAX {
            p.traffic_seen.pop_first();
        }
        self.traffic_ready(pos);
    }

    /// Sends the peer, once, ClientTrafficMessage type 13 (the traffic state is ready): sequence
    /// 0 and its successors per client, the struct 31/255/-1/0/false, once for each possible
    /// epoch in one reliable packet (the client ignores the wrong ones, spec §join.11).
    pub(super) fn traffic_ready(&mut self, pos: usize) {
        if std::mem::replace(&mut self.peers[pos].traffic_sent, true) {
            return;
        }
        self.queue_traffic(pos, TRAFFIC_READY);
    }

    /// One ClientTrafficMessage of `kind` with the peer's next sequence, for every epoch.
    fn queue_traffic(&mut self, pos: usize, kind: u32) {
        let seq = self.peers[pos].traffic_seq;
        self.peers[pos].traffic_seq = seq.wrapping_add(1);
        for epoch in 0..TRAFFIC_EPOCHS {
            let m = fields(
                MSG_CLIENT_TRAFFIC,
                vec![
                    FieldValue::S(seq as i32),
                    u(31),
                    u(255),
                    FieldValue::S(-1),
                    u(0),
                    FieldValue::Bool(false),
                    u(epoch),
                    u(kind),
                ],
            );
            let class = self
                .reg
                .get(MSG_CLIENT_TRAFFIC)
                .map_or(1, |s| s.send_class());
            self.queue(pos, m, class);
        }
    }

    /// The smoothed round trip of the peer of owner index `index`, in ms.
    pub fn rtt_ms(&self, index: u8) -> Option<u32> {
        self.peers.iter().find(|p| p.index == index)?.rtt_ms
    }

    /// Messages of packets found lost go out again.
    fn requeue_lost(&mut self) {
        for pos in 0..self.peers.len() {
            let again = self.peers[pos].send.take_requeue();
            self.peers[pos].outbox.extend(again);
        }
    }

    /// Closes and drops every peer of `xuid`; how many. A kick is a Close with reason 4 and the
    /// XUID's next Open is refused.
    pub fn kick(&mut self, xuid: u64) -> usize {
        let doomed: Vec<SocketAddr> = self
            .peers
            .iter()
            .filter(|p| p.xuid == xuid)
            .map(|p| p.address)
            .collect();
        if !doomed.is_empty() && !self.kicked.contains(&xuid) {
            self.kicked.push(xuid);
        }
        self.close(&doomed, Why::Kicked, CLOSE_KICKED);
        self.held.retain(|h| h.xuid != xuid);
        self.flush();
        doomed.len()
    }

    pub fn close_all(&mut self) {
        let all: Vec<SocketAddr> = self.peers.iter().map(|p| p.address).collect();
        self.close(&all, Why::Doomed, CLOSE_REMOTE);
        self.held.clear();
        self.flush();
    }

    fn close(&mut self, addresses: &[SocketAddr], why: Why, reason: u32) {
        for a in addresses {
            if let Some(pos) = self.position(*a) {
                let p = &self.peers[pos];
                let m = fields(MSG_CLOSE, vec![u(p.peer_conn), u(reason), u(p.conn)]);
                self.send_now(pos, vec![(m, CLASS_CLOSE)]);
            }
            self.drop_peer(*a, why);
        }
    }
}
