//! fi-lobby's lobbies: the 30 s join clock (fake clock), accept and its claims v2 grant, codes and
//! their throttle, friends-only by id, kick, host leave and host timeout end the lobby, Official
//! Lobbies, the free-roam 503, friends with presence and the joinable lobby.

mod common;

use axum::http::StatusCode;
use common::*;
use fi_protocol::lobby as lb;
use fi_protocol::matchmaking::RelayGrant;
use serde_json::{Value, json};

fn grant_keys() -> Vec<(String, [u8; 32])> {
    let sk = ed25519_dalek::SigningKey::from_bytes(&[GRANT_SEED; 32]);
    vec![("g1".to_owned(), sk.verifying_key().to_bytes())]
}

async fn setup() -> (T, String, String) {
    let t = T::new();
    let host = t.player("Hosty", 1).await;
    let guest = t.player("Guesty", 2).await;
    t.befriend(("Hosty", &host), ("Guesty", &guest)).await;
    t.host(&host, LOBBY_A).await;
    (t, host, guest)
}

#[tokio::test]
async fn a_request_past_30_seconds_is_declined_by_the_vm() {
    let (t, host, guest) = setup().await;
    let (s, r) = t
        .post(
            &format!("/vm/v1/lobbies/{LOBBY_A}/requests"),
            &guest,
            json!({}),
        )
        .await;
    assert_eq!(s, StatusCode::ACCEPTED, "{r}");
    let rid = r["requestId"].as_str().unwrap().to_owned();
    let jr = t.events_of(&host, "join_request").await;
    assert_eq!(jr[0]["data"]["requestId"], rid.as_str());
    assert_eq!(jr[0]["data"]["viaCode"], false);
    // One open request per guest.
    let (_, e) = t
        .post(
            &format!("/vm/v1/lobbies/{LOBBY_A}/requests"),
            &guest,
            json!({}),
        )
        .await;
    assert_eq!(e["code"], "LOBBY.REQUEST_OPEN");
    t.advance(29);
    assert_eq!(
        t.get(&format!("/vm/v1/requests/{rid}"), &guest).await.1["state"],
        "pending"
    );
    t.advance(2);
    let (_, st) = t.get(&format!("/vm/v1/requests/{rid}"), &guest).await;
    assert_eq!(
        (st["state"].as_str(), st["reason"].as_str()),
        (Some("declined"), Some("timeout"))
    );
    let ans = t.events_of(&guest, "join_answer").await;
    assert_eq!(
        (
            ans[0]["data"]["accepted"].as_bool(),
            ans[0]["data"]["reason"].as_str()
        ),
        (Some(false), Some("timeout"))
    );
    let (s, e) = t
        .post(
            &format!("/vm/v1/requests/{rid}"),
            &host,
            json!({"accept": true}),
        )
        .await;
    assert_eq!(
        (s.as_u16(), e["code"].as_str()),
        (409, Some("LOBBY.REQUEST_EXPIRED"))
    );
}

