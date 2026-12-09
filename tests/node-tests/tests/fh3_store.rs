//! FH3's own game store file (S-FH3-1b, server owner's decision 2026-11-24): FH3's rows live in
//! `game-fh3.sqlite`, FH2's and FM5's stay in `game.sqlite`, `registry.sqlite` stays shared, and
//! everything the server does to its game store it does to each file: the purge by XUID (self
//! delete and the start's purge of retired ids), the facts' retention and the checkpoints of the
//! periodic tasks, the stop's checkpoint, `/admin/v1/status`, and backup and restore (every game
//! file in one zip; an archive without one is refused). Over a real data folder; synthetic names.

mod common;

use axum::Router;
use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{Method, Request, StatusCode};
use common::{Answer, MATE_TAG, ME_TAG, PIN, data_dir, now_ms};
use fi_lobby::clock::FakeClock;
use fi_lobby::config::{Keys, Settings};
use fi_node::Node;
use fi_node::admin_api::{Admin, StartInfo, Stored};
use fi_node::backup;
use fi_node::data::{self, Folder};
use fi_node::game::GamePlane;
use fi_node::logs;
use fi_node::settings::ServerToml;
use fi_node::tasks::Tasks;
use fi_node::zipfile::{Reader, Writer};
use fi_registry::Registry;
use fi_registry::secrets::{IpHashKey, Peppers};
use http_body_util::BodyExt;
use rusqlite::Connection;
use serde_json::json;
use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tower::ServiceExt;

const FH3_STORE: &str = "game-fh3.sqlite";
const DAY_MS: i64 = 86_400_000;

struct Srv {
    dir: tempfile::TempDir,
    folder: Folder,
    clock: Arc<FakeClock>,
    node: Node,
    router: Router,
    token: String,
}

fn keys(folder: &Folder) -> Keys {
    let grant = std::fs::read_to_string(folder.key("grant-signing.key")).unwrap();
    Keys {
        peppers: Peppers::from_file(&folder.key("pin-pepper.key")).unwrap(),
        ip_key: IpHashKey::from_file(&folder.key("ip-hash.key")).unwrap(),
        grant: fi_auth::keys::SigningKeys::parse("keys/grant-signing.key", grant.trim()).unwrap(),
    }
}

/// A synthetic FH3 game data folder under `root` (the builder's output from a synthetic Mount).
fn fh3_data(root: &Path) -> PathBuf {
    let mount = fi_gamedata_build_tests::fh3_install(&root.join("fh3-mount"));
    let out = root.join("fh3-gamedata");
    fi_gamedata_build::build(&fi_gamedata_build::Options {
        game: fi_gamedata_build::Game::Fh3,
        game_dir: mount,
        out: out.clone(),
        packs: None,
        pt_br: None,
    })
    .unwrap();
    out
}

fn node_on(folder: &Folder, fh3: &Path, clock: Arc<FakeClock>) -> Node {
    let settings = Settings {
        games: vec!["fh2".into(), "fh3".into()],
        ..Settings::default()
    };
    let lobby = fi_lobby::App::new(
        Registry::open(&folder.registry()).unwrap(),
        keys(folder),
        settings,
        clock,
    );
    let gamedata: BTreeMap<String, PathBuf> = [
        ("fh2".to_owned(), data_dir()),
        ("fh3".to_owned(), fh3.to_path_buf()),
    ]
    .into();
    let game = GamePlane::open(&folder.game(), &gamedata).unwrap();
    Node {
        lobby,
        game: Arc::new(game),
    }
}

async fn srv() -> Srv {
    logs::init_ring_only();
    let dir = tempfile::tempdir().unwrap();
    let folder = data::open(Some(&dir.path().join("data"))).unwrap();
    let token = data::ensure_keys(&folder).unwrap().token.unwrap();
    data::write_private(&folder.server_toml(), &ServerToml::default().render()).unwrap();
    data::write_private(&folder.dir.join("privacy.md"), "# Synthetic policy\n").unwrap();
    let fh3 = fh3_data(dir.path());
    let clock = Arc::new(FakeClock::new(now_ms()));
    let node = node_on(&folder, &fh3, clock.clone());
    let admin = Admin::new(
        node.clone(),
        folder.clone(),
        StartInfo {
            started_at: 1_795_430_400,
            http: 8140,
            udp: 8140,
            games_refused: Vec::new(),
        },
        Stored {
            lan_discovery: true,
        },
    );
    let router = fi_node::serve_router(node.clone(), admin);
    Srv {
        dir,
        folder,
        clock,
        node,
        router,
        token,
    }
}

