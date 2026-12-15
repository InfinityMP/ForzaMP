//! A server's calls to the Identity Provider it trusts (`/identity/v1`): one gamertag and one
//! friends list for every game of a network.
//!
//! - [`Client::keys`]: the keys identity tokens are signed with. A server checks a token with them
//!   and never asks the provider while a player takes a seat.
//! - [`Client::friends`]: a player's friends, read with that player's own token.
//! - [`Client::seats_check`]: which seated players may no longer play. A failed call says nothing
//!   about anybody: the caller ends no seat on an [`Error`].
//!
//! The calls block; run them off the request threads. Errors never carry a token or a body.

pub use identity_token::{Claims, TokenError, Verifier};
use serde::Deserialize;
use std::ops::Range;
use std::time::Duration;

/// The path every route is under.
const PREFIX: &str = "/identity/v1";
/// One call ends within this.
const TIMEOUT: Duration = Duration::from_secs(10);
/// The largest answer read.
const ANSWER_MAX: u64 = 256 * 1024;
/// The most tokens one seat check takes.
pub const CHECK_TOKENS_MAX: usize = 32;
/// The most token bytes put in one seat check: the provider reads 16 KiB, its JSON included.
pub const CHECK_BYTES_MAX: usize = 12 * 1024;
/// Seat checks an address may make per minute. A full server needs more than that for one pass
/// every 30 s, so its passes are spread out.
pub const CHECKS_PER_MINUTE: usize = 30;
/// Up to this many players are always believed gone at once.
const GONE_ALWAYS_BELIEVED: usize = 5;

/// `http(s)://host[:port]` as the provider compares it, byte for byte: no path, query, user info
/// or trailing `/`. A LAN address is fine.
pub fn origin_ok(url: &str) -> bool {
    let Some(rest) = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
    else {
        return false;
    };
    url.len() <= 200
        && !rest.is_empty()
        && !rest.starts_with(':')
        && rest
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-.:[]".contains(&b))
}

/// Why a call gave no answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// No connection, or not in time.
    Unreachable,
    /// The route is not there (404 or 405): an older provider.
    Unsupported,
    /// Any other refusal: its status.
    Refused(u16),
    /// Not the answer this route gives.
    Malformed,
    /// The address answers for another provider than the one configured.
    WrongIssuer,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Unreachable => f.write_str("no answer"),
            Error::Unsupported => f.write_str("the route is not served"),
            Error::Refused(status) => write!(f, "refused {status}"),
            Error::Malformed => f.write_str("an answer this server does not understand"),
            Error::WrongIssuer => f.write_str("another Identity Provider answers there"),
        }
    }
}

impl std::error::Error for Error {}

/// A key identity tokens are signed with.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Key {
    /// The id a token names it by.
    pub kid: String,
    /// The Ed25519 public key (base64url, no padding).
    pub public_key: String,
}

/// A friend's account.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Friend {
    /// The gamertag.
    pub name: String,
    /// The account id: it never passes to someone else, while a gamertag may.
    pub uid: String,
}

/// What a seat check says, by index in the tokens sent.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Checked {
    /// Players who may no longer play, and the provider's reason (`BANNED`, `DISCORD_REQUIRED`…).
    pub gone: Vec<(usize, String)>,
    /// Tokens the provider could not read: nothing is known about those players.
    pub unread: Vec<usize>,
}

#[derive(Deserialize)]
struct KeysAnswer {
    issuer: String,
    keys: Vec<Key>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FriendsAnswer {
    friend_accounts: Vec<Friend>,
}

#[derive(Deserialize)]
struct Gone {
    index: usize,
    #[serde(default)]
    reason: String,
}

#[derive(Deserialize)]
struct CheckAnswer {
    gone: Vec<Gone>,
    #[serde(default)]
    unread: Vec<usize>,
}

/// The Identity Provider a server trusts.
#[derive(Debug)]
pub struct Client {
    issuer: String,
    base: String,
    audience: String,
    agent: ureq::Agent,
}

impl Client {
    /// `issuer`: the provider's public address, which its tokens name. `internal`: where this
    /// server calls it instead, when both run on one machine. `audience`: this server's own
    /// public address, which every token for it names. Each must pass [`origin_ok`].
    pub fn new(issuer: &str, internal: Option<&str>, audience: &str, user_agent: &str) -> Self {
        Client {
            issuer: issuer.to_owned(),
            base: internal.unwrap_or(issuer).to_owned(),
            audience: audience.to_owned(),
            agent: ureq::Agent::config_builder()
                .http_status_as_error(false)
                .max_redirects(0)
                .timeout_global(Some(TIMEOUT))
                .timeout_connect(Some(Duration::from_secs(5)))
                .user_agent(user_agent)
                .build()
                .into(),
        }
    }

