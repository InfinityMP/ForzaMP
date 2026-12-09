//! `fi-load`: N synthetic game sessions against a running forzamp-server. Every player registers, signs in, accepts the privacy text, opens
//! an fh2 game session, heartbeats per `nextPollMs` and sends a random mix of the game's own
//! requests (bin/xtsw bodies, the hook's headers). Synthetic names and bytes only.
//!
//! ```text
//! fi-load --server http://127.0.0.1:8160 --players 50 --duration 1800 --seed 1
//!         [--rate 1.0] [--ramp-ms 2200] [--gamedata DIR] [--admin-token-file F] [--data-dir D]
//!         [--report FILE]
//! ```
//!
//! Exit code 0 = pass (every family's and the overall p99 at most 250 ms, no SQLITE_BUSY, no
//! transport error or 5xx), 1 = fail, 2 = bad usage or setup.
#![allow(clippy::too_many_lines)]

use fi_peerdata_tests::{container, data_stream, design, ghost_of, init_naming, rgba_png, section};
use fi_xtsw::{Envelope, Schema, decode_results, encode_params, parse_envelope};
use serde_json::{Value as Json, json};
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const HOST: &str = "gameservices.fh2.forzamotorsport.net";
const PIN: &str = "482913";
const TRACK: u32 = 574;
const CAR: u32 = 461;
const INIT_LEN: usize = 4717;
const P99_LIMIT_MS: f64 = 250.0;

const SB: &str = "Forza.WebServices.Scoreboard";
const SF: &str = "Forza.WebServices.Storefront";
const SL: &str = "Forza.WebServices.StorefrontLivery";
const CV: &str = "Forza.WebServices.ContentVersioning";
const PROFILE: &str = "Forza.WebServices.OnlineProfile";
const DRIVATAR: &str = "Forza.WebServices.Drivatar";
const CC: &str = "Forza.WebServices.CarClub";
const CL: &str = "Xls.WebServices.Club";
const NO: &str = "Xls.WebServices.Notifications";
const XU: &str = "Xls.WebServices.User";
const FU: &str = "Forza.WebServices.User";

/// The base model, requests per minute per player (x `--rate`), besides the heartbeat.
/// (action, per minute)
const MODEL: &[(Act, f64)] = &[
    (Act::BoardsRead, 1.5),
    (Act::BoardsSubmit, 0.5),
    (Act::GhostDown, 0.4),
    (Act::StoreSearch, 1.0),
    (Act::StoreDownload, 0.4),
    (Act::StoreShare, 0.1),
    (Act::Club, 0.5),
    (Act::Inbox, 2.0),
    (Act::Drivatars, 0.6),
    (Act::Sync, 0.6),
];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Act {
    BoardsRead,
    BoardsSubmit,
    GhostDown,
    StoreSearch,
    StoreDownload,
    StoreShare,
    Club,
    Inbox,
    Drivatars,
    Sync,
}

struct Opts {
    server: String,
    players: usize,
    duration: Duration,
    seed: u64,
    rate: f64,
    ramp_ms: u64,
    gamedata: Option<PathBuf>,
    admin_token_file: Option<PathBuf>,
    data_dir: Option<PathBuf>,
    report: Option<PathBuf>,
    compare: Option<String>,
}

fn usage(why: &str) -> ! {
    eprintln!("fi-load: {why}");
    eprintln!(
        "usage: fi-load --server URL [--players 50] [--duration SECS] [--seed N] [--rate 1.0] \
         [--ramp-ms 2200] [--gamedata DIR] [--admin-token-file F] [--data-dir D] [--report F]"
    );
    std::process::exit(2);
}

fn parse_opts() -> Opts {
    let mut o = Opts {
        server: "http://127.0.0.1:8160".into(),
        players: 50,
        duration: Duration::from_secs(120),
        seed: 1,
        rate: 1.0,
        ramp_ms: 2200,
        gamedata: None,
        admin_token_file: None,
        data_dir: None,
        report: None,
        compare: None,
    };
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        let mut val = || {
            args.next()
                .unwrap_or_else(|| usage(&format!("{a} needs a value")))
        };
        match a.as_str() {
            "--server" => o.server = val().trim_end_matches('/').to_owned(),
            "--players" => o.players = val().parse().unwrap_or_else(|_| usage("--players")),
            "--duration" => {
                o.duration =
                    Duration::from_secs(val().parse().unwrap_or_else(|_| usage("--duration")));
            }
            "--seed" => o.seed = val().parse().unwrap_or_else(|_| usage("--seed")),
            "--rate" => o.rate = val().parse().unwrap_or_else(|_| usage("--rate")),
            "--ramp-ms" => o.ramp_ms = val().parse().unwrap_or_else(|_| usage("--ramp-ms")),
            "--gamedata" => o.gamedata = Some(val().into()),
            "--admin-token-file" => o.admin_token_file = Some(val().into()),
            "--data-dir" => o.data_dir = Some(val().into()),
            "--report" => o.report = Some(val().into()),
            "--compare" => o.compare = Some(val().trim_end_matches('/').to_owned()),
            _ => usage(&format!("unknown option {a}")),
        }
    }
    if o.players == 0 || o.rate <= 0.0 {
        usage("--players and --rate must be above 0");
    }
    o
}