async fn send(router: &Router, mut req: Request<Body>) -> Answer {
    let addr: SocketAddr = "192.168.1.20:40000".parse().unwrap();
    req.extensions_mut().insert(ConnectInfo(addr));
    let r = router.clone().oneshot(req).await.unwrap();
    let (status, headers) = (r.status(), r.headers().clone());
    let body = r.into_body().collect().await.unwrap().to_bytes().to_vec();
    Answer {
        status,
        headers,
        body,
    }
}

/// One name's game session of `game`: `(session key, xuid)`; the name is registered and
/// consented first when `new`.
async fn session(s: &Srv, name: &str, game: &str, new: bool) -> (String, u64) {
    if new {
        let a = common::seat(
            &s.router,
            Method::POST,
            "/seat/v1/profiles",
            None,
            json!({"name": name, "pin": PIN}),
        )
        .await;
        assert_eq!(a.status, StatusCode::CREATED, "{:?}", a.json());
        let a = common::seat(
            &s.router,
            Method::POST,
            "/seat/v1/presence",
            None,
            json!({"name": name, "pin": PIN}),
        )
        .await;
        let token = a.json()["token"].as_str().unwrap().to_owned();
        let version = Settings::default().privacy.version.clone();
        let a = common::seat(
            &s.router,
            Method::PUT,
            "/seat/v1/privacy",
            Some(&token),
            json!({"accepted": true, "version": version}),
        )
        .await;
        assert_eq!(a.status, StatusCode::NO_CONTENT, "{:?}", a.json());
    }
    let req = Request::builder()
        .method("POST")
        .uri("/seat/v1/sessions")
        .header("content-type", "application/json")
        .header("x-fi-game", game)
        .body(Body::from(json!({"name": name, "pin": PIN}).to_string()))
        .unwrap();
    let a = send(&s.router, req).await;
    assert_eq!(a.status, StatusCode::CREATED, "{:?}", a.json());
    let j = a.json();
    (
        j["sessionKey"].as_str().unwrap().to_owned(),
        j["xuid"].as_str().unwrap().parse().unwrap(),
    )
}

/// One game-plane request of the session (a stub host: it names the player in its game's store).
async fn touch(s: &Srv, key: &str, game: &str) {
    let host = "achievements.xboxlive.com";
    let req = Request::builder()
        .method("GET")
        .uri(format!("/{host}/users/me"))
        .header("x-fi-session", key)
        .header("x-fi-game", game)
        .header("x-fh2-original-url", format!("https://{host}/users/me"))
        .header("x-fh2-request-id", common::next_id())
        .body(Body::empty())
        .unwrap();
    let a = send(&s.router, req).await;
    assert_eq!(a.status, 200, "{}", String::from_utf8_lossy(&a.body));
}

/// The `game_player` XUIDs of one store file.
fn players(path: &Path) -> Vec<u64> {
    let c = Connection::open(path).unwrap();
    let mut st = c
        .prepare("SELECT xuid FROM game_player ORDER BY xuid")
        .unwrap();
    st.query_map([], |r| r.get::<_, i64>(0))
        .unwrap()
        .map(|x| x.unwrap() as u64)
        .collect()
}

fn wal(path: &Path) -> u64 {
    let mut w = path.as_os_str().to_owned();
    w.push("-wal");
    std::fs::metadata(PathBuf::from(w)).map_or(0, |m| m.len())
}

