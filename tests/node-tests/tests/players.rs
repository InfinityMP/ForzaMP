//! Two players on one server (OD-254 M1, SERVER.md §9 "every player of the server"): each sees
//! the other's livery by id, their logon and profile rows never collide, the storefront lists the
//! other's file but only its owner edits it, and the profile settings name the other player. The
//! leaderboards and ghosts are dropped (owner, 2026-12-04).

mod common;

use common::*;
use fi_peerdata_tests::{container, design, rgba_png};
use serde_json::{Value as Json, json};

const PROFILE: &str = "Forza.WebServices.OnlineProfile";
const CV: &str = "Forza.WebServices.ContentVersioning";
const SF: &str = "Forza.WebServices.Storefront";
const SL: &str = "Forza.WebServices.StorefrontLivery";
const USER: &str = "Forza.WebServices.User";

async fn livery(c: &Client, name: &str) -> (i64, Vec<u8>) {
    let bytes = container(&design(3));
    let up = json!({"name": name, "carId": CAR, "numberOfLayers": 3, "data": hex(&bytes)});
    rpc(c, PROFILE, "UpdateLivery", &up).await.unwrap();
    let id = rpc(
        c,
        CV,
        "CreateVersionedLivery",
        &json!({"name": name, "carId": CAR}),
    )
    .await
    .unwrap()["versionedLiveryId"]
        .as_i64()
        .unwrap();
    (id, bytes)
}

async fn retrieve(c: &Client, id: i64) -> Result<Json, u32> {
    rpc(
        c,
        CV,
        "RetrieveVersionedLiveryById",
        &json!({"versionedLiveryId": id}),
    )
    .await
}

#[tokio::test]
async fn each_player_sees_the_others_livery_by_id() {
    let run = start().await;
    let a = run.app.clone();
    let b = run.player(MATE_TAG).await;
    assert_ne!(a.xuid, b.xuid);
    // The same draft name on both: two drafts, two liveries.
    let (ida, bytes) = livery(&a, "paint").await;
    let (idb, _) = livery(&b, "paint").await;
    assert_ne!(ida, idb);
    let got = retrieve(&b, ida).await.unwrap();
    assert_eq!(got["versionedLiveryData"]["data"], hex(&bytes));
    assert_eq!(got["versionedLiveryData"]["creatorXuid"], a.xuid);
    assert_eq!(got["versionedLiveryData"]["carId"], CAR);
    let got = retrieve(&a, idb).await.unwrap();
    assert_eq!(got["versionedLiveryData"]["creatorXuid"], b.xuid);
    // B cannot remove A's livery; A can.
    rpc(
        &b,
        CV,
        "RemoveReferenceToVersionedLivery",
        &json!({"versionedLiveryId": ida}),
    )
    .await
    .unwrap();
    assert!(retrieve(&a, ida).await.is_ok());
    rpc(
        &a,
        CV,
        "RemoveReferenceToVersionedLivery",
        &json!({"versionedLiveryId": ida}),
    )
    .await
    .unwrap();
    assert_eq!(retrieve(&b, ida).await.unwrap_err(), 1);
    // An id this server never minted (a save from another server) is a miss.
    assert_eq!(retrieve(&b, 12_345).await.unwrap_err(), 1);
}

#[tokio::test]
async fn the_share_preview_reaches_the_other_player_as_the_re_encode() {
    let run = start().await;
    let a = run.app.clone();
    let b = run.player(MATE_TAG).await;
    let (id, _) = livery(&a, "p").await;
    let (preview, _) = rgba_png(816, 459, &[]);
    let share = json!({"fileHeader": {"Title": "Mine", "Description": "", "Type": 2,
            "KeywordOne": 0, "KeywordTwo": 0},
        "liveryDescription": {"base": {"VersionedLiveryId": id}},
        "previewData": hex(&preview)});
    let file = rpc(&a, SL, "Create", &share).await.unwrap()["contentFileId"]
        .as_i64()
        .unwrap();
    let re = fi_peerdata::livery_thumbnail(&preview, fi_peerdata::Thumb::Big).unwrap();
    let d = retrieve(&b, id).await.unwrap();
    assert_eq!(d["versionedLiveryData"]["liveryThumbnail"], hex(&re));
    assert_eq!(d["versionedLiveryData"]["liveryThumbnailSmall"], "");
    // B finds the file, owned by A, with the re-encode as its preview.
    let found = rpc(
        &b,
        SF,
        "SearchLiveryFiles",
        &json!({"searchParameters": {}, "maxFiles": 10}),
    )
    .await
    .unwrap();
    let list = found["searchResults"].as_array().unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0]["Id"], file);
    assert_eq!(list[0]["Creator"]["qwXuid"], a.xuid);
    let heavy = rpc(
        &b,
        SF,
        "GetFileHeavyWeightData",
        &json!({"fileIds": [file]}),
    )
    .await
    .unwrap();
    assert_eq!(heavy["fileData"][0]["PreviewPayload"], hex(&re));
    assert_eq!(heavy["fileData"][0]["VersionedContentId"], id);
    // Only the owner edits or removes it; B's own list is empty.
    rpc(&b, SF, "RemoveFile", &json!({"fileId": file}))
        .await
        .unwrap();
    rpc(
        &b,
        SF,
        "ChangeFileTitle",
        &json!({"fileId": file, "newTitle": "Taken"}),
    )
    .await
    .unwrap();
    let mine = rpc(
        &b,
        SF,
        "GetMyFileList",
        &json!({"fileType": 2, "maxFiles": 10}),
    )
    .await
    .unwrap();
    assert_eq!(mine["files"].as_array().unwrap().len(), 0);
    let mine = rpc(
        &a,
        SF,
        "GetMyFileList",
        &json!({"fileType": 2, "maxFiles": 10}),
    )
    .await
    .unwrap();
    assert_eq!(mine["files"][0]["Title"], "Mine");
}

#[tokio::test]
async fn logon_and_profile_rows_never_collide() {
    let run = start().await;
    let a = run.app.clone();
    let b = run.player(MATE_TAG).await;
    for (c, level) in [(&a, 12), (&b, 30)] {
        let params = json!({"loginData": {"currentCareerLevel": level, "currentBadgeId": 1,
            "currentPlayerTitleId": 2, "titleVersion": 7}});
        rpc(c, USER, "Logon", &params).await.unwrap();
    }
    for (c, level) in [(&a, 12), (&b, 30)] {
        let u = rpc(c, "Xls.WebServices.User", "GetUserData", &json!({}))
            .await
            .unwrap();
        assert_eq!(u["userData"]["currentCareerLevel"], level);
        assert_eq!(u["userData"]["wzGamerTag"], c.tag.as_str());
    }
    let db = run.db();
    let rows: i64 = db
        .query_row("SELECT count(*) FROM game_logon", [], |r| r.get(0))
        .unwrap();
    assert_eq!(rows, 2);
    let names: i64 = db
        .query_row("SELECT count(*) FROM game_player", [], |r| r.get(0))
        .unwrap();
    assert_eq!(names, 2);
    // The profile settings name the other player by its registered gamertag.
    let s = live(
        &b,
        "profile.xboxlive.com",
        &format!("/users/xuid({})/profile/settings?settings=Gamertag", a.xuid),
        None,
    )
    .await;
    assert_eq!(s.status, 200);
    assert_eq!(s.json()["profileUsers"][0]["settings"][0]["value"], ME_TAG);
}
