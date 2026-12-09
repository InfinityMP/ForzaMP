//! FH3's free-roam session profile (OD-254 FH3, S-FH3-2; SERVER.md §9 "Session profiles"): its
//! own service config, GSI set and templates over FH2's documents, and FH2's and FM5's documents
//! unchanged now that their templates, invite sessions and cluster port are profile data.
//! Synthetic names and XUIDs only.

use fi_lobby::freeroam::{self, Invited, doc, store::Store};
use serde_json::json;
use std::net::SocketAddr;

const LOBBY: &str = "7f1c1d0e-0000-4000-8000-00000000fa01";
const NOW: i64 = 1_792_245_600_123;

fn world() -> SocketAddr {
    "192.0.2.10:5101".parse().unwrap()
}

fn invited() -> Vec<Invited> {
    vec![
        Invited {
            xuid: 2_535_200_000_000_101,
            gamertag: Some("Tester".to_owned()),
        },
        Invited {
            xuid: 2_535_200_000_000_202,
            gamertag: Some("Mate".to_owned()),
        },
    ]
}

#[test]
fn fh2_and_fm5_documents_keep_their_values() {
    let addr = doc::secure_device_address(&world());
    // The cluster answer, as before: port 5100, no secureContext.
    let fh2 = json!({
        "pollIntervalMilliseconds": 1000,
        "fulfillmentState": "Fulfilled",
        "hostName": "192.0.2.10",
        "region": "North Central US",
        "secureDeviceAddress": addr,
        "portMappings": [{ "name": "Game", "value": 5100, "internal": 5100, "external": 5100 }],
    });
    for p in [&doc::FH2_SESSION, &doc::FM5_SESSION] {
        let c = doc::cluster(Some(world()), p);
        assert_eq!(c, fh2);
        assert_eq!(
            serde_json::to_string(&c).unwrap(),
            serde_json::to_string(&fh2).unwrap()
        );
    }
    // The private create and the car meet target template, as before.
    assert_eq!(doc::FH2_SESSION.private_hopper_id, Some(2));
    assert_eq!(doc::FM5_SESSION.private_hopper_id, Some(-1));
    for p in [&doc::FH2_SESSION, &doc::FM5_SESSION] {
        assert_eq!(p.private_template, "defaultTemplate_qos");
        assert_eq!(p.target_template, "defaultTemplate");
        assert_eq!(p.invite, doc::FH2_INVITE);
    }
    // The invite session: FH2's key and gameServerPlatform for FH2 and FM5, as the constants were.
    assert_eq!(
        freeroam::INVITE_SCID,
        "788f0100-a4bc-46c3-b19b-d1001a96545b"
    );
    assert_eq!(freeroam::INVITE_TEMPLATE, "defaulttemplate");
    for game in ["fh2", "fm5"] {
        let d = freeroam::invite_doc(game, Some(world()), &invited(), false, NOW);
        assert_eq!(
            d["constants"]["custom"],
            json!({
                "hopperId": 0,
                "EnableFullArbitration": true,
                "gameServerPlatform": {
                    "gameVariantId": "00000000-0000-0000-0000-00000000f001",
                    "gsiSetId": "00000000-0000-0000-0000-00000000f003",
                    "maxAllowedPlayers": 12,
                },
            }),
            "{game}"
        );
        let mut store = Store::default();
        let key = freeroam::create_invite(
            &mut store,
            game,
            "owner",
            LOBBY,
            Some(world()),
            &invited(),
            false,
            NOW,
        )
        .unwrap();
        assert_eq!(
            (key.scid.as_str(), key.template.as_str()),
            ("788f0100-a4bc-46c3-b19b-d1001a96545b", "defaulttemplate"),
            "{game}"
        );
    }
    // A stored test title behaves as FH2.
    assert_eq!(doc::SessionProfile::of("t0123456789"), &doc::FH2_SESSION);
}

