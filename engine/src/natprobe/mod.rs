// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-only; see LICENSE and NOTICE.
//! `forzamp-server nat <probe|punch|echo>`: the NAT test tool of PLAYER_HOSTED.md §6 (M0) and
//! §7, built from the engine's own `stun`, `nat` and `upnp` pieces. How to run it:
//! `docs/design/NAT_TEST_HOWTO.md`.
//!
//! ```text
//! nat probe [--stun host:port]... [--upnp] [--port N] [--idle-check]
//! nat punch [--code XXXX-XXXX] [--peer <token|ip:port>] [--stun host:port]... [--upnp] [--port N] [--seconds S]
//! nat echo  [--code XXXX-XXXX] [--port N] [--upnp] [--stun host:port]... [--seconds S]
//! ```
//!
//! Standard output is one JSON line; progress, the token to share and prompts go to standard
//! error. Exit 0 ok, 1 failed (the JSON's `error.step` names the step), 2 bad arguments. The
//! room code never appears in the JSON.

pub mod code;
pub mod frame;
pub mod gather;
pub mod probe;
pub mod punch;
pub mod stop;
pub mod token;

use std::io::{BufRead, Write};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use code::Code;
use token::Candidates;

pub const EXIT_OK: i32 = 0;
pub const EXIT_FAILED: i32 = 1;
pub const EXIT_BAD_ARGUMENTS: i32 = 2;

const USAGE: &str = "usage:
  forzamp-server nat probe [--stun host:port]... [--upnp] [--port N] [--idle-check]
  forzamp-server nat punch [--code XXXX-XXXX] [--peer <token|ip:port>] [--stun host:port]... [--upnp] [--port N] [--seconds S]
  forzamp-server nat echo  [--code XXXX-XXXX] [--port N] [--upnp] [--stun host:port]... [--seconds S]
(see docs/design/NAT_TEST_HOWTO.md)";

/// The JSON of a failed step.
pub fn failure(tool: &str, step: &str, message: &str) -> Value {
    json!({"tool": tool, "version": crate::VERSION, "ok": false,
           "error": {"step": step, "message": message}})
}

fn emit(v: &Value) {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{v}");
    let _ = out.flush();
}

fn say(line: &str) {
    let _ = writeln!(std::io::stderr().lock(), "nat: {line}");
}

/// The parsed flags of any of the three commands.
#[derive(Debug, Default)]
struct Args {
    stun: Vec<String>,
    upnp: bool,
    port: Option<u16>,
    idle_check: bool,
    code: Option<Code>,
    peer: Option<String>,
    seconds: Option<u64>,
}

fn parse(cmd: &str, args: &[String]) -> Result<Args, String> {
    let mut a = Args::default();
    let mut it = args.iter();
    while let Some(flag) = it.next() {
        let mut value = |name: &str| it.next().cloned().ok_or(format!("{name} needs a value"));
        let allowed = match flag.as_str() {
            "--stun" | "--upnp" | "--port" => true,
            "--idle-check" => cmd == "probe",
            "--code" | "--seconds" => cmd != "probe",
            "--peer" => cmd == "punch",
            _ => false,
        };
        if !allowed {
            return Err(format!("nat {cmd}: unknown argument {flag}"));
        }
        match flag.as_str() {
            "--stun" => {
                let v = value("--stun")?;
                if v.eq_ignore_ascii_case("none") {
                    a.stun.push(String::new());
                } else if !v.contains(':') || v.len() > 255 {
                    return Err(format!("--stun takes host:port, not {v}"));
                } else {
                    a.stun.push(v);
                }
                if a.stun.len() > gather::MAX_SERVERS {
                    return Err(format!("at most {} --stun servers", gather::MAX_SERVERS));
                }
            }
            "--upnp" => a.upnp = true,
            "--idle-check" => a.idle_check = true,
            "--port" => {
                let v = value("--port")?;
                a.port = Some(
                    v.parse()
                        .map_err(|_| format!("--port takes 0-65535, not {v}"))?,
                );
            }
            "--code" => {
                // the value is never echoed back: it is the secret
                let v = value("--code")?;
                a.code = Some(Code::parse(&v).ok_or(
                    "--code takes 8 characters like ABCD-2345 (no 0, O, 1 or I)".to_string(),
                )?);
            }
            "--peer" => a.peer = Some(value("--peer")?),
            "--seconds" => {
                let v = value("--seconds")?;
                let s: u64 = v
                    .parse()
                    .map_err(|_| format!("--seconds takes a number, not {v}"))?;
                let (lo, hi) = if cmd == "echo" { (10, 3600) } else { (5, 120) };
                if !(lo..=hi).contains(&s) {
                    return Err(format!("--seconds takes {lo} to {hi}"));
                }
                a.seconds = Some(s);
            }
            _ => unreachable!("checked above"),
        }
    }
    // `--stun none` alone: no STUN at all
    if a.stun.iter().any(String::is_empty) {
        if a.stun.len() > 1 {
            return Err("--stun none goes alone".into());
        }
    } else if a.stun.is_empty() {
        a.stun = crate::nat::DEFAULT_STUN_NAMES.map(String::from).to_vec();
    }
    a.stun.retain(|s| !s.is_empty());
    Ok(a)
}

