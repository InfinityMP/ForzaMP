//! `forzamp-server check` (SERVER.md §10 "`check` in detail", §7.1): the arguments, a missing
//! data folder, the binds, UPnP off, the running path against a held `server.lock` with a stub
//! status server. Never the real router: UPnP is off or a quiet loopback "gateway".

use fi_node::check::{self, CheckArgs};
use fi_node::data;
use fi_protocol::admin::{AdminData, AdminPorts, AdminStatus, CheckReport};
use std::io::{Read as _, Write as _};
use std::net::{SocketAddr, TcpListener, UdpSocket};
use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

fn args(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| (*s).to_owned()).collect()
}

fn parsed(list: &[&str]) -> CheckArgs {
    check::parse(&args(list)).unwrap()
}

/// A port no one holds now, TCP and UDP on loopback.
fn free_port() -> u16 {
    loop {
        let t = TcpListener::bind("127.0.0.1:0").unwrap();
        let p = t.local_addr().unwrap().port();
        if UdpSocket::bind(("127.0.0.1", p)).is_ok() {
            return p;
        }
    }
}

fn run(list: &[&str]) -> CheckReport {
    check::check(&parsed(list), &AtomicBool::new(false)).unwrap()
}

#[test]
fn bad_arguments_are_exit_2() {
    assert_eq!(check::cli(&args(&["--bogus"])), 2);
    assert_eq!(check::cli(&args(&["--port", "0", "--json"])), 2);
    assert_eq!(check::cli(&args(&["--port"])), 2);
    assert_eq!(check::cli(&args(&["--name", "Club"])), 2);
    assert_eq!(check::cli(&args(&["--json", "--json"])), 2);
    assert!(check::parse(&args(&["--games", "fh2"])).is_err());
    let a = parsed(&[
        "--data=/x",
        "--port",
        "9000",
        "--bind",
        "127.0.0.1",
        "--no-upnp",
        "--json",
    ]);
    assert!(a.json && a.host.no_upnp);
    assert_eq!(a.host.port, Some(9000));
}

#[test]
fn a_data_path_that_is_a_file_is_exit_4() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("file");
    std::fs::write(&file, "x").unwrap();
    let f = check::check(
        &parsed(&["--data", file.to_str().unwrap(), "--no-upnp"]),
        &AtomicBool::new(false),
    )
    .unwrap_err();
    assert_eq!(f.exit, 4);
    assert_eq!(
        check::cli(&args(&[
            "--data",
            file.to_str().unwrap(),
            "--no-upnp",
            "--json"
        ])),
        4
    );
}

#[test]
fn a_missing_folder_uses_the_defaults_and_creates_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("not-yet");
    let port = free_port().to_string();
    let r = run(&[
        "--data",
        data.to_str().unwrap(),
        "--port",
        &port,
        "--bind",
        "127.0.0.1",
        "--no-upnp",
    ]);
    assert!(!data.exists(), "check created the data folder");
    assert!(!r.running && !r.data_exists);
    assert_eq!(r.bind, "127.0.0.1");
    let binds = r.binds.unwrap();
    assert_eq!(binds.tcp.state, "ok", "{binds:?}");
    assert_eq!(binds.udp.state, "ok", "{binds:?}");
    // LAN discovery is on by default: its port is tried (8141 may be held by a server here).
    let lan = binds.lan.expect("lan discovery on by default");
    assert_eq!(lan.port, 8141);
    assert!(["ok", "in_use"].contains(&lan.state.as_str()), "{lan:?}");
}