#[test]
fn fh3_takes_its_own_profile_over_fh2s_documents() {
    let p = doc::SessionProfile::of("fh3");
    assert_eq!(p, &doc::FH3_SESSION);
    assert_eq!(p.contract_version, 105);
    assert_eq!(p.scid, Some("19020100-9575-4c2b-9916-3d664ce1dfab"));
    assert!(p.accepts_scid("19020100-9575-4C2B-9916-3D664CE1DFAB"));
    assert!(!p.accepts_scid("788f0100-a4bc-46c3-b19b-d1001a96545b"));
    assert_eq!(
        (p.private_template, p.target_template),
        ("GameSession", "GameSession")
    );
    assert_eq!(p.max_members, 12);
    // `/deployments` (as `/variants`): every value a string, FH3's GSI set name and ids.
    assert_eq!(
        doc::variants(p),
        json!({
            "variants": [{ "gamevariantId": "00000000-0000-0000-0000-00000000f301",
                "name": "Release_DD540000.Infinity", "isPublisher": "false", "rank": "1",
                "gameVariantSchemaId": "00000000-0000-0000-0000-00000000f302" }],
            "variantSchemas": [{ "variantSchemaId": "00000000-0000-0000-0000-00000000f302",
                "schemaContent": "{}", "name": "Release_DD540000.Infinity" }],
            "gsiSets": [{ "minRequiredPlayers": "1", "maxAllowedPlayers": "12",
                "gsiSetId": "00000000-0000-0000-0000-00000000f303",
                "gsiSetName": "Release_DD540000.Infinity", "selectionOrder": "1",
                "variantSchemaId": "00000000-0000-0000-0000-00000000f302" }],
        })
    );
    // `/xplatqosservers` (as `/qosservers`): the one key.
    let q = doc::qos_servers(p);
    assert_eq!(q.as_object().unwrap().len(), 1);
    assert_eq!(q["qosServers"][0]["targetLocation"], "North Central US");
    // The hook's UDP echo runs on the game's own machine; FH2's and FM5's name is unchanged.
    assert_eq!(q["qosServers"][0]["serverFqdn"], "127.0.0.1");
    assert_eq!(
        q["qosServers"][0]["serverSecureDeviceAddress"],
        doc::QOS_ADDRESS
    );
    for other in [&doc::FH2_SESSION, &doc::FM5_SESSION] {
        assert_eq!(
            doc::qos_servers(other)["qosServers"][0]["serverFqdn"],
            "qos.fh2net.local"
        );
    }
    // The Active block is FH2's own (doc::server_entry), the address in the hook's form.
    let s = freeroam::invite_doc("fh3", Some(world()), &invited(), false, NOW);
    assert_eq!(
        s["servers"]["gameServerPlatform"],
        doc::server_entry(Some(world()), p.location)
    );
    let custom = &s["servers"]["gameServerPlatform"]["properties"]["custom"];
    assert_eq!(custom["status"], "Active");
    assert_eq!(
        custom["secureDeviceAddress"],
        doc::secure_device_address(&world())
    );
    assert_eq!(s["contractVersion"], 105);
    assert_eq!(s["constants"]["system"]["maxMembersCount"], 12);
    // FH3's own gameserverds title (0x7485AA22) is the members' `activeTitleId`.
    assert_eq!(p.title_id, "1954916898");
    // The cluster answer carries the address twice and FH3's game port (both inferred).
    let c = doc::cluster(Some(world()), p);
    assert_eq!(c["secureContext"], c["secureDeviceAddress"]);
    assert_eq!(c["portMappings"][0]["value"], 5001);
    // Its private session hopper is unknown: no write is a private create.
    let body = json!({"constants": {"custom": {"hopperId": 2, "gameServerPlatform": {}}}});
    let body = body.as_object().unwrap();
    for template in ["GameSession", "defaultTemplate_qos"] {
        assert!(!doc::is_private_create(p, template, "a-session", body));
    }
    // FH2's private create is still recognised.
    assert!(doc::is_private_create(
        &doc::FH2_SESSION,
        "defaultTemplate_qos",
        "a-session",
        body
    ));
}

#[test]
fn fh3_invite_sessions_take_its_service_config_and_template() {
    let d = freeroam::invite_doc("fh3", Some(world()), &invited(), false, NOW);
    assert_eq!(
        d["constants"]["custom"]["gameServerPlatform"],
        json!({
            "gameVariantId": "00000000-0000-0000-0000-00000000f301",
            "gsiSetId": "00000000-0000-0000-0000-00000000f303",
            "maxAllowedPlayers": 12,
        })
    );
    assert_eq!(d["contractVersion"], 105);
    // Members carry FH3's title id.
    assert_eq!(d["members"]["0"]["activeTitleId"], "1954916898");
    let mut store = Store::default();
    let key = freeroam::create_invite(
        &mut store,
        "fh3",
        "owner",
        LOBBY,
        Some(world()),
        &invited(),
        false,
        NOW,
    )
    .unwrap();
    assert_eq!(key.scid, "19020100-9575-4c2b-9916-3d664ce1dfab");
    assert_eq!(key.template, "gamesession");
    assert_eq!(key.game, "fh3");
}

