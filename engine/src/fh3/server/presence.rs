// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-only; see LICENSE and NOTICE.
//! What the world does with objects (spec §join.3-§join.7): its own SessionHostSynced and
//! WeatherSynced for a joiner, the other players' objects as a snapshot, the clients' Player,
//! Console and Car objects relayed to the others under the owner's index (kind B) with the
//! server-owned variables stripped, the console update that answers FinaliseSessionEntry (kind
//! C), the cars' release and car predictions, and the leader flag.

use super::{
    BitRun, Body, FieldValue, KeyKind, MSG_CAR_FULL, Message, Obj, ObjectKey, ObjectMessage,
    Server, Why, next_in, plain,
};
use crate::{
    core::game::GameEvent,
    fh2::codec::object::{PAYLOAD_MAX_BITS, seq_next},
    fh3::codec::synced::{bits_value, bool_value, schema},
};

/// The routers whose objects the clients create and the world relays: Player, Car, Console.
const PLAYER: u8 = 1;
const CAR: u8 = 2;
const CONSOLE: u8 = 3;
const LOBBY: u8 = 6;

/// Object sequences count modulo 255; an update up to 127 ahead waits for the gap to fill.
const SEQ_MOD: u8 = 0xff;
const SEQ_AHEAD_MAX: u8 = 127;

/// One object's order record of the client's own writes.
pub(super) struct Inbound {
    /// The last sequence applied.
    last: u8,
    /// Writes ahead of `last`, by their sequence, waiting for the gap to fill.
    pending: BTreeMap<u8, ObjectMessage>,
}

/// How far `seq` is ahead of `last`, modulo 255 (0 a repeat); `None` for the invalid 255.
fn ahead(seq: u8, last: u8) -> Option<u8> {
    (seq != SEQ_MOD).then(|| ((u16::from(seq) + 255 - u16::from(last)) % 255) as u8)
}
const WEATHER: u8 = 10;

/// `PlayerData.XUID`, `PlayerData.IsLeader`, `ConsoleSynced.SessionEntryFinalised`,
/// `SessionHostSynced.LobbyType`, `.PrivacyMode`, `WeatherSynced.WaitingForSettings`, `.Universe`.
pub const PLAYER_XUID_VAR: u32 = 61;
pub const IS_LEADER_VAR: u32 = 215;
pub const SESSION_ENTRY_FINALISED_VAR: u32 = 10;
pub const LOBBY_TYPE_VAR: u32 = 11;
pub const PRIVACY_MODE_VAR: u32 = 13;
pub const WAITING_FOR_SETTINGS_VAR: u32 = 7;
pub const WEATHER_UNIVERSE_VAR: u32 = 8;
/// Online Free Roam: `NetworkLobbyType` 2 and `UniverseIds` 29.
pub const LOBBY_FREE_ROAM: u32 = 2;
pub const UNIVERSE_ONLINE_FREE_ROAM: u32 = 29;

fn encode(router: u8, vars: &[(u32, BitRun)]) -> BitRun {
    schema(router, 0)
        .and_then(|s| s.encode(vars.iter().map(|(k, v)| (k, v))).ok())
        .unwrap_or_default()
}

fn relay_key(owner: u8, id: u32) -> ObjectKey {
    ObjectKey {
        kind: KeyKind::B { owner },
        id,
    }
}

fn local_key(id: u32) -> ObjectKey {
    ObjectKey {
        kind: KeyKind::C,
        id,
    }
}

/// As many variables, in order, as fit one object payload.
fn fit(router: u8, vars: &BTreeMap<u32, BitRun>) -> (BitRun, usize) {
    let all = encode(
        router,
        &vars
            .iter()
            .map(|(k, v)| (*k, v.clone()))
            .collect::<Vec<_>>(),
    );
    if all.len() <= PAYLOAD_MAX_BITS {
        return (all, 0);
    }
    let mut kept = Vec::new();
    let mut bits = 0;
    let id_bits = schema(router, 0).map_or(0, |s| usize::from(s.ty.var_id_bits));
    for (k, v) in vars {
        if bits + id_bits + v.len() > PAYLOAD_MAX_BITS {
            continue;
        }
        bits += id_bits + v.len();
        kept.push((*k, v.clone()));
    }
    let left = vars.len() - kept.len();
    (encode(router, &kept), left)
}

use std::collections::BTreeMap;

