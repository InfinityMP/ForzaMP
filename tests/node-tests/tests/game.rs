//! The game plane's uploads through fi-peerdata: a livery is kept only as the game's container; a
//! refusal is the game's upload failure (Xls error 1), never a crash. Plus the seat's checks in
//! front of it all (SERVER.md §9). The ghosts are dropped with the leaderboards (owner,
//! 2026-12-04).

mod common;

use common::*;
use fi_peerdata_tests::{container, design};
use serde_json::json;

const PROFILE: &str = "Forza.WebServices.OnlineProfile";
const CV: &str = "Forza.WebServices.ContentVersioning";

#[tokio::test]
async fn a_bare_design_is_refused_and_a_container_is_kept() {
    let run = start().await;
    let bare = design(3);
    let up = |data: &[u8], name: &str| json!({"name": name, "carId": 247, "numberOfLayers": 3, "data": hex(data)});
    // Bare vlrc: acknowledged as a blocked upload is, then no livery to create (Xls 1).
    let r = rpc(&run.app, PROFILE, "UpdateLivery", &up(&bare, "bare")).await;
    assert!(r.is_ok(), "the upload is acknowledged");
    let c = rpc(
        &run.app,
        CV,
        "CreateVersionedLivery",
        &json!({"name": "bare", "carId": 247}),
    )
    .await;
    assert_eq!(c.unwrap_err(), 1);
    // The container: kept, created, retrieved byte for byte.
    let cont = container(&bare);
    assert!(
        rpc(&run.app, PROFILE, "UpdateLivery", &up(&cont, "mine"))
            .await
            .is_ok()
    );
    let c = rpc(
        &run.app,
        CV,
        "CreateVersionedLivery",
        &json!({"name": "mine", "carId": 247}),
    )
    .await
    .unwrap();
    let id = c["versionedLiveryId"].as_i64().unwrap();
    assert!(id > 0);
    let got = rpc(
        &run.app,
        CV,
        "RetrieveVersionedLiveryById",
        &json!({"versionedLiveryId": id}),
    )
    .await
    .unwrap();
    assert_eq!(got["versionedLiveryData"]["data"], hex(&cont));
    assert_eq!(got["versionedLiveryData"]["creatorXuid"], run.app.xuid);
    // An unknown id never leaks.
    let none = rpc(
        &run.app,
        CV,
        "RetrieveVersionedLiveryById",
        &json!({"versionedLiveryId": id + 1}),
    )
    .await;
    assert_eq!(none.unwrap_err(), 1);
    // A replay of the create answers the id it minted, and the id is no fact id's bits.
    let replay = rpc_with(
        &run.app,
        CV,
        "CreateVersionedLivery",
        &json!({"name": "mine", "carId": 247}),
        &run.app.key,
        "424242",
        None,
    )
    .await;
    let first = outcome(&replay, CV, "CreateVersionedLivery").unwrap();
    let again = rpc_with(
        &run.app,
        CV,
        "CreateVersionedLivery",
        &json!({"name": "mine", "carId": 247}),
        &run.app.key,
        "424242",
        None,
    )
    .await;
    assert_eq!(outcome(&again, CV, "CreateVersionedLivery").unwrap(), first);
    assert_ne!(first["versionedLiveryId"].as_i64().unwrap(), id);
    // Removed: a miss, and the id is never minted again (its row stays hidden).
    assert!(
        rpc(
            &run.app,
            CV,
            "RemoveReferenceToVersionedLivery",
            &json!({"versionedLiveryId": id})
        )
        .await
        .is_ok()
    );
    let gone = rpc(
        &run.app,
        CV,
        "RetrieveVersionedLiveryById",
        &json!({"versionedLiveryId": id}),
    )
    .await;
    assert_eq!(gone.unwrap_err(), 1);
    let hidden: i64 = run
        .db()
        .query_row(
            "SELECT count(*) FROM game_livery WHERE id = ?1 AND hidden_at IS NOT NULL",
            [id],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(hidden, 1);
}

#[tokio::test]
async fn the_seat_guards_the_game_plane() {
    use axum::body::Body;
    use axum::http::Request;
    let run = start().await;
    let user = "Forza.WebServices.User";
    let body = fi_xtsw::encode_params(
        fi_xtsw::Schema::fh2(),
        user,
        "GetPermissionsTable",
        &json!({}),
    )
    .unwrap();
    let req = |session: Option<&str>, game: Option<&str>| {
        let mut b = Request::builder()
            .method("POST")
            .uri(format!("/{RPC_HOST}/Services.FH2Release/o.xtsw"))
            .header(
                "x-fh2-original-url",
                format!("https://{RPC_HOST}/Services.FH2Release/o.xtsw"),
            )
            .header("x-fh2-request-id", next_id())
            .header("x-classname", class_header(user))
            .header("x-method", "GetPermissionsTable");
        if let Some(s) = session {
            b = b.header("x-fi-session", s);
        }
        if let Some(g) = game {
            b = b.header("x-fi-game", g);
        }
        b.body(Body::from(body.clone())).unwrap()
    };
    let unknown = "ab".repeat(32);
    for (session, game, status, code) in [
        (None, Some("fh2"), 401, "SESSION_NOT_FOUND"),
        (
            Some(unknown.as_str()),
            Some("fh2"),
            401,
            "SESSION_NOT_FOUND",
        ),
        (Some(run.app.key.as_str()), None, 400, "GAME_REQUIRED"),
        (Some(run.app.key.as_str()), Some("nfs"), 400, "GAME_INVALID"),
    ] {
        let a = send(&run.router, req(session, game)).await;
        assert_eq!(
            (a.status.as_u16(), a.json()["error"]["code"].as_str()),
            (status, Some(code)),
            "{session:?} {game:?}"
        );
    }
    let ok = send(&run.router, req(Some(&run.app.key), Some("fh2"))).await;
    assert_eq!(ok.status, 200);
    // A missing original URL or request id: the game plane's own 400.
    let mut bad = req(Some(&run.app.key), Some("fh2"));
    bad.headers_mut().remove("x-fh2-original-url");
    let a = send(&run.router, bad).await;
    assert_eq!(
        (a.status.as_u16(), a.json()["code"].as_str()),
        (400, Some("REQUEST.INVALID"))
    );
    // An unserved method is 404 GAME.NOT_SERVED before the body is read.
    let a = rpc_raw(
        &run.app,
        "Forza.WebServices.Storefront",
        "SearchPhotoFiles",
        &json!({}),
    )
    .await;
    assert_eq!(
        (a.status.as_u16(), a.json()["code"].as_str()),
        (404, Some("GAME.NOT_SERVED"))
    );
    // A dropped surface's method (the leaderboards, owner 2026-12-04): an empty success.
    let a = rpc(
        &run.app,
        "Forza.WebServices.Scoreboard",
        "GetRows",
        &json!({}),
    )
    .await
    .unwrap();
    assert_eq!(a["rows"], json!([]));
    // A write naming another XUID is refused.
    let foreign = live(
        &run.app,
        "userpresence.xboxlive.com",
        &format!(
            "/users/xuid({})/devices/current/titles/current",
            run.app.xuid + 1
        ),
        Some(json!({})),
    )
    .await;
    assert_eq!(
        (foreign.status.as_u16(), foreign.json()["code"].as_str()),
        (403, Some("GAME.FOREIGN_XUID"))
    );
}
