//! Opt-in (OD-254 FH3, S-FH3-3 to S-FH3-5): FH3's served replies against the real FH3 schema, built
//! on the host from the operator's own install (`forzamp-server gamedata build --game fh3`),
//! never committed. `FI_REAL_FH3_SCHEMA=<out>/fh3/xtsw-schema.json` (its folder's
//! `catalog.json`, built beside it, is FH3's catalog when present; else a synthetic one); without
//! it the test passes and says it was skipped.
//!
//! Every method FH3's allowlist serves that the real schema lists gets a reply from the server's
//! own builders, and the test fails on any reply key the schema does not know, any request
//! parameter a handler reads that the schema does not have, any reply that does not encode and
//! decode, and a permission table of another size than the schema's MethodPermission capacity.
//! The dropped surfaces' empty answers (`fi_node::game::dropped`) must encode and decode too.
//! Synthetic players and ids only.

use fi_domain::UnixMs;
use fi_node::game::data::{self, GameData};
use fi_node::game::forza::{self, Badge, Card, Lang, Player, Served};
use fi_node::game::{drivatars, fh3, opaque, storefront};
use fi_store::area::drivatars::{Candidate, Own};
use fi_xtsw::{Kind, Schema, decode_results, encode_results};
use serde_json::{Value as Json, json};
use std::path::Path;

/// A game data folder holding the real schema, FH3's published settings table and the catalog
/// built beside the schema (a synthetic one when there is none).
fn folder(real: &Path, root: &Path) -> std::path::PathBuf {
    let dir = root.join("gamedata-fh3");
    std::fs::create_dir_all(dir.join("fh3")).unwrap();
    let schema = std::fs::read(real).unwrap();
    std::fs::write(dir.join(fi_xtsw::FH3_SCHEMA_FILE), &schema).unwrap();
    let settings = fh3::GAME_SETTINGS_FILE;
    let (_, table) = fi_gamedata_build::TABLES
        .iter()
        .find(|(n, _)| *n == settings)
        .unwrap();
    std::fs::write(dir.join(settings), table).unwrap();
    let catalog = std::fs::read(real.with_file_name("catalog.json"))
        .unwrap_or_else(|_| fi_gamedata_build_tests::fh3_catalog_json().into_bytes());
    std::fs::write(dir.join(fh3::CATALOG_FILE), &catalog).unwrap();
    let manifest = json!({
        "format": fi_gamedata::FORMAT,
        "files": {
            fi_xtsw::FH3_SCHEMA_FILE: fi_gamedata::hex(&fi_auth::sha256(&schema)),
            settings: fi_gamedata::hex(&fi_auth::sha256(table)),
            fh3::CATALOG_FILE: fi_gamedata::hex(&fi_auth::sha256(&catalog)),
        },
    });
    std::fs::write(dir.join(fi_gamedata::MANIFEST), manifest.to_string()).unwrap();
    dir
}

/// Every key of `j` (a value of struct type `ty`) that the schema does not know, as paths.
fn unknown_keys(schema: &Schema, ty: &str, j: &Json, path: &str, out: &mut Vec<String>) {
    let Some(def) = schema.type_def(ty) else {
        out.push(format!("{path}: type {ty} missing"));
        return;
    };
    let Json::Object(map) = j else {
        return;
    };
    for (k, v) in map {
        let p = format!("{path}.{k}");
        let Some(f) = def.fields.iter().find(|f| f.name == *k) else {
            out.push(p);
            continue;
        };
        match f.kind {
            Kind::Struct => unknown_keys(schema, f.ty.as_deref().unwrap(), v, &p, out),
            Kind::Array => {
                let elem = f.elem.as_ref().unwrap();
                if let (Kind::Struct, Json::Array(items)) = (&elem.kind, v) {
                    for (i, item) in items.iter().enumerate() {
                        let t = elem.ty.as_deref().unwrap();
                        unknown_keys(schema, t, item, &format!("{p}[{i}]"), out);
                    }
                }
                if let (Some(max), Json::Array(items)) = (f.max_count, v)
                    && items.len() > max
                {
                    out.push(format!("{p}: {} items, capacity {max}", items.len()));
                }
            }
            _ => {}
        }
    }
}