impl Server {
    /// The client's ResponseAck arrived: the sync completion, the world's objects, and what the
    /// others already hold (spec §join.3 steps 4-8).
    pub(super) fn on_connected(&mut self, pos: usize) {
        self.send_sync(pos);
        let host_vars = [
            (LOBBY_TYPE_VAR, bits_value(LOBBY_FREE_ROAM, 4)),
            (PRIVACY_MODE_VAR, bits_value(u32::from(self.private), 2)),
        ];
        let host = ObjectMessage::Create {
            router: LOBBY,
            key: plain(0),
            type_index: 0,
            seq: next_in(&mut self.host_rcv, self.peers[pos].serial),
            payload: encode(LOBBY, &host_vars),
        };
        self.queue_object(pos, host);
        let weather_vars = [
            (WAITING_FOR_SETTINGS_VAR, bool_value(false)),
            (
                WEATHER_UNIVERSE_VAR,
                bits_value(UNIVERSE_ONLINE_FREE_ROAM, 5),
            ),
        ];
        let weather = ObjectMessage::Create {
            router: WEATHER,
            key: plain(0),
            type_index: 0,
            seq: next_in(&mut self.weather_rcv, self.peers[pos].serial),
            payload: encode(WEATHER, &weather_vars),
        };
        self.queue_object(pos, weather);
        // the other players' objects, except their cars (those wait for the finalise): each is
        // the first message of its object to this receiver, so its sequence is 0
        let joiner = self.peers[pos].serial;
        let mut snapshot = Vec::new();
        for o in self
            .peers
            .iter_mut()
            .filter(|o| o.connected && o.serial != joiner)
        {
            let owner = o.index;
            for ((router, id), obj) in o.objects.iter_mut() {
                if *router == CAR {
                    continue;
                }
                let (payload, _) = fit(*router, &obj.vars);
                snapshot.push(ObjectMessage::Create {
                    router: *router,
                    key: relay_key(owner, *id),
                    type_index: obj.ty,
                    seq: obj.next_for(joiner),
                    payload,
                });
            }
        }
        for m in snapshot {
            self.queue_object(pos, m);
        }
        self.elect();
    }

    /// The payload's variables without the server-owned ones; `None` (and counted) when it does
    /// not decode or names another XUID than the seat's.
    fn client_vars(
        &mut self,
        pos: usize,
        router: u8,
        payload: &BitRun,
    ) -> Option<Vec<(u32, BitRun)>> {
        let schema = schema(router, 0)?;
        let Ok(vars) = schema.decode(payload) else {
            self.dropped += 1;
            return None;
        };
        if router == PLAYER
            && let Some((_, run)) = vars.iter().find(|(id, _)| *id == PLAYER_XUID_VAR)
            && run.reader().read_u64().ok() != Some(self.peers[pos].xuid)
        {
            self.dropped += 1;
            return None;
        }
        Some(
            vars.into_iter()
                .filter(|(id, _)| !schema.var(*id).is_some_and(|v| v.server_owned))
                .collect(),
        )
    }

    /// Sends one message about object `(router, id)` of peer `from` to every other connected peer
    /// (a car only to the ones released), each with that receiver's own next sequence of the
    /// object: the owner's relayed messages and the server's own writes share one gapless run.
    /// `remove` takes the object out (a delete).
    fn relay_with(
        &mut self,
        from: usize,
        router: u8,
        id: u32,
        remove: bool,
        build: impl Fn(u8) -> ObjectMessage,
    ) {
        let Some(mut obj) = self.peers[from].objects.remove(&(router, id)) else {
            return;
        };
        let serial = self.peers[from].serial;
        for r in 0..self.peers.len() {
            let p = &self.peers[r];
            if p.serial == serial || !p.connected || (router == CAR && !p.released) {
                continue;
            }
            let seq = obj.next_for(p.serial);
            self.queue_object(r, build(seq));
        }
        if !remove {
            self.peers[from].objects.insert((router, id), obj);
        }
    }
    /// An object message from a connected client, filtered by the object's order record as the
    /// game's own receiver does (spec §join.10 item 3): a create starts the record at its
    /// sequence (a create not newer than a live object is a resend and is skipped); an update or
    /// delete is applied only when it is the next sequence (modulo 255), one up to 127 ahead waits
    /// until the gap fills, an older or repeated one (a resend in a new packet) is dropped.
    pub(super) fn client_object(&mut self, pos: usize, o: &ObjectMessage) {
        let (router, key) = (o.router(), o.key());
        if !matches!(router, PLAYER | CAR | CONSOLE) || key.kind != KeyKind::Own {
            return;
        }
        let at = (router, key.id);
        match o {
            ObjectMessage::Create { seq, .. } => {
                if *seq == SEQ_MOD {
                    return;
                }
                if let Some(rec) = self.peers[pos].inbound.get(&at)
                    && !matches!(ahead(*seq, rec.last), Some(1..=SEQ_AHEAD_MAX))
                {
                    self.stale += 1;
                    return;
                }
                self.apply_client_object(pos, o);
                if self.peers[pos].objects.contains_key(&at) {
                    self.peers[pos].inbound.insert(
                        at,
                        Inbound {
                            last: *seq,
                            pending: BTreeMap::new(),
                        },
                    );
                }
            }
            ObjectMessage::Update { seq, .. } | ObjectMessage::Delete { seq, .. } => {
                let mut ready = Vec::new();
                {
                    // no record: no such object
                    let Some(rec) = self.peers[pos].inbound.get_mut(&at) else {
                        return;
                    };
                    match ahead(*seq, rec.last) {
                        Some(1) => {
                            rec.last = *seq;
                            ready.push(o.clone());
                            while let Some(n) = rec.pending.remove(&seq_next(rec.last)) {
                                rec.last = seq_next(rec.last);
                                ready.push(n);
                            }
                        }
                        Some(2..=SEQ_AHEAD_MAX) => {
                            if rec.pending.len() <= usize::from(SEQ_AHEAD_MAX) {
                                rec.pending.insert(*seq, o.clone());
                            }
                        }
                        _ => self.stale += 1,
                    }
                }
                for m in ready {
                    if matches!(m, ObjectMessage::Delete { .. }) {
                        self.peers[pos].inbound.remove(&at);
                    }
                    self.apply_client_object(pos, &m);
                }
            }
            _ => {}
        }
    }

