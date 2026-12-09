// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-only; see LICENSE and NOTICE.
//! The NAT test tool on loopback only (never the Internet): punch and echo between two local
//! sockets, a wrong code refused, the echo answerer, and the probe with STUN unreachable.

use std::net::{SocketAddr, UdpSocket};
use std::time::{Duration, Instant};

use lobby_engine::nat::MappingKind;
use lobby_engine::natprobe::code::Code;
use lobby_engine::natprobe::frame::Key;
use lobby_engine::natprobe::punch::{self, Config, Outcome, Peer, PeerSource};
use lobby_engine::natprobe::token::Candidates;
use lobby_engine::natprobe::{gather, probe};
use serde_json::Value;

fn key(code: &str) -> Key {
    Key::from_code(&Code::parse(code).unwrap())
}

fn cfg(code: &str, echo_s: u64) -> Config {
    Config {
        key: key(code),
        punch_for: Duration::from_secs(3),
        echo_for: Duration::from_secs(echo_s),
        wait_for_peer: Duration::from_secs(5),
        keepalive: None,
    }
}

fn socket() -> (UdpSocket, bool, SocketAddr) {
    let (s, dual) = gather::bind(0).unwrap();
    let port = s.local_addr().unwrap().port();
    (s, dual, SocketAddr::from(([127, 0, 0, 1], port)))
}

fn lan_token(at: SocketAddr) -> Peer {
    let c = Candidates {
        lan: vec![at],
        nat: MappingKind::Unknown,
        ..Candidates::default()
    };
    Peer::parse(&c.encode()).unwrap()
}

fn run(s: &UdpSocket, dual: bool, c: &Config, p: PeerSource) -> Outcome {
    punch::session(s, dual, c, p, &|| false, &mut |_| {})
}

fn check_connected(o: &Outcome, path: &str) {
    assert!(o.ok, "failed: {:?}", o.error);
    let f = &o.fields;
    assert_eq!(f["path"], path);
    let e = &f["echo"];
    assert!(e["sent"].as_u64().unwrap() >= 10, "{e}");
    assert_eq!(e["lost"], 0, "{e}");
    assert_eq!(e["size_failed"], false);
    assert_eq!(e["largest_ok"], 1444);
    assert!(e["rtt_ms"]["p50"].is_number());
    assert!(f["connect_ms"].as_u64().unwrap() < 2_000);
    assert!(!f.to_string().contains("ABCD2345"), "the code never shows");
}

#[test]
fn two_sockets_punch_and_echo_over_the_lan_candidate() {
    let (a, a_dual, a_at) = socket();
    let (b, b_dual, b_at) = socket();
    let began = Instant::now();
    let (oa, ob) = std::thread::scope(|s| {
        let ta = s.spawn(|| {
            run(
                &a,
                a_dual,
                &cfg("ABCD-2345", 2),
                PeerSource::Known(lan_token(b_at)),
            )
        });
        let ob = run(
            &b,
            b_dual,
            &cfg("abcd2345", 2),
            PeerSource::Known(lan_token(a_at)),
        );
        (ta.join().unwrap(), ob)
    });
    check_connected(&oa, "lan");
    check_connected(&ob, "lan");
    assert!(oa.fields["echo"]["answered_for_peer"].as_u64().unwrap() > 20);
    assert!(began.elapsed() < Duration::from_secs(10));
}

#[test]
fn a_side_without_the_token_learns_the_peer_from_its_punch() {
    let (a, a_dual, a_at) = socket();
    let (b, b_dual, _) = socket();
    let (_keep, never) = std::sync::mpsc::channel::<String>();
    let (oa, ob) = std::thread::scope(|s| {
        let ta = s.spawn(|| run(&a, a_dual, &cfg("ABCD-2345", 1), PeerSource::Later(never)));
        let ob = run(
            &b,
            b_dual,
            &cfg("ABCD-2345", 1),
            PeerSource::Known(lan_token(a_at)),
        );
        (ta.join().unwrap(), ob)
    });
    check_connected(&ob, "lan");
    check_connected(&oa, "lan");
}

#[test]
fn a_wrong_code_never_connects() {
    let (a, a_dual, a_at) = socket();
    let (b, b_dual, b_at) = socket();
    let short = |code| Config {
        punch_for: Duration::from_secs(1),
        ..cfg(code, 1)
    };
    let (oa, ob) = std::thread::scope(|s| {
        let ta = s.spawn(|| {
            run(
                &a,
                a_dual,
                &short("ABCD-2345"),
                PeerSource::Known(lan_token(b_at)),
            )
        });
        let ob = run(
            &b,
            b_dual,
            &short("ABCD-2346"),
            PeerSource::Known(lan_token(a_at)),
        );
        (ta.join().unwrap(), ob)
    });
    for o in [oa, ob] {
        assert!(!o.ok);
        assert_eq!(o.error.unwrap().0, "punch");
    }
}

#[test]
fn punch_against_the_echo_answerer_by_address() {
    let (e, e_dual, e_at) = socket();
    let (p, p_dual, _) = socket();
    let (served, o) = std::thread::scope(|s| {
        let te = s.spawn(|| {
            punch::serve_echo(
                &e,
                e_dual,
                &key("ZZZZ-2222"),
                Duration::from_secs(4),
                &|| false,
                &mut |_| {},
            )
        });
        let o = run(
            &p,
            p_dual,
            &cfg("ZZZZ-2222", 1),
            PeerSource::Known(Peer::Direct(e_at)),
        );
        (te.join().unwrap(), o)
    });
    check_connected(&o, "direct");
    assert!(served["echoes_answered"].as_u64().unwrap() > 20, "{served}");
    assert_eq!(served["sources"].as_array().unwrap().len(), 1);
}

#[test]
fn probe_with_stun_unreachable_says_unknown_in_bounded_time() {
    let closed = {
        let s = UdpSocket::bind("127.0.0.1:0").unwrap();
        s.local_addr().unwrap()
    };
    let cfg = probe::Config {
        stun: vec![closed.to_string(), "no-such-host.invalid:3478".into()],
        stun_wait: Duration::from_millis(1500),
        dns_wait: Duration::from_millis(1500),
        ..probe::Config::default()
    };
    let began = Instant::now();
    let (out, ok) = probe::run(&cfg, &|| false, &mut |_| {});
    assert!(ok);
    assert!(began.elapsed() < Duration::from_secs(6));
    assert_eq!(out["tool"], "nat probe");
    assert_eq!(out["nat"]["kind"], "unknown");
    assert_eq!(out["nat"]["endpoint_independent_mapping"], Value::Null);
    assert_eq!(out["upnp"]["tried"], false);
    assert_eq!(out["cgnat"]["suspected"], Value::Null);
    assert_eq!(out["idle_check"], Value::Null);
    let stun = out["stun"].as_array().unwrap();
    assert_eq!(stun[0]["error"], "no_answer");
    assert_eq!(stun[0]["address"], closed.to_string());
    assert!(stun.iter().any(|s| s["error"] == "dns"), "{out}");
    for key in ["local", "ipv6", "elapsed_ms"] {
        assert!(!out[key].is_null(), "{key}");
    }
    // one JSON line
    assert!(!out.to_string().contains('\n'));
}
