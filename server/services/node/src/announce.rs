//! Listing this server in a Beholder directory (its API v2): a signed announce at the start, then
//! every 30 s, and a withdraw at the stop. Off unless the owner sets `beholder_url` and
//! `public_endpoint` in `server.toml`; nothing is sent anywhere before that.
//!
//! The key is `keys/beholder.key`, made when the listing is first turned on. It is the listing's
//! identity (launchers know the official server by its public half), so a backup keeps it.
//!
//! A 429 waits its `Retry-After` (60 s when absent, at most 300 s); any other answer or a network
//! failure keeps the cadence. The outcome is logged when it changes, never the key or a body.

use crate::data::Folder;
use crate::settings::ServerToml;
use ed25519_dalek::{Signer as _, SigningKey};
use std::sync::Arc;
use std::time::Duration;

/// The game id ForzaMP servers are listed under.
pub const GAME: &str = "forzamp";
/// Between two announces; a listing lives 90 s.
pub const EVERY: Duration = Duration::from_secs(30);
/// The highest capacity Beholder lists for [`GAME`].
pub const CAPACITY_MAX: u32 = 10_000;
/// One call ends within this.
const TIMEOUT: Duration = Duration::from_secs(10);
/// The withdraw at the stop: the server does not wait longer for a directory.
const WITHDRAW_TIMEOUT: Duration = Duration::from_secs(3);
const BODY_MAX: u64 = 16 * 1024;

/// The listing's settings (`beholder_url`, `public_endpoint`, `region`), checked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listing {
    /// Beholder's base URL, without a trailing `/`.
    pub beholder: String,
    /// `http(s)://host[:port]`: where launchers reach this server.
    pub endpoint: String,
    /// Up to 16 of `A-Z a-z 0-9 -`; may be empty.
    pub region: String,
    /// The Identity Provider whose accounts play here (`identity_url`).
    pub identity: Option<String>,
}

impl Listing {
    /// From `server.toml`. `Ok(None)`: not listed (no `beholder_url`). A bad value is refused at
    /// the start (exit 2), not by Beholder every 30 s.
    pub fn from_toml(toml: &ServerToml) -> Result<Option<Self>, String> {
        let Some(url) = toml.text("beholder_url") else {
            return Ok(None);
        };
        let beholder = url.trim().trim_end_matches('/').to_owned();
        if !base_url_ok(&beholder) {
            return Err("server.toml beholder_url: http:// or https:// and a host".into());
        }
        let endpoint = toml
            .text("public_endpoint")
            .ok_or("server.toml public_endpoint: needed with beholder_url (http(s)://host[:port])")?
            .trim()
            .to_owned();
        if !endpoint_ok(&endpoint) {
            return Err(
                "server.toml public_endpoint: http(s)://host[:port], a DNS name or a public IPv4 address, no path"
                    .into(),
            );
        }
        let region = toml.text("region").unwrap_or_default().to_owned();
        if !region_ok(&region) {
            return Err("server.toml region: up to 16 letters, digits or -".into());
        }
        let identity = toml.text("identity_url").map(str::to_owned);
        if identity.as_deref().is_some_and(|i| !endpoint_ok(i)) {
            return Err(
                "server.toml identity_url: a listed server names a public address, http(s)://host[:port]"
                    .into(),
            );
        }
        Ok(Some(Listing {
            beholder,
            endpoint,
            region,
            identity,
        }))
    }
}

fn base_url_ok(url: &str) -> bool {
    let rest = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"));
    rest.is_some_and(|r| {
        !r.is_empty()
            && !r.starts_with('/')
            && url.len() <= 200
            && !r
                .bytes()
                .any(|b| b"?#@\\ ".contains(&b) || b.is_ascii_control())
    })
}

