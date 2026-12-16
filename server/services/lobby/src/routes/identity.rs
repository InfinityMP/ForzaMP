//! Players whose accounts live at an Identity Provider: their identity tokens are checked with its
//! keys, their friends read with their own token, and whoever it says may no longer play leaves.
//!
//! A token names the one server it is for by the address its player used, so that no server can use
//! it at another. This server takes a token for its public address ([`IdentitySettings::audiences`]
//! and the address its router gave it), and from its own network one for the address the connection
//! came in at: a private address names a different machine in every network.
//!
//! Tokens are kept in memory only, the last one per player, and never logged.

use super::App;
use crate::error::SeatError;
use crate::hub::EndReason;
use fi_identity::{Client, Error, Friend, TokenError, Verifier, batches, believable};
use fi_protocol::seat::SeatCode;
use fi_registry::{Profile, Registry, SignInError, name_key};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

/// Keys are fetched for an unknown one at most this often.
const KEYS_EVERY_MS: i64 = 30_000;
/// A player's friends are read at most this often.
const FRIENDS_EVERY_MS: i64 = 60_000;
/// And this often when they invite someone who is not among them.
const FRIENDS_AGAIN_MS: i64 = 10_000;
/// Between two passes of the seat check.
const CHECK_EVERY: Duration = Duration::from_secs(30);
/// Between two passes while the provider does not serve the check.
const CHECK_UNSUPPORTED_EVERY: Duration = Duration::from_secs(600);
/// Between two calls of one pass, within [`fi_identity::CHECKS_PER_MINUTE`].
const CHECK_CALL_GAP: Duration = Duration::from_millis(2_500);
/// What is known of a player who is not here is dropped after this long.
const FORGET_MS: i64 = 86_400_000;

/// The Identity Provider a server trusts; every address is `http(s)://host[:port]`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IdentitySettings {
    /// Its public address, the issuer of its tokens.
    pub issuer: String,
    /// Where this server calls it instead, when both run on one machine.
    pub internal: Option<String>,
    /// This server's public addresses, as players enter them.
    pub audiences: Vec<String>,
}

impl Default for IdentitySettings {
    /// The Infinity network's provider, and no public address.
    fn default() -> Self {
        Self {
            issuer: "https://id.anarqz.dev".into(),
            internal: None,
            audiences: Vec::new(),
        }
    }
}

/// How a request came in: who is limited and banned by it, and which own address it may name.
#[derive(Clone)]
pub(crate) struct Visit {
    /// The client's ip_hash.
    pub(crate) hash: String,
    /// The client's address (never logged).
    pub(crate) ip: IpAddr,
    /// The address the connection came in at.
    pub(crate) local: Option<SocketAddr>,
}

/// Whether `aud` is the address `at` (or `localhost` for a loopback one).
fn names(aud: &str, at: SocketAddr) -> bool {
    let Some(host) = aud.strip_prefix("http://") else {
        return false;
    };
    let at = SocketAddr::new(at.ip().to_canonical(), at.port());
    let host = if host.parse::<SocketAddr>().is_ok() || host.contains("]:") {
        host.to_owned()
    } else if host.ends_with(']') || !host.contains(':') {
        format!("{host}:80")
    } else {
        host.to_owned()
    };
    host == at.to_string() || (at.ip().is_loopback() && host == format!("localhost:{}", at.port()))
}

#[derive(Default)]
struct KnownKeys {
    verifier: Option<Verifier>,
    fetched_ms: Option<i64>,
}

#[derive(Default)]
struct Player {
    /// The last token, and this server's address in it.
    token: Option<(String, String)>,
    seen_ms: i64,
    friends_ms: Option<i64>,
    /// Their friends' gamertags by name key, those who never played here too.
    friends: HashMap<String, String>,
    /// Told gone at this instant (Unix seconds): only a token issued later is taken.
    gone_at: Option<u64>,
}

