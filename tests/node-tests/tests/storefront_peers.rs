//! The Storefront between the players of one server (OD-254 M2 S4; production's multi-player
//! expectations of `fi-db-tests/tests/pg_storefront.rs` and `matchmaking-tests` re-pointed at
//! game.sqlite): B downloads A's shared livery (M2 acceptance 2); marks count once per player and
//! three reports take a file off; vinyl groups and tunes are versioned, shared, found, downloaded
//! and capped; the 512-livery cap and the drafts' cap; every stored upload records the
//! fi-peerdata rules version; the answer to an id the server never stored (open design item S11).

mod common;

use common::*;
use fi_peerdata_tests::{container, design, rgba_png};
use serde_json::{Value as Json, json};

const PROFILE: &str = "Forza.WebServices.OnlineProfile";
const CV: &str = "Forza.WebServices.ContentVersioning";
const SF: &str = "Forza.WebServices.Storefront";
const SL: &str = "Forza.WebServices.StorefrontLivery";
const SG: &str = "Forza.WebServices.StorefrontLayerGroup";
const ST: &str = "Forza.WebServices.StorefrontTuning";
const OTHER_CAR: u32 = 247;

async fn livery(c: &Client, name: &str, layers: usize) -> (i64, Vec<u8>) {
    let bytes = container(&design(layers));
    let up = json!({"name": name, "carId": CAR, "numberOfLayers": layers, "data": hex(&bytes)});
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

fn header(title: &str) -> Json {
    json!({"Title": title, "Description": "", "Type": 2, "KeywordOne": 0, "KeywordTwo": 0})
}

async fn share_livery(c: &Client, id: i64, title: &str, preview: &[u8]) -> Result<i64, u32> {
    rpc(
        c,
        SL,
        "Create",
        &json!({"fileHeader": header(title),
            "liveryDescription": {"base": {"VersionedLiveryId": id}},
            "previewData": hex(preview)}),
    )
    .await
    .map(|r| r["contentFileId"].as_i64().unwrap())
}

async fn search(c: &Client, method: &str, s: Json) -> Vec<i64> {
    rpc(
        c,
        SF,
        method,
        &json!({"searchParameters": s, "maxFiles": 50}),
    )
    .await
    .unwrap()["searchResults"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["Id"].as_i64().unwrap())
        .collect()
}

async fn mine(c: &Client, file_type: i64) -> Vec<Json> {
    rpc(
        c,
        SF,
        "GetMyFileList",
        &json!({"fileType": file_type, "maxFiles": 0}),
    )
    .await
    .unwrap()["files"]
        .as_array()
        .unwrap()
        .clone()
}

async fn retrieve(c: &Client, id: i64, thumbnail: Option<bool>) -> Result<Json, u32> {
    let mut p = json!({"versionedLiveryId": id});
    if let Some(t) = thumbnail {
        p["returnThumbnail"] = json!(t);
    }
    rpc(c, CV, "RetrieveVersionedLiveryById", &p).await
}

fn count(run: &Run, sql: &str) -> i64 {
    run.db().query_row(sql, [], |r| r.get(0)).unwrap()
}

#[tokio::test]
async fn b_downloads_as_shared_livery_and_it_counts_once() {
    let run = start().await;
    let a = run.app.clone();
    let b = run.player(MATE_TAG).await;
    let (id, bytes) = livery(&a, "gold", 3).await;
    let (preview, _) = rgba_png(816, 459, &[]);
    let file = share_livery(&a, id, "Gold", &preview).await.unwrap();
    // B finds it, sees the re-encode as its preview, and downloads the design.
    assert_eq!(search(&b, "SearchLiveryFiles", json!({})).await, [file]);
    assert_eq!(
        search(&b, "SearchLiveryFiles", json!({"GamerTag": "test"})).await,
        [file]
    );
    let heavy = rpc(
        &b,
        SF,
        "GetFileHeavyWeightData",
        &json!({"fileIds": [file]}),
    )
    .await
    .unwrap();
    let re = fi_peerdata::livery_thumbnail(&preview, fi_peerdata::Thumb::Big).unwrap();
    assert_eq!(heavy["fileData"][0]["PreviewPayload"], hex(&re));
    assert_eq!(heavy["fileData"][0]["VersionedContentId"], id);
    let got = retrieve(&b, id, Some(false)).await.unwrap();
    assert_eq!(got["versionedLiveryData"]["data"], hex(&bytes));
    assert_eq!(got["versionedLiveryData"]["creatorXuid"], a.xuid);
    // One download per player: again, with a thumbnail (a car in a lobby), the owner's own,
    // and AddReference all leave it at one.
    retrieve(&b, id, Some(false)).await.unwrap();
    retrieve(&b, id, Some(true)).await.unwrap();
    retrieve(&b, id, None).await.unwrap();
    retrieve(&a, id, Some(false)).await.unwrap();
    rpc(
        &b,
        CV,
        "AddReferenceToVersionedLivery",
        &json!({"versionedLiveryId": id}),
    )
    .await
    .unwrap();
    assert_eq!(mine(&a, 2).await[0]["DownloadCount"], 1);
    // A third player's AddReference is a download too.
    let c = run.player("Third").await;
    rpc(
        &c,
        CV,
        "AddReferenceToVersionedLivery",
        &json!({"versionedLiveryId": id}),
    )
    .await
    .unwrap();
    assert_eq!(mine(&a, 2).await[0]["DownloadCount"], 2);
    // A shared livery survives its owner's repaint (production's `remove_unshared_in`).
    rpc(
        &a,
        CV,
        "RemoveReferenceToVersionedLivery",
        &json!({"versionedLiveryId": id}),
    )
    .await
    .unwrap();
    assert!(retrieve(&b, id, None).await.is_ok());
    // Removing the file leaves the livery to its owner; then a repaint takes it off.
    rpc(&a, SF, "RemoveFile", &json!({"fileId": file}))
        .await
        .unwrap();
    rpc(
        &a,
        CV,
        "RemoveReferenceToVersionedLivery",
        &json!({"versionedLiveryId": id}),
    )
    .await
    .unwrap();
    assert_eq!(retrieve(&b, id, None).await, Err(1));
    // Its design blob went with it (no draft or livery names it any more but A's draft).
    assert_eq!(count(&run, "SELECT count(*) FROM livery_blob"), 1);
    assert_eq!(count(&run, "SELECT count(*) FROM storefront_mark"), 0);
}

#[tokio::test]
async fn an_id_the_server_never_stored_is_xls_error_1() {
    let run = start().await;
    let b = run.player(MATE_TAG).await;
    for id in [12_345_i64, 0x3FFF_FFFF_FFFF_FFFF, 0x4000_0000_0000_0001] {
        let a = rpc_raw(
            &b,
            CV,
            "RetrieveVersionedLiveryById",
            &json!({"versionedLiveryId": id}),
        )
        .await;
        assert_eq!(a.status, 200);
        assert_eq!(a.headers["content-type"], "bin/xtsw");
        // Status word 2 (error), code 1, the message's length, "no such livery".
        assert_eq!(a.body, fi_xtsw::error_envelope(1, "no such livery"));
        assert_eq!(
            hex(&a.body),
            "00000002000000010000000e6e6f2073756368206c6976657279"
        );
    }
}

#[tokio::test]
async fn marks_count_once_and_three_reports_take_a_file_off() {
    let run = start().await;
    let owner = run.app.clone();
    let viewers = [
        run.player("ViewerOne").await,
        run.player("ViewerTwo").await,
        run.player("ViewerThree").await,
    ];
    let (id, _) = livery(&owner, "gold", 7).await;
    let fid = share_livery(&owner, id, "Gold", &[]).await.unwrap();
    let v0 = &viewers[0];
    for (m, who) in [
        ("IncrementLikes", v0),
        ("IncrementLikes", v0),
        ("IncrementLikes", &owner),
        ("IncrementLikes", &viewers[1]),
        ("IncrementViews", v0),
        ("IncrementUsage", v0),
    ] {
        rpc(who, SF, m, &json!({"fileId": fid})).await.unwrap();
    }
    rpc(
        v0,
        SF,
        "BatchIncrementViews",
        &json!({"fileIds": [fid, fid, 99_999]}),
    )
    .await
    .unwrap();
    let row: (i64, i64, i64) = run
        .db()
        .query_row(
            "SELECT likes, views, uses FROM storefront_file WHERE id = ?1",
            [fid],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    assert_eq!(row, (2, 1, 1));
    let own = &mine(&owner, 2).await[0];
    assert_eq!(
        (own["LikeCount"].clone(), own["UseCount"].clone()),
        (json!(2), json!(1))
    );
    // Reports: once per player; the third takes it off for everyone but its owner.
    for v in [v0, v0, &viewers[1]] {
        rpc(v, SF, "ReportContent", &json!({"fileId": fid}))
            .await
            .unwrap();
    }
    assert_eq!(search(v0, "SearchLiveryFiles", json!({})).await, [fid]);
    rpc(&viewers[2], SF, "ReportContent", &json!({"fileId": fid}))
        .await
        .unwrap();
    assert!(search(v0, "SearchLiveryFiles", json!({})).await.is_empty());
    let off = rpc(v0, SF, "GetFileHeavyWeightData", &json!({"fileIds": [fid]}))
        .await
        .unwrap();
    assert_eq!(off["fileData"], json!([]));
    let own = mine(&owner, 2).await;
    assert_eq!(own.len(), 1);
    assert_eq!(own[0]["IsUnderReview"], true);
    // An off file counts nothing; shared again it stays off, and the owner cannot remove it.
    rpc(v0, SF, "IncrementLikes", &json!({"fileId": fid}))
        .await
        .unwrap();
    assert_eq!(mine(&owner, 2).await[0]["LikeCount"], 2);
    assert_eq!(share_livery(&owner, id, "Again", &[]).await, Err(1));
    rpc(&owner, SF, "RemoveFile", &json!({"fileId": fid}))
        .await
        .unwrap();
    assert_eq!(mine(&owner, 2).await.len(), 1);
    // Another livery of the same design by the owner stays off too.
    let (same, _) = livery(&owner, "gold copy", 7).await;
    assert_eq!(share_livery(&owner, same, "Copy", &[]).await, Err(1));
    // Curated: the most used first, the viewer's own last.
    let (l1, _) = livery(&viewers[0], "mine", 2).await;
    let f1 = share_livery(&viewers[0], l1, "Mine", &[]).await.unwrap();
    let (l2, _) = livery(&viewers[1], "theirs", 4).await;
    let f2 = share_livery(&viewers[1], l2, "Theirs", &[]).await.unwrap();
    let curated = rpc(
        v0,
        SF,
        "GetCuratedContent",
        &json!({"curationParameters": {"ContentType": 2, "CarId": CAR}, "maxContentResults": 20}),
    )
    .await
    .unwrap();
    let order: Vec<i64> = curated["curatedContent"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["Id"].as_i64().unwrap())
        .collect();
    assert_eq!(order, [f2, f1]);
    // Follows: another served player, never oneself; the flag shows on its files.
    rpc(
        v0,
        SF,
        "ToggleFollowedCreator",
        &json!({"creatorXuid": viewers[1].xuid, "followCreator": true}),
    )
    .await
    .unwrap();
    rpc(v0, SF, "AddFavoriteUser", &json!({"favoriteXuid": v0.xuid}))
        .await
        .unwrap();
    let r = rpc(
        v0,
        SF,
        "SearchLiveryFiles",
        &json!({"searchParameters": {}, "maxFiles": 10}),
    )
    .await
    .unwrap();
    for f in r["searchResults"].as_array().unwrap() {
        assert_eq!(f["IsCreatorFollowed"], f["Id"] == f2, "{f}");
    }
}

fn parts() -> Json {
    json!({"base": {"m_TireBrand": 3, "m_WheelStyle": 7}, "m_CarParts": [11, 12, 13]})
}

fn tuning() -> Json {
    json!({"base": {"m_FrontDownforce": 1.5, "m_RearDownforce": 2.25, "m_BrakeBias": 0.5},
        "m_GearRatios": [3.25, 2.5, 1.75]})
}

#[tokio::test]
async fn vinyl_groups_and_tunes_are_versioned_shared_found_and_downloaded() {
    let run = start().await;
    let (a, b) = (run.app.clone(), run.player(MATE_TAG).await);
    // A vinyl group: the library entry, then its version; another player's name is unknown.
    let group = |name: &str, data: &[u8]| {
        json!({"name": name, "numberOfLayers": 4, "isLocked": false, "creatorXuid": 0,
            "data": hex(data)})
    };
    rpc(
        &a,
        PROFILE,
        "UpdateLiveryGroup",
        &group("Flames", &[1, 2, 3]),
    )
    .await
    .unwrap();
    rpc(&a, PROFILE, "UpdateLiveryGroup", &group("Empty", &[]))
        .await
        .unwrap();
    let big = vec![0; fi_peerdata::content::MAX_LAYER_GROUP + 1];
    rpc(&a, PROFILE, "UpdateLiveryGroup", &group("Big", &big))
        .await
        .unwrap();
    assert_eq!(
        count(&run, "SELECT count(*) FROM game_layer_group_draft"),
        1
    );
    let (thumb, _) = rgba_png(64, 36, &[]);
    let create = json!({"name": "Flames", "thumbnail": hex(&thumb)});
    assert_eq!(
        rpc(&b, CV, "CreateVersionedLayerGroup", &create).await,
        Err(1)
    );
    for name in ["Empty", "Big"] {
        assert_eq!(
            rpc(&a, CV, "CreateVersionedLayerGroup", &json!({"name": name})).await,
            Err(1)
        );
    }
    // A replay (the same request id) answers the id it minted.
    let id_of = |r: Json| r["versionedLayerGroupId"].as_i64().unwrap();
    let rid = next_id();
    let first = rpc_with(
        &a,
        CV,
        "CreateVersionedLayerGroup",
        &create,
        &a.key,
        &rid,
        None,
    )
    .await;
    let again = rpc_with(
        &a,
        CV,
        "CreateVersionedLayerGroup",
        &create,
        &a.key,
        &rid,
        None,
    )
    .await;
    let gid = id_of(outcome(&first, CV, "CreateVersionedLayerGroup").unwrap());
    assert_eq!(
        id_of(outcome(&again, CV, "CreateVersionedLayerGroup").unwrap()),
        gid
    );
    // Renaming or deleting the library entry leaves the version.
    rpc(
        &a,
        PROFILE,
        "RenameLiveryGroup",
        &json!({"oldName": "Flames", "newName": "Fire"}),
    )
    .await
    .unwrap();
    rpc(&a, PROFILE, "DeleteLiveryGroup", &json!({"name": "Fire"}))
        .await
        .unwrap();
    assert_eq!(
        count(&run, "SELECT count(*) FROM game_layer_group_draft"),
        0
    );
    let seen = rpc(
        &b,
        CV,
        "RetrieveVersionedLayerGroupById",
        &json!({"versionedLayerGroupId": gid}),
    )
    .await
    .unwrap()["versionedLayerGroupData"]
        .clone();
    assert_eq!(seen["name"], "Flames");
    assert_eq!(seen["numberOfLayers"], 4);
    assert_eq!(seen["creatorXuid"], a.xuid);
    assert_eq!(seen["data"], hex(&[1, 2, 3]));
    // Another player gets the server's re-encode of the thumbnail; the owner its own bytes.
    let re = fi_peerdata::livery_thumbnail(&thumb, fi_peerdata::Thumb::Big).unwrap();
    assert_eq!(seen["thumbnailData"], hex(&re));
    let own = rpc(
        &a,
        CV,
        "RetrieveVersionedLayerGroupById",
        &json!({"versionedLayerGroupId": gid}),
    )
    .await
    .unwrap();
    assert_eq!(own["versionedLayerGroupData"]["thumbnailData"], hex(&thumb));

    // A tune from a setup (its own car only) and from structs; retrieved with A as creator.
    let setup = json!({"carId": CAR, "name": "Grip", "binaryVersion": 3, "isLocked": false,
        "creatorName": "", "creatorXuid": 0, "installedParts": parts(), "tuning": tuning()});
    rpc(&a, PROFILE, "UpdateCarSetup", &setup).await.unwrap();
    // A car the catalog does not know: acknowledged, not kept.
    let mut bad = setup.clone();
    bad["carId"] = json!(1215);
    bad["name"] = json!("Nul");
    rpc(&a, PROFILE, "UpdateCarSetup", &bad).await.unwrap();
    assert_eq!(count(&run, "SELECT count(*) FROM game_car_setup"), 1);
    assert_eq!(
        rpc(
            &a,
            CV,
            "CreateVersionedTune",
            &json!({"name": "Grip", "carId": OTHER_CAR})
        )
        .await,
        Err(1)
    );
    let tid = rpc(
        &a,
        CV,
        "CreateVersionedTune",
        &json!({"name": "Grip", "carId": CAR}),
    )
    .await
    .unwrap()["versionedTuneId"]
        .as_i64()
        .unwrap();
    let raw = json!({"carId": OTHER_CAR, "installedParts": parts(), "tuning": tuning()});
    let tid2 = rpc(&a, CV, "CreateVersionedTuneFromStructs", &raw)
        .await
        .unwrap()["versionedTuneId"]
        .as_i64()
        .unwrap();
    let mut nul = raw.clone();
    nul["carId"] = json!(1215);
    assert_eq!(
        rpc(&a, CV, "CreateVersionedTuneFromStructs", &nul).await,
        Err(1)
    );
    let t = rpc(
        &b,
        CV,
        "RetrieveVersionedTuneById",
        &json!({"versionedTuneId": tid}),
    )
    .await
    .unwrap()["versionedTuneData"]
        .clone();
    assert_eq!(
        (
            t["CarId"].clone(),
            t["BinaryVersion"].clone(),
            t["CreatorXuid"].clone(),
            t["CreatorName"].clone()
        ),
        (json!(CAR), json!(3), json!(a.xuid), json!(ME_TAG))
    );
    assert_eq!(
        t["InstalledParts"]["m_CarParts"].as_array().unwrap()[..3],
        [json!(11), json!(12), json!(13)]
    );
    assert_eq!(t["Tuning"]["base"]["m_RearDownforce"], 2.25);

    // Share both; the tune is found by its class and track; B's downloads count once.
    let gf = rpc(
        &a,
        SG,
        "Create",
        &json!({"fileHeader": header("Flames"),
            "layerGroupDescription": {"base": {"VersionedLayerGroupId": gid, "NumberOfLayers": 4}},
            "fileName": "", "previewData": ""}),
    )
    .await
    .unwrap()["contentFileId"]
        .as_i64()
        .unwrap();
    let tf = rpc(
        &a,
        ST,
        "Create",
        &json!({"fileHeader": header("Grip"),
            "tuningDescription": {"base": {"VersionedTuneId": tid, "MakeId": 1, "ModelId": CAR,
                "ClassId": 4, "TrackId": 12, "PerformanceIndex": 700}},
            "fileName": "", "payloadSize": 0, "previewData": ""}),
    )
    .await
    .unwrap()["contentFileId"]
        .as_i64()
        .unwrap();
    assert_eq!(search(&b, "SearchLayerGroupFiles", json!({})).await, [gf]);
    assert!(search(&b, "SearchLiveryFiles", json!({})).await.is_empty());
    assert_eq!(
        search(&b, "SearchTuningFiles", json!({"ClassId": 4})).await,
        [tf]
    );
    // A class no catalog car has and the tune does not name.
    assert!(
        search(&b, "SearchTuningFiles", json!({"ClassId": 999}))
            .await
            .is_empty()
    );
    assert_eq!(
        search(&b, "SearchTuningFiles", json!({"TrackId": 12})).await,
        [tf]
    );
    assert!(
        search(&b, "SearchTuningFiles", json!({"TrackId": 13}))
            .await
            .is_empty()
    );
    // Not one's own: A's file of another player's item is refused.
    assert_eq!(
        rpc(
            &b,
            ST,
            "Create",
            &json!({"fileHeader": header("Mine"),
                "tuningDescription": {"base": {"VersionedTuneId": tid}}, "previewData": ""}),
        )
        .await,
        Err(1)
    );
    for _ in 0..2 {
        rpc(
            &b,
            CV,
            "RetrieveVersionedLayerGroupById",
            &json!({"versionedLayerGroupId": gid}),
        )
        .await
        .unwrap();
        rpc(
            &b,
            CV,
            "RetrieveVersionedTuneById",
            &json!({"versionedTuneId": tid}),
        )
        .await
        .unwrap();
    }
    assert_eq!(mine(&a, 2).await.len(), 2);
    assert!(mine(&a, 2).await.iter().all(|f| f["DownloadCount"] == 1));

    // The cap keeps the newest MAX_VERSIONS unshared tunes, never a shared one.
    for _ in 0..fi_node::game::storefront::MAX_VERSIONS {
        rpc(&a, CV, "CreateVersionedTuneFromStructs", &raw)
            .await
            .unwrap();
    }
    assert_eq!(
        count(&run, "SELECT count(*) FROM game_tune"),
        fi_node::game::storefront::MAX_VERSIONS + 1
    );
    assert!(
        rpc(
            &b,
            CV,
            "RetrieveVersionedTuneById",
            &json!({"versionedTuneId": tid})
        )
        .await
        .is_ok(),
        "shared: kept"
    );
    assert_eq!(
        rpc(
            &a,
            CV,
            "RetrieveVersionedTuneById",
            &json!({"versionedTuneId": tid2})
        )
        .await,
        Err(1),
        "the oldest unshared: dropped"
    );
    // Every stored upload records the rules version it passed.
    let v = i64::from(fi_peerdata::RULES_VERSION);
    for table in ["game_layer_group", "game_tune", "game_car_setup"] {
        assert_eq!(
            count(
                &run,
                &format!("SELECT count(*) FROM {table} WHERE validator_version <> {v}")
            ),
            0,
            "{table}"
        );
    }
    assert_eq!(
        count(
            &run,
            &format!("SELECT count(*) FROM game_layer_group WHERE thumbnail_version = {v}")
        ),
        1
    );
}

#[tokio::test]
async fn the_512_livery_cap_takes_off_the_oldest_unshared_and_drafts_keep_five() {
    let run = start().await;
    let a = run.app.clone();
    let b = run.player(MATE_TAG).await;
    let bytes = container(&design(2));
    // One shared livery first (the oldest): never taken off by the cap.
    let (shared, _) = livery(&a, "s", 2).await;
    share_livery(&a, shared, "Kept", &[]).await.unwrap();
    let cap = fi_store::area::liveries::MAX_PER_PLAYER;
    let mut ids = Vec::new();
    for i in 0..cap {
        let up = json!({"name": format!("p{i}"), "carId": CAR, "numberOfLayers": 2,
            "data": hex(&bytes)});
        rpc(&a, PROFILE, "UpdateLivery", &up).await.unwrap();
        let r = rpc(
            &a,
            CV,
            "CreateVersionedLivery",
            &json!({"name": format!("p{i}"), "carId": CAR}),
        )
        .await
        .unwrap();
        ids.push(r["versionedLiveryId"].as_i64().unwrap());
    }
    // 513 visible would be one past the cap: the oldest unshared (ids[0]) went.
    assert_eq!(
        count(
            &run,
            "SELECT count(*) FROM game_livery WHERE hidden_at IS NULL"
        ),
        cap
    );
    assert_eq!(retrieve(&b, ids[0], None).await, Err(1));
    assert!(retrieve(&b, ids[1], None).await.is_ok());
    assert!(retrieve(&b, shared, None).await.is_ok());
    // Its row stays (the id is never minted again); the drafts keep the newest five; one blob.
    assert_eq!(count(&run, "SELECT count(*) FROM game_livery"), cap + 1);
    assert_eq!(
        count(&run, "SELECT count(*) FROM game_livery_draft"),
        fi_store::area::liveries::MAX_DRAFTS
    );
    assert_eq!(count(&run, "SELECT count(*) FROM livery_blob"), 1);
    let v = i64::from(fi_peerdata::RULES_VERSION);
    assert_eq!(
        count(
            &run,
            &format!("SELECT count(*) FROM livery_blob WHERE validator_version = {v}")
        ),
        1
    );
    // A refused upload (a bare design) drops the draft of that name: the create is Xls 1.
    let up = json!({"name": "p5", "carId": CAR, "numberOfLayers": 2, "data": hex(&design(2))});
    rpc(&a, PROFILE, "UpdateLivery", &up).await.unwrap();
    assert_eq!(
        rpc(
            &a,
            CV,
            "CreateVersionedLivery",
            &json!({"name": "p5", "carId": CAR})
        )
        .await,
        Err(1)
    );
}

/// M2 review finding 1 (production's `VISIBLE` in `fi_db::storefront` and `fi_db::liveries`): a
/// banned player's shared files and its liveries and vinyl groups by id are nobody else's to
/// search, see, download or mark; its rows are kept and an unban brings everything back.
#[tokio::test]
async fn a_banned_players_files_and_liveries_are_hidden_until_unbanned() {
    let run = start().await;
    let (a, b) = (run.app.clone(), run.player("Bravo").await);
    let (id, bytes) = livery(&b, "gold", 3).await;
    let (preview, _) = rgba_png(816, 459, &[]);
    let file = share_livery(&b, id, "Gold", &preview).await.unwrap();
    let group = json!({"name": "Flames", "numberOfLayers": 4, "isLocked": false,
        "creatorXuid": 0, "data": hex(&[1, 2, 3])});
    rpc(&b, PROFILE, "UpdateLiveryGroup", &group).await.unwrap();
    let gid = rpc(
        &b,
        CV,
        "CreateVersionedLayerGroup",
        &json!({"name": "Flames"}),
    )
    .await
    .unwrap()["versionedLayerGroupId"]
        .as_i64()
        .unwrap();
    let heavy = move |c: Client| async move {
        rpc(
            &c,
            SF,
            "GetFileHeavyWeightData",
            &json!({"fileIds": [file]}),
        )
        .await
        .unwrap()["fileData"]
            .as_array()
            .unwrap()
            .len()
    };
    let shared = json!({"versionedItemId": id, "fileType": 2});
    let group_of = json!({"versionedLayerGroupId": gid});
    // Before the ban: A finds, sees and downloads all of it.
    assert_eq!(search(&a, "SearchLiveryFiles", json!({})).await, [file]);
    assert_eq!(heavy(a.clone()).await, 1);
    assert_eq!(
        rpc(&a, SF, "GetFileDataIfShared", &shared).await.unwrap()["found"],
        true
    );
    assert!(retrieve(&a, id, Some(true)).await.is_ok());
    assert!(
        rpc(&a, CV, "RetrieveVersionedLayerGroupById", &group_of)
            .await
            .is_ok()
    );
    run.node
        .lobby
        .registry()
        .ban("Bravo", false, now_ms())
        .unwrap()
        .expect("Bravo is registered");
    // Banned: no search, no details, no "is it shared", no livery or group by id, no download
    // and no mark counted.
    assert_eq!(
        search(&a, "SearchLiveryFiles", json!({})).await,
        Vec::<i64>::new()
    );
    assert_eq!(
        search(&a, "SearchLiveryFiles", json!({"GamerTag": "brav"})).await,
        Vec::<i64>::new()
    );
    assert_eq!(heavy(a.clone()).await, 0);
    assert_eq!(
        rpc(&a, SF, "GetFileDataIfShared", &shared).await.unwrap()["found"],
        false
    );
    assert_eq!(retrieve(&a, id, Some(true)).await, Err(1));
    assert_eq!(retrieve(&a, id, Some(false)).await, Err(1));
    assert_eq!(
        rpc(&a, CV, "RetrieveVersionedLayerGroupById", &group_of).await,
        Err(1)
    );
    rpc(
        &a,
        CV,
        "AddReferenceToVersionedLivery",
        &json!({"versionedLiveryId": id}),
    )
    .await
    .unwrap();
    rpc(&a, SF, "IncrementLikes", &json!({"fileId": file}))
        .await
        .unwrap();
    let marks = |run: &Run| count(run, "SELECT downloads + likes FROM storefront_file");
    assert_eq!(marks(&run), 0, "nothing counted on a banned player's file");
    // The rows are kept; an unban brings them back.
    assert_eq!(count(&run, "SELECT count(*) FROM storefront_file"), 1);
    assert!(run.node.lobby.registry().unban("Bravo").unwrap());
    assert_eq!(search(&a, "SearchLiveryFiles", json!({})).await, [file]);
    assert_eq!(heavy(a.clone()).await, 1);
    let got = retrieve(&a, id, Some(false)).await.unwrap();
    assert_eq!(got["versionedLiveryData"]["data"], hex(&bytes));
    assert!(
        rpc(&a, CV, "RetrieveVersionedLayerGroupById", &group_of)
            .await
            .is_ok()
    );
    assert_eq!(marks(&run), 1, "the download counts again");
}