fn region_ok(r: &str) -> bool {
    r.len() <= 16 && r.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

/// Beholder's own rule for a server's endpoint: no path, query or user info, and a dotted ASCII
/// DNS name or a public IPv4 address as the host.
pub fn endpoint_ok(e: &str) -> bool {
    let Some(rest) = e
        .strip_prefix("https://")
        .or_else(|| e.strip_prefix("http://"))
    else {
        return false;
    };
    if e.len() > 200
        || rest
            .bytes()
            .any(|b| b"/?#@\\ ".contains(&b) || b.is_ascii_control())
    {
        return false;
    }
    let (host, port) = match rest.rsplit_once(':') {
        Some((h, p)) => (h, Some(p)),
        None => (rest, None),
    };
    if let Some(p) = port
        && !(p.bytes().all(|b| b.is_ascii_digit()) && p.parse::<u16>().is_ok_and(|p| p > 0))
    {
        return false;
    }
    if let Ok(ip) = host.parse::<std::net::Ipv4Addr>() {
        return !(ip.is_private()
            || ip.is_loopback()
            || ip.is_link_local()
            || ip.is_unspecified()
            || ip.is_broadcast()
            || ip.is_documentation()
            || ip.octets()[0] == 0);
    }
    let labels: Vec<&str> = host.split('.').collect();
    labels.len() >= 2
        && host.len() <= 253
        && labels.iter().all(|l| {
            (1..=63).contains(&l.len())
                && !l.starts_with('-')
                && !l.ends_with('-')
                && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
        && !labels
            .last()
            .is_some_and(|l| l.bytes().all(|b| b.is_ascii_digit()))
}

/// What an announce says about the server right now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Facts {
    /// The server's name.
    pub name: String,
    /// Players seated.
    pub players: u32,
    /// Seats.
    pub capacity: u32,
    /// Players waiting for a seat.
    pub queued: u32,
    /// The games served.
    pub games: Vec<String>,
}

/// How an announce went.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// The listing is up for 90 s more.
    Listed,
    /// Too many requests: wait this long.
    Wait(Duration),
    /// Refused: the status and Beholder's error code.
    Refused(u16, String),
    /// No answer.
    Unreachable,
}

impl std::fmt::Display for Outcome {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Outcome::Listed => f.write_str("listed"),
            Outcome::Wait(_) => f.write_str("too many requests"),
            Outcome::Refused(status, code) => write!(f, "refused {status} {code}"),
            Outcome::Unreachable => f.write_str("no answer"),
        }
    }
}

/// The signed calls to one Beholder.
pub struct Announcer {
    listing: Listing,
    key: SigningKey,
    agent: ureq::Agent,
}

fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

impl Announcer {
    /// Reads `keys/beholder.key`, made now when it is absent.
    pub fn new(folder: &Folder, listing: Listing) -> Result<Self, String> {
        let path = folder.key("beholder.key");
        fi_lobby::config::ensure_key("keys/beholder.key", &path, None, true).map_err(|e| e.0)?;
        let text =
            std::fs::read_to_string(&path).map_err(|_| "keys/beholder.key cannot be read")?;
        let seed: [u8; 32] = fi_auth::b64::std_decode(text.trim())
            .and_then(|b| b.try_into().ok())
            .ok_or("keys/beholder.key is malformed")?;
        let agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .max_redirects(0)
            .timeout_global(Some(TIMEOUT))
            .timeout_connect(Some(Duration::from_secs(5)))
            .user_agent(format!("forzamp-server/{}", crate::VERSION))
            .build()
            .into();
        Ok(Announcer {
            listing,
            key: SigningKey::from_bytes(&seed),
            agent,
        })
    }

    /// The listing's public key (standard base64), what launchers know the server by.
    pub fn public_key(&self) -> String {
        fi_auth::b64::std_encode(self.key.verifying_key().as_bytes())
    }

    /// The announce's body: Beholder refuses unknown fields and a count over the capacity.
    pub fn announce_body(&self, facts: &Facts, issued_at: u64) -> Vec<u8> {
        let capacity = facts.capacity.min(CAPACITY_MAX);
        let mut body = serde_json::json!({
            "publicKey": self.public_key(),
            "issuedAt": issued_at,
            "name": facts.name,
            "region": self.listing.region,
            "version": crate::VERSION,
            "players": facts.players.min(capacity),
            "capacity": capacity,
            "meta": {"games": facts.games.join(","), "queued": facts.queued},
            "endpoint": self.listing.endpoint,
        });
        if let Some(identity) = &self.listing.identity {
            body["identity"] = identity.as_str().into();
        }
        body.to_string().into_bytes()
    }

    /// `Beholder-Signature` of `body` for `action`.
    pub fn signature(&self, action: &str, body: &[u8]) -> String {
        let mut message = format!("beholder-v2\n{action}\n{GAME}\n\n").into_bytes();
        message.extend_from_slice(body);
        fi_auth::b64::std_encode(&self.key.sign(&message).to_bytes())
    }

