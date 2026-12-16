//! Settings and key material of the seat service. Since OD-254 the process is `forzamp-server`
//! (`services/node`, SERVER.md §5): it reads `server.toml` and its flags, makes the keys in its
//! data folder and builds [`Settings`] and [`Keys`]; there is no `FI_LOBBY_*` environment any more
//! (SEAT_API.md v1.5 §1 "Settings"). Secrets are never logged; an error names the setting, never a
//! value.

use fi_auth::keys::SigningKeys;
use fi_registry::secrets::IpHashKey;
use std::net::{IpAddr, SocketAddr};
use std::path::{Path, PathBuf};

/// Where the client address comes from (`FI_LOBBY_CLIENT_ADDRESS`, SEAT_API.md §1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClientAddress {
    /// The TCP peer (the default; a standalone node trusts no header).
    Peer,
    /// `CF-Connecting-IP` from a trusted proxy (cloudflared, which overwrites it).
    Cf,
    /// The last `X-Forwarded-For` hop that is not a trusted proxy, from a trusted proxy (a local
    /// nginx, Caddy or an HTTP tunnel tool that appends or sets the header).
    Forwarded,
}

/// A trusted proxy: one address or a CIDR prefix (`FI_LOBBY_TRUSTED_PROXIES`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProxyNet {
    net: IpAddr,
    prefix: u8,
}

impl ProxyNet {
    /// `a.b.c.d`, `a.b.c.d/n`, `v6` or `v6/n`.
    pub fn parse(text: &str) -> Option<Self> {
        let (addr, prefix) = match text.trim().split_once('/') {
            Some((a, p)) => (a, Some(p.parse::<u8>().ok()?)),
            None => (text.trim(), None),
        };
        let net = addr.parse::<IpAddr>().ok()?.to_canonical();
        let max = if net.is_ipv4() { 32 } else { 128 };
        let prefix = prefix.unwrap_or(max);
        (prefix <= max).then_some(Self { net, prefix })
    }

    /// Whether `ip` is inside.
    pub fn contains(&self, ip: IpAddr) -> bool {
        match (self.net, ip.to_canonical()) {
            (IpAddr::V4(n), IpAddr::V4(a)) => {
                let mask = u32::MAX
                    .checked_shl(32 - u32::from(self.prefix))
                    .unwrap_or(0);
                u32::from(n) & mask == u32::from(a) & mask
            }
            (IpAddr::V6(n), IpAddr::V6(a)) => {
                let mask = u128::MAX
                    .checked_shl(128 - u32::from(self.prefix))
                    .unwrap_or(0);
                u128::from(n) & mask == u128::from(a) & mask
            }
            _ => false,
        }
    }
}

/// `127.0.0.0/8` and `::1`, the default trusted proxies (cloudflared or a tunnel tool beside the
/// node, as MKWMP believes the header only from loopback).
pub fn loopback_proxies() -> Vec<ProxyNet> {
    ["127.0.0.0/8", "::1"]
        .iter()
        .filter_map(|t| ProxyNet::parse(t))
        .collect()
}

/// `FI_LOBBY_TRUSTED_PROXIES` (unset: [`loopback_proxies`]).
pub fn trusted_proxies(value: Option<&str>) -> Result<Vec<ProxyNet>, ConfigError> {
    let Some(text) = value else {
        return Ok(loopback_proxies());
    };
    let nets: Option<Vec<ProxyNet>> = text
        .split(',')
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(ProxyNet::parse)
        .collect();
    match nets {
        Some(n) if !n.is_empty() && n.len() <= 32 => Ok(n),
        _ => Err(ConfigError(
            "FI_LOBBY_TRUSTED_PROXIES: 1-32 addresses or CIDR prefixes, comma separated".into(),
        )),
    }
}