/// `forzamp-server nat …`; the exit code.
pub fn main(args: &[String]) -> i32 {
    let Some(cmd) = args.first().map(String::as_str) else {
        say(USAGE);
        return EXIT_BAD_ARGUMENTS;
    };
    if !matches!(cmd, "probe" | "punch" | "echo") {
        say(USAGE);
        return EXIT_BAD_ARGUMENTS;
    }
    let a = match parse(cmd, &args[1..]) {
        Ok(a) => a,
        Err(e) => {
            say(&e);
            say(USAGE);
            emit(&failure(&format!("nat {cmd}"), "arguments", &e));
            return EXIT_BAD_ARGUMENTS;
        }
    };
    stop::install();
    let (out, ok) = match cmd {
        "probe" => {
            let cfg = probe::Config {
                stun: a.stun,
                upnp: a.upnp,
                port: a.port.unwrap_or(0),
                idle_gaps: if a.idle_check {
                    probe::IDLE_GAPS.to_vec()
                } else {
                    Vec::new()
                },
                ..probe::Config::default()
            };
            probe::run(&cfg, &stop::requested, &mut |l| say(l))
        }
        "punch" => punch_cli(a),
        _ => echo_cli(a),
    };
    emit(&out);
    if ok { EXIT_OK } else { EXIT_FAILED }
}

fn code_or_new(given: Option<Code>) -> Option<Code> {
    match given {
        Some(c) => Some(c),
        None => {
            let c = Code::generate()?;
            say(&format!(
                "your code is {} (tell it to your friend privately; both sides use the same code)",
                c.display()
            ));
            Some(c)
        }
    }
}

/// What the gathering found: the candidates and the parts the JSON reports.
struct Gathered {
    candidates: Candidates,
    stun: gather::Stun,
    mapping: Option<gather::Mapping>,
    upnp: Value,
    port: u16,
}

fn gather_all(socket: &std::net::UdpSocket, dual: bool, a: &Args) -> Gathered {
    let port = socket.local_addr().map_or(0, |x| x.port());
    say("gathering your addresses (STUN)");
    let servers = gather::resolve(&a.stun, Duration::from_secs(3));
    let stun = gather::stun_round(
        socket,
        dual,
        &servers,
        Duration::from_secs(3),
        &stop::requested,
    );
    let mut upnp = json!({"tried": false});
    let mut mapping = None;
    if a.upnp && !stop::requested() {
        say("asking the router for a port (UPnP)");
        let r = gather::upnp_map(port);
        upnp = json!({"tried": true, "gateway": r.gateway,
                      "external": r.external_ip.map(|i| i.to_string()),
                      "mapped": r.mapping.as_ref().map(|m| m.external.to_string())});
        mapping = r.mapping;
    }
    let candidates = Candidates {
        lan: gather::lan_v4()
            .map(|ip| std::net::SocketAddr::from((ip, port)))
            .into_iter()
            .collect(),
        stun: stun.mapped_v4(),
        upnp: mapping.as_ref().map(|m| m.external),
        v6: gather::global_v6()
            .filter(|_| dual)
            .map(|ip| std::net::SocketAddr::from((ip, port))),
        nat: stun.kind,
        step: stun.step,
    };
    Gathered {
        candidates,
        stun,
        mapping,
        upnp,
        port,
    }
}

/// Lines from standard input on a thread of their own (a blocking read cannot be bounded).
fn stdin_lines() -> std::sync::mpsc::Receiver<String> {
    let (tx, rx) = std::sync::mpsc::channel();
    let _ = std::thread::Builder::new()
        .name("fi-nat-stdin".into())
        .spawn(move || {
            for line in std::io::stdin().lock().lines().take(16) {
                let Ok(line) = line else { return };
                if tx.send(line).is_err() {
                    return;
                }
            }
        });
    rx
}

