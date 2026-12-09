//! The server's one log emit point and its ring (SERVER.md §14, ADMIN_API.md §5).
//!
//! Every `tracing` event goes through [`Emit`]: it builds one [`LogLine`], **drops every field
//! whose name says a PIN, token, key, secret, password, proof, authorization, bearer, address,
//! IP, peer, remote, client or source** (by whole word of the snake/camel-case name), masks
//! address-looking text (IPv4, bare or bracketed IPv6) in the message and in string values, writes
//! the line as JSON on standard error and pushes the same line to the [`Ring`] of the last
//! [`ADMIN_LOG_RING`] lines that `GET /admin/v1/logs` serves. Events of other crates (the HTTP
//! stack, SQLite drivers) are kept only at `warn` or `error`.

use fi_protocol::admin::{ADMIN_LOG_RING, AdminLogs, LogLine};
use serde_json::{Map, Value};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use tokio::sync::Notify;
use tracing::field::{Field, Visit};
use tracing::{Event, Level, Subscriber};
use tracing_subscriber::Layer;
use tracing_subscriber::layer::Context;

/// Lines of one answer without `since` / with `since`.
const FIRST_LINES: usize = 200;
const MAX_LINES: usize = 500;

/// Words of a field name that make the field secret (matched whole, case-insensitive): a
/// credential (`pin`, `token`, `udp_proof`, `authorization`, `bearer`, …) or what names where a
/// player connects from (`client_ip`, `peer`, `remote_addr`, `source`, …).
const SECRET_WORDS: [&str; 25] = [
    "pin",
    "pins",
    "token",
    "tokens",
    "key",
    "keys",
    "secret",
    "secrets",
    "password",
    "passwords",
    "address",
    "addresses",
    "addr",
    "addrs",
    "ip",
    "ips",
    "peer",
    "peers",
    "remote",
    "client",
    "source",
    "proof",
    "authorization",
    "auth",
    "bearer",
];

/// Whether a field called `name` is dropped (`pin`, `admin_token`, `sessionKey`, `client_ip`,
/// `publicAddress`, …; not `mapping` or `spinner`).
pub fn secret_field(name: &str) -> bool {
    let mut word = String::new();
    let mut words: Vec<String> = Vec::new();
    let mut prev_lower = false;
    for c in name.chars() {
        if !c.is_ascii_alphanumeric() {
            words.push(std::mem::take(&mut word));
            prev_lower = false;
            continue;
        }
        if c.is_ascii_uppercase() && prev_lower {
            words.push(std::mem::take(&mut word));
        }
        prev_lower = c.is_ascii_lowercase() || c.is_ascii_digit();
        word.push(c.to_ascii_lowercase());
    }
    words.push(word);
    words.iter().any(|w| SECRET_WORDS.contains(&w.as_str()))
}

/// The length of a bare IPv6 address at `b[i..]` (`fe80::1`, `2001:db8::5`, `::1`, a full
/// eight-group form, `::ffff:192.0.2.1`), when one starts there: a run of hex digits, `:` and
/// `.` not touching a letter, digit or `_` on either side, holding a `:`, that
/// `std::net::Ipv6Addr` parses (trailing `.` or `:` left out). Rust paths (`fi_node::game`) and
/// clock times (`12:30:45`) are not addresses.
fn ipv6_at(text: &str, i: usize) -> Option<usize> {
    let b = text.as_bytes();
    let word = |c: u8| c.is_ascii_alphanumeric() || c == b'_';
    if i > 0 && (word(b[i - 1]) || b[i - 1] == b':' || b[i - 1] == b'.') {
        return None;
    }
    let mut j = i;
    while j < b.len() && (b[j].is_ascii_hexdigit() || b[j] == b':' || b[j] == b'.') {
        j += 1;
    }
    if j < b.len() && word(b[j]) {
        return None;
    }
    let mut end = j;
    while end > i && matches!(b[end - 1], b'.' | b':') && !text[i..end].ends_with("::") {
        end -= 1;
    }
    let cand = &text[i..end];
    (cand.contains(':') && cand.parse::<std::net::Ipv6Addr>().is_ok()).then_some(end - i)
}

