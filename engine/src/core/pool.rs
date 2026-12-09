// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-only; see LICENSE and NOTICE.
//! The lobby data pool channel 0x3E96 (DEDICATED_SERVER.md §5.4; OD-253, CR-S118 / CR-L54): the
//! members' launchers stream their own exportable rows to each other through the host's engine,
//! which forwards and **stores nothing**.
//!
//! Framing: a STUN indication (RFC 5389 header, magic cookie, big-endian, no FINGERPRINT) of type
//! `0x3E96` with one attribute `0xC0FE`: `ver u8 (1) ‖ op u8 ‖ peer u64 ‖ transfer u32 ‖ seq u16 ‖
//! total u16 ‖ kind u8 ‖ codec u8 ‖ length u16 ‖ payload[length]`, at most 1,152 bytes (larger
//! than STUN's 548: the pool's sockets are the launchers', FIUP kind 2, never the hook's).
//!
//! The relay rules: the sender is the peer of a launcher proof (or the host's own launcher at the
//! `127.0.0.1` endpoint `world.pool_endpoint` named, CR-S127); `peer` is overwritten with the
//! sender's XUID; a chunk, cancel or seal fans out to every other member, an ack goes to the
//! transfer's origin only. Rates (CR-S127): each datagram costs its size × its receivers, charged
//! to the sender (128 KiB/s, 512 datagrams/s) and to the world's egress (256 KiB/s); past any of
//! them it is dropped, never queued. Each (sender, receiver) pair may carry 64 MiB for the lobby's
//! life (B1f); a receiver past it is left out.
//! Nothing here holds a payload past the call; the engine logs no XUID, size or byte of it.

use std::{collections::HashMap, net::SocketAddr};

use super::game::Send;
use crate::stun::{self, MAGIC_COOKIE, TxId};

/// The indication's message type.
pub const MSG_TYPE: u16 = 0x3E96;
/// Its one attribute.
pub const ATTR: u16 = 0xC0FE;
pub const VERSION: u8 = 1;
/// `ver` to `length`: the attribute's fixed fields.
pub const FIELDS_LEN: usize = 22;
/// A chunk's largest payload (CONTRACTS.md open question 2: 1,100 bytes, no leg enforces 548).
pub const PAYLOAD_MAX: usize = 1100;
/// A seal's payload: the sender's Ed25519 signature (LOCAL_SERVER.md §3.2).
pub const SEAL_LEN: usize = 64;
/// A transfer's most chunks.
pub const TOTAL_MAX: u16 = 4096;
/// The largest pool datagram (20 header + 4 attribute + 22 fields + 1,100 payload + padding).
pub const DATAGRAM_MAX: usize = 1152;
/// A member's charged bytes per second: each accepted datagram costs its size × its receivers
/// (CR-S127; inside the side channels' 2 MiB/s per peer).
pub const MEMBER_BYTES_PER_SEC: u64 = 128 * 1024;
/// A member's datagrams per second (whatever their size: 48-byte acks cannot flood the host).
pub const MEMBER_PACKETS_PER_SEC: u64 = 512;
/// The world's 0x3E96 egress per second (fan-out, acks and the host's own rows, direct and
/// relayed, CR-S127); past it datagrams are dropped, never queued.
pub const WORLD_EGRESS_BYTES_PER_SEC: u64 = 256 * 1024;
/// The bytes one sender may send one receiver for the lobby's life (B1f: per pair, so a re-export
/// to each newcomer never runs a member out); past it that pair's 0x3E96 is dropped.
pub const PAIR_BYTES_MAX: u64 = 64 * 1024 * 1024;
/// (sender, receiver) pairs tracked (fails closed past it: 64 × 64).
pub const PAIRS_MAX: usize = MEMBERS_MAX * MEMBERS_MAX;
/// Members whose budget the relay tracks (a lobby has at most 12; kicked and rejoined members
/// keep their entry, so the cap is generous and fails closed).
pub const MEMBERS_MAX: usize = 64;
/// Receivers one datagram fans out to.
pub const RECEIVERS_MAX: usize = 32;
/// A member's resend requests (`op 5`, CR-S136): at most one per this many ms.
pub const RESEND_EVERY_MS: u64 = 10_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    Chunk = 1,
    Ack = 2,
    Cancel = 3,
    Seal = 4,
    /// CR-S136: a member whose local server lost its pool asks the others to send their rows
    /// again (fanned out, not acknowledged).
    Resend = 5,
}

