//! Regression tests of the OD-253 SEAT review (docs/server/od253/SEAT-REVIEW.md I1-I6, N1-N4):
//! correct PINs cost no global cap, the `poll` bucket after authentication, the trusted-proxy
//! client address, an Argon2 refusal that counts nothing, `lobbyEndpoint` from the address the
//! player used, and the accept loop's caps and deadlines. Synthetic names and documentation
//! addresses only.

mod common;

use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{HeaderMap, HeaderValue, Method, Request, StatusCode};
use common::*;
use fi_lobby::clock::FakeClock;
use fi_lobby::config::{
    ClientAddress, ProxyNet, Settings, client_address_mode, client_ip, game_base, loopback_proxies,
    trusted_proxies, udp_endpoint,
};
use fi_lobby::serve::{Limits, run};
use fi_lobby::{App, router};
use fi_registry::Registry;
use http_body_util::BodyExt;
use serde_json::{Value, json};
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tower::ServiceExt;

fn code(v: &Value) -> Option<&str> {
    v["error"]["code"].as_str()
}

async fn sign_in(t: &T, name: &str, pin: &str, ip: &str) -> (StatusCode, Value) {
    t.call(
        Method::POST,
        "/seat/v1/presence",
        None,
        ip,
        Some(json!({"name": name, "pin": pin})),
    )
    .await
}

