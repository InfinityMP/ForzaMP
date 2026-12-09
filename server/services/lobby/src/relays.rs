//! The relays the VM trusts (`FI_LOBBY_RELAYS`, LOBBY_API.md §5 "Relay, transport and the UDP
//! proof"): the `FI_RELAYS` form of MATCHMAKING_API.md §5b, `[{publicKey, endpoint:
//! "host:binding/port", name}]`, at most 32, in preference order. A hosted lobby fixes its relay at
//! create ([`choose`]); every grant of it names that relay in the signed `relay` claim.

use fi_protocol::matchmaking::{RelayGrantRelay, RelayLatencies};

/// At most this many relays.
pub const RELAYS_MAX: usize = 32;
/// At most this many entries in a host's `relays` map (MATCHMAKING_API.md §5b).
pub const LATENCIES_MAX: usize = 16;
/// The largest round trip a host may report, in ms.
pub const LATENCY_MAX_MS: u32 = 5000;

/// A trusted relay.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Relay {
    /// Public key (standard base64 of 32 bytes).
    pub key: String,
    /// Host: an IPv4 literal or a DNS name.
    pub addr: String,
    /// Binding (STUN) port.
    pub binding: u16,
    /// Rendezvous port.
    pub port: u16,
    /// The operator's name, 1-48 characters.
    pub name: String,
}

impl Relay {
    /// The signed claim naming this relay.
    pub fn claim(&self) -> RelayGrantRelay {
        RelayGrantRelay {
            key: self.key.clone(),
            addr: self.addr.clone(),
            binding: self.binding,
            port: self.port,
        }
    }
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Entry {
    public_key: String,
    endpoint: String,
    name: String,
}

fn host_ok(host: &str) -> bool {
    (1..=253).contains(&host.len())
        && host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'))
        && !host.starts_with(['.', '-'])
        && !host.ends_with(['.', '-'])
}

/// Parses `FI_LOBBY_RELAYS`; the error names what is wrong, never a value.
pub fn parse(text: &str) -> Result<Vec<Relay>, &'static str> {
    let entries: Vec<Entry> =
        serde_json::from_str(text).map_err(|_| "a JSON array of {publicKey, endpoint, name}")?;
    if entries.len() > RELAYS_MAX {
        return Err("at most 32 relays");
    }
    let mut out: Vec<Relay> = Vec::with_capacity(entries.len());
    for e in entries {
        let key_ok = fi_auth::b64::std_decode(&e.public_key).is_some_and(|k| k.len() == 32)
            && e.public_key.len() == 44;
        if !key_ok {
            return Err("publicKey: the standard base64 of 32 bytes");
        }
        if out.iter().any(|r| r.key == e.public_key) {
            return Err("a publicKey appears twice");
        }
        let parsed = e.endpoint.rsplit_once(':').and_then(|(host, ports)| {
            let (binding, port) = ports.split_once('/')?;
            let binding: u16 = binding.parse().ok().filter(|p| *p != 0)?;
            let port: u16 = port.parse().ok().filter(|p| *p != 0)?;
            host_ok(host).then(|| (host.to_owned(), binding, port))
        });
        let Some((addr, binding, port)) = parsed else {
            return Err("endpoint: host:bindingPort/rendezvousPort");
        };
        let name = e.name.trim();
        if name.is_empty() || name.chars().count() > 48 || name.chars().any(char::is_control) {
            return Err("name: 1 to 48 characters");
        }
        out.push(Relay {
            key: e.public_key,
            addr,
            binding,
            port,
            name: name.to_owned(),
        });
    }
    Ok(out)
}

/// Whether a host's `relays` map is well formed (≤ 16 entries, keys the base64 of 32 bytes,
/// 0-5000 ms). Untrusted keys are accepted and ignored.
pub fn latencies_ok(map: &RelayLatencies) -> bool {
    map.len() <= LATENCIES_MAX
        && map.iter().all(|(k, ms)| {
            *ms <= LATENCY_MAX_MS
                && k.len() == 44
                && fi_auth::b64::std_decode(k).is_some_and(|b| b.len() == 32)
        })
}

/// The hosted lobby's relay: among the trusted relays in the host's map, the lowest round trip
/// (ties: list order); none in the map, the first trusted relay; none trusted, none.
pub fn choose<'a>(trusted: &'a [Relay], host: Option<&RelayLatencies>) -> Option<&'a Relay> {
    let measured = host.and_then(|map| {
        trusted
            .iter()
            .enumerate()
            .filter_map(|(i, r)| map.get(&r.key).map(|ms| (*ms, i, r)))
            .min_by_key(|(ms, i, _)| (*ms, *i))
            .map(|(_, _, r)| r)
    });
    measured.or_else(|| trusted.first())
}
