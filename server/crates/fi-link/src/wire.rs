//! The control frames: `"FLNK"`, version, kind, body, integers big endian. Every frame but DATA ends
//! with the first 16 bytes of HMAC-SHA-256(tunnel key, the frame before them).

use hmac::{Hmac, KeyInit, Mac};
use sha2::Sha256;
use std::net::{IpAddr, Ipv6Addr, SocketAddr};

const MAGIC: &[u8; 5] = b"FLNK\x01";
const TAG: usize = 16;
/// The largest datagram carried in a DATA frame.
pub const DATAGRAM_MAX: usize = 1400;
/// Bytes a DATA frame adds.
pub const DATA_OVERHEAD: usize = 10;

/// 16 opaque bytes: a host's id, a nonce or a cookie.
pub type Id = [u8; 16];
/// A host's tunnel key.
pub type Key = [u8; 32];

const REGISTER: u8 = 1;
const CHALLENGE: u8 = 2;
const REGISTERED: u8 = 3;
const PUNCH: u8 = 4;
const DATA: u8 = 5;
const CLOSED: u8 = 6;
const ECHO: u8 = 7;
/// An ECHO's length.
pub const ECHO_LEN: usize = 38;

/// A frame whose tag, when it has one, was right.
#[derive(Debug, PartialEq, Eq)]
pub enum Frame<'a> {
    /// The host is here (`cookie` all zeros before the first challenge).
    Register {
        /// The registration.
        host: Id,
        /// Repeated in the answer.
        nonce: Id,
        /// The relay's last cookie.
        cookie: Id,
    },
    /// The relay wants the address proven with this cookie.
    Challenge {
        /// The REGISTER's.
        nonce: Id,
        /// To send back.
        cookie: Id,
    },
    /// The relay took the address.
    Registered {
        /// The REGISTER's.
        nonce: Id,
        /// The host's address as the relay sees it.
        address: SocketAddr,
    },
    /// A player at `0` is trying to connect directly.
    Punch(SocketAddr),
    /// A datagram of a channel.
    Data(u32, &'a [u8]),
    /// A channel ended.
    Closed(u32),
}

fn tag(key: &Key, data: &[u8]) -> Hmac<Sha256> {
    let mut m = <Hmac<Sha256> as KeyInit>::new_from_slice(key).expect("any key length");
    m.update(data);
    m
}

/// The first 16 bytes of HMAC-SHA-256(`key`, `data`).
pub fn short_mac(key: &Key, data: &[u8]) -> Id {
    let full = tag(key, data).finalize().into_bytes();
    let mut out = [0; 16];
    out.copy_from_slice(&full[..16]);
    out
}

/// `at` as a map key and as the wire has it: an IPv4-mapped address is the IPv4 one, no scope.
pub fn plain(at: SocketAddr) -> SocketAddr {
    SocketAddr::new(at.ip().to_canonical(), at.port())
}

/// `at` as a dual-stack socket sends to it.
pub fn mapped(at: SocketAddr) -> SocketAddr {
    match at.ip() {
        IpAddr::V4(v4) => SocketAddr::new(v4.to_ipv6_mapped().into(), at.port()),
        IpAddr::V6(_) => at,
    }
}

/// 16 bytes of address (IPv4 mapped) and 2 of port.
pub fn address_bytes(at: SocketAddr) -> [u8; 18] {
    let v6 = match at.ip() {
        IpAddr::V4(v4) => v4.to_ipv6_mapped(),
        IpAddr::V6(v6) => v6,
    };
    let mut out = [0; 18];
    out[..16].copy_from_slice(&v6.octets());
    out[16..].copy_from_slice(&at.port().to_be_bytes());
    out
}

fn address(b: &[u8; 18]) -> SocketAddr {
    let mut ip = [0; 16];
    ip.copy_from_slice(&b[..16]);
    plain(SocketAddr::new(
        Ipv6Addr::from(ip).into(),
        u16::from_be_bytes([b[16], b[17]]),
    ))
}

/// Whether a datagram is (or claims to be) a frame of this protocol.
pub fn is_frame(data: &[u8]) -> bool {
    data.len() > MAGIC.len() && data.starts_with(MAGIC)
}

