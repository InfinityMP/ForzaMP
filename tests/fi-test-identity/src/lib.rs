//! A synthetic Identity Provider: it serves its public key on loopback and nothing else (friends and
//! seat checks answer 404, which a server takes as "ask again later"), and signs a token for any
//! name with the account id [`uid`]. Its tokens are good at any test clock.

use fi_lobby::App;
use fi_lobby::config::Settings;
use fi_lobby::routes::identity::IdentitySettings;
use identity_token::Issuer;
use std::io::{BufRead, BufReader, Write};
use std::net::{SocketAddr, TcpListener};
use std::sync::OnceLock;

/// The provider's name in its tokens.
pub const ISSUER: &str = "https://id.example.net";
/// The public address of the servers of [`settings`].
pub const HERE: &str = "https://play.example.net:8140";
/// 32 zero bytes as base64url.
const SEED: &str = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";

fn issuer() -> Issuer {
    Issuer::from_seed_b64(ISSUER, "id1", SEED, 9_000_000_000).unwrap()
}

/// The account id of `name`.
pub fn uid(name: &str) -> String {
    format!("u-{}", name.to_ascii_lowercase())
}

/// `name`'s token for the server at `audience`.
pub fn token_for(name: &str, audience: &str) -> String {
    issuer().sign(&name.to_ascii_lowercase(), &uid(name), name, audience, 1)
}

/// `name`'s token for a server of [`settings`].
pub fn token(name: &str) -> String {
    token_for(name, HERE)
}

/// Serves the provider's key at `at` for the life of the process; the address it got.
pub fn serve(at: &str) -> std::io::Result<SocketAddr> {
    let listener = TcpListener::bind(at)?;
    let address = listener.local_addr()?;
    let keys = format!(
        r#"{{"issuer":"{ISSUER}","keys":[{{"kid":"id1","publicKey":"{}"}}]}}"#,
        issuer().public_key_b64()
    );
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let keys = keys.clone();
            std::thread::spawn(move || {
                let mut lines = BufReader::new(&stream).lines().map_while(Result::ok);
                let first = lines.next().unwrap_or_default();
                for _ in lines.take_while(|l| !l.is_empty()) {}
                let (status, body) = if first.starts_with("GET /identity/v1/keys ") {
                    ("200 OK", keys.as_str())
                } else {
                    ("404 Not Found", "{}")
                };
                let _ = write!(
                    &stream,
                    "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
            });
        }
    });
    Ok(address)
}

/// The default settings of a server at [`HERE`] that trusts this process's provider.
pub fn settings() -> Settings {
    static AT: OnceLock<SocketAddr> = OnceLock::new();
    let at = AT.get_or_init(|| serve("127.0.0.1:0").unwrap());
    Settings {
        identity: IdentitySettings {
            issuer: ISSUER.into(),
            internal: Some(format!("http://{at}")),
            audiences: vec![HERE.into()],
        },
        ..Settings::default()
    }
}

/// Adds `b`, who may never have played here, to what the provider says are `a`'s friends.
pub fn befriend(app: &App, a: &str, b: &str) {
    let key = a.to_ascii_lowercase();
    let (credential, friends) = {
        let r = app.registry();
        let friends = r.friends(&key).unwrap();
        (r.credential(&key).unwrap().unwrap(), friends)
    };
    let friends = friends
        .iter()
        .map(|f| f.other.gamertag.as_str())
        .chain([b])
        .map(|name| fi_identity::Friend {
            name: name.to_owned(),
            uid: uid(name),
        })
        .collect();
    app.friends_read(&key, &credential, friends);
    let b = b.to_ascii_lowercase();
    let r = app.registry();
    assert_eq!(
        r.are_friends(&key, &b).unwrap(),
        r.profile(&b).unwrap().is_some()
    );
}