// ---------------------------------------------------------------- rng

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    fn f(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
    fn exp(&mut self, mean: f64) -> f64 {
        -mean * (1.0 - self.f()).ln()
    }
}

// ---------------------------------------------------------------- stats

#[derive(Default)]
struct Stats {
    lat: BTreeMap<&'static str, Vec<u32>>,
    status: BTreeMap<(&'static str, u16), u64>,
    xls: BTreeMap<String, u64>,
    transport: BTreeMap<String, u64>,
    busy: u64,
    busy_samples: Vec<String>,
    notes: BTreeMap<String, u64>,
}

impl Stats {
    fn merge(&mut self, o: Stats) {
        for (k, v) in o.lat {
            self.lat.entry(k).or_default().extend(v);
        }
        for (k, v) in o.status {
            *self.status.entry(k).or_default() += v;
        }
        for (k, v) in o.xls {
            *self.xls.entry(k).or_default() += v;
        }
        for (k, v) in o.transport {
            *self.transport.entry(k).or_default() += v;
        }
        for (k, v) in o.notes {
            *self.notes.entry(k).or_default() += v;
        }
        self.busy += o.busy;
        self.busy_samples.extend(o.busy_samples);
    }
}

// ---------------------------------------------------------------- http

struct Http {
    agent: ureq::Agent,
    base: String,
}

struct Resp {
    status: u16,
    body: Vec<u8>,
    retry_after: Option<u64>,
}

impl Http {
    fn new(base: &str) -> Self {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .timeout_global(Some(Duration::from_secs(60)))
            .build()
            .into();
        Self {
            agent,
            base: base.to_owned(),
        }
    }

    fn call(
        &self,
        method: &str,
        path: &str,
        headers: &[(&str, &str)],
        body: Option<Vec<u8>>,
    ) -> Result<Resp, String> {
        let mut b = ureq::http::Request::builder()
            .method(method)
            .uri(format!("{}{}", self.base, path));
        for (k, v) in headers {
            b = b.header(*k, *v);
        }
        let r = match body {
            Some(bytes) => self.agent.run(b.body(bytes).map_err(|e| e.to_string())?),
            None => self.agent.run(b.body(()).map_err(|e| e.to_string())?),
        };
        let r = r.map_err(|e| e.to_string())?;
        let status = r.status().as_u16();
        let retry_after = r
            .headers()
            .get("retry-after")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.parse().ok());
        let body = r.into_body().read_to_vec().map_err(|e| e.to_string())?;
        Ok(Resp {
            status,
            body,
            retry_after,
        })
    }
}

static REQUEST: AtomicU64 = AtomicU64::new(1);

fn class_header(key: &str) -> String {
    let assembly = if key.starts_with("Xls.") {
        "Xls.WebServices"
    } else {
        "Forza.WebServices"
    };
    format!("{key}, {assembly}")
}

fn hex(b: &[u8]) -> String {
    let mut s = String::with_capacity(b.len() * 2);
    for x in b {
        let _ = write!(s, "{x:02x}");
    }
    s
}

/// Synthetic bytes every player shares (read-only).
struct Assets {
    ghosts: Vec<String>,
    preview: String,
}

#[derive(Default)]
struct Shared {
    clubs: Mutex<Vec<i64>>,
}

// ---------------------------------------------------------------- one player

struct Player {
    n: usize,
    tag: String,
    http: Http,
    rng: Rng,
    stats: Stats,
    assets: Arc<Assets>,
    shared: Arc<Shared>,
    session_id: String,
    key: String,
    next_poll_ms: u64,
    event: i32,
    best: f64,
    club: Option<i64>,
    leader: bool,
    liveries: usize,
    shares: usize,
    layer_seq: usize,
}

impl Player {
    fn record(&mut self, family: &'static str, status: u16, micros: u32, body: &[u8]) {
        self.stats.lat.entry(family).or_default().push(micros);
        *self.stats.status.entry((family, status)).or_default() += 1;
        if body.len() < 4096 || status >= 400 {
            let t = String::from_utf8_lossy(&body[..body.len().min(4096)]);
            let low = t.to_ascii_lowercase();
            if low.contains("sqlite_busy")
                || low.contains("database is locked")
                || low.contains("database table is locked")
            {
                self.stats.busy += 1;
                if self.stats.busy_samples.len() < 5 {
                    self.stats.busy_samples.push(format!("{family} {status}"));
                }
            }
        }
    }

    /// One timed request; transport errors are counted and answer `None`.
    fn http(
        &mut self,
        family: &'static str,
        method: &str,
        path: &str,
        headers: &[(&str, &str)],
        body: Option<Vec<u8>>,
    ) -> Option<Resp> {
        let t = Instant::now();
        match self.http.call(method, path, headers, body) {
            Ok(r) => {
                let micros = u32::try_from(t.elapsed().as_micros()).unwrap_or(u32::MAX);
                self.record(family, r.status, micros, &r.body);
                Some(r)
            }
            Err(e) => {
                let e: String = e.chars().take(80).collect();
                *self
                    .stats
                    .transport
                    .entry(format!("{family}: {e}"))
                    .or_default() += 1;
                None
            }
        }
    }