    /// Applies an object message of a client that passed the order filter.
    fn apply_client_object(&mut self, pos: usize, o: &ObjectMessage) {
        let (router, key) = (o.router(), o.key());
        let owner = self.peers[pos].index;
        match o {
            ObjectMessage::Create {
                type_index,
                payload,
                ..
            } => {
                if *type_index != 0 {
                    return;
                }
                let Some(vars) = self.client_vars(pos, router, payload) else {
                    return;
                };
                let vars: BTreeMap<u32, BitRun> = vars.into_iter().collect();
                let (payload, _) = fit(router, &vars);
                let obj = Obj {
                    ty: 0,
                    auth: None,
                    rcv: BTreeMap::new(),
                    vars,
                };
                self.peers[pos].objects.insert((router, key.id), obj);
                self.relay_with(pos, router, key.id, false, |seq| ObjectMessage::Create {
                    router,
                    key: relay_key(owner, key.id),
                    type_index: 0,
                    seq,
                    payload: payload.clone(),
                });
                match router {
                    PLAYER => self.player_created(pos),
                    CONSOLE => self.console_update(pos),
                    _ => {}
                }
            }
            ObjectMessage::Update { payload, .. } => {
                if !self.peers[pos].objects.contains_key(&(router, key.id)) {
                    return;
                }
                let Some(vars) = self.client_vars(pos, router, payload) else {
                    return;
                };
                let Some(obj) = self.peers[pos].objects.get_mut(&(router, key.id)) else {
                    return;
                };
                let sent = vars.clone();
                obj.vars.extend(vars);
                if sent.is_empty() {
                    return;
                }
                let payload = encode(router, &sent);
                self.relay_with(pos, router, key.id, false, |seq| ObjectMessage::Update {
                    router,
                    key: relay_key(owner, key.id),
                    seq,
                    payload: payload.clone(),
                });
            }
            ObjectMessage::Delete { .. } => {
                if router == CAR {
                    self.peers[pos].last_cars.remove(&key.id);
                }
                self.relay_with(pos, router, key.id, true, |seq| ObjectMessage::Delete {
                    router,
                    key: relay_key(owner, key.id),
                    seq,
                });
                if router == PLAYER {
                    self.elect();
                }
            }
            _ => {}
        }
    }

    /// FinaliseSessionEntry: the console's SessionEntryFinalised, then the other players' cars.
    pub(super) fn finalise(&mut self, pos: usize) {
        // a repeat (the client resends until acked) is answered once
        if std::mem::replace(&mut self.peers[pos].finalise_asked, true) {
            self.stale += 1;
            return;
        }
        // a client that never sent a ServerTrafficMessage still waits for the traffic state
        self.traffic_ready(pos);
        self.console_update(pos);
        self.release_joiner(pos);
    }