/// What the relay asks a player to send back as it is, which proves the player's address: the
/// grant its HELLO named and a cookie. It has no tag: nobody but the relay reads it.
pub fn echo(grant: &Id, cookie: &Id) -> [u8; ECHO_LEN] {
    let mut e = [ECHO; ECHO_LEN];
    e[..5].copy_from_slice(MAGIC);
    e[6..22].copy_from_slice(grant);
    e[22..].copy_from_slice(cookie);
    e
}

/// The grant and the cookie of an ECHO.
pub fn echoed(data: &[u8]) -> Option<(Id, Id)> {
    (data.len() == ECHO_LEN && is_frame(data) && data[5] == ECHO)
        .then(|| Some((data[6..22].try_into().ok()?, data[22..].try_into().ok()?)))?
}

/// The host a REGISTER names, before its tag can be checked.
pub fn registering(data: &[u8]) -> Option<Id> {
    (is_frame(data) && data[5] == REGISTER).then(|| data.get(6..22)?.try_into().ok())?
}

impl Frame<'_> {
    /// The frame's bytes; `key` is the host's tunnel key.
    pub fn bytes(&self, key: &Key) -> Vec<u8> {
        let mut out = Vec::with_capacity(96);
        out.extend_from_slice(MAGIC);
        match self {
            Self::Register {
                host,
                nonce,
                cookie,
            } => {
                out.push(REGISTER);
                for part in [host, nonce, cookie] {
                    out.extend_from_slice(part);
                }
            }
            Self::Challenge { nonce, cookie } => {
                out.push(CHALLENGE);
                out.extend_from_slice(nonce);
                out.extend_from_slice(cookie);
            }
            Self::Registered { nonce, address } => {
                out.push(REGISTERED);
                out.extend_from_slice(nonce);
                out.extend_from_slice(&address_bytes(*address));
            }
            Self::Punch(at) => {
                out.push(PUNCH);
                out.extend_from_slice(&address_bytes(*at));
            }
            Self::Data(channel, datagram) => {
                out.push(DATA);
                out.extend_from_slice(&channel.to_be_bytes());
                out.extend_from_slice(datagram);
                return out;
            }
            Self::Closed(channel) => {
                out.push(CLOSED);
                out.extend_from_slice(&channel.to_be_bytes());
            }
        }
        let t = short_mac(key, &out);
        out.extend_from_slice(&t);
        out
    }

    /// Reads a frame; `None` when it is none, or its tag is not `key`'s.
    pub fn read<'a>(data: &'a [u8], key: &Key) -> Option<Frame<'a>> {
        if !is_frame(data) {
            return None;
        }
        let (kind, body) = (data[5], &data[6..]);
        if kind == DATA {
            let (channel, datagram) = body.split_first_chunk::<4>()?;
            return (1..=DATAGRAM_MAX)
                .contains(&datagram.len())
                .then(|| Frame::Data(u32::from_be_bytes(*channel), datagram));
        }
        let at = data.len().checked_sub(TAG).filter(|at| *at >= 6)?;
        tag(key, &data[..at])
            .verify_truncated_left(&data[at..])
            .ok()?;
        let body = &data[6..at];
        let id = |from: usize| body.get(from..from + 16)?.try_into().ok();
        Some(match (kind, body.len()) {
            (REGISTER, 48) => Frame::Register {
                host: id(0)?,
                nonce: id(16)?,
                cookie: id(32)?,
            },
            (CHALLENGE, 32) => Frame::Challenge {
                nonce: id(0)?,
                cookie: id(16)?,
            },
            (REGISTERED, 34) => Frame::Registered {
                nonce: id(0)?,
                address: address(body[16..].try_into().ok()?),
            },
            (PUNCH, 18) => Frame::Punch(address(body.try_into().ok()?)),
            (CLOSED, 4) => Frame::Closed(u32::from_be_bytes(body.try_into().ok()?)),
            _ => return None,
        })
    }
}

/// What the relay and the edge read of the engine's socket proof (FIUP v1).
pub mod fiup {
    use super::{Key, tag};

