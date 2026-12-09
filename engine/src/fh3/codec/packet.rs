// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-only; see LICENSE and NOTICE.
//! One datagram = one packet (spec §1.2): an 88-bit header, `count` messages back to back with no
//! length, then an optional voice trailer passed through as raw bits. The header is FH2's with
//! the 8-bit count split into 7 bits and a checksum flag; a flagged packet frames each message
//! as byte padding, a 16-bit length, the message bytes and their CRC-32.

use super::{
    BitReader, BitRun, BitWriter, CodecError,
    object::TypeLookup,
    registry::{Body, MAX_CONNECT_ONLY_ID, MAX_MESSAGE_ID, MESSAGE_ID_BITS, Registry},
};
pub use crate::fh2::codec::packet::{HEADER_BITS, HEADER_BYTES, Tail, UNSEQUENCED};
use crate::fh2::codec::registry::RELIABLE_CLASS_LIMIT;

/// Largest packet a receiver accepts, header included (`0x4f0`).
pub const MAX_PACKET_BYTES: u16 = 0x4f0;
/// Payload budget per packet (`0x4df`), 6 bytes less per message in checksum mode.
pub const MAX_PAYLOAD_BYTES: usize = 0x4df;
/// The header's count field is 7 bits.
pub const COUNT_BITS: u8 = 7;
pub const MAX_COUNT: u8 = (1 << COUNT_BITS) - 1;
/// Bytes a checksum frame adds around a message: the 16-bit length and the CRC-32.
pub const FRAME_OVERHEAD_BYTES: usize = 6;

/// CRC-32 (IEEE, as zlib's `crc32`): reflected polynomial `0xedb88320`, initial and final xor
/// `0xffffffff`.
pub fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = !0u32;
    for b in bytes {
        crc ^= u32::from(*b);
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xedb8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

/// The header: 16, 16, 32, 7, 1, 16 bits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PacketHeader {
    pub id: u16,
    pub ack: u16,
    pub ack_bits: u32,
    pub count: u8,
    /// Bit 71: the messages carry the checksum framing.
    pub checksummed: bool,
    /// Total size in bytes, header included.
    pub size: u16,
}

impl PacketHeader {
    pub fn read(r: &mut BitReader<'_>) -> Result<PacketHeader, CodecError> {
        Ok(PacketHeader {
            id: r.read(16)? as u16,
            ack: r.read(16)? as u16,
            ack_bits: r.read(32)?,
            count: r.read(COUNT_BITS)? as u8,
            checksummed: r.read_bool()?,
            size: r.read(16)? as u16,
        })
    }

    pub fn write(&self, w: &mut BitWriter) -> Result<(), CodecError> {
        w.write(u32::from(self.id), 16)?;
        w.write(u32::from(self.ack), 16)?;
        w.write(self.ack_bits, 32)?;
        w.write(u32::from(self.count), COUNT_BITS)?;
        w.write_bool(self.checksummed)?;
        w.write(u32::from(self.size), 16)
    }

    /// Reads and checks a datagram's header: `size` at most 1264 bytes, at least the header, and
    /// no larger than the datagram.
    pub fn parse(data: &[u8]) -> Result<PacketHeader, CodecError> {
        let h = PacketHeader::read(&mut BitReader::new(data))?;
        if h.size > MAX_PACKET_BYTES
            || usize::from(h.size) < HEADER_BYTES
            || usize::from(h.size) > data.len()
        {
            return Err(CodecError::Size(h.size));
        }
        Ok(h)
    }

    /// The header fields without the `size` checks (`None` when shorter than the header).
    pub fn peek(data: &[u8]) -> Option<PacketHeader> {
        PacketHeader::read(&mut BitReader::new(data)).ok()
    }

    pub fn is_sequenced(&self) -> bool {
        self.id != UNSEQUENCED
    }
}

/// One message: its 7-bit id and decoded body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    pub id: u8,
    pub body: Body,
}

impl Message {
    /// Reads one message (id and body). `connect_only` accepts only ids 0-6.
    pub fn read(
        reg: &Registry,
        r: &mut BitReader<'_>,
        connect_only: bool,
    ) -> Result<Message, CodecError> {
        Message::read_with(reg, r, connect_only, &|_, _| None)
    }