/// The service's non-secret settings.
#[derive(Clone, Debug)]
pub struct Settings {
    /// Where the client address comes from.
    pub client_address: ClientAddress,
    /// The proxies whose header is believed (`cf`, `forwarded`).
    pub trusted_proxies: Vec<ProxyNet>,
    /// `status.name` (the `name` setting).
    pub name: String,
    /// The `capacity` setting: seated game sessions at most (SEAT_API.md v1.5 §10.3).
    pub capacity: u32,
    /// The `public_address` setting (`host[:port]`, the UDP endpoint advertised); `None`: the
    /// host the player used with [`Settings::udp_port`] (owner, 2026-11-23).
    pub public_endpoint: Option<String>,
    /// The engine's UDP port (`status.udpPort`, SERVER.md §2).
    pub udp_port: u16,
    /// The relay's UDP port; `None`: private lobbies run on this server only.
    pub relay_port: Option<u16>,
    /// The games served (`status.games`, SERVER.md §4.2).
    pub games: Vec<String>,
    /// `status.features`.
    pub features: Vec<String>,
    /// `status.hostKey` (SERVER.md §3.1): the server's recognition key, standard padded base64
    /// of its Ed25519 public key; `None` leaves it out.
    pub host_key: Option<String>,
    /// The listen address (the endpoint's last fallback, never answered when unspecified).
    pub bind: SocketAddr,
    /// The privacy policy.
    pub privacy: crate::seat::privacy::Policy,
    /// The Official Lobbies hosts this VM trusts (`FI_LOBBY_AGENTS`).
    pub agents: Vec<crate::routes::agent::AgentHost>,
    /// `FI_LOBBY_RELAYS`: the trusted relays, in preference order (LOBBY_API.md §5).
    pub relays: Vec<crate::relays::Relay>,
    /// The Identity Provider whose accounts play here.
    pub identity: crate::routes::identity::IdentitySettings,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            client_address: ClientAddress::Peer,
            trusted_proxies: loopback_proxies(),
            name: "ForzaMP".into(),
            capacity: fi_protocol::seat::CAPACITY_DEFAULT,
            public_endpoint: None,
            udp_port: 8140,
            relay_port: None,
            games: vec!["fh2".into()],
            features: vec!["queue".into()],
            host_key: None,
            bind: SocketAddr::from(([0, 0, 0, 0], 8140)),
            privacy: crate::seat::privacy::Policy::default(),
            agents: Vec::new(),
            relays: Vec::new(),
            identity: crate::routes::identity::IdentitySettings::default(),
        }
    }
}

/// The service's secrets.
#[derive(Clone)]
pub struct Keys {
    /// The ip_hash key.
    pub ip_key: IpHashKey,
    /// The relay grant ring.
    pub grant: SigningKeys,
}

impl std::fmt::Debug for Keys {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Keys").finish_non_exhaustive()
    }
}

/// A configuration that cannot be used.
#[derive(Debug)]
pub struct ConfigError(pub String);

impl std::fmt::Display for ConfigError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ConfigError {}

/// `FI_LOBBY_CLIENT_ADDRESS` (B1 security review #2, SEAT review I3): default `peer` (a
/// standalone node trusts no header). `peer` on a loopback bind is refused (behind a local proxy
/// every client is 127.0.0.1, one ip_hash for the world); `cf` and `forwarded` believe their header
/// only from a trusted proxy.
pub fn client_address_mode(
    value: Option<&str>,
    bind: &SocketAddr,
) -> Result<ClientAddress, ConfigError> {
    match value {
        Some("cf") => Ok(ClientAddress::Cf),
        Some("forwarded") => Ok(ClientAddress::Forwarded),
        Some("peer") | None if bind.ip().to_canonical().is_loopback() => Err(ConfigError(
            "FI_LOBBY_CLIENT_ADDRESS: peer needs a non-loopback FI_LOBBY_BIND (behind a local proxy or a tunnel use forwarded or cf)".into(),
        )),
        Some("peer") | None => Ok(ClientAddress::Peer),
        Some(_) => Err(ConfigError(
            "FI_LOBBY_CLIENT_ADDRESS: peer, forwarded or cf".into(),
        )),
    }
}