    /// Once the client asked to finalise and its console exists: variable 10 true on the
    /// client's own console, kind C (spec §join.3 step 12).
    pub(super) fn console_update(&mut self, pos: usize) {
        let p = &mut self.peers[pos];
        if !p.finalise_asked || p.finalised_sent {
            return;
        }
        let Some(((_, id), obj)) = p.objects.iter_mut().find(|((r, _), _)| *r == CONSOLE) else {
            return;
        };
        let (id, seq) = (*id, obj.next_auth());
        let value = bool_value(true);
        obj.vars.insert(SESSION_ENTRY_FINALISED_VAR, value.clone());
        p.finalised_sent = true;
        let m = ObjectMessage::Update {
            router: CONSOLE,
            key: local_key(id),
            seq,
            payload: encode(CONSOLE, &[(SESSION_ENTRY_FINALISED_VAR, value)]),
        };
        self.queue_object(pos, m);
    }

    /// The joiner gets every other player's car objects (spec §join.3 step 13); their last
    /// predictions follow once those are acknowledged ([`Server::check_cars`]).
    fn release_joiner(&mut self, pos: usize) {
        if self.peers[pos].released {
            return;
        }
        self.peers[pos].released = true;
        let serial = self.peers[pos].serial;
        let mut cars = Vec::new();
        for o in self
            .peers
            .iter_mut()
            .filter(|o| o.connected && o.serial != serial)
        {
            let owner = o.index;
            for ((router, id), obj) in o.objects.iter_mut() {
                if *router != CAR {
                    continue;
                }
                let (payload, _) = fit(CAR, &obj.vars);
                cars.push(ObjectMessage::Create {
                    router: CAR,
                    key: relay_key(owner, *id),
                    type_index: obj.ty,
                    seq: obj.next_for(serial),
                    payload,
                });
            }
        }
        if cars.is_empty() {
            // no car to order a prediction after: the predictions flow at once
            self.peers[pos].cars_flowing = true;
        } else {
            self.peers[pos].release_marker = true;
        }
        for m in cars {
            self.queue_object(pos, m);
        }
    }

    /// Released joiners whose release was acknowledged (or waited long enough) get the cars'
    /// last predictions, and from then on the live ones.
    pub(super) fn check_cars(&mut self) {
        for pos in 0..self.peers.len() {
            let p = &self.peers[pos];
            let Some((ids, since)) = &p.cars_wait else {
                continue;
            };
            if !p.released
                || p.cars_flowing
                || (!ids.is_empty() && self.now.saturating_sub(*since) < super::CARS_WAIT_MS)
            {
                continue;
            }
            self.peers[pos].cars_wait = None;
            self.peers[pos].cars_flowing = true;
            self.send_last_cars(pos);
            self.flush_peer(pos);
        }
    }

    /// Each other car's last prediction, one tick newer (the game ignores one that is not).
    fn send_last_cars(&mut self, pos: usize) {
        let serial = self.peers[pos].serial;
        let mut out = Vec::new();
        for o in self
            .peers
            .iter_mut()
            .filter(|o| o.connected && o.serial != serial)
        {
            let ids: Vec<u32> = o.last_cars.keys().copied().collect();
            for id in ids {
                if !o.objects.contains_key(&(CAR, id)) {
                    continue;
                }
                let Some(body) = o.last_cars.get_mut(&id) else {
                    continue;
                };
                if let Some(FieldValue::U(stamp)) = body.last_mut() {
                    *stamp = stamp.wrapping_add(1);
                }
                let mut values = vec![FieldValue::Key(relay_key(o.index, id))];
                values.extend(body.iter().cloned());
                out.push(Message {
                    id: MSG_CAR_FULL,
                    body: Body::Fields(values),
                });
            }
        }
        for m in out {
            self.queue(pos, m, super::CLASS_UNRELIABLE);
        }
    }

    /// A client's CarPredictionFull: forwarded unchanged but for its key (kind B and the sender's
    /// owner index) to every peer whose cars flow, after the car's own object (spec §join.6).
    pub(super) fn car_prediction(&mut self, pos: usize, f: &[FieldValue]) {
        let Some((FieldValue::Key(key), body)) = f.split_first() else {
            return;
        };
        if key.kind != KeyKind::Own || !self.peers[pos].objects.contains_key(&(CAR, key.id)) {
            // a prediction whose car object was never created is dropped, as the game does
            self.dropped += 1;
            return;
        }
        self.peers[pos].last_cars.insert(key.id, body.to_vec());
        let mut values = vec![FieldValue::Key(relay_key(self.peers[pos].index, key.id))];
        values.extend(body.iter().cloned());
        let m = Message {
            id: MSG_CAR_FULL,
            body: Body::Fields(values),
        };
        let serial = self.peers[pos].serial;
        for r in 0..self.peers.len() {
            let p = &self.peers[r];
            if p.serial != serial && p.connected && p.cars_flowing {
                self.queue(r, m.clone(), super::CLASS_UNRELIABLE);
            }
        }
    }