    fn post(&self, action: &str, body: &[u8], timeout: Duration) -> Outcome {
        let sent = self
            .agent
            .post(format!("{}/v2/{GAME}/{action}", self.listing.beholder))
            .config()
            .timeout_global(Some(timeout))
            .build()
            .header("Content-Type", "application/json")
            .header("Beholder-Signature", self.signature(action, body))
            .send(body);
        let Ok(mut answer) = sent else {
            return Outcome::Unreachable;
        };
        let status = answer.status().as_u16();
        if (200..300).contains(&status) {
            return Outcome::Listed;
        }
        if status == 429 {
            let secs = answer
                .headers()
                .get("retry-after")
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.trim().parse::<u64>().ok())
                .unwrap_or(60);
            return Outcome::Wait(Duration::from_secs(secs.clamp(1, 300)));
        }
        let code = answer
            .body_mut()
            .with_config()
            .limit(BODY_MAX)
            .read_to_vec()
            .ok()
            .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
            .and_then(|v| v["error"]["code"].as_str().map(str::to_owned))
            // Beholder's codes only: whatever else answers there does not write into our log.
            .filter(|c| c.len() <= 32 && c.bytes().all(|b| b.is_ascii_uppercase() || b == b'_'))
            .unwrap_or_default();
        Outcome::Refused(status, code)
    }

    /// One announce now (blocking).
    pub fn announce(&self, facts: &Facts) -> Outcome {
        self.post("announce", &self.announce_body(facts, unix_now()), TIMEOUT)
    }

    /// Takes the listing down (blocking); a failure only means it expires by itself.
    pub fn withdraw(&self) -> Outcome {
        let body = serde_json::json!({"publicKey": self.public_key(), "issuedAt": unix_now()})
            .to_string()
            .into_bytes();
        self.post("withdraw", &body, WITHDRAW_TIMEOUT)
    }

    /// Announces until the handle is aborted.
    pub fn spawn(
        self: Arc<Self>,
        facts: impl Fn() -> Facts + Send + 'static,
    ) -> tokio::task::JoinHandle<()> {
        tokio::spawn(async move {
            let mut last = None;
            loop {
                let (me, now) = (self.clone(), facts());
                let outcome = tokio::task::spawn_blocking(move || me.announce(&now))
                    .await
                    .unwrap_or(Outcome::Unreachable);
                let wait = match &outcome {
                    Outcome::Wait(d) => *d,
                    _ => EVERY,
                };
                if last.as_ref() != Some(&outcome) {
                    if outcome == Outcome::Listed {
                        tracing::info!("listed in the server directory");
                    } else {
                        tracing::warn!(outcome = %outcome, "not listed in the server directory");
                    }
                    last = Some(outcome);
                }
                tokio::time::sleep(wait).await;
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_server_is_listed_only_with_both_settings() {
        let of = |t: &str| Listing::from_toml(&ServerToml::parse(t).unwrap());
        assert_eq!(of(""), Ok(None));
        assert_eq!(of("public_endpoint = \"https://a.example\"\n"), Ok(None));
        assert!(of("beholder_url = \"https://b.example\"\n").is_err());
        let both =
            "beholder_url = \"https://b.example/\"\npublic_endpoint = \"https://a.example\"\n";
        assert_eq!(
            of(both),
            Ok(Some(Listing {
                beholder: "https://b.example".into(),
                endpoint: "https://a.example".into(),
                region: String::new(),
                identity: None,
            }))
        );
        assert!(of(&format!("{both}region = \"sa-east\"\n")).is_ok());
        assert!(of(&format!("{both}region = \"South America\"\n")).is_err());
        let named = of(&format!("{both}identity_url = \"https://id.example\"\n"));
        assert_eq!(
            named.unwrap().unwrap().identity.as_deref(),
            Some("https://id.example")
        );
        assert!(
            of(&format!(
                "{both}identity_url = \"http://192.168.1.5:7999\"\n"
            ))
            .is_err()
        );
        assert!(
            of("beholder_url = \"b.example\"\npublic_endpoint = \"https://a.example\"\n").is_err()
        );
    }

    #[test]
    fn endpoints_follow_the_directorys_rule() {
        for good in [
            "https://play.example.net",
            "http://play.example.net:8140",
            "http://8.8.8.8:8140",
        ] {
            assert!(endpoint_ok(good), "{good}");
        }
        for bad in [
            "play.example.net",
            "https://play.example.net/",
            "https://play.example.net:0",
            "https://play.example.net:70000",
            "https://localhost",
            "http://192.168.1.5:8140",
            "http://127.0.0.1:8140",
            "https://user@play.example.net",
            "https://",
        ] {
            assert!(!endpoint_ok(bad), "{bad}");
        }
    }
}