/// Every field of `ty` (a reply's) whose name says ghost that `j` leaves out, as paths: the codec
/// would write 0 there, a ghost id the game downloads; the server must say -1 (no ghost).
fn missing_ghosts(schema: &Schema, ty: &str, j: &Json, path: &str, out: &mut Vec<String>) {
    let Some(def) = schema.type_def(ty) else {
        return;
    };
    for f in &def.fields {
        let p = format!("{path}.{}", f.name);
        let v = j.get(&f.name);
        match (&f.kind, v) {
            (Kind::Struct, Some(v)) => {
                missing_ghosts(schema, f.ty.as_deref().unwrap(), v, &p, out);
            }
            (Kind::Array, Some(Json::Array(items))) => {
                if let Some(t) = f.elem.as_ref().and_then(|e| e.ty.as_deref()) {
                    for (i, item) in items.iter().enumerate() {
                        missing_ghosts(schema, t, item, &format!("{p}[{i}]"), out);
                    }
                }
            }
            (Kind::Struct | Kind::Array, None) => {}
            (_, None) if f.name.to_ascii_lowercase().contains("ghost") => out.push(p),
            (_, Some(v)) if f.name.to_ascii_lowercase().contains("ghost") && v != -1 => {
                out.push(format!("{p} = {v}"));
            }
            _ => {}
        }
    }
}

/// The field at `path` (`a.b[].c`) of struct type `ty`, if the schema has it.
fn field_at<'s>(schema: &'s Schema, ty: &str, path: &str) -> Option<&'s fi_xtsw::Field> {
    let mut ty = ty.to_owned();
    let mut found = None;
    for seg in path.split('.') {
        let name = seg.trim_end_matches("[]");
        let f = schema
            .type_def(&ty)?
            .fields
            .iter()
            .find(|f| f.name == name)?;
        ty = match f.kind {
            Kind::Struct => f.ty.clone().unwrap_or_default(),
            Kind::Array => f
                .elem
                .as_ref()
                .and_then(|e| e.ty.clone())
                .unwrap_or_default(),
            _ => String::new(),
        };
        found = Some(f);
    }
    found
}

/// What each served handler reads from its request.
const READS: &[(&str, &str, &[&str])] = &[
    (
        "Forza.WebServices.User",
        "Logon",
        &[
            "loginData.currentCareerLevel",
            "loginData.currentBadgeId",
            "loginData.currentPlayerTitleId",
            "loginData.titleVersion",
            "loginData.clientProfile.transactionCount",
        ],
    ),
    (
        "Forza.WebServices.User",
        "SetPlayerCardInfo",
        &[
            "currentCareerLevel",
            "currentBadgeId",
            "currentPlayerTitleId",
        ],
    ),
    (
        "Xls.WebServices.User",
        "GetUserDatas",
        &["xuids", "numberOfUsers"],
    ),
    (
        "Forza.WebServices.OnlineProfile",
        "UpdateAllTables",
        &["transactionId"],
    ),
    (
        "Xls.WebServices.Transaction",
        "Reconcile",
        &["transactionId"],
    ),
    (
        "Forza.WebServices.Hopper",
        "GetPlayerSkills",
        &[
            "playerSkillRequests[].xuid",
            "playerSkillRequests[].currentTeamIndex",
        ],
    ),
];

/// What S-FH3-5's handlers read: the drivatars, the Storefront's reads and marks over FH3's own
/// store file, the opaque uploads ([`fh3::OPAQUE`], checked against the table below too).
const SHARING_READS: &[(&str, &str, &[&str])] = &[
    (
        "Forza.WebServices.Drivatar",
        "SaveDrivatarInformation",
        &[
            "info.base.timeRatioTime",
            "info.blockingTime",
            "info.lastUpdateTime",
        ],
    ),
    (
        "Forza.WebServices.Drivatar",
        "GetDrivatarInformationForRace",
        &[
            "numberOfDrivatars",
            "skillSelection",
            "cachedDrivatars",
            "xuidsToExclude",
            "allowedCars",
            "fetchCarsForCachedDrivatars",
            "useCacheOnly",
        ],
    ),
    (
        "Forza.WebServices.Drivatar",
        "GetDrivatarsForCache",
        &["numberOfDrivatars"],
    ),
    (
        "Forza.WebServices.Storefront",
        "SearchLiveryFiles",
        &["searchParameters", "maxFiles"],
    ),
    (
        "Forza.WebServices.Storefront",
        "GetCuratedContent",
        &["curationParameters.ContentType", "maxContentResults"],
    ),
    (
        "Forza.WebServices.Storefront",
        "GetMyFileList",
        &["fileType", "maxFiles"],
    ),
    (
        "Forza.WebServices.Storefront",
        "GetFileDataIfShared",
        &["versionedItemId", "fileType"],
    ),
    (
        "Forza.WebServices.Storefront",
        "GetFileHeavyWeightData",
        &["fileIds"],
    ),
    (
        "Forza.WebServices.Storefront",
        "IncrementLikes",
        &["fileId"],
    ),
    ("Forza.WebServices.Storefront", "ReportContent", &["fileId"]),
    (
        "Forza.WebServices.Storefront",
        "ToggleFollowedCreator",
        &["creatorXuid", "followCreator"],
    ),
    (
        "Forza.WebServices.Storefront",
        "AddFavoriteUser",
        &["favoriteXuid"],
    ),
    (
        "Forza.WebServices.Storefront",
        "RemoveFavoriteUser",
        &["notSoFavoriteXuid"],
    ),
];

