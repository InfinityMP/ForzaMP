// Copied from fi-surfaces src/game/proxy/target.rs at fork e7566ea (OD-253 B3a debt: shared
// game-plane module, moved to one crate when fi-surfaces' SQL path is deleted, SERVER_PLAN §5).
//! What a proxied request targets: the original URL (`X-Fh2-Original-Url`) against the rewritten
//! path `/{host}/{path}`, the transaction id of `X-TransactionId`, and the hook version policy of
//! `X-Fi-Hook` (GAME_PLATFORM.md §3a). Pure functions, no I/O.

use std::cmp::Ordering;
use uuid::Uuid;

/// The URL the game asked for, as the dispatcher reads it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Original {
    /// Lower case, without the port (`gameservices.fh2.forzamotorsport.net`).
    pub host: String,
    /// Starting with `/`, as sent (percent-encoding kept).
    pub path: String,
    /// Without `?`; `None` when absent or empty.
    pub query: Option<String>,
}

fn valid_host(host: &str) -> bool {
    !host.is_empty()
        && host.len() <= 253
        && host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-' || b == b'_')
}

/// Splits `host[:port]` and lowercases the host; `None` when it is not a plausible host name.
pub fn host_of(authority: &str) -> Option<String> {
    let host = match authority.rsplit_once(':') {
        Some((h, port)) if !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) => h,
        Some(_) => return None,
        None => authority,
    };
    let host = host.to_ascii_lowercase();
    valid_host(&host).then_some(host)
}

/// Parses `http(s)://host[:port]/path[?query][#fragment]`. `None` for anything else.
pub fn parse_original(url: &str) -> Option<Original> {
    let url = url.trim();
    let (scheme, rest) = url.split_once("://")?;
    if !scheme.eq_ignore_ascii_case("http") && !scheme.eq_ignore_ascii_case("https") {
        return None;
    }
    let rest = rest.split('#').next().unwrap_or_default();
    let end = rest.find(['/', '?']).unwrap_or(rest.len());
    let (authority, tail) = rest.split_at(end);
    if authority.contains('@') {
        return None;
    }
    let host = host_of(authority)?;
    let (path, query) = match tail.split_once('?') {
        Some((p, q)) => (p, Some(q)),
        None => (tail, None),
    };
    let path = if path.is_empty() { "/" } else { path };
    Some(Original {
        host,
        path: path.to_owned(),
        query: query.filter(|q| !q.is_empty()).map(str::to_owned),
    })
}

/// The rewritten request path `/{host}/{path}` split into its host segment (as sent) and the
/// original path (starting with `/`). `None` when the first segment is not a host name (has no
/// dot): such a path is not a proxied request.
pub fn split_rewritten(path: &str) -> Option<(&str, &str)> {
    let rest = path.strip_prefix('/')?;
    let (host, tail) = match rest.find('/') {
        Some(i) => rest.split_at(i),
        None => (rest, ""),
    };
    (host.contains('.') && !host.starts_with('.')).then_some((host, tail))
}

/// Percent-decodes `text` byte for byte (an invalid escape is kept as it is).
pub fn percent_decode(text: &str) -> Vec<u8> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(h), Some(l)) = (hex_value(bytes[i + 1]), hex_value(bytes[i + 2]))
        {
            out.push(h << 4 | l);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    out
}

fn hex_value(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// Whether the rewritten path agrees with the original URL: the same host (case and port
/// ignored) and the same path once both are percent-decoded (an empty path is `/`).
pub fn agrees(rewritten_host: &str, rewritten_path: &str, original: &Original) -> bool {
    let path = if rewritten_path.is_empty() {
        "/"
    } else {
        rewritten_path
    };
    host_of(rewritten_host).as_deref() == Some(original.host.as_str())
        && percent_decode(path) == percent_decode(&original.path)
}

/// `X-Fh2-Request-Id` of a proxied request (GAME_PLATFORM.md §3a): a UUID, or the Beta hook's
/// decimal counter of 1 to 20 ASCII digits. Returns the id as sent (trimmed); `None` for anything
/// else.
pub fn request_id(header: &str) -> Option<&str> {
    let id = header.trim();
    let counter = (1..=20).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_digit());
    (counter || Uuid::try_parse(id).is_ok()).then_some(id)
}

/// The event id of a fact derived from a proxied request: `UUIDv5(namespace = the play session
/// id, name = "req:" + Class.Method + ":" + the request id as sent)`. The hook's counter restarts
/// with every game process and a session is one game run, so the session scopes it: the same
/// request retried is the same fact, the same counter in a later session a new one; the method in
/// the name keeps a request id reused for another method from passing as a replay of it.
/// (`/game/v1` keeps §2.2's `UUIDv5(profile, request UUID bytes)`.)
pub fn fact_id(session: Uuid, method: &str, request_id: &str) -> Uuid {
    Uuid::new_v5(&session, format!("req:{method}:{request_id}").as_bytes())
}

/// `X-TransactionId` (32 hex digits; dashes and braces tolerated, as the Beta's key did) as the
/// 16 bytes of the guid Transaction.Reconcile names.
pub fn transaction_id(header: &str) -> Option<Uuid> {
    let digits: String = header
        .chars()
        .filter(|c| !matches!(c, '-' | '{' | '}'))
        .collect();
    if digits.len() != 32 || !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    Uuid::try_parse(&digits).ok()
}

/// A hook version, `MAJOR.MINOR.PATCH[-pre][+build]` (`0.3.0+fh2online.60`), ordered by the numeric
/// triple and then by the last number of the build metadata (`fh2online.60` → 60; none → 0): the
/// fh2online build counts protocol changes, so `.59` is older than `.60` within one release.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HookVersion {
    core: [u64; 3],
    build: u64,
}

impl HookVersion {
    /// Parses a version; `None` when the core is not one to three dotted numbers.
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        let (head, build) = match text.split_once('+') {
            Some((h, b)) => (h, Some(b)),
            None => (text, None),
        };
        let core_text = head.split('-').next().unwrap_or(head);
        let mut core = [0u64; 3];
        let mut parts = 0;
        for (i, part) in core_text.split('.').enumerate() {
            if i >= 3 || part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            core[i] = part.parse().ok()?;
            parts += 1;
        }
        if parts == 0 {
            return None;
        }
        let build = build
            .and_then(|b| b.rsplit('.').next())
            .and_then(|n| n.parse().ok())
            .unwrap_or(0);
        Some(Self { core, build })
    }
}

impl PartialOrd for HookVersion {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for HookVersion {
    fn cmp(&self, other: &Self) -> Ordering {
        self.core
            .cmp(&other.core)
            .then(self.build.cmp(&other.build))
    }
}
