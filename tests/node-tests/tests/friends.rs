//! Friends inside the game from `registry.sqlite` (OD-254 M2 S6; DESIGN.md §5.3 "Friends inside
//! the game", §7.3): production's expectations (`saves-tests` `friends.rs`
//! `xbox_live_lists_the_friends_and_their_presence` and `fi-db-tests` `pg_friends_game.rs`, over
//! Postgres) re-pointed at the registry's friends, through the router. The compare stats are
//! dropped (owner, 2026-12-04) and answer empty. Not ported: modes, tiers, favorites (the
//! registry keeps none), presence posted by the game (presence is the seat service's, SEAT_API.md
//! §4) and the per-session lookup limit. Synthetic names only.

mod common;

use axum::http::{Method, StatusCode};
use common::*;
use serde_json::{Value as Json, json};

const USER: &str = "Forza.WebServices.User";
const PROFILE: &str = "Forza.WebServices.OnlineProfile";
const RELATED: &str = "GetCompareStatsForRelatedUsers";
const BY_BUCKET: &str = "GetCompareStatsByBucket";

async fn results(c: &Client, key: &str, method: &str, params: &Json) -> Json {
    rpc(c, key, method, params)
        .await
        .unwrap_or_else(|e| panic!("{method}: Xls {e}"))
}

fn xuids_of(list: &Json, key: &str) -> Vec<u64> {
    list.as_array()
        .unwrap()
        .iter()
        .map(|e| match &e[key] {
            Json::String(s) => s.parse().unwrap(),
            other => other.as_u64().unwrap(),
        })
        .collect()
}

/// `a` and `b` become friends through the seat API (a request each way), one second after the
/// previous friendship on the seat service's clock.
async fn befriend(run: &Run, a: &Client, b: &Client) {
    run.clock.advance_ms(1_000);
    for (from, to) in [(a, b), (b, a)] {
        let t = seat(
            &run.router,
            Method::POST,
            "/seat/v1/presence",
            None,
            json!({"name": from.tag, "pin": PIN}),
        )
        .await;
        assert_eq!(t.status, StatusCode::OK, "{:?}", t.json());
        let token = t.json()["token"].as_str().unwrap().to_owned();
        let r = seat(
            &run.router,
            Method::POST,
            "/seat/v1/friends",
            Some(&token),
            json!({"name": to.tag}),
        )
        .await;
        assert_eq!(r.status, StatusCode::OK, "{:?}", r.json());
    }
}

fn ban(run: &Run, name: &str) {
    run.node
        .lobby
        .registry()
        .ban(name, false, now_ms())
        .unwrap()
        .unwrap();
}

/// The compare stats are dropped (owner, 2026-12-04): with a friend and synced stats, both
/// methods answer an empty success, read from no store and no friend list.
#[tokio::test]
async fn compare_stats_are_dropped_and_answer_empty() {
    let run = start().await;
    let me = run.app.clone();
    let a = run.player("Alpha").await;
    results(
        &a,
        PROFILE,
        "UpdateAll",
        &json!({"compareStats": [{"wristbandLevel": 5_000, "garageValue": 50_000}]}),
    )
    .await;
    results(
        &a,
        PROFILE,
        "UpdateAllTables",
        &json!({"transactionId": 2, "bucketedCompareStats": [{"Id": 12, "distanceDriven": 700}]}),
    )
    .await;
    befriend(&run, &me, &a).await;
    assert_eq!(
        results(&me, USER, RELATED, &json!({"numDesiredUsers": 10})).await,
        json!({"compareStats": []})
    );
    let by_bucket = json!({"bucketId": 12, "numUsers": 10, "xuids": [a.xuid, me.xuid]});
    assert_eq!(
        results(&me, USER, BY_BUCKET, &by_bucket).await,
        json!({"bucketedCompareStats": []})
    );
}