    /// Retries a seat call on 429 (setup only), honoring Retry-After.
    fn seat_retry(
        &mut self,
        method: &str,
        path: &str,
        token: Option<&str>,
        body: &Json,
    ) -> Option<(u16, Json)> {
        for _ in 0..30 {
            let auth = token.map(|t| format!("Bearer {t}"));
            let mut h: Vec<(&str, &str)> =
                vec![("content-type", "application/json"), ("x-fi-game", "fh2")];
            if let Some(a) = &auth {
                h.push(("authorization", a));
            }
            let r = self.http(
                "setup",
                method,
                path,
                &h,
                Some(body.to_string().into_bytes()),
            )?;
            if r.status == 429 {
                *self
                    .stats
                    .notes
                    .entry("setup 429 retried".into())
                    .or_default() += 1;
                std::thread::sleep(Duration::from_secs(r.retry_after.unwrap_or(3).min(20)));
                continue;
            }
            return Some((
                r.status,
                serde_json::from_slice(&r.body).unwrap_or(Json::Null),
            ));
        }
        None
    }

    /// Register (or find), sign in, accept the privacy text, open the game session and wait for
    /// a seat.
    fn login(&mut self) -> Result<(), String> {
        let name = self.tag.clone();
        let (st, j) = self
            .seat_retry(
                "POST",
                "/seat/v1/profiles",
                None,
                &json!({"name": name, "pin": PIN}),
            )
            .ok_or("register: transport")?;
        if st != 201 && st != 409 {
            return Err(format!("register {st} {j}"));
        }
        let (st, j) = self
            .seat_retry(
                "POST",
                "/seat/v1/presence",
                None,
                &json!({"name": name, "pin": PIN}),
            )
            .ok_or("presence: transport")?;
        if st != 200 {
            return Err(format!("presence {st} {j}"));
        }
        let token = j["token"].as_str().ok_or("presence token")?.to_owned();
        let version = j["privacyVersion"].clone();
        let (st, j) = self
            .seat_retry(
                "PUT",
                "/seat/v1/privacy",
                Some(&token),
                &json!({"accepted": true, "version": version}),
            )
            .ok_or("privacy: transport")?;
        if st != 204 {
            return Err(format!("privacy {st} {j}"));
        }
        let (st, j) = self
            .seat_retry(
                "POST",
                "/seat/v1/sessions",
                None,
                &json!({"name": name, "pin": PIN}),
            )
            .ok_or("session: transport")?;
        if st != 201 {
            return Err(format!("session {st} {j}"));
        }
        self.key = j["sessionKey"].as_str().ok_or("sessionKey")?.to_owned();
        self.session_id = j["sessionId"].as_str().ok_or("sessionId")?.to_owned();
        self.next_poll_ms = j["nextPollMs"].as_u64().unwrap_or(20_000);
        let mut state = j["state"].as_str().unwrap_or("").to_owned();
        let t0 = Instant::now();
        while state == "queued" {
            if t0.elapsed() > Duration::from_secs(120) {
                return Err("still queued after 120 s (capacity?)".into());
            }
            std::thread::sleep(Duration::from_millis(self.next_poll_ms.min(5000)));
            state = self.heartbeat_state("setup").unwrap_or_default();
        }
        Ok(())
    }

    /// The game's start-up: logon, user data, the career and garage sync, a drivatar upload.
    fn startup(&mut self) {
        self.rpc(
            FU,
            "Logon",
            &json!({"loginData": {"currentCareerLevel": 1 + self.n % 40, "currentBadgeId": 1,
            "currentPlayerTitleId": 2, "titleVersion": 7}}),
            "profile",
        );
        self.rpc(XU, "GetUserData", &json!({}), "profile");
        self.sync();
        self.rpc(
            DRIVATAR,
            "SaveDrivatarInformation",
            &drivatar_model(),
            "drivatars",
        );
        // A player of every tenth seat founds a club; the others join one later.
        if self.n.is_multiple_of(10) {
            let tag = format!("L{:02}", self.n / 10);
            let r = self.rpc(
                CL,
                "CreateClub",
                &json!({"clubTag": tag, "clubName": format!("Load {tag}"),
                "clubDescription": "Weekend runs", "privacy": 1, "regionKeywordId": 1,
                "attitudeKeywordId": 12, "interestKeywordId": 99}),
                "clubs",
            );
            if let Some(id) = r.and_then(|r| r["clubId"].as_i64()) {
                self.club = Some(id);
                self.leader = true;
                self.shared.clubs.lock().unwrap().push(id);
            }
        }
    }

    fn heartbeat_state(&mut self, family: &'static str) -> Option<String> {
        let path = format!("/seat/v1/sessions/{}", self.session_id);
        let auth = format!("Bearer {}", self.key);
        let r = self.http(
            family,
            "GET",
            &path,
            &[("x-fi-game", "fh2"), ("authorization", &auth)],
            None,
        )?;
        let j: Json = serde_json::from_slice(&r.body).unwrap_or(Json::Null);
        if let Some(ms) = j["nextPollMs"].as_u64() {
            self.next_poll_ms = ms;
        }
        j["state"].as_str().map(str::to_owned)
    }

