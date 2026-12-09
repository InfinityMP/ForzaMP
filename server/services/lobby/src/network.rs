//! UDP routing hints (LOBBY_API.md §5 "Network hints", UDP_SOCKET_PROOF.md §6): the canonical
//! routing tuple of an authenticated request's observed address and its `AnnouncePort`, and the
//! candidates the other side of a live grant may try. Memory only, never logged: `Debug` redacts.

use fi_protocol::matchmaking::{AnnouncePort, NetworkCandidate, NetworkCandidateKind};
use std::net::IpAddr;

/// At most this many LAN addresses.
pub const LAN_MAX: usize = 4;

/// A canonical routing tuple: observed IP, selected public port, local bind port, LAN list.
#[derive(Clone, PartialEq, Eq)]
pub struct Tuple {
    /// The authenticated HTTPS edge's observation (canonical unicast).
    pub ip: IpAddr,
    /// The external port when given, else the local port.
    pub public_port: u16,
    /// The local bind port.
    pub local_port: u16,
    /// Canonical, deduplicated LAN addresses, in order.
    pub lan: Vec<IpAddr>,
}

impl std::fmt::Debug for Tuple {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Tuple([REDACTED])")
    }
}

/// A private address a host may announce as LAN: RFC 1918 and link-local IPv4, unique local and
/// link-local IPv6.
pub fn is_lan(ip: &IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_private() || v4.is_link_local(),
        IpAddr::V6(v6) => {
            (v6.segments()[0] & 0xfe00) == 0xfc00 || (v6.segments()[0] & 0xffc0) == 0xfe80
        }
    }
}

fn unicast(ip: IpAddr) -> Option<IpAddr> {
    let ip = ip.to_canonical();
    let bad = ip.is_unspecified()
        || ip.is_multicast()
        || matches!(ip, IpAddr::V4(v4) if v4.is_broadcast());
    (!bad).then_some(ip)
}

/// The refused field of an endpoint.
pub type Field = &'static str;

/// The tuple of `endpoint` as observed from `observed`; the error names the refused field.
pub fn tuple(observed: IpAddr, endpoint: &AnnouncePort) -> Result<Tuple, Field> {
    let ip = unicast(observed).ok_or("endpoint")?;
    if endpoint.port == 0 {
        return Err("endpoint.port");
    }
    // CR-S40: STUN/UPnP external ports are IPv4 measurements.
    if endpoint.external.is_some() && !ip.is_ipv4() {
        return Err("endpoint.external");
    }
    let public_port = endpoint.external.as_ref().map_or(endpoint.port, |e| e.port);
    if public_port == 0 {
        return Err("endpoint.external.port");
    }
    lan(endpoint.lan.as_deref().unwrap_or_default()).map(|lan| Tuple {
        ip,
        public_port,
        local_port: endpoint.port,
        lan,
    })
}

/// Checks and canonicalises a LAN list (≤ 4 private addresses).
pub fn lan(list: &[String]) -> Result<Vec<IpAddr>, Field> {
    if list.len() > LAN_MAX {
        return Err("endpoint.lan");
    }
    let mut out: Vec<IpAddr> = Vec::new();
    for text in list {
        let ip = text
            .trim()
            .parse::<IpAddr>()
            .ok()
            .and_then(unicast)
            .filter(is_lan)
            .ok_or("endpoint.lan")?;
        if !out.contains(&ip) {
            out.push(ip);
        }
    }
    Ok(out)
}

/// The candidates of `target` for a viewer observed at `viewer`: its public destination, plus
/// its LAN addresses at its local port only when both share the observed address.
pub fn candidates(target: &Tuple, viewer: IpAddr) -> Vec<NetworkCandidate> {
    let mut out = vec![NetworkCandidate {
        kind: NetworkCandidateKind::Public,
        ip: target.ip.to_string(),
        port: target.public_port,
    }];
    if target.ip == viewer.to_canonical() {
        for ip in target.lan.iter().take(LAN_MAX) {
            if *ip == target.ip && target.local_port == target.public_port {
                continue;
            }
            out.push(NetworkCandidate {
                kind: NetworkCandidateKind::Lan,
                ip: ip.to_string(),
                port: target.local_port,
            });
        }
    }
    out
}