    pub fn read_with(
        reg: &Registry,
        r: &mut BitReader<'_>,
        connect_only: bool,
        types: TypeLookup<'_>,
    ) -> Result<Message, CodecError> {
        let id = r.read(MESSAGE_ID_BITS)? as u8;
        if id > MAX_MESSAGE_ID {
            return Err(CodecError::MessageId(id));
        }
        if connect_only && id > MAX_CONNECT_ONLY_ID {
            return Err(CodecError::Unparsed(id));
        }
        let body = reg.read_body_with(id, r, types)?;
        Ok(Message { id, body })
    }

    pub fn write(&self, reg: &Registry, w: &mut BitWriter) -> Result<(), CodecError> {
        if self.id > MAX_MESSAGE_ID {
            return Err(CodecError::MessageId(self.id));
        }
        w.write(u32::from(self.id), MESSAGE_ID_BITS)?;
        reg.write_body(self.id, &self.body, w)
    }

    /// Reads one checksum-framed message: padding to a byte, `u16 len`, `len` bytes, `u32` CRC.
    fn read_framed(
        reg: &Registry,
        r: &mut BitReader<'_>,
        connect_only: bool,
        types: TypeLookup<'_>,
    ) -> Result<Message, CodecError> {
        let pad = (8 - r.pos() % 8) % 8;
        r.skip(pad)?;
        let len = r.read(16)? as usize;
        let run = r.read_run(len * 8)?;
        let crc = r.read(32)?;
        if crc32(run.as_bytes()) != crc {
            return Err(CodecError::Checksum);
        }
        let mut inner = run.reader();
        let m = Message::read_with(reg, &mut inner, connect_only, types)?;
        // the body must end inside the frame's last byte
        if inner.remaining() >= 8 {
            return Err(CodecError::Checksum);
        }
        Ok(m)
    }

    fn write_framed(&self, reg: &Registry, w: &mut BitWriter) -> Result<(), CodecError> {
        let mut inner = BitWriter::new();
        self.write(reg, &mut inner)?;
        let bytes = inner.into_bytes();
        let len = u32::try_from(bytes.len()).map_err(|_| CodecError::Range)?;
        let pad = (8 - w.len() % 8) % 8;
        if pad > 0 {
            w.write(0, pad as u8)?;
        }
        w.write(len, 16)?;
        for b in &bytes {
            w.write(u32::from(*b), 8)?;
        }
        w.write(crc32(&bytes), 32)
    }
}

/// A decoded packet. The header's `count` and `size` are derived when encoding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Packet {
    pub id: u16,
    pub ack: u16,
    pub ack_bits: u32,
    pub checksummed: bool,
    pub messages: Vec<Message>,
    pub tail: Tail,
}

impl Packet {
    /// Decodes a datagram. Header errors fail the whole packet; a message that cannot be parsed
    /// ends the message list ([`Tail::Unparsed`]), as the game drops the rest of the packet.
    pub fn decode(data: &[u8], reg: &Registry, connect_only: bool) -> Result<Packet, CodecError> {
        Packet::decode_with(data, reg, connect_only, &|_, _| None)
    }

    /// [`Self::decode`] with the types of the objects the receiver knows.
    pub fn decode_with(
        data: &[u8],
        reg: &Registry,
        connect_only: bool,
        types: TypeLookup<'_>,
    ) -> Result<Packet, CodecError> {
        let h = PacketHeader::parse(data)?;
        let mut r = BitReader::with_len(data, usize::from(h.size) * 8);
        r.seek(HEADER_BITS)?;
        let mut messages = Vec::with_capacity(usize::from(h.count));
        for _ in 0..h.count {
            let start = r.pos();
            let read = if h.checksummed {
                Message::read_framed(reg, &mut r, connect_only, types)
            } else {
                Message::read_with(reg, &mut r, connect_only, types)
            };
            match read {
                Ok(m) => messages.push(m),
                Err(error) => {
                    r.seek(start)?;
                    let msg_id = if h.checksummed {
                        None
                    } else {
                        r.clone().read(MESSAGE_ID_BITS).ok().map(|v| v as u8)
                    };
                    let rest = r.read_run(r.remaining())?;
                    return Ok(Packet {
                        id: h.id,
                        ack: h.ack,
                        ack_bits: h.ack_bits,
                        checksummed: h.checksummed,
                        messages,
                        tail: Tail::Unparsed {
                            msg_id,
                            error,
                            declared_count: h.count,
                            rest,
                        },
                    });
                }
            }
        }
        let voice = r.read_run(r.remaining())?;
        Ok(Packet {
            id: h.id,
            ack: h.ack,
            ack_bits: h.ack_bits,
            checksummed: h.checksummed,
            messages,
            tail: Tail::Voice(voice),
        })
    }