    /// One Forza RPC as the hook sends it. `Some(results)` on success; an Xls error is counted.
    fn rpc(
        &mut self,
        class: &str,
        method: &str,
        params: &Json,
        family: &'static str,
    ) -> Option<Json> {
        let body = match encode_params(Schema::fh2(), class, method, params) {
            Ok(b) => b,
            Err(e) => {
                *self
                    .stats
                    .notes
                    .entry(format!("encode {method}: {e}"))
                    .or_default() += 1;
                return None;
            }
        };
        let url = format!("/{HOST}/Services.FH2Release/o.xtsw");
        let original = format!("https://{HOST}/Services.FH2Release/o.xtsw");
        let id = REQUEST.fetch_add(1, Ordering::Relaxed).to_string();
        let cls = class_header(class);
        let key = self.key.clone();
        let h = [
            ("x-fi-session", key.as_str()),
            ("x-fi-game", "fh2"),
            ("x-fh2-original-url", original.as_str()),
            ("x-fh2-request-id", id.as_str()),
            ("x-classname", cls.as_str()),
            ("x-method", method),
            ("content-type", "bin/xtsw"),
        ];
        let r = self.http(family, "POST", &url, &h, Some(body))?;
        if r.status != 200 {
            return None;
        }
        match parse_envelope(&r.body) {
            Ok(Envelope::Ok { results }) => {
                match decode_results(Schema::fh2(), class, method, results) {
                    Ok(v) => Some(v.into_json()),
                    Err(e) => {
                        *self
                            .stats
                            .notes
                            .entry(format!("decode {method}: {e}"))
                            .or_default() += 1;
                        None
                    }
                }
            }
            Ok(Envelope::Error { code, .. }) => {
                *self
                    .stats
                    .xls
                    .entry(format!("{method} Xls {code}"))
                    .or_default() += 1;
                None
            }
            Err(e) => {
                *self
                    .stats
                    .notes
                    .entry(format!("envelope {method}: {e}"))
                    .or_default() += 1;
                None
            }
        }
    }

    fn sync(&mut self) {
        let xp = 1000 + self.rng.below(90_000);
        self.rpc(
            PROFILE,
            "UpdateAll",
            &json!({"compareStats": [{"wristbandLevel": xp, "carsInGarage": 2}],
            "playerRaceHistory": [{"xp": xp, "level": 6, "numRaces": 40}],
            "assists": [{"aiDiff": 2, "metaDiff": 1}]}),
            "profile",
        );
        self.rpc(
            PROFILE,
            "UpdateAllTables",
            &json!({"transactionId": 1, "garageCars": [
            {"id": 1, "carId": CAR, "numRaces": 5}, {"id": 2, "carId": 247, "numRaces": 3}]}),
            "profile",
        );
    }

    fn rows(&self, view: i64, max: i64) -> Json {
        json!({"scoreboardType": 1, "scoreType": 1, "view": view, "trackId": TRACK, "pivotId": 0,
            "isClubBoard": false, "startAt": 1, "maxResults": max})
    }