    /// A HELLO's length.
    pub const HELLO: usize = 104;
    /// Every other frame's length.
    pub const FRAME: usize = 147;
    const DOMAINS: [&[u8]; 5] = [
        b"",
        b"fi-udp-proof-v1/hello\n",
        b"fi-udp-proof-v1/challenge\n",
        b"fi-udp-proof-v1/response\n",
        b"fi-udp-proof-v1/ack\n",
    ];

    /// The frame's type (1 hello, 2 challenge, 3 response, 4 ack), `None` when it is no FIUP frame.
    pub fn kind(d: &[u8]) -> Option<u8> {
        let shaped = d.len() >= 8 && d.starts_with(b"FIUP\x01") && d[7] == 0;
        let kind = *d.get(5)?;
        (shaped
            && match kind {
                1 => d.len() == HELLO,
                2..=4 => d.len() == FRAME,
                _ => false,
            })
        .then_some(kind)
    }

    /// The grant a frame names ([`kind`] was `Some`).
    pub fn grant(d: &[u8]) -> Option<super::Id> {
        d.get(8..24)?.try_into().ok()
    }

    /// Whether a frame is `identity`'s (its grant, world, host and peer: bytes 8 to 56 of every
    /// frame) and its MAC is `key`'s.
    pub fn verify(d: &[u8], identity: &[u8; 48], key: &Key) -> bool {
        let Some(kind) = kind(d) else { return false };
        let at = d.len() - 32;
        if d[8..56] != identity[..] {
            return false;
        }
        let mut signed = DOMAINS[usize::from(kind)].to_vec();
        signed.extend_from_slice(&d[..at]);
        use hmac::Mac;
        tag(key, &signed).verify_slice(&d[at..]).is_ok()
    }

    /// A STUN Binding Indication: opens a way through a router, and a player's hook drops it unread.
    pub fn punch(id: &[u8; 12]) -> [u8; 20] {
        let mut p = [0; 20];
        p[..8].copy_from_slice(&[0, 0x11, 0, 0, 0x21, 0x12, 0xa4, 0x42]);
        p[8..].copy_from_slice(id);
        p
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: Key = [7; 32];

    #[test]
    fn every_frame_reads_back_and_a_changed_one_does_not() {
        let v4: SocketAddr = "203.0.113.9:40000".parse().unwrap();
        let v6: SocketAddr = "[2001:db8::9]:40000".parse().unwrap();
        for f in [
            Frame::Register {
                host: [1; 16],
                nonce: [2; 16],
                cookie: [3; 16],
            },
            Frame::Challenge {
                nonce: [2; 16],
                cookie: [3; 16],
            },
            Frame::Registered {
                nonce: [2; 16],
                address: v4,
            },
            Frame::Punch(v6),
            Frame::Closed(9),
        ] {
            let bytes = f.bytes(&KEY);
            assert_eq!(Frame::read(&bytes, &KEY), Some(f));
            assert_eq!(Frame::read(&bytes, &[8; 32]), None);
            for i in 0..bytes.len() {
                let mut bad = bytes.clone();
                bad[i] ^= 1;
                // DATA alone has no tag: its channel and its sender say what it is
                let read = Frame::read(&bad, &KEY);
                assert!(matches!(read, None | Some(Frame::Data(..))), "byte {i}");
            }
        }
    }

    #[test]
    fn data_has_a_channel_and_bounds() {
        let bytes = Frame::Data(5, b"hello").bytes(&KEY);
        assert_eq!(bytes.len(), 5 + DATA_OVERHEAD);
        assert_eq!(Frame::read(&bytes, &KEY), Some(Frame::Data(5, b"hello")));
        assert_eq!(Frame::read(&Frame::Data(5, b"").bytes(&KEY), &KEY), None);
        let long = vec![0; DATAGRAM_MAX + 1];
        assert_eq!(Frame::read(&Frame::Data(5, &long).bytes(&KEY), &KEY), None);
    }

    #[test]
    fn short_and_foreign_datagrams_are_no_frames() {
        for d in [
            &b""[..],
            b"FLNK",
            b"FLNK\x01",
            b"FLNK\x01\x01",
            b"FLNK\x02\x01xxxx",
        ] {
            assert_eq!(Frame::read(d, &KEY), None);
            assert_eq!(registering(d), None);
        }
    }
}