/// The provider and what it said so far.
pub(super) struct Identity {
    client: Arc<Client>,
    audiences: Vec<String>,
    /// The address the router gave this server's port.
    external: Mutex<Option<SocketAddr>>,
    keys: Mutex<KnownKeys>,
    /// One fetch of the keys at a time; the others wait for its answer.
    fetching: tokio::sync::Mutex<()>,
    players: Mutex<HashMap<String, Player>>,
}

/// The account a token names, and this server's address in it.
struct Account {
    uid: String,
    name: String,
    aud: String,
}

fn token_invalid(why: &str) -> SeatError {
    SeatError::new(SeatCode::TokenInvalid, why)
}

fn secs(ms: i64) -> u64 {
    u64::try_from(ms / 1000).unwrap_or(0)
}

/// A blocking call to the provider, off the request threads.
async fn call<T: Send + 'static>(
    client: &Arc<Client>,
    f: impl FnOnce(&Client) -> Result<T, Error> + Send + 'static,
) -> Result<T, Error> {
    let client = client.clone();
    tokio::task::spawn_blocking(move || f(&client))
        .await
        .unwrap_or(Err(Error::Unreachable))
}

impl Identity {
    pub(super) fn new(s: &IdentitySettings) -> Self {
        Self {
            client: Arc::new(Client::new(
                &s.issuer,
                s.internal.as_deref(),
                "forzamp-server",
            )),
            audiences: s.audiences.clone(),
            external: Mutex::default(),
            keys: Mutex::default(),
            fetching: tokio::sync::Mutex::default(),
            players: Mutex::default(),
        }
    }

    pub(super) fn issuer(&self) -> &str {
        self.client.issuer()
    }

    fn keys(&self) -> MutexGuard<'_, KnownKeys> {
        self.keys.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn players(&self) -> MutexGuard<'_, HashMap<String, Player>> {
        self.players.lock().unwrap_or_else(|p| p.into_inner())
    }

    async fn fetch_keys(&self, now: i64) {
        self.keys().fetched_ms = Some(now);
        match call(&self.client, Client::verifier).await {
            Ok(v) => self.keys().verifier = Some(v),
            Err(e) => tracing::warn!(error = %e, "the Identity Provider's keys were not read"),
        }
    }

    fn verify(&self, token: &str, now: i64) -> Result<fi_identity::Claims, TokenError> {
        match &self.keys().verifier {
            Some(v) => v.verify(token, None, secs(now)),
            None => Err(TokenError::UnknownKey),
        }
    }

    /// Whether `aud` is an address of this server's that `visit` may name.
    fn is_here(&self, aud: &str, visit: &Visit) -> bool {
        let external = *self.external.lock().unwrap_or_else(|p| p.into_inner());
        self.audiences.iter().any(|a| a == aud)
            || external.is_some_and(|at| names(aud, at))
            || (crate::config::is_private_source(visit.ip)
                && visit.local.is_some_and(|at| names(aud, at)))
    }

    /// The account of a token for this server.
    async fn check(&self, token: &str, visit: &Visit, now: i64) -> Result<Account, SeatError> {
        let mut read = self.verify(token, now);
        if read == Err(TokenError::UnknownKey) {
            let _turn = self.fetching.lock().await;
            read = self.verify(token, now);
            let due = self
                .keys()
                .fetched_ms
                .is_none_or(|at| now - at >= KEYS_EVERY_MS);
            if read == Err(TokenError::UnknownKey) && due {
                self.fetch_keys(now).await;
                read = self.verify(token, now);
            }
        }
        let claims = match read {
            Ok(c) => c,
            Err(TokenError::UnknownKey) if self.keys().verifier.is_none() => {
                let mut e = SeatError::new(
                    SeatCode::IdentityUnavailable,
                    "the server's Identity Provider can't be reached; try again",
                );
                e.retry_after = Some(5);
                return Err(e);
            }
            Err(e) => return Err(token_invalid(&e.to_string())),
        };
        if !self.is_here(&claims.aud, visit) {
            return Err(SeatError::new(
                SeatCode::AddressUnknown,
                "this server does not know the address you reached it at; its owner can set it as public_endpoint",
            ));
        }
        let gone_at = self
            .players()
            .get(&name_key(&claims.name))
            .and_then(|p| p.gone_at);
        if gone_at.is_some_and(|at| claims.iat <= at) {
            return Err(token_invalid("sign in again"));
        }
        let uid = claims
            .uid
            .ok_or_else(|| token_invalid("the identity token names no account"))?;
        if !fi_protocol::registry::account_name_ok(&claims.name) {
            return Err(token_invalid("the identity token names no gamertag"));
        }
        Ok(Account {
            uid,
            name: claims.name,
            aud: claims.aud,
        })
    }

    /// The gamertag of `key`'s friend `other`, as the provider last said.
    pub(super) fn friend_named(&self, key: &str, other: &str) -> Option<String> {
        self.players().get(key)?.friends.get(other).cloned()
    }

    /// Keeps `token` as the player's last; answers whether their friends are due to be read.
    fn keep(&self, key: &str, token: &str, aud: &str, now: i64) -> bool {
        let mut players = self.players();
        let p = players.entry(key.to_owned()).or_default();
        p.token = Some((token.to_owned(), aud.to_owned()));
        p.seen_ms = now;
        let due = p.friends_ms.is_none_or(|at| now - at >= FRIENDS_EVERY_MS);
        if due {
            p.friends_ms = Some(now);
        }
        due
    }
}

