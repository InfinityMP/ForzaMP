// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-only; see LICENSE and NOTICE.
//! The candidate token two testers swap by chat (M0's stand-in for the sealed HELLO/OFFER of
//! PLAYER_HOSTED.md §2.3): `fi1.` and the unpadded base64url of a small JSON object
//!
//! ```json
//! {"v":1,"lan":["192.168.1.20:50123"],"stun":["203.0.113.7:50123"],"upnp":"203.0.113.7:50123",
//!  "v6":"[2001:db8::20]:50123","nat":"cone","step":2}
//! ```
//!
//! `upnp`, `v6` and `step` are left out when absent; `step` is the port step of a symmetric NAT
//! (§2.4, `predict`). It holds addresses only, never the code. Reading is strict and bounded: at
//! most [`MAX_TOKEN`] characters, [`MAX_CANDIDATES`] addresses, every address one a datagram
//! can be sent to.

use std::net::{IpAddr, SocketAddr};

use serde_json::{Map, Value, json};

use crate::core::keys::{decode_base64, encode_base64};
use crate::nat::MappingKind;

pub const PREFIX: &str = "fi1.";
pub const MAX_TOKEN: usize = 1024;
pub const MAX_CANDIDATES: usize = 8;
/// The largest port step that is predicted (§2.4: "a small port step").
pub const MAX_STEP: i32 = 16;

/// How a path was reached, named after the candidate that answered (the report's `path`).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PathKind {
    Lan,
    Upnp,
    Ipv6,
    /// A STUN-mapped address, or the peer's own source seen in its PUNCH (peer-reflexive).
    Punched,
    /// A port predicted from a symmetric NAT's step.
    Predicted,
    /// An `ip:port` typed with `--peer` (a host with an open port).
    Direct,
}

impl PathKind {
    pub fn label(self) -> &'static str {
        match self {
            PathKind::Lan => "lan",
            PathKind::Upnp => "upnp",
            PathKind::Ipv6 => "ipv6",
            PathKind::Punched => "punched",
            PathKind::Predicted => "predicted",
            PathKind::Direct => "direct",
        }
    }
}

/// One side's candidates.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Candidates {
    pub lan: Vec<SocketAddr>,
    /// STUN-mapped addresses, in the order they answered.
    pub stun: Vec<SocketAddr>,
    pub upnp: Option<SocketAddr>,
    pub v6: Option<SocketAddr>,
    pub nat: MappingKind,
    pub step: Option<i32>,
}

/// An address a datagram may be sent to: a real port, not unspecified, multicast or broadcast.
pub fn sendable(a: SocketAddr) -> bool {
    a.port() != 0
        && match crate::net::norm_ip(a.ip()) {
            IpAddr::V4(v4) => !v4.is_unspecified() && !v4.is_multicast() && !v4.is_broadcast(),
            IpAddr::V6(v6) => !v6.is_unspecified() && !v6.is_multicast(),
        }
}

impl Candidates {
    /// Every address in punch order (LAN first, §2.4 "LAN shortcut"), without repeats.
    pub fn targets(&self) -> Vec<(SocketAddr, PathKind)> {
        let mut out: Vec<(SocketAddr, PathKind)> = Vec::new();
        let all = self
            .lan
            .iter()
            .map(|a| (*a, PathKind::Lan))
            .chain(self.upnp.map(|a| (a, PathKind::Upnp)))
            .chain(self.v6.map(|a| (a, PathKind::Ipv6)))
            .chain(self.stun.iter().map(|a| (*a, PathKind::Punched)));
        for (a, k) in all {
            let a = crate::stun::plain_endpoint(a);
            if !out.iter().any(|(o, _)| *o == a) {
                out.push((a, k));
            }
        }
        out
    }