    fn act(&mut self, a: Act) {
        match a {
            Act::BoardsRead => {
                let view = [0, 0, 1, 2, 3, 4][self.rng.below(6)];
                self.rpc(SB, "GetRows", &self.rows(view, 50), "boards");
                if self.rng.f() < 0.5 {
                    self.rpc(
                        SB,
                        "GetBestScore",
                        &json!({"scoreboardType": 1, "scoreType": 1,
                        "gameScoreboardId": self.event, "trackId": TRACK}),
                        "boards",
                    );
                }
            }
            Act::BoardsSubmit => {
                // Mostly an improvement of the player's own best, sometimes a slower run.
                let t = if self.rng.f() < 0.6 {
                    self.best - self.rng.f() * 1.5
                } else {
                    self.best + 0.5 + self.rng.f() * 5.0
                };
                let params = json!({"type": 1, "data": {"scoreboardType": 1, "gameScoreboardId": self.event,
                    "score": t, "trackId": TRACK, "carId": CAR, "carClassId": 3, "carPerformanceIndex": 0.686,
                    "isClean": true, "usedABS": true, "garageId": 12, "numberOfCarsPassed": 3}});
                if let Some(r) = self.rpc(SB, "SubmitScore", &params, "boards") {
                    if t < self.best {
                        self.best = t;
                    }
                    if r["uploadFiles"] == true {
                        let g =
                            self.assets.ghosts[self.rng.below(self.assets.ghosts.len())].clone();
                        self.rpc(
                            SB,
                            "UploadFile",
                            &json!({"scoreId": r["scoreId"].clone(), "data": g}),
                            "ghosts",
                        );
                    }
                }
            }
            Act::GhostDown => {
                let Some(r) = self.rpc(SB, "GetRows", &self.rows(0, 50), "boards") else {
                    return;
                };
                let ids: Vec<i64> = r["rows"]
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .filter_map(|x| x["ghostFileId"].as_i64())
                            .filter(|i| *i > 0)
                            .collect()
                    })
                    .unwrap_or_default();
                if ids.is_empty() {
                    *self
                        .stats
                        .notes
                        .entry("ghost_down: no ghost on the board yet".into())
                        .or_default() += 1;
                    return;
                }
                let id = ids[self.rng.below(ids.len())];
                self.rpc(
                    SB,
                    "DownloadFile",
                    &json!({"id": id, "maxSize": 256_000}),
                    "ghosts",
                );
            }
            Act::StoreSearch => {
                let s = match self.rng.below(4) {
                    0 => json!({}),
                    1 => json!({"ModelId": CAR}),
                    2 => json!({"GamerTag": "Ld"}),
                    _ => json!({"ManualSearchKeywords": "load"}),
                };
                self.rpc(
                    SF,
                    "SearchLiveryFiles",
                    &json!({"searchParameters": s, "maxFiles": 20}),
                    "storefront",
                );
            }
            Act::StoreDownload => {
                let Some(r) = self.rpc(
                    SF,
                    "SearchLiveryFiles",
                    &json!({"searchParameters": {}, "maxFiles": 20}),
                    "storefront",
                ) else {
                    return;
                };
                let ids: Vec<i64> = r["searchResults"]
                    .as_array()
                    .map(|a| a.iter().filter_map(|f| f["Id"].as_i64()).collect())
                    .unwrap_or_default();
                if ids.is_empty() {
                    *self
                        .stats
                        .notes
                        .entry("store_download: nothing shared yet".into())
                        .or_default() += 1;
                    return;
                }
                let id = ids[self.rng.below(ids.len())];
                let Some(h) = self.rpc(
                    SF,
                    "GetFileHeavyWeightData",
                    &json!({"fileCount": 1, "fileIds": [id]}),
                    "storefront",
                ) else {
                    return;
                };
                if let Some(v) = h["fileData"][0]["VersionedContentId"].as_i64() {
                    self.rpc(
                        CV,
                        "RetrieveVersionedLiveryById",
                        &json!({"versionedLiveryId": v, "returnThumbnail": false}),
                        "storefront",
                    );
                }
            }
            Act::StoreShare => {
                if self.shares >= 150 {
                    return;
                }
                self.layer_seq += 1;
                let name = format!("load{}x{}", self.n, self.layer_seq);
                let layers = 1 + self.rng.below(6);
                let data = hex(&container(&design(layers)));
                self.rpc(
                    PROFILE,
                    "UpdateLivery",
                    &json!({"name": name, "carId": CAR, "numberOfLayers": layers, "data": data}),
                    "storefront",
                );
                let Some(c) = self.rpc(
                    CV,
                    "CreateVersionedLivery",
                    &json!({"name": name, "carId": CAR}),
                    "storefront",
                ) else {
                    return;
                };
                self.liveries += 1;
                let Some(id) = c["versionedLiveryId"].as_i64() else {
                    return;
                };
                let r = self.rpc(SL, "Create", &json!({"fileHeader": {"Title": name, "Description": "load", "Type": 2,
                    "KeywordOne": 0, "KeywordTwo": 0}, "liveryDescription": {"base": {"VersionedLiveryId": id}},
                    "previewData": self.assets.preview.clone()}), "storefront");
                if r.is_some() {
                    self.shares += 1;
                }
            }
            Act::Club => {
                if self.club.is_none() {
                    let pick = {
                        let c = self.shared.clubs.lock().unwrap();
                        if c.is_empty() {
                            None
                        } else {
                            Some(c[self.rng.below(c.len())])
                        }
                    };
                    if let Some(id) = pick
                        && self
                            .rpc(CL, "RequestJoiningClub", &json!({"clubId": id}), "clubs")
                            .is_some()
                    {
                        self.club = Some(id);
                    }
                    return;
                }
                let id = self.club.unwrap_or(0);
                match self.rng.below(5) {
                    0 => {
                        self.rpc(CC, "GetClubDetails", &json!({"clubId": id}), "clubs");
                    }
                    1 => {
                        self.rpc(CL, "GetClubMembers", &json!({"clubId": id}), "clubs");
                    }
                    2 => {
                        self.rpc(CC, "GetRecommendedClubs", &json!({}), "clubs");
                    }
                    3 => {
                        self.rpc(CL, "GetClubStatus", &json!({}), "clubs");
                    }
                    _ => {
                        if self.leader {
                            let k = self.rng.below(1000);
                            self.rpc(
                                CL,
                                "CreateNoticeBoardNotification",
                                &json!({"noticeBoardMessage": format!("Meet at the festival {k}")}),
                                "clubs",
                            );
                        } else {
                            self.rpc(CC, "GetClubFullInfo", &json!({"clubId": id}), "clubs");
                        }
                    }
                }
            }
            Act::Inbox => {
                self.rpc(NO, "RetrieveForUser", &json!({"maxResults": 512}), "inbox");
            }
            Act::Drivatars => match self.rng.below(3) {
                0 => {
                    self.rpc(
                        DRIVATAR,
                        "GetDrivatarsForCache",
                        &json!({"numberOfDrivatars": 200}),
                        "drivatars",
                    );
                }
                1 => {
                    self.rpc(
                        DRIVATAR,
                        "GetDrivatarInformationForRace",
                        &json!({"bucketId": 17, "numberOfDrivatars": 16,
                    "skillSelection": 1, "cachedDrivatars": [], "cachedDrivatarsNewCars": []}),
                        "drivatars",
                    );
                }
                _ => {
                    self.rpc(
                        DRIVATAR,
                        "SaveDrivatarInformation",
                        &drivatar_model(),
                        "drivatars",
                    );
                }
            },
            Act::Sync => self.sync(),
        }
    }

    fn run(&mut self, deadline: Instant, rate: f64) -> Result<(), String> {
        self.login()?;
        self.startup();
        let total: f64 = MODEL.iter().map(|(_, r)| r).sum::<f64>() * rate;
        let mean_gap = 60.0 / total;
        let mut next_hb = Instant::now() + Duration::from_millis(self.next_poll_ms);
        let mut next_act = Instant::now() + Duration::from_secs_f64(self.rng.exp(mean_gap));
        loop {
            let now = Instant::now();
            if now >= deadline {
                break;
            }
            if now >= next_hb {
                self.heartbeat_state("heartbeat");
                next_hb = Instant::now() + Duration::from_millis(self.next_poll_ms);
            }
            if now >= next_act {
                let mut x = self.rng.f() * MODEL.iter().map(|(_, r)| r).sum::<f64>();
                let mut pick = MODEL[0].0;
                for (a, r) in MODEL {
                    if x < *r {
                        pick = *a;
                        break;
                    }
                    x -= r;
                }
                self.act(pick);
                next_act = Instant::now() + Duration::from_secs_f64(self.rng.exp(mean_gap));
            }
            let wake = next_hb.min(next_act).min(deadline);
            std::thread::sleep(wake.saturating_duration_since(Instant::now()));
        }
        // The game ends its session on exit.
        let path = format!("/seat/v1/sessions/{}", self.session_id);
        let auth = format!("Bearer {}", self.key);
        self.http(
            "setup",
            "DELETE",
            &path,
            &[("x-fi-game", "fh2"), ("authorization", &auth)],
            None,
        );
        Ok(())
    }
}

