//! The real programs together: a server with its relay, a player's `private-host` with its engine,
//! and a friend who proves itself to the lobby directly and through the relay. It needs what a test
//! machine may not have, so it runs when asked:
//!
//! `cargo build -p fi-node`, then, with `FI_TEST_GAMEDATA` naming the `gamedata/fh2` a server built,
//! `cargo test -p fi-node-tests --test private_host -- --ignored --nocapture`.

use hmac::{KeyInit, Mac};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::net::{SocketAddr, TcpListener, UdpSocket};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

struct Program {
    child: Child,
    lines: mpsc::Receiver<Value>,
}

impl Program {
    fn start(args: &[&str], log: &Path) -> Self {
        let mut exe: PathBuf = std::env::current_exe().unwrap();
        exe.pop();
        exe.pop();
        exe.push(format!("forzamp-server{}", std::env::consts::EXE_SUFFIX));
        let mut child = Command::new(&exe)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(std::fs::File::create(log).unwrap())
            .spawn()
            .unwrap_or_else(|e| panic!("{}: {e}", exe.display()));
        let out = BufReader::new(child.stdout.take().unwrap());
        let (tx, lines) = mpsc::channel();
        std::thread::spawn(move || {
            for line in out.lines().map_while(Result::ok) {
                let _ = tx.send(serde_json::from_str(&line).unwrap_or(Value::Null));
            }
        });
        Self { child, lines }
    }

    fn wait_for(&self, what: &str, good: impl Fn(&Value) -> bool) {
        let until = Instant::now() + Duration::from_secs(120);
        loop {
            let left = until.saturating_duration_since(Instant::now());
            match self.lines.recv_timeout(left) {
                Ok(v) if good(&v) => return,
                Ok(_) => {}
                Err(e) => panic!("no {what}: {e}"),
            }
        }
    }
}

impl Drop for Program {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

struct Http {
    agent: ureq::Agent,
    base: String,
}

impl Http {
    fn call(&self, method: &str, path: &str, bearer: &str, body: &Value) -> (u16, Value) {
        let request = ureq::http::Request::builder()
            .method(method)
            .uri(format!("{}{path}", self.base))
            .header("authorization", format!("Bearer {bearer}"))
            .header("content-type", "application/json")
            .header("x-fi-game", "fh2")
            .body(match body {
                Value::Null => String::new(),
                v => v.to_string(),
            })
            .unwrap();
        let mut answer = self.agent.run(request).unwrap();
        let text = answer.body_mut().read_to_string().unwrap();
        (
            answer.status().as_u16(),
            serde_json::from_str(&text).unwrap_or(Value::Null),
        )
    }
}

/// A signed-in player with a game session: its presence token, the session and its FH2 id.
fn player(http: &Http, name: &str) -> (String, Value, u64) {
    let identity = json!({"identityToken": fi_test_identity::token_for(name, &http.base)});
    let (s, me) = http.call("POST", "/seat/v1/presence", "", &identity);
    assert_eq!(s, 200, "{me}");
    let (s, session) = http.call("POST", "/seat/v1/sessions", "", &identity);
    assert_eq!(s, 201, "{session}");
    let profiles = me["profiles"].as_array().unwrap();
    let fh2 = profiles.iter().find(|p| p["game"] == "fh2").unwrap();
    let xuid = fh2["xuid"].as_str().unwrap().parse().unwrap();
    (me["token"].as_str().unwrap().into(), session, xuid)
}

fn sign(mut frame: Vec<u8>, kind: &str, key: &[u8]) -> Vec<u8> {
    let mac = <hmac::Hmac<sha2::Sha256> as KeyInit>::new_from_slice(key)
        .unwrap()
        .chain_update(format!("fi-udp-proof-v1/{kind}\n"))
        .chain_update(&frame)
        .finalize()
        .into_bytes();
    frame.extend(mac);
    frame
}

/// The proof of `seat` at `to` as the game's hook gives it; how long it took.
fn prove(seat: &Value, xuid: u64, to: SocketAddr) -> Duration {
    let id = |k: &str| {
        *uuid::Uuid::parse_str(seat[k].as_str().unwrap())
            .unwrap()
            .as_bytes()
    };
    let key = fi_auth::b64::std_decode(seat["udpKey"].as_str().unwrap()).unwrap();
    let mut hello = b"FIUP\x01\x01\0\0".to_vec();
    hello.extend(id("grantId"));
    hello.extend(id("lobbyId"));
    hello.extend(
        seat["hostXuid"]
            .as_str()
            .unwrap()
            .parse::<u64>()
            .unwrap()
            .to_be_bytes(),
    );
    hello.extend(xuid.to_be_bytes());
    hello.extend(uuid::Uuid::new_v4().as_bytes());
    let hello = sign(hello, "hello", &key);
    let s = UdpSocket::bind("127.0.0.1:0").unwrap();
    s.set_read_timeout(Some(Duration::from_millis(250)))
        .unwrap();
    let started = Instant::now();
    let mut b = [0; 2048];
    while started.elapsed() < Duration::from_secs(15) {
        s.send_to(&hello, to).unwrap();
        let asked = Instant::now();
        while asked.elapsed() < Duration::from_millis(250) {
            let Ok((n, _)) = s.recv_from(&mut b) else {
                break;
            };
            if b.starts_with(b"FLNK") {
                s.send_to(&b[..n], to).unwrap();
            } else if n == 147 && b[5] == 2 {
                let mut answer = b[..115].to_vec();
                answer[5] = 3;
                s.send_to(&sign(answer, "response", &key), to).unwrap();
            } else if n == 147 && b[5] == 4 {
                return started.elapsed();
            }
        }
    }
    panic!("no proof at {to}");
}

fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap().map(Result::unwrap) {
        let (source, target) = (entry.path(), to.join(entry.file_name()));
        if source.is_dir() {
            copy(&source, &target);
        } else {
            std::fs::copy(source, target).unwrap();
        }
    }
}

