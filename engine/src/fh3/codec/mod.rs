// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-only; see LICENSE and NOTICE.
//! Forza Horizon 3's NerdCore codec: the same bit stream and acknowledgement scheme as FH2
//! (shared through `fh2::codec::{bits, reliable, fields}`), with FH3's own header (a 7-bit count
//! and a checksum flag), a 106-message registry, its own router and object-key widths, and the
//! object message ids and body orders.
//!
//! - [`packet`]: the 88-bit header, message dispatch, the checksum framing and the voice trailer;
//! - [`registry`]: the 106 message bodies keyed by the 7-bit message id;
//! - [`object`]: routers (5-bit id), object keys (4-bit owner) and the object messages 7-13;
//! - [`fields`]: the field notation with FH3's key width, and a JSON view of decoded fields.
//!
//! Pure and allocation-bounded: no I/O, no clock, no panics on hostile input.

pub mod fields;
pub mod object;
pub mod packet;
pub mod registry;
pub mod synced;

pub use crate::fh2::codec::{BitReader, BitRun, BitWriter, CodecError};
pub use packet::{Message, Packet, PacketBuilder, PacketHeader, Tail};
pub use registry::{Body, Registry};

#[cfg(test)]
mod tests;