#[test]
fn ticket_templates_directory_paths_and_smartmatch_are_profile_data() {
    use doc::{Directory, directory_answer, is_car_meet_ticket_session};
    let meet = json!({"constants": {"custom": {"hopperId": 3}}});
    let meet_text = json!({"constants": {"custom": {"hopperId": "3"}}});
    let other = json!({"constants": {"custom": {"hopperId": 1}}});
    // FH2: every `_qos` template, hopperId 3 (number or text), exactly as before.
    let fh2 = &doc::FH2_SESSION;
    for t in ["defaultTemplate_qos", "CARMEET_QOS", "x_qos"] {
        assert!(fh2.ticket_templates.matches(t), "{t}");
        assert!(is_car_meet_ticket_session(fh2, t, &meet), "{t}");
        assert!(is_car_meet_ticket_session(fh2, t, &meet_text), "{t}");
        assert!(!is_car_meet_ticket_session(fh2, t, &other), "{t}");
    }
    for t in ["defaultTemplate", "GameSession", "qos"] {
        assert!(!fh2.ticket_templates.matches(t), "{t}");
        assert!(!is_car_meet_ticket_session(fh2, t, &meet), "{t}");
    }
    // FM5: `_qos` tickets, never a car meet one (as its SmartMatch was off before).
    let fm5 = &doc::FM5_SESSION;
    assert!(fm5.ticket_templates.matches("defaultTemplate_qos"));
    assert!(!is_car_meet_ticket_session(
        fm5,
        "defaultTemplate_qos",
        &meet
    ));
    // FH3 (inferred): `GameSession` or `_qos`, car meet hopper 3; co-op is no ticket.
    let fh3 = &doc::FH3_SESSION;
    for t in ["GameSession", "gamesession", "x_qos"] {
        assert!(fh3.ticket_templates.matches(t), "{t}");
        assert!(is_car_meet_ticket_session(fh3, t, &meet), "{t}");
    }
    assert!(!fh3.ticket_templates.matches("CareerCoopSession"));
    // Directory paths: each profile's own.
    for p in [fh2, fm5] {
        assert_eq!(
            directory_answer(p.directory, "/titles/1A96545B/variants"),
            Some(Directory::Variants)
        );
        assert_eq!(
            directory_answer(p.directory, "/QOSSERVERS"),
            Some(Directory::QosServers)
        );
        assert_eq!(directory_answer(p.directory, "/titles/1/deployments"), None);
        assert_eq!(directory_answer(p.directory, "/xplatqosservers"), None);
    }
    // Any title in the path (the live deployments POST names 0x7485AA22 = 1954916898).
    for title in ["4CE1DFAB", "1289871275", "1954916898", "7485AA22"] {
        assert_eq!(
            directory_answer(fh3.directory, &format!("/titles/{title}/deployments")),
            Some(Directory::Deployments),
            "{title}"
        );
    }
    assert_eq!(
        directory_answer(fh3.directory, "/xplatqosservers"),
        Some(Directory::QosServers)
    );
    assert_eq!(directory_answer(fh3.directory, "/titles/1/variants"), None);
    assert_eq!(directory_answer(fh3.directory, "/qosservers"), None);
    // SmartMatch: FH2's and FH3's (its lobby is the world: any hopper finds the caller's own).
    assert!(fh2.smartmatch && !fm5.smartmatch && fh3.smartmatch);
    assert!(!fh2.any_hopper && !fm5.any_hopper && fh3.any_hopper);
}

/// CR-S186: a member's RTA fields (`connection`, `active`, `subscription`) are kept as sent, and a
/// second member's write leaves the first member's values.
#[test]
fn members_keep_their_rta_fields_and_a_second_member_leaves_the_first() {
    let p = &doc::FH3_SESSION;
    let me = |xuid: i64, tag: &str| doc::Me {
        xuid,
        gamertag: tag.to_owned(),
        device_token: String::new(),
        title_id: p.title_id,
    };
    let write = |conn: &str, sub: &str| {
        json!({"members": {"me": {"properties": {"system": {
            "active": true, "connection": conn,
            "subscription": {"id": sub, "changeTypes": ["everything"]}}}}}})
        .as_object()
        .unwrap()
        .clone()
    };
    let stamp = doc::iso_ms(NOW);
    let mut s = freeroam::invite_doc("fh3", Some(world()), &invited(), false, NOW);
    let a = me(2_535_200_000_000_101, "Tester");
    let b = me(2_535_200_000_000_202, "Mate");
    doc::apply_write(
        &mut s,
        write("00000000-0000-4000-8000-0000000000a1", "sub-a"),
        &a,
        &stamp,
    );
    doc::apply_write(
        &mut s,
        write("00000000-0000-4000-8000-0000000000b2", "sub-b"),
        &b,
        &stamp,
    );
    let system = |xuid: i64| {
        let i = doc::member_of(&s, xuid).unwrap();
        s["members"][i.as_str()]["properties"]["system"].clone()
    };
    assert_eq!(
        system(a.xuid),
        json!({"active": true, "ready": false,
            "connection": "00000000-0000-4000-8000-0000000000a1",
            "subscription": {"id": "sub-a", "changeTypes": ["everything"]}})
    );
    assert_eq!(
        system(b.xuid)["connection"],
        "00000000-0000-4000-8000-0000000000b2"
    );
    assert_eq!(system(b.xuid)["subscription"]["id"], "sub-b");
}