/// A request from `peer` with extra headers: status and JSON body.
async fn send(
    app: &App,
    method: Method,
    path: &str,
    peer: &str,
    headers: &[(&str, &str)],
    body: Option<Value>,
) -> (StatusCode, Value) {
    let mut b = Request::builder().method(method).uri(path);
    for (k, v) in headers {
        b = b.header(*k, *v);
    }
    let body = match body {
        Some(v) => {
            b = b.header("content-type", "application/json");
            Body::from(serde_json::to_vec(&v).unwrap())
        }
        None => Body::empty(),
    };
    let mut req = b.body(body).unwrap();
    let addr: SocketAddr = format!("{peer}:40000").parse().unwrap();
    req.extensions_mut().insert(ConnectInfo(addr));
    let res = router(app.clone()).oneshot(req).await.unwrap();
    let s = res.status();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    (s, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

fn app_with(settings: Settings) -> App {
    App::new(
        Registry::open_in_memory().unwrap(),
        keys(),
        settings,
        Arc::new(FakeClock::new(T0)),
    )
}

// ---- I1: correct PINs never fill the node's Argon2 hour ----------------------------------------

#[tokio::test]
async fn i1_correct_pins_cost_no_global_verify_and_wrong_ones_do() {
    let t = T::new();
    t.register("Rider", 1, "198.51.100.9").await;
    assert_eq!(
        t.app.verify_runs(),
        0,
        "the registration's sign-in is released"
    );
    for i in 0..20u8 {
        let (s, v) = sign_in(&t, "Rider", PIN, &format!("198.51.100.{}", 20 + i)).await;
        assert_eq!(s, StatusCode::OK, "{v}");
    }
    let (s, _) = t
        .call(
            Method::POST,
            "/seat/v1/sessions",
            None,
            "198.51.100.9",
            Some(json!({"name": "Rider", "pin": PIN})),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED);
    assert_eq!(
        t.app.verify_runs(),
        0,
        "valid accounts can never spend the global cap"
    );
    let (s, v) = sign_in(&t, "Rider", "111112", "203.0.113.5").await;
    assert_eq!((s.as_u16(), code(&v)), (401, Some("PIN_WRONG")));
    let (s, v) = sign_in(&t, "Nobody", "111112", "203.0.113.5").await;
    assert_eq!((s.as_u16(), code(&v)), (404, Some("PROFILE_NOT_FOUND")));
    assert_eq!(
        t.app.verify_runs(),
        2,
        "a wrong PIN and an unknown name count"
    );
}

// ---- I2: the poll bucket after authentication ---------------------------------------------------

#[tokio::test]
async fn i2_poll_counts_only_authenticated_sessions_and_ignores_garbage_ids() {
    let t = T::new();
    t.register("Ann", 1, "198.51.100.1").await;
    let (s, v) = t
        .call(
            Method::POST,
            "/seat/v1/sessions",
            None,
            "198.51.100.1",
            Some(json!({"name": "Ann", "pin": PIN})),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{v}");
    let id = v["sessionId"].as_str().unwrap().to_owned();
    let key = v["sessionKey"].as_str().unwrap().to_owned();
    // A long, random id: 404 before any bucket; nothing remembered.
    let junk = "x".repeat(40 * 1024);
    for i in 0..50 {
        let path = format!("/seat/v1/sessions/{junk}{i}");
        let (s, v) = t.call(Method::GET, &path, None, "203.0.113.7", None).await;
        assert_eq!((s.as_u16(), code(&v)), (404, Some("SESSION_NOT_FOUND")));
        let (s, _) = t
            .call(Method::DELETE, &path, None, "203.0.113.7", None)
            .await;
        assert_eq!(s, StatusCode::NO_CONTENT);
    }
    assert_eq!(t.app.poll_keys(), 0, "garbage ids never enter the bucket");
    // A stranger who knows the id (not the key) cannot spend the session's 60 polls.
    let path = format!("/seat/v1/sessions/{id}");
    for _ in 0..70 {
        let (s, _) = t.call(Method::GET, &path, None, "203.0.113.7", None).await;
        assert_eq!(s, StatusCode::NOT_FOUND);
        let (s, _) = t.get(&path, &"0".repeat(64)).await;
        assert_eq!(s, StatusCode::NOT_FOUND);
    }
    assert_eq!(t.app.poll_keys(), 0);
    let (s, v) = t.get(&path, &key).await;
    assert_eq!(s, StatusCode::OK, "the owner's heartbeat still passes: {v}");
    assert_eq!(t.app.poll_keys(), 1);
    // The owner's own 60 per minute still hold.
    let mut limited = false;
    for _ in 0..60 {
        let (s, _) = t.get(&path, &key).await;
        limited |= s == StatusCode::TOO_MANY_REQUESTS;
    }
    assert!(limited, "poll 60 per minute per session");
}

// ---- I3 / N4: the client address behind a proxy ------------------------------------------------

#[test]
fn i3_the_client_address_modes_and_trusted_proxies() {
    let any: SocketAddr = "0.0.0.0:8140".parse().unwrap();
    let lo: SocketAddr = "127.0.0.1:8140".parse().unwrap();
    let mapped: SocketAddr = "[::ffff:127.0.0.1]:8140".parse().unwrap();
    assert_eq!(
        client_address_mode(None, &any).unwrap(),
        ClientAddress::Peer
    );
    assert!(
        client_address_mode(None, &mapped).is_err(),
        "mapped loopback bind"
    );
    assert_eq!(
        client_address_mode(Some("forwarded"), &lo).unwrap(),
        ClientAddress::Forwarded
    );
    assert_eq!(
        client_address_mode(Some("cf"), &lo).unwrap(),
        ClientAddress::Cf
    );
    assert!(client_address_mode(Some("xff"), &any).is_err());
    assert_eq!(trusted_proxies(None).unwrap(), loopback_proxies());
    let nets = trusted_proxies(Some("10.0.0.0/8, 2001:db8::/32,192.0.2.7")).unwrap();
    assert_eq!(nets.len(), 3);
    assert!(nets[0].contains("10.9.8.7".parse().unwrap()));
    assert!(!nets[0].contains("11.0.0.1".parse().unwrap()));
    assert!(nets[1].contains("2001:db8:1::5".parse().unwrap()));
    assert!(nets[2].contains("192.0.2.7".parse().unwrap()));
    assert!(!nets[2].contains("192.0.2.8".parse().unwrap()));
    assert!(trusted_proxies(Some("10.0.0.0/33")).is_err());
    assert!(trusted_proxies(Some("nope")).is_err());
    assert!(
        ProxyNet::parse("::1")
            .unwrap()
            .contains("::1".parse().unwrap())
    );
    assert!(
        loopback_proxies()[0].contains("::ffff:127.0.0.1".parse().unwrap()),
        "N4: a mapped loopback peer is loopback"
    );
}

fn headers(pairs: &[(&str, &str)]) -> HeaderMap {
    let mut h = HeaderMap::new();
    for (k, v) in pairs {
        h.append(
            axum::http::HeaderName::from_bytes(k.as_bytes()).unwrap(),
            HeaderValue::from_str(v).unwrap(),
        );
    }
    h
}

#[test]
fn i3_forwarded_reads_the_last_untrusted_hop_only_from_a_trusted_proxy() {
    let s = Settings {
        client_address: ClientAddress::Forwarded,
        ..Settings::default()
    };
    let lo: IpAddr = "127.0.0.1".parse().unwrap();
    let mapped: IpAddr = "::ffff:127.0.0.1".parse().unwrap();
    let direct: IpAddr = "203.0.113.9".parse().unwrap();
    let ip = |s: &str| s.parse::<IpAddr>().unwrap();
    // A proxy that appends: the client's own header text is left of the hop the proxy added.
    let h = headers(&[("x-forwarded-for", "192.0.2.1, 198.51.100.4")]);
    assert_eq!(client_ip(&s, lo, &h), ip("198.51.100.4"));
    assert_eq!(client_ip(&s, mapped, &h), ip("198.51.100.4"));
    // Never from a peer that is not a trusted proxy.
    assert_eq!(client_ip(&s, direct, &h), direct);
    // Trusted hops are skipped; two header lines are one list.
    let h = headers(&[
        ("x-forwarded-for", "198.51.100.5"),
        ("x-forwarded-for", "127.0.0.1"),
    ]);
    assert_eq!(client_ip(&s, lo, &h), ip("198.51.100.5"));
    // A malformed hop stops at the peer; no header is the peer.
    let h = headers(&[("x-forwarded-for", "198.51.100.5, garbage")]);
    assert_eq!(client_ip(&s, lo, &h), lo);
    assert_eq!(client_ip(&s, lo, &HeaderMap::new()), lo);
    // A port on the hop is dropped.
    let h = headers(&[("x-forwarded-for", "198.51.100.6:5555")]);
    assert_eq!(client_ip(&s, lo, &h), ip("198.51.100.6"));
    // cf reads CF-Connecting-IP only from a trusted proxy; peer reads no header.
    let cf = Settings {
        client_address: ClientAddress::Cf,
        ..Settings::default()
    };
    let h = headers(&[("cf-connecting-ip", "198.51.100.7")]);
    assert_eq!(client_ip(&cf, lo, &h), ip("198.51.100.7"));
    assert_eq!(client_ip(&cf, direct, &h), direct);
    assert_eq!(client_ip(&Settings::default(), lo, &h), lo);
    // A configured proxy list replaces loopback.
    let lan = Settings {
        client_address: ClientAddress::Cf,
        trusted_proxies: trusted_proxies(Some("10.0.0.2")).unwrap(),
        ..Settings::default()
    };
    assert_eq!(client_ip(&lan, lo, &h), lo);
    assert_eq!(client_ip(&lan, ip("10.0.0.2"), &h), ip("198.51.100.7"));
}

#[tokio::test]
async fn i3_through_a_forwarding_proxy_each_player_has_its_own_limits() {
    let app = app_with(Settings {
        client_address: ClientAddress::Forwarded,
        ..Settings::default()
    });
    let register = |name: &'static str, xff: String| {
        let app = app.clone();
        async move {
            send(
                &app,
                Method::POST,
                "/seat/v1/profiles",
                "127.0.0.1",
                &[("x-forwarded-for", &xff)],
                Some(json!({ "name": name })),
            )
            .await
            .0
        }
    };
    for (i, n) in ["Alpha", "Bravo", "Charlie", "Delta", "Echo", "Foxtrot"]
        .into_iter()
        .enumerate()
    {
        assert_eq!(
            register(n, format!("198.51.100.{}", i + 1)).await,
            StatusCode::CREATED
        );
    }
    // One player behind the proxy, rewriting the left part of the header: still one address.
    for (i, n) in ["Golf", "Hotel", "India", "Juliet", "Kilo"]
        .into_iter()
        .enumerate()
    {
        let xff = format!("192.0.2.{}, 203.0.113.50", i + 1);
        assert_eq!(register(n, xff).await, StatusCode::CREATED);
    }
    assert_eq!(
        register("Lima", "192.0.2.99, 203.0.113.50".into()).await,
        StatusCode::TOO_MANY_REQUESTS
    );
    // A direct peer cannot pick its address with the header.
    let direct = |name: &'static str, xff: &'static str| {
        let app = app.clone();
        async move {
            send(
                &app,
                Method::POST,
                "/seat/v1/profiles",
                "203.0.113.77",
                &[("x-forwarded-for", xff)],
                Some(json!({ "name": name })),
            )
            .await
            .0
        }
    };
    for (n, x) in [
        ("Mike", "198.51.100.71"),
        ("November", "198.51.100.72"),
        ("Oscar", "198.51.100.73"),
        ("Papa", "198.51.100.74"),
        ("Quebec", "198.51.100.75"),
    ] {
        assert_eq!(direct(n, x).await, StatusCode::CREATED);
    }
    assert_eq!(
        direct("Romeo", "198.51.100.76").await,
        StatusCode::TOO_MANY_REQUESTS
    );
}

// ---- I4: an Argon2 refusal counts nothing ------------------------------------------------------

#[tokio::test]
async fn i4_a_busy_argon2_answers_503_and_never_locks_the_pair() {
    let dir = std::env::temp_dir().join(format!("fi-lobby-i4-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let db = dir.join("registry.sqlite");
    {
        let t = T::with_registry(Registry::open(&db).unwrap());
        t.register_only("Rider", "198.51.100.9").await;
        t.app.shut_argon();
        for _ in 0..8 {
            let (s, v) = sign_in(&t, "Rider", "111112", "203.0.113.5").await;
            assert_eq!(
                (s.as_u16(), code(&v)),
                (503, Some("SERVICE_UNAVAILABLE")),
                "{v}"
            );
        }
        let (s, _) = t
            .call(
                Method::DELETE,
                "/seat/v1/profiles/Rider",
                None,
                "203.0.113.5",
                Some(json!({"pin": PIN})),
            )
            .await;
        assert_eq!(s.as_u16(), 503);
        assert_eq!(t.app.verify_runs(), 0, "nothing counted");
    }
    // The same registry after the node recovers: the address was never locked.
    let t = T::with_registry(Registry::open(&db).unwrap());
    let (s, v) = sign_in(&t, "Rider", PIN, "203.0.113.5").await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn i4_verify_abort_takes_the_reserved_wrong_pin_back() {
    let t = T::new();
    t.register_only("Rider", "198.51.100.9").await;
    let mut r = t.app.registry();
    for _ in 0..4 {
        let a = r.verify_begin("Rider", "hash-a", None, T0).unwrap();
        r.verify_abort(&a, "hash-a").unwrap();
    }
    // Four aborted attempts left the pair untouched: five real wrong PINs are still needed.
    for _ in 0..4 {
        r.verify_wrong("rider", "hash-a", T0).unwrap();
    }
    assert!(
        r.verify_begin("Rider", "hash-a", None, T0).is_ok(),
        "the fifth attempt is still allowed"
    );
}

// ---- I5: lobbyEndpoint is the address the player used ------------------------------------------

#[test]
fn i5_the_udp_endpoint_and_game_base_rules() {
    // SEAT_API.md v1.5 §8, §10.2: the host the player used with `udpPort`, never 0.0.0.0.
    let settings = Settings::default();
    let local: SocketAddr = "10.1.2.3:8140".parse().unwrap();
    let e = |host: Option<&str>| udp_endpoint(&settings, host, None);
    assert_eq!(e(Some("10.0.0.5:8140")), "10.0.0.5:8140");
    assert_eq!(e(Some("Node.Example.NET")), "node.example.net:8140");
    assert_eq!(
        e(Some("node.example.net:9000")),
        "node.example.net:8140",
        "the UDP port, never the HTTP one"
    );
    assert_eq!(e(Some("[2001:db8::5]:8140")), "[2001:db8::5]:8140");
    for bad in [
        "0.0.0.0:8140",
        "[::]:8140",
        "bad host",
        "a_b.example",
        "-x.example",
        "x.example:0",
        "x.example:99999",
        "x/y:80",
        "",
        "999.1.1.1:80",
    ] {
        assert_eq!(e(Some(bad)), "127.0.0.1:8140", "{bad}");
    }
    assert_eq!(e(None), "127.0.0.1:8140", "never 0.0.0.0");
    assert_eq!(udp_endpoint(&settings, None, Some(local)), "10.1.2.3:8140");
    let fixed = Settings {
        public_endpoint: Some("lobby.example.org:5200".into()),
        ..Settings::default()
    };
    assert_eq!(
        udp_endpoint(&fixed, Some("10.0.0.5:8140"), None),
        "lobby.example.org:5200"
    );
    let no_port = Settings {
        public_endpoint: Some("lobby.example.org".into()),
        ..Settings::default()
    };
    assert_eq!(udp_endpoint(&no_port, None, None), "lobby.example.org:8140");
    let bound = Settings {
        bind: "10.0.0.9:8140".parse().unwrap(),
        ..Settings::default()
    };
    assert_eq!(udp_endpoint(&bound, None, None), "10.0.0.9:8140");
    // gameBase keeps the HTTP port the player typed.
    assert_eq!(
        game_base(&settings, Some("10.0.0.5:8140"), None, false),
        "http://10.0.0.5:8140"
    );
    assert_eq!(
        game_base(&settings, Some("node.example.net"), None, true),
        "https://node.example.net:443"
    );
    assert_eq!(
        game_base(&settings, None, Some(local), false),
        "http://10.1.2.3:8140"
    );
    assert_eq!(
        game_base(&settings, Some("0.0.0.0:8140"), None, false),
        "http://127.0.0.1:8140"
    );
}

#[tokio::test]
async fn i5_status_answers_the_host_the_request_reached() {
    let app = app_with(Settings::default());
    let status =
        |host: &'static str, peer: &'static str, extra: &'static [(&'static str, &'static str)]| {
            let app = app.clone();
            async move {
                let mut h: Vec<(&str, &str)> = vec![("host", host)];
                h.extend_from_slice(extra);
                let (s, v) = send(&app, Method::GET, "/seat/v1/status", peer, &h, None).await;
                assert_eq!(s, StatusCode::OK, "{v}");
                v["lobbyEndpoint"].as_str().unwrap().to_owned()
            }
        };
    assert_eq!(
        status("10.0.0.5:8140", "10.0.0.20", &[]).await,
        "10.0.0.5:8140"
    );
    assert_eq!(
        status("node.example.net", "10.0.0.20", &[]).await,
        "node.example.net:8140"
    );
    assert_eq!(
        status("0.0.0.0:8140", "10.0.0.20", &[]).await,
        "127.0.0.1:8140"
    );
    // X-Forwarded-Proto is a trusted proxy's word only.
    assert_eq!(
        status(
            "node.example.net",
            "10.0.0.20",
            &[("x-forwarded-proto", "https")]
        )
        .await,
        "node.example.net:8140"
    );
    let tunnel = app_with(Settings {
        client_address: ClientAddress::Cf,
        ..Settings::default()
    });
    let (_, v) = send(
        &tunnel,
        Method::GET,
        "/seat/v1/status",
        "127.0.0.1",
        &[("host", "node.example.net"), ("x-forwarded-proto", "https")],
        None,
    )
    .await;
    assert_eq!(
        v["lobbyEndpoint"], "node.example.net:8140",
        "the UDP port behind a proxy too"
    );
    let fixed = app_with(Settings {
        public_endpoint: Some("lobby.example.org:443".into()),
        ..Settings::default()
    });
    let (_, v) = send(
        &fixed,
        Method::GET,
        "/seat/v1/status",
        "10.0.0.20",
        &[("host", "10.0.0.5:8140")],
        None,
    )
    .await;
    assert_eq!(
        v["lobbyEndpoint"], "lobby.example.org:443",
        "public_address wins"
    );
}

// ---- I6: the accept loop -----------------------------------------------------------------------

async fn listen(router: axum::Router, limits: Limits) -> SocketAddr {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(run(listener, router, limits, std::future::pending()));
    addr
}

fn limits(header_ms: u64, body_ms: u64, per_address: usize) -> Limits {
    Limits {
        max_connections: 8,
        per_address,
        header_read: Duration::from_millis(header_ms),
        body_read: Duration::from_millis(body_ms),
        exempt: Vec::new(),
    }
}

/// Reads until the server closes or `wait` passes: the bytes, and whether it closed.
async fn read_until_close(s: &mut tokio::net::TcpStream, wait: Duration) -> (Vec<u8>, bool) {
    let mut out = Vec::new();
    let mut buf = [0u8; 4096];
    let deadline = tokio::time::Instant::now() + wait;
    loop {
        match tokio::time::timeout_at(deadline, s.read(&mut buf)).await {
            Ok(Ok(0)) | Ok(Err(_)) => return (out, true),
            Ok(Ok(n)) => out.extend_from_slice(&buf[..n]),
            Err(_) => return (out, false),
        }
    }
}

#[tokio::test]
async fn i6_a_silent_connection_is_closed_after_the_header_timeout() {
    let addr = listen(T::new().router, limits(300, 300, 4)).await;
    let mut s = tokio::net::TcpStream::connect(addr).await.unwrap();
    s.write_all(b"GET /ping HTTP/1.1\r\nHost: x\r\n")
        .await
        .unwrap();
    let started = std::time::Instant::now();
    let (_, closed) = read_until_close(&mut s, Duration::from_secs(5)).await;
    assert!(closed, "a request head that never ends is cut");
    assert!(started.elapsed() < Duration::from_secs(3));
}

#[tokio::test]
async fn i6_a_slow_body_is_refused_and_a_long_handler_is_not_cut() {
    let addr = listen(T::new().router, limits(300, 300, 4)).await;
    let mut s = tokio::net::TcpStream::connect(addr).await.unwrap();
    s.write_all(
        b"POST /seat/v1/profiles HTTP/1.1\r\nHost: x\r\ncontent-type: application/json\r\ncontent-length: 100\r\n\r\n{\"na",
    )
    .await
    .unwrap();
    let (bytes, _) = read_until_close(&mut s, Duration::from_secs(3)).await;
    let text = String::from_utf8_lossy(&bytes);
    assert!(text.starts_with("HTTP/1.1 400"), "{text}");
    assert!(text.contains("REQUEST_INVALID"), "{text}");
    // A handler that outlives the header timeout (a long-poll's shape) still answers.
    let slow = axum::Router::new().route(
        "/slow",
        axum::routing::get(|| async {
            tokio::time::sleep(Duration::from_millis(900)).await;
            "held"
        }),
    );
    let addr = listen(slow, limits(300, 300, 4)).await;
    let mut s = tokio::net::TcpStream::connect(addr).await.unwrap();
    s.write_all(b"GET /slow HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n")
        .await
        .unwrap();
    let (bytes, closed) = read_until_close(&mut s, Duration::from_secs(5)).await;
    let text = String::from_utf8_lossy(&bytes);
    assert!(
        closed && text.starts_with("HTTP/1.1 200") && text.ends_with("held"),
        "{text}"
    );
}

#[tokio::test]
async fn i6_connections_are_capped_per_address_and_in_total() {
    let addr = listen(T::new().router, limits(5_000, 5_000, 2)).await;
    let _a = tokio::net::TcpStream::connect(addr).await.unwrap();
    let _b = tokio::net::TcpStream::connect(addr).await.unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    let mut c = tokio::net::TcpStream::connect(addr).await.unwrap();
    let (_, closed) = read_until_close(&mut c, Duration::from_secs(2)).await;
    assert!(
        closed,
        "the third connection of one address is dropped at once"
    );
    drop(_a);
    tokio::time::sleep(Duration::from_millis(100)).await;
    let mut d = tokio::net::TcpStream::connect(addr).await.unwrap();
    d.write_all(b"GET /ping HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n")
        .await
        .unwrap();
    let (bytes, _) = read_until_close(&mut d, Duration::from_secs(3)).await;
    assert!(String::from_utf8_lossy(&bytes).starts_with("HTTP/1.1 204"));
    // The total: past max_connections a new connection waits for a slot.
    let mut total = limits(5_000, 5_000, 64);
    total.max_connections = 2;
    let addr = listen(T::new().router, total).await;
    let _x = tokio::net::TcpStream::connect(addr).await.unwrap();
    let _y = tokio::net::TcpStream::connect(addr).await.unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    let mut z = tokio::net::TcpStream::connect(addr).await.unwrap();
    z.write_all(b"GET /ping HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n")
        .await
        .unwrap();
    let (bytes, _) = read_until_close(&mut z, Duration::from_millis(500)).await;
    assert!(bytes.is_empty(), "no answer while both slots are held");
    drop(_x);
    let (bytes, _) = read_until_close(&mut z, Duration::from_secs(3)).await;
    assert!(
        String::from_utf8_lossy(&bytes).starts_with("HTTP/1.1 204"),
        "served once a slot frees"
    );
}

#[tokio::test]
async fn i6_trusted_proxies_are_not_capped_per_address() {
    let mut l = limits(5_000, 5_000, 1);
    l.exempt = loopback_proxies();
    let addr = listen(T::new().router, l).await;
    let _a = tokio::net::TcpStream::connect(addr).await.unwrap();
    let mut b = tokio::net::TcpStream::connect(addr).await.unwrap();
    b.write_all(b"GET /ping HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n")
        .await
        .unwrap();
    let (bytes, _) = read_until_close(&mut b, Duration::from_secs(3)).await;
    assert!(String::from_utf8_lossy(&bytes).starts_with("HTTP/1.1 204"));
}