fn punch_cli(a: Args) -> (Value, bool) {
    let tool = "nat punch";
    let start = Instant::now();
    let peer = match a.peer.as_deref().map(punch::Peer::parse).transpose() {
        Ok(p) => p,
        Err(e) => return (failure(tool, "peer_token", &e), false),
    };
    let Some(code) = code_or_new(a.code.clone()) else {
        return (
            failure(tool, "code", "no random source for a new code"),
            false,
        );
    };
    let (socket, dual) = match gather::bind(a.port.unwrap_or(0)) {
        Ok(s) => s,
        Err(e) => return (failure(tool, "bind", &e), false),
    };
    let g = gather_all(&socket, dual, &a);
    say(&format!(
        "your token (send it to your friend; it holds your addresses, not the code):\n{}",
        g.candidates.encode()
    ));
    let source = match peer {
        Some(p) => punch::PeerSource::Known(p),
        None => {
            say("paste your friend's token and press Enter (waiting up to 10 minutes)");
            punch::PeerSource::Later(stdin_lines())
        }
    };
    let cfg = punch::Config {
        key: frame::Key::from_code(&code),
        punch_for: Duration::from_secs(20),
        echo_for: Duration::from_secs(a.seconds.unwrap_or(20)),
        wait_for_peer: Duration::from_secs(600),
        keepalive: g.stun.first_v4_server(),
    };
    let outcome = punch::session(&socket, dual, &cfg, source, &stop::requested, &mut |l| {
        say(l)
    });
    let removed = g.mapping.map(gather::Mapping::remove);
    let mut out = json!({
        "tool": tool,
        "version": crate::VERSION,
        "ok": outcome.ok,
        "local": {"port": g.port, "dual_stack": dual, "candidates": g.candidates.to_json()},
        "stun": g.stun.to_json(),
        "upnp": g.upnp,
    });
    if let Some(r) = removed {
        out["upnp"]["removed"] = json!(r);
    }
    if let (Value::Object(o), Value::Object(f)) = (&mut out, outcome.fields) {
        o.extend(f);
    }
    if let Some((step, message)) = outcome.error {
        out["error"] = json!({"step": step, "message": message});
    }
    out["elapsed_ms"] = json!(start.elapsed().as_millis() as u64);
    (out, outcome.ok)
}

fn echo_cli(a: Args) -> (Value, bool) {
    let tool = "nat echo";
    let start = Instant::now();
    let Some(code) = code_or_new(a.code.clone()) else {
        return (
            failure(tool, "code", "no random source for a new code"),
            false,
        );
    };
    let (socket, dual) = match gather::bind(a.port.unwrap_or(8142)) {
        Ok(s) => s,
        Err(e) => return (failure(tool, "bind", &e), false),
    };
    let g = gather_all(&socket, dual, &a);
    let run_for = a.seconds.unwrap_or(600);
    say(&format!(
        "answering on UDP port {} for {run_for} s (Ctrl+C ends it). Your friend runs\n  nat punch --code <the code> --peer <this token, or your public ip>:{}\n{}",
        g.port,
        g.candidates.upnp.map_or(g.port, |m| m.port()),
        g.candidates.encode()
    ));
    let served = punch::serve_echo(
        &socket,
        dual,
        &frame::Key::from_code(&code),
        Duration::from_secs(run_for),
        &stop::requested,
        &mut |l| say(l),
    );
    let removed = g.mapping.map(gather::Mapping::remove);
    let mut out = json!({
        "tool": tool,
        "version": crate::VERSION,
        "ok": true,
        "local": {"port": g.port, "dual_stack": dual, "candidates": g.candidates.to_json()},
        "stun": g.stun.to_json(),
        "nat": g.stun.kind.label(),
        "upnp": g.upnp,
        "served": served,
        "elapsed_ms": start.elapsed().as_millis() as u64,
    });
    if let Some(r) = removed {
        out["upnp"]["removed"] = json!(r);
    }
    (out, true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn arguments() {
        let a = parse("probe", &s(&["--upnp", "--idle-check", "--port", "5000"])).unwrap();
        assert!(a.upnp && a.idle_check && a.port == Some(5000));
        assert_eq!(a.stun.len(), 2, "the two default servers");
        assert!(
            parse("probe", &s(&["--stun", "none"]))
                .unwrap()
                .stun
                .is_empty()
        );
        assert!(parse("probe", &s(&["--stun", "none", "--stun", "a:1"])).is_err());
        assert!(parse("probe", &s(&["--code", "ABCD-2345"])).is_err());
        assert!(parse("echo", &s(&["--peer", "1.2.3.4:5"])).is_err());
        assert!(parse("punch", &s(&["--idle-check"])).is_err());
        assert!(parse("punch", &s(&["--port"])).is_err());
        assert!(parse("punch", &s(&["--seconds", "500"])).is_err());
        let e = parse("punch", &s(&["--code", "ABCD-234O"])).unwrap_err();
        assert!(!e.contains("234O"), "the code is never echoed: {e}");
        assert_eq!(main(&s(&["nope"])), EXIT_BAD_ARGUMENTS);
        assert_eq!(main(&[]), EXIT_BAD_ARGUMENTS);
    }
}