#[tokio::test]
async fn each_games_rows_live_in_its_own_file_and_the_registry_is_shared() {
    let s = srv().await;
    // A name's newest session wins its seat: FH2 first, then FH3.
    let (fh2_key, fh2_xuid) = session(&s, ME_TAG, "fh2", true).await;
    touch(&s, &fh2_key, "fh2").await;
    let (fh3_key, fh3_xuid) = session(&s, ME_TAG, "fh3", false).await;
    touch(&s, &fh3_key, "fh3").await;
    assert_ne!(fh2_xuid, fh3_xuid, "one name, one XUID per game");
    assert_eq!(players(&s.folder.game()), [fh2_xuid]);
    assert_eq!(players(&s.folder.dir.join(FH3_STORE)), [fh3_xuid]);
    // One registry for every game: both ids are the same name's.
    let mut files: Vec<String> = std::fs::read_dir(&s.folder.dir)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.ends_with(".sqlite"))
        .collect();
    files.sort();
    assert_eq!(files, ["game-fh3.sqlite", "game.sqlite", "registry.sqlite"]);
    let p = s
        .node
        .lobby
        .registry()
        .profile(&ME_TAG.to_ascii_lowercase())
        .unwrap()
        .unwrap();
    assert_eq!(p.game("fh2").unwrap().xuid, fh2_xuid);
    assert_eq!(p.game("fh3").unwrap().xuid, fh3_xuid);
    // The stores of the plane are one per file, game.sqlite first.
    let names: Vec<&str> = s.node.game.stores().map(|(f, _)| f).collect();
    assert_eq!(names, ["game.sqlite", FH3_STORE]);
    drop(s.dir);
}

#[tokio::test]
async fn a_self_delete_and_the_start_purge_take_the_rows_of_every_file() {
    let s = srv().await;
    let (fh2_key, fh2_xuid) = session(&s, ME_TAG, "fh2", true).await;
    touch(&s, &fh2_key, "fh2").await;
    let (fh3_key, fh3_xuid) = session(&s, ME_TAG, "fh3", false).await;
    touch(&s, &fh3_key, "fh3").await;
    let (mate_key, mate_xuid) = session(&s, MATE_TAG, "fh3", true).await;
    touch(&s, &mate_key, "fh3").await;
    let gone = common::seat(
        &s.router,
        Method::DELETE,
        &format!("/seat/v1/profiles/{ME_TAG}"),
        None,
        json!({"pin": PIN}),
    )
    .await;
    assert_eq!(gone.status, 204, "{:?}", gone.json());
    assert!(players(&s.folder.game()).is_empty());
    assert_eq!(players(&s.folder.dir.join(FH3_STORE)), [mate_xuid]);
    // The start's purge of retired ids reaches every file (rows a crash left behind).
    for (_, store) in s.node.game.stores() {
        store
            .write::<(), fi_store::Error, _>(move |db| {
                db.upsert_player(fh3_xuid, "Left", 1)?;
                db.upsert_player(fh2_xuid, "Left", 1)
            })
            .await
            .unwrap();
    }
    let n = s.node.game.purge_retired(&[fh2_xuid, fh3_xuid]).unwrap();
    assert_eq!(n, 4, "two rows in each file");
    assert!(players(&s.folder.game()).is_empty());
    assert_eq!(players(&s.folder.dir.join(FH3_STORE)), [mate_xuid]);
}

#[tokio::test]
async fn the_facts_retention_and_the_checkpoints_cover_every_file() {
    let s = srv().await;
    let now = s.node.lobby.now();
    let tasks = Tasks::new(
        s.node.clone(),
        s.folder.clone(),
        now,
        std::time::Duration::from_secs(3600),
    );
    for (i, (_, store)) in s.node.game.stores().enumerate() {
        let tag = u8::try_from(i).unwrap();
        store
            .write::<(), fi_store::Error, _>(move |db| {
                db.record_fact(&[tag; 16], now - 31 * DAY_MS)?;
                db.record_fact(&[tag + 10; 16], now)?;
                // Enough to leave a WAL behind.
                for k in 0..2000u32 {
                    let mut id = [0xA0 + tag; 16];
                    id[..4].copy_from_slice(&k.to_be_bytes());
                    db.record_fact(&id, now)?;
                }
                Ok(())
            })
            .await
            .unwrap();
    }
    let runs = tasks.run_due(now).await;
    let facts = runs.iter().find(|r| r.task == "facts").unwrap();
    assert!(!facts.failed);
    assert_eq!(facts.count("deleted"), 2, "one old fact in each file");
    let fh3 = s.folder.dir.join(FH3_STORE);
    assert!(wal(&fh3) > 0 && wal(&s.folder.game()) > 0);
    s.clock.advance_ms(5 * 60_000 + 1);
    let runs = tasks.run_due(s.node.lobby.now()).await;
    let cp = runs.iter().find(|r| r.task == "checkpoint").unwrap();
    assert!(!cp.failed);
    for (_, store) in s.node.game.stores() {
        assert!(store.checkpoint_blocking().unwrap(), "every WAL was folded");
    }
    // The stop's checkpoint truncates each file's WAL.
    s.node.game.checkpoint();
    assert_eq!((wal(&s.folder.game()), wal(&fh3)), (0, 0));
}