impl App {
    pub(super) fn identity(&self) -> &Identity {
        &self.0.identity
    }

    /// The address the router gave this server's port (UPnP), as it is now: players elsewhere
    /// reach the server at it.
    pub fn set_external(&self, at: Option<SocketAddr>) {
        *self
            .identity()
            .external
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = at;
    }

    /// The profile of the token's player, made at their first sign-in here, and the credential
    /// their presences and sessions are bound to.
    pub(super) async fn check_token(
        &self,
        token: &str,
        visit: &Visit,
    ) -> Result<(Profile, String), SeatError> {
        let identity = self.identity();
        let now = self.now();
        let account = identity.check(token, visit, now).await?;
        let signed_in = self
            .registry()
            .account_sign_in(
                identity.issuer(),
                &account.uid,
                &account.name,
                &visit.hash,
                now,
            )
            .map_err(|e| match e {
                SignInError::Banned => SeatError::new(SeatCode::Banned, "banned from this server"),
                SignInError::Store(e) => e.into(),
            })?;
        for old in signed_in.erased {
            self.hub().end_name(&old.key, EndReason::SignOut, now);
            identity.players().remove(&old.key);
            tracing::info!(name = %old.key, "a gamertag passed to another account: its old profile is erased");
            self.profile_erased(old.ids.iter().map(|g| g.xuid).collect())
                .await;
        }
        self.keep_token(
            &signed_in.profile.key,
            &signed_in.credential,
            token,
            &account.aud,
            now,
        );
        Ok((signed_in.profile, signed_in.credential))
    }

    /// A fresh token of the player whose session was made with `credential`.
    pub(super) async fn refresh_token(
        &self,
        key: &str,
        credential: &str,
        token: &str,
        visit: &Visit,
    ) -> Result<(), SeatError> {
        let now = self.now();
        let account = self.identity().check(token, visit, now).await?;
        if !Registry::is_account(credential, &account.uid) {
            return Err(token_invalid("the identity token is another player's"));
        }
        self.keep_token(key, credential, token, &account.aud, now);
        Ok(())
    }