fn drivatar_model() -> Json {
    let base = |t: f64| {
        json!({"timeRatioMean": 1.03, "timeRatioVariance": 0.0, "timeRatioTime": t,
               "cornerCuttingMean": 0.0, "cornerCuttingTime": 0.0, "goingWideMean": 0.0,
               "goingWideTime": 0.0, "goingOffMean": 0.0, "goingOffTime": 0.0})
    };
    json!({
        "info": {"base": base(14.0), "sideswipeMean": 0.2, "sideswipeTime": 14.0, "lastUpdateTime": 95.0,
                 "lineSelectorCar": 1.0, "lineSelectorOffLine": 1.0, "racingLineOffsetMean": 0.4},
        "curveTypes": [{"base": base(3.0), "curveTypeId": 2}],
        "segmentInformation": (0..2).map(|i| json!({"base": base(7.0), "localSegmentId": i, "trackId": 31})).collect::<Vec<_>>(),
    })
}

// ---------------------------------------------------------------- admin, sizes, report

fn admin(
    http: &Http,
    token: &str,
    method: &str,
    path: &str,
    body: Option<Json>,
) -> Result<Json, String> {
    let auth = format!("Bearer {token}");
    let h = [
        ("authorization", auth.as_str()),
        ("content-type", "application/json"),
    ];
    let r = http.call(method, path, &h, body.map(|b| b.to_string().into_bytes()))?;
    if !(200..300).contains(&r.status) {
        return Err(format!("{method} {path}: HTTP {}", r.status));
    }
    Ok(serde_json::from_slice(&r.body).unwrap_or(Json::Null))
}

fn walk(dir: &Path, base: &Path, out: &mut Vec<(String, u64)>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd.flatten() {
        let p = e.path();
        let Ok(m) = e.metadata() else { continue };
        if m.is_dir() {
            walk(&p, base, out);
        } else {
            out.push((
                p.strip_prefix(base).unwrap_or(&p).display().to_string(),
                m.len(),
            ));
        }
    }
}

fn pct(v: &[u32], p: f64) -> f64 {
    if v.is_empty() {
        return 0.0;
    }
    let i = ((v.len() as f64 * p).ceil() as usize).clamp(1, v.len()) - 1;
    f64::from(v[i]) / 1000.0
}

/// The compare mode signs in as this player number (never one of the load's players: a new
/// session of a name takes the old one over).
const VISITOR: usize = 99;

/// A player signed in on `server`, without the start-up traffic.
fn visitor(server: &str, seed: u64, n: usize) -> Result<Player, String> {
    let mut p = Player {
        n,
        tag: format!("Ld{:03}x{:02}", seed % 1000, n),
        http: Http::new(server),
        rng: Rng(seed ^ 0x5eed),
        stats: Stats::default(),
        assets: Arc::new(Assets {
            ghosts: vec![String::new()],
            preview: String::new(),
        }),
        shared: Arc::new(Shared::default()),
        session_id: String::new(),
        key: String::new(),
        next_poll_ms: 20_000,
        event: 70,
        best: 0.0,
        club: None,
        leader: false,
        liveries: 0,
        shares: 0,
        layer_seq: 0,
    };
    p.login()?;
    Ok(p)
}