impl Op {
    fn of(b: u8) -> Option<Op> {
        Some(match b {
            1 => Op::Chunk,
            2 => Op::Ack,
            3 => Op::Cancel,
            4 => Op::Seal,
            5 => Op::Resend,
            _ => return None,
        })
    }
}

/// One decoded pool datagram.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub txid: TxId,
    pub op: Op,
    pub peer: u64,
    pub transfer: u32,
    pub seq: u16,
    pub total: u16,
    /// 1 card, 2 score, 3 ghost, 4 livery (LOCAL_SERVER.md §3).
    pub kind: u8,
    /// 0 none, 1 Brotli.
    pub codec: u8,
    pub payload: Vec<u8>,
}

/// Whether `data` is a pool datagram at all (STUN-shaped header of type 0x3E96 with the magic
/// cookie): such a datagram is the pool's, valid or not, and never reaches the game or the NAT.
pub fn is_pool(data: &[u8]) -> bool {
    data.len() >= stun::HEADER_LEN
        && u16::from_be_bytes([data[0], data[1]]) == MSG_TYPE
        && data[4..8] == MAGIC_COOKIE.to_be_bytes()
}

/// The strict reading of §5.4; `None` for anything it drops.
pub fn decode(data: &[u8]) -> Option<Frame> {
    let n = data.len();
    if !is_pool(data)
        || n > DATAGRAM_MAX
        || !n.is_multiple_of(4)
        || usize::from(u16::from_be_bytes([data[2], data[3]])) != n - stun::HEADER_LEN
        || n < stun::HEADER_LEN + 4 + FIELDS_LEN
    {
        return None;
    }
    let at = stun::HEADER_LEN;
    let attr = u16::from_be_bytes([data[at], data[at + 1]]);
    let alen = usize::from(u16::from_be_bytes([data[at + 2], data[at + 3]]));
    // exactly one attribute, its padding zero
    if attr != ATTR || at + 4 + alen.next_multiple_of(4) != n || alen < FIELDS_LEN {
        return None;
    }
    if data[at + 4 + alen..].iter().any(|b| *b != 0) {
        return None;
    }
    let v = &data[at + 4..at + 4 + alen];
    let be16 = |i: usize| u16::from_be_bytes([v[i], v[i + 1]]);
    let op = Op::of(v[1])?;
    let peer = u64::from_be_bytes(v[2..10].try_into().ok()?);
    let transfer = u32::from_be_bytes(v[10..14].try_into().ok()?);
    let (seq, total, kind, codec) = (be16(14), be16(16), v[18], v[19]);
    let length = usize::from(be16(20));
    if v[0] != VERSION
        || length != alen - FIELDS_LEN
        || total == 0
        || total > TOTAL_MAX
        || codec > 1
        || (op == Op::Resend) != (kind == 0)
        || kind > 4
    {
        return None;
    }
    let ok = match op {
        Op::Chunk => seq < total && (1..=PAYLOAD_MAX).contains(&length),
        // an ack names a chunk (seq < total) or the seal (seq = total)
        Op::Ack => seq <= total && length == 0,
        Op::Cancel => seq < total && length == 0,
        Op::Seal => seq == total && length == SEAL_LEN,
        Op::Resend => seq == 0 && total == 1 && codec == 0 && length == 0,
    };
    let mut txid: TxId = [0; 12];
    txid.copy_from_slice(&data[8..20]);
    ok.then(|| Frame {
        txid,
        op,
        peer,
        transfer,
        seq,
        total,
        kind,
        codec,
        payload: v[FIELDS_LEN..].to_vec(),
    })
}