/// A port free for both TCP and UDP (Windows sets ranges of either aside).
fn free_port() -> u16 {
    loop {
        let tcp = TcpListener::bind("127.0.0.1:0").unwrap();
        let at = tcp.local_addr().unwrap();
        if UdpSocket::bind(at).is_ok() {
            return at.port();
        }
    }
}
#[test]
#[ignore = "needs the built server and its FH2 game data"]
fn a_private_lobby_on_its_creators_pc_end_to_end() {
    let built = std::env::var("FI_TEST_GAMEDATA").expect("FI_TEST_GAMEDATA");
    let provider = fi_test_identity::serve("127.0.0.1:0").unwrap();
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    std::fs::create_dir(&data).unwrap();
    let (port, relay) = (free_port(), free_port());
    std::fs::write(
        data.join("server.toml"),
        format!(
            "port = {port}\nrelay_port = {relay}\nbind = \"127.0.0.1\"\nupnp = false\nlan_discovery = false\n\
             public_address = \"127.0.0.1\"\ngames = \"fh2\"\nidentity_url = \"{}\"\n\
             identity_internal_url = \"http://{provider}\"\n",
            fi_test_identity::ISSUER
        ),
    )
    .unwrap();
    copy(Path::new(&built), &data.join("gamedata/fh2"));
    let args = ["host", "--data", data.to_str().unwrap()];
    let logs = std::env::temp_dir();
    let server = Program::start(&args, &logs.join("forzamp-e2e-server.log"));
    server.wait_for("ready line", |v| v["event"] == "ready");
    let http = Http {
        agent: ureq::Agent::config_builder()
            .http_status_as_error(false)
            .timeout_global(Some(Duration::from_secs(20)))
            .build()
            .into(),
        base: format!("http://127.0.0.1:{port}"),
    };

    let (leader, session, own) = player(&http, "Leader");
    let mut host = Program::start(&["private-host"], &logs.join("forzamp-e2e-host.log"));
    let start = json!({"server": http.base, "sessionId": session["sessionId"],
        "sessionKey": session["sessionKey"], "game": "fh2"});
    writeln!(host.child.stdin.as_mut().unwrap(), "{start}").unwrap();
    host.wait_for("way to the host", |v| v["state"] == "ready");

    // its engine opens a lobby: the player's next private lobby is on this PC
    let until = Instant::now() + Duration::from_secs(60);
    let seat = loop {
        let (_, v) = http.call("POST", "/seat/v1/lobbies", &leader, &json!({}));
        let seat = v["seat"].clone();
        let at = seat["udpEndpoint"].as_str().unwrap_or_default().to_owned();
        if at.starts_with("127.0.0.1:") && at != format!("127.0.0.1:{port}") {
            break seat;
        }
        assert!(Instant::now() < until, "still on the server: {v}");
        http.call("DELETE", "/seat/v1/lobby", &leader, &Value::Null);
        std::thread::sleep(Duration::from_secs(1));
    };
    let at = seat["udpEndpoint"].as_str().unwrap().parse().unwrap();
    println!("the leader, on its own PC: {:?}", prove(&seat, own, at));

    let (_, roster) = http.call("GET", "/seat/v1/lobby", &leader, &Value::Null);
    for (name, through_relay) in [("Visitor", false), ("Stranger", true)] {
        let (token, _session, xuid) = player(&http, name);
        let pin = json!({"pin": roster["pin"]});
        let (s, v) = http.call("POST", "/seat/v1/lobby/pin", &token, &pin);
        assert_eq!(s, 200, "{v}");
        let seat = &v["seat"];
        assert_eq!(seat["udpEndpoint"], format!("127.0.0.1:{relay}"));
        let to = if through_relay {
            &seat["udpEndpoint"]
        } else {
            &seat["udpCandidates"][0]
        };
        let took = prove(seat, xuid, to.as_str().unwrap().parse().unwrap());
        println!("{name}, through the relay {through_relay}: {took:?}");
    }

    // its input closes: the program ends by itself
    drop(host.child.stdin.take());
    let until = Instant::now() + Duration::from_secs(12);
    while host.child.try_wait().unwrap().is_none() {
        assert!(Instant::now() < until, "private-host did not end");
        std::thread::sleep(Duration::from_millis(100));
    }
    assert_eq!(host.child.wait().unwrap().code(), Some(0));
}