/// The first car of FH3's catalog.
fn first_car(data: &GameData) -> i32 {
    data.catalog().unwrap().cars().next().unwrap().id as i32
}

const XUID: u64 = 2_535_200_000_000_101;
const MATE: u64 = 2_535_200_000_000_202;

fn player(xuid: u64, tag: &str) -> Player {
    Player {
        xuid,
        gamertag: tag.to_owned(),
        card: Card {
            career_level: 41,
            badge_id: 12,
            player_title_id: 34,
        },
    }
}

/// The reply of a stored method from the server's own builders.
fn stored_reply(data: &GameData, short: &str, method: &str) -> Json {
    let me = player(XUID, "Tester");
    let car = first_car(data);
    let club = Badge {
        club: Some((42, "SYN".to_owned(), 1)),
        accepts_invites: true,
    };
    let login = json!({"loginData": {"clientProfile": {"transactionCount": 9}}});
    match (short, method) {
        ("User", "Logon") => forza::logon(
            &me,
            &club,
            Some(3),
            &login,
            Lang::PtBr,
            data.permission_ids(),
        ),
        ("User", "GetUserData") => forza::get_user_data(&me, &club),
        ("User", "GetUserDatas") => forza::get_user_datas(&[
            (me.clone(), club.clone()),
            (player(MATE, "Mate"), Badge::default()),
        ]),
        ("User", "SetPlayerCardInfo") => json!({}),
        ("OnlineProfile", "UpdateAll" | "UpdateAllTables") => forza::updated(),
        ("Transaction", "Reconcile") => forza::reconcile(Some(&[0, 0, 0, 0, 1, 2])).unwrap(),
        ("Drivatar", "SaveDrivatarInformation") => json!({}),
        ("Drivatar", "GetDrivatarInformationForRace") => {
            let own = Own {
                model: drivatars::encode_model(data.schema, &model()),
                wristband: Some(5_000),
                difficulty: Some(3),
            };
            let player =
                drivatars::player_data(data.schema, XUID as i64, Some("Tester"), &own, 0, 3, 5_000);
            let infos =
                vec![drivatars::racing_info(data.schema, &candidate(data), 0, 3, 7_000).unwrap()];
            drivatars::race_reply(data.schema, player, infos, 1_790_000_000_000)
        }
        ("Drivatar", "GetDrivatarsForCache") => drivatars::cache_reply(
            data.schema,
            vec![drivatars::racing_info(data.schema, &candidate(data), 0, 3, 7_000).unwrap()],
        ),
        ("Storefront", "SearchLiveryFiles" | "SearchLayerGroupFiles" | "SearchTuningFiles") => {
            json!({ "searchResults": [storefront::lightweight(&file(car), &creators())] })
        }
        ("Storefront", "GetCuratedContent") => {
            json!({ "curatedContent": [storefront::lightweight(&file(car), &creators())] })
        }
        ("Storefront", "GetMyFileList") => json!({ "files": [storefront::for_owner(&file(car))] }),
        ("Storefront", "GetFileDataIfShared") => json!({
            "found": true, "storefrontData": storefront::lightweight(&file(car), &creators()),
        }),
        ("Storefront", "GetFileHeavyWeightData") => json!({
            "fileData": [storefront::heavyweight(&file(car), &creators(), Some(&[1, 2, 3]))],
        }),
        (
            "Storefront",
            "IncrementLikes"
            | "ReportContent"
            | "ToggleFollowedCreator"
            | "AddFavoriteUser"
            | "RemoveFavoriteUser"
            | "RemoveFile"
            | "ChangeFileTitle"
            | "ChangeFileDescription"
            | "SynchronizeSharedFiles",
        ) => json!({}),
        (short, method) if data.opaque(false, short, method).is_some() => {
            let row = data.opaque(false, short, method).unwrap();
            match row.op {
                // A Create answers its minted id; Delete nothing; Retrieve is Xls error 1.
                opaque::Op::Create => {
                    let mut m = serde_json::Map::new();
                    m.insert(row.id.to_owned(), json!(7));
                    Json::Object(m)
                }
                opaque::Op::Delete | opaque::Op::Retrieve => json!({}),
            }
        }
        other => panic!("no builder for the stored {other:?}"),
    }
}

