//! The VM-held secrets of the registry (REGISTRY_API.md §3.5): the PIN pepper ring
//! (`/etc/fi-lobby/pin-pepper.key`) and the ip_hash key (`/etc/fi-lobby/ip-hash.key`). Each is 32
//! random bytes, created on the VM, mode 0600, never in Git, an image, a backup of
//! `registry.sqlite` or a log. `Debug` prints neither the bytes nor anything derived from them.
//!
//! A key file holds the 32 raw bytes, or their standard base64 on one line. The pepper file may
//! also hold a ring, `id:base64,id:base64` (current first, ids 1-255), for rotation: a row hashed
//! under an older `pepper_id` is re-hashed under the current one at its next correct verify.

use std::fmt;
use std::path::Path;

/// Bytes of a pepper or of the ip_hash key.
pub const KEY_BYTES: usize = fi_protocol::registry::PEPPER_BYTES;

/// A key file that cannot be used (names the file's role, never its content).
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{what}: {reason}")]
pub struct SecretError {
    /// Which secret.
    pub what: &'static str,
    /// What is wrong.
    pub reason: &'static str,
}

/// The PIN pepper ring, current first.
#[derive(Clone)]
pub struct Peppers {
    keys: Vec<(u8, [u8; KEY_BYTES])>,
}

impl fmt::Debug for Peppers {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let ids: Vec<u8> = self.keys.iter().map(|(id, _)| *id).collect();
        f.debug_struct("Peppers")
            .field("ids", &ids)
            .finish_non_exhaustive()
    }
}

impl Peppers {
    /// One pepper with id 1.
    pub fn single(bytes: [u8; KEY_BYTES]) -> Self {
        Self {
            keys: vec![(1, bytes)],
        }
    }

    /// A ring of `(id, pepper)`, current first.
    pub fn ring(keys: Vec<(u8, [u8; KEY_BYTES])>) -> Result<Self, SecretError> {
        let err = |reason| SecretError {
            what: "pin pepper",
            reason,
        };
        if keys.is_empty() {
            return Err(err("no pepper"));
        }
        if keys.iter().any(|(id, _)| *id == 0) {
            return Err(err("a pepper id is 1-255"));
        }
        let mut ids: Vec<u8> = keys.iter().map(|(id, _)| *id).collect();
        ids.sort_unstable();
        ids.dedup();
        if ids.len() != keys.len() {
            return Err(err("a pepper id appears twice"));
        }
        Ok(Self { keys })
    }

    /// Parses a pepper file's content.
    pub fn parse(content: &[u8]) -> Result<Self, SecretError> {
        if let Some(bytes) = raw_or_b64(content) {
            return Ok(Self::single(bytes));
        }
        let err = |reason| SecretError {
            what: "pin pepper",
            reason,
        };
        let text =
            std::str::from_utf8(content).map_err(|_| err("not 32 bytes, base64 or a ring"))?;
        let mut keys = Vec::new();
        for item in text.split(',').map(str::trim).filter(|i| !i.is_empty()) {
            let (id, key) = item.split_once(':').ok_or(err("each entry is id:base64"))?;
            let id: u8 = id.trim().parse().map_err(|_| err("a pepper id is 1-255"))?;
            let key: [u8; KEY_BYTES] = fi_auth::b64::std_decode(key.trim())
                .and_then(|k| k.try_into().ok())
                .ok_or(err("a pepper is the standard base64 of 32 bytes"))?;
            keys.push((id, key));
        }
        Self::ring(keys)
    }

    /// Reads and parses a pepper file (refused when group or others may read it, on Unix).
    pub fn from_file(path: &Path) -> Result<Self, SecretError> {
        Self::parse(&read_private("pin pepper", path)?)
    }

    /// The current `(id, pepper)`.
    pub fn current(&self) -> (u8, &[u8; KEY_BYTES]) {
        let (id, key) = &self.keys[0];
        (*id, key)
    }

    /// The pepper `id`.
    pub fn get(&self, id: u8) -> Option<&[u8; KEY_BYTES]> {
        self.keys.iter().find(|(k, _)| *k == id).map(|(_, v)| v)
    }
}

/// The ip_hash key.
#[derive(Clone)]
pub struct IpHashKey([u8; KEY_BYTES]);

impl fmt::Debug for IpHashKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("IpHashKey(***)")
    }
}

impl IpHashKey {
    /// From the 32 bytes.
    pub fn new(bytes: [u8; KEY_BYTES]) -> Self {
        Self(bytes)
    }

    /// Parses a key file's content.
    pub fn parse(content: &[u8]) -> Result<Self, SecretError> {
        raw_or_b64(content).map(Self).ok_or(SecretError {
            what: "ip_hash key",
            reason: "the key is 32 bytes or their standard base64",
        })
    }

    /// Reads and parses the key file (refused when group or others may read it, on Unix).
    pub fn from_file(path: &Path) -> Result<Self, SecretError> {
        Self::parse(&read_private("ip_hash key", path)?)
    }

    /// The bytes, for the one HMAC that uses them.
    pub fn expose(&self) -> &[u8; KEY_BYTES] {
        &self.0
    }
}

pub(crate) fn raw_or_b64(content: &[u8]) -> Option<[u8; KEY_BYTES]> {
    if content.len() == KEY_BYTES {
        return content.try_into().ok();
    }
    let text = std::str::from_utf8(content).ok()?.trim();
    if text.contains(':') {
        return None;
    }
    fi_auth::b64::std_decode(text).and_then(|k| k.try_into().ok())
}

pub(crate) fn read_private(what: &'static str, path: &Path) -> Result<Vec<u8>, SecretError> {
    let err = |reason| SecretError { what, reason };
    let meta = std::fs::metadata(path).map_err(|_| err("the file cannot be read"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if meta.permissions().mode() & 0o077 != 0 {
            return Err(err("the file must be readable by its owner only (0600)"));
        }
    }
    if meta.len() > 4096 {
        return Err(err("the file is too large"));
    }
    std::fs::read(path).map_err(|_| err("the file cannot be read"))
}
