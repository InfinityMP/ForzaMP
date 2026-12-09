// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-only; see LICENSE and NOTICE.
//! The NAT test's datagram (M0 only; the link of PLAYER_HOSTED.md §2.4 replaces it in M2):
//!
//! ```text
//! "FINT" (4) | kind (1) | seq (4, little-endian) | body | tag (16)
//! ```
//!
//! `tag` is HMAC-SHA-256 over everything before it, truncated to its first 16 bytes, under a key
//! derived from the room code: `HMAC-SHA-256(key = "forzamp-nat-test-v1", message = the
//! normalised code)`. Authentication only, no encryption: the test carries padding, never data.
//! Every body starts with the sender's random 8-byte session id, so a frame reflected back at
//! its sender is recognised and dropped. 25 bytes of overhead: a 1,372-byte game datagram makes a
//! 1,397-byte UDP payload, 1,425 bytes on the wire.

use hmac::{KeyInit, Mac};
use sha2::Sha256;

use super::code::Code;

type HmacSha256 = hmac::Hmac<Sha256>;

pub const MAGIC: [u8; 4] = *b"FINT";
pub const HEADER_LEN: usize = 9;
pub const TAG_LEN: usize = 16;
/// Header and tag together.
pub const OVERHEAD: usize = HEADER_LEN + TAG_LEN;
/// The sender's session id at the head of every body.
pub const ID_LEN: usize = 8;
/// The largest body sent or accepted (1,444 + 25 + 28 = a full 1,497-byte IPv4 packet).
pub const MAX_BODY: usize = 1444;

/// What a frame is.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Kind {
    /// Opens the path; the body names which of the receiver's candidates it was sent to.
    Punch,
    /// The answer to a PUNCH, echoing its body.
    Ack,
    /// An echo request (padding to the size under test).
    EchoReq,
    /// The echo answer, the request's body unchanged.
    EchoRep,
}

impl Kind {
    fn byte(self) -> u8 {
        match self {
            Kind::Punch => 1,
            Kind::Ack => 2,
            Kind::EchoReq => 3,
            Kind::EchoRep => 4,
        }
    }

    fn of(b: u8) -> Option<Kind> {
        Some(match b {
            1 => Kind::Punch,
            2 => Kind::Ack,
            3 => Kind::EchoReq,
            4 => Kind::EchoRep,
            _ => return None,
        })
    }
}

/// The frame key of one code.
#[derive(Clone)]
pub struct Key([u8; 32]);

impl Key {
    pub fn from_code(code: &Code) -> Key {
        let mut m = <HmacSha256 as KeyInit>::new_from_slice(b"forzamp-nat-test-v1")
            .expect("any key length");
        m.update(code.normalised().as_bytes());
        Key(m.finalize().into_bytes().into())
    }

    fn mac(&self) -> HmacSha256 {
        <HmacSha256 as KeyInit>::new_from_slice(&self.0).expect("any key length")
    }
}

impl std::fmt::Debug for Key {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Key(..)")
    }
}

/// One authenticated frame. `body` longer than [`MAX_BODY`] is cut.
pub fn seal(key: &Key, kind: Kind, seq: u32, body: &[u8]) -> Vec<u8> {
    let body = &body[..body.len().min(MAX_BODY)];
    let mut out = Vec::with_capacity(OVERHEAD + body.len());
    out.extend_from_slice(&MAGIC);
    out.push(kind.byte());
    out.extend_from_slice(&seq.to_le_bytes());
    out.extend_from_slice(body);
    let mut m = key.mac();
    m.update(&out);
    let tag = m.finalize().into_bytes();
    out.extend_from_slice(&tag[..TAG_LEN]);
    out
}

/// The kind, sequence number and body of a frame sealed under `key`; `None` for anything else
/// (wrong magic, unknown kind, too short or too long, a tag that does not verify).
pub fn open<'a>(key: &Key, data: &'a [u8]) -> Option<(Kind, u32, &'a [u8])> {
    if data.len() < OVERHEAD + ID_LEN || data.len() > OVERHEAD + MAX_BODY || data[..4] != MAGIC {
        return None;
    }
    let kind = Kind::of(data[4])?;
    let split = data.len() - TAG_LEN;
    let mut m = key.mac();
    m.update(&data[..split]);
    m.verify_truncated_left(&data[split..]).ok()?;
    let seq = u32::from_le_bytes(data[5..9].try_into().ok()?);
    Some((kind, seq, &data[HEADER_LEN..split]))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(code: &str) -> Key {
        Key::from_code(&Code::parse(code).unwrap())
    }

    #[test]
    fn a_frame_opens_under_its_own_code_only() {
        let k = key("ABCD-2345");
        let f = seal(&k, Kind::Punch, 7, &[9u8; 12]);
        assert_eq!(f.len(), OVERHEAD + 12);
        assert_eq!(open(&k, &f), Some((Kind::Punch, 7, &[9u8; 12][..])));
        // the same code written differently is the same key
        assert!(open(&key("abcd 2345"), &f).is_some());
        assert_eq!(open(&key("ABCD-2346"), &f), None, "another code is refused");
        for i in 0..f.len() {
            let mut bad = f.clone();
            bad[i] ^= 1;
            assert_eq!(open(&k, &bad), None, "byte {i} flipped");
        }
        assert_eq!(open(&k, &f[..f.len() - 1]), None);
        assert_eq!(open(&k, &[]), None);
    }

    #[test]
    fn the_largest_body_fits_and_no_more() {
        let k = key("ZZZZ-ZZZZ");
        let f = seal(&k, Kind::EchoReq, 1, &vec![0u8; MAX_BODY + 10]);
        assert_eq!(f.len(), OVERHEAD + MAX_BODY);
        assert!(open(&k, &f).is_some());
        let mut long = f.clone();
        long.insert(20, 0);
        assert_eq!(open(&k, &long), None);
    }
}
