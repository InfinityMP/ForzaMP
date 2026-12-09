//! Periodic tasks, backup and restore, and the management API's logs and backups (OD-254 M2 S8;
//! DESIGN.md §7.5-§7.6, ADMIN_API.md §4.8-§5, SERVER.md §10, §14), in process over a real data
//! folder: the tasks on a fake clock, `backup` taken while players write and `restore` into an
//! empty folder answering the same rows (acceptance item 5), the refusals, the log ring with its
//! redaction and long-poll, the downloads, and a held long-poll not counting as a slow request.

mod common;

use axum::Router;
use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{Method, Request, StatusCode};
use common::{Answer, CAR, Client, MATE_TAG, ME_TAG, PIN, data_dir, now_ms, rpc, rpc_bytes};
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
use fi_node::zipfile::Reader;
use fi_registry::Registry;
use fi_registry::secrets::{IpHashKey, Peppers};
use http_body_util::BodyExt;
use rusqlite::Connection;
use serde_json::{Value as Json, json};
use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tower::ServiceExt;

const LAN: &str = "192.168.1.20:40000";
const USER: &str = "Forza.WebServices.User";
const PROFILE: &str = "Forza.WebServices.OnlineProfile";
const CV: &str = "Forza.WebServices.ContentVersioning";
const DAY_S: i64 = 86_400;

struct Srv {
    _dir: tempfile::TempDir,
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

fn node_on(folder: &Folder, clock: Arc<FakeClock>) -> Node {
    let lobby = fi_lobby::App::new(
        Registry::open(&folder.registry()).unwrap(),
        keys(folder),
        Settings::default(),
        clock,
    );
    let gamedata: BTreeMap<String, PathBuf> = [("fh2".to_owned(), data_dir())].into();
    let game = GamePlane::open(&folder.game(), &gamedata).unwrap();
    Node {
        lobby,
        game: Arc::new(game),
    }
}

async fn srv() -> Srv {
    logs::init_ring_only();
    let dir = tempfile::tempdir().unwrap();
    let folder = data::open(Some(dir.path())).unwrap();
    let made = data::ensure_keys(&folder).unwrap();
    let token = made.token.expect("a first start makes the token");
    data::write_private(&folder.server_toml(), &ServerToml::default().render()).unwrap();
    data::write_private(&folder.dir.join("privacy.md"), "# Synthetic policy\n").unwrap();
    let clock = Arc::new(FakeClock::new(now_ms()));
    let node = node_on(&folder, clock.clone());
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
        _dir: dir,
        folder,
        clock,
        node,
        router,
        token,
    }
}

async fn send(router: &Router, mut req: Request<Body>) -> Answer {
    let addr: SocketAddr = LAN.parse().unwrap();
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

impl Srv {
    async fn call(&self, method: Method, path: &str) -> Answer {
        let r = Request::builder()
            .method(method)
            .uri(path)
            .header("authorization", format!("Bearer {}", self.token))
            .body(Body::empty())
            .unwrap();
        send(&self.router, r).await
    }

    async fn seat(&self, method: Method, path: &str, token: Option<&str>, body: Json) -> Answer {
        seat_on(&self.router, method, path, token, body).await
    }

    /// Registers `name` and opens its fh2 game session.
    async fn player(&self, name: &str) -> Client {
        common::player_on(&self.router, name).await
    }
}

async fn seat_on(
    router: &Router,
    method: Method,
    path: &str,
    token: Option<&str>,
    body: Json,
) -> Answer {
    common::seat(router, method, path, token, body).await
}

/// Signs `name` in again on `router` (after a restore) and opens a new game session.
async fn reseat(router: &Router, name: &str) -> Client {
    let a = seat_on(
        router,
        Method::POST,
        "/seat/v1/presence",
        None,
        json!({"name": name, "pin": PIN}),
    )
    .await;
    assert_eq!(a.status, StatusCode::OK, "{:?}", a.json());
    let token = a.json()["token"].as_str().unwrap().to_owned();
    let version = Settings::default().privacy.version.clone();
    let a = seat_on(
        router,
        Method::PUT,
        "/seat/v1/privacy",
        Some(&token),
        json!({"accepted": true, "version": version}),
    )
    .await;
    assert_eq!(a.status, StatusCode::NO_CONTENT, "{:?}", a.json());
    let a = seat_on(
        router,
        Method::POST,
        "/seat/v1/sessions",
        None,
        json!({"name": name, "pin": PIN}),
    )
    .await;
    assert_eq!(a.status, StatusCode::CREATED, "{:?}", a.json());
    let s = a.json();
    Client {
        router: router.clone(),
        key: s["sessionKey"].as_str().unwrap().to_owned(),
        xuid: s["xuid"].as_str().unwrap().parse().unwrap(),
        tag: name.to_owned(),
    }
}

/// `c`'s player card at `level` (`User.SetPlayerCardInfo`).
async fn card(c: &Client, level: u32) {
    rpc(
        c,
        USER,
        "SetPlayerCardInfo",
        &json!({"currentCareerLevel": level, "currentBadgeId": 2, "currentPlayerTitleId": 1}),
    )
    .await
    .unwrap();
}

/// `c`'s profile tables synced at checkpoint `tran` (`OnlineProfile.UpdateAllTables`).
async fn sync(c: &Client, tran: u32) {
    rpc(
        c,
        PROFILE,
        "UpdateAllTables",
        &json!({"transactionId": tran, "garageCars": [{"id": tran, "carId": CAR}]}),
    )
    .await
    .unwrap();
}

/// `c`'s UserData (`Xls.User.GetUserData`).
async fn user_data(c: &Client) -> Json {
    rpc(c, "Xls.WebServices.User", "GetUserData", &json!({}))
        .await
        .unwrap()
}

/// `c`'s tables checkpoint as its next Logon answers it.
async fn checkpoint(c: &Client) -> Json {
    let login = json!({"loginData": {"currentCareerLevel": 1, "currentBadgeId": 2,
        "currentPlayerTitleId": 1, "titleVersion": 7, "clientProfile": {"transactionCount": 5}}});
    rpc(c, USER, "Logon", &login).await.unwrap()["responseData"]
        ["lastOnlineProfileUpdateAllTablesTranId"]
        .clone()
}

/// Every table's rows of a database as text, for equality checks.
fn dump(path: &Path) -> BTreeMap<String, Vec<String>> {
    let c = Connection::open(path).unwrap();
    let names: Vec<String> = c
        .prepare("SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%'")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    let mut out = BTreeMap::new();
    for n in names {
        let mut st = c.prepare(&format!("SELECT * FROM \"{n}\"")).unwrap();
        let cols = st.column_count();
        let mut rows: Vec<String> = st
            .query_map([], |r| {
                Ok((0..cols)
                    .map(|i| format!("{:?}", r.get_ref(i).unwrap()))
                    .collect::<Vec<_>>()
                    .join("|"))
            })
            .unwrap()
            .map(Result::unwrap)
            .collect();
        rows.sort();
        out.insert(n, rows);
    }
    out
}

fn args(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| (*s).to_owned()).collect()
}