/// The datagram of `f` (padding zero).
pub fn encode(f: &Frame) -> Vec<u8> {
    let mut v = Vec::with_capacity(FIELDS_LEN + f.payload.len());
    v.push(VERSION);
    v.push(f.op as u8);
    v.extend_from_slice(&f.peer.to_be_bytes());
    v.extend_from_slice(&f.transfer.to_be_bytes());
    v.extend_from_slice(&f.seq.to_be_bytes());
    v.extend_from_slice(&f.total.to_be_bytes());
    v.push(f.kind);
    v.push(f.codec);
    v.extend_from_slice(&(f.payload.len() as u16).to_be_bytes());
    v.extend_from_slice(&f.payload);
    stun::indication(MSG_TYPE, &f.txid, &[(ATTR, v.as_slice())])
}

/// A token bucket refilled at `rate` per second up to one second's worth (monotonic ms).
#[derive(Debug, Clone, Copy)]
struct Bucket {
    tokens: u64,
    at: u64,
}

impl Bucket {
    fn full(rate: u64, now: u64) -> Bucket {
        Bucket {
            tokens: rate,
            at: now,
        }
    }

    fn refill(&mut self, rate: u64, now: u64) {
        let add = now.saturating_sub(self.at).saturating_mul(rate) / 1000;
        self.tokens = self.tokens.saturating_add(add).min(rate);
        self.at = self.at.max(now);
    }
}

/// One member's budget.
#[derive(Debug, Clone, Copy)]
struct Budget {
    bytes: Bucket,
    packets: Bucket,
}

/// What the relay did (`stats` `poolUp`/`poolDown`/`poolDropped`; never logged per member).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Counters {
    pub up: u64,
    pub down: u64,
    pub dropped: u64,
}

impl Counters {
    pub fn add(&mut self, o: &Counters) {
        self.up = self.up.saturating_add(o.up);
        self.down = self.down.saturating_add(o.down);
        self.dropped = self.dropped.saturating_add(o.dropped);
    }
}

/// A member's pool socket: its XUID and the endpoint it is reached at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Member {
    pub xuid: u64,
    pub endpoint: SocketAddr,
}

/// The relay of one lobby: the members' budgets, the world's egress bucket and the host
/// launcher's endpoint.
#[derive(Debug, Default)]
pub struct PoolRelay {
    budgets: HashMap<u64, Budget>,
    /// Bytes sent per (sender, receiver) for the lobby's life.
    pairs: HashMap<(u64, u64), u64>,
    /// When each member's last resend request (`op 5`) was forwarded.
    resends: HashMap<u64, u64>,
    egress: Option<Bucket>,
    /// The host's own launcher: `127.0.0.1:<port>` as `world.pool_endpoint` named it (CR-S127);
    /// `None`: every loopback 0x3E96 is dropped.
    pub host_socket: Option<SocketAddr>,
    pub counters: Counters,
}

impl PoolRelay {
    pub fn drop_one(&mut self) {
        self.counters.dropped = self.counters.dropped.saturating_add(1);
    }

    /// Takes one datagram costing `cost` charged bytes from `xuid`'s budgets and the world's
    /// egress at `now`, all or nothing: false past [`MEMBER_PACKETS_PER_SEC`],
    /// [`MEMBER_BYTES_PER_SEC`] or [`WORLD_EGRESS_BYTES_PER_SEC`].
    fn charge(&mut self, xuid: u64, cost: u64, now: u64) -> bool {
        if !self.budgets.contains_key(&xuid) && self.budgets.len() >= MEMBERS_MAX {
            return false;
        }
        let b = self.budgets.entry(xuid).or_insert(Budget {
            bytes: Bucket::full(MEMBER_BYTES_PER_SEC, now),
            packets: Bucket::full(MEMBER_PACKETS_PER_SEC, now),
        });
        b.bytes.refill(MEMBER_BYTES_PER_SEC, now);
        b.packets.refill(MEMBER_PACKETS_PER_SEC, now);
        let egress = self
            .egress
            .get_or_insert(Bucket::full(WORLD_EGRESS_BYTES_PER_SEC, now));
        egress.refill(WORLD_EGRESS_BYTES_PER_SEC, now);
        if b.packets.tokens < 1 || b.bytes.tokens < cost || egress.tokens < cost {
            return false;
        }
        b.packets.tokens -= 1;
        b.bytes.tokens -= cost;
        egress.tokens -= cost;
        true
    }

