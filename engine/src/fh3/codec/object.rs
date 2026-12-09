// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-only; see LICENSE and NOTICE.
//! FH3's routers, object keys and object messages (spec §3): a 5-bit router id (FH2: 4), a 4-bit
//! owner index in a kind-B key (FH2: 8), per-router key and type widths of their own, and the
//! object messages at ids 7-13 in another order than FH2's.

use crate::fh2::codec::{
    BitReader, BitRun, BitWriter, CodecError,
    object::{
        ObjectKey, PAYLOAD_LEN_BITS, PAYLOAD_MAX_BITS, RouterSpec, SEQ_BITS, read_payload,
        write_payload,
    },
};

/// Width of the router-id field of an object message.
pub const ROUTER_ID_BITS: u8 = 5;
/// Width of the owner index of a kind-B key.
pub const OWNER_BITS: u8 = 4;
/// Sequence numbers count modulo 0xff, as in FH2.
pub use crate::fh2::codec::object::SEQ_MOD;
pub use crate::fh2::codec::object::{seq_forward, seq_next};

/// The object message ids.
pub const MSG_OBJECT_DELETE: u8 = 7;
pub const MSG_TRANSFER_OWNERSHIP: u8 = 8;
pub const MSG_OBJECT_CREATE: u8 = 9;
pub const MSG_GRANT_OWNERSHIP: u8 = 10;
pub const MSG_REQUEST_OWNERSHIP: u8 = 11;
pub const MSG_OBJECT_UPDATE: u8 = 12;
pub const MSG_NEEDS_UPDATES: u8 = 13;
/// Width of a NeedsUpdates count.
pub const NEEDS_UPDATES_COUNT_BITS: u8 = 16;

/// The routers the client registers (spec §3.1): the key width is `bits(max_objects)`, the type
/// width `bits(types)`. Ids 0, 5, 7, 13 and 16 are unused.
#[rustfmt::skip]
pub const ROUTERS: [RouterSpec; 12] = [
    RouterSpec { id: 1, name: "IPlayerRouter", max_objects: 64, second_count: Some(24), types: 1 },
    RouterSpec { id: 2, name: "ICarRouter", max_objects: 64, second_count: None, types: 1 },
    RouterSpec { id: 3, name: "IConsoleManager", max_objects: 64, second_count: None, types: 1 },
    RouterSpec { id: 4, name: "IDebugLiveLogRouter", max_objects: 1, second_count: None, types: 1 },
    RouterSpec { id: 6, name: "ILobbyRouter", max_objects: 2, second_count: Some(3), types: 4 },
    RouterSpec { id: 8, name: "IClientTrafficRouter", max_objects: 1, second_count: None, types: 1 },
    RouterSpec { id: 9, name: "IRoadTripRouter", max_objects: 13, second_count: Some(1), types: 3 },
    RouterSpec { id: 10, name: "IWeatherRouter", max_objects: 8, second_count: None, types: 1 },
    RouterSpec { id: 11, name: "ICarMeetRouter", max_objects: 1, second_count: None, types: 1 },
    RouterSpec { id: 12, name: "IBucketListRouter", max_objects: 13, second_count: None, types: 2 },
    RouterSpec { id: 14, name: "IFlagRushRouter", max_objects: 6, second_count: None, types: 2 },
    RouterSpec { id: 15, name: "ICareerCoopRouter", max_objects: 7, second_count: None, types: 5 },
];

/// The router with this id, if the client registers it.
pub fn router(id: u8) -> Option<&'static RouterSpec> {
    ROUTERS.iter().find(|r| r.id == id)
}

/// One synced object type (spec §3.4): its router, its type index within it and the width of its
/// variable ids (`bits(count)`). The variable tables themselves wait for the join spec.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ObjectType {
    pub router: u8,
    pub type_index: u8,
    pub name: &'static str,
    pub var_id_bits: u8,
}

