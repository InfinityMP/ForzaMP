//! R1's PIN handout (REGISTRY_API.md §7, CR-S114): the seed's minted PIN of each imported name,
//! sealed under the VM-only handout key (`/etc/fi-lobby/handout.key`, 0600, excluded from backups
//! like the pepper) in `pin_handout(xuid, pin_sealed, viewed_at)`.
//!
//! `pin_sealed` = 24-byte random nonce ‖ XChaCha20-Poly1305 ciphertext and tag of the PIN's ASCII,
//! associated data `"fi-pin-handout-v1\n"` ‖ the FH2 xuid in decimal, so a row moved to another
//! xuid does not open. Code only (B1b): no deployed route serves it until R1's release step.
//!
//! The seed hands PINs to a [`HandoutSink`], which seals them in memory; [`Registry::put_handouts`]
//! writes them after the seed's transaction committed. Nothing here logs; `Debug` redacts.

use crate::secrets::{KEY_BYTES, SecretError};
use crate::seed::PinSink;
use crate::store::{Registry, StoreError};
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{Key, XChaCha20Poly1305, XNonce};
use rusqlite::{OptionalExtension, params};
use std::path::Path;

/// The associated-data domain of a sealed PIN.
pub const AAD_DOMAIN: &[u8] = b"fi-pin-handout-v1\n";
/// Nonce bytes.
pub const NONCE_BYTES: usize = 24;

/// Why a PIN could not be sealed or opened (never says more).
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum HandoutError {
    /// The OS random source failed.
    #[error("random source unavailable")]
    Random,
    /// Wrong key, wrong xuid, or damaged bytes.
    #[error("sealed PIN does not open")]
    Open,
}

/// The handout key.
#[derive(Clone)]
pub struct HandoutKey([u8; KEY_BYTES]);

impl std::fmt::Debug for HandoutKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("HandoutKey(***)")
    }
}

impl HandoutKey {
    /// From the 32 bytes.
    pub fn new(bytes: [u8; KEY_BYTES]) -> Self {
        Self(bytes)
    }

    /// Parses a key file's content (32 raw bytes or their standard base64).
    pub fn parse(content: &[u8]) -> Result<Self, SecretError> {
        crate::secrets::raw_or_b64(content)
            .map(Self)
            .ok_or(SecretError {
                what: "handout key",
                reason: "the key is 32 bytes or their standard base64",
            })
    }

    /// Reads the key file (refused when group or others may read it, on Unix).
    pub fn from_file(path: &Path) -> Result<Self, SecretError> {
        Self::parse(&crate::secrets::read_private("handout key", path)?)
    }

    fn cipher(&self) -> XChaCha20Poly1305 {
        XChaCha20Poly1305::new(&Key::from(self.0))
    }
}

fn aad(xuid: u64) -> Vec<u8> {
    [AAD_DOMAIN, xuid.to_string().as_bytes()].concat()
}

/// Seals `pin` for the name holding FH2 `xuid`.
pub fn seal(key: &HandoutKey, xuid: u64, pin: &str) -> Result<Vec<u8>, HandoutError> {
    let nonce: [u8; NONCE_BYTES] =
        fi_auth::random_bytes::<NONCE_BYTES>().map_err(|_| HandoutError::Random)?;
    let aad = aad(xuid);
    let sealed = key
        .cipher()
        .encrypt(
            &XNonce::from(nonce),
            Payload {
                msg: pin.as_bytes(),
                aad: &aad,
            },
        )
        .map_err(|_| HandoutError::Open)?;
    Ok([nonce.as_slice(), &sealed].concat())
}

/// Opens a sealed PIN of `xuid`.
pub fn open(key: &HandoutKey, xuid: u64, sealed: &[u8]) -> Result<String, HandoutError> {
    if sealed.len() <= NONCE_BYTES + 16 {
        return Err(HandoutError::Open);
    }
    let (nonce, body) = sealed.split_at(NONCE_BYTES);
    let nonce: [u8; NONCE_BYTES] = nonce.try_into().map_err(|_| HandoutError::Open)?;
    let aad = aad(xuid);
    let plain = key
        .cipher()
        .decrypt(
            &XNonce::from(nonce),
            Payload {
                msg: body,
                aad: &aad,
            },
        )
        .map_err(|_| HandoutError::Open)?;
    String::from_utf8(plain).map_err(|_| HandoutError::Open)
}

/// A [`PinSink`] that seals every minted PIN in memory (written by [`Registry::put_handouts`]
/// once the seed committed).
pub struct HandoutSink {
    key: HandoutKey,
    rows: Vec<(u64, Vec<u8>)>,
}

