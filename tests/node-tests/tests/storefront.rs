//! The Storefront's designs through forzamp-server's game plane: the player's own shared designs
//! with production's filters, ordering, limits and edits; a design fi-peerdata refuses is never
//! listed (other players' files: tests/players.rs). The golden half compares the copied
//! builders and tables with the values and bytes recorded from production's
//! (`fi_surfaces::game::proxy::universe::storefront`, `fi_db::storefront`, `inbox::clean_text`,
//! `boards::game_time` (`forza::game_time` here), `forza::user_data`; `fixtures/golden.txt`).

mod common;

use common::*;
use fi_node::game::storefront as ours;
use fi_peerdata_tests::{container, design};
use serde_json::{Value as Json, json};

const SF: &str = "Forza.WebServices.Storefront";
const SL: &str = "Forza.WebServices.StorefrontLivery";
const CV: &str = "Forza.WebServices.ContentVersioning";
const PROFILE: &str = "Forza.WebServices.OnlineProfile";
/// A second catalog car (the pool tests' Pagani).
const OTHER_CAR: u32 = 247;

/// An own livery of `layers` layers on `car`, created as the game does: its versioned id.
async fn own_livery(run: &Run, name: &str, car: u32, layers: usize) -> i64 {
    let up = json!({"name": name, "carId": car, "numberOfLayers": layers,
        "data": hex(&container(&design(layers)))});
    rpc(&run.app, PROFILE, "UpdateLivery", &up).await.unwrap();
    rpc(
        &run.app,
        CV,
        "CreateVersionedLivery",
        &json!({"name": name, "carId": car}),
    )
    .await
    .unwrap()["versionedLiveryId"]
        .as_i64()
        .unwrap()
}

fn create(id: i64, title: &str, description: &str, k1: i64, k2: i64, preview: &[u8]) -> Json {
    json!({"fileHeader": {"Title": title, "Description": description, "Type": 2,
            "KeywordOne": k1, "KeywordTwo": k2},
        "liveryDescription": {"base": {"VersionedLiveryId": id}},
        "previewData": hex(preview)})
}

async fn share(run: &Run, params: &Json) -> Result<i64, u32> {
    rpc(&run.app, SL, "Create", params)
        .await
        .map(|r| r["contentFileId"].as_i64().unwrap())
}

async fn search(run: &Run, s: Json, max: i64) -> Vec<Json> {
    rpc(
        &run.app,
        SF,
        "SearchLiveryFiles",
        &json!({"searchParameters": s, "maxFiles": max}),
    )
    .await
    .unwrap()["searchResults"]
        .as_array()
        .unwrap()
        .clone()
}

fn ids(list: &[Json]) -> Vec<i64> {
    list.iter().map(|f| f["Id"].as_i64().unwrap()).collect()
}

async fn heavy(run: &Run, ids: &[i64]) -> Vec<Json> {
    rpc(
        &run.app,
        SF,
        "GetFileHeavyWeightData",
        &json!({"fileCount": ids.len(), "fileIds": ids}),
    )
    .await
    .unwrap()["fileData"]
        .as_array()
        .unwrap()
        .clone()
}

async fn mine(run: &Run) -> Vec<Json> {
    rpc(
        &run.app,
        SF,
        "GetMyFileList",
        &json!({"fileType": 2, "maxFiles": 0}),
    )
    .await
    .unwrap()["files"]
        .as_array()
        .unwrap()
        .clone()
}

async fn retrieve(run: &Run, id: i64) -> Result<Json, u32> {
    rpc(
        &run.app,
        CV,
        "RetrieveVersionedLiveryById",
        &json!({"versionedLiveryId": id}),
    )
    .await
}