#[rustfmt::skip]
pub const OBJECT_TYPES: [ObjectType; 22] = [
    ObjectType { router: 1, type_index: 0, name: "PlayerData", var_id_bits: 8 },
    ObjectType { router: 2, type_index: 0, name: "CarPredictionSynced", var_id_bits: 5 },
    ObjectType { router: 3, type_index: 0, name: "ConsoleSynced", var_id_bits: 4 },
    ObjectType { router: 4, type_index: 0, name: "DebugLiveLogStateSynced", var_id_bits: 2 },
    ObjectType { router: 6, type_index: 0, name: "SessionHostSynced", var_id_bits: 5 },
    ObjectType { router: 6, type_index: 1, name: "GameOptionsSynced", var_id_bits: 10 },
    ObjectType { router: 6, type_index: 2, name: "SessionOptionsSynced", var_id_bits: 7 },
    ObjectType { router: 6, type_index: 3, name: "BlueprintEventDataSynced", var_id_bits: 7 },
    ObjectType { router: 9, type_index: 0, name: "RoadTripSynced", var_id_bits: 5 },
    ObjectType { router: 9, type_index: 1, name: "RoadTripEventSelectionSynced", var_id_bits: 7 },
    ObjectType { router: 9, type_index: 2, name: "RoadTripPlayerSynced", var_id_bits: 3 },
    ObjectType { router: 10, type_index: 0, name: "WeatherSynced", var_id_bits: 5 },
    ObjectType { router: 11, type_index: 0, name: "CarMeetSynced", var_id_bits: 5 },
    ObjectType { router: 12, type_index: 0, name: "BucketListPlayerStateSynced", var_id_bits: 6 },
    ObjectType { router: 12, type_index: 1, name: "BucketListSlotArraySynced", var_id_bits: 7 },
    ObjectType { router: 14, type_index: 0, name: "FlagRushScoreboardSynced", var_id_bits: 1 },
    ObjectType { router: 14, type_index: 1, name: "FlagRushFlagStateSynced", var_id_bits: 5 },
    ObjectType { router: 15, type_index: 0, name: "CareerCoopSynced", var_id_bits: 3 },
    ObjectType { router: 15, type_index: 1, name: "CareerCoopFestivalSiteSynced", var_id_bits: 4 },
    ObjectType { router: 15, type_index: 2, name: "CareerCoopBlockingEventsSynced", var_id_bits: 2 },
    ObjectType { router: 15, type_index: 3, name: "CareerCoopPlaythroughSynced", var_id_bits: 7 },
    ObjectType { router: 15, type_index: 4, name: "CareerCoopStreetRaceCareerSynced", var_id_bits: 7 },
];

/// The object type of a router and type index.
pub fn object_type(router: u8, type_index: u32) -> Option<&'static ObjectType> {
    OBJECT_TYPES
        .iter()
        .find(|t| t.router == router && u32::from(t.type_index) == type_index)
}

/// The variable-id width of a router's objects when the router holds one type only; with several
/// types the width depends on the object, which a message such as NeedsUpdates does not name.
pub fn single_type_var_bits(router: u8) -> Option<u8> {
    let mut it = OBJECT_TYPES.iter().filter(|t| t.router == router);
    match (it.next(), it.next()) {
        (Some(t), None) => Some(t.var_id_bits),
        _ => None,
    }
}

/// Which type of its router an object key was created as, when the reader knows.
pub type TypeLookup<'a> = &'a dyn Fn(u8, &ObjectKey) -> Option<u32>;

/// An object message after its 7-bit id (spec §3.3). Payloads stay raw `L`-bit runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ObjectMessage {
    /// 7: router, key, sequence.
    Delete { router: u8, key: ObjectKey, seq: u8 },
    /// 8: router, key (kind A), sequence.
    TransferOwnership { router: u8, key: ObjectKey, seq: u8 },
    /// 9: router, key, type (only on a router with several), sequence, payload.
    Create {
        router: u8,
        key: ObjectKey,
        type_index: u32,
        seq: u8,
        payload: BitRun,
    },
    /// 10: router, key (kind A), sequence, payload.
    GrantOwnership {
        router: u8,
        key: ObjectKey,
        seq: u8,
        payload: BitRun,
    },
    /// 11: router, type (only on a router with several) *before* the key, key.
    RequestOwnership {
        router: u8,
        type_index: u32,
        key: ObjectKey,
    },
    /// 12: router, key, sequence, payload.
    Update {
        router: u8,
        key: ObjectKey,
        seq: u8,
        payload: BitRun,
    },
    /// 13: router, key, a 16-bit count, then per variable two flag bits (written 0) and the id.
    NeedsUpdates {
        router: u8,
        key: ObjectKey,
        entries: Vec<(bool, bool, u32)>,
    },
}