impl std::fmt::Debug for HandoutSink {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HandoutSink")
            .field("rows", &self.rows.len())
            .finish_non_exhaustive()
    }
}

impl HandoutSink {
    /// A sink sealing under `key`.
    pub fn new(key: HandoutKey) -> Self {
        Self {
            key,
            rows: Vec::new(),
        }
    }

    /// The sealed rows (xuid, sealed PIN).
    pub fn rows(&self) -> &[(u64, Vec<u8>)] {
        &self.rows
    }
}

impl PinSink for HandoutSink {
    fn minted(&mut self, xuid: u64, _gamertag: &str, pin: &str) -> Result<(), String> {
        let sealed = seal(&self.key, xuid, pin).map_err(|e| e.to_string())?;
        self.rows.push((xuid, sealed));
        Ok(())
    }
}

/// One handout row.
#[derive(Clone)]
pub struct Handout {
    /// The name's registered case.
    pub gamertag: String,
    /// The sealed PIN.
    pub sealed: Vec<u8>,
    /// The first view (Unix ms), if any.
    pub viewed_at_ms: Option<i64>,
}

impl std::fmt::Debug for Handout {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Handout")
            .field("viewed_at_ms", &self.viewed_at_ms)
            .finish_non_exhaustive()
    }
}

impl Registry {
    /// Writes the sealed rows of a committed seed (one transaction; an existing row of the same
    /// xuid is replaced and its view forgotten).
    pub fn put_handouts(&mut self, rows: &[(u64, Vec<u8>)]) -> Result<(), StoreError> {
        let tx = self.conn().unchecked_transaction()?;
        for (xuid, sealed) in rows {
            let x = i64::try_from(*xuid).unwrap_or(i64::MAX);
            tx.execute(
                "INSERT INTO pin_handout (xuid, pin_sealed, viewed_at) VALUES (?1, ?2, NULL) \
                 ON CONFLICT (xuid) DO UPDATE SET pin_sealed = excluded.pin_sealed, viewed_at = NULL",
                params![x, sealed],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// The handout of the imported name holding FH2 `xuid` (`None`: not seeded, or the name is
    /// gone).
    pub fn handout(&self, xuid: u64) -> Result<Option<Handout>, StoreError> {
        let x = i64::try_from(xuid).unwrap_or(i64::MAX);
        let row: Option<(Vec<u8>, Option<i64>)> = self
            .conn()
            .query_row(
                "SELECT pin_sealed, viewed_at FROM pin_handout WHERE xuid = ?1",
                params![x],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let Some((sealed, viewed_at_ms)) = row else {
            return Ok(None);
        };
        let Some(profile) = self.profile_by_xuid(xuid)? else {
            return Ok(None);
        };
        Ok(Some(Handout {
            gamertag: profile.gamertag,
            sealed,
            viewed_at_ms,
        }))
    }

    /// Stamps the first view of `xuid`'s handout at `now` (later views keep it); answers the
    /// stamp.
    pub fn handout_viewed(&mut self, xuid: u64, now: i64) -> Result<Option<i64>, StoreError> {
        let x = i64::try_from(xuid).unwrap_or(i64::MAX);
        self.conn().execute(
            "UPDATE pin_handout SET viewed_at = ?2 WHERE xuid = ?1 AND viewed_at IS NULL",
            params![x, now],
        )?;
        Ok(self
            .conn()
            .query_row(
                "SELECT viewed_at FROM pin_handout WHERE xuid = ?1",
                params![x],
                |r| r.get(0),
            )
            .optional()?
            .flatten())
    }

    /// Answers the handout of `xuid` (REGISTRY_API.md §7): unseals it and stamps the first view.
    /// `Ok(None)` is 404 `REGISTRY.NOT_SEEDED`.
    pub fn open_handout(
        &mut self,
        key: &HandoutKey,
        xuid: u64,
        now: i64,
    ) -> Result<Option<(String, String, i64)>, OpenHandoutError> {
        // `gamertag` is `""` while the profile needs a name (REGISTRY_API.md §7).
        let Some(h) = self.handout(xuid)? else {
            return Ok(None);
        };
        let pin = open(key, xuid, &h.sealed)?;
        let viewed = self.handout_viewed(xuid, now)?.unwrap_or(now);
        Ok(Some((h.gamertag, pin, viewed)))
    }
}

/// Why [`Registry::open_handout`] failed.
#[derive(Debug, thiserror::Error)]
pub enum OpenHandoutError {
    /// The store failed.
    #[error(transparent)]
    Store(#[from] StoreError),
    /// The sealed PIN does not open under this key.
    #[error(transparent)]
    Seal(#[from] HandoutError),
}