/// The client address of a request (SEAT_API.md §1): the peer, or under `cf`/`forwarded` and from
/// a trusted proxy the header's address. `X-Forwarded-For` is read right to left, skipping trusted
/// proxies; a malformed hop stops the walk at the peer (never a guess). Mapped IPv4 is canonical.
pub fn client_ip(settings: &Settings, peer: IpAddr, headers: &axum::http::HeaderMap) -> IpAddr {
    let peer = peer.to_canonical();
    let trusted = |ip: IpAddr| settings.trusted_proxies.iter().any(|n| n.contains(ip));
    if settings.client_address == ClientAddress::Peer || !trusted(peer) {
        return peer;
    }
    match settings.client_address {
        ClientAddress::Cf => headers
            .get("cf-connecting-ip")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.trim().parse::<IpAddr>().ok())
            .map_or(peer, |ip| ip.to_canonical()),
        ClientAddress::Forwarded => {
            let mut hops: Vec<&str> = Vec::new();
            for v in headers.get_all("x-forwarded-for") {
                let Ok(text) = v.to_str() else {
                    return peer;
                };
                hops.extend(text.split(','));
            }
            for hop in hops.iter().rev().take(16) {
                let hop = hop.trim();
                let ip = hop
                    .parse::<IpAddr>()
                    .ok()
                    .or_else(|| hop.parse::<SocketAddr>().ok().map(|s| s.ip()));
                match ip.map(|ip| ip.to_canonical()) {
                    Some(ip) if trusted(ip) => {}
                    Some(ip) => return ip,
                    None => return peer,
                }
            }
            peer
        }
        ClientAddress::Peer => peer,
    }
}

/// A `Host` header as `host:port`, or `None` when it is not a hostname or IP literal.
fn host_endpoint(host: &str, default_port: u16) -> Option<String> {
    let host = host.trim();
    if host.is_empty() || host.len() > 260 {
        return None;
    }
    let port_of = |p: &str| p.parse::<u16>().ok().filter(|p| *p > 0);
    if let Some(rest) = host.strip_prefix('[') {
        let (inner, after) = rest.split_once(']')?;
        let ip = inner.parse::<std::net::Ipv6Addr>().ok()?;
        let port = match after {
            "" => default_port,
            p => port_of(p.strip_prefix(':')?)?,
        };
        let ip = IpAddr::V6(ip).to_canonical();
        if ip.is_unspecified() {
            return None;
        }
        return Some(SocketAddr::new(ip, port).to_string());
    }
    let (name, port) = match host.split_once(':') {
        Some((n, p)) => (n, port_of(p)?),
        None => (host, default_port),
    };
    if let Ok(ip) = name.parse::<std::net::Ipv4Addr>() {
        return (!ip.is_unspecified()).then(|| format!("{ip}:{port}"));
    }
    let label_ok = |l: &str| {
        (1..=63).contains(&l.len())
            && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
            && !l.starts_with('-')
            && !l.ends_with('-')
    };
    let numeric = name.bytes().all(|b| b.is_ascii_digit() || b == b'.');
    (name.len() <= 253 && !numeric && name.split('.').all(label_ok))
        .then(|| format!("{}:{port}", name.to_ascii_lowercase()))
}

/// Creates `dir` (and its parents) as 0700 when it is absent: the registry and its keys are the
/// node owner's only (SEAT review N3).
pub fn private_dir(dir: &Path) -> std::io::Result<()> {
    if dir.as_os_str().is_empty() || dir.exists() {
        return Ok(());
    }
    let mut b = std::fs::DirBuilder::new();
    b.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        b.mode(0o700);
    }
    b.create(dir)
}

/// Writes `text` to a new file at `path` with mode 0600 (parents created as 0700); never
/// overwrites. Atomic (SEAT review N1): a partial file, synced, then hard-linked to `path`, so a
/// crash or a full disk never leaves an empty key behind.
pub fn write_secret(path: &Path, text: &str) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        private_dir(dir)?;
    }
    let mut partial = path.as_os_str().to_owned();
    partial.push(format!(".partial-{}", std::process::id()));
    let partial = PathBuf::from(partial);
    let _ = std::fs::remove_file(&partial);
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    let written = (|| {
        let mut f = o.open(&partial)?;
        std::io::Write::write_all(&mut f, text.as_bytes())?;
        f.sync_all()?;
        std::fs::hard_link(&partial, path)
    })();
    let _ = std::fs::remove_file(&partial);
    written
}

