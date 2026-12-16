//! The calls a server makes to its Identity Provider, and what it believes of the answers.

use fi_identity::{Client, Error, Friend, batches, believable, origin_ok};
use std::io::{Read as _, Write as _};
use std::net::TcpListener;
use std::thread::JoinHandle;

const ISSUER: &str = "https://id.example.net";
const SERVER: &str = "https://play.example.net:8140";

/// Answers one request and gives it back as text.
fn provider(status: u16, body: &str) -> (Client, JoinHandle<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let body = body.to_owned();
    let served = std::thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        let mut request = Vec::new();
        let mut chunk = [0u8; 4096];
        loop {
            let n = socket.read(&mut chunk).unwrap();
            request.extend_from_slice(&chunk[..n]);
            let text = String::from_utf8_lossy(&request).into_owned();
            if let Some((head, sent)) = text.split_once("\r\n\r\n") {
                let length = head
                    .lines()
                    .filter_map(|l| l.split_once(':'))
                    .find(|(k, _)| k.eq_ignore_ascii_case("content-length"))
                    .map_or(0, |(_, v)| v.trim().parse::<usize>().unwrap());
                if sent.len() >= length {
                    write!(
                        socket,
                        "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    )
                    .unwrap();
                    return text;
                }
            }
            assert_ne!(n, 0, "the request ended early");
        }
    });
    let client = Client::new(ISSUER, Some(&base), "forzamp-server/test");
    (client, served)
}

fn tokens(n: usize, len: usize) -> Vec<String> {
    vec!["t".repeat(len); n]
}

#[test]
fn keys_are_taken_from_the_configured_issuer_only() {
    let (client, served) = provider(
        200,
        r#"{"issuer":"https://id.example.net","keys":[{"kid":"id1","publicKey":"AAAA"}]}"#,
    );
    let keys = client.keys().unwrap();
    assert_eq!(
        (keys[0].kid.as_str(), keys[0].public_key.as_str()),
        ("id1", "AAAA")
    );
    assert!(
        served
            .join()
            .unwrap()
            .starts_with("GET /identity/v1/keys HTTP/1.1")
    );

    let other = r#"{"issuer":"https://id.example.net/","keys":[{"kid":"id1","publicKey":"AAAA"}]}"#;
    assert_eq!(provider(200, other).0.keys(), Err(Error::WrongIssuer));
    let none = r#"{"issuer":"https://id.example.net","keys":[]}"#;
    assert_eq!(provider(200, none).0.keys(), Err(Error::Malformed));
}

#[test]
fn friends_come_with_their_account_ids() {
    let (client, served) = provider(
        200,
        r#"{"name":"Sample","uid":"a1","friends":["Other"],"friendAccounts":[{"name":"Other","uid":"b2"}]}"#,
    );
    assert_eq!(
        client.friends("nplnid1.a.b").unwrap(),
        [Friend {
            name: "Other".into(),
            uid: "b2".into()
        }]
    );
    let request = served.join().unwrap().to_ascii_lowercase();
    assert!(request.starts_with("get /identity/v1/friends/names http/1.1"));
    assert!(request.contains("authorization: bearer nplnid1.a.b"));
}

#[test]
fn a_seat_check_names_this_server_and_reads_both_lists() {
    let (client, served) = provider(
        200,
        r#"{"gone":[{"index":1,"name":"Sample","reason":"BANNED"}],"unread":[0]}"#,
    );
    let checked = client.seats_check(SERVER, &tokens(2, 8)).unwrap();
    assert_eq!(checked.gone, [(1, "BANNED".to_owned())]);
    assert_eq!(checked.unread, [0]);
    let request = served.join().unwrap();
    let (_, body) = request.split_once("\r\n\r\n").unwrap();
    let body: serde_json::Value = serde_json::from_str(body).unwrap();
    assert_eq!(
        body,
        serde_json::json!({"aud": SERVER, "tokens": ["tttttttt", "tttttttt"]})
    );
}

#[test]
fn a_reason_that_is_no_code_is_not_passed_on() {
    let odd = r#"{"gone":[{"index":0,"reason":"line\nbreak"},{"index":1}],"unread":[]}"#;
    let checked = provider(200, odd)
        .0
        .seats_check(SERVER, &tokens(2, 8))
        .unwrap();
    assert_eq!(
        checked.gone,
        [(0, "GONE".to_owned()), (1, "GONE".to_owned())]
    );
}

#[test]
fn a_failed_check_is_an_error_never_an_empty_answer() {
    let check = |status, body| provider(status, body).0.seats_check(SERVER, &tokens(1, 8));
    assert_eq!(check(404, "{}"), Err(Error::Unsupported));
    assert_eq!(check(405, "{}"), Err(Error::Unsupported));
    assert_eq!(check(429, "{}"), Err(Error::Refused(429)));
    assert_eq!(check(500, "{}"), Err(Error::Refused(500)));
    assert_eq!(check(302, "{}"), Err(Error::Refused(302)));
    assert_eq!(check(200, "{}"), Err(Error::Malformed));
    assert_eq!(check(200, "<html>"), Err(Error::Malformed));
    let outside = r#"{"gone":[{"index":1,"reason":"BANNED"}]}"#;
    assert_eq!(check(200, outside), Err(Error::Malformed));

    let closed = {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        format!("http://{}", listener.local_addr().unwrap())
    };
    let client = Client::new(ISSUER, Some(&closed), "forzamp-server/test");
    assert_eq!(
        client.seats_check(SERVER, &tokens(1, 8)),
        Err(Error::Unreachable)
    );
}

#[test]
fn batches_cover_every_token_within_the_limits() {
    assert!(batches(&[]).is_empty());
    assert_eq!(batches(&tokens(32, 10)).len(), 1);
    assert_eq!(batches(&tokens(70, 10)), [0..32, 32..64, 64..70]);
    let long = tokens(40, 1000);
    let runs = batches(&long);
    assert!(
        runs.iter()
            .all(|r| r.len() * 1003 <= fi_identity::CHECK_BYTES_MAX)
    );
    assert_eq!(runs.iter().map(|r| r.len()).sum::<usize>(), 40);
}

#[test]
fn half_a_server_gone_at_once_is_a_fault() {
    assert!(believable(0, 0));
    assert!(believable(5, 5));
    assert!(believable(6, 12));
    assert!(!believable(6, 11));
    assert!(!believable(100, 100));
}

#[test]
fn an_origin_is_a_scheme_a_host_and_a_port() {
    for good in [
        ISSUER,
        SERVER,
        "http://192.0.2.10:8140",
        "http://[::1]:7999",
    ] {
        assert!(origin_ok(good), "{good}");
    }
    for bad in [
        "id.example.net",
        "https://",
        "https://:443",
        "https://id.example.net/",
        "https://user@id.example.net",
        "https://id.example.net?x",
    ] {
        assert!(!origin_ok(bad), "{bad}");
    }
}