#[tokio::test]
async fn own_designs_are_shared_searched_edited_and_removed() {
    let run = start().await;
    // 14 designs: even ones on the Supra with KEYWORD 1 = 1, every third with KEYWORD 2 = 25,
    // the first three "blue", design i with i + 1 layers and a preview of [i; 4].
    let mut livery = Vec::new();
    let mut file = Vec::new();
    for i in 0..14usize {
        let car = if i % 2 == 0 { CAR } else { OTHER_CAR };
        let id = own_livery(&run, &format!("d{i}"), car, i + 1).await;
        let (k1, k2) = (
            if i % 2 == 0 { 1 } else { 0 },
            if i % 3 == 0 { 25 } else { 0 },
        );
        let desc = if i < 3 { "Blue stripes" } else { "red" };
        let f = share(
            &run,
            &create(id, &format!("Design {i}"), desc, k1, k2, &[i as u8; 4]),
        )
        .await
        .unwrap();
        assert!(f >= 1);
        livery.push(id);
        file.push(f);
    }
    // A re-share of the same livery is the same file, its header updated (as production).
    let again = share(
        &run,
        &create(livery[0], "Design 0", "Blue stripes", 1, 25, &[0; 4]),
    )
    .await;
    assert_eq!(again, Ok(file[0]));
    // Nothing to share: an unknown livery, a bad keyword is kept as 0.
    assert_eq!(
        share(&run, &create(livery[13] + 1, "x", "", 0, 0, &[])).await,
        Err(1)
    );

    // Newest first (same instant: the higher id first), the default length 50, then paging.
    let all = search(&run, json!({}), 0).await;
    let mut newest = file.clone();
    newest.sort_unstable_by(|a, b| b.cmp(a));
    assert_eq!(ids(&all), newest);
    assert!(all.iter().all(|f| f["Creator"]["qwXuid"] == run.app.xuid
        && f["Creator"]["wzGamerTag"] == ME_TAG
        && f["PopularityRating"] == 0
        && f["IsCreatorFollowed"] == false));
    assert_eq!(ids(&search(&run, json!({}), 5).await), newest[..5].to_vec());
    // Filters: model, make (unknown make: nothing), keywords, text, gamertag prefix, layers.
    let count = |s: Json| {
        let run = &run;
        async move { search(run, s, 0).await.len() }
    };
    assert_eq!(count(json!({"ModelId": CAR})).await, 7);
    assert_eq!(count(json!({"MakeId": 999_999})).await, 0);
    assert_eq!(count(json!({"KeywordOneId": 1})).await, 7);
    assert_eq!(count(json!({"KeywordTwoId": 25})).await, 5);
    assert_eq!(count(json!({"ManualSearchKeywords": "  BLUE "})).await, 3);
    assert_eq!(count(json!({"ManualSearchKeywords": "design 1"})).await, 5);
    assert_eq!(count(json!({"GamerTag": "TES"})).await, 14);
    assert_eq!(count(json!({"GamerTag": "zz"})).await, 0);
    assert_eq!(count(json!({"NumberOfLayers": 3})).await, 3);

    // Heavy data: in the order asked, unknown ids left out, previews on the first 12 only.
    let mut asked: Vec<i64> = file.clone();
    asked.insert(3, 0x4000_0001);
    asked.insert(5, 99_999);
    let h = heavy(&run, &asked).await;
    assert_eq!(ids(&h), file);
    for (i, f) in h.iter().enumerate() {
        let want = if i < 12 {
            hex(&[i as u8; 4])
        } else {
            String::new()
        };
        assert_eq!(f["PreviewPayload"], want, "file {i}");
        assert_eq!(f["VersionedContentId"], livery[i]);
        assert_eq!(f["Type"], 2);
        assert_eq!(f["Owner"]["qwXuid"], run.app.xuid);
    }
    assert_eq!(h[0]["Title"], "Design 0");

    // The owner's list, the share screen's question, the keywords, curated content empty.
    assert_eq!(mine(&run).await.len(), 14);
    let other_type = rpc(&run.app, SF, "GetMyFileList", &json!({"fileType": 3})).await;
    assert_eq!(other_type.unwrap()["files"], json!([]));
    let shared = rpc(
        &run.app,
        SF,
        "GetFileDataIfShared",
        &json!({"versionedItemId": livery[4], "fileType": 2}),
    )
    .await
    .unwrap();
    assert_eq!(
        (
            shared["found"].clone(),
            shared["storefrontData"]["Id"].clone()
        ),
        (json!(true), json!(file[4]))
    );
    let unshared = own_livery(&run, "solo", CAR, 2).await;
    let no = rpc(
        &run.app,
        SF,
        "GetFileDataIfShared",
        &json!({"versionedItemId": unshared, "fileType": 2}),
    )
    .await
    .unwrap();
    assert_eq!(no["found"], false);
    let k = rpc(
        &run.app,
        SF,
        "GetFileKeywords",
        &json!({"maxKeywordResults": 3}),
    )
    .await
    .unwrap();
    assert_eq!(k["keywords"].as_array().unwrap().len(), 3);
    let curated = rpc(
        &run.app,
        SF,
        "GetCuratedContent",
        &json!({"curationParameters": {"ContentType": 2, "CarId": CAR}, "maxContentResults": 20}),
    )
    .await
    .unwrap();
    // Production's curated content: the visible files of that type and car, the most used first,
    // the caller's own last (here every file is the caller's: the seven on the Supra).
    let curated = curated["curatedContent"].as_array().unwrap();
    assert_eq!(curated.len(), 7);
    assert!(
        curated
            .iter()
            .all(|f| f["Creator"]["qwXuid"] == run.app.xuid && f["Ordinal"] == CAR)
    );

    // Edits: cleaned and bounded as production; marks and reports on one's own file count nothing
    // (production's `mark_in`; other players' marks: storefront_peers.rs).
    for (m, p) in [
        (
            "ChangeFileTitle",
            json!({"fileId": file[1], "newTitle": "  A   very\u{0007} long title here "}),
        ),
        (
            "ChangeFileDescription",
            json!({"fileId": file[1], "newDescription": "Gold\nand  green"}),
        ),
        ("IncrementLikes", json!({"fileId": file[1]})),
        ("IncrementUsage", json!({"fileId": file[1]})),
        ("IncrementViews", json!({"fileId": file[1]})),
        (
            "BatchIncrementViews",
            json!({"fileCount": 2, "fileIds": [file[1], file[2]]}),
        ),
        ("ReportContent", json!({"fileId": file[1]})),
        ("SynchronizeSharedFiles", json!({})),
    ] {
        assert!(rpc(&run.app, SF, m, &p).await.is_ok(), "{m}");
    }
    assert!(
        rpc(
            &run.app,
            CV,
            "AddReferenceToVersionedLivery",
            &json!({"versionedLiveryId": livery[1]})
        )
        .await
        .is_ok()
    );
    let h = heavy(&run, &[file[1]]).await;
    assert_eq!(h[0]["Title"], "A very long titl");
    assert_eq!(h[0]["Description"], "Gold and green");
    assert_eq!(h[0]["PopularityRating"], 0);
    let edited = mine(&run).await;
    let row = edited.iter().find(|f| f["Id"] == file[1]).unwrap();
    assert_eq!(
        (
            row["LikeCount"].clone(),
            row["UseCount"].clone(),
            row["DownloadCount"].clone(),
            row["IsUnderReview"].clone()
        ),
        (json!(0), json!(0), json!(0), json!(false))
    );
    // Removal.
    assert!(
        rpc(&run.app, SF, "RemoveFile", &json!({"fileId": file[1]}))
            .await
            .is_ok()
    );
    assert_eq!(mine(&run).await.len(), 13);
    assert!(!ids(&search(&run, json!({}), 0).await).contains(&file[1]));
    assert!(heavy(&run, &[file[1]]).await.is_empty());
    // The livery itself is still the player's (removing a file is not deleting the design).
    assert!(retrieve(&run, livery[1]).await.is_ok());

    // A design fi-peerdata refuses (a bare design an older build kept under older rules) is
    // never shared, and never served to another player.
    let conn = run.db();
    let bare = design(3);
    let sha = fi_auth::sha256(&bare);
    conn.execute(
        "INSERT INTO livery_blob (sha256, size, data, validator_version, created_at)
         VALUES (?1, ?2, ?3, 1, 0)",
        rusqlite::params![sha.as_slice(), bare.len() as i64, bare],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO game_livery (id, xuid, name, car_id, number_of_layers, blob_sha256, created_at)
         VALUES (77, ?1, 'bare', ?2, 3, ?3, 0)",
        rusqlite::params![run.app.xuid as i64, CAR, sha.as_slice()],
    )
    .unwrap();
    assert_eq!(retrieve(&run, 77).await, Err(1));
    assert_eq!(
        share(&run, &create(77, "bare", "", 0, 0, &[])).await,
        Err(1)
    );
    assert_eq!(mine(&run).await.len(), 13);
}

