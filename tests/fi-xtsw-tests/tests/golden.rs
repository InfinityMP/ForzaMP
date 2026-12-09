//! Golden round-trips over traffic the Beta server recorded (`server/captures/*.jsonl`). Opt-in:
//! the captures hold real player identities, so they never enter the repository; the test reads
//! them at run time from `FI_FH2_CAPTURES_DIR` and prints only counts and error strings (paths,
//! offsets, lengths), never values:
//!
//! `FI_FH2_CAPTURES_DIR=<dir> cargo test -p fi-xtsw-tests --test golden -- --ignored --nocapture`
//!
//! For every record with a Forza class and method: the request body decodes as the method's
//! `_Parameters` and re-encodes to the same bytes, from the typed value and from its JSON; a
//! `bin/xtsw` reply parses, its `_Results` (or error) decode and the re-encoded envelope equals the
//! recorded body.

use std::collections::BTreeMap;
use std::path::PathBuf;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use fi_xtsw::{
    Envelope, Schema, XtswError, decode_params, decode_results, encode_params, encode_results,
    error_envelope, ok_envelope, parse_envelope,
};
use serde_json::Value as Json;

const NEEDS: &str =
    "set FI_FH2_CAPTURES_DIR to a directory of Beta capture .jsonl files (outside the repository)";

#[derive(Default)]
struct Tally {
    req_ok: usize,
    req_json_ok: usize,
    req_unsupported: usize,
    req_beta_json: usize,
    req_bytes: usize,
    resp_ok: usize,
    resp_json_ok: usize,
    resp_error_ok: usize,
    resp_not_xtsw: usize,
    resp_beta_json: usize,
    failures: BTreeMap<String, usize>,
    notes: BTreeMap<String, usize>,
}

impl Tally {
    fn add(&mut self, name: &str, t: &Tally) {
        self.req_ok += t.req_ok;
        self.req_json_ok += t.req_json_ok;
        self.req_beta_json += t.req_beta_json;
        self.req_unsupported += t.req_unsupported;
        self.req_bytes += t.req_bytes;
        self.resp_ok += t.resp_ok;
        self.resp_json_ok += t.resp_json_ok;
        self.resp_error_ok += t.resp_error_ok;
        self.resp_not_xtsw += t.resp_not_xtsw;
        self.resp_beta_json += t.resp_beta_json;
        for (why, count) in &t.notes {
            *self.notes.entry(format!("{name} {why}")).or_default() += count;
        }
        for (why, count) in &t.failures {
            *self.failures.entry(format!("{name} {why}")).or_default() += count;
        }
    }

    fn note(&mut self, what: &str, why: String) {
        *self.notes.entry(format!("{what}: {why}")).or_default() += 1;
    }

    fn fail(&mut self, what: &str, why: String) {
        *self.failures.entry(format!("{what}: {why}")).or_default() += 1;
    }
}

fn row(name: &str, t: &Tally) {
    println!(
        "{name:<66} {:>6} {:>6} {:>6} {:>6} {:>6} {:>6} {:>6} {:>6} {:>6} {:>6}",
        t.req_ok,
        t.req_json_ok,
        t.req_beta_json,
        t.req_unsupported,
        t.resp_ok,
        t.resp_json_ok,
        t.resp_beta_json,
        t.resp_error_ok,
        t.resp_not_xtsw,
        t.failures.values().sum::<usize>()
    );
}

fn first_difference(a: &[u8], b: &[u8]) -> String {
    let at = a
        .iter()
        .zip(b)
        .position(|(x, y)| x != y)
        .unwrap_or(a.len().min(b.len()));
    format!(
        "re-encoded {} bytes, recorded {}, first difference at {at}",
        a.len(),
        b.len()
    )
}

fn header<'a>(headers: &'a Json, name: &str) -> Option<&'a str> {
    headers
        .as_object()?
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(name))
        .and_then(|(_, v)| match v {
            Json::String(s) => Some(s.as_str()),
            Json::Array(items) => items.first().and_then(Json::as_str),
            _ => None,
        })
}

fn check_request(s: &Schema, class: &str, method: &str, body: &[u8], beta: &Json, t: &mut Tally) {
    match decode_params(s, class, method, body) {
        Ok(v) => {
            t.req_bytes += body.len();
            // the Beta's own decoding of the body, as it recorded it (JSON text), encodes to the
            // same bytes: JSON written for the Beta's codec works with this one
            match encode_params(s, class, method, beta) {
                Ok(again) if again == body => t.req_beta_json += 1,
                Ok(again) => t.fail(
                    "request from the Beta's JSON",
                    first_difference(&again, body),
                ),
                Err(e) => t.fail("request from the Beta's JSON", e.to_string()),
            }
            match encode_params(s, class, method, &v) {
                Ok(again) if again == body => t.req_ok += 1,
                Ok(again) => t.fail("request", first_difference(&again, body)),
                Err(e) => t.fail("request re-encode", e.to_string()),
            }
            match encode_params(s, class, method, &v.to_json()) {
                Ok(again) if again == body => t.req_json_ok += 1,
                Ok(again) => t.fail("request via JSON", first_difference(&again, body)),
                Err(e) => t.fail("request via JSON", e.to_string()),
            }
        }
        Err(XtswError::UnsupportedKind { .. }) => t.req_unsupported += 1,
        Err(e) => t.fail("request decode", e.to_string()),
    }
}