/// The route board and the three event boards of the load, as a player sees them.
fn boards_of(p: &mut Player) -> Vec<Json> {
    let mut out = vec![
        p.rpc(SB, "GetRows", &p.rows(0, 50), "boards")
            .unwrap_or(Json::Null),
    ];
    for ev in 70..=72 {
        let q = json!({"scoreboardType": 1, "scoreType": 1, "view": 0, "trackId": -1, "pivotId": ev,
            "isClubBoard": false, "startAt": 1, "maxResults": 50});
        out.push(p.rpc(SB, "GetRows", &q, "boards").unwrap_or(Json::Null));
    }
    out
}

/// `--compare URL`: the same player reads the boards on both servers; exit 0 when equal.
fn compare(o: &Opts, other: &str) -> ! {
    let mut a = visitor(&o.server, o.seed, VISITOR)
        .unwrap_or_else(|e| usage(&format!("compare, {}: {e}", o.server)));
    let mut b = visitor(other, o.seed, VISITOR)
        .unwrap_or_else(|e| usage(&format!("compare, {other}: {e}")));
    let (x, y) = (boards_of(&mut a), boards_of(&mut b));
    let rows: Vec<usize> = x
        .iter()
        .map(|j| j["rows"].as_array().map_or(0, Vec::len))
        .collect();
    let same = x == y && x.iter().all(|j| !j.is_null());
    println!(
        "boards (route 574, events 70-72) rows per board {rows:?} on {}; the other server's answers are {}",
        o.server,
        if same { "IDENTICAL" } else { "DIFFERENT" }
    );
    if !same {
        println!("first: {}\nsecond: {}", x[0], y[0]);
    }
    std::process::exit(i32::from(!same));
}