/// G8: FH3's session documents carry no `nextTimer` (absent is "never" for the game; a past one
/// makes it re-read the session on every tick and its pending writes never leave). FH2's and
/// FM5's documents keep it, as before.
#[test]
fn only_fh2_and_fm5_documents_carry_a_next_timer() {
    const { assert!(doc::FH2_SESSION.next_timer && doc::FM5_SESSION.next_timer) };
    const { assert!(!doc::FH3_SESSION.next_timer) };
    for game in ["fh2", "fm5"] {
        let d = freeroam::invite_doc(game, Some(world()), &invited(), false, NOW);
        assert_eq!(d["nextTimer"], doc::iso_ms(NOW).as_str(), "{game}");
    }
    let d = freeroam::invite_doc("fh3", Some(world()), &invited(), false, NOW);
    assert!(d.get("nextTimer").is_none(), "{d}");
}

/// G10: FH3's directory client reads `/deployments` as an array of deployments named by its GSI
/// set name; FH2's and FM5's `/variants` answer is unchanged.
#[test]
fn fh3_deployments_answer_is_its_deployment_array() {
    use doc::{Directory, directory_answer};
    let fh3 = &doc::FH3_SESSION;
    assert_eq!(
        directory_answer(fh3.directory, "/titles/1954916898/deployments"),
        Some(Directory::Deployments)
    );
    assert_eq!(
        doc::deployments(fh3),
        json!([{"DeploymentName": "Release_DD540000.Infinity",
            "DeploymentId": "00000000-0000-0000-0000-00000000f303",
            "Tags": [{"name": "DeployedAt", "value": "1"}]}])
    );
    for p in [&doc::FH2_SESSION, &doc::FM5_SESSION] {
        assert_eq!(
            directory_answer(p.directory, "/titles/1A96545B/variants"),
            Some(Directory::Variants)
        );
        assert_eq!(doc::variants(p)["variants"][0]["isPublisher"], "false");
    }
}

/// G11: a party session's timer is due at once after a write and dropped from a read once due;
/// FH2 and FM5 have no party template.
#[test]
fn a_party_timer_is_one_second_ahead_and_dropped_once_due() {
    let mut d = json!({"members": {}});
    doc::set_party_timer(&mut d, NOW);
    assert_eq!(
        d["nextTimer"],
        doc::iso_ms(NOW + doc::PARTY_TIMER_MS).as_str()
    );
    let mut before = d.clone();
    doc::drop_passed_timer(&mut before, NOW + doc::PARTY_TIMER_MS - 1);
    assert!(before.get("nextTimer").is_some());
    let mut after = d.clone();
    doc::drop_passed_timer(&mut after, NOW + doc::PARTY_TIMER_MS);
    assert!(after.get("nextTimer").is_none());
    for p in [&doc::FH2_SESSION, &doc::FM5_SESSION] {
        assert!(p.party_templates.is_empty());
    }
    assert!(doc::FH3_SESSION.is_party("LobbySession"));
}

/// G14: only FH3's profile numbers its session replies.
#[test]
fn only_fh3_numbers_its_session_replies() {
    const { assert!(doc::FH3_SESSION.change_number) };
    const { assert!(!doc::FH2_SESSION.change_number && !doc::FM5_SESSION.change_number) };
}

/// G18: a session's change number rises by one per revision and never falls below the time, so a
/// later server process (an empty store) answers a higher number than an earlier one did for the
/// same session (a game that still holds it would otherwise read it on every tick), and stays a
/// 32-bit number.
#[test]
fn change_numbers_rise_across_a_server_restart() {
    use fi_lobby::freeroam::store::{SessionKey, Store, change_floor};
    let key = SessionKey::new(
        "fh3",
        "19020100-9575-4c2b-9916-3d664ce1dfab",
        "LobbySession",
        "s1",
    )
    .unwrap();
    // A day after the change clock starts (2026-11-26).
    let now = 1_795_651_200_000;
    let mut before = Store::default();
    before
        .save(&key, "owner", None, json!({"members": {}}), true, now)
        .unwrap();
    for _ in 0..40 {
        before
            .save(&key, "owner", None, json!({"members": {}}), false, now)
            .unwrap();
    }
    let old = before.change_of(&key, now).unwrap();
    assert_eq!(old, change_floor(now) + 40);
    // The restart: an empty store, five seconds later.
    let later = now + 5_000;
    let mut after = Store::default();
    after
        .save(&key, "owner", None, json!({"members": {}}), true, later)
        .unwrap();
    let new = after.change_of(&key, later).unwrap();
    assert!(new > old, "{new} > {old}");
    assert!(change_floor(now + 6 * 365 * 24 * 3_600_000) < i64::from(i32::MAX));
}