/// A trained synthetic drivatar model.
fn model() -> drivatars::Model {
    drivatars::Model {
        info: drivatars::checked_info(
            &json!({"base": {"timeRatioTime": 4.0}, "blockingTime": 2.0}),
        ),
        curves: json!([]),
        segments: json!([]),
    }
}

/// Another player's drivatar, its model in FH3's encoding.
fn candidate(data: &GameData) -> Candidate {
    Candidate {
        xuid: MATE as i64,
        name: "Mate".into(),
        friend: true,
        car_id: i64::from(first_car(data)),
        wristband: 7_000,
        model: drivatars::encode_model(data.schema, &model()).unwrap(),
    }
}

/// A shared file of the builders (FH3 never lists one: the builders are checked anyway).
fn file(car: i32) -> storefront::File {
    storefront::File {
        id: 3,
        kind: storefront::Kind::Livery,
        xuid: MATE,
        owner_name: "Mate".into(),
        file_type: storefront::FILE_TYPE_LIVERY,
        item_id: 11,
        car_id: car,
        title: "Synthetic".into(),
        description: "A synthetic file".into(),
        keyword_one: 1,
        keyword_two: 2,
        layers: 4,
        meta: json!({}),
        downloads: 1,
        likes: 2,
        uses: 3,
        removed: false,
        created_at: UnixMs::from_millis(1_790_000_000_000),
        peer: true,
    }
}

fn creators() -> storefront::Creators {
    let user = forza::get_user_data(&player(MATE, "Mate"), &Badge::default())["userData"].clone();
    storefront::Creators {
        users: [(MATE, user)].into(),
        followed: vec![MATE],
    }
}

/// The parameters a Pure method is asked with here.
fn pure_params(method: &str) -> Json {
    match method {
        "GetPlayerSkills" => {
            json!({"playerSkillRequests": [{"xuid": MATE, "currentTeamIndex": 1}]})
        }
        _ => json!({}),
    }
}

