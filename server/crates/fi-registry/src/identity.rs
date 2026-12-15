//! Profiles whose account lives at an Identity Provider: a row per account (issuer, uid), found
//! again by it and never by its gamertag alone, which can pass to somebody else. Such a row has no
//! PIN: its credential is the account id, so what was signed in with it ends with the account.

use crate::name_key;
use crate::pin::StoredPin;
use crate::store::{Profile, RegisterError, Registry, StoreError};
use fi_protocol::registry as reg;
use rusqlite::{OptionalExtension, params};

/// What the `pin_hash` of an account's row holds. It is no hash: no PIN ever matches it.
fn credential(uid: &str) -> StoredPin {
    StoredPin {
        phc: format!("idp:{uid}"),
        pepper_id: 0,
    }
}

/// A player signed in with an account.
#[derive(Clone, Debug)]
pub struct AccountSignIn {
    /// Their profile here.
    pub profile: Profile,
    /// What presences and sessions are bound to.
    pub stored: StoredPin,
    /// Rows erased because the gamertag belongs to this account now: their game data goes too.
    pub erased: Vec<Profile>,
}

impl Registry {
    /// The profile of the account (`issuer`, `uid`) with the gamertag `name`, made now if it has
    /// none. Refuses like a registration: banned here, the name rule, a reserved name.
    pub fn account_sign_in(
        &mut self,
        issuer: &str,
        uid: &str,
        name: &str,
        ip_hash: &str,
        now: i64,
    ) -> Result<AccountSignIn, RegisterError> {
        if self.ip_banned(ip_hash)? {
            return Err(RegisterError::Banned);
        }
        let key = name_key(name);
        let stored = credential(uid);
        if self.account_key(issuer, uid)?.as_deref() == Some(key.as_str()) {
            let profile = self
                .profile(&key)?
                .ok_or(StoreError(rusqlite::Error::QueryReturnedNoRows))?;
            if profile.banned {
                return Err(RegisterError::Banned);
            }
            self.conn.execute(
                "UPDATE profile SET pin_hash = ?2, pepper_id = ?3, ip_hash = ?4, last_seen_ms = ?5
                 WHERE name_key = ?1",
                params![key, stored.phc, i64::from(stored.pepper_id), ip_hash, now],
            )?;
            return Ok(AccountSignIn {
                profile,
                stored,
                erased: Vec::new(),
            });
        }
        if let Some(rule) = reg::name_rule(name) {
            return Err(RegisterError::NameInvalid(rule));
        }
        if self.is_reserved(name) {
            return Err(RegisterError::Reserved);
        }
        let mut erased = Vec::new();
        let stale = [Some(key.clone()), self.account_key(issuer, uid)?];
        for old in stale.into_iter().flatten() {
            if let Some(row) = self.profile(&old)? {
                if row.banned && old != key {
                    return Err(RegisterError::Banned);
                }
                erased.extend(self.erase(row, None, now)?);
            }
        }
        let profile = self.register(name, &stored, ip_hash, now)?;
        self.conn.execute(
            "UPDATE profile SET issuer = ?2, uid = ?3 WHERE name_key = ?1",
            params![key, issuer, uid],
        )?;
        Ok(AccountSignIn {
            profile,
            stored,
            erased,
        })
    }

    /// Whether a session or presence made with `credential_of_row` is the account `uid`'s.
    pub fn is_account(credential_of_row: &str, uid: &str) -> bool {
        credential(uid).phc == credential_of_row
    }

    /// Whether the name's account lives at an Identity Provider, so it has no PIN here.
    pub fn has_account(&self, key: &str) -> Result<bool, StoreError> {
        Ok(self.conn.query_row(
            "SELECT EXISTS (SELECT 1 FROM profile WHERE name_key = ?1 AND uid IS NOT NULL)",
            [key],
            |r| r.get(0),
        )?)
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
            Self::insert_edge(&tx, key, other, now)?;
        }
        tx.commit()?;
        Ok(true)
    }
}
