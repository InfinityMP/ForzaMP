//! The per-server soft limit on game.sqlite (DESIGN.md §7.6; OD-254 M2 S4): past it every new
//! storefront upload is refused as a blocked upload is, and play goes on. Its own test binary:
//! the limit is the process's (`fi_node::game::storefront::set_game_soft_limit`).

mod common;

use common::*;
use fi_peerdata_tests::{container, design};
use serde_json::json;

const PROFILE: &str = "Forza.WebServices.OnlineProfile";
const CV: &str = "Forza.WebServices.ContentVersioning";
const SL: &str = "Forza.WebServices.StorefrontLivery";
const USER: &str = "Forza.WebServices.User";

#[tokio::test]
async fn past_the_soft_limit_uploads_are_refused_and_play_goes_on() {
    use fi_node::game::storefront as sf;
    assert_eq!(sf::game_soft_limit(), 4 * 1024 * 1024 * 1024);
    let run = start().await;
    let a = run.app.clone();
    let up = |name: &str| {
        json!({"name": name, "carId": CAR, "numberOfLayers": 3,
            "data": hex(&container(&design(3)))})
    };
    // Under the limit: a livery is made and shared.
    rpc(&a, PROFILE, "UpdateLivery", &up("before"))
        .await
        .unwrap();
    let id = rpc(
        &a,
        CV,
        "CreateVersionedLivery",
        &json!({"name": "before", "carId": CAR}),
    )
    .await
    .unwrap()["versionedLiveryId"]
        .as_i64()
        .unwrap();
    // Past it (any file is larger than one byte).
    sf::set_game_soft_limit(1);
    rpc(&a, PROFILE, "UpdateLivery", &up("after"))
        .await
        .unwrap();
    assert_eq!(
        rpc(
            &a,
            CV,
            "CreateVersionedLivery",
            &json!({"name": "after", "carId": CAR})
        )
        .await,
        Err(1)
    );
    let share = json!({"fileHeader": {"Title": "T", "Description": "", "Type": 2,
            "KeywordOne": 0, "KeywordTwo": 0},
        "liveryDescription": {"base": {"VersionedLiveryId": id}}, "previewData": ""});
    assert_eq!(rpc(&a, SL, "Create", &share).await, Err(1));
    let group = json!({"name": "G", "numberOfLayers": 1, "data": hex(&[1, 2, 3])});
    rpc(&a, PROFILE, "UpdateLiveryGroup", &group).await.unwrap();
    let n: i64 = run
        .db()
        .query_row("SELECT count(*) FROM game_layer_group_draft", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(n, 0);
    // Play goes on: the card, the logon's user data and the existing livery.
    rpc(
        &a,
        USER,
        "SetPlayerCardInfo",
        &json!({"currentCareerLevel": 3}),
    )
    .await
    .unwrap();
    assert!(
        rpc(
            &a,
            CV,
            "RetrieveVersionedLiveryById",
            &json!({"versionedLiveryId": id})
        )
        .await
        .is_ok()
    );
    // Back under it: uploads are kept again.
    sf::set_game_soft_limit(sf::GAME_SOFT_LIMIT_BYTES);
    assert!(rpc(&a, SL, "Create", &share).await.is_ok());
}
