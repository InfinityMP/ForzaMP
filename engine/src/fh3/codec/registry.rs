// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-only; see LICENSE and NOTICE.
//! FH3's message-body registry keyed by the 7-bit message id (spec §2, §3.3, §4, §5): the 106
//! messages of the game's table, ids 0 to 105, each with its class, router, direction and body.
//!
//! The rows below were generated from the spec's message catalogue (reader layout where the
//! game has one, else its writer's); a routed handler's leading key is the row's `routed` width
//! and is decoded as the first value of the body. Layouts the spec marks as inferred carry a
//! note in [`MessageSpec::unverified`]; the capture log repeats it.

use super::{
    CodecError,
    fields::{read_fields, write_fields},
    object::{OWNER_BITS, ObjectMessage, TypeLookup},
};
pub use crate::fh2::codec::registry::Direction;
use crate::fh2::codec::{
    BitReader, BitWriter,
    fields::{Field, FieldValue},
    object::ObjectKey,
    registry::RELIABLE_CLASS_LIMIT,
};

/// The message-id width.
pub const MESSAGE_ID_BITS: u8 = 7;
/// The highest valid message id.
pub const MAX_MESSAGE_ID: u8 = 105;
/// In connect-only mode (connection state 1 to 3) only ids `0..=6` dispatch.
pub const MAX_CONNECT_ONLY_ID: u8 = 6;

/// How a message's body is coded.
#[derive(Debug, Clone, Copy)]
pub enum BodyKind {
    /// A field list (after the routed key, when the row has one).
    Fields(&'static [Field]),
    /// An object message (ids 7-13).
    Object,
}

/// One row of the table.
#[derive(Debug, Clone, Copy)]
pub struct MessageSpec {
    pub id: u8,
    pub name: &'static str,
    /// The class the game's writer passes, when the game sends the message.
    pub sender_class: Option<u8>,
    /// The third column of the game's message table (not the class for the connect set).
    pub table_value: u8,
    /// The router the message is registered on, `None` for core, transport and object-less ones.
    pub router: Option<u8>,
    /// A routed handler reads a `key(N)` before the body: its id width.
    pub routed: Option<u8>,
    pub direction: Direction,
    pub body: BodyKind,
    /// Why this layout is not fully established by the spec, if so.
    pub unverified: Option<&'static str>,
}

impl MessageSpec {
    /// The class a server should send this message with: the writer's, else the table value.
    pub fn send_class(&self) -> u8 {
        self.sender_class.unwrap_or(self.table_value)
    }

    /// Whether a lost packet re-queues this message (classes below 3, inferred from FH2).
    pub fn is_reliable(&self) -> bool {
        self.send_class() < RELIABLE_CLASS_LIMIT
    }
}

/// A decoded message body. A routed message's key is the first value of `Fields`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Body {
    Object(ObjectMessage),
    Fields(Vec<FieldValue>),
}

/// The registry: one spec per id `0..=105`.
#[derive(Debug, Clone)]
pub struct Registry {
    specs: Vec<MessageSpec>,
}

impl Default for Registry {
    fn default() -> Registry {
        Registry::fh3()
    }
}

impl Registry {
    /// Forza Horizon 3's 106 messages.
    pub fn fh3() -> Registry {
        Registry {
            specs: FH3_MESSAGES.to_vec(),
        }
    }

    pub fn get(&self, id: u8) -> Option<&MessageSpec> {
        self.specs.get(usize::from(id))
    }

    /// Reads the body of message `id` (its 7-bit id already read).
    pub fn read_body(&self, id: u8, r: &mut BitReader<'_>) -> Result<Body, CodecError> {
        self.read_body_with(id, r, &|_, _| None)
    }

