//! Golden fixtures (OD-254 M2 S9): the expected values of the comparisons the tests once made
//! against production's fi-surfaces / fi-db builders, recorded from them once (with synthetic
//! inputs only) at monorepo e69c540c / fork 7f20930, the last commits where those crates exist,
//! and kept in `fixtures/golden.txt`. A line is `<test thread>|<site>#<n>` TAB value: a JSON string
//! (the Debug text of the value) or lower-case hex (reply bytes). Sites run in a fixed order, so
//! the n-th use of a site in a test finds its n-th line.
use fi_xtsw::{Schema, decode_results, encode_results, ok_envelope, parse_envelope};
use serde_json::Value as Json;
use std::collections::HashMap;
use std::sync::Mutex;

static SEEN: Mutex<Option<HashMap<String, usize>>> = Mutex::new(None);

fn key_of(name: &str) -> String {
    let t = std::thread::current();
    let who = t.name().unwrap_or("?").to_owned();
    let mut g = SEEN.lock().unwrap();
    let k = g
        .get_or_insert_with(HashMap::new)
        .entry(format!("{who}|{name}"))
        .or_insert(0);
    let out = format!("{who}|{name}#{k}");
    *k += 1;
    out
}

const FIXTURE: &str = include_str!("../fixtures/golden.txt");

fn lookup(name: &str) -> &'static str {
    static INDEX: std::sync::OnceLock<HashMap<&'static str, &'static str>> =
        std::sync::OnceLock::new();
    let key = key_of(name);
    let index = INDEX.get_or_init(|| FIXTURE.lines().filter_map(|l| l.split_once('\t')).collect());
    index
        .get(key.as_str())
        .copied()
        .unwrap_or_else(|| panic!("no golden value {key}"))
}

/// The recorded Debug text of production's value at this site.
pub fn fxd(name: &str) -> String {
    serde_json::from_str(lookup(name)).unwrap()
}

/// The recorded JSON value of production's side at this site.
pub fn fxj(name: &str) -> Json {
    serde_json::from_str(&fxd(name)).unwrap()
}

/// The recorded reply bytes of production's builder at this site.
pub fn fxb(name: &str) -> Vec<u8> {
    let h = lookup(name);
    (0..h.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&h[i..i + 2], 16).unwrap())
        .collect()
}

/// A recorded reply with the one instant it carried (`from`, a game-time string of the recording
/// run) replaced by `to` (this run's), re-encoded: replies that embed the store's clock.
pub fn retimed(bytes: &[u8], key: &str, method: &str, from: &str, to: &str) -> Vec<u8> {
    fn swap(v: &mut Json, from: &str, to: &str) {
        match v {
            Json::String(s) if s == from => *s = to.to_owned(),
            Json::Array(a) => a.iter_mut().for_each(|x| swap(x, from, to)),
            Json::Object(o) => o.values_mut().for_each(|x| swap(x, from, to)),
            _ => {}
        }
    }
    let Ok(fi_xtsw::Envelope::Ok { results }) = parse_envelope(bytes) else {
        panic!("recorded reply is not an ok envelope")
    };
    let mut json = decode_results(Schema::fh2(), key, method, results)
        .unwrap()
        .into_json();
    swap(&mut json, from, to);
    ok_envelope(&encode_results(Schema::fh2(), key, method, &json).unwrap())
}

/// As [`retimed`] for numbers: every JSON number equal to a `from` becomes its `to` (FILETIMEs).
pub fn retimed_numbers(bytes: &[u8], key: &str, method: &str, pairs: &[(i64, i64)]) -> Vec<u8> {
    fn swap(v: &mut Json, pairs: &[(i64, i64)]) {
        match v {
            Json::Number(n) => {
                if let Some(i) = n.as_i64()
                    && let Some((_, to)) = pairs.iter().find(|(from, _)| *from == i)
                {
                    *v = Json::from(*to);
                }
            }
            Json::Array(a) => a.iter_mut().for_each(|x| swap(x, pairs)),
            Json::Object(o) => o.values_mut().for_each(|x| swap(x, pairs)),
            _ => {}
        }
    }
    let Ok(fi_xtsw::Envelope::Ok { results }) = parse_envelope(bytes) else {
        panic!("not an ok envelope")
    };
    let mut json = decode_results(Schema::fh2(), key, method, results)
        .unwrap()
        .into_json();
    swap(&mut json, pairs);
    ok_envelope(&encode_results(Schema::fh2(), key, method, &json).unwrap())
}