fn read_router(r: &mut BitReader<'_>) -> Result<&'static RouterSpec, CodecError> {
    let rid = r.read(ROUTER_ID_BITS)? as u8;
    router(rid).ok_or(CodecError::UnregisteredRouter(rid))
}

fn read_key(r: &mut BitReader<'_>, spec: &RouterSpec) -> Result<ObjectKey, CodecError> {
    ObjectKey::read_with_owner(r, spec.id_bits(), OWNER_BITS)
}

fn write_key(w: &mut BitWriter, spec: &RouterSpec, key: &ObjectKey) -> Result<(), CodecError> {
    key.write_with_owner(w, spec.id_bits(), OWNER_BITS)
}

fn read_type(r: &mut BitReader<'_>, spec: &RouterSpec) -> Result<u32, CodecError> {
    if !spec.has_type_field() {
        return Ok(0);
    }
    let t = r.read(spec.type_bits())?;
    // the field is wider than the type count needs (4 types in 3 bits): an index past the
    // router's types names nothing
    if t >= spec.types {
        return Err(CodecError::Range);
    }
    Ok(t)
}

fn write_type(w: &mut BitWriter, spec: &RouterSpec, t: u32) -> Result<(), CodecError> {
    if spec.has_type_field() {
        if t >= spec.types {
            return Err(CodecError::Range);
        }
        w.write(t, spec.type_bits())
    } else if t != 0 {
        Err(CodecError::Range)
    } else {
        Ok(())
    }
}

impl ObjectMessage {
    pub fn message_id(&self) -> u8 {
        match self {
            ObjectMessage::Delete { .. } => MSG_OBJECT_DELETE,
            ObjectMessage::TransferOwnership { .. } => MSG_TRANSFER_OWNERSHIP,
            ObjectMessage::Create { .. } => MSG_OBJECT_CREATE,
            ObjectMessage::GrantOwnership { .. } => MSG_GRANT_OWNERSHIP,
            ObjectMessage::RequestOwnership { .. } => MSG_REQUEST_OWNERSHIP,
            ObjectMessage::Update { .. } => MSG_OBJECT_UPDATE,
            ObjectMessage::NeedsUpdates { .. } => MSG_NEEDS_UPDATES,
        }
    }

    pub fn router(&self) -> u8 {
        match self {
            ObjectMessage::Delete { router, .. }
            | ObjectMessage::TransferOwnership { router, .. }
            | ObjectMessage::Create { router, .. }
            | ObjectMessage::GrantOwnership { router, .. }
            | ObjectMessage::RequestOwnership { router, .. }
            | ObjectMessage::Update { router, .. }
            | ObjectMessage::NeedsUpdates { router, .. } => *router,
        }
    }

    pub fn key(&self) -> ObjectKey {
        match self {
            ObjectMessage::Delete { key, .. }
            | ObjectMessage::TransferOwnership { key, .. }
            | ObjectMessage::Create { key, .. }
            | ObjectMessage::GrantOwnership { key, .. }
            | ObjectMessage::RequestOwnership { key, .. }
            | ObjectMessage::Update { key, .. }
            | ObjectMessage::NeedsUpdates { key, .. } => *key,
        }
    }

    /// Reads the body of message `id` (7 to 13) after its 7-bit id. A NeedsUpdates for a
    /// router with several types cannot be sized here: see [`ObjectMessage::read_with`].
    pub fn read(id: u8, r: &mut BitReader<'_>) -> Result<ObjectMessage, CodecError> {
        ObjectMessage::read_with(id, r, &|_, _| None)
    }

    /// [`ObjectMessage::read`] where `types` says which type of its router an object key was
    /// created as: the variable ids of a NeedsUpdates are as wide as that type's.
    pub fn read_with(
        id: u8,
        r: &mut BitReader<'_>,
        types: TypeLookup<'_>,
    ) -> Result<ObjectMessage, CodecError> {
        let spec = read_router(r)?;
        let router = spec.id;
        if id == MSG_REQUEST_OWNERSHIP {
            let type_index = read_type(r, spec)?;
            let key = read_key(r, spec)?;
            return Ok(ObjectMessage::RequestOwnership {
                router,
                type_index,
                key,
            });
        }
        let key = read_key(r, spec)?;
        Ok(match id {
            MSG_OBJECT_CREATE => {
                let type_index = read_type(r, spec)?;
                let seq = r.read(SEQ_BITS)? as u8;
                let payload = read_payload(r)?;
                ObjectMessage::Create {
                    router,
                    key,
                    type_index,
                    seq,
                    payload,
                }
            }
            MSG_OBJECT_UPDATE => {
                let seq = r.read(SEQ_BITS)? as u8;
                let payload = read_payload(r)?;
                ObjectMessage::Update {
                    router,
                    key,
                    seq,
                    payload,
                }
            }
            MSG_GRANT_OWNERSHIP => {
                let seq = r.read(SEQ_BITS)? as u8;
                let payload = read_payload(r)?;
                ObjectMessage::GrantOwnership {
                    router,
                    key,
                    seq,
                    payload,
                }
            }
            MSG_OBJECT_DELETE => ObjectMessage::Delete {
                router,
                key,
                seq: r.read(SEQ_BITS)? as u8,
            },
            MSG_TRANSFER_OWNERSHIP => ObjectMessage::TransferOwnership {
                router,
                key,
                seq: r.read(SEQ_BITS)? as u8,
            },
            MSG_NEEDS_UPDATES => {
                // the variable id is as wide as the object's variable count needs; the message
                // names no type, so only a router with one type can be walked
                let bits = single_type_var_bits(router)
                    .or_else(|| {
                        let ty = types(router, &key)?;
                        object_type(router, ty).map(|t| t.var_id_bits)
                    })
                    .ok_or(CodecError::Unparsed(id))?;
                let count = r.read(NEEDS_UPDATES_COUNT_BITS)? as usize;
                if count * (2 + usize::from(bits)) > r.remaining() {
                    return Err(CodecError::Truncated);
                }
                let mut entries = Vec::with_capacity(count);
                for _ in 0..count {
                    entries.push((r.read_bool()?, r.read_bool()?, r.read(bits)?));
                }
                ObjectMessage::NeedsUpdates {
                    router,
                    key,
                    entries,
                }
            }
            other => return Err(CodecError::Unparsed(other)),
        })
    }

    /// Writes the body (without the 7-bit message id).
    pub fn write(&self, w: &mut BitWriter) -> Result<(), CodecError> {
        let rid = self.router();
        let spec = router(rid).ok_or(CodecError::UnregisteredRouter(rid))?;
        w.write(u32::from(rid), ROUTER_ID_BITS)?;
        if let ObjectMessage::RequestOwnership {
            type_index, key, ..
        } = self
        {
            write_type(w, spec, *type_index)?;
            return write_key(w, spec, key);
        }
        write_key(w, spec, &self.key())?;
        match self {
            ObjectMessage::Create {
                type_index,
                seq,
                payload,
                ..
            } => {
                write_type(w, spec, *type_index)?;
                w.write(u32::from(*seq), SEQ_BITS)?;
                write_payload(w, payload)
            }
            ObjectMessage::Update { seq, payload, .. }
            | ObjectMessage::GrantOwnership { seq, payload, .. } => {
                w.write(u32::from(*seq), SEQ_BITS)?;
                write_payload(w, payload)
            }
            ObjectMessage::Delete { seq, .. } | ObjectMessage::TransferOwnership { seq, .. } => {
                w.write(u32::from(*seq), SEQ_BITS)
            }
            ObjectMessage::RequestOwnership { .. } => Ok(()),
            ObjectMessage::NeedsUpdates { entries, .. } => {
                let bits =
                    single_type_var_bits(rid).ok_or(CodecError::Unparsed(MSG_NEEDS_UPDATES))?;
                let count = u32::try_from(entries.len()).map_err(|_| CodecError::Range)?;
                w.write(count, NEEDS_UPDATES_COUNT_BITS)?;
                entries.iter().try_for_each(|(a, b, id)| {
                    w.write_bool(*a)?;
                    w.write_bool(*b)?;
                    w.write(*id, bits)
                })
            }
        }
    }
}

const _: () = assert!(PAYLOAD_LEN_BITS == 14 && PAYLOAD_MAX_BITS == (1 << 14) - 1);
