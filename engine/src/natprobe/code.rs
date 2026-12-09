// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-only; see LICENSE and NOTICE.
//! The room code (PLAYER_HOSTED.md §2.3): 8 characters of a 32-symbol alphabet without
//! `0 O 1 I`, written `XXXX-XXXX` (40 bits). Case, spaces and dashes are ignored when read.
//! A secret: `Debug` never shows it, and the test tool never writes it into its JSON.

/// The 32 symbols.
pub const ALPHABET: &[u8; 32] = b"23456789ABCDEFGHJKLMNPQRSTUVWXYZ";
pub const LEN: usize = 8;

#[derive(Clone, Eq, PartialEq)]
pub struct Code(String);

impl Code {
    /// The code in any common spelling; `None` unless it is exactly 8 symbols of the alphabet.
    pub fn parse(text: &str) -> Option<Code> {
        let mut s = String::with_capacity(LEN);
        for c in text.chars() {
            if c == '-' || c.is_whitespace() {
                continue;
            }
            let c = c.to_ascii_uppercase();
            if !c.is_ascii() || !ALPHABET.contains(&(c as u8)) || s.len() == LEN {
                return None;
            }
            s.push(c);
        }
        (s.len() == LEN).then_some(Code(s))
    }

    /// A fresh random code (the OS source; `None` when it fails).
    pub fn generate() -> Option<Code> {
        let mut raw = [0u8; LEN];
        getrandom::fill(&mut raw).ok()?;
        Some(Code(
            raw.iter()
                .map(|b| ALPHABET[usize::from(b & 31)] as char)
                .collect(),
        ))
    }

    /// The 8 symbols, upper case, no dash (what the key is derived from).
    pub fn normalised(&self) -> &str {
        &self.0
    }

    /// `XXXX-XXXX`, for the person to read out.
    pub fn display(&self) -> String {
        format!("{}-{}", &self.0[..4], &self.0[4..])
    }
}

impl std::fmt::Debug for Code {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Code(..)")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spellings_and_refusals() {
        let c = Code::parse("abcd-2345").unwrap();
        assert_eq!(c.normalised(), "ABCD2345");
        assert_eq!(c.display(), "ABCD-2345");
        assert_eq!(Code::parse(" AB CD 23-45 "), Some(c.clone()));
        assert_eq!(format!("{c:?}"), "Code(..)");
        for bad in [
            "",
            "ABCD-234",
            "ABCD-23456",
            "ABCD-2340",
            "ABCO-2345",
            "ABCI-2345",
            "ÄBCD-2345",
        ] {
            assert_eq!(Code::parse(bad), None, "{bad}");
        }
        let g = Code::generate().unwrap();
        assert_eq!(Code::parse(&g.display()), Some(g));
    }
}