fn check_response(s: &Schema, class: &str, method: &str, rec: &Json, t: &mut Tally) {
    let xtsw = header(&rec["response_headers"], "content-type") == Some("bin/xtsw");
    if rec["response_status"].as_u64() != Some(200) || !xtsw {
        t.resp_not_xtsw += 1;
        return;
    }
    let body = match rec["response_body_b64"].as_str().map(|b| B64.decode(b)) {
        Some(Ok(body)) => body,
        _ => return t.fail("response", "no base64 body".into()),
    };
    match parse_envelope(&body) {
        Ok(Envelope::Ok { results }) => match decode_results(s, class, method, results) {
            Ok(v) => {
                match encode_results(s, class, method, &v).map(|r| ok_envelope(&r)) {
                    Ok(again) if again == body => t.resp_ok += 1,
                    Ok(again) => t.fail("response", first_difference(&again, &body)),
                    Err(e) => t.fail("response re-encode", e.to_string()),
                }
                match encode_results(s, class, method, &v.to_json()).map(|r| ok_envelope(&r)) {
                    Ok(again) if again == body => t.resp_json_ok += 1,
                    Ok(again) => t.fail("response via JSON", first_difference(&again, &body)),
                    Err(e) => t.fail("response via JSON", e.to_string()),
                }
                // the results JSON the Beta's handlers produced (recorded before encoding) gives the
                // bytes the Beta sent under this crate's stricter JSON rules: informational
                match encode_results(s, class, method, &rec["response_xtsw"])
                    .map(|r| ok_envelope(&r))
                {
                    Ok(again) if again == body => t.resp_beta_json += 1,
                    Ok(again) => t.note(
                        "response from the Beta's JSON",
                        first_difference(&again, &body),
                    ),
                    Err(e) => t.note("response from the Beta's JSON", e.to_string()),
                }
            }
            Err(e) => t.fail("response decode", e.to_string()),
        },
        Ok(Envelope::Error { code, message }) => {
            if error_envelope(code, message) == body {
                t.resp_error_ok += 1;
            } else {
                t.fail(
                    "error envelope",
                    first_difference(&error_envelope(code, message), &body),
                );
            }
        }
        Err(e) => t.fail("envelope", e.to_string()),
    }
}

#[test]
#[ignore = "reads Beta capture files from FI_FH2_CAPTURES_DIR at run time"]
fn captured_rpcs_round_trip_byte_for_byte() {
    let dir =
        PathBuf::from(std::env::var_os("FI_FH2_CAPTURES_DIR").unwrap_or_else(|| panic!("{NEEDS}")));
    let mut files: Vec<PathBuf> = std::fs::read_dir(&dir)
        .unwrap_or_else(|e| panic!("{}: {e}", dir.display()))
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "jsonl"))
        .collect();
    files.sort();
    assert!(!files.is_empty(), "no .jsonl files in {}", dir.display());

    let s = Schema::fh2();
    let mut tallies: BTreeMap<String, Tally> = BTreeMap::new();
    let (mut records, mut rpcs) = (0usize, 0usize);
    for file in &files {
        let text =
            std::fs::read_to_string(file).unwrap_or_else(|e| panic!("{}: {e}", file.display()));
        for (n, line) in text
            .lines()
            .enumerate()
            .filter(|(_, l)| !l.trim().is_empty())
        {
            records += 1;
            let rec: Json = serde_json::from_str(line)
                .unwrap_or_else(|e| panic!("{} line {}: {e}", file.display(), n + 1));
            let class = rec["forza_class"]
                .as_str()
                .or_else(|| header(&rec["request_headers"], "x-classname"));
            let method = rec["forza_method"]
                .as_str()
                .or_else(|| header(&rec["request_headers"], "x-method"));
            let (Some(class), Some(method)) = (class, method) else {
                continue;
            };
            rpcs += 1;
            let class = class.split(',').next().unwrap_or(class).trim();
            let t = tallies.entry(format!("{class}.{method}")).or_default();
            if s.method(class, method).is_none() {
                t.fail("schema", "method not in the schema".into());
                continue;
            }
            match rec["request_body_b64"].as_str().map(|b| B64.decode(b)) {
                Some(Ok(body)) => check_request(s, class, method, &body, &rec["request_xtsw"], t),
                _ => t.fail("request", "no base64 body".into()),
            }
            check_response(s, class, method, &rec, t);
        }
    }

    println!(
        "{} files, {records} records, {rpcs} Forza RPCs, {} class.method",
        files.len(),
        tallies.len()
    );
    println!(
        "{:<66} {:>6} {:>6} {:>6} {:>6} {:>6} {:>6} {:>6} {:>6} {:>6} {:>6}",
        "class.method",
        "req",
        "reqJS",
        "beta",
        "req-uk",
        "resp",
        "respJS",
        "beta",
        "err",
        "non-x",
        "FAIL"
    );
    let mut total = Tally::default();
    for (name, t) in &tallies {
        row(name, t);
        for (why, count) in &t.failures {
            println!("    {count} x {why}");
        }
        for (why, count) in &t.notes {
            println!("    note: {count} x {why}");
        }
        total.add(name, t);
    }
    row("TOTAL", &total);
    println!("request bytes round-tripped: {}", total.req_bytes);
    let failed: usize = total.failures.values().sum();
    assert!(rpcs > 0, "no Forza RPC records in {}", dir.display());
    assert_eq!(failed, 0, "golden failures: {:#?}", total.failures);
}