    /// The predicted ports (§2.4): when the NAT is symmetric with a small step, the next 32
    /// ports after the last STUN-mapped one.
    pub fn predicted(&self) -> Vec<SocketAddr> {
        let (MappingKind::Symmetric, Some(step), Some(last)) =
            (self.nat, self.step, self.stun.last())
        else {
            return Vec::new();
        };
        if step == 0 || step.abs() > MAX_STEP {
            return Vec::new();
        }
        (1..=32)
            .filter_map(|k| {
                let p = i32::from(last.port()) + step * k;
                u16::try_from(p)
                    .ok()
                    .filter(|p| *p != 0)
                    .map(|p| SocketAddr::new(last.ip(), p))
            })
            .collect()
    }

    pub fn to_json(&self) -> Value {
        let list =
            |v: &[SocketAddr]| Value::from(v.iter().map(|a| a.to_string()).collect::<Vec<_>>());
        let mut m = Map::new();
        m.insert("v".into(), json!(1));
        m.insert("lan".into(), list(&self.lan));
        m.insert("stun".into(), list(&self.stun));
        if let Some(u) = self.upnp {
            m.insert("upnp".into(), json!(u.to_string()));
        }
        if let Some(v) = self.v6 {
            m.insert("v6".into(), json!(v.to_string()));
        }
        m.insert("nat".into(), json!(self.nat.label()));
        if let Some(s) = self.step {
            m.insert("step".into(), json!(s));
        }
        Value::Object(m)
    }

    /// The copy-paste token.
    pub fn encode(&self) -> String {
        let b64 = encode_base64(self.to_json().to_string().as_bytes());
        let url: String = b64
            .chars()
            .filter(|c| *c != '=')
            .map(|c| match c {
                '+' => '-',
                '/' => '_',
                c => c,
            })
            .collect();
        format!("{PREFIX}{url}")
    }

