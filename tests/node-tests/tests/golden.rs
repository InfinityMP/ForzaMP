//! Golden XTSW vectors: for the Forza RPC, forzamp-server's reply bytes (through its whole game
//! plane: the game session, headers, schema decode, builder, encode, envelope) equal the bytes
//! recorded from production's fi-surfaces builders (`fixtures/golden.txt`, taken at monorepo
//! e69c540c / fork 7f20930 with synthetic inputs, OD-254 M2 S9).

mod common;

use common::*;
use serde_json::{Value as Json, json};

#[tokio::test]
async fn pure_replies_equal_productions_bytes() {
    let run = start().await;
    let cases: Vec<(&str, &str, Json)> = vec![
        ("Forza.WebServices.User", "GetPermissionsTable", json!({})),
        ("Forza.WebServices.User", "GetEconomySettings", json!({})),
        ("Forza.WebServices.User", "RetrieveOnlineCredits", json!({})),
        ("Forza.WebServices.User", "GetOwnedProducts", json!({})),
        (
            "Forza.WebServices.Hopper",
            "GetPlayerSkills",
            json!({"playerSkillRequests": [{"xuid": ME, "currentTeamIndex": 1}]}),
        ),
        (
            "Forza.WebServices.Storefront",
            "GetLiveriesForDrivatar",
            json!({"carId": 461}),
        ),
        (
            "Forza.WebServices.Storefront",
            "GetFeaturedLiveriesForRandomCars",
            json!({}),
        ),
        ("Xls.WebServices.User", "SetFriends", json!({})),
    ];
    let mut compared = 0;
    for (key, method, params) in cases {
        let ours = rpc_raw(&run.app, key, method, &params).await;
        assert_eq!(ours.status, 200, "{method}");
        assert_eq!(ours.body, fxb("golden.1"), "{key}.{method}");
        compared += 1;
    }
    assert_eq!(compared, 8);
    // The dropped surfaces (owner, 2026-12-04) are no longer compared with production's bytes:
    // each answers an ok envelope with its codec defaults, the inbox's poll at 300 s.
    let dropped: Vec<(&str, &str, Json)> = vec![
        (
            "Forza.WebServices.User",
            "GetCompareStatsForRelatedUsers",
            json!({}),
        ),
        (
            "Forza.WebServices.User",
            "GetCompareStatsByBucket",
            json!({}),
        ),
        ("Forza.WebServices.DailyCreditBonus", "GetPayout", json!({})),
        ("Forza.WebServices.GameplayLog", "Write", json!({})),
        (
            "Forza.WebServices.Hopper",
            "GetGameOptions",
            json!({"hopperId": 1170}),
        ),
        ("Xls.WebServices.Notifications", "GetCategories", json!({})),
        ("Xls.WebServices.Notifications", "GetThumbnail", json!({})),
    ];
    for (key, method, params) in dropped {
        let ours = rpc_raw(&run.app, key, method, &params).await;
        let empty =
            fi_xtsw::encode_results(fi_xtsw::Schema::fh2(), key, method, &json!({})).unwrap();
        assert_eq!(ours.body, fi_xtsw::ok_envelope(&empty), "{key}.{method}");
    }
    let session = rpc(
        &run.app,
        "Xls.WebServices.Notifications",
        "StartNewSession",
        &json!({}),
    )
    .await
    .unwrap();
    assert_eq!(session["nonce"], 1);
    assert_eq!(session["nextRetrieveSeconds"], 300);
}

#[tokio::test]
async fn logon_and_user_data_equal_productions_bytes() {
    let run = start().await;
    let key = "Forza.WebServices.User";
    let params = json!({"loginData": {"currentCareerLevel": 12, "currentBadgeId": 3,
        "currentPlayerTitleId": 4, "titleVersion": 7, "clientProfile": {"transactionCount": 5}}});
    for header in ["en-US", "pt-BR"] {
        let ours = rpc_lang(&run.app, key, "Logon", &params, header).await;
        // Production's bytes but for the inbox's poll: 300 s since the inbox was dropped (owner,
        // 2026-12-04), where production polled every 30 s.
        let recorded = with_poll(&fxb("golden.2"), key, "Logon", 300);
        assert_eq!(ours, recorded, "Logon {header}");
    }
    let xls = "Xls.WebServices.User";
    let ours = rpc_raw(&run.app, xls, "GetUserData", &json!({})).await;
    assert_eq!(ours.body, fxb("golden.3"));
    // Every builder agrees on the shared constants too.
    // ... but the inbox's poll, recorded at 30 s and now 300 s (the inbox is dropped).
    assert_eq!(fxd("golden.4"), "30");
    assert_eq!(fi_node::game::forza::POLL_SECONDS, 300);
    assert_eq!(
        format!("{:?}", fi_node::game::forza::generated_gamertag(ME)),
        fxd("golden.5")
    );
}

/// `bytes` (an ok envelope of `key.method`) with every `notificationPollIntervalSeconds` set to
/// `seconds`, re-encoded.
fn with_poll(bytes: &[u8], key: &str, method: &str, seconds: i64) -> Vec<u8> {
    fn swap(v: &mut Json, seconds: i64) -> usize {
        match v {
            Json::Object(o) => o
                .iter_mut()
                .map(|(k, x)| {
                    if k == "notificationPollIntervalSeconds" {
                        *x = json!(seconds);
                        1
                    } else {
                        swap(x, seconds)
                    }
                })
                .sum(),
            Json::Array(a) => a.iter_mut().map(|x| swap(x, seconds)).sum(),
            _ => 0,
        }
    }
    let Ok(fi_xtsw::Envelope::Ok { results }) = fi_xtsw::parse_envelope(bytes) else {
        panic!("recorded reply is not an ok envelope")
    };
    let schema = fi_xtsw::Schema::fh2();
    let mut json = fi_xtsw::decode_results(schema, key, method, results)
        .unwrap()
        .into_json();
    assert_eq!(swap(&mut json, seconds), 1, "one poll interval in {method}");
    fi_xtsw::ok_envelope(&fi_xtsw::encode_results(schema, key, method, &json).unwrap())
}

async fn rpc_lang(c: &Client, key: &str, method: &str, params: &Json, lang: &str) -> Vec<u8> {
    let id = uuid::Uuid::from_u128(lang.len() as u128 + 77).to_string();
    rpc_with(c, key, method, params, &c.key, &id, Some(lang))
        .await
        .body
}

#[tokio::test]
async fn reconcile_and_the_card_round_trip() {
    let run = start().await;
    let xls = "Xls.WebServices.Transaction";
    let r = rpc(
        &run.app,
        xls,
        "Reconcile",
        &json!({"transactionId": "00000000000000000000000000000001"}),
    )
    .await;
    assert_eq!(
        r.unwrap_err(),
        6,
        "an unknown transaction is Xls 6, as production"
    );
    let set = rpc(
        &run.app,
        "Forza.WebServices.User",
        "SetPlayerCardInfo",
        &json!({"currentCareerLevel": 40, "currentBadgeId": 2, "currentPlayerTitleId": 1}),
    )
    .await;
    assert!(set.is_ok());
    let u = rpc(&run.app, "Xls.WebServices.User", "GetUserData", &json!({}))
        .await
        .unwrap();
    assert_eq!(u["userData"]["currentCareerLevel"], 40);
    assert_eq!(u["userData"]["wzGamerTag"], ME_TAG);
}