#[test]
fn fh3s_served_replies_fit_the_real_schema() {
    let Some(real) = std::env::var_os("FI_REAL_FH3_SCHEMA") else {
        eprintln!("skipped: FI_REAL_FH3_SCHEMA is not set");
        return;
    };
    let tmp = tempfile::tempdir().unwrap();
    data::load_fh3(&folder(Path::new(&real), tmp.path())).unwrap();
    let data = GameData::of("fh3").unwrap();
    let schema = data.schema;
    assert!(schema.integer_guids());
    let mut problems = Vec::new();
    let (mut served, mut dropped) = (0, 0);
    for (class, service) in schema.services() {
        let short = class.rsplit('.').next().unwrap();
        let xls = class.starts_with("Xls.");
        for (method, m) in &service.methods {
            let Some(how) = data.served(xls, short, method) else {
                continue;
            };
            let reply = match how {
                Served::Pure => data
                    .pure(xls, short, method, &pure_params(method))
                    .unwrap_or_else(|| panic!("{class}.{method}: no Pure reply")),
                Served::Store => stored_reply(data, short, method),
                Served::Empty(how) => fi_node::game::dropped::reply(how),
            };
            if matches!(how, Served::Empty(_)) {
                dropped += 1;
            } else {
                served += 1;
            }
            match m.results.as_deref() {
                Some(ty) => {
                    // No served reply names a ghost: every ghost field is there, and -1 (a
                    // dropped surface's empty answer is left to the codec).
                    if !matches!(how, Served::Empty(_)) {
                        missing_ghosts(
                            schema,
                            ty,
                            &reply,
                            &format!("{class}.{method}"),
                            &mut problems,
                        );
                    }
                    unknown_keys(
                        schema,
                        ty,
                        &reply,
                        &format!("{class}.{method}"),
                        &mut problems,
                    );
                }
                None if reply != json!({}) => {
                    problems.push(format!("{class}.{method}: no results type, reply {reply}"));
                }
                None => {}
            }
            match encode_results(schema, class, method, &reply) {
                Ok(bytes) => {
                    if let Err(e) = decode_results(schema, class, method, &bytes) {
                        problems.push(format!("{class}.{method}: does not decode: {e}"));
                    }
                }
                Err(e) => problems.push(format!("{class}.{method}: does not encode: {e}")),
            }
        }
    }
    // Every allowlisted method is in the real schema.
    let opaque_rows: Vec<(bool, &str, &str)> = fh3::OPAQUE
        .iter()
        .map(|o| (false, o.short, o.method))
        .collect();
    for &(xls, short, method) in fh3::STORED
        .iter()
        .chain(fh3::REUSED_PURE)
        .chain(opaque_rows.iter())
    {
        let prefix = if xls {
            "Xls.WebServices."
        } else {
            "Forza.WebServices."
        };
        if schema.method(&format!("{prefix}{short}"), method).is_none() {
            problems.push(format!("{prefix}{short}.{method}: not in the real schema"));
        }
    }
    // Every request parameter a handler reads.
    let opaque_reads: Vec<(String, &str, Vec<&str>)> = fh3::OPAQUE
        .iter()
        .map(|o| {
            let fields = match o.op {
                opaque::Op::Create => vec![o.data, o.name, "numberOfLayers"]
                    .into_iter()
                    .chain((o.item == opaque::Item::Livery).then_some("carId"))
                    .collect(),
                opaque::Op::Delete | opaque::Op::Retrieve => vec![o.id],
            };
            (format!("Forza.WebServices.{}", o.short), o.method, fields)
        })
        .collect();
    let all_reads = READS
        .iter()
        .chain(SHARING_READS)
        .map(|(c, m, p)| ((*c).to_owned(), *m, p.to_vec()))
        .chain(opaque_reads);
    for (class, method, paths) in all_reads {
        let (class, paths) = (class.as_str(), paths.as_slice());
        let Some(params) = schema.method(class, method).and_then(|m| m.params.clone()) else {
            problems.push(format!("{class}.{method}: no parameters type"));
            continue;
        };
        for p in paths {
            if field_at(schema, &params, p).is_none() {
                problems.push(format!("{class}.{method}: request has no {p}"));
            }
        }
    }
    // The permission table: the Logon's MethodPermission capacity (GetPermissionsTable's list is
    // unbounded in the schema, as FH2's; the game asks it with `maxPermissions`).
    for (class, method, path, bounded) in [
        (
            "Forza.WebServices.User",
            "Logon",
            "responseData.permissions",
            true,
        ),
        (
            "Forza.WebServices.User",
            "GetPermissionsTable",
            "permissions",
            false,
        ),
    ] {
        let results = schema
            .method(class, method)
            .unwrap()
            .results
            .clone()
            .unwrap();
        let field = field_at(schema, &results, path);
        let cap = field.and_then(|f| f.max_count);
        let fits = match cap {
            Some(c) => c == data.permission_ids(),
            None => field.is_some() && !bounded,
        };
        if !fits {
            problems.push(format!(
                "{class}.{method}.{path}: capacity {cap:?}, FH3 sends {}",
                data.permission_ids()
            ));
        }
    }
    // The club id is a guid with the id in Data1, in Logon and GetUserDatas.
    let logon = stored_reply(data, "User", "Logon");
    let bytes = encode_results(schema, "Forza.WebServices.User", "Logon", &logon).unwrap();
    let back = decode_results(schema, "Forza.WebServices.User", "Logon", &bytes)
        .unwrap()
        .into_json();
    assert_eq!(
        back["responseData"]["userData"]["clubId"],
        "0000002a-0000-0000-0000-000000000000"
    );
    eprintln!("checked {served} served and {dropped} dropped methods of the real FH3 schema");
    assert!(problems.is_empty(), "{problems:#?}");
    // The stored and reused rows, the seven boot stubs and GetGameSettings: all in the schema.
    // S-FH3-5's opaque uploads and own Pure rows (UpdateHiredStatus, the Storefront's three
    // counters, GetShowroomStats, GetFollowedCreators).
    assert_eq!(
        served,
        fh3::STORED.len() + fh3::REUSED_PURE.len() + fh3::OPAQUE.len() + 8 + 6
    );
    // The drivatar record's wristband field is the schema's own spelling.
    let race = stored_reply(data, "Drivatar", "GetDrivatarInformationForRace");
    let key = drivatars::wristband_key(schema).expect("a wristband field");
    assert_eq!(race["playerData"][key], 5_000);
    assert_eq!(race["drivatarInfos"][0][key], 7_000);
}