    /// Erases what this server keeps of the token's player; `None` when it keeps nothing.
    pub(super) async fn erase_account(
        &self,
        name: &str,
        token: &str,
        visit: &Visit,
    ) -> Result<Option<Profile>, SeatError> {
        let now = self.now();
        let account = self.identity().check(token, visit, now).await?;
        let key = name_key(name);
        if name_key(&account.name) != key {
            return Err(token_invalid("the identity token is another player's"));
        }
        let mut registry = self.registry();
        match registry.credential(&key)? {
            Some(c) if Registry::is_account(&c, &account.uid) => {
                Ok(registry.self_delete(&key, &c, now)?)
            }
            _ => Ok(None),
        }
    }

    fn keep_token(&self, key: &str, credential: &str, token: &str, aud: &str, now: i64) {
        let identity = self.identity();
        if !identity.keep(key, token, aud, now) {
            return;
        }
        // Off the request: a slow provider delays no seat, and the friends polls see the change.
        let app = self.clone();
        let (key, credential, token) = (key.to_owned(), credential.to_owned(), token.to_owned());
        tokio::spawn(async move {
            if !app.read_friends(&key, &credential, token).await
                && let Some(p) = app.identity().players().get_mut(&key)
            {
                p.friends_ms = None;
            }
        });
    }

    async fn read_friends(&self, key: &str, credential: &str, token: String) -> bool {
        match call(&self.identity().client, move |c| c.friends(&token)).await {
            Ok(friends) => {
                self.friends_read(key, credential, friends);
                true
            }
            Err(e) => {
                tracing::warn!(name = %key, error = %e, "friends were not read at the Identity Provider");
                false
            }
        }
    }

    /// Reads the friends of `key` again, unless that was tried just now.
    pub(super) async fn friends_again(&self, key: &str) {
        let now = self.now();
        let credential = self.registry().credential(key).ok().flatten();
        let token = {
            let mut players = self.identity().players();
            players.get_mut(key).and_then(|p| {
                if p.friends_ms.is_some_and(|at| now - at < FRIENDS_AGAIN_MS) {
                    return None;
                }
                p.friends_ms = Some(now);
                p.token.as_ref().map(|(token, _)| token.clone())
            })
        };
        if let (Some(credential), Some(token)) = (credential, token) {
            self.read_friends(key, &credential, token).await;
        }
    }

    /// The friends of `key` are `friends`, says the provider. Those who never played here are kept
    /// in memory only, by name, so that they can be invited.
    pub fn friends_read(&self, key: &str, credential: &str, friends: Vec<Friend>) {
        let now = self.now();
        let uids: Vec<String> = friends.iter().map(|f| f.uid.clone()).collect();
        let changed = {
            let mut registry = self.registry();
            match registry.credential(key) {
                // The gamertag may have passed on meanwhile.
                Ok(Some(c)) if c == credential => {
                    if let Some(p) = self.identity().players().get_mut(key) {
                        p.friends = friends
                            .into_iter()
                            .filter(|f| fi_protocol::registry::account_name_ok(&f.name))
                            .map(|f| (name_key(&f.name), f.name))
                            .collect();
                    }
                    registry.set_account_friends(key, self.identity().issuer(), &uids, now)
                }
                Ok(_) => Ok(false),
                Err(e) => Err(e),
            }
        };
        match changed {
            Ok(true) => self.hub().bump(),
            Ok(false) => {}
            Err(e) => tracing::error!(error = %e, "registry store failed"),
        }
    }

