//! Players signed in with a synthetic account each.
#![allow(dead_code)]

use fi_registry::{Profile, Registry};

pub const T0: i64 = 1_795_000_000_000;
pub const ISSUER: &str = "https://id.example.net";

/// The account id of `name`.
pub fn uid(name: &str) -> String {
    format!("u-{}", name.to_ascii_lowercase())
}

pub fn sign_in(r: &mut Registry, name: &str, ip_hash: &str, at: i64) -> Profile {
    r.account_sign_in(ISSUER, &uid(name), name, ip_hash, at)
        .unwrap()
        .profile
}

pub fn reg_with(names: &[&str]) -> Registry {
    let mut r = Registry::open_in_memory().unwrap();
    for n in names {
        sign_in(&mut r, n, "ip-a", T0);
    }
    r
}

pub fn credential(r: &Registry, key: &str) -> String {
    r.credential(key).unwrap().unwrap()
}