#[tokio::test]
async fn the_copied_tables_and_builders_equal_productions() {
    // The constants and the keyword list.
    assert_eq!(format!("{:?}", ours::TITLE_CHARS), fxd("storefront.1"));
    assert_eq!(
        format!("{:?}", ours::DESCRIPTION_CHARS),
        fxd("storefront.2")
    );
    assert_eq!(format!("{:?}", ours::DEFAULT_SEARCH), fxd("storefront.3"));
    assert_eq!(format!("{:?}", ours::MAX_RESULTS), fxd("storefront.4"));
    assert_eq!(format!("{:?}", ours::MAX_HEAVY), fxd("storefront.5"));
    assert_eq!(format!("{:?}", ours::MAX_PREVIEWS), fxd("storefront.6"));
    assert_eq!(format!("{:?}", ours::FILE_TYPE_LIVERY), fxd("storefront.7"));
    assert_eq!(format!("{:?}", ours::KEYWORDS_FILE), fxd("storefront.8"));
    assert_eq!(format!("{:?}", ours::MAX_SHARED), fxd("storefront.9"));
    assert_eq!(format!("{:?}", ours::MAX_PREVIEW), fxd("storefront.10"));
    assert_eq!(
        format!("{:?}", ours::MAX_SEARCH_CHARS),
        fxd("storefront.11")
    );
    assert_eq!(
        format!("{:?}", ours::POPULARITY_STEPS),
        fxd("storefront.12")
    );
    for (l, u, d) in [
        (0, 0, 0),
        (1, 0, 0),
        (9, 1, 2),
        (0, 40, 0),
        (-3, 2, 60),
        (500, 500, 500),
    ] {
        assert_eq!(
            format!("{:?}", ours::popularity_rating(l, u, d)),
            fxd("storefront.13")
        );
    }
    for id in -2..=50 {
        for bucket in [0, 1] {
            assert_eq!(
                format!("{:?}", ours::keyword_id(&json!(id), bucket)),
                fxd("storefront.14")
            );
        }
    }
    let k = r#"{"keywords": [["A", 0], ["B", 1]]}"#;
    assert_eq!(
        format!("{:?}", ours::keywords_from_json(k)),
        fxd("storefront.15")
    );
    assert_eq!(
        format!(
            "{:?}",
            ours::keywords_from_json(r#"{"keywords": []}"#).is_err()
        ),
        fxd("storefront.16")
    );
    for s in [
        "  My   design\u{0007} ",
        "x\u{200B}y\u{FEFF}z",
        "line\nbreak\ttab",
        "ééééééééééééééééééé",
        "",
    ] {
        assert_eq!(
            format!("{:?}", ours::clean_text(s, 16)),
            fxd("storefront.17"),
            "{s:?}"
        );
    }
    let at = fi_domain::UnixMs::from_millis(1_793_000_000_123);
    assert_eq!(
        format!("{:?}", fi_node::game::forza::game_time(at)),
        fxd("storefront.18")
    );

    // GetFileKeywords through the whole game plane equals production's builder's bytes.
    let run = start().await;
    for max in [None, Some(3)] {
        let params = match max {
            Some(n) => json!({"maxKeywordResults": n}),
            None => json!({}),
        };
        let a = rpc_raw(&run.app, SF, "GetFileKeywords", &params).await;
        assert_eq!(a.body, fxb("storefront.19"));
    }

    // INTENTIONAL DIVERGENCE (T-S2.md §8.12, OD-253 B3f): production serves `"Ordinal": 0`; ours
    // serves the livery's car id. The restated production structs below therefore carry
    // `"Ordinal": CAR` and nothing else differs: every other field, its order and every byte
    // stay production's. (Production's builders are private: the lists are restated.)
    // Search, heavy data and the owner's list of one shared design: the bytes equal the
    // production structs built from production's own pieces (UserData, game time, stars; the
    // three struct builders of fi-surfaces are private, so their field lists are restated here
    // from e7566ea and any drift of the copy from them fails).
    let id = own_livery(&run, "g", CAR, 3).await;
    let file = share(&run, &create(id, "Gold", "Blue and gold", 1, 25, &[7; 5]))
        .await
        .unwrap();
    let sql: i64 = run
        .db()
        .query_row(
            "SELECT created_at FROM storefront_file WHERE id = ?1",
            [file],
            |r| r.get(0),
        )
        .unwrap();
    // The store stamps its own clock: the recorded bytes carry this fixed instant, and ours is
    // moved to it before the comparison.
    let fixed = fi_domain::UnixMs::from_millis(1_794_000_000_123);
    let sql_text = fi_node::game::forza::game_time(fi_domain::UnixMs::from_millis(sql))
        .as_str()
        .unwrap()
        .to_owned();
    let fixed_text = fi_node::game::forza::game_time(fixed)
        .as_str()
        .unwrap()
        .to_owned();
    // The versioned id is the store's own (clock-based): ours is moved to a fixed one.
    const FIXED_VERSION: i64 = 777_000_001;
    let me = fxj("storefront.20");
    let a = rpc_raw(
        &run.app,
        SF,
        "SearchLiveryFiles",
        &json!({"searchParameters": {}, "maxFiles": 0}),
    )
    .await;
    assert_eq!(
        retimed(&a.body, SF, "SearchLiveryFiles", &sql_text, &fixed_text),
        fxb("storefront.22")
    );
    let a = rpc_raw(
        &run.app,
        SF,
        "GetFileHeavyWeightData",
        &json!({"fileCount": 1, "fileIds": [file]}),
    )
    .await;
    assert_eq!(
        retimed_numbers(
            &retimed(
                &a.body,
                SF,
                "GetFileHeavyWeightData",
                &sql_text,
                &fixed_text
            ),
            SF,
            "GetFileHeavyWeightData",
            &[(id, FIXED_VERSION)],
        ),
        fxb("storefront.23")
    );
    let a = rpc_raw(
        &run.app,
        SF,
        "GetMyFileList",
        &json!({"fileType": 2, "maxFiles": 0}),
    )
    .await;
    assert_eq!(
        retimed_numbers(
            &retimed(&a.body, SF, "GetMyFileList", &sql_text, &fixed_text),
            SF,
            "GetMyFileList",
            &[(id, FIXED_VERSION)],
        ),
        fxb("storefront.24")
    );
    // Our builders give the same JSON as the restated production structs (recorded values).
    let f = ours::File {
        id: 7,
        kind: ours::Kind::Livery,
        meta: json!({}),
        xuid: run.app.xuid,
        owner_name: ME_TAG.into(),
        file_type: 2,
        item_id: 123_456_789,
        car_id: CAR as i32,
        title: "Stripes".into(),
        description: "Blue and gold".into(),
        keyword_one: 1,
        keyword_two: 25,
        layers: 3,
        downloads: 2,
        likes: 9,
        uses: 1,
        removed: false,
        created_at: at,
        peer: false,
    };
    let c = ours::Creators {
        users: [(run.app.xuid, me.clone())].into_iter().collect(),
        followed: vec![run.app.xuid],
    };
    let t = fxj("storefront.25");
    assert_eq!(
        ours::lightweight(&f, &c),
        json!({"Id": 7, "PopularityRating": 2, "Creator": me, "IsCreatorFollowed": true,
            "SubmissionTime": t, "Ordinal": CAR, "MethodObtained": 0})
    );
    assert_eq!(ours::heavyweight(&f, &c, None)["PreviewPayload"], "");
    assert_eq!(ours::for_owner(&f)["LikeCount"], 9);
    // Served: production's whole Storefront list (designs, vinyl groups and tunes, OD-254 M2),
    // nothing more (the photo and replay lists, the livery store's own methods).
    for (s, m) in [
        ("Storefront", "SearchLiveryFiles"),
        ("Storefront", "SearchLayerGroupFiles"),
        ("Storefront", "SearchTuningFiles"),
        ("StorefrontLayerGroup", "Create"),
        ("StorefrontTuning", "Create"),
        ("ContentVersioning", "RetrieveVersionedTuneById"),
        ("OnlineProfile", "UpdateLiveryGroup"),
        ("OnlineProfile", "UpdateCarSetup"),
    ] {
        assert!(ours::served(false, s, m).is_some(), "{s}.{m}");
    }
    for (s, m) in [
        ("ContentVersioning", "CreateVersionedLivery"),
        ("ContentVersioning", "RetrieveVersionedLiveryById"),
        ("OnlineProfile", "UpdateLivery"),
        ("Storefront", "GetLiveriesForDrivatar"),
        ("Storefront", "SearchPhotoFiles"),
    ] {
        assert!(ours::served(false, s, m).is_none(), "{s}.{m}");
    }
    assert!(ours::served(true, "Storefront", "SearchLiveryFiles").is_none());
    assert_eq!(
        format!("{:?}", ours::MAX_GROUP_DRAFTS),
        fxd("storefront.26")
    );
    assert_eq!(format!("{:?}", ours::MAX_SETUPS), fxd("storefront.27"));
    assert_eq!(format!("{:?}", ours::MAX_VERSIONS), fxd("storefront.28"));
    assert_eq!(
        format!("{:?}", ours::STRIKES_TO_REMOVE),
        fxd("storefront.29")
    );
    assert_eq!(format!("{:?}", ours::MAX_NAME_CHARS), fxd("storefront.30"));
    assert_eq!(
        format!("{:?}", fi_peerdata::content::MAX_LAYER_GROUP),
        fxd("storefront.31")
    );
    assert_eq!(
        format!("{:?}", fi_node::game::liveries::MAX_NAME_CHARS),
        fxd("storefront.32")
    );
    assert_eq!(
        format!("{:?}", fi_store::area::liveries::MAX_DRAFTS),
        fxd("storefront.33")
    );
    assert_eq!(
        format!("{:?}", fi_store::area::liveries::MAX_PLAYER_BYTES),
        fxd("storefront.34")
    );
}