fn main() {
    let o = parse_opts();
    if let Some(d) = &o.gamedata {
        fi_gamedata::init(d.clone()).unwrap_or_else(|e| usage(&format!("--gamedata: {e}")));
    }
    if Schema::try_fh2().is_err() {
        usage("the FH2 schema needs the game data: pass --gamedata DIR or set FI_GAME_DATA_DIR");
    }
    if let Some(other) = o.compare.clone() {
        compare(&o, &other);
    }
    // Synthetic assets, built once.
    let ghosts = (0..6u8)
        .map(|s| {
            hex(&ghost_of(
                &section(&init_naming(INIT_LEN, TRACK, [CAR, CAR]), Some(4096)),
                &section(&data_stream(s, 2, 20), None),
            ))
        })
        .collect();
    let assets = Arc::new(Assets {
        ghosts,
        preview: hex(&rgba_png(816, 459, &[]).0),
    });
    let shared = Arc::new(Shared::default());

    // Capacity: raise it to the players, restore it after.
    let admin_http = Http::new(&o.server);
    let token = o.admin_token_file.as_ref().map(|p| {
        std::fs::read_to_string(p)
            .unwrap_or_else(|e| usage(&format!("--admin-token-file: {e}")))
            .trim()
            .to_owned()
    });
    let mut old_capacity = None;
    if let Some(t) = &token {
        let s =
            admin(&admin_http, t, "GET", "/admin/v1/settings", None).unwrap_or_else(|e| usage(&e));
        old_capacity = s["capacity"].as_u64();
        if old_capacity.is_some_and(|c| (c as usize) < o.players) {
            admin(
                &admin_http,
                t,
                "PATCH",
                "/admin/v1/settings",
                Some(json!({"capacity": o.players})),
            )
            .unwrap_or_else(|e| usage(&e));
            eprintln!("capacity {} -> {}", old_capacity.unwrap_or(0), o.players);
        } else {
            old_capacity = None;
        }
    }

    let t0 = Instant::now();
    let deadline = t0 + Duration::from_millis(o.ramp_ms * o.players as u64) + o.duration;
    eprintln!(
        "{} players, ramp {} ms apart, steady {} s, rate x{}",
        o.players,
        o.ramp_ms,
        o.duration.as_secs(),
        o.rate
    );
    let mut handles = Vec::new();
    for n in 0..o.players {
        let (server, assets, shared) = (o.server.clone(), assets.clone(), shared.clone());
        let (seed, rate, ramp) = (o.seed, o.rate, o.ramp_ms);
        handles.push(std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(ramp * n as u64));
            let mut rng = Rng(seed.wrapping_mul(0x1000_0000_01B3) ^ (n as u64 + 1));
            let best = 100.0 + rng.f() * 30.0;
            let mut p = Player {
                n,
                tag: format!("Ld{:03}x{:02}", seed % 1000, n),
                http: Http::new(&server),
                rng,
                stats: Stats::default(),
                assets,
                shared,
                session_id: String::new(),
                key: String::new(),
                next_poll_ms: 20_000,
                event: 70 + (n % 3) as i32,
                best,
                club: None,
                leader: false,
                liveries: 0,
                shares: 0,
                layer_seq: 0,
            };
            let r = p.run(deadline, rate);
            (p.stats, r.err())
        }));
    }
    let mut all = Stats::default();
    let mut failed = Vec::new();
    for (n, h) in handles.into_iter().enumerate() {
        match h.join() {
            Ok((s, e)) => {
                all.merge(s);
                if let Some(e) = e {
                    failed.push(format!("player {n}: {e}"));
                }
            }
            Err(_) => failed.push(format!("player {n}: thread panicked")),
        }
    }
    if let (Some(t), Some(c)) = (&token, old_capacity) {
        match admin(
            &admin_http,
            t,
            "PATCH",
            "/admin/v1/settings",
            Some(json!({"capacity": c})),
        ) {
            Ok(_) => eprintln!("capacity restored to {c}"),
            Err(e) => eprintln!("capacity NOT restored: {e}"),
        }
    }
    let elapsed = t0.elapsed();

    // ------------------------------------------------------------ report
    let mut r = String::new();
    let _ = writeln!(
        r,
        "fi-load: {} players, steady {} s (+ ramp {} ms each), rate x{}, seed {}, server {}",
        o.players,
        o.duration.as_secs(),
        o.ramp_ms,
        o.rate,
        o.seed,
        o.server
    );
    let _ = writeln!(r, "wall time {:.0} s\n", elapsed.as_secs_f64());
    let _ = writeln!(
        r,
        "| family | requests | p50 ms | p95 ms | p99 ms | max ms | non-2xx |\n| --- | ---: | ---: | ---: | ---: | ---: | ---: |"
    );
    let mut overall: Vec<u32> = Vec::new();
    let mut pass = true;
    for (fam, v) in &mut all.lat {
        v.sort_unstable();
        let bad: u64 = all
            .status
            .iter()
            .filter(|((f, s), _)| f == fam && !(200..300).contains(s))
            .map(|(_, c)| c)
            .sum();
        let p99 = pct(v, 0.99);
        let counts = *fam != "setup";
        if counts {
            overall.extend(v.iter());
            if p99 > P99_LIMIT_MS {
                pass = false;
            }
        }
        let _ = writeln!(
            r,
            "| {fam}{} | {} | {:.1} | {:.1} | {:.1} | {:.1} | {bad} |",
            if counts {
                ""
            } else {
                " (excluded: Argon2 sign-in)"
            },
            v.len(),
            pct(v, 0.5),
            pct(v, 0.95),
            p99,
            pct(v, 1.0)
        );
    }
    overall.sort_unstable();
    let op99 = pct(&overall, 0.99);
    if op99 > P99_LIMIT_MS {
        pass = false;
    }
    let _ = writeln!(
        r,
        "| **overall (without setup)** | {} | {:.1} | {:.1} | {:.1} | {:.1} | |",
        overall.len(),
        pct(&overall, 0.5),
        pct(&overall, 0.95),
        op99,
        pct(&overall, 1.0)
    );
    let _ = writeln!(
        r,
        "\nrequests/s over the wall time (ramp included): {:.1}",
        overall.len() as f64 / elapsed.as_secs_f64().max(1.0)
    );
    let _ = writeln!(r, "\nHTTP statuses (family status: count):");
    for ((f, s), c) in &all.status {
        let _ = writeln!(r, "  {f} {s}: {c}");
    }
    let five: u64 = all
        .status
        .iter()
        .filter(|((_, s), _)| *s >= 500)
        .map(|(_, c)| c)
        .sum();
    let _ = writeln!(r, "\nXls errors (game-level answers, method code: count):");
    for (k, c) in &all.xls {
        let _ = writeln!(r, "  {k}: {c}");
    }
    let _ = writeln!(
        r,
        "\ntransport errors: {}",
        all.transport.values().sum::<u64>()
    );
    for (k, c) in &all.transport {
        let _ = writeln!(r, "  {k}: {c}");
    }
    let _ = writeln!(r, "\nnotes:");
    for (k, c) in &all.notes {
        let _ = writeln!(r, "  {k}: {c}");
    }
    let _ = writeln!(
        r,
        "\nSQLITE_BUSY / 'database is locked' surfaced in answers: {} {:?}",
        all.busy, all.busy_samples
    );
    let _ = writeln!(
        r,
        "players that failed setup: {} {:?}",
        failed.len(),
        failed
    );
    if let Some(d) = &o.data_dir {
        let mut files = Vec::new();
        walk(d, d, &mut files);
        files.sort();
        let total: u64 = files.iter().map(|f| f.1).sum();
        let _ = writeln!(
            r,
            "\ndata folder {} ({} bytes in {} files):",
            d.display(),
            total,
            files.len()
        );
        for (p, s) in files.iter().filter(|(p, _)| !p.starts_with("keys/")) {
            let _ = writeln!(r, "  {p}: {s}");
        }
    }
    let fail = !pass || all.busy > 0 || five > 0 || !all.transport.is_empty() || !failed.is_empty();
    let _ = writeln!(r, "\nRESULT: {}", if fail { "FAIL" } else { "PASS" });
    print!("{r}");
    if let Some(p) = &o.report {
        let _ = std::fs::write(p, &r);
    }
    std::process::exit(i32::from(fail));
}
