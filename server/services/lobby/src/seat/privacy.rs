//! The node's privacy policy (SEAT_API.md §6): its text (`GET /privacy`), its version (the
//! lower-case hex SHA-256 of the served bytes) and consent, always enforced (**[FI]**, OD-144).

use fi_protocol::seat::PRIVACY_TEXT_MAX;
use std::path::Path;

/// The built-in policy, English then pt-BR (§6.4), served when `FI_LOBBY_PRIVACY_FILE` is unset.
pub const DEFAULT_TEXT: &str = super::privacy_default::TEXT;

/// The policy served.
#[derive(Clone, Debug)]
pub struct Policy {
    /// The Markdown.
    pub text: String,
    /// Lower-case hex SHA-256 of `text`'s bytes.
    pub version: String,
}

impl Policy {
    /// The policy of `text`.
    pub fn new(text: impl Into<String>) -> Self {
        let text = text.into();
        let version = fi_auth::hex(&fi_auth::sha256(text.as_bytes()));
        Self { text, version }
    }

    /// The file's text, read once at start: an unreadable, empty, non-UTF-8 or too large file
    /// refuses to start (the error names the rule, never the content).
    pub fn from_file(path: &Path) -> Result<Self, String> {
        let bytes =
            std::fs::read(path).map_err(|_| "FI_LOBBY_PRIVACY_FILE: unreadable".to_owned())?;
        if bytes.len() > PRIVACY_TEXT_MAX {
            return Err("FI_LOBBY_PRIVACY_FILE: larger than 256 KiB".into());
        }
        let text =
            String::from_utf8(bytes).map_err(|_| "FI_LOBBY_PRIVACY_FILE: not UTF-8".to_owned())?;
        if text.trim().is_empty() {
            return Err("FI_LOBBY_PRIVACY_FILE: empty".into());
        }
        Ok(Self::new(text))
    }
}

impl Default for Policy {
    fn default() -> Self {
        Self::new(DEFAULT_TEXT)
    }
}