#[tokio::test]
async fn accept_issues_a_claims_v2_grant_with_the_profile_id() {
    let (t, host, guest) = setup().await;
    let (_, r) = t
        .post(
            &format!("/vm/v1/lobbies/{LOBBY_A}/requests"),
            &guest,
            json!({}),
        )
        .await;
    let rid = r["requestId"].as_str().unwrap();
    t.advance(20);
    assert_eq!(
        t.post(
            &format!("/vm/v1/requests/{rid}"),
            &host,
            json!({"accept": true})
        )
        .await
        .0,
        StatusCode::NO_CONTENT
    );
    let ans = t.events_of(&guest, "join_answer").await;
    let grant: lb::LobbyGrant = serde_json::from_value(ans[0]["data"]["grant"].clone()).unwrap();
    assert!(grant.pool, "hosted FH2 lobby");
    let claims = fi_lobby::grant::verify(&grant_keys(), &grant.relay, (T0 / 1000) + 20).unwrap();
    let me: Value = t.get("/vm/v1/seat", &guest).await.1;
    assert_eq!(me["seat"]["state"], "reserved");
    assert_eq!(claims.v, 2);
    assert_eq!(claims.world, LOBBY_A);
    assert_eq!(claims.exp - claims.iat, 60);
    assert!(claims.pool);
    assert_eq!(claims.role, "joiner");
    // sub = the guest's FH2 profileId; xuid its FH2 XUID; host its XUID.
    let members = t
        .get(&format!("/vm/v1/lobbies/{LOBBY_A}/members"), &host)
        .await
        .1;
    let items = members["items"].as_array().unwrap();
    assert_eq!(items[0]["role"], "host");
    let g = items.iter().find(|m| m["gamertag"] == "Guesty").unwrap();
    assert_eq!(claims.sub, g["profileId"].as_str().unwrap());
    assert_eq!(claims.xuid, g["xuid"].as_str().unwrap());
    assert_eq!(g["friend"], "friends");
    assert_eq!(g["deviceKey"], device(2).as_str());
    assert_eq!(
        serde_json::to_value(&claims.host).unwrap(),
        json!({"xuid": items[0]["xuid"]})
    );
    assert_raw_signature(&grant.relay);
    // The host's heartbeat lists the guest: member_joined to both, seated.
    let hb = json!({"peers": [claims.xuid]});
    let (s, a) = t
        .call(
            axum::http::Method::PUT,
            &format!("/vm/v1/lobbies/{LOBBY_A}"),
            Some(&host),
            "198.51.100.1",
            Some(hb),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{a}");
    assert_eq!(a["punches"][0]["grantId"], grant.id.as_str());
    assert_eq!(t.events_of(&host, "member_joined").await.len(), 1);
    assert_eq!(
        t.events_of(&guest, "member_joined").await[0]["data"]["profileId"],
        claims.sub.as_str()
    );
    assert_eq!(
        t.get("/vm/v1/seat", &guest).await.1["seat"]["state"],
        "seated"
    );
}

fn assert_raw_signature(g: &RelayGrant) {
    use base64::Engine;
    use ed25519_dalek::Verifier;
    let std = base64::engine::general_purpose::STANDARD;
    let claims = std.decode(&g.claims).unwrap();
    let sig: [u8; 64] = std.decode(&g.signature).unwrap().try_into().unwrap();
    let mut msg = fi_protocol::matchmaking::RELAY_GRANT_PREFIX.to_vec();
    msg.extend_from_slice(&claims);
    let vk = ed25519_dalek::VerifyingKey::from_bytes(&grant_keys()[0].1).unwrap();
    vk.verify(&msg, &ed25519_dalek::Signature::from_bytes(&sig))
        .unwrap();
    let text = String::from_utf8(claims).unwrap();
    assert!(text.starts_with(r#"{"v":2,"kid":"g1","grant":"#), "{text}");
    assert!(!text.contains("tier") && !text.contains("voiceBlockedUntil"));
}

#[tokio::test]
async fn host_leave_and_host_timeout_end_the_lobby_for_everyone() {
    let (t, host, guest) = setup().await;
    let (_, r) = t
        .post(
            &format!("/vm/v1/lobbies/{LOBBY_A}/requests"),
            &guest,
            json!({}),
        )
        .await;
    t.post(
        &format!("/vm/v1/requests/{}", r["requestId"].as_str().unwrap()),
        &host,
        json!({"accept": true}),
    )
    .await;
    let (s, _) = t
        .call(
            axum::http::Method::DELETE,
            &format!("/vm/v1/lobbies/{LOBBY_A}"),
            Some(&host),
            "198.51.100.1",
            None,
        )
        .await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    let ended = t.events_of(&guest, "lobby_ended").await;
    assert_eq!(
        ended[0]["data"],
        json!({"lobbyId": LOBBY_A, "reason": "host_left"})
    );
    let seat = t.get("/vm/v1/seat", &guest).await.1;
    assert!(seat["seat"].is_null());
    assert_eq!(seat["ended"]["reason"], "lobby_ended");
    assert_eq!(seat["epoch"], t.app.epoch().as_str());
    // Idempotent delete; a second lobby times out after 45 s without a heartbeat.
    assert_eq!(
        t.call(
            axum::http::Method::DELETE,
            &format!("/vm/v1/lobbies/{LOBBY_A}"),
            Some(&host),
            "198.51.100.1",
            None
        )
        .await
        .0,
        StatusCode::NO_CONTENT
    );
    t.host(&host, LOBBY_B).await;
    let (_, r) = t
        .post(
            &format!("/vm/v1/lobbies/{LOBBY_B}/requests"),
            &guest,
            json!({}),
        )
        .await;
    t.post(
        &format!("/vm/v1/requests/{}", r["requestId"].as_str().unwrap()),
        &host,
        json!({"accept": true}),
    )
    .await;
    t.advance(46);
    let ended = t.events_of(&guest, "lobby_ended").await;
    assert_eq!(ended.last().unwrap()["data"]["reason"], "host_timeout");
    assert_eq!(t.app.counts().1, 0);
}

#[tokio::test]
async fn non_friends_need_the_code_and_wrong_codes_are_throttled() {
    let t = T::new();
    let host = t.player("Hosty", 1).await;
    let stranger = t.player("Stranger", 3).await;
    let code = t.host(&host, LOBBY_A).await["code"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(code.len(), 8);
    let (s, e) = t
        .post(
            &format!("/vm/v1/lobbies/{LOBBY_A}/requests"),
            &stranger,
            json!({}),
        )
        .await;
    assert_eq!(
        (s.as_u16(), e["code"].as_str()),
        (403, Some("LOBBY.NOT_FRIEND"))
    );
    let hyphen = format!("{}-{}", &code[..4], &code[4..]);
    let (s, r) = t
        .post(
            "/vm/v1/lobbies/requests",
            &stranger,
            json!({"code": hyphen}),
        )
        .await;
    assert_eq!(s, StatusCode::ACCEPTED, "{r}");
    assert_eq!(
        t.events_of(&host, "join_request").await[0]["data"]["viaCode"],
        true
    );
    // A code never skips approval; decline answers `host`.
    t.post(
        &format!("/vm/v1/requests/{}", r["requestId"].as_str().unwrap()),
        &host,
        json!({"accept": false}),
    )
    .await;
    assert_eq!(
        t.events_of(&stranger, "join_answer").await[0]["data"]["reason"],
        "host"
    );
    // Five wrong codes, then 429.
    for _ in 0..5 {
        let (_, e) = t
            .post(
                "/vm/v1/lobbies/requests",
                &stranger,
                json!({"code": "00000000"}),
            )
            .await;
        assert_eq!(e["code"], "LOBBY.CODE_INVALID");
    }
    let (s, _) = t
        .post("/vm/v1/lobbies/requests", &stranger, json!({"code": code}))
        .await;
    assert_eq!(s.as_u16(), 429);
    // A replaced code dies at once (the launchers stay signed in across the 10 minutes).
    for _ in 0..10 {
        t.advance(60);
        for tok in [&host, &stranger] {
            t.get("/seat/v1/friends", tok).await;
        }
    }
    t.advance(1);
    let new_code = t
        .post(&format!("/vm/v1/lobbies/{LOBBY_A}/code"), &host, json!({}))
        .await
        .1["code"]
        .as_str()
        .unwrap()
        .to_owned();
    t.advance(1);
    let hb = json!({"peers": []});
    t.call(
        axum::http::Method::PUT,
        &format!("/vm/v1/lobbies/{LOBBY_A}"),
        Some(&host),
        "198.51.100.1",
        Some(hb),
    )
    .await;
    if new_code != code {
        assert_eq!(
            t.post("/vm/v1/lobbies/requests", &stranger, json!({"code": code}))
                .await
                .1["code"],
            "LOBBY.CODE_INVALID"
        );
    }
}

#[tokio::test]
async fn kick_bars_the_guest_and_tells_everyone() {
    let (t, host, guest) = setup().await;
    let (_, r) = t
        .post(
            &format!("/vm/v1/lobbies/{LOBBY_A}/requests"),
            &guest,
            json!({}),
        )
        .await;
    t.post(
        &format!("/vm/v1/requests/{}", r["requestId"].as_str().unwrap()),
        &host,
        json!({"accept": true}),
    )
    .await;
    let members = t
        .get(&format!("/vm/v1/lobbies/{LOBBY_A}/members"), &host)
        .await
        .1;
    let xuid = members["items"][1]["xuid"].as_str().unwrap().to_owned();
    let (s, _) = t
        .call(
            axum::http::Method::DELETE,
            &format!("/vm/v1/lobbies/{LOBBY_A}/members/{xuid}"),
            Some(&host),
            "198.51.100.1",
            None,
        )
        .await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    assert_eq!(t.events_of(&guest, "kicked").await.len(), 1);
    assert_eq!(
        t.events_of(&host, "member_left").await[0]["data"]["reason"],
        "kicked"
    );
    let punches = t.get("/vm/v1/punches", &host).await.1;
    assert_eq!(punches["items"][0]["kicked"], true);
    t.advance(1);
    let (_, e) = t
        .post(
            &format!("/vm/v1/lobbies/{LOBBY_A}/requests"),
            &guest,
            json!({}),
        )
        .await;
    assert_eq!(e["code"], "LOBBY.BARRED");
}

#[tokio::test]
async fn a_friend_hosting_or_seated_reads_playing() {
    let (t, host, guest) = setup().await;
    let list = t.get("/seat/v1/friends", &guest).await.1;
    let f: fi_protocol::seat::FriendLists = serde_json::from_value(list).unwrap();
    assert_eq!(f.friends[0].name, "Hosty");
    assert_eq!(
        f.friends[0].state, "playing",
        "hosting is playing (SEAT_API.md §5.1)"
    );
    let (s, _) = t.delete(&format!("/vm/v1/lobbies/{LOBBY_A}"), &host).await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    let list = t.get("/seat/v1/friends", &guest).await.1;
    assert_eq!(list["friends"][0]["state"], "online");
    // No friend_* event exists any more.
    assert!(
        t.events(&guest)
            .await
            .iter()
            .all(|e| !e["type"].as_str().unwrap().starts_with("friend_"))
    );
}

#[tokio::test]
async fn official_lobbies_grant_at_once_without_pool() {
    let t = T::new();
    let p = t.player("Rider", 1).await;
    t.app.official_upsert(
        "7f1c1d0e-0000-4000-8000-000000000009",
        "vm-sao-1",
        "fh2",
        "freeroam",
        2,
    );
    let list = t.get("/vm/v1/official", &p).await.1;
    assert_eq!(list["items"][0]["official"], "vm-sao-1");
    let (s, g) = t
        .post(
            "/vm/v1/official/7f1c1d0e-0000-4000-8000-000000000009/join",
            &p,
            json!({}),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{g}");
    let grant: lb::LobbyGrant = serde_json::from_value(g).unwrap();
    assert!(!grant.pool);
    let claims = fi_lobby::grant::verify(&grant_keys(), &grant.relay, T0 / 1000).unwrap();
    assert_eq!(
        serde_json::to_value(&claims.host).unwrap(),
        json!({"official": "vm-sao-1"})
    );
    assert!(!claims.pool);
    // The join answer carries the FIUP header host field: the engine's official host tag.
    assert_eq!(
        grant.host_xuid,
        Some(lobby_engine::core::fiup::official_host_tag("vm-sao-1").to_string())
    );
    // The seat read says the same.
    let seat = t.get("/vm/v1/seat", &p).await.1;
    assert_eq!(seat["seat"]["hostXuid"], grant.host_xuid.clone().unwrap());
}

#[tokio::test]
async fn the_free_roam_forward_answers_a_seatless_caller_503_retry_5() {
    let t = T::new();
    let p = t.player("Rider", 1).await;
    // A cluster needs a world (tests/freeroam.rs covers the rest of the forward).
    let (s, e) = t
        .get("/vm/v1/freeroam/gameserverms/titles/1/clusters", &p)
        .await;
    assert_eq!(
        (s.as_u16(), e["code"].as_str()),
        (503, Some("SERVICE.UNAVAILABLE"))
    );
    assert_eq!(
        t.get("/vm/v1/freeroam/evil.example/x", &p).await.1["details"]["field"],
        "host"
    );
}