/// A key file made on the first start when it is absent: 32 OS-random bytes as standard base64,
/// prefixed by `kid:` when given. `fresh` (no registry yet) guards the ip_hash key: a
/// missing one next to an existing registry is an error, never a silent new key. Answers
/// whether it was made.
pub fn ensure_key(
    name: &str,
    path: &Path,
    kid: Option<&str>,
    fresh: bool,
) -> Result<bool, ConfigError> {
    if path.exists() {
        return Ok(false);
    }
    if !fresh {
        return Err(ConfigError(format!(
            "{name}: missing, and the registry already exists (a new key would void its data)"
        )));
    }
    let bytes = fi_auth::random_bytes::<32>()
        .map_err(|_| ConfigError(format!("{name}: the random source failed")))?;
    let b64 = fi_auth::b64::std_encode(&bytes);
    let text = kid.map_or_else(|| format!("{b64}\n"), |k| format!("{k}:{b64}\n"));
    write_secret(path, &text).map_err(|_| ConfigError(format!("{name}: cannot be written")))?;
    tracing::info!(key = name, "a key file was made on the first start");
    Ok(true)
}

/// An empty file at `path` with mode 0600 before SQLite opens it (its `-wal` and `-shm` take the
/// database file's mode), so the registry is never world-readable (SEAT review N3).
pub fn create_private_file(path: &Path) -> std::io::Result<()> {
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    o.open(path).map(drop)
}

/// `status.lobbyEndpoint` and a game session's `udpEndpoint` (SEAT_API.md v1.5 §8, §10.2): the
/// `public_address` setting (its port, else `udpPort`); else the host this request reached (the
/// `Host` header's host, validated, never `0.0.0.0`; else the connection's local address; else
/// the bind address; else `127.0.0.1`) with `udpPort`.
pub fn udp_endpoint(settings: &Settings, host: Option<&str>, local: Option<SocketAddr>) -> String {
    let port = settings.udp_port;
    if let Some(c) = settings.public_endpoint.as_deref() {
        return match host_endpoint(c, port) {
            Some(e) => e,
            None => c.to_owned(),
        };
    }
    let hosted = host
        .and_then(|h| host_endpoint(h, port))
        .and_then(|e| e.rsplit_once(':').map(|(h, _)| h.to_owned()));
    if let Some(h) = hosted {
        return format!("{h}:{port}");
    }
    for a in [local, Some(settings.bind)].into_iter().flatten() {
        if !a.ip().is_unspecified() {
            return SocketAddr::new(a.ip().to_canonical(), port).to_string();
        }
    }
    format!("127.0.0.1:{port}")
}

/// A game session's `gameBase` (SEAT_API.md v1.5 §10.2): `http://` (`https://` when a trusted
/// proxy said so, `https`) and the `Host` the player used, its port kept (80 or 443 implied);
/// without a usable `Host`, the connection's local address, then the bind address.
pub fn game_base(
    settings: &Settings,
    host: Option<&str>,
    local: Option<SocketAddr>,
    https: bool,
) -> String {
    let scheme = if https { "https" } else { "http" };
    let default_port = if https { 443 } else { 80 };
    if let Some(e) = host.and_then(|h| host_endpoint(h, default_port)) {
        return format!("{scheme}://{e}");
    }
    for a in [local, Some(settings.bind)].into_iter().flatten() {
        if !a.ip().is_unspecified() {
            return format!(
                "{scheme}://{}",
                SocketAddr::new(a.ip().to_canonical(), a.port())
            );
        }
    }
    format!("{scheme}://127.0.0.1:{}", settings.bind.port())
}

impl Settings {
    /// Whether the address given out is one of the internet: a name or a public IP.
    pub fn open_to_internet(&self) -> bool {
        let Some(at) = self.public_endpoint.as_deref() else {
            return false;
        };
        let host = host_endpoint(at, 1).unwrap_or_else(|| at.to_owned());
        let host = host.rsplit_once(':').map_or(host.as_str(), |(h, _)| h);
        host.trim_matches(['[', ']'])
            .parse()
            .map_or(true, |ip| !is_private_source(ip))
    }
}

/// Whether `ip` is a loopback, private (RFC 1918, RFC 4193), link-local or CGNAT (100.64/10)
/// source: the per-address `register` and `join` buckets do not apply to it (SERVER.md §7).
pub fn is_private_source(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(v4) => {
            let o = v4.octets();
            v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || (o[0] == 100 && (o[1] & 0xc0) == 64)
        }
        IpAddr::V6(v6) => {
            let s = v6.segments()[0];
            v6.is_loopback() || (s & 0xfe00) == 0xfc00 || (s & 0xffc0) == 0xfe80
        }
    }
}