    /// A peer left: its objects are deleted for everyone, the leader chosen again.
    pub(super) fn drop_peer(&mut self, address: std::net::SocketAddr, why: Why) {
        let Some(pos) = self.position(address) else {
            return;
        };
        let mut peer = self.peers.remove(pos);
        let owner = peer.index;
        for ((router, id), obj) in peer.objects.iter_mut() {
            for r in 0..self.peers.len() {
                let o = &self.peers[r];
                if o.connected && (*router != CAR || o.released) {
                    let m = ObjectMessage::Delete {
                        router: *router,
                        key: relay_key(owner, *id),
                        seq: obj.next_for(o.serial),
                    };
                    self.queue_object(r, m);
                }
            }
        }
        if peer.connected {
            self.events.push(GameEvent::PeerLeft {
                xuid: peer.xuid,
                engine: super::ENGINE,
                peer: peer.index,
                reason: why.as_str(),
            });
        }
        if self.leader == Some(peer.index) {
            self.leader = None;
        }
        self.elect();
    }

    // ----- the leader (spec §join.7) -----------------------------------------------------------

    fn player_created(&mut self, pos: usize) {
        let index = self.peers[pos].index;
        if self.leader == Some(index) {
            self.write_leader(index, true);
        } else {
            self.elect();
        }
    }

    /// A private world's longest-present player with a player object leads.
    pub(super) fn elect(&mut self) {
        if !self.leader_enabled && !self.private {
            return;
        }
        let has_player =
            |p: &super::Peer| p.connected && p.objects.keys().any(|(r, _)| *r == PLAYER);
        if let Some(i) = self.leader
            && self.peers.iter().any(|p| p.index == i && has_player(p))
        {
            return;
        }
        let next = self
            .peers
            .iter()
            .filter(|p| has_player(p))
            .min_by_key(|p| p.serial)
            .map(|p| p.index);
        self.assign_leader(next);
    }

    /// Moves leadership: the old leader is cleared first, then the new one set.
    fn assign_leader(&mut self, next: Option<u8>) {
        let old = self.leader;
        if old == next {
            return;
        }
        if let Some(o) = old {
            self.write_leader(o, false);
        }
        self.leader = next;
        if let Some(n) = next {
            self.write_leader(n, true);
        }
    }

    /// The leader flag: to the member itself on its own player object (kind C), and to every
    /// other connected member on the relayed one (kind B), kept for later joiners' snapshots.
    pub(crate) fn write_leader(&mut self, index: u8, value: bool) {
        let Some(pos) = self
            .peers
            .iter()
            .position(|p| p.index == index && p.connected)
        else {
            return;
        };
        let p = &mut self.peers[pos];
        let Some(((_, id), obj)) = p.objects.iter_mut().find(|((r, _), _)| *r == PLAYER) else {
            return;
        };
        let id = *id;
        let flag = bool_value(value);
        let own_seq = obj.next_auth();
        obj.vars.insert(IS_LEADER_VAR, flag.clone());
        let payload = encode(PLAYER, &[(IS_LEADER_VAR, flag)]);
        let own = ObjectMessage::Update {
            router: PLAYER,
            key: local_key(id),
            seq: own_seq,
            payload: payload.clone(),
        };
        self.queue_object(pos, own);
        // the others: one run of sequences with the owner's relayed writes
        self.relay_with(pos, PLAYER, id, false, |seq| ObjectMessage::Update {
            router: PLAYER,
            key: relay_key(index, id),
            seq,
            payload: payload.clone(),
        });
    }

    /// The world became a private official world: invite-only, and a leader.
    pub fn set_private(&mut self) {
        if self.private {
            return;
        }
        self.private = true;
        let payload = encode(LOBBY, &[(PRIVACY_MODE_VAR, bits_value(1, 2))]);
        for r in 0..self.peers.len() {
            if self.peers[r].connected {
                let seq = next_in(&mut self.host_rcv, self.peers[r].serial);
                let m = ObjectMessage::Update {
                    router: LOBBY,
                    key: plain(0),
                    seq,
                    payload: payload.clone(),
                };
                self.queue_object(r, m);
            }
        }
        self.elect();
        self.flush();
    }
}
