//! Purge by XUID (OD-254 M2 S1; DESIGN.md §7.3): a self delete, and the owner's `admin reset`,
//! remove the registry row first (the XUID goes to `retired_id`), then every game row of the
//! player in `game.sqlite`; another player's rows stay. A crash between the two halves is
//! finished by the purge at start (`fi_node::game::finish_erasures`), which is idempotent.

mod common;

use axum::http::Method;
use common::*;
use serde_json::json;

const USER: &str = "Forza.WebServices.User";
const PROFILE: &str = "Forza.WebServices.OnlineProfile";

/// The profile tables' sync of `c` at checkpoint `tran`.
fn tables(tran: u32) -> serde_json::Value {
    json!({"transactionId": tran, "garageCars": [{"id": 1, "carId": CAR}]})
}

/// Logon and a profile tables' sync for `c`.
async fn play(c: &Client, level: u32) {
    rpc(
        c,
        USER,
        "Logon",
        &json!({"loginData": {"currentCareerLevel": level, "currentBadgeId": 1,
            "currentPlayerTitleId": 2, "titleVersion": 7}}),
    )
    .await
    .unwrap();
    rpc(c, PROFILE, "UpdateAllTables", &tables(level))
        .await
        .unwrap();
}

fn rows(run: &Run, table: &str, xuid: u64) -> i64 {
    run.db()
        .query_row(
            &format!("SELECT count(*) FROM {table} WHERE xuid = ?1"),
            [xuid as i64],
            |r| r.get(0),
        )
        .unwrap()
}

fn rows_of(run: &Run, xuid: u64) -> i64 {
    ["game_player", "game_logon", "game_profile_table"]
        .iter()
        .map(|t| rows(run, t, xuid))
        .sum()
}

/// The career level `c`'s own UserData answers (read from its stored card).
async fn level(c: &Client) -> u64 {
    rpc(c, "Xls.WebServices.User", "GetUserData", &json!({}))
        .await
        .unwrap()["userData"]["currentCareerLevel"]
        .as_u64()
        .unwrap()
}

#[tokio::test]
async fn a_self_delete_purges_the_players_game_rows_only() {
    let run = start().await;
    let a = run.app.clone();
    let b = run.player(MATE_TAG).await;
    play(&a, 12).await;
    play(&b, 30).await;
    assert_eq!((level(&a).await, level(&b).await), (12, 30));
    assert_eq!(rows_of(&run, a.xuid), 3);

    let gone = seat(
        &run.router,
        Method::DELETE,
        &format!("/seat/v1/profiles/{ME_TAG}"),
        None,
        common::identity(ME_TAG),
    )
    .await;
    assert_eq!(gone.status, 204, "{:?}", gone.json());
    // The registry row went first, then the game rows, before the answer.
    assert!(run.node.lobby.registry().is_retired(a.xuid).unwrap());
    assert_eq!(rows_of(&run, a.xuid), 0);
    assert_eq!(rows_of(&run, b.xuid), 3);
    assert_eq!(level(&b).await, 30);
    // Nothing is left for the start-up purge to do.
    let left = fi_node::game::finish_erasures(&run.node.lobby.registry(), &run.node.game).unwrap();
    assert_eq!(left, 0);
}

#[tokio::test]
async fn a_crash_between_the_registry_and_the_game_purge_is_finished_at_start() {
    let run = start().await;
    let a = run.app.clone();
    let b = run.player(MATE_TAG).await;
    play(&a, 12).await;
    play(&b, 30).await;
    // Only the first half: the registry erases the name (as a crash right after its commit
    // would leave it); the game rows are still there.
    let now = now_ms();
    assert!(
        run.node
            .lobby
            .registry()
            .reset(ME_TAG, now)
            .unwrap()
            .is_some()
    );
    assert_eq!(rows_of(&run, a.xuid), 3);
    // The next start finishes it, and again finds nothing.
    let n = fi_node::game::finish_erasures(&run.node.lobby.registry(), &run.node.game).unwrap();
    assert_eq!(n, 3);
    assert_eq!(rows_of(&run, a.xuid), 0);
    assert_eq!(rows_of(&run, b.xuid), 3);
    let again = fi_node::game::finish_erasures(&run.node.lobby.registry(), &run.node.game).unwrap();
    assert_eq!(again, 0, "idempotent");
    assert_eq!(level(&b).await, 30);

    // A fresh process on the same files does the same (the purge runs before serving).
    let reopened = fi_node::game::GamePlane::open(
        &run.dir.path().join("game.sqlite"),
        &[("fh2".to_owned(), data_dir())].into(),
    )
    .unwrap();
    assert_eq!(
        fi_node::game::finish_erasures(&run.node.lobby.registry(), &reopened).unwrap(),
        0
    );
}

#[tokio::test]
async fn admin_reset_purges_the_game_rows_while_the_server_runs() {
    let run = start_on_files().await;
    let a = run.app.clone();
    let b = run.player(MATE_TAG).await;
    play(&a, 12).await;
    play(&b, 30).await;
    let data = run.dir.path().to_string_lossy().into_owned();
    // The owner's CLI is another opener of both files; the server keeps its own writer.
    let code = tokio::task::spawn_blocking(move || {
        fi_node::admin::main(&["--data".into(), data, "reset".into(), ME_TAG.into()])
    })
    .await
    .unwrap();
    assert_eq!(code, 0);
    assert_eq!(rows_of(&run, a.xuid), 0);
    assert_eq!(rows_of(&run, b.xuid), 3);
    // The server still writes and reads the same file.
    play(&b, 31).await;
    assert_eq!(level(&b).await, 31);
    assert!(run.node.lobby.registry().is_retired(a.xuid).unwrap());
}

/// M2 review finding 10: a write of the player queued behind its purge (a request that passed
/// the seat check before the erase) refuses inside the writer instead of filling the rows again.
/// The purge here runs alone, so the player's session is still live, as in that window.
#[tokio::test]
async fn a_write_after_the_purge_never_fills_the_rows_again() {
    let run = start().await;
    let a = run.app.clone();
    let b = run.player(MATE_TAG).await;
    play(&a, 12).await;
    play(&b, 30).await;
    assert!(run.node.game.purge_players(&[a.xuid]).await.unwrap() > 0);
    assert_eq!(rows_of(&run, a.xuid), 0);
    for (key, method, params) in [
        (
            USER,
            "Logon",
            json!({"loginData": {"currentCareerLevel": 3, "currentBadgeId": 1,
                "currentPlayerTitleId": 2, "titleVersion": 7}}),
        ),
        (PROFILE, "UpdateAllTables", tables(3)),
    ] {
        let r = rpc_raw(&a, key, method, &params).await;
        assert_eq!(r.status, 503, "{method}: {:?}", r.json());
    }
    assert_eq!(rows_of(&run, a.xuid), 0, "nothing came back");
    // Another player plays on.
    play(&b, 31).await;
    assert_eq!(level(&b).await, 31);
}