// ---- periodic tasks ------------------------------------------------------------------------------

#[tokio::test]
async fn the_sweeps_delete_what_is_past_its_retention_and_nothing_else() {
    let s = srv().await;
    let me = s.player(ME_TAG).await;
    s.player(MATE_TAG).await;
    let now = s.node.lobby.now();
    let tasks = Tasks::new(
        s.node.clone(),
        s.folder.clone(),
        now,
        std::time::Duration::from_secs(3600),
    );

    // A report, a stored session key and an old and a fresh fact.
    let a = s
        .seat(
            Method::POST,
            "/seat/v1/presence",
            None,
            json!({"name": ME_TAG, "pin": PIN}),
        )
        .await;
    let token = a.json()["token"].as_str().unwrap().to_owned();
    let a = s
        .seat(
            Method::POST,
            "/seat/v1/reports",
            Some(&token),
            json!({"name": MATE_TAG, "reason": "hate"}),
        )
        .await;
    assert_eq!(a.status, StatusCode::CREATED, "{:?}", a.json());
    let store = s.node.game.game_store().clone();
    store
        .write::<(), fi_store::Error, _>(move |db| {
            db.record_fact(&[1; 16], now - 31 * DAY_S * 1000)?;
            db.record_fact(&[2; 16], now - 29 * DAY_S * 1000)?;
            Ok(())
        })
        .await
        .unwrap();

    // Now: the start's run finds nothing past retention.
    let runs = tasks.run_due(now).await;
    let by = |name: &str| runs.iter().find(|r| r.task == name).unwrap().clone();
    assert_eq!(by("reports").count("deleted"), 0);
    assert_eq!(by("sessions").count("deleted"), 0);
    assert_eq!(by("facts").count("deleted"), 1, "only the 31-day-old fact");
    assert!(!runs.iter().any(|r| r.failed));
    assert_eq!(
        runs.iter().filter(|r| r.task == "checkpoint").count(),
        0,
        "not yet due"
    );

    // 25 hours on: the session key is past its sliding 24 h, the report is not past 90 days.
    s.clock.advance_secs(25 * 3600);
    let now2 = s.node.lobby.now();
    let runs = tasks.run_due(now2).await;
    let by = |name: &str| runs.iter().find(|r| r.task == name).unwrap().clone();
    assert_eq!(
        by("sessions").count("deleted"),
        2,
        "both players' game sessions"
    );
    assert_eq!(by("reports").count("deleted"), 0);
    assert_eq!(
        by("facts").count("deleted"),
        1,
        "the 29-day-old fact is now past 30 days"
    );
    assert_eq!(
        common::rpc_raw(
            &me,
            "Forza.WebServices.User",
            "GetPermissionsTable",
            &json!({})
        )
        .await
        .status,
        StatusCode::UNAUTHORIZED
    );

    // 91 days after the report: it goes.
    s.clock.advance_secs(91 * DAY_S);
    let runs = tasks.run_due(s.node.lobby.now()).await;
    let by = |name: &str| runs.iter().find(|r| r.task == name).unwrap().clone();
    assert_eq!(by("reports").count("deleted"), 1);
    assert_eq!(by("facts").count("deleted"), 0, "nothing left to expire");
    // Not due again until its interval.
    assert!(tasks.run_due(s.node.lobby.now()).await.is_empty());
}