    /// Encodes the packet: header, messages, tail, then `size`. Fails above 1264 bytes or 127
    /// messages.
    pub fn encode(&self, reg: &Registry) -> Result<Vec<u8>, CodecError> {
        let count = match &self.tail {
            Tail::Voice(_) => self.messages.len(),
            Tail::Unparsed { declared_count, .. } => {
                let c = usize::from(*declared_count);
                if c <= self.messages.len() {
                    return Err(CodecError::Layout);
                }
                c
            }
        };
        let count = u8::try_from(count)
            .ok()
            .filter(|c| *c <= MAX_COUNT)
            .ok_or(CodecError::TooManyMessages)?;
        let mut w = BitWriter::new();
        PacketHeader {
            id: self.id,
            ack: self.ack,
            ack_bits: self.ack_bits,
            count,
            checksummed: self.checksummed,
            size: 0,
        }
        .write(&mut w)?;
        for m in &self.messages {
            if self.checksummed {
                m.write_framed(reg, &mut w)?;
            } else {
                m.write(reg, &mut w)?;
            }
        }
        match &self.tail {
            Tail::Voice(v) => w.write_run(v)?,
            Tail::Unparsed { rest, .. } => w.write_run(rest)?,
        }
        finish(w)
    }
}

fn finish(mut w: BitWriter) -> Result<Vec<u8>, CodecError> {
    let bytes = w.len().div_ceil(8);
    let size = u16::try_from(bytes).map_err(|_| CodecError::Size(u16::MAX))?;
    if size > MAX_PACKET_BYTES {
        return Err(CodecError::Size(size));
    }
    w.patch(72, u32::from(size), 16)?;
    Ok(w.into_bytes())
}

/// Builds an outgoing packet (checksum flag 0) message by message, within the payload budget.
#[derive(Debug, Clone)]
pub struct PacketBuilder {
    w: BitWriter,
    count: u8,
    needs_ack: bool,
}

impl PacketBuilder {
    /// Starts a packet with the receive state's `ack` and `ackBits`.
    pub fn new(ack: u16, ack_bits: u32) -> PacketBuilder {
        let mut w = BitWriter::new();
        // the placeholder header cannot fail: every field fits its width
        let _ = PacketHeader {
            id: UNSEQUENCED,
            ack,
            ack_bits,
            count: 0,
            checksummed: false,
            size: 0,
        }
        .write(&mut w);
        PacketBuilder {
            w,
            count: 0,
            needs_ack: false,
        }
    }

    pub fn count(&self) -> u8 {
        self.count
    }

    /// Whether the packet carries a reliable message and so needs a sequence id.
    pub fn needs_ack(&self) -> bool {
        self.needs_ack
    }

    /// Bytes used so far.
    pub fn len_bytes(&self) -> usize {
        self.w.len().div_ceil(8)
    }

    /// Appends a message sent with delivery `class`. On any error (`Err(Size)`: it does not fit)
    /// the packet is left as it was.
    pub fn push(&mut self, reg: &Registry, m: &Message, class: u8) -> Result<(), CodecError> {
        if self.count == MAX_COUNT {
            return Err(CodecError::TooManyMessages);
        }
        let mark = self.w.len();
        let r = m.write(reg, &mut self.w).and_then(|()| {
            if self.len_bytes() > usize::from(MAX_PACKET_BYTES) {
                Err(CodecError::Size(MAX_PACKET_BYTES))
            } else {
                Ok(())
            }
        });
        if let Err(e) = r {
            self.w.truncate(mark);
            return Err(e);
        }
        self.count += 1;
        if class < RELIABLE_CLASS_LIMIT {
            self.needs_ack = true;
        }
        Ok(())
    }

    /// Closes the packet with its id (a sequence number when [`Self::needs_ack`], else
    /// [`UNSEQUENCED`]) and an optional voice trailer.
    pub fn finish(mut self, id: u16, voice: Option<&BitRun>) -> Result<Vec<u8>, CodecError> {
        if let Some(v) = voice {
            self.w.write_run(v)?;
        }
        self.w.patch(0, u32::from(id), 16)?;
        self.w.patch(64, u32::from(self.count), COUNT_BITS)?;
        finish(self.w)
    }
}
