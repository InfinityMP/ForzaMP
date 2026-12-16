//! Players whose accounts live at an Identity Provider: their identity tokens are checked with its
//! keys, their friends read with their own token, and whoever it says may no longer play leaves.
//! A server without [`IdentitySettings`] keeps its own accounts and uses nothing of this.
//!
//! Tokens are kept in memory only, the last one per player, and never logged.

use super::App;
use super::seat::register_refusal;
use crate::error::SeatError;
use crate::hub::EndReason;
use fi_identity::{Client, Error, TokenError, Verifier, batches, believable};
use fi_protocol::seat::SeatCode;
use fi_registry::{Profile, Registry, name_key, pin::StoredPin};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

/// Keys are fetched for an unknown one at most this often.
const KEYS_EVERY_MS: i64 = 30_000;
/// A player's friends are read at most this often.
const FRIENDS_EVERY_MS: i64 = 60_000;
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
    /// This server's public address, which its players' tokens name.
    pub audience: String,
}

#[derive(Default)]
struct KnownKeys {
    verifier: Option<Verifier>,
    fetched_ms: Option<i64>,
}

#[derive(Default)]
struct Player {
    token: Option<String>,
    seen_ms: i64,
    friends_ms: Option<i64>,
    /// Told gone at this instant (Unix seconds): only a token issued later is taken.
    gone_at: Option<u64>,
}

/// The provider and what it said so far.
pub(super) struct Identity {
    client: Arc<Client>,
    keys: Mutex<KnownKeys>,
    /// One fetch of the keys at a time; the others wait for its answer.
    fetching: tokio::sync::Mutex<()>,
    players: Mutex<HashMap<String, Player>>,
}

/// The account a token names.
struct Account {
    uid: String,
    name: String,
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
                &s.audience,
                "forzamp-server",
            )),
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
            Some(v) => v.verify(token, Some(self.client.audience()), secs(now)),
            None => Err(TokenError::UnknownKey),
        }
    }

    /// The account of a token for this server.
    async fn check(&self, token: &str, now: i64) -> Result<Account, SeatError> {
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
        })
    }

    /// Keeps `token` as the player's last; answers whether their friends are due to be read.
    fn keep(&self, key: &str, token: &str, now: i64) -> bool {
        let mut players = self.players();
        let p = players.entry(key.to_owned()).or_default();
        p.token = Some(token.to_owned());
        p.seen_ms = now;
        let due = p.friends_ms.is_none_or(|at| now - at >= FRIENDS_EVERY_MS);
        if due {
            p.friends_ms = Some(now);
        }
        due
    }
}

impl App {
    pub(super) fn identity(&self) -> Option<&Identity> {
        self.0.identity.as_ref()
    }

    /// 400 `IDENTITY_REMOTE` when the accounts are not this server's to change.
    pub(super) fn own_accounts(&self) -> Result<(), SeatError> {
        match self.identity() {
            None => Ok(()),
            Some(_) => Err(SeatError::new(
                SeatCode::IdentityRemote,
                "this server's players sign in at its Identity Provider",
            )),
        }
    }

    fn provider(&self) -> Result<&Identity, SeatError> {
        self.identity().ok_or_else(|| {
            SeatError::new(
                SeatCode::IdentityLocal,
                "this server keeps its own accounts: sign in with name and PIN",
            )
        })
    }

    /// The profile of the token's player, made at their first sign-in here, and the credential
    /// their presences and sessions are bound to.
    pub(super) async fn check_token(
        &self,
        token: &str,
        ip: &str,
    ) -> Result<(Profile, StoredPin), SeatError> {
        let identity = self.provider()?;
        let now = self.now();
        let account = identity.check(token, now).await?;
        let signed_in = self
            .registry()
            .account_sign_in(identity.issuer(), &account.uid, &account.name, ip, now)
            .map_err(register_refusal)?;
        for old in signed_in.erased {
            self.hub().end_name(&old.key, EndReason::SignOut, now);
            tracing::info!(name = %old.key, "a gamertag passed to another account: its old profile is erased");
            self.profile_erased(old.ids.iter().map(|g| g.xuid).collect())
                .await;
        }
        self.keep_token(&signed_in.profile.key, &signed_in.stored.phc, token, now);
        Ok((signed_in.profile, signed_in.stored))
    }