    /// One pass of the seat check: asks the provider about every player here and ends those who
    /// may no longer play. Answers how many left; on an error nobody does.
    pub async fn check_players(&self) -> Result<usize, Error> {
        let identity = self.identity();
        let now = self.now();
        let here: HashSet<String> = self.holdings().into_iter().map(|h| h.key).collect();
        // One check names one address of this server, so the players go by the one in their tokens.
        let mut asked: BTreeMap<String, (Vec<String>, Vec<String>)> = BTreeMap::new();
        {
            let mut players = identity.players();
            players.retain(|k, p| here.contains(k) || now - p.seen_ms < FORGET_MS);
            for (k, p) in players.iter().filter(|(k, _)| here.contains(*k)) {
                if let Some((token, aud)) = &p.token {
                    let (keys, tokens) = asked.entry(aud.clone()).or_default();
                    keys.push(k.clone());
                    tokens.push(token.clone());
                }
            }
        }
        let players: usize = asked.values().map(|(keys, _)| keys.len()).sum();
        let mut gone: Vec<(String, String, String)> = Vec::new();
        let mut first = true;
        for (aud, (keys, tokens)) in asked {
            for range in batches(&tokens) {
                if !std::mem::take(&mut first) {
                    tokio::time::sleep(CHECK_CALL_GAP).await;
                }
                let start = range.start;
                let (aud, batch) = (aud.clone(), tokens[range].to_vec());
                let answer = call(&identity.client, move |c| c.seats_check(&aud, &batch)).await?;
                gone.extend(
                    answer
                        .gone
                        .into_iter()
                        .map(|(n, why)| (keys[start + n].clone(), tokens[start + n].clone(), why)),
                );
            }
        }
        if !believable(gone.len(), players) {
            tracing::warn!(
                gone = gone.len(),
                players,
                "the Identity Provider says too many players left at once: not believed"
            );
            return Ok(0);
        }
        let now = self.now();
        let mut ended = 0;
        for (key, token, why) in gone {
            let current = {
                let mut players = identity.players();
                match players.get_mut(&key) {
                    // A newer token than the one asked about says they play.
                    Some(p) if p.token.as_ref().is_some_and(|(t, _)| *t == token) => {
                        p.token = None;
                        p.gone_at = Some(secs(now));
                        true
                    }
                    _ => false,
                }
            };
            if current {
                self.end_name(&key, false);
                tracing::info!(name = %key, reason = %why, "a player may no longer play, says the Identity Provider");
                ended += 1;
            }
        }
        Ok(ended)
    }

    /// Reads the provider's keys, then runs [`Self::check_players`] every 30 s until dropped. The
    /// outcome is logged when it changes.
    pub async fn watch_players(self) {
        let identity = self.identity();
        {
            let _turn = identity.fetching.lock().await;
            identity.fetch_keys(self.now()).await;
        }
        let mut last = None;
        loop {
            tokio::time::sleep(if last == Some(Error::Unsupported) {
                CHECK_UNSUPPORTED_EVERY
            } else {
                CHECK_EVERY
            })
            .await;
            let failed = self.check_players().await.err();
            if failed != last {
                match &failed {
                    Some(e) => {
                        tracing::warn!(error = %e, "players were not checked at the Identity Provider: nobody leaves");
                    }
                    None => tracing::info!("players are checked at the Identity Provider again"),
                }
                last = failed;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::names;

    #[test]
    fn an_address_is_named_exactly() {
        let at = "192.168.1.20:8140".parse().unwrap();
        assert!(names("http://192.168.1.20:8140", at));
        for no in [
            "https://192.168.1.20:8140",
            "http://192.168.1.20",
            "http://192.168.1.2:8140",
            "http://192.168.1.20:81",
            "http://localhost:8140",
            "http://pc:8140",
        ] {
            assert!(!names(no, at), "{no}");
        }
        assert!(names(
            "http://192.168.1.20",
            "192.168.1.20:80".parse().unwrap()
        ));
        assert!(names(
            "http://localhost:8140",
            "127.0.0.1:8140".parse().unwrap()
        ));
        let mapped = "[::ffff:192.168.1.20]:8140".parse().unwrap();
        assert!(names("http://192.168.1.20:8140", mapped));
        let v6 = "[2001:db8::1]:8140".parse().unwrap();
        assert!(names("http://[2001:db8::1]:8140", v6));
        assert!(names(
            "http://[2001:db8::1]",
            "[2001:db8::1]:80".parse().unwrap()
        ));
    }
}
