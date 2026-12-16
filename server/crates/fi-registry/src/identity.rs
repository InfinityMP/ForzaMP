//! The accounts live at an Identity Provider: one row per account (issuer, uid), found again by it
//! and never by its gamertag alone, which can pass to somebody else. What presences and sessions are
//! bound to is the account id, so whatever was signed in with it ends with the account.

use crate::name_key;
use crate::store::{Profile, Registry, SignInError, StoreError};
use rusqlite::{OptionalExtension, params};

/// What the presences and sessions of the account `uid` are bound to.
fn credential(uid: &str) -> String {
    format!("idp:{uid}")
}

/// A player signed in with an account.
#[derive(Clone, Debug)]
pub struct AccountSignIn {
    /// Their profile here.
    pub profile: Profile,
    /// What presences and sessions are bound to.
    pub credential: String,
    /// Rows erased because the gamertag belongs to this account now: their game data goes too.
    pub erased: Vec<Profile>,
}

impl Registry {
    /// The profile of the account (`issuer`, `uid`) with the gamertag `name`, made now if it has
    /// none. The gamertag is the provider's and taken as it is. Refuses who is banned here.
    pub fn account_sign_in(
        &mut self,
        issuer: &str,
        uid: &str,
        name: &str,
        ip_hash: &str,
        now: i64,
    ) -> Result<AccountSignIn, SignInError> {
        if self.ip_banned(ip_hash)? {
            return Err(SignInError::Banned);
        }
        let key = name_key(name);
        let credential = credential(uid);
        if self.account_key(issuer, uid)?.as_deref() == Some(key.as_str()) {
            let mut profile = self
                .profile(&key)?
                .ok_or(StoreError(rusqlite::Error::QueryReturnedNoRows))?;
            if profile.banned {
                return Err(SignInError::Banned);
            }
            self.conn.execute(
                "UPDATE profile SET gamertag = ?2, ip_hash = ?3, last_seen_ms = ?4 WHERE name_key = ?1",
                params![key, name, ip_hash, now],
            )?;
            name.clone_into(&mut profile.gamertag);
            return Ok(AccountSignIn {
                profile,
                credential,
                erased: Vec::new(),
            });
        }
        let mut erased = Vec::new();
        let stale = [Some(key.clone()), self.account_key(issuer, uid)?];
        for old in stale.into_iter().flatten() {
            if let Some(row) = self.profile(&old)? {
                if row.banned && old != key {
                    return Err(SignInError::Banned);
                }
                erased.extend(self.erase(row, None, now)?);
            }
        }
        let profile = self.insert_profile(name, (issuer, uid), &credential, ip_hash, now)?;
        Ok(AccountSignIn {
            profile,
            credential,
            erased,
        })
    }

    /// Whether a session or presence made with `credential_of_row` is the account `uid`'s.
    pub fn is_account(credential_of_row: &str, uid: &str) -> bool {
        credential(uid) == credential_of_row
    }

    /// The key of the account's profile here.
    fn account_key(&self, issuer: &str, uid: &str) -> Result<Option<String>, StoreError> {
        Ok(self
            .conn
            .query_row(
                "SELECT name_key FROM profile WHERE issuer = ?1 AND uid = ?2",
                params![issuer, uid],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// Makes the friendships of `key` those of `uids` (its friends at `issuer`) that have a
    /// profile here. Answers whether any changed.
    pub fn set_account_friends(
        &mut self,
        key: &str,
        issuer: &str,
        uids: &[String],
        now: i64,
    ) -> Result<bool, StoreError> {
        if self.profile(key)?.is_none() {
            return Ok(false);
        }
        let mut wanted = std::collections::BTreeSet::new();
        for uid in uids {
            wanted.extend(self.account_key(issuer, uid)?.filter(|k| k != key));
        }
        let current: std::collections::BTreeSet<String> =
            self.friend_keys(key)?.into_iter().collect();
        if current == wanted {
            return Ok(false);
        }
        let tx = self.conn.transaction()?;
        for other in current.difference(&wanted) {
            let (lo, hi) = Self::ordered(key, other);
            tx.execute(
                "DELETE FROM friend_edge WHERE lo = ?1 AND hi = ?2",
                params![lo, hi],
            )?;
        }
        for other in wanted.difference(&current) {
            let (lo, hi) = Self::ordered(key, other);
            tx.execute(
                "INSERT INTO friend_edge (lo, hi, since_ms) VALUES (?1, ?2, ?3) ON CONFLICT DO NOTHING",
                params![lo, hi, now],
            )?;
        }
        tx.commit()?;
        Ok(true)
    }
}
