//! The registry's secret: the ip_hash key (`keys/ip-hash.key`), 32 random bytes made on the server,
//! mode 0600, never in Git, an image or a log. `Debug` prints neither the bytes nor anything derived
//! from them. The file holds the 32 raw bytes, or their standard base64 on one line.

use std::fmt;
use std::path::Path;

/// Bytes of the ip_hash key.
pub const KEY_BYTES: usize = 32;

/// A key file that cannot be used (names the file's role, never its content).
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{what}: {reason}")]
pub struct SecretError {
    /// Which secret.
    pub what: &'static str,
    /// What is wrong.
    pub reason: &'static str,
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

fn raw_or_b64(content: &[u8]) -> Option<[u8; KEY_BYTES]> {
    if content.len() == KEY_BYTES {
        return content.try_into().ok();
    }
    let text = std::str::from_utf8(content).ok()?.trim();
    fi_auth::b64::std_decode(text).and_then(|k| k.try_into().ok())
}

fn read_private(what: &'static str, path: &Path) -> Result<Vec<u8>, SecretError> {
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