    /// The provider's public address.
    pub fn issuer(&self) -> &str {
        &self.issuer
    }

    /// This server's address in its players' tokens.
    pub fn audience(&self) -> &str {
        &self.audience
    }

    fn url(&self, route: &str) -> String {
        format!("{}{PREFIX}{route}", self.base)
    }

    /// The keys now. Keys of another issuer are refused: they would let it sign this one's players.
    pub fn keys(&self) -> Result<Vec<Key>, Error> {
        let answer: KeysAnswer = read(self.agent.get(self.url("/keys")).call())?;
        if answer.issuer != self.issuer {
            return Err(Error::WrongIssuer);
        }
        if answer.keys.is_empty() {
            return Err(Error::Malformed);
        }
        Ok(answer.keys)
    }

    /// A verifier that knows the keys now.
    pub fn verifier(&self) -> Result<Verifier, Error> {
        let mut verifier = Verifier::new(&self.issuer);
        for key in self.keys()? {
            verifier
                .add(&key.kid, &key.public_key)
                .map_err(|_| Error::Malformed)?;
        }
        Ok(verifier)
    }

    /// The friends of `token`'s player.
    pub fn friends(&self, token: &str) -> Result<Vec<Friend>, Error> {
        let sent = self
            .agent
            .get(self.url("/friends/names"))
            .header("Authorization", format!("Bearer {token}"))
            .call();
        read::<FriendsAnswer>(sent).map(|a| a.friend_accounts)
    }

    /// Which of these tokens' players may no longer play: one of the [`batches`].
    pub fn seats_check(&self, tokens: &[String]) -> Result<Checked, Error> {
        let body = serde_json::json!({"aud": self.audience, "tokens": tokens}).to_string();
        let sent = self
            .agent
            .post(self.url("/seats/check"))
            .header("Content-Type", "application/json")
            .send(body.as_bytes());
        let answer: CheckAnswer = read(sent)?;
        // An index past the tokens sent is no answer to this question: nothing of it is believed.
        if answer.gone.iter().any(|g| g.index >= tokens.len()) {
            return Err(Error::Malformed);
        }
        Ok(Checked {
            gone: answer
                .gone
                .into_iter()
                .map(|g| (g.index, code(g.reason)))
                .collect(),
            unread: answer.unread,
        })
    }
}

/// The provider's codes only: whatever else answers there does not write into our log.
fn code(reason: String) -> String {
    let ok = (1..=32).contains(&reason.len())
        && reason.bytes().all(|b| b.is_ascii_uppercase() || b == b'_');
    if ok { reason } else { "GONE".to_owned() }
}

fn read<T: serde::de::DeserializeOwned>(
    sent: Result<ureq::http::Response<ureq::Body>, ureq::Error>,
) -> Result<T, Error> {
    let mut answer = sent.map_err(|_| Error::Unreachable)?;
    match answer.status().as_u16() {
        200 => {}
        404 | 405 => return Err(Error::Unsupported),
        status => return Err(Error::Refused(status)),
    }
    let bytes = answer
        .body_mut()
        .with_config()
        .limit(ANSWER_MAX)
        .read_to_vec()
        .map_err(|_| Error::Unreachable)?;
    serde_json::from_slice(&bytes).map_err(|_| Error::Malformed)
}

/// Consecutive runs of `tokens` that each fit one seat check.
pub fn batches(tokens: &[String]) -> Vec<Range<usize>> {
    let (mut out, mut start, mut bytes) = (Vec::new(), 0, 0);
    for (i, token) in tokens.iter().enumerate() {
        // Its quotes and comma.
        let size = token.len() + 3;
        if i > start && (i - start == CHECK_TOKENS_MAX || bytes + size > CHECK_BYTES_MAX) {
            out.push(start..i);
            (start, bytes) = (i, 0);
        }
        bytes += size;
    }
    if start < tokens.len() {
        out.push(start..tokens.len());
    }
    out
}

/// Whether `gone` of `seated` players leaving at once is believed. More than half of a server at
/// the same moment is a fault at the provider, not a wave of bans, and ends nobody's seat.
pub fn believable(gone: usize, seated: usize) -> bool {
    gone <= GONE_ALWAYS_BELIEVED || gone * 2 <= seated
}