    /// A token read back; why not, when it is no token.
    pub fn decode(token: &str) -> Result<Candidates, &'static str> {
        let token = token.trim();
        if token.len() > MAX_TOKEN {
            return Err("token too long");
        }
        let Some(body) = token.strip_prefix(PREFIX) else {
            return Err("not a token (it starts with fi1.)");
        };
        if body
            .bytes()
            .any(|b| !(b.is_ascii_alphanumeric() || b == b'-' || b == b'_'))
        {
            return Err("token has characters that do not belong (copied in part?)");
        }
        let mut std: String = body
            .chars()
            .map(|c| match c {
                '-' => '+',
                '_' => '/',
                c => c,
            })
            .collect();
        while !std.len().is_multiple_of(4) {
            std.push('=');
        }
        let raw = decode_base64(&std).ok_or("token is cut or damaged")?;
        let v: Value = serde_json::from_slice(&raw).map_err(|_| "token is cut or damaged")?;
        let m = v.as_object().ok_or("token is cut or damaged")?;
        if m.get("v").and_then(Value::as_u64) != Some(1) {
            return Err("token from another version");
        }
        if m.keys()
            .any(|k| !["v", "lan", "stun", "upnp", "v6", "nat", "step"].contains(&k.as_str()))
        {
            return Err("token has unknown fields");
        }
        let addr = |v: &Value| -> Result<SocketAddr, &'static str> {
            v.as_str()
                .and_then(|s| s.parse::<SocketAddr>().ok())
                .filter(|a| sendable(*a))
                .ok_or("token holds an unusable address")
        };
        let list = |key: &str| -> Result<Vec<SocketAddr>, &'static str> {
            match m.get(key) {
                None => Ok(Vec::new()),
                Some(Value::Array(a)) if a.len() <= MAX_CANDIDATES => a.iter().map(addr).collect(),
                Some(_) => Err("token holds an unusable address list"),
            }
        };
        let one = |key: &str| -> Result<Option<SocketAddr>, &'static str> {
            m.get(key).map(addr).transpose()
        };
        let c = Candidates {
            lan: list("lan")?,
            stun: list("stun")?,
            upnp: one("upnp")?,
            v6: one("v6")?.filter(SocketAddr::is_ipv6),
            nat: match m.get("nat").and_then(Value::as_str) {
                Some("cone") => MappingKind::Cone,
                Some("symmetric") => MappingKind::Symmetric,
                Some("unknown") | None => MappingKind::Unknown,
                Some(_) => return Err("token names an unknown NAT kind"),
            },
            step: match m.get("step") {
                None => None,
                Some(s) => Some(
                    s.as_i64()
                        .and_then(|s| i32::try_from(s).ok())
                        .filter(|s| *s != 0 && s.abs() <= MAX_STEP)
                        .ok_or("token holds a bad port step")?,
                ),
            },
        };
        let count = c.lan.len()
            + c.stun.len()
            + usize::from(c.upnp.is_some())
            + usize::from(c.v6.is_some());
        if count == 0 {
            return Err("token holds no address");
        }
        if count > MAX_CANDIDATES {
            return Err("token holds too many addresses");
        }
        Ok(c)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a(s: &str) -> SocketAddr {
        s.parse().unwrap()
    }

    fn sample() -> Candidates {
        Candidates {
            lan: vec![a("192.168.1.20:50123")],
            stun: vec![a("203.0.113.7:50123"), a("203.0.113.7:50125")],
            upnp: Some(a("203.0.113.7:50123")),
            v6: Some(a("[2001:db8::20]:50123")),
            nat: MappingKind::Symmetric,
            step: Some(2),
        }
    }

    #[test]
    fn round_trip() {
        let c = sample();
        let t = c.encode();
        assert!(t.starts_with(PREFIX) && !t.contains('=') && !t.contains('+'));
        assert_eq!(Candidates::decode(&format!("  {t}\n")), Ok(c));
        let lan_only = Candidates {
            lan: vec![a("10.0.0.2:1")],
            ..Candidates::default()
        };
        assert_eq!(Candidates::decode(&lan_only.encode()), Ok(lan_only));
    }

    #[test]
    fn targets_and_prediction() {
        let c = sample();
        let t = c.targets();
        assert_eq!(t[0], (a("192.168.1.20:50123"), PathKind::Lan));
        assert_eq!(t[1], (a("203.0.113.7:50123"), PathKind::Upnp));
        assert_eq!(
            t.len(),
            4,
            "the STUN address equal to the mapping is not repeated"
        );
        let p = c.predicted();
        assert_eq!(p.len(), 32);
        assert_eq!(p[0], a("203.0.113.7:50127"));
        let cone = Candidates {
            nat: MappingKind::Cone,
            ..sample()
        };
        assert!(cone.predicted().is_empty());
    }

    #[test]
    fn bad_tokens_are_refused() {
        let good = sample().encode();
        let enc = |v: Value| {
            let b = encode_base64(v.to_string().as_bytes());
            format!(
                "{PREFIX}{}",
                b.trim_end_matches('=').replace('+', "-").replace('/', "_")
            )
        };
        let cases = [
            String::new(),
            "hello".into(),
            good[4..].to_string(),
            good[..good.len() - 7].to_string(),
            format!("{good}!"),
            format!("fi1.{}", "A".repeat(MAX_TOKEN)),
            enc(json!({"v": 2, "lan": ["10.0.0.2:5"]})),
            enc(json!({"v": 1})),
            enc(json!({"v": 1, "lan": ["10.0.0.2:0"]})),
            enc(json!({"v": 1, "lan": ["0.0.0.0:5"]})),
            enc(json!({"v": 1, "lan": ["224.0.0.1:5"]})),
            enc(json!({"v": 1, "lan": ["not an address"]})),
            enc(json!({"v": 1, "lan": "10.0.0.2:5"})),
            enc(json!({"v": 1, "lan": ["10.0.0.2:5"], "nat": "weird"})),
            enc(json!({"v": 1, "lan": ["10.0.0.2:5"], "step": 500})),
            enc(json!({"v": 1, "lan": ["10.0.0.2:5"], "code": "ABCD2345"})),
            enc(
                json!({"v": 1, "lan": (1..=9).map(|i| format!("10.0.0.{i}:5")).collect::<Vec<_>>()}),
            ),
            enc(json!([1, 2])),
        ];
        for t in cases {
            assert!(Candidates::decode(&t).is_err(), "accepted {t}");
        }
    }
}