    /// [`Self::read_body`] with the types of the objects the reader knows (for NeedsUpdates).
    pub fn read_body_with(
        &self,
        id: u8,
        r: &mut BitReader<'_>,
        types: TypeLookup<'_>,
    ) -> Result<Body, CodecError> {
        if id > MAX_MESSAGE_ID {
            return Err(CodecError::MessageId(id));
        }
        let spec = self.get(id).ok_or(CodecError::Unparsed(id))?;
        match spec.body {
            BodyKind::Object => Ok(Body::Object(ObjectMessage::read_with(id, r, types)?)),
            BodyKind::Fields(layout) => {
                let mut values = Vec::with_capacity(layout.len() + 1);
                if let Some(bits) = spec.routed {
                    values.push(FieldValue::Key(ObjectKey::read_with_owner(
                        r, bits, OWNER_BITS,
                    )?));
                }
                values.extend(read_fields(layout, r)?);
                Ok(Body::Fields(values))
            }
        }
    }

    /// Writes the body of message `id` (without the 7-bit id).
    pub fn write_body(&self, id: u8, body: &Body, w: &mut BitWriter) -> Result<(), CodecError> {
        let spec = self.get(id).ok_or(CodecError::Unparsed(id))?;
        match (spec.body, body) {
            (BodyKind::Object, Body::Object(m)) if m.message_id() == id => m.write(w),
            (BodyKind::Fields(layout), Body::Fields(values)) => {
                let rest = match (spec.routed, values.split_first()) {
                    (Some(bits), Some((FieldValue::Key(k), rest))) => {
                        k.write_with_owner(w, bits, OWNER_BITS)?;
                        rest
                    }
                    (None, _) => values.as_slice(),
                    _ => return Err(CodecError::Layout),
                };
                write_fields(layout, rest, w)
            }
            _ => Err(CodecError::Layout),
        }
    }
}

/// The layouts the spec does not establish (E-nerdcore §3.3, §3.5).
const fn unverified(id: u8) -> Option<&'static str> {
    match id {
        11 => Some("a client's slot is inferred to reject it (layout from the client's writer)"),
        13 => Some(
            "variable-id width inferred from the object's variable count; only routers with one type decode",
        ),
        _ => None,
    }
}

use Direction::{Both, FromGame, ToGame};
use Field::{Blob64 as B64, Bool, S, Str, U, U64, Vec3};
use Field::{Key, Repeat};

#[allow(clippy::too_many_arguments)]
const fn m(
    id: u8,
    name: &'static str,
    sender_class: Option<u8>,
    table_value: u8,
    router: Option<u8>,
    routed: Option<u8>,
    direction: Direction,
    body: BodyKind,
) -> MessageSpec {
    MessageSpec {
        id,
        name,
        sender_class,
        table_value,
        router,
        routed,
        direction,
        body,
        unverified: unverified(id),
    }
}

const fn f(layout: &'static [Field]) -> BodyKind {
    BodyKind::Fields(layout)
}

const EMPTY: BodyKind = BodyKind::Fields(&[]);