#[test]
fn a_busy_tcp_port_is_in_use_and_the_settings_come_from_server_toml() {
    let dir = tempfile::tempdir().unwrap();
    let busy = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = busy.local_addr().unwrap().port();
    let lan = free_port();
    std::fs::write(
        dir.path().join("server.toml"),
        format!("port = {port}\nbind = \"127.0.0.1\"\nupnp = false\nlan_discovery_port = {lan}\n"),
    )
    .unwrap();
    let r = run(&["--data", dir.path().to_str().unwrap()]);
    assert!(!r.running && r.data_exists);
    assert_eq!(r.port, port);
    let b = r.binds.clone().unwrap();
    assert_eq!(b.tcp.state, "in_use", "{b:?}");
    assert!(b.tcp.message.is_some());
    assert_eq!(
        b.lan.as_ref().map(|l| (l.port, l.state.as_str())),
        Some((lan, "ok"))
    );
    // Nothing was created in the folder (no server.lock either).
    let names: Vec<_> = std::fs::read_dir(dir.path())
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(names, ["server.toml"]);
    let text = check::text(&r).join("\n");
    assert!(text.contains(&format!("TCP {port}: in use")), "{text}");
    // Released: the port is free again for the listener's owner only, and a UDP bind still works.
    drop(busy);
    let again = run(&["--data", dir.path().to_str().unwrap(), "--no-lan-discovery"]);
    let b = again.binds.unwrap();
    assert_eq!((b.tcp.state.as_str(), b.lan), ("ok", None));
    // A server.toml that does not parse is exit 2, as for host.
    std::fs::write(dir.path().join("server.toml"), "port = [\n").unwrap();
    let f = check::check(
        &parsed(&["--data", dir.path().to_str().unwrap()]),
        &AtomicBool::new(false),
    )
    .unwrap_err();
    assert_eq!(f.exit, 2);
}

#[test]
fn no_upnp_is_the_off_object_and_sends_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let port = free_port();
    // A loopback "gateway" that must hear nothing.
    let quiet = UdpSocket::bind("127.0.0.1:0").unwrap();
    quiet.set_nonblocking(true).unwrap();
    let ssdp = quiet.local_addr().unwrap();
    let a = parsed(&[
        "--data",
        dir.path().to_str().unwrap(),
        "--port",
        &port.to_string(),
        "--bind",
        "127.0.0.1",
        "--no-upnp",
        "--no-lan-discovery",
    ]);
    let r = check::check_with(&a, &AtomicBool::new(false), &|p| fi_node::upnp::Config {
        relay: None,
        port: p,
        ssdp,
        search_wait: Duration::from_millis(200),
        retry: Duration::from_secs(300),
        console: false,
    })
    .unwrap();
    let u = r.upnp.clone().unwrap();
    assert!(!u.enabled);
    assert!(u.mappings.iter().all(|m| m.state == "off"));
    assert_eq!((u.gateway, u.external_address, u.error), (None, None, None));
    let mut buf = [0u8; 64];
    assert!(quiet.recv_from(&mut buf).is_err(), "something was sent");
    let json = serde_json::to_value(&r).unwrap();
    assert_eq!(json["running"], false);
    assert_eq!(json["binds"]["tcp"]["state"], "ok");
    assert_eq!(json["binds"]["lan"], serde_json::Value::Null);
    assert_eq!(json["upnp"]["enabled"], false);
    assert!(check::text(&r).join("\n").contains("UPnP is off"));
}

#[test]
fn upnp_on_with_no_gateway_settles_and_says_forward_by_hand() {
    let dir = tempfile::tempdir().unwrap();
    let port = free_port();
    let quiet = UdpSocket::bind("127.0.0.1:0").unwrap();
    let ssdp = quiet.local_addr().unwrap();
    let a = parsed(&[
        "--data",
        dir.path().to_str().unwrap(),
        "--port",
        &port.to_string(),
        "--bind",
        "127.0.0.1",
        "--no-lan-discovery",
    ]);
    let r = check::check_with(&a, &AtomicBool::new(false), &|p| fi_node::upnp::Config {
        relay: None,
        port: p,
        ssdp,
        search_wait: Duration::from_millis(200),
        retry: Duration::from_secs(300),
        console: false,
    })
    .unwrap();
    let u = r.upnp.clone().unwrap();
    assert!(u.enabled);
    assert_eq!(u.error.as_deref(), Some("no_gateway"));
    let text = check::text(&r).join("\n");
    assert!(
        text.contains(&format!(
            "UPnP: the router did not forward port {port} (no_gateway); to play over the internet, forward TCP and UDP {port} to this PC by hand."
        )),
        "{text}"
    );
}