#[tokio::test]
/// The periodic checkpoint folds both WALs without waiting (PASSIVE, M2 review finding 4); the
/// stop's checkpoint then truncates them.
async fn the_checkpoint_folds_both_wal_files_and_the_stop_truncates_them() {
    let s = srv().await;
    s.player(ME_TAG).await;
    let now = s.node.lobby.now();
    let tasks = Tasks::new(
        s.node.clone(),
        s.folder.clone(),
        now,
        std::time::Duration::from_secs(3600),
    );
    let store = s.node.game.game_store().clone();
    store
        .write::<(), fi_store::Error, _>(move |db| {
            for i in 0..3000u32 {
                let mut id = [0u8; 16];
                id[..4].copy_from_slice(&i.to_be_bytes());
                db.record_fact(&id, now)?;
            }
            Ok(())
        })
        .await
        .unwrap();
    let wal = |p: PathBuf| {
        let mut w = p.into_os_string();
        w.push("-wal");
        std::fs::metadata(PathBuf::from(w)).map_or(0, |m| m.len())
    };
    assert!(wal(s.folder.game()) > 0, "the writes sit in the WAL");
    s.clock.advance_ms(5 * 60_000 + 1);
    let runs = tasks.run_due(s.node.lobby.now()).await;
    let cp = runs.iter().find(|r| r.task == "checkpoint").unwrap();
    assert!(!cp.failed);
    // Everything was folded: nothing is left for another PASSIVE run.
    assert!(store.checkpoint_blocking().unwrap(), "the WAL was folded");
    s.node.game.checkpoint();
    s.node.lobby.registry().checkpoint_truncate().unwrap();
    assert_eq!(wal(s.folder.game()), 0);
    assert_eq!(wal(s.folder.registry()), 0);
}

#[tokio::test]
async fn the_daily_backup_runs_once_a_day_keeps_seven_and_leaves_manual_ones_alone() {
    let s = srv().await;
    s.player(ME_TAG).await;
    let start = s.node.lobby.now();
    let tasks = Tasks::new(
        s.node.clone(),
        s.folder.clone(),
        start,
        std::time::Duration::from_secs(60),
    );
    assert!(
        tasks
            .run_due(start)
            .await
            .iter()
            .all(|r| r.task != "backup"),
        "waits its delay"
    );
    // A manual one first.
    let manual = backup::create_managed(&s.folder, start, false).unwrap();
    assert!(!manual.automatic && manual.id.ends_with("-manual"));

    s.clock.advance_secs(61);
    let runs = tasks.run_due(s.node.lobby.now()).await;
    let b = runs.iter().find(|r| r.task == "backup").unwrap();
    assert!(!b.failed && b.count("bytes") > 0);
    let autos = || {
        backup::list(&s.folder)
            .into_iter()
            .filter(|b| b.automatic)
            .count()
    };
    assert_eq!(autos(), 1);
    // The hourly check inside the day does nothing.
    s.clock.advance_secs(3600);
    tasks.run_due(s.node.lobby.now()).await;
    assert_eq!(autos(), 1);
    // Ten days: ten automatic archives made, seven kept.
    for _ in 0..10 {
        s.clock.advance_secs(DAY_S + 1);
        tasks.run_due(s.node.lobby.now()).await;
    }
    assert_eq!(autos(), 7);
    let all = backup::list(&s.folder);
    assert!(
        all.iter().any(|b| b.id == manual.id),
        "the manual archive stays"
    );
    assert!(
        all.windows(2).all(|w| w[0].created_at >= w[1].created_at),
        "newest first"
    );
    // A leftover staging folder of a stopped server is cleaned at the next start.
    std::fs::create_dir_all(backup::dir(&s.folder).join(".tmp-backup-1-1")).unwrap();
    Tasks::new(
        s.node.clone(),
        s.folder.clone(),
        s.node.lobby.now(),
        std::time::Duration::from_secs(60),
    );
    assert!(!backup::dir(&s.folder).join(".tmp-backup-1-1").exists());
}

// ---- backup and restore ----------------------------------------------------------------------------

#[tokio::test]
async fn a_backup_taken_while_players_write_restores_into_an_empty_folder_and_answers_the_same_rows()
 {
    let s = srv().await;
    let me = s.player(ME_TAG).await;
    let mate = s.player(MATE_TAG).await;
    card(&me, 40).await;
    card(&mate, 12).await;
    sync(&me, 84).await;
    sync(&mate, 91).await;
    let (my_data, mate_data) = (user_data(&me).await, user_data(&mate).await);
    assert_eq!(my_data["userData"]["currentCareerLevel"], 40);

    // Players keep writing while the archive is taken.
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    // A third player syncs its tables without pause.
    let loader = s.player("Loader").await;
    let load = {
        let (loader, stop) = (loader.clone(), stop.clone());
        tokio::spawn(async move {
            let mut n = 0u32;
            while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                sync(&loader, 1_000 + n).await;
                n += 1;
            }
            n
        })
    };
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    let out = tempfile::tempdir().unwrap();
    let zip = out.path().join("x.zip");
    let folder = s.folder.clone();
    let z = zip.clone();
    let made = tokio::task::spawn_blocking(move || backup::create_archive(&folder, &z))
        .await
        .unwrap()
        .unwrap();
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    let writes = load.await.unwrap();
    assert!(made > 0 && writes > 0);

    // What the archive holds: both databases, the keys, server.toml, privacy.md; never the token.
    let names: Vec<String> = Reader::open(&zip)
        .unwrap()
        .entries
        .iter()
        .map(|e| e.name.clone())
        .collect();
    for want in [
        "registry.sqlite",
        "game.sqlite",
        "server.toml",
        "privacy.md",
        "keys/pin-pepper.key",
        "keys/ip-hash.key",
        "keys/grant-signing.key",
        // The recognition key (SERVER.md §3.1): a moved server keeps its `hostKey`.
        "keys/host.key",
    ] {
        assert!(names.iter().any(|n| n == want), "{want} in {names:?}");
    }
    assert!(
        !names
            .iter()
            .any(|n| n.contains("admin-token") || n.contains("lock") || n.contains("run.json"))
    );

    // Restore into an empty (missing) folder.
    let target = out.path().join("restored");
    let done = backup::restore(&zip, &target).unwrap();
    assert_eq!((done.registry_schema >= 1, done.game_schema), (true, 1));
    assert_eq!(
        std::fs::read_to_string(target.join("privacy.md")).unwrap(),
        "# Synthetic policy\n"
    );
    assert!(!target.join("admin-token").exists());
    assert!(!target.join(".restore-tmp").exists());
    assert_eq!(
        fi_node::host::public_key(&data::existing(Some(&target)).unwrap(), "host.key").unwrap(),
        fi_node::host::public_key(&s.folder, "host.key").unwrap(),
        "the same hostKey after restore"
    );
    let c = Connection::open(target.join("game.sqlite")).unwrap();
    let quick: String = c.query_row("PRAGMA quick_check", [], |r| r.get(0)).unwrap();
    assert_eq!(quick, "ok");

    // A server on the restored folder: the PINs verify against the restored hashes and keys, and
    // the cards and checkpoints are the ones that were taken.
    let restored = data::existing(Some(&target)).unwrap();
    let node = node_on(&restored, Arc::new(FakeClock::new(now_ms())));
    let router = fi_node::router(node);
    let (me2, mate2) = (
        reseat(&router, ME_TAG).await,
        reseat(&router, MATE_TAG).await,
    );
    assert_eq!(
        (me2.xuid, mate2.xuid),
        (me.xuid, mate.xuid),
        "the same XUIDs"
    );
    assert_eq!(user_data(&me2).await, my_data);
    assert_eq!(user_data(&mate2).await, mate_data);
    assert_eq!(
        (checkpoint(&me2).await, checkpoint(&mate2).await),
        (json!(84), json!(91))
    );
    // The copy is a snapshot of the live file: no table has more rows than the live one has now.
    let (live, copy) = (dump(&s.folder.game()), dump(&target.join("game.sqlite")));
    assert!(
        copy.iter().all(|(t, rows)| rows.len() <= live[t].len()),
        "a table grew in the copy"
    );
    assert!(!copy["game_player"].is_empty());
}

