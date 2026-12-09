// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-only; see LICENSE and NOTICE.
//! `nat probe` (PLAYER_HOSTED.md §6 M0, §7 "for each connection, record once"): one JSON line
//! with the host's addresses, every STUN server's answer, the NAT kind, the UPnP test mapping
//! (removed again), the CGNAT hint, IPv6 and, with `--idle-check`, how long an idle UDP mapping
//! lives.

use std::net::{IpAddr, SocketAddr};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::nat::MappingKind;
use crate::upnp;

use super::gather;

/// The idle gaps of `--idle-check` (§7: 30/60/120 s).
pub const IDLE_GAPS: [u64; 3] = [30, 60, 120];

#[derive(Clone, Debug)]
pub struct Config {
    pub stun: Vec<String>,
    pub upnp: bool,
    pub port: u16,
    pub idle_gaps: Vec<u64>,
    pub dns_wait: Duration,
    pub stun_wait: Duration,
}

impl Default for Config {
    fn default() -> Config {
        Config {
            stun: crate::nat::DEFAULT_STUN_NAMES.map(String::from).to_vec(),
            upnp: false,
            port: 0,
            idle_gaps: Vec::new(),
            dns_wait: Duration::from_secs(3),
            stun_wait: Duration::from_secs(3),
        }
    }
}

/// The CGNAT hint (§2.2): a router whose own external address is private or shared, or differs
/// from the address STUN sees.
pub fn cgnat(upnp_external: Option<IpAddr>, stun_v4: &[SocketAddr]) -> Value {
    let Some(ext) = upnp_external else {
        return json!({"suspected": Value::Null, "reasons": []});
    };
    let mut reasons: Vec<&str> = Vec::new();
    if upnp::unroutable_external(ext) {
        reasons.push("upnp_external_private_or_shared");
    }
    if let Some(seen) = stun_v4.first()
        && crate::net::norm_ip(seen.ip()) != crate::net::norm_ip(ext)
    {
        reasons.push("upnp_external_differs_from_stun");
    }
    json!({"suspected": !reasons.is_empty(), "reasons": reasons})
}

/// The probe; `(json, ok)`. Only a socket that cannot be opened or Ctrl+C makes it fail.
pub fn run(cfg: &Config, stop: &dyn Fn() -> bool, progress: &mut dyn FnMut(&str)) -> (Value, bool) {
    let start = Instant::now();
    let (socket, dual) = match gather::bind(cfg.port) {
        Ok(s) => s,
        Err(e) => return (super::failure("nat probe", "bind", &e), false),
    };
    let port = socket.local_addr().map_or(0, |a| a.port());
    let lan = gather::lan_v4();
    let v6 = gather::global_v6().filter(|_| dual);

    progress("asking the STUN servers");
    let servers = gather::resolve(&cfg.stun, cfg.dns_wait);
    let stun = gather::stun_round(&socket, dual, &servers, cfg.stun_wait, stop);
    let v4 = stun.mapped_v4();
    let v4_answers = stun
        .answers
        .iter()
        .filter(|a| a.address.is_ipv4() && a.mapped.is_some())
        .count();
    let endpoint_independent = match stun.kind {
        MappingKind::Cone => json!(true),
        MappingKind::Symmetric => json!(false),
        MappingKind::Unknown => Value::Null,
    };
    let prediction = match (stun.kind, stun.step) {
        (MappingKind::Symmetric, Some(s)) => {
            json!(format!("step {s}: the next 32 ports are tried"))
        }
        (MappingKind::Symmetric, None) => json!("none: the ports do not step predictably"),
        _ => Value::Null,
    };

    let mut upnp_json = json!({"tried": false});
    let mut upnp_external = None;
    if cfg.upnp && !stop() {
        progress("asking the router (UPnP)");
        let r = gather::upnp_map(port);
        upnp_external = r.external_ip;
        upnp_json = json!({
            "tried": true,
            "gateway": r.gateway,
            "external": r.external_ip.map(|i| i.to_string()),
            "test_mapping": if r.mapping.is_some() { "mapped" } else if r.map_failed { "failed" } else { "no_gateway" },
        });
        if let Some(m) = r.mapping {
            upnp_json["mapped"] = json!(m.external.to_string());
            upnp_json["removed"] = json!(m.remove());
        }
    }

    let mut out = json!({
        "tool": "nat probe",
        "version": crate::VERSION,
        "ok": true,
        "local": {
            "port": port,
            "dual_stack": dual,
            "lan": lan.map(|a| a.to_string()),
        },
        "stun": stun.to_json(),
        "nat": {
            "kind": stun.kind.label(),
            "endpoint_independent_mapping": endpoint_independent,
            "servers_compared": v4_answers.min(2),
            "mapped": v4.iter().map(|a| a.to_string()).collect::<Vec<_>>(),
            "port_step": stun.step,
            "prediction": prediction,
        },
        "ipv6": {
            "global": v6.is_some(),
            "address": v6.map(|a| a.to_string()),
            "stun_mapped": stun.mapped_v6().map(|a| a.to_string()),
        },
        "upnp": upnp_json,
        "cgnat": cgnat(upnp_external, &v4),
        "idle_check": Value::Null,
    });

    if !cfg.idle_gaps.is_empty() && !stop() {
        out["idle_check"] = idle_check(&socket, dual, &stun, &cfg.idle_gaps, stop, progress);
    }
    let ok = !stop();
    out["ok"] = json!(ok);
    if !ok {
        out["error"] = json!({"step": "interrupted", "message": "stopped by Ctrl+C"});
    }
    out["elapsed_ms"] = json!(start.elapsed().as_millis() as u64);
    (out, ok)
}

/// §7's idle test: after each gap with nothing sent, the first server is asked again from the
/// same socket; a different external port means the NAT dropped the idle mapping.
fn idle_check(
    socket: &std::net::UdpSocket,
    dual: bool,
    stun: &gather::Stun,
    gaps: &[u64],
    stop: &dyn Fn() -> bool,
    progress: &mut dyn FnMut(&str),
) -> Value {
    let Some(server) = stun.first_v4_server() else {
        return json!({"done": false, "reason": "no IPv4 STUN server answered"});
    };
    let Some(mut last) = stun
        .answers
        .iter()
        .find(|a| a.address == server)
        .and_then(|a| a.mapped)
    else {
        return json!({"done": false, "reason": "no IPv4 STUN server answered"});
    };
    let mut steps: Vec<Value> = Vec::new();
    let mut kept_s: u64 = 0;
    let mut expired_after: Option<u64> = None;
    for &gap in gaps {
        progress(&format!("idle check: waiting {gap} s without sending"));
        let until = Instant::now() + Duration::from_secs(gap);
        while let Some(left) = until.checked_duration_since(Instant::now()) {
            if stop() {
                return json!({"done": false, "reason": "interrupted", "steps": steps});
            }
            std::thread::sleep(left.min(Duration::from_millis(250)));
        }
        let now = gather::ask_once(socket, dual, server, stop);
        let same = now.map(|m| m.port() == last.port() && m.ip() == last.ip());
        steps.push(json!({"idle_s": gap, "mapped_port": now.map(|m| m.port()), "same": same}));
        match same {
            Some(true) => kept_s = kept_s.max(gap),
            Some(false) => {
                expired_after.get_or_insert(gap);
            }
            None => {}
        }
        if let Some(m) = now {
            last = m;
        }
    }
    json!({
        "done": true,
        "server": server.to_string(),
        "steps": steps,
        "kept_up_to_s": kept_s,
        "expired_after_s": expired_after,
    })
}