    /// A fresh token of the player whose session was made with `credential`.
    pub(super) async fn refresh_token(
        &self,
        key: &str,
        credential: &str,
        token: &str,
    ) -> Result<(), SeatError> {
        let now = self.now();
        let account = self.provider()?.check(token, now).await?;
        if !Registry::is_account(credential, &account.uid) {
            return Err(token_invalid("the identity token is another player's"));
        }
        self.keep_token(key, credential, token, now);
        Ok(())
    }

    /// Erases what this server keeps of the token's player; `None` when it keeps nothing.
    pub(super) async fn erase_account(
        &self,
        name: &str,
        token: &str,
    ) -> Result<Option<Profile>, SeatError> {
        let now = self.now();
        let account = self.provider()?.check(token, now).await?;
        let key = name_key(name);
        if name_key(&account.name) != key {
            return Err(token_invalid("the identity token is another player's"));
        }
        let mut registry = self.registry();
        match registry.pin_hash(&key)? {
            Some(c) if Registry::is_account(&c, &account.uid) => {
                Ok(registry.self_delete(&key, &c, now)?)
            }
            _ => Ok(None),
        }
    }

    fn keep_token(&self, key: &str, credential: &str, token: &str, now: i64) {
        let Some(identity) = self.identity() else {
            return;
        };
        if !identity.keep(key, token, now) {
            return;
        }
        // Off the request: a slow provider delays no seat, and the friends polls see the change.
        let (app, client) = (self.clone(), identity.client.clone());
        let (key, credential, token) = (key.to_owned(), credential.to_owned(), token.to_owned());
        tokio::spawn(async move {
            match call(&client, move |c| c.friends(&token)).await {
                Ok(friends) => {
                    let uids: Vec<String> = friends.into_iter().map(|f| f.uid).collect();
                    app.friends_read(client.issuer(), &key, &credential, &uids);
                }
                Err(e) => {
                    tracing::warn!(name = %key, error = %e, "friends were not read at the Identity Provider");
                    if let Some(identity) = app.identity()
                        && let Some(p) = identity.players().get_mut(&key)
                    {
                        p.friends_ms = None;
                    }
                }
            }
        });
    }

    fn friends_read(&self, issuer: &str, key: &str, credential: &str, uids: &[String]) {
        let now = self.now();
        let changed = {
            let mut registry = self.registry();
            match registry.pin_hash(key) {
                // The gamertag may have passed on meanwhile.
                Ok(Some(c)) if c == credential => {
                    registry.set_account_friends(key, issuer, uids, now)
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
        let Some(identity) = self.identity() else {
            return Ok(0);
        };
        let now = self.now();
        let here: HashSet<String> = self.holdings().into_iter().map(|h| h.key).collect();
        let (keys, tokens): (Vec<String>, Vec<String>) = {
            let mut players = identity.players();
            players.retain(|k, p| here.contains(k) || now - p.seen_ms < FORGET_MS);
            players
                .iter()
                .filter(|(k, _)| here.contains(*k))
                .filter_map(|(k, p)| Some((k.clone(), p.token.clone()?)))
                .unzip()
        };
        let mut gone: Vec<(usize, String)> = Vec::new();
        for (n, range) in batches(&tokens).into_iter().enumerate() {
            if n > 0 {
                tokio::time::sleep(CHECK_CALL_GAP).await;
            }
            let start = range.start;
            let asked = tokens[range].to_vec();
            let answer = call(&identity.client, move |c| c.seats_check(&asked)).await?;
            gone.extend(answer.gone.into_iter().map(|(i, why)| (start + i, why)));
        }
        if !believable(gone.len(), tokens.len()) {
            tracing::warn!(
                gone = gone.len(),
                players = tokens.len(),
                "the Identity Provider says too many players left at once: not believed"
            );
            return Ok(0);
        }
        let now = self.now();
        let mut ended = 0;
        for (i, why) in gone {
            let current = {
                let mut players = identity.players();
                match players.get_mut(&keys[i]) {
                    // A newer token than the one asked about says they play.
                    Some(p) if p.token.as_ref() == Some(&tokens[i]) => {
                        p.token = None;
                        p.gone_at = Some(secs(now));
                        true
                    }
                    _ => false,
                }
            };
            if current {
                self.end_name(&keys[i], false);
                tracing::info!(name = %keys[i], reason = %why, "a player may no longer play, says the Identity Provider");
                ended += 1;
            }
        }
        Ok(ended)
    }

    /// Reads the provider's keys, then runs [`Self::check_players`] every 30 s until dropped. The
    /// outcome is logged when it changes.
    pub async fn watch_players(self) {
        let Some(identity) = self.identity() else {
            return;
        };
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