    /// Bytes `sender` sent `receiver` in this lobby (tests).
    pub fn spent(&self, sender: u64, receiver: u64) -> u64 {
        self.pairs.get(&(sender, receiver)).copied().unwrap_or(0)
    }

    /// Whether `sender` may send `receiver` another `len` bytes (its pair budget, B1f).
    fn pair_room(&self, sender: u64, receiver: u64, len: u64) -> bool {
        match self.pairs.get(&(sender, receiver)) {
            Some(s) => s.saturating_add(len) <= PAIR_BYTES_MAX,
            None => self.pairs.len() < PAIRS_MAX && len <= PAIR_BYTES_MAX,
        }
    }

    /// One up datagram `frame` (`len` bytes on the wire) from member `sender`, `members` the
    /// lobby's pool sockets now (the sender's own among them or not): what goes down. The
    /// sender pays `len` × receivers (at least one), the world's egress the same; a receiver whose
    /// pair with the sender spent its 64 MiB is left out (none left: dropped).
    pub fn forward(
        &mut self,
        mut frame: Frame,
        sender: u64,
        len: usize,
        members: &[Member],
        now: u64,
    ) -> Vec<Send> {
        let up_ok = match frame.op {
            // up, a chunk, cancel or seal names nobody; an ack names its transfer's origin
            Op::Chunk | Op::Cancel | Op::Seal | Op::Resend => frame.peer == 0,
            Op::Ack => frame.peer != 0 && frame.peer != sender,
        };
        // CR-S136: at most one resend request per member per 10 s
        let resend = frame.op == Op::Resend;
        let resend_ok = !resend
            || match self.resends.get(&sender) {
                Some(at) => now.saturating_sub(*at) >= RESEND_EVERY_MS,
                None => self.resends.len() < MEMBERS_MAX,
            };
        if !up_ok || !resend_ok {
            self.drop_one();
            return Vec::new();
        }
        let mut to: Vec<Member> = Vec::new();
        let mut wanted_any = false;
        for m in members {
            let wanted = match frame.op {
                Op::Ack => m.xuid == frame.peer,
                _ => m.xuid != sender,
            };
            if !wanted || to.iter().any(|t| t.endpoint == m.endpoint) {
                continue;
            }
            wanted_any = true;
            if to.len() < RECEIVERS_MAX && self.pair_room(sender, m.xuid, len as u64) {
                to.push(*m);
            }
        }
        if wanted_any && to.is_empty() {
            self.drop_one();
            return Vec::new();
        }
        let cost = (len as u64).saturating_mul(to.len().max(1) as u64);
        if !self.charge(sender, cost, now) {
            self.drop_one();
            return Vec::new();
        }
        self.counters.up = self.counters.up.saturating_add(1);
        if resend {
            self.resends.insert(sender, now);
        }
        for m in &to {
            *self.pairs.entry((sender, m.xuid)).or_insert(0) += len as u64;
        }
        frame.peer = sender;
        let data = encode(&frame);
        let out: Vec<Send> = to
            .into_iter()
            .map(|m| Send {
                to: m.endpoint,
                data: data.clone(),
            })
            .collect();
        self.counters.down = self.counters.down.saturating_add(out.len() as u64);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chunk(payload: usize) -> Frame {
        Frame {
            txid: [7; 12],
            op: Op::Chunk,
            peer: 0,
            transfer: 0x0102_0304,
            seq: 0,
            total: 2,
            kind: 3,
            codec: 1,
            payload: vec![0xAB; payload],
        }
    }

    #[test]
    fn the_largest_chunk_is_1148_bytes_and_round_trips() {
        let f = chunk(PAYLOAD_MAX);
        let d = encode(&f);
        assert_eq!(d.len(), 1148);
        assert!(d.len() <= DATAGRAM_MAX);
        assert_eq!(decode(&d), Some(f));
        let too_big = encode(&chunk(PAYLOAD_MAX + 1));
        assert!(is_pool(&too_big) && decode(&too_big).is_none());
    }

    #[test]
    fn every_ops_shape_is_checked() {
        let mut f = chunk(0);
        assert!(decode(&encode(&f)).is_none(), "an empty chunk");
        f.op = Op::Ack;
        assert!(decode(&encode(&f)).is_some());
        f.seq = 2;
        assert!(decode(&encode(&f)).is_some(), "an ack of the seal");
        f.seq = 3;
        assert!(decode(&encode(&f)).is_none());
        f.op = Op::Cancel;
        f.seq = 2;
        assert!(decode(&encode(&f)).is_none());
        f.seq = 0;
        assert!(decode(&encode(&f)).is_some());
        f.op = Op::Seal;
        f.payload = vec![1; SEAL_LEN];
        assert!(decode(&encode(&f)).is_none(), "seq must be total");
        f.seq = 2;
        assert!(decode(&encode(&f)).is_some());
        for (kind, codec) in [(0, 0), (5, 0), (1, 2)] {
            let mut g = chunk(10);
            (g.kind, g.codec) = (kind, codec);
            assert!(decode(&encode(&g)).is_none(), "{kind} {codec}");
        }
        let mut g = chunk(10);
        g.total = 0;
        assert!(decode(&encode(&g)).is_none());
        g.total = TOTAL_MAX + 1;
        g.seq = 0;
        assert!(decode(&encode(&g)).is_none());
        let mut d = encode(&chunk(10));
        d[24] = 2; // ver
        assert!(decode(&d).is_none());
        let mut d = encode(&chunk(9)); // 3 bytes of padding
        let n = d.len();
        d[n - 1] = 1;
        assert!(decode(&d).is_none(), "padding is zero");
    }

    fn members(n: u16) -> Vec<Member> {
        (0..n)
            .map(|i| Member {
                xuid: 11 + u64::from(i),
                endpoint: SocketAddr::from(([192, 0, 2, 10], 4001 + i)),
            })
            .collect()
    }

    #[test]
    fn a_chunk_fans_out_and_an_ack_goes_back_with_the_sender_named() {
        let mut r = PoolRelay::default();
        let out = r.forward(chunk(100), 11, 148, &members(3), 0);
        assert_eq!(out.len(), 2);
        for s in &out {
            assert_eq!(decode(&s.data).unwrap().peer, 11);
        }
        assert_eq!(
            (r.spent(11, 12), r.spent(11, 13)),
            (148, 148),
            "len to each receiver"
        );
        let mut ack = chunk(0);
        (ack.op, ack.peer) = (Op::Ack, 11);
        let out = r.forward(ack.clone(), 13, 48, &members(3), 0);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].to, members(3)[0].endpoint);
        assert_eq!(decode(&out[0].data).unwrap().peer, 13);
        // up, a chunk naming somebody, or an ack naming nobody or its own sender, is dropped
        let mut bad = chunk(10);
        bad.peer = 12;
        assert!(r.forward(bad, 11, 60, &members(3), 0).is_empty());
        ack.peer = 13;
        assert!(r.forward(ack, 13, 48, &members(3), 0).is_empty());
        assert_eq!(r.counters.dropped, 2);
        assert_eq!((r.counters.up, r.counters.down), (2, 3));
    }

    #[test]
    fn the_fan_out_is_charged_to_the_sender_and_the_worlds_egress() {
        let per = 1148u64;
        // 11 receivers: 12,628 charged bytes a chunk; 128 KiB holds 10 of them
        let mut r = PoolRelay::default();
        let fits = MEMBER_BYTES_PER_SEC / (per * 11);
        for _ in 0..fits {
            assert_eq!(r.forward(chunk(1100), 11, 1148, &members(12), 0).len(), 11);
        }
        assert!(r.forward(chunk(1100), 11, 1148, &members(12), 0).is_empty());
        // another member's own bucket is full, but the world's 256 KiB egress caps both
        let mut sent = 0;
        while !r.forward(chunk(1100), 12, 1148, &members(12), 0).is_empty() {
            sent += 1;
        }
        assert_eq!(
            (fits + sent) * per * 11,
            (WORLD_EGRESS_BYTES_PER_SEC / (per * 11)) * per * 11
        );
        // a second later both refill
        assert!(
            !r.forward(chunk(1100), 11, 1148, &members(12), 1000)
                .is_empty()
        );
    }

    #[test]
    fn a_member_gets_512_datagrams_a_second_whatever_their_size() {
        let mut r = PoolRelay::default();
        let mut ack = chunk(0);
        (ack.op, ack.peer) = (Op::Ack, 12);
        for _ in 0..MEMBER_PACKETS_PER_SEC {
            assert_eq!(r.forward(ack.clone(), 11, 48, &members(3), 0).len(), 1);
        }
        assert!(r.forward(ack.clone(), 11, 48, &members(3), 0).is_empty());
        assert_eq!(r.forward(ack, 11, 48, &members(3), 1000).len(), 1);
    }

    #[test]
    fn each_sender_receiver_pair_has_64_mib_for_the_lobby() {
        let mut r = PoolRelay::default();
        let per = 1148u64;
        let mut now = 0;
        let mut spent = 0u64;
        // one receiver (12): 1,148 bytes a chunk, 10 ms apart (well under every rate)
        while spent + per <= PAIR_BYTES_MAX {
            assert!(
                !r.forward(chunk(1100), 11, 1148, &members(2), now)
                    .is_empty()
            );
            spent += per;
            now += 10;
        }
        assert_eq!(r.spent(11, 12), spent);
        now += 10_000;
        assert!(
            r.forward(chunk(1100), 11, 1148, &members(2), now)
                .is_empty(),
            "that pair is done until the lobby ends"
        );
        // a newcomer (13) still gets the sender's re-export, and only it
        let out = r.forward(chunk(1100), 11, 1148, &members(3), now + 10);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].to, members(3)[2].endpoint);
        assert_eq!(r.spent(11, 13), per);
        // the full pair also leaves other senders alone
        assert_eq!(
            r.forward(chunk(1100), 13, 1148, &members(3), now + 20)
                .len(),
            2
        );
    }

    fn resend() -> Frame {
        Frame {
            txid: [9; 12],
            op: Op::Resend,
            peer: 0,
            transfer: 0x5151_5151,
            seq: 0,
            total: 1,
            kind: 0,
            codec: 0,
            payload: Vec::new(),
        }
    }

    #[test]
    fn a_resend_request_has_one_shape() {
        assert_eq!(decode(&encode(&resend())), Some(resend()));
        for bad in [
            Frame {
                seq: 1,
                total: 2,
                ..resend()
            },
            Frame {
                total: 2,
                ..resend()
            },
            Frame {
                kind: 1,
                ..resend()
            },
            Frame {
                codec: 1,
                ..resend()
            },
            Frame {
                payload: vec![1],
                ..resend()
            },
        ] {
            assert!(decode(&encode(&bad)).is_none(), "{bad:?}");
        }
        // kind 0 is a resend request's only
        assert!(
            decode(&encode(&Frame {
                kind: 0,
                ..chunk(10)
            }))
            .is_none()
        );
    }

    #[test]
    fn a_resend_request_fans_out_once_per_member_per_10_s() {
        let mut r = PoolRelay::default();
        let out = r.forward(resend(), 11, 48, &members(3), 0);
        assert_eq!(out.len(), 2);
        for s in &out {
            assert_eq!(decode(&s.data).unwrap().peer, 11);
        }
        // charged like any datagram: 48 bytes to each receiver
        assert_eq!((r.spent(11, 12), r.spent(11, 13)), (48, 48));
        assert!(r.forward(resend(), 11, 48, &members(3), 9_999).is_empty());
        // another member's request is its own
        assert_eq!(r.forward(resend(), 12, 48, &members(3), 9_999).len(), 2);
        assert_eq!(r.forward(resend(), 11, 48, &members(3), 10_000).len(), 2);
        // up, it names nobody
        let named = Frame {
            peer: 12,
            ..resend()
        };
        assert!(r.forward(named, 13, 48, &members(3), 20_000).is_empty());
        assert_eq!(r.counters.dropped, 2);
    }
}