/// The Xbox Live lists (production's `xbox_live_lists_the_friends_and_their_presence`): People
/// with the seven settings, social people and the friends' presence, the registry's friends in
/// friendship order, only for the caller's own graph; a banned friend and a one-sided request
/// never; mutual.
#[tokio::test]
async fn xbox_live_lists_the_friends_in_friendship_order() {
    let run = start().await;
    let me = run.app.clone();
    let later = run.player("Later").await;
    let first = run.player("First").await;
    let banned = run.player("Banned").await;
    let asked = run.player("Asked").await;
    let stranger = run.player("Stranger").await;
    let settings = "Gamertag,GameDisplayName,AppDisplayName,AccountTier,Gamerscore,GameDisplayPicRaw,AppDisplayPicRaw";
    let people_path = format!("/users/me/profile/settings/people/People?settings={settings}");
    let social_path = |x: u64, max: u32| format!("/users/xuid({x})/people?maxItems={max}");
    let group_path = |x: u64| format!("/users/xuid({x})/groups/People?level=all");
    // No friends yet: empty lists.
    assert_eq!(
        live(&me, "profile.xboxlive.com", &people_path, None)
            .await
            .json(),
        json!({"profileUsers": []})
    );
    assert_eq!(
        live(&me, "social.xboxlive.com", &social_path(me.xuid, 100), None)
            .await
            .json(),
        json!({"totalCount": 0, "people": []})
    );
    assert_eq!(
        live(&me, "userpresence.xboxlive.com", &group_path(me.xuid), None)
            .await
            .json(),
        json!([])
    );
    befriend(&run, &me, &first).await;
    befriend(&run, &me, &later).await;
    befriend(&run, &me, &banned).await;
    ban(&run, "Banned");
    // A request the other side never accepted is no friendship.
    let t = seat(
        &run.router,
        Method::POST,
        "/seat/v1/presence",
        None,
        json!({"name": ME_TAG, "pin": PIN}),
    )
    .await;
    let token = t.json()["token"].as_str().unwrap().to_owned();
    let r = seat(
        &run.router,
        Method::POST,
        "/seat/v1/friends",
        Some(&token),
        json!({"name": asked.tag}),
    )
    .await;
    assert_eq!(r.json()["state"], "pending");
    // People: each friend with the seven settings, real gamertags and an absolute picture.
    let v = live(&me, "profile.xboxlive.com", &people_path, None)
        .await
        .json();
    let users = v["profileUsers"].as_array().unwrap();
    assert_eq!(
        users
            .iter()
            .map(|u| u["id"].as_str().unwrap().parse::<u64>().unwrap())
            .collect::<Vec<_>>(),
        [first.xuid, later.xuid]
    );
    assert_eq!(users[0]["hostId"], first.xuid.to_string());
    assert_eq!(users[0]["isSponsoredUser"], false);
    let settings0 = users[0]["settings"].as_array().unwrap();
    assert_eq!(settings0.len(), 7);
    assert_eq!(settings0[0], json!({"id": "Gamertag", "value": "First"}));
    assert!(
        settings0[5]["value"]
            .as_str()
            .unwrap()
            .starts_with("http://"),
        "an absolute picture URL: {}",
        settings0[5]["value"]
    );
    // Social people: the friends, following back; maxItems honoured.
    let v = live(&me, "social.xboxlive.com", &social_path(me.xuid, 100), None)
        .await
        .json();
    assert_eq!(v["totalCount"], 2);
    assert_eq!(
        v["people"],
        json!([
            {"xuid": first.xuid.to_string(), "isFavorite": false, "isFollowingCaller": true, "socialNetworks": []},
            {"xuid": later.xuid.to_string(), "isFavorite": false, "isFollowingCaller": true, "socialNetworks": []},
        ])
    );
    let v = live(&me, "social.xboxlive.com", &social_path(me.xuid, 1), None)
        .await
        .json();
    assert_eq!(xuids_of(&v["people"], "xuid"), [first.xuid]);
    // Presence of the friends: both hold a game session, so both are online.
    let v = live(&me, "userpresence.xboxlive.com", &group_path(me.xuid), None)
        .await
        .json();
    assert_eq!(xuids_of(&v, "xuid"), [first.xuid, later.xuid]);
    assert_eq!(v[0]["state"], "Online");
    assert_eq!(v[0]["devices"][0]["titles"][0]["name"], "Forza Horizon 2");
    // Another player's lists: never their friends.
    assert_eq!(
        live(
            &stranger,
            "social.xboxlive.com",
            &social_path(me.xuid, 100),
            None
        )
        .await
        .json(),
        json!({"totalCount": 0, "people": []})
    );
    assert_eq!(
        live(
            &stranger,
            "userpresence.xboxlive.com",
            &group_path(me.xuid),
            None
        )
        .await
        .json(),
        json!([])
    );
    assert_eq!(
        live(
            &stranger,
            "profile.xboxlive.com",
            &format!(
                "/users/xuid({})/profile/settings/people/People?settings=Gamertag",
                me.xuid
            ),
            None
        )
        .await
        .json(),
        json!({"profileUsers": []})
    );
    // One player's presence: a friend online, a stranger offline.
    let one = |x: u64| format!("/users/xuid({x})");
    for (who, state) in [
        (&first, "Online"),
        (&stranger, "Offline"),
        (&asked, "Offline"),
    ] {
        let v = live(&me, "userpresence.xboxlive.com", &one(who.xuid), None)
            .await
            .json();
        assert_eq!(
            (v["xuid"].as_str(), v["state"].as_str()),
            (Some(who.xuid.to_string().as_str()), Some(state)),
            "{}",
            who.tag
        );
    }
    // The friend sees the caller in turn: a friendship is mutual.
    let v = live(
        &first,
        "social.xboxlive.com",
        &social_path(first.xuid, 100),
        None,
    )
    .await
    .json();
    assert_eq!(xuids_of(&v["people"], "xuid"), [me.xuid]);
}