/// `text` with every IPv4 address (`1.2.3.4`) and IPv6 address, bare or bracketed, replaced by
/// `<addr>`.
pub fn mask_addresses(text: &str) -> String {
    let b = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < b.len() {
        if (b[i].is_ascii_hexdigit() || b[i] == b':')
            && let Some(n) = ipv6_at(text, i)
        {
            out.push_str("<addr>");
            i += n;
            continue;
        }
        if b[i].is_ascii_digit()
            && (i == 0 || !(b[i - 1].is_ascii_alphanumeric() || b[i - 1] == b'.'))
        {
            // d{1,3}(.d{1,3}){3}
            let mut j = i;
            let mut groups = 0;
            loop {
                let s = j;
                while j < b.len() && b[j].is_ascii_digit() && j - s < 3 {
                    j += 1;
                }
                if j == s {
                    break;
                }
                groups += 1;
                if groups < 4 && j < b.len() && b[j] == b'.' {
                    j += 1;
                } else {
                    break;
                }
            }
            let more = j < b.len()
                && (b[j].is_ascii_alphanumeric()
                    || (b[j] == b'.' && b.get(j + 1).is_some_and(u8::is_ascii_digit)));
            if groups == 4 && !more {
                out.push_str("<addr>");
                i = j;
                continue;
            }
        }
        if b[i] == b'['
            && let Some(end) = text[i..].find(']')
        {
            let inner = &text[i + 1..i + end];
            if inner.contains(':')
                && inner
                    .bytes()
                    .all(|c| c.is_ascii_hexdigit() || c == b':' || c == b'.')
            {
                out.push_str("<addr>");
                i += end + 1;
                continue;
            }
        }
        let ch = text[i..].chars().next().unwrap_or(' ');
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

struct Inner {
    lines: VecDeque<LogLine>,
    next_id: u64,
}

/// The last [`ADMIN_LOG_RING`] lines of this boot.
pub struct Ring {
    inner: Mutex<Inner>,
    news: Notify,
    boot: String,
    pollers: AtomicU64,
}

/// Why a `since` cursor was not understood.
#[derive(Debug, PartialEq, Eq)]
pub struct BadCursor;

impl Default for Ring {
    fn default() -> Self {
        Self::new()
    }
}

impl Ring {
    /// An empty ring with a fresh boot tag.
    pub fn new() -> Self {
        let boot: String = uuid::Uuid::new_v4()
            .simple()
            .to_string()
            .chars()
            .take(8)
            .collect();
        Ring {
            inner: Mutex::new(Inner {
                lines: VecDeque::new(),
                next_id: 1,
            }),
            news: Notify::new(),
            boot,
            pollers: AtomicU64::new(0),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Adds a line (already redacted); returns it with its id.
    pub fn push(&self, at: i64, level: &str, message: String, fields: Map<String, Value>) {
        {
            let mut g = self.lock();
            let id = g.next_id;
            g.next_id += 1;
            if g.lines.len() >= ADMIN_LOG_RING {
                g.lines.pop_front();
            }
            g.lines.push_back(LogLine {
                id,
                at,
                level: level.to_owned(),
                message,
                fields,
            });
        }
        self.news.notify_waiters();
    }

    fn cursor(&self, last: u64) -> String {
        format!("{}.{last}", self.boot)
    }

    fn parse(&self, cursor: &str) -> Result<Option<u64>, BadCursor> {
        let (boot, id) = cursor.split_once('.').ok_or(BadCursor)?;
        if boot.len() != 8 || !boot.bytes().all(|c| c.is_ascii_hexdigit()) {
            return Err(BadCursor);
        }
        let id: u64 = id.parse().map_err(|_| BadCursor)?;
        Ok((boot == self.boot).then_some(id))
    }

    /// One answer without waiting. `since` `None`: the newest [`FIRST_LINES`] lines.
    pub fn read(&self, since: Option<&str>) -> Result<AdminLogs, BadCursor> {
        let after = match since {
            None => None,
            Some(c) => Some(self.parse(c)?),
        };
        let g = self.lock();
        let newest = g.next_id - 1;
        let oldest = g.lines.front().map_or(g.next_id, |l| l.id);
        let (from, dropped) = match after {
            None => (newest.saturating_sub(FIRST_LINES as u64) + 1, false),
            // Another boot: from the oldest line we hold.
            Some(None) => (oldest, true),
            Some(Some(last)) if last + 1 < oldest => (oldest, true),
            Some(Some(last)) if last > newest => (oldest, true),
            Some(Some(last)) => (last + 1, false),
        };
        let take = if since.is_some() {
            MAX_LINES
        } else {
            FIRST_LINES
        };
        let lines: Vec<LogLine> = g
            .lines
            .iter()
            .filter(|l| l.id >= from)
            .take(take)
            .cloned()
            .collect();
        let cursor = match lines.last() {
            Some(l) => self.cursor(l.id),
            None => match after {
                Some(Some(last)) if last <= newest => self.cursor(last),
                _ => self.cursor(newest),
            },
        };
        Ok(AdminLogs {
            cursor,
            lines,
            dropped,
        })
    }

    /// As [`Ring::read`] with `since`, waiting up to `wait` for a line; a newer poll answers an
    /// older one at once (one open long-poll per token).
    pub async fn poll(
        &self,
        since: &str,
        wait: std::time::Duration,
    ) -> Result<AdminLogs, BadCursor> {
        let mine = self.pollers.fetch_add(1, Ordering::SeqCst) + 1;
        // Wake the previous poll so it answers now.
        self.news.notify_waiters();
        let deadline = tokio::time::Instant::now() + wait;
        loop {
            let notified = self.news.notified();
            tokio::pin!(notified);
            // Register before reading so a line pushed in between is not missed.
            notified.as_mut().enable();
            let answer = self.read(Some(since))?;
            if !answer.lines.is_empty()
                || answer.dropped
                || self.pollers.load(Ordering::SeqCst) != mine
            {
                return Ok(answer);
            }
            if tokio::time::timeout_at(deadline, notified).await.is_err() {
                return Ok(answer);
            }
        }
    }
}

/// The process's ring (the tracing layer of [`init`] feeds it; `Admin` serves it).
pub fn global() -> Arc<Ring> {
    static RING: OnceLock<Arc<Ring>> = OnceLock::new();
    RING.get_or_init(|| Arc::new(Ring::new())).clone()
}

/// The `tracing` layer: the one emit point.
pub struct Emit {
    ring: Arc<Ring>,
    stderr: bool,
}

impl Emit {
    /// A layer feeding `ring`, and standard error when `stderr`.
    pub fn new(ring: Arc<Ring>, stderr: bool) -> Self {
        Emit { ring, stderr }
    }
}

#[derive(Default)]
struct Collect {
    message: String,
    fields: Map<String, Value>,
}

impl Collect {
    fn put(&mut self, field: &Field, v: Value) {
        let name = field.name();
        if name == "message" {
            if let Value::String(s) = v {
                self.message = s;
            }
            return;
        }
        // `log` crate bridges name their source; not ours.
        if name.starts_with("log.") || secret_field(name) {
            return;
        }
        let v = match v {
            Value::String(s) => Value::String(mask_addresses(&s)),
            other => other,
        };
        self.fields.insert(name.to_owned(), v);
    }
}

impl Visit for Collect {
    fn record_str(&mut self, f: &Field, v: &str) {
        self.put(f, Value::String(v.to_owned()));
    }
    fn record_i64(&mut self, f: &Field, v: i64) {
        self.put(f, v.into());
    }
    fn record_u64(&mut self, f: &Field, v: u64) {
        self.put(f, v.into());
    }
    fn record_bool(&mut self, f: &Field, v: bool) {
        self.put(f, v.into());
    }
    fn record_f64(&mut self, f: &Field, v: f64) {
        self.put(
            f,
            serde_json::Number::from_f64(v).map_or(Value::Null, Value::Number),
        );
    }
    fn record_debug(&mut self, f: &Field, v: &dyn std::fmt::Debug) {
        self.put(f, Value::String(format!("{v:?}")));
    }
}

fn level_name(l: &Level) -> &'static str {
    match *l {
        Level::ERROR => "error",
        Level::WARN => "warn",
        Level::INFO => "info",
        _ => "debug",
    }
}

impl<S: Subscriber> Layer<S> for Emit {
    fn on_event(&self, event: &Event<'_>, _ctx: Context<'_, S>) {
        let meta = event.metadata();
        let ours = meta.target().starts_with("fi_")
            || meta.target().starts_with("forzamp")
            || meta.target().starts_with("lobby_engine");
        if !ours && *meta.level() > Level::WARN {
            return;
        }
        let mut c = Collect::default();
        event.record(&mut c);
        let at = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX));
        let level = level_name(meta.level());
        let message = mask_addresses(&c.message);
        if self.stderr {
            let line = serde_json::json!({
                "at": at, "level": level, "message": message, "fields": c.fields,
            });
            use std::io::Write as _;
            let mut e = std::io::stderr().lock();
            let _ = writeln!(e, "{line}");
        }
        self.ring.push(at, level, message, c.fields);
    }
}

/// Installs the subscriber: [`Emit`] on the global ring and standard error, filtered by
/// `RUST_LOG` (default `info`). A second call changes nothing.
pub fn init() {
    install(true);
}

/// As [`init`] without standard error (tests read the ring).
pub fn init_ring_only() {
    install(false);
}

fn install(stderr: bool) {
    use tracing_subscriber::EnvFilter;
    use tracing_subscriber::layer::SubscriberExt;
    use tracing_subscriber::util::SubscriberInitExt;
    let filter = EnvFilter::try_new(std::env::var("RUST_LOG").unwrap_or_else(|_| "info".into()))
        .unwrap_or_else(|_| EnvFilter::new("info"));
    let _ = tracing_subscriber::registry()
        .with(Emit::new(global(), stderr).with_filter(filter))
        .try_init();
}