#[tokio::test]
async fn restore_refuses_a_non_empty_folder_a_newer_schema_a_damaged_archive_and_leaves_no_trace() {
    let s = srv().await;
    s.player(ME_TAG).await;
    let out = tempfile::tempdir().unwrap();
    let zip = out.path().join("ok.zip");
    backup::create_archive(&s.folder, &zip).unwrap();
    // The archive refuses to overwrite.
    assert_eq!(backup::create_archive(&s.folder, &zip).unwrap_err().exit, 2);

    let list = |p: &Path| -> Vec<String> {
        let mut v: Vec<String> = std::fs::read_dir(p)
            .map(|d| {
                d.flatten()
                    .map(|e| e.file_name().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default();
        v.sort();
        v
    };
    // Non-empty: refused, untouched.
    let full = out.path().join("full");
    std::fs::create_dir(&full).unwrap();
    std::fs::write(full.join("keep.txt"), "mine").unwrap();
    let e = backup::restore(&zip, &full).unwrap_err();
    assert_eq!(e.exit, 4);
    assert!(e.message.contains("not empty"));
    assert_eq!(list(&full), ["keep.txt"]);
    // An existing empty folder works; a missing archive is exit 1.
    assert_eq!(
        backup::restore(&out.path().join("nope.zip"), &out.path().join("e"))
            .unwrap_err()
            .exit,
        1
    );

    // A newer schema, in either database: refused before anything is put in place.
    for (db, version) in [("registry.sqlite", 99), ("game.sqlite", 99)] {
        let other = tempfile::tempdir().unwrap();
        let f = data::open(Some(other.path())).unwrap();
        data::ensure_keys(&f).unwrap();
        for file in ["registry.sqlite", "game.sqlite"] {
            std::fs::copy(s.folder.dir.join(file), f.dir.join(file)).unwrap();
        }
        // The copies carry no WAL: fold the source's first.
        s.node.game.checkpoint();
        s.node.lobby.registry().checkpoint().unwrap();
        for file in ["registry.sqlite", "game.sqlite"] {
            std::fs::copy(s.folder.dir.join(file), f.dir.join(file)).unwrap();
        }
        Connection::open(f.dir.join(db))
            .unwrap()
            .pragma_update(None, "user_version", version)
            .unwrap();
        let z = out.path().join(format!("newer-{db}.zip"));
        backup::create_archive(&f, &z).unwrap();
        let target = out.path().join(format!("t-{db}"));
        let e = backup::restore(&z, &target).unwrap_err();
        assert_eq!(e.exit, 4);
        assert!(
            e.message.contains("use a newer forzamp-server"),
            "{db}: {}",
            e.message
        );
        assert!(
            !target.exists(),
            "a folder this restore made is removed again"
        );
        // Into an existing empty folder it is left empty.
        let empty = out.path().join(format!("empty-{db}"));
        std::fs::create_dir(&empty).unwrap();
        assert!(backup::restore(&z, &empty).is_err());
        assert!(list(&empty).is_empty());
    }

    // A damaged archive: one flipped byte inside a stored entry fails its checksum.
    let mut bytes = std::fs::read(&zip).unwrap();
    let mid = bytes.len() / 3;
    bytes[mid] ^= 0xFF;
    let bad = out.path().join("bad.zip");
    std::fs::write(&bad, bytes).unwrap();
    let target = out.path().join("t-bad");
    std::fs::create_dir(&target).unwrap();
    assert_eq!(backup::restore(&bad, &target).unwrap_err().exit, 4);
    assert!(list(&target).is_empty());
    // Not a zip at all.
    std::fs::write(out.path().join("junk.zip"), b"hello").unwrap();
    assert_eq!(
        backup::restore(&out.path().join("junk.zip"), &out.path().join("t-junk"))
            .unwrap_err()
            .exit,
        4
    );
}

#[tokio::test]
async fn the_cli_commands_exit_as_the_contract_says() {
    let s = srv().await;
    s.player(ME_TAG).await;
    let out = tempfile::tempdir().unwrap();
    let (zip, data_dir_arg) = (
        out.path().join("c.zip"),
        s.folder.dir.to_str().unwrap().to_owned(),
    );
    let z = zip.to_str().unwrap().to_owned();
    let run = |a: Vec<String>| tokio::task::spawn_blocking(move || fi_node::cli::main(a));
    assert_eq!(
        run(args(&["backup", &z, "--data", &data_dir_arg]))
            .await
            .unwrap(),
        0
    );
    assert!(zip.is_file());
    assert_eq!(
        run(args(&["backup", &z, "--data", &data_dir_arg]))
            .await
            .unwrap(),
        2,
        "exists"
    );
    assert_eq!(
        run(args(&["backup", "--data", &data_dir_arg]))
            .await
            .unwrap(),
        2,
        "no file"
    );
    assert_eq!(
        run(args(&[
            "backup",
            &out.path().join("n.zip").to_string_lossy(),
            "--data",
            "/nonexistent-fi-dir"
        ]))
        .await
        .unwrap(),
        4
    );
    let t = out.path().join("r");
    let ts = t.to_str().unwrap().to_owned();
    assert_eq!(
        run(args(&["restore", &z])).await.unwrap(),
        2,
        "--data is required"
    );
    assert_eq!(
        run(args(&[
            "restore",
            &out.path().join("none.zip").to_string_lossy(),
            "--data",
            &ts
        ]))
        .await
        .unwrap(),
        1
    );
    assert_eq!(run(args(&["restore", &z, "--data", &ts])).await.unwrap(), 0);
    assert_eq!(
        run(args(&["restore", &z, "--data", &ts])).await.unwrap(),
        4,
        "now it is not empty"
    );
    // The restored folder holds the same player rows.
    assert_eq!(
        dump(&t.join("registry.sqlite"))
            .get("profile")
            .map(Vec::len),
        dump(&s.folder.registry()).get("profile").map(Vec::len)
    );
}

// ---- /admin/v1/backups --------------------------------------------------------------------------------

#[tokio::test]
async fn the_backups_routes_make_list_download_and_keep_seven_of_each_kind() {
    let s = srv().await;
    s.player(ME_TAG).await;
    assert!(s.call(Method::GET, "/admin/v1/status").await.json()["lastBackupAt"].is_null());
    let a = s.call(Method::POST, "/admin/v1/backups").await;
    assert_eq!(a.status, StatusCode::CREATED, "{:?}", a.json());
    let b = a.json();
    let id = b["id"].as_str().unwrap().to_owned();
    assert!(id.ends_with("-manual") && id.len() == 23, "{id}");
    assert_eq!(b["automatic"], false);
    assert!(b["bytes"].as_u64().unwrap() > 0);
    // The same second: a distinct id.
    let id2 = s.call(Method::POST, "/admin/v1/backups").await.json()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(id2, format!("{id}-2"));
    let list = s.call(Method::GET, "/admin/v1/backups").await.json();
    assert_eq!(list["backups"].as_array().unwrap().len(), 2);
    let status = s.call(Method::GET, "/admin/v1/status").await.json();
    assert_eq!(status["lastBackupAt"], b["createdAt"]);
    // The download is the file, as a zip attachment, and it restores.
    let d = s
        .call(Method::GET, &format!("/admin/v1/backups/{id}"))
        .await;
    assert_eq!(d.status, StatusCode::OK);
    assert_eq!(d.headers["content-type"], "application/zip");
    assert_eq!(
        d.headers["content-disposition"],
        format!("attachment; filename=\"{id}.zip\"")
    );
    assert_eq!(
        d.body,
        std::fs::read(backup::dir(&s.folder).join(format!("{id}.zip"))).unwrap()
    );
    let out = tempfile::tempdir().unwrap();
    let z = out.path().join("dl.zip");
    std::fs::write(&z, &d.body).unwrap();
    backup::restore(&z, &out.path().join("r")).unwrap();
    // Unknown and malformed ids are 404 BACKUP_NOT_FOUND; a path never leaks.
    for bad in ["20000101T000000Z-manual", "a.b", "..", "x%2F..%2Fregistry"] {
        let a = s
            .call(Method::GET, &format!("/admin/v1/backups/{bad}"))
            .await;
        assert_eq!(a.status, StatusCode::NOT_FOUND, "{bad}");
        assert_eq!(a.json()["error"]["code"], "BACKUP_NOT_FOUND");
    }
    // One at a time.
    let held = backup::Running::take(&s.folder).unwrap();
    let a = s.call(Method::POST, "/admin/v1/backups").await;
    assert_eq!(
        (a.status, a.json()["error"]["code"].as_str()),
        (StatusCode::CONFLICT, Some("BACKUP_RUNNING"))
    );
    drop(held);
    // Manual archives past seven are deleted, oldest first; automatic ones are not counted.
    backup::create_managed(&s.folder, now_ms(), true).unwrap();
    for _ in 0..9 {
        assert_eq!(
            s.call(Method::POST, "/admin/v1/backups").await.status,
            StatusCode::CREATED
        );
    }
    let list = s.call(Method::GET, "/admin/v1/backups").await.json();
    let l = list["backups"].as_array().unwrap();
    assert_eq!(l.iter().filter(|b| b["automatic"] == false).count(), 7);
    assert_eq!(l.iter().filter(|b| b["automatic"] == true).count(), 1);
    assert!(!l.iter().any(|b| b["id"] == id), "the oldest went");
    // No answer carries a path or the token.
    assert!(!String::from_utf8_lossy(&d.body[..64.min(d.body.len())]).contains(&s.token));
    // Auth: no token, no archive.
    let r = Request::builder()
        .uri(format!(
            "/admin/v1/backups/{}",
            l[0]["id"].as_str().unwrap()
        ))
        .body(Body::empty())
        .unwrap();
    assert_eq!(send(&s.router, r).await.status, StatusCode::UNAUTHORIZED);
}

// ---- logs -------------------------------------------------------------------------------------------------

#[test]
fn field_names_that_say_secret_are_dropped_by_whole_word() {
    for secret in [
        "pin",
        "PIN",
        "new_pin",
        "token",
        "admin_token",
        "sessionKey",
        "session_key",
        "key",
        "secret",
        "password",
        "address",
        "publicAddress",
        "client_ip",
        "ip",
        "addr",
        "keys",
    ] {
        assert!(logs::secret_field(secret), "{secret}");
    }
    for fine in [
        "name",
        "lobby",
        "xuid",
        "report",
        "mapping",
        "spinner",
        "monkey",
        "latency_ms",
        "status",
        "action",
        "target",
        "ipv",
        "pinned",
        "keyboard",
    ] {
        assert!(!logs::secret_field(fine), "{fine}");
    }
    assert_eq!(
        logs::mask_addresses("from 192.168.1.20 and 10.0.0.1:8140 or [fe80::1]:9"),
        "from <addr> and <addr>:8140 or <addr>:9"
    );
    assert_eq!(
        logs::mask_addresses("version 1.2.3 build 4.5.6.7.8"),
        "version 1.2.3 build 4.5.6.7.8"
    );
}

/// M2 review finding 6: where a player connects from and proofs are dropped by name too, and
/// bare IPv6 addresses are masked like IPv4 ones; Rust paths, clock times and versions are not.
#[test]
fn peers_proofs_and_bare_ipv6_are_redacted() {
    for secret in [
        "peer",
        "peer_addr",
        "remotePeer",
        "remote_endpoint",
        "client",
        "clientEndpoint",
        "source",
        "source_port",
        "udp_proof",
        "udpProof",
        "authorization",
        "auth_header",
        "bearer",
        "bearerToken",
        "peers",
    ] {
        assert!(logs::secret_field(secret), "{secret}");
    }
    for fine in [
        "xuid",
        "lobby",
        "resource",
        "sources_of",
        "proofread",
        "peering",
        "clients_n",
    ] {
        assert!(!logs::secret_field(fine), "{fine}");
    }
    for (text, masked) in [
        ("from fe80::1 now", "from <addr> now"),
        ("peer 2001:db8::5:7 left", "peer <addr> left"),
        ("loopback ::1.", "loopback <addr>."),
        (
            "full 2001:0db8:85a3:0000:0000:8a2e:0370:7334 x",
            "full <addr> x",
        ),
        ("mapped ::ffff:192.0.2.1 x", "mapped <addr> x"),
        ("at (fe80::a:b) and 2001:db8::1,", "at (<addr>) and <addr>,"),
        ("zone fe80::1%eth0", "zone <addr>%eth0"),
    ] {
        assert_eq!(logs::mask_addresses(text), masked, "{text}");
    }
    for kept in [
        "fi_node::game::rpc failed",
        "at 12:30:45 today",
        "version 1.2.3",
        "ratio 3:2",
        "Data::Bad",
        "mac aa:bb:cc:dd:ee:ff",
    ] {
        assert_eq!(logs::mask_addresses(kept), kept);
    }
    assert_eq!(
        logs::mask_addresses("from 192.168.1.20 and 10.0.0.1:8140 or [fe80::1]:9"),
        "from <addr> and <addr>:8140 or <addr>:9"
    );
}

#[tokio::test]
async fn the_ring_serves_lines_with_a_cursor_redacts_by_field_name_and_long_polls() {
    let s = srv().await;
    let logs_of = |q: &str| {
        let q = q.to_owned();
        let s = &s;
        async move { s.call(Method::GET, &format!("/admin/v1/logs{q}")).await }
    };
    // Emit through the real subscriber: secrets by name are dropped, values masked.
    tracing::info!(target: "fi_node::ops_test", marker = "a", pin = "482913", session_key = "k-secret", admin_token = "t-secret", client_ip = "203.0.113.9", public_address = "203.0.113.9:8140", peer = "203.0.113.9", note = "from 203.0.113.9 and fe80::9", lobby = "l-1", "ops marker one");
    let a = logs_of("").await;
    assert_eq!(a.status, StatusCode::OK, "{:?}", a.json());
    assert!(a.headers["cache-control"] == "no-store");
    let j = a.json();
    assert_eq!(j["dropped"], false);
    let lines = j["lines"].as_array().unwrap();
    assert!(lines.len() <= 200);
    let mine = lines
        .iter()
        .find(|l| l["message"] == "ops marker one")
        .unwrap();
    assert_eq!(mine["level"], "info");
    assert_eq!(mine["fields"]["lobby"], "l-1");
    assert_eq!(mine["fields"]["note"], "from <addr> and <addr>");
    for dropped in [
        "pin",
        "session_key",
        "admin_token",
        "client_ip",
        "public_address",
        "peer",
    ] {
        assert!(mine["fields"].get(dropped).is_none(), "{dropped} kept");
    }
    let ids: Vec<u64> = lines.iter().map(|l| l["id"].as_u64().unwrap()).collect();
    assert!(ids.windows(2).all(|w| w[0] < w[1]), "increasing ids");
    // Nothing in the ring carries a secret, a token, or an address of the test's callers.
    let ring = logs::global().read(None).unwrap();
    let text = serde_json::to_string(&ring).unwrap();
    for needle in [
        "482913",
        "k-secret",
        "t-secret",
        "203.0.113.9",
        "192.168.1.20",
        &s.token,
    ] {
        assert!(!text.contains(needle), "{needle} reached the ring");
    }
    // since: only newer lines, none → empty at once with wait=0 and the same cursor.
    let cursor = j["cursor"].as_str().unwrap().to_owned();
    let b = logs_of(&format!("?since={cursor}&wait=0")).await.json();
    let new_ids: Vec<u64> = b["lines"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l["id"].as_u64().unwrap())
        .collect();
    assert!(new_ids.iter().all(|i| *i > *ids.last().unwrap()));
    // A long poll over HTTP wakes on a new line. Other tests share the process-wide ring, so it
    // may wake on theirs first: it repeats until it has seen ours.
    let cursor = b["cursor"].as_str().unwrap().to_owned();
    let router = s.router.clone();
    let token = s.token.clone();
    let waiting = tokio::spawn(async move {
        let mut cursor = cursor;
        loop {
            let r = Request::builder()
                .uri(format!("/admin/v1/logs?since={cursor}&wait=10"))
                .header("authorization", format!("Bearer {token}"))
                .body(Body::empty())
                .unwrap();
            let j = send(&router, r).await.json();
            let seen = j["lines"]
                .as_array()
                .unwrap()
                .iter()
                .any(|l| l["message"] == "ops marker two" && l["level"] == "warn");
            if seen {
                return j;
            }
            cursor = j["cursor"].as_str().unwrap().to_owned();
        }
    });
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    tracing::warn!(target: "fi_node::ops_test", "ops marker two");
    tokio::time::timeout(std::time::Duration::from_secs(5), waiting)
        .await
        .unwrap()
        .unwrap();
    // Another boot's cursor starts at the oldest line with dropped: true; a malformed one is 400.
    let other = logs_of("?since=ffffffff.5&wait=0").await.json();
    assert_eq!(other["dropped"], true);
    assert_eq!(other["lines"][0]["id"], 1);
    for (q, field) in [
        ("?since=garbage", "since"),
        ("?since=zz.1.2", "since"),
        ("?wait=26", "wait"),
        ("?wait=-1", "wait"),
        ("?since=ffffffff.5&wait=x", "wait"),
    ] {
        let a = logs_of(q).await;
        assert_eq!(a.status, StatusCode::BAD_REQUEST, "{q}");
        assert_eq!(a.json()["error"]["field"], field, "{q}");
    }
}

#[tokio::test]
async fn a_long_poll_is_held_and_a_newer_poll_answers_the_older_one_at_once() {
    use std::time::Duration;
    let ring = Arc::new(logs::Ring::new());
    let cursor = ring.read(None).unwrap().cursor;
    let (r1, c1) = (ring.clone(), cursor.clone());
    let first = tokio::spawn(async move { r1.poll(&c1, Duration::from_secs(20)).await.unwrap() });
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(!first.is_finished(), "held while there is nothing new");
    let (r2, c2) = (ring.clone(), cursor.clone());
    let second = tokio::spawn(async move { r2.poll(&c2, Duration::from_secs(20)).await.unwrap() });
    let a = tokio::time::timeout(Duration::from_secs(2), first)
        .await
        .unwrap()
        .unwrap();
    assert!(a.lines.is_empty() && !a.dropped && a.cursor == cursor);
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(!second.is_finished());
    ring.push(1, "info", "hello".into(), serde_json::Map::new());
    let b = tokio::time::timeout(Duration::from_secs(2), second)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(b.lines.len(), 1);
    assert_eq!(b.lines[0].message, "hello");
    // `wait` runs out with no line: the same cursor.
    let c = ring
        .poll(&b.cursor, Duration::from_millis(50))
        .await
        .unwrap();
    assert!(c.lines.is_empty() && c.cursor == b.cursor);
}

#[tokio::test]
async fn the_ring_keeps_the_last_five_thousand_lines() {
    let ring = logs::Ring::new();
    for i in 0..5_200u64 {
        ring.push(
            i as i64,
            "info",
            format!("line {i}"),
            serde_json::Map::new(),
        );
    }
    let first = ring.read(None).unwrap();
    assert_eq!(first.lines.len(), 200);
    assert_eq!(first.lines.last().unwrap().id, 5_200);
    // A cursor older than the ring: from the oldest held (id 201), dropped.
    let old = format!("{}.10", first.cursor.split_once('.').unwrap().0);
    let a = ring.read(Some(&old)).unwrap();
    assert!(a.dropped);
    assert_eq!(a.lines[0].id, 201);
    assert_eq!(a.lines.len(), 500);
    // Right behind the oldest: not dropped.
    let edge = format!("{}.200", first.cursor.split_once('.').unwrap().0);
    assert!(!ring.read(Some(&edge)).unwrap().dropped);
}

// ---- a held long-poll is not a slow request ---------------------------------------------------------------

#[tokio::test]
async fn a_long_poll_answered_at_its_hold_time_is_not_logged_as_slow() {
    use axum::routing::get;
    assert!(fi_runtime::http::is_long_poll(
        &Method::GET,
        Some("since=a.1&wait=0")
    ));
    assert!(fi_runtime::http::is_long_poll(
        &Method::GET,
        Some("x=1&since=")
    ));
    assert!(!fi_runtime::http::is_long_poll(
        &Method::POST,
        Some("since=1")
    ));
    assert!(!fi_runtime::http::is_long_poll(
        &Method::GET,
        Some("sincere=1")
    ));
    assert!(!fi_runtime::http::is_long_poll(&Method::GET, None));

    let _ = srv().await; // installs the ring subscriber
    async fn held() -> &'static str {
        tokio::time::sleep(std::time::Duration::from_millis(1100)).await;
        "ok"
    }
    let app = Router::new()
        .route("/seat/v1/friends", get(held))
        .route("/seat/v1/other", get(held))
        .layer(axum::middleware::from_fn(fi_runtime::http::request_context));
    let cursor = logs::global().read(None).unwrap().cursor;
    let slow_lines = || {
        logs::global()
            .read(Some(&cursor))
            .unwrap()
            .lines
            .into_iter()
            .filter(|l| l.message == "request refused or slow")
            .count()
    };
    let before = slow_lines();
    let get_ = |uri: &'static str| {
        let app = app.clone();
        async move {
            let r = Request::builder().uri(uri).body(Body::empty()).unwrap();
            app.oneshot(r).await.unwrap().status()
        }
    };
    assert_eq!(
        get_("/seat/v1/friends?since=0.0&wait=25").await,
        StatusCode::OK
    );
    assert_eq!(slow_lines(), before, "a held long-poll is not slow");
    // A real slow request still warns.
    assert_eq!(get_("/seat/v1/other").await, StatusCode::OK);
    assert_eq!(slow_lines(), before + 1);
}

/// One line per game-plane request (OD-254 M2 live bug: no line said what the game asked or got):
/// `rpc` the class's last segment and the method, the HTTP status, the xtsw header's status and
/// code, the refusal's code, `ms` and the caller's XUID as a number; at `info` for an HTTP error
/// or an Xls error (so the default filter and `GET /admin/v1/logs` show it), at `debug` for a
/// success (not in the default ring). Never a body, a session key or an address.
#[tokio::test]
async fn every_game_request_has_one_line_and_errors_reach_the_ring() {
    let s = srv().await;
    let p = s.player("Logline").await;
    let start = logs::global().read(None).unwrap().cursor;
    let mine = |ring: &fi_protocol::admin::AdminLogs| -> Vec<Json> {
        ring.lines
            .iter()
            .filter(|l| l.message == "game request")
            .map(|l| serde_json::to_value(l).unwrap())
            .filter(|l| l["fields"]["xuid"] == p.xuid)
            .collect()
    };
    // A success: debug, so not in the ring under the default filter.
    card(&p, 9).await;
    // An Xls error: a livery nobody kept is error 1.
    let bad = rpc(
        &p,
        CV,
        "RetrieveVersionedLiveryById",
        &json!({"versionedLiveryId": 987_654}),
    )
    .await;
    assert_eq!(bad, Err(1));
    // A method this server does not serve: 404 before the body is read.
    let not = rpc_bytes(&p, CV, "NoSuchMethod", b"secret-body-bytes").await;
    assert_eq!(not.status, StatusCode::NOT_FOUND);
    let ring = logs::global().read(Some(&start)).unwrap();
    let lines = mine(&ring);
    assert_eq!(lines.len(), 2, "{lines:?}");
    let xls = &lines[0];
    assert_eq!(xls["level"], "info");
    assert_eq!(
        xls["fields"]["rpc"],
        "ContentVersioning.RetrieveVersionedLiveryById"
    );
    assert_eq!(xls["fields"]["status"], 200);
    assert_eq!(
        (
            xls["fields"]["xtsw_status"].clone(),
            xls["fields"]["xtsw_code"].clone()
        ),
        (json!(2), json!(1))
    );
    assert!(xls["fields"]["ms"].as_u64().is_some());
    let nf = &lines[1];
    assert_eq!(nf["fields"]["rpc"], "ContentVersioning.NoSuchMethod");
    assert_eq!(nf["fields"]["status"], 404);
    assert_eq!(nf["fields"]["xtsw_status"], -1);
    assert_eq!(nf["fields"]["refusal"], "GAME.NOT_SERVED");
    let text = serde_json::to_string(&ring).unwrap();
    assert!(!text.contains(&p.key), "the session key reached the ring");
    assert!(!text.contains("secret-body-bytes"));
    // A request refused by the seat check: the line has XUID 0 and the seat refusal.
    let mut stranger = p.clone();
    stranger.key = "0".repeat(43);
    let before = logs::global().read(None).unwrap().cursor;
    let r = rpc_bytes(&stranger, USER, "GetPermissionsTable", &[0, 0, 0, 150]).await;
    assert_ne!(r.status, StatusCode::OK);
    let after = logs::global().read(Some(&before)).unwrap();
    assert!(
        after.lines.iter().any(|l| {
            let v = serde_json::to_value(l).unwrap();
            l.message == "game request"
                && v["fields"]["xuid"] == 0
                && v["fields"]["refusal"] == "seat"
                && v["fields"]["rpc"] == "User.GetPermissionsTable"
        }),
        "{after:?}"
    );
}