#[tokio::test]
async fn the_status_counts_every_game_file() {
    let s = srv().await;
    let (key, _) = session(&s, ME_TAG, "fh3", true).await;
    touch(&s, &key, "fh3").await;
    s.node.game.checkpoint();
    let req = Request::builder()
        .method("GET")
        .uri("/admin/v1/status")
        .header("authorization", format!("Bearer {}", s.token))
        .body(Body::empty())
        .unwrap();
    let st = send(&s.router, req).await.json();
    let size = |p: &Path| std::fs::metadata(p).unwrap().len() + wal(p);
    let both = size(&s.folder.game()) + size(&s.folder.dir.join(FH3_STORE));
    assert!(size(&s.folder.dir.join(FH3_STORE)) > 0);
    assert_eq!(st["data"]["gameBytes"], both, "{st}");
}

#[tokio::test]
async fn a_backup_holds_every_game_file_an_old_one_restores_and_a_partial_one_is_refused() {
    let s = srv().await;
    let (fh2_key, fh2_xuid) = session(&s, ME_TAG, "fh2", true).await;
    touch(&s, &fh2_key, "fh2").await;
    let (fh3_key, fh3_xuid) = session(&s, ME_TAG, "fh3", false).await;
    touch(&s, &fh3_key, "fh3").await;
    let out = tempfile::tempdir().unwrap();
    let zip = out.path().join("all.zip");
    backup::create_archive(&s.folder, &zip).unwrap();
    let mut reader = Reader::open(&zip).unwrap();
    let names: Vec<String> = reader.entries.iter().map(|e| e.name.clone()).collect();
    for want in ["registry.sqlite", "game.sqlite", FH3_STORE] {
        assert!(names.iter().any(|n| n == want), "{want} in {names:?}");
    }
    // Restored whole: each file with its own rows.
    let target = out.path().join("restored");
    backup::restore(&zip, &target).unwrap();
    assert_eq!(players(&target.join("game.sqlite")), [fh2_xuid]);
    assert_eq!(players(&target.join(FH3_STORE)), [fh3_xuid]);
    // The archive less some entries.
    let mut without = |name: &str, skip: &str| {
        let path = out.path().join(name);
        let file = std::fs::File::create(&path).unwrap();
        let mut w = Writer::new(std::io::BufWriter::new(file));
        for e in reader.entries.clone() {
            if e.name == skip {
                continue;
            }
            let mut bytes = Vec::new();
            reader.extract(&e, &mut bytes).unwrap();
            w.add_bytes(&e.name, &bytes).unwrap();
        }
        w.finish().unwrap();
        path
    };
    // The pre-FH3 layout (no game-fh3.sqlite, as a build before S-FH3-1b wrote): restores, and
    // FH3 starts empty on the restored folder while FH2's rows are kept.
    let old = without("old.zip", FH3_STORE);
    let t = out.path().join("t-old");
    backup::restore(&old, &t).unwrap();
    assert!(!t.join(FH3_STORE).exists());
    let restored = data::existing(Some(&t)).unwrap();
    data::ensure_keys(&restored).unwrap();
    let fh3 = fh3_data(out.path());
    let node = node_on(&restored, &fh3, Arc::new(FakeClock::new(now_ms())));
    assert_eq!(players(&t.join("game.sqlite")), [fh2_xuid]);
    assert!(players(&t.join(FH3_STORE)).is_empty());
    drop(node);
    // A genuinely partial archive (no game.sqlite): refused, nothing left behind.
    let partial = without("partial.zip", "game.sqlite");
    let t = out.path().join("t-partial");
    let e = backup::restore(&partial, &t).unwrap_err();
    assert_eq!(e.exit, 4);
    assert!(
        e.message.contains("not a complete server backup"),
        "{}",
        e.message
    );
    assert!(!t.exists());
    // A data folder missing a game file cannot be archived (the restored one: no server holds its files, and Windows
    // deletes no open file).
    std::fs::remove_file(restored.dir.join(FH3_STORE)).unwrap();
    let e = backup::create_archive(&restored, &out.path().join("no.zip")).unwrap_err();
    assert_eq!(e.exit, 4);
}