/// A stub management API: one answer per connection, the token checked.
fn stub_status(token: &'static str, status: AdminStatus) -> u16 {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for s in l.incoming() {
            let Ok(mut s) = s else { break };
            let mut got = Vec::new();
            let mut chunk = [0u8; 1024];
            while !got.windows(4).any(|w| w == b"\r\n\r\n") {
                let n = s.read(&mut chunk).unwrap_or(0);
                if n == 0 {
                    break;
                }
                got.extend_from_slice(&chunk[..n]);
            }
            let head = String::from_utf8_lossy(&got).to_string();
            let (code, body) = if !head.starts_with("GET /admin/v1/status ") {
                (404, "{}".to_owned())
            } else if head.contains(&format!("Authorization: Bearer {token}\r\n")) {
                (200, serde_json::to_string(&status).unwrap())
            } else {
                (401, "{}".to_owned())
            };
            let _ = write!(
                s,
                "HTTP/1.1 {code} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            );
        }
    });
    port
}

fn status_of(port: u16) -> AdminStatus {
    AdminStatus {
        version: "0.0.0-test".into(),
        protocol: 1,
        boot_id: "boot".into(),
        started_at: 1,
        name: "Test".into(),
        games: vec![],
        games_refused: vec![],
        ports: AdminPorts {
            http: port,
            udp: port,
            lan: Some(8141),
        },
        capacity: 16,
        seated: 0,
        queued: 0,
        lobbies: Default::default(),
        upnp: fi_node::upnp::Upnp::off(port).status(),
        data: AdminData {
            registry_bytes: 0,
            game_bytes: 0,
            registry_schema: 0,
            game_schema: 0,
            game_soft_limit_bytes: 0,
        },
        last_backup_at: None,
    }
}

fn write_run(dir: &Path, http: u16) {
    std::fs::write(
        dir.join("run.json"),
        format!("{{\"pid\":4242,\"http\":{http},\"udp\":{http},\"version\":\"x\",\"protocol\":1,\"bootId\":\"b\",\"startedAt\":1}}\n"),
    )
    .unwrap();
}

#[test]
fn a_running_server_is_asked_and_nothing_is_bound() {
    const TOKEN: &str = "test-token-not-real";
    let dir = tempfile::tempdir().unwrap();
    let folder = data::open(Some(dir.path())).unwrap();
    let _lock = data::lock(&folder).unwrap();
    let http = stub_status(TOKEN, status_of(48_140));
    write_run(dir.path(), http);
    std::fs::write(folder.admin_token(), format!("{TOKEN}\n")).unwrap();
    // The port of the settings is held by someone: a running check never binds it.
    let busy = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = busy.local_addr().unwrap().port().to_string();
    let r = run(&[
        "--data",
        dir.path().to_str().unwrap(),
        "--port",
        &port,
        "--bind",
        "127.0.0.1",
    ]);
    assert!(r.running);
    assert_eq!(r.pid, Some(4242));
    assert_eq!(r.binds, None);
    assert_eq!(r.status_error, None);
    assert_eq!(r.ports.as_ref().map(|p| p.http), Some(48_140));
    assert!(!r.upnp.as_ref().unwrap().enabled);
    let text = check::text(&r).join("\n");
    assert!(
        text.contains("running on this data folder (pid 4242)"),
        "{text}"
    );
    assert!(
        text.contains("Ports: TCP 48140, UDP 48140, LAN discovery UDP 8141"),
        "{text}"
    );

    // A wrong token: still running, with the reason; still a success.
    std::fs::write(folder.admin_token(), "wrong\n").unwrap();
    let r = run(&[
        "--data",
        dir.path().to_str().unwrap(),
        "--bind",
        "127.0.0.1",
    ]);
    assert!(r.running);
    assert!(r.status_error.as_deref().unwrap().contains("401"), "{r:?}");
    assert_eq!((r.ports, r.upnp), (None, None));

    // No answer at all (nothing listens): bounded, still a success.
    let gone = {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap().port()
    };
    write_run(dir.path(), gone);
    let started = std::time::Instant::now();
    let r = run(&[
        "--data",
        dir.path().to_str().unwrap(),
        "--bind",
        "127.0.0.1",
    ]);
    assert!(started.elapsed() < Duration::from_secs(5));
    assert!(r.running && r.status_error.is_some());
    assert_eq!(
        check::cli(&args(&["--data", dir.path().to_str().unwrap(), "--json"])),
        0
    );
}

#[test]
fn status_talks_to_the_stub_directly() {
    let http = stub_status("t0k", status_of(9));
    let s = check::status(SocketAddr::from(([127, 0, 0, 1], http)), "t0k").unwrap();
    assert_eq!(s.ports.http, 9);
}
