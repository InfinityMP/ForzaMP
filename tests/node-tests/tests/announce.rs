//! The listing in a Beholder directory (fi-node `announce`), against a stand-in directory that
//! checks the route, the fields and the signature as the real one does.
use axum::Router;
use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, Uri};
use fi_node::announce::{Announcer, Facts, Listing, Outcome};
use fi_node::data;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Path, body as JSON, body as sent, signature.
type Call = (String, serde_json::Value, Vec<u8>, String);
/// Status, `Retry-After`, body.
type Answer = (u16, Option<&'static str>, &'static str);

#[derive(Clone, Default)]
struct Directory {
    seen: Arc<Mutex<Vec<Call>>>,
    answer: Arc<Mutex<Option<Answer>>>,
}

async fn take(
    State(d): State<Directory>,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> (StatusCode, HeaderMap, String) {
    d.seen.lock().unwrap().push((
        uri.path().to_owned(),
        serde_json::from_slice(&body).unwrap(),
        body.to_vec(),
        headers["beholder-signature"].to_str().unwrap().to_owned(),
    ));
    let (status, retry, text) = d.answer.lock().unwrap().unwrap_or((200, None, "{}"));
    let mut h = HeaderMap::new();
    if let Some(r) = retry {
        h.insert("retry-after", r.parse().unwrap());
    }
    (StatusCode::from_u16(status).unwrap(), h, text.to_owned())
}

async fn directory() -> (Directory, String) {
    let d = Directory::default();
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    let app = Router::new().fallback(take).with_state(d.clone());
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    (d, url)
}

fn facts(players: u32) -> Facts {
    Facts {
        name: "Club".into(),
        players,
        capacity: 16,
        queued: 2,
        games: vec!["fh2".into(), "fm5".into()],
    }
}

fn announcer(dir: &std::path::Path, beholder: &str) -> Arc<Announcer> {
    let folder = data::open(Some(dir)).unwrap();
    let listing = Listing {
        beholder: beholder.to_owned(),
        endpoint: "https://play.example.net".into(),
        region: "sa-east".into(),
        identity: Some("https://id.example.net".into()),
    };
    Arc::new(Announcer::new(&folder, listing).unwrap())
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    tokio::task::spawn_blocking(f).await.unwrap()
}

fn signed_by(key: &str, action: &str, body: &[u8], signature: &str, other: &Announcer) -> bool {
    // Ed25519 is deterministic: the same key over the same bytes gives the same signature.
    other.public_key() == key && other.signature(action, body) == signature
}

#[tokio::test(flavor = "multi_thread")]
async fn an_announce_and_a_withdraw_are_signed_and_the_key_is_kept() {
    let dir = tempfile::tempdir().unwrap();
    let (d, url) = directory().await;
    let a = announcer(dir.path(), &url);
    let b = a.clone();
    assert_eq!(
        blocking(move || b.announce(&facts(99))).await,
        Outcome::Listed
    );
    let b = a.clone();
    assert_eq!(blocking(move || b.withdraw()).await, Outcome::Listed);
    // A second start on the folder keeps the listing's key.
    let again = announcer(dir.path(), &url);
    assert_eq!(again.public_key(), a.public_key());

    let seen = d.seen.lock().unwrap();
    let (path, v, body, sig) = &seen[0];
    assert_eq!(path, "/v2/forzamp/announce");
    let mut keys: Vec<&str> = v.as_object().unwrap().keys().map(String::as_str).collect();
    keys.sort_unstable();
    assert_eq!(
        keys,
        [
            "capacity",
            "endpoint",
            "identity",
            "issuedAt",
            "meta",
            "name",
            "players",
            "publicKey",
            "region",
            "version"
        ]
    );
    assert_eq!(v["identity"], "https://id.example.net");
    assert_eq!(v["players"], 16, "never over the capacity");
    assert_eq!(
        v["meta"],
        serde_json::json!({"games": "fh2,fm5", "queued": 2})
    );
    let key = v["publicKey"].as_str().unwrap();
    assert!(signed_by(key, "announce", body, sig, &again));
    let (path, v, body, sig) = &seen[1];
    assert_eq!(path, "/v2/forzamp/withdraw");
    assert_eq!(v.as_object().unwrap().len(), 2);
    assert!(signed_by(key, "withdraw", body, sig, &again));
}

#[tokio::test(flavor = "multi_thread")]
async fn refusals_waits_and_silence_are_told_apart() {
    let dir = tempfile::tempdir().unwrap();
    let (d, url) = directory().await;
    let a = announcer(dir.path(), &url);
    for (answer, want) in [
        ((429, Some("7"), ""), Outcome::Wait(Duration::from_secs(7))),
        ((429, None, ""), Outcome::Wait(Duration::from_secs(60))),
        (
            (429, Some("9999"), ""),
            Outcome::Wait(Duration::from_secs(300)),
        ),
        (
            (409, None, r#"{"error":{"code":"REPLAYED","message":"m"}}"#),
            Outcome::Refused(409, "REPLAYED".into()),
        ),
        (
            (502, None, "<html>a proxy's page</html>"),
            Outcome::Refused(502, String::new()),
        ),
    ] {
        *d.answer.lock().unwrap() = Some(answer);
        let b = a.clone();
        assert_eq!(blocking(move || b.announce(&facts(0))).await, want);
    }
    let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let dead = format!("http://{}", free.local_addr().unwrap());
    drop(free);
    let a = announcer(dir.path(), &dead);
    assert_eq!(
        blocking(move || a.announce(&facts(0))).await,
        Outcome::Unreachable
    );
}