#[rustfmt::skip]
pub const FH3_MESSAGES: [MessageSpec; 106] = [    m(0, "OpenConnectionResponse", Some(2), 2, None, None, Both, f(&[U(32), U(2), U(3), U(32), U(32)])),
    m(1, "OpenConnection", Some(2), 4, None, None, Both, f(&[U64, Str(38), S(32), U(2), Str(16), S(32), U(32)])),
    m(2, "Ping", Some(4), 5, None, None, Both, f(&[S(32)])),
    m(3, "TimeSync", None, 2, None, None, ToGame, f(&[U(16), U(32)])),
    m(4, "CloseConnection", Some(2), 4, None, None, Both, f(&[U(32), U(3), U(32)])),
    m(5, "Pong", Some(4), 2, None, None, Both, f(&[S(32), S(32)])),
    m(6, "ConnectionSyncDone", None, 1, None, None, ToGame, f(&[U(32)])),
    m(7, "ObjectDelete", Some(0), 1, None, None, Both, BodyKind::Object),
    m(8, "ObjectTransferOwnership", None, 1, None, None, ToGame, BodyKind::Object),
    m(9, "ObjectCreate", None, 1, None, None, ToGame, BodyKind::Object),
    m(10, "ObjectGrantOwnership", None, 1, None, None, ToGame, BodyKind::Object),
    m(11, "ObjectRequestOwnership", Some(0), 1, None, None, Both, BodyKind::Object),
    m(12, "ObjectUpdate", None, 1, None, None, ToGame, BodyKind::Object),
    m(13, "ObjectNeedsUpdates", Some(0), 4, None, None, Both, BodyKind::Object),
    m(14, "CarPredictionInvisible", None, 4, Some(2), Some(7), ToGame, f(&[Vec3, U(3), U(1), U(5), U(32)])),
    m(15, "ClientTrafficFullSync", None, 4, Some(8), None, ToGame, f(&[U(8), U(32), Bool, S(16), S(16), S(16), S(16), S(16), S(16), U(32), U(32), U(32), U(32), S(16), S(16), S(16), Bool])),
    m(16, "ServerTrafficFullSync", Some(4), 4, None, None, FromGame, f(&[U(8), U(32), Bool, S(16), S(16), S(16), S(16), S(16), S(16), U(32), U(32), U(32), U(32), S(16), S(16), S(16), Bool])),
    m(17, "PlayerInput", None, 4, Some(1), Some(7), ToGame, f(&[U(16), Bool, Bool, S(12), S(12), Bool, Bool])),
    m(18, "AiSimulation", Some(4), 4, Some(2), Some(7), Both, f(&[U(32), U(16), U(8), U(8), U(8), U(16), S(16), S(8), U(8), U(8), U(8), U(16), S(16), S(8), U(8), U(8), U(8), U(16), S(16), S(8), U(8), U(8), U(8), U(16), S(16), S(8), U(1), U(3), S(8), U(4), U(8), U(8), S(16), S(16), S(16), U(8), S(16), S(8), S(8), U(1), S(16), S(16), S(16), U(4), U(1), U(8), U(32), U(32), U(32), U(8), U(4), S(16), S(16), S(16), U(8), U(8), U(8), U(1), U(4), U(1), U(8), S(8), U(5), U(8), U(4), S(8), U(8)])),
    m(19, "ServerTrafficRouteProgressUpdate", Some(4), 4, None, None, FromGame, f(&[U(32), U(32), U(32), U(8), Vec3])),
    m(20, "CopterPrediction", Some(4), 4, Some(2), Some(7), Both, f(&[Vec3, U(32)])),
    m(21, "CarPredictionMin", None, 4, Some(2), Some(7), ToGame, f(&[U(8), Vec3, U(2), U(4), U(1), U(1), S(8), U(5), S(16), S(16), S(16), U(8), U(4), U(8), U(1), U(32)])),
    m(22, "CarPredictionFull", Some(4), 4, Some(2), Some(7), Both, f(&[Vec3, U(16), U(8), U(8), U(8), U(16), S(16), S(8), U(8), U(8), U(8), U(16), S(16), S(8), U(8), U(8), U(8), U(16), S(16), S(8), U(8), U(8), U(8), U(16), S(16), S(8), U(1), U(3), S(8), U(4), U(8), U(8), S(16), S(16), S(16), U(8), S(16), S(8), S(8), U(1), S(16), S(16), S(16), U(4), U(1), U(8), U(32), U(32), U(32), U(8), U(4), S(16), S(16), S(16), U(8), U(8), U(8), U(1), U(4), U(1), U(8), S(8), U(5), U(8), U(4), S(8), U(32), U(32)])),
    m(23, "ClientTrafficRouteProgressUpdate", None, 5, Some(8), None, ToGame, f(&[U(8), U(32), U(32), U(32)])),
    m(24, "MsgCarCollision", Some(5), 5, Some(2), None, Both, f(&[Vec3, U(32), Key(7), U(32), U(32)])),
    m(25, "MsgCollObjPos", None, 5, None, None, ToGame, f(&[Vec3, U(16), Vec3, Vec3, Vec3])),
    m(26, "MsgCollObjRest", None, 5, None, None, ToGame, f(&[Vec3, Vec3, U(16), Vec3, Vec3, U(32)])),
    m(27, "MsgCollObjDetachPart", Some(5), 5, None, None, Both, f(&[Key(7), Repeat { count_bits: 11, item: &[U(8)] }])),
    m(28, "MsgCollObjPosVel", None, 0, None, None, ToGame, f(&[U(16), Vec3, U(32), Vec3, Vec3, U(32)])),
    m(29, "MsgCarMeetPlayerJoinOrCancelRequest", Some(0), 0, Some(11), None, Both, f(&[U(2), Bool, U(32)])),
    m(30, "MsgCarMeetConfiguredGameOptionsForWagerRace", Some(0), 0, Some(11), None, Both, f(&[U(32)])),
    m(31, "MsgCarMeetNotifyPendingGameMode", None, 0, Some(11), None, ToGame, f(&[U(2)])),
    m(32, "MsgCarMeetGameModeSessionReady", Some(0), 0, Some(11), None, Both, f(&[Str(64), Str(64), Bool])),
    m(33, "MsgCarMeetLaunchWagerRace", None, 0, Some(11), None, ToGame, EMPTY),
    m(34, "MsgCarMeetConfigureGameOptionsForWagerRace", None, 0, Some(11), None, ToGame, EMPTY),
    m(35, "MsgCarMeetPlayerInviteRequest", Some(0), 0, Some(11), None, Both, f(&[U(2), U(32)])),
    m(36, "MsgChatManagement", Some(0), 2, Some(3), None, Both, f(&[Repeat { count_bits: 10, item: &[U(8)] }, Bool, U64])),
    m(37, "SpawnAiSimulation", None, 2, Some(2), Some(7), ToGame, f(&[U(5), U(32), U(8)])),
    m(38, "RespondBucketListPartner", None, 2, Some(12), None, ToGame, f(&[U(5), Bool, Key(7), Str(36)])),
    m(39, "BucketListStatusPlayerWaiting", None, 2, Some(12), None, ToGame, f(&[U(2), Key(7), S(32)])),
    m(40, "SelectedNextRoadTripEvent", Some(2), 2, Some(9), None, Both, f(&[Bool])),
    m(41, "MsgDatabaseCheckRequest", None, 2, None, None, ToGame, f(&[U(32)])),
    m(42, "MsgFinishHeadToHead", Some(2), 2, None, None, Both, f(&[U(32), Bool])),
    m(43, "DropLeadership", Some(2), 2, Some(1), None, Both, EMPTY),
    m(44, "RequestSynchronizeBucketListChallenge", Some(2), 2, Some(12), None, Both, f(&[S(32)])),
    m(45, "MsgTagCollision", Some(2), 2, Some(2), None, Both, f(&[U(3), Key(7), U(3), Key(7), U(3), U(3)])),
    m(46, "MsgStartingGrid", None, 2, Some(6), Some(2), ToGame, f(&[Repeat { count_bits: 4, item: &[Key(7)] }])),
    m(47, "BucketListStatusChallengeStarted", None, 2, Some(12), None, ToGame, f(&[Key(7), Key(7), U(2), S(32)])),
    m(48, "MsgEventSetupInProgress", Some(2), 2, Some(6), Some(2), Both, f(&[Bool])),
    m(49, "BucketListChallengeEnded", Some(2), 2, Some(12), None, Both, f(&[Bool])),
    m(50, "MsgDebugLiveLog", None, 2, Some(4), None, ToGame, f(&[Str(128), Bool])),
    m(51, "SetGroupSatNavEvent", Some(2), 2, Some(6), Some(2), Both, f(&[S(32)])),
    m(52, "RequestDesynchronizeBucketListChallenge", Some(2), 2, Some(12), None, Both, EMPTY),
    m(53, "MsgHeadToHeadAborted", None, 2, None, None, ToGame, f(&[U(32)])),
    m(54, "MsgReadyRequest", Some(2), 2, Some(6), Some(2), Both, f(&[Bool])),
    m(55, "RequestSendFullWeather", None, 2, Some(10), None, ToGame, f(&[U(5)])),
    m(56, "MsgSetCareerCoopCarMeetAvailability", Some(2), 2, Some(15), None, Both, f(&[Bool])),
    m(57, "MsgReadyRequestResponse", None, 2, Some(6), Some(2), ToGame, f(&[U(2)])),
    m(58, "MsgStandingsUpdate", Some(2), 2, Some(15), None, Both, EMPTY),
    m(59, "MsgHeadToHeadRequested", None, 2, None, None, ToGame, f(&[Key(7), U(32)])),
    m(60, "MsgVoteToKick", Some(2), 2, Some(6), Some(2), Both, f(&[U64])),
    m(61, "FullWeather", Some(2), 2, Some(10), None, Both, f(&[U(5), S(32), S(32), U(32), U(32), U(32), U(32), U(32), U(32), U(32), U(8), U(8), U(8), U(8), U(32), U(32), U(32), U(32), U(32), S(32), U(32)])),
    m(62, "MsgInProgressScoreUpdate", Some(2), 2, Some(1), None, Both, f(&[Key(7), U(32)])),
    m(63, "StopAiSimulation", None, 2, Some(2), Some(7), ToGame, f(&[U(32), U(8)])),
    m(64, "MsgRequestRace", Some(2), 2, Some(6), None, Both, EMPTY),
    m(65, "MsgLapScore", Some(2), 2, Some(1), None, Both, f(&[Key(7), B64, Bool, B64, U(32), B64, Bool])),
    m(66, "ConfigureGameOptionsForRoadTripEvent", None, 2, Some(9), None, ToGame, f(&[S(32), S(32)])),
    m(67, "MsgInactivePlayersPulled", None, 2, Some(6), Some(2), ToGame, EMPTY),
    m(68, "MsgRepairDamage", Some(2), 2, Some(2), None, Both, f(&[Key(7)])),
    m(69, "MsgSetCareerCoopSettings", Some(2), 2, Some(15), None, Both, f(&[U(2), U(3)])),
    m(70, "MsgFlagRushCarEnteredScoreZone", Some(2), 2, Some(14), None, Both, f(&[U(8), U(8)])),
    m(71, "MsgRequestHeadToHead", Some(2), 2, None, None, Both, f(&[Key(7), U(32)])),
    m(72, "MsgDebugLiveLogControl", Some(2), 2, Some(4), None, Both, f(&[Bool, U(2)])),
    m(73, "MsgVoteForTrack", Some(2), 2, Some(6), Some(2), Both, f(&[S(32)])),
    m(74, "SelectNextRoadTripEvent", None, 2, Some(9), None, ToGame, f(&[U(32), S(32), Bool])),
    m(75, "ConfiguredGameOptionsForRoadTripEvent", Some(2), 2, Some(9), None, Both, f(&[S(32), U(16)])),
    m(76, "MsgStartHeadToHead", Some(2), 2, None, None, Both, f(&[Vec3, U(32), Vec3])),
    m(77, "MsgFlagRushCarExitedScoreZone", Some(2), 2, Some(14), None, Both, f(&[U(8), U(8)])),
    m(78, "BucketListChallengeStart", None, 2, Some(12), None, ToGame, f(&[U(32)])),
    m(79, "MsgStartRace", None, 2, Some(6), Some(2), ToGame, f(&[U(32)])),
    m(80, "MsgRequestSendFlagRushArenaData", None, 2, Some(14), None, ToGame, EMPTY),
    m(81, "MsgHeadToHeadStarted", None, 2, None, None, ToGame, f(&[U(32), Vec3, Vec3])),
    m(82, "MsgAbortHeadToHead", Some(2), 2, None, None, Both, f(&[U(32)])),
    m(83, "MsgFlagRushArenaData", Some(2), 2, Some(14), None, Both, f(&[Repeat { count_bits: 4, item: &[Vec3] }, Repeat { count_bits: 3, item: &[Vec3] }, U(8)])),
    m(84, "MsgHeadToHeadAccepted", None, 2, None, None, ToGame, f(&[U(32)])),
    m(85, "MsgHeadToHeadFinished", None, 2, None, None, ToGame, f(&[U(32), Bool, Bool])),
    m(86, "MsgTagBuckets", None, 2, Some(2), None, ToGame, f(&[Key(7), Key(7), Key(7), Key(7), Key(7), Key(7), Key(7), Key(7), Key(7), Key(7), Key(7), Key(7), U(8), U(8), U(8), U(8), U(8), U(8), U(8), U(8), U(8), U(8), U(8), U(8)])),
    m(87, "MsgFlagRushFlagLost", None, 2, Some(14), None, ToGame, EMPTY),
    m(88, "MsgDebugLog", None, 2, Some(3), None, ToGame, f(&[U(2)])),
    m(89, "MsgScoreKeyframe", Some(2), 2, Some(1), None, Both, f(&[U(8), U(8), Bool, U(32), B64, U(8), B64, B64, B64, B64, Bool, Key(7), Bool])),
    m(90, "BucketListStatusChallengeEnded", None, 2, Some(12), None, ToGame, f(&[U(2), Key(7), S(32), Key(7), Bool])),
    m(91, "MsgAcceptHeadToHead", Some(2), 2, None, None, Both, f(&[U(32)])),
    m(92, "MsgFlagRushCarExitedSpawnZone", Some(2), 2, Some(14), None, Both, f(&[U(8), U(8)])),
    m(93, "RequestLeaderChange", Some(2), 2, Some(1), None, Both, f(&[Key(7)])),
    m(94, "MsgAnimatedVehicleScore", Some(2), 2, Some(1), None, Both, f(&[B64])),
    m(95, "StartAiSimulation", None, 2, Some(2), Some(7), ToGame, f(&[U(32), U(16), U(8), U(8), U(8), U(16), S(16), S(8), U(8), U(8), U(8), U(16), S(16), S(8), U(8), U(8), U(8), U(16), S(16), S(8), U(8), U(8), U(8), U(16), S(16), S(8), U(1), U(3), S(8), U(4), U(8), U(8), S(16), S(16), S(16), U(8), S(16), S(8), S(8), U(1), S(16), S(16), S(16), U(4), U(1), U(8), U(32), U(32), U(32), U(8), U(4), S(16), S(16), S(16), U(8), U(8), U(8), U(1), U(4), U(1), U(8), S(8), U(5), U(8), U(4), S(8), U(32), U(8)])),
    m(96, "MsgFlagRushFlagDelivered", None, 2, Some(14), None, ToGame, f(&[U64])),
    m(97, "MsgFlagRushCarEnteredSpawnZone", Some(2), 2, Some(14), None, Both, f(&[U(8), U(8)])),
    m(98, "FinaliseSessionEntry", Some(2), 2, Some(3), None, Both, EMPTY),
    m(99, "MsgDatabaseCheckResponse", Some(2), 1, None, None, Both, f(&[U(32), U(8), U(8), U(8), U(8), U(8), U(8), U(8), U(8), U(8), U(8), U(8), U(8), U(8), U(8), U(8), U(8), U(8), U(8), U(8), U(8), U(8), U(8), U(8), U(8), U(8), U(8), U(8), U(8), U(8), U(8), U(8), U(8)])),
    m(100, "ServerTrafficStationary", Some(1), 1, None, None, FromGame, f(&[U(8), S(16), S(16), S(16), U(32), U(32), U(32), U(32), Bool])),
    m(101, "ClientTrafficMessage", None, 1, Some(8), None, ToGame, f(&[S(32), U(5), U(8), S(14), U(8), Bool, U(2), U(4)])),
    m(102, "ClientTrafficFullRoute", None, 1, Some(8), None, ToGame, f(&[S(16), S(16), S(16), S(16), S(16), S(16), S(16), S(16), U(2), U(8), U(32), U(32), U(32)])),
    m(103, "ServerTrafficFullRoute", Some(1), 1, None, None, FromGame, f(&[S(16), S(16), S(16), S(16), S(16), S(16), S(16), S(16), U(2), U(8), U(32), U(32), U(32), Vec3])),
    m(104, "ServerTrafficMessage", Some(1), 1, None, None, FromGame, f(&[U(4), U(5), U(8), S(14), U(8), Bool, S(32)])),
    m(105, "ClientTrafficStationary", None, 1, Some(8), None, ToGame, f(&[U(8), S(16), S(16), S(16), U(32), U(32), U(32), U(32), Bool])),

];
