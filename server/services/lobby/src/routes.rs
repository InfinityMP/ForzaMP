//! The VM's routes: the seat API (`/seat/v1`, `/privacy`, `/ping`; SEAT_API.md, in
//! [`seat`]) and the `/vm/v1` lobby routes (LOBBY_API.md §2-§8), one origin.
//!
//! Every request body is read here with its cap (16 KiB, the free-roam forward 256 KiB) and
//! parsed strictly. The client address is read once by [`client_address`], turned into its
//! ip_hash and dropped: no handler sees it. Every bearer route authenticates with a presence
//! token ([`App::me`]); the lobby routes take their game and device key from `X-Fi-Game` and
//! `X-Fi-Device-Key` (SEAT_API.md §10.2).

pub mod agent;
mod freeroam;
pub mod identity;
mod lobbies;
pub mod manage;
pub(crate) use freeroam::respond as freeroam_respond;
pub mod seat;

use crate::clock::Clock;
use crate::config::{Keys, Settings};
use crate::error::{ApiError, SeatError};
use crate::hub::{EndReason, Hub, LobbyRefusal, Presence, Who};
use axum::body::Body;
use axum::extract::{ConnectInfo, Path, Query, Request, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{any, delete, get, post, put};
use axum::{Extension, Json, Router};
use fi_protocol::ErrorCode;
use fi_protocol::lobby as lb;
use fi_protocol::registry::{self as reg, GAMES};
use fi_protocol::routes::{seat as seat_routes, vm};
use fi_protocol::seat::SeatCode;
use fi_registry::{Profile, Registry, VerifyRefusal, pin};
use serde::de::DeserializeOwned;
use serde_json::json;
use std::future::Future;
use std::net::{IpAddr, SocketAddr};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, RwLock};
use std::time::Duration;
use tokio::sync::Semaphore;

/// The longest wait for an Argon2 permit.
const ARGON_WAIT: Duration = Duration::from_secs(5);
/// The service's shared state.
#[derive(Clone)]
pub struct App(Arc<Inner>);

struct Inner {
    registry: Mutex<Registry>,
    hub: Mutex<Hub>,
    keys: Keys,
    settings: Settings,
    clock: Arc<dyn Clock>,
    argon: Semaphore,
    warned_loopback: AtomicBool,
    on_erase: OnceLock<ErasedHook>,
    /// The live `name` (ADMIN_API.md §4.7: `PATCH settings` changes it in place).
    name: RwLock<String>,
    /// The live privacy policy (ADMIN_API.md §4.6: `PUT`/`DELETE privacy` change it in place).
    privacy: RwLock<Arc<crate::seat::privacy::Policy>>,
    identity: Option<identity::Identity>,
}

/// What runs after a self delete erased a profile, with the profile's XUIDs: the game plane's
/// purge of their game rows (DESIGN.md §7.3; the registry row goes first, a crash in between is
/// finished by the purge at the next start).
pub type ErasedHook =
    Arc<dyn Fn(Vec<u64>) -> Pin<Box<dyn Future<Output = ()> + Send>> + Send + Sync>;

/// The caller's ip_hash (the address itself is gone by the time a handler runs).
#[derive(Clone, Debug)]
pub struct ClientHash(pub String);

/// How the request reached the node (`lobbyEndpoint`, SEAT_API.md §8): the port a `Host` without
/// one implies (443 when a trusted proxy says `X-Forwarded-Proto: https`, else 80) and the
/// connection's local address.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Reached {
    pub(crate) default_port: u16,
    pub(crate) local: Option<SocketAddr>,
}

/// The observed address, read only by the three routes that keep a UDP routing hint (create,
/// heartbeat, `seat/network`; REGISTRY_API.md §1's one exception). Never logged; `Debug` redacts.
#[derive(Clone, Copy)]
pub(crate) struct RoutingAddress(pub(crate) IpAddr);

impl std::fmt::Debug for RoutingAddress {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("RoutingAddress([REDACTED])")
    }
}

/// A presence that authenticated a request: its token (never logged), the hub's entry and the
/// profile re-read from the registry.
#[derive(Clone)]
pub(crate) struct Me {
    pub(crate) token: String,
    pub(crate) presence: Presence,
    pub(crate) profile: Profile,
}

/// A lobby route's caller: the presence, with the game and device key of SEAT_API.md §10.2.
#[derive(Clone)]
struct Caller {
    me: Me,
    key: String,
    game: String,
    device_key: String,
}

impl Caller {
    fn who(&self) -> Option<Who> {
        Who::of(&self.me.profile, &self.game, &self.device_key)
    }
}

/// `Authorization: Bearer <token>`.
pub(crate) fn bearer(headers: &HeaderMap) -> Option<&str> {
    headers
        .get(header::AUTHORIZATION)?
        .to_str()
        .ok()?
        .strip_prefix("Bearer ")
        .map(str::trim)
        .filter(|t| !t.is_empty())
}

impl App {
    /// A new service over `registry`, with a fresh boot id.
    pub fn new(
        mut registry: Registry,
        keys: Keys,
        settings: Settings,
        clock: Arc<dyn Clock>,
    ) -> Self {
        registry.set_extra_reserved(settings.extra_reserved.clone());
        let epoch = uuid::Uuid::new_v4().to_string();
        let name = RwLock::new(settings.name.clone());
        let privacy = RwLock::new(Arc::new(settings.privacy.clone()));
        let identity = settings.identity.as_ref().map(identity::Identity::new);
        let app = Self(Arc::new(Inner {
            registry: Mutex::new(registry),
            hub: Mutex::new({
                let mut hub = Hub::new(epoch);
                hub.set_capacity(settings.capacity);
                hub
            }),
            keys,
            settings,
            clock,
            argon: Semaphore::new(reg::ARGON2_PERMITS),
            warned_loopback: AtomicBool::new(false),
            on_erase: OnceLock::new(),
            name,
            privacy,
            identity,
        }));
        app.tick();
        app
    }

    /// Sets the hook a self delete runs after the erasure ([`ErasedHook`]); the first call wins.
    pub fn on_profile_erased(&self, hook: ErasedHook) {
        let _ = self.0.on_erase.set(hook);
    }

    /// Runs the erasure hook, when one is set, and waits for it.
    pub(crate) async fn profile_erased(&self, xuids: Vec<u64>) {
        if let Some(hook) = self.0.on_erase.get() {
            hook(xuids).await;
        }
    }

    /// The service's clock, Unix ms.
    pub fn now(&self) -> i64 {
        self.0.clock.now_ms()
    }

    /// The keys (the game plane's free-roam grants).
    pub(crate) fn keys(&self) -> &Keys {
        &self.0.keys
    }

    /// The registry (the owner's operations in tests; the routes lock it briefly).
    pub fn registry(&self) -> MutexGuard<'_, Registry> {
        self.0.registry.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub(crate) fn hub(&self) -> MutexGuard<'_, Hub> {
        self.0.hub.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// The boot id.
    pub fn epoch(&self) -> String {
        self.hub().epoch.clone()
    }

    /// The settings as the service started (`name` and `privacy` live: [`Self::name`],
    /// [`Self::privacy`]).
    pub fn settings(&self) -> &Settings {
        &self.0.settings
    }

    /// The live `name` (`status.name`).
    pub fn name(&self) -> String {
        self.0
            .name
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    /// The live privacy policy (`GET /privacy`, consent).
    pub fn privacy(&self) -> Arc<crate::seat::privacy::Policy> {
        self.0
            .privacy
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    /// Runs the deadlines due now (the background task calls it every second; every request
    /// too). The periodic sweeps are the server's tasks ([`Self::sweep_reports`],
    /// [`Self::sweep_sessions`], [`Self::purge_freeroam`]; `fi_node::tasks`).
    pub fn tick(&self) {
        let now = self.now();
        self.hub().tick(now);
    }

    /// Deletes the reports filed more than 90 days before `now` (SEAT_API.md §7); how many.
    pub fn sweep_reports(&self, now: i64) -> Result<usize, fi_registry::StoreError> {
        self.registry().report_sweep(now)
    }

    /// Deletes the game session keys past their sliding 24 h (SEAT_API.md v1.5 §10.4); how many.
    pub fn sweep_sessions(&self, now: i64) -> Result<usize, fi_registry::StoreError> {
        let ttl = i64::try_from(fi_protocol::seat::SESSION_KEY_TTL_MS).unwrap_or(i64::MAX);
        self.registry().session_sweep(now.saturating_sub(ttl))
    }

    /// Drops the dead free-roam documents and tickets (expired, or of a lobby that is gone);
    /// how many rows went.
    pub fn purge_freeroam(&self, now: i64) -> usize {
        self.hub().purge_freeroam(now)
    }

    /// Ends every presence and seat session of `key` and its lobby side (the owner's ban, reset
    /// and reset-pin in tests; a running service otherwise sees them at the name's next request).
    pub fn end_name(&self, key: &str, banned: bool) {
        let now = self.now();
        let why = if banned {
            EndReason::Banned
        } else {
            EndReason::SignOut
        };
        self.hub().end_name(key, why, now);
        if let Err(e) = self.registry().session_delete_name(key) {
            tracing::error!(error = %e, "game sessions of a name were not deleted");
        }
    }

    /// Opens or updates an Official Lobby (what the agent's routes will call).
    pub fn official_upsert(
        &self,
        id: &str,
        vm_id: &str,
        game: &str,
        activity: &str,
        max_players: u32,
    ) {
        let now = self.now();
        self.hub()
            .official_upsert(id, vm_id, game, activity, max_players, now);
    }

    /// Argon2 runs in the current hour, as the global verify cap counts them (diagnostics, tests).
    pub fn verify_runs(&self) -> u32 {
        let now = self.now();
        self.hub().buckets.reg_verify_global.count("*", now)
    }

    /// Live presences and open lobbies (diagnostics, tests).
    pub fn counts(&self) -> (usize, usize) {
        let h = self.hub();
        (h.session_count(), h.lobby_count())
    }

    /// Names playing (`status.seated`, the beholder announce).
    pub fn seated(&self) -> u32 {
        self.hub().seated_count()
    }

    /// The friends cursor (tests).
    pub fn cursor(&self) -> u64 {
        self.hub().cursor()
    }

    /// Refuses every Argon2 run from now on (503, nothing counted), as a node whose permits never
    /// come free would (diagnostics and tests of SEAT review I4).
    pub fn shut_argon(&self) {
        self.0.argon.close();
    }

    /// Keys the `poll` bucket remembers (diagnostics, tests of SEAT review I2).
    pub fn poll_keys(&self) -> usize {
        self.hub().buckets.poll.len()
    }

    /// An Argon2 permit within [`ARGON_WAIT`], else 503.
    async fn argon_permit(&self) -> Result<tokio::sync::SemaphorePermit<'_>, SeatError> {
        tokio::time::timeout(ARGON_WAIT, self.0.argon.acquire())
            .await
            .map_err(|_| SeatError::unavailable())?
            .map_err(|_| SeatError::unavailable())
    }

    /// Argon2 work off the request thread (the caller holds a permit).
    async fn hash_work<T: Send + 'static>(
        f: impl FnOnce() -> T + Send + 'static,
    ) -> Result<T, SeatError> {
        tokio::task::spawn_blocking(f)
            .await
            .map_err(|_| SeatError::unavailable())
    }

    /// A permit, then the work (registration's hash).
    pub(crate) async fn argon<T: Send + 'static>(
        &self,
        f: impl FnOnce() -> T + Send + 'static,
    ) -> Result<T, SeatError> {
        let _permit = self.argon_permit().await?;
        Self::hash_work(f).await
    }

    /// Gives back what [`reserve_attempt`] counted for an attempt whose PIN was never checked.
    fn unreserve(&self, attempt: Option<&fi_registry::Attempt>, ip: &str, at: i64) {
        {
            let mut hub = self.hub();
            let b = &mut hub.buckets;
            b.reg_verify_global.release("*", at);
            b.reg_fail_ip.release(ip, at);
            b.reg_fail_global.release("*", at);
        }
        if let Some(a) = attempt
            && let Err(e) = self.registry().verify_abort(a, ip)
        {
            tracing::error!(error = %e, "registry store failed");
        }
    }

    /// The grant ring's public halves, `kid:hex`, current first (CR-S135).
    pub fn grant_keys(&self) -> Vec<String> {
        self.0
            .keys
            .grant
            .public_keys()
            .into_iter()
            .map(|(kid, key)| format!("{kid}:{}", fi_auth::hex(&key)))
            .collect()
    }

    /// The presence behind the bearer token (SEAT_API.md §4.2): live, its profile still there,
    /// named, unbanned and with the PIN hash the presence was made with; else the presence ends
    /// and the answer is 401 `PRESENCE_NOT_FOUND`.
    pub(crate) fn me(&self, headers: &HeaderMap) -> Result<Me, SeatError> {
        let token = bearer(headers).ok_or_else(SeatError::presence)?.to_owned();
        let now = self.now();
        let presence = self
            .hub()
            .touch(&token, now)
            .ok_or_else(SeatError::presence)?;
        let (profile, hash) = {
            let r = self.registry();
            (r.profile(&presence.key)?, r.pin_hash(&presence.key)?)
        };
        match profile {
            Some(p) if p.banned => {
                self.hub().end_name(&presence.key, EndReason::Banned, now);
                Err(SeatError::presence())
            }
            Some(p) if !p.needs_name() && hash.as_deref() == Some(presence.pin_hash.as_str()) => {
                Ok(Me {
                    token,
                    presence,
                    profile: p,
                })
            }
            Some(_) => {
                // A new PIN (owner reset-pin): only this token was made with the old hash.
                self.hub().end_presence(&token, now);
                Err(SeatError::presence())
            }
            None => {
                self.hub().end_name(&presence.key, EndReason::SignOut, now);
                Err(SeatError::presence())
            }
        }
    }

    /// Whether `profile` accepted the current policy (SEAT_API.md §6.2). An Identity Provider gives
    /// no token without consent, so its players did.
    pub(crate) fn accepted(&self, profile: &Profile) -> bool {
        self.identity().is_some()
            || profile.privacy_version.as_deref() == Some(self.privacy().version.as_str())
    }

    /// 403 `PRIVACY_REQUIRED` until `profile` accepted the current policy (§6.3, always on).
    pub(crate) fn consent(&self, profile: &Profile) -> Result<(), SeatError> {
        if self.accepted(profile) {
            return Ok(());
        }
        Err(SeatError::new(
            SeatCode::PrivacyRequired,
            "accept this server's privacy policy first",
        )
        .version(&self.privacy().version))
    }

    /// [`Self::me`] and consent (friends, reports).
    pub(crate) fn member(&self, headers: &HeaderMap) -> Result<Me, SeatError> {
        let me = self.me(headers)?;
        self.consent(&me.profile)?;
        Ok(me)
    }

    /// A lobby route's caller (SEAT_API.md §10.2): the presence, then `X-Fi-Game` and
    /// `X-Fi-Device-Key`.
    fn lobby_caller(&self, headers: &HeaderMap) -> Result<Caller, ApiError> {
        let me = self.me(headers)?;
        let game = match headers.get(fi_protocol::headers::LOBBY_GAME) {
            None => GAMES[0].to_owned(),
            Some(v) => v
                .to_str()
                .ok()
                .map(str::trim)
                .filter(|g| GAMES.contains(g))
                .ok_or_else(|| ApiError::invalid("X-Fi-Game"))?
                .to_owned(),
        };
        let device_key = match headers.get(fi_protocol::headers::DEVICE_KEY) {
            None => String::new(),
            Some(v) => v
                .to_str()
                .ok()
                .map(str::trim)
                .filter(|k| {
                    fi_auth::b64::std_decode(k).is_some_and(|b| b.len() == reg::DEVICE_KEY_BYTES)
                })
                .ok_or_else(|| ApiError::invalid("X-Fi-Device-Key"))?
                .to_owned(),
        };
        Ok(Caller {
            key: me.presence.key.clone(),
            me,
            game,
            device_key,
        })
    }

    fn take(
        &self,
        pick: impl FnOnce(&mut crate::hub::Buckets) -> Result<(), u64>,
    ) -> Result<(), ApiError> {
        let mut hub = self.hub();
        pick(&mut hub.buckets).map_err(ApiError::rate_limited)
    }

    pub(crate) fn take_seat(
        &self,
        pick: impl FnOnce(&mut crate::hub::Buckets) -> Result<(), u64>,
    ) -> Result<(), SeatError> {
        let mut hub = self.hub();
        pick(&mut hub.buckets).map_err(SeatError::rate_limited)
    }

    /// The PIN gate of SEAT_API.md §9.2 for sign-in, seat session and (with `erasure`) self
    /// delete; answers the profile and its current stored hash.
    pub(crate) async fn check_pin(
        &self,
        name: &str,
        pin_text: &str,
        ip: &str,
        erasure: bool,
    ) -> Result<(Profile, pin::StoredPin), SeatError> {
        // The permit first (SEAT review I4): a busy node answers 503 before anything is counted,
        // so retries against a slow node never lock a pair.
        let permit = self.argon_permit().await?;
        let now = self.now();
        let attempt = reserve_attempt(self, name, ip, erasure, now)?;
        let peppers = self.0.keys.peppers.clone();
        let p = pin_text.to_owned();
        let Some(attempt) = attempt else {
            // The same Argon2 work as a wrong PIN (pin::verify_unknown), then 404.
            if let Err(e) = Self::hash_work(move || pin::verify_unknown(&peppers, &p)).await {
                self.unreserve(None, ip, now);
                return Err(e);
            }
            return Err(SeatError::new(
                SeatCode::ProfileNotFound,
                "no profile has this gamertag on this server",
            ));
        };
        let s = attempt.stored.clone();
        let ok = match Self::hash_work(move || pin::verify(&peppers, &p, &s)).await {
            Ok(ok) => ok,
            Err(e) => {
                self.unreserve(Some(&attempt), ip, now);
                return Err(e);
            }
        };
        if !ok {
            return Err(SeatError::new(SeatCode::PinWrong, "wrong PIN"));
        }
        let now2 = self.now();
        {
            // A correct PIN costs no cap (SEAT review I1): the Argon2 hour counts wrong PINs and
            // unknown names only, so valid accounts can never lock the node's sign-ins.
            let mut hub = self.hub();
            hub.buckets.reg_verify_global.release("*", now);
            hub.buckets.reg_fail_ip.release(ip, now);
            hub.buckets.reg_fail_global.release("*", now);
        }
        let profile = self.registry().verify_settle_ok(&attempt, ip, now2)?;
        let mut stored = attempt.stored.clone();
        if pin::needs_rehash(&self.0.keys.peppers, stored.pepper_id) {
            let peppers = self.0.keys.peppers.clone();
            let p = pin_text.to_owned();
            if let Ok(Ok(fresh)) = Self::hash_work(move || pin::hash(&peppers, &p)).await
                && self.registry().set_pin_if(&profile.key, &stored, &fresh)?
            {
                self.hub().rebind(&profile.key, &stored.phc, &fresh.phc);
                stored = fresh;
            }
        }
        drop(permit);
        Ok((profile, stored))
    }
}

/// The locked part of [`App::check_pin`]: caps, gate and reservation (no `.await` while locked).
/// Registry, then hub: the per-IP fail cap, the global verify cap, the gate and the reservation
/// all happen under the registry's lock, which every other verify waits for (B1 security review
/// #1, #3). Per-IP first: its refusal counts nothing global. Every lock is 429 (§9.2).
fn reserve_attempt(
    app: &App,
    name: &str,
    ip: &str,
    erasure: bool,
    now: i64,
) -> Result<Option<fi_registry::Attempt>, SeatError> {
    let mut registry = app.registry();
    let global = {
        let mut hub = app.hub();
        let b = &mut hub.buckets;
        if let Some(wait) = b.reg_fail_ip.exceeded(ip, now) {
            return Err(SeatError::rate_limited(wait));
        }
        if let Some(wait) = b.reg_verify_global.exceeded("*", now) {
            return Err(SeatError::rate_limited(wait));
        }
        b.reg_fail_global.exceeded("*", now)
    };
    let begun = if erasure {
        registry.verify_begin_erasure(name, ip, global, now)
    } else {
        registry.verify_begin(name, ip, global, now)
    };
    let attempt = match begun {
        Ok(a) => Some(a),
        // A nameless import is found by no seat route (SEAT_API.md §2.3).
        Err(VerifyRefusal::Unknown | VerifyRefusal::NameRequired) => None,
        Err(VerifyRefusal::Banned) => {
            return Err(SeatError::new(SeatCode::Banned, "banned from this server"));
        }
        Err(VerifyRefusal::Locked {
            retry_after_secs, ..
        }) => return Err(SeatError::rate_limited(retry_after_secs)),
        Err(VerifyRefusal::Store(e)) => return Err(e.into()),
    };
    // Every attempt that reaches Argon2 (a known name or the equal work of an unknown one) counts
    // now as a wrong PIN: one global verify and the per-IP and global fail caps, all three
    // released on a correct PIN (SEAT review I1) or when the hash never ran (I4).
    {
        let mut hub = app.hub();
        let b = &mut hub.buckets;
        b.reg_verify_global.hit("*", now);
        b.reg_fail_ip.hit(ip, now);
        b.reg_fail_global.hit("*", now);
    }
    Ok(attempt)
}

/// The router over `app` (no TLS: the VM's proxy terminates it).
pub fn router(app: App) -> Router {
    let api = Router::new()
        .route(seat_routes::PING, get(seat::ping))
        .route(seat_routes::PRIVACY, get(seat::privacy_text))
        .route(seat_routes::PRIVACY_ANSWER, put(seat::privacy_answer))
        .route(seat_routes::STATUS, get(seat::status))
        .route(seat_routes::PROFILES, post(seat::register))
        .route(
            seat_routes::PROFILE,
            get(seat::lookup).delete(seat::self_delete),
        )
        .route(
            seat_routes::PRESENCE,
            post(seat::sign_in).delete(seat::sign_out),
        )
        .route(
            seat_routes::FRIENDS,
            get(seat::friends).post(seat::friend_add),
        )
        .route(seat_routes::FRIEND, delete(seat::friend_remove))
        .route(seat_routes::FRIEND_ACCEPT, post(seat::friend_accept))
        .route(
            seat_routes::LOBBY,
            get(seat::lobby)
                .patch(lobbies::patch)
                .delete(lobbies::leave),
        )
        .route(
            seat_routes::LOBBIES,
            get(lobbies::list).post(lobbies::create),
        )
        .route(seat_routes::LOBBY_PIN, post(lobbies::join_pin))
        .route(seat_routes::LOBBY_JOIN, post(lobbies::join))
        .route(seat_routes::LOBBY_PLAYER, delete(lobbies::kick))
        .route(seat_routes::LOBBY_REQUEST, post(lobbies::answer))
        .route(
            seat_routes::INVITES,
            get(lobbies::inbox).post(lobbies::send),
        )
        .route(seat_routes::INVITE_ACCEPT, post(lobbies::accept))
        .route(seat_routes::INVITE_DECLINE, post(lobbies::decline))
        .route(
            seat_routes::REPORTS,
            get(seat::report_get)
                .post(seat::report_file)
                .delete(seat::report_withdraw),
        )
        .route(seat_routes::SESSIONS, post(seat::session_create))
        .route(
            seat_routes::SESSION,
            get(seat::session_poll).delete(seat::session_end),
        )
        .route(seat_routes::SESSION_ACTIVITY, put(seat::session_activity))
        .route(seat_routes::SESSION_IDENTITY, put(seat::session_identity))
        .route(vm::EVENTS, get(events))
        .route(vm::LOBBIES, post(lobby_create))
        .route(vm::LOBBY_REQUESTS_BY_CODE, post(request_by_code))
        .route(
            vm::LOBBY,
            get(lobby_get).put(lobby_heartbeat).delete(lobby_delete),
        )
        .route(vm::LOBBY_CODE, post(lobby_code))
        .route(vm::LOBBY_REQUESTS, post(request_by_id))
        .route(vm::LOBBY_MEMBERS, get(lobby_members))
        .route(vm::LOBBY_MEMBER, delete(lobby_kick))
        .route(
            vm::REQUEST,
            get(request_get)
                .delete(request_withdraw)
                .post(request_decide),
        )
        .route(vm::SEAT, get(seat_get).delete(seat_leave))
        .route(vm::SEAT_RENEW, post(seat_renew))
        .route(vm::SEAT_NETWORK, post(seat_network))
        .route(vm::PUNCHES, get(punches))
        .route(vm::LOBBY_GAME_SESSIONS, post(lobby_game_session))
        .route(vm::OFFICIAL, get(officials))
        .route(vm::OFFICIAL_JOIN, post(official_join))
        .route(vm::AGENT_HELLO, get(agent::hello))
        .route(vm::AGENT_LOBBY, put(agent::open).delete(agent::close))
        .route(vm::AGENT_LOBBY_ANNOUNCE, post(agent::announce))
        .route(vm::AGENT_LOBBY_MODERATION, post(agent::moderate))
        .route(vm::AGENT_LOBBY_GAME_SESSIONS, post(agent::game_session))
        // OD-254 M1 (SERVER.md §8a "M1"): the engine's agent child signs its calls on the paths
        // it already speaks (WORLDS_OFFICIAL.md §3-§4, `/mm/v1/official/*`); the same handlers
        // and the same pinned-key check answer them. Removed with the agent role in M3.
        .route(fi_protocol::routes::mm::OFFICIAL_HELLO, get(agent::hello))
        .route(
            fi_protocol::routes::mm::OFFICIAL_WORLD,
            put(agent::open).delete(agent::close),
        )
        .route(
            fi_protocol::routes::mm::OFFICIAL_WORLD_ANNOUNCE,
            post(agent::announce),
        )
        .route(
            fi_protocol::routes::mm::OFFICIAL_WORLD_MODERATION,
            post(agent::moderate),
        )
        .route(
            fi_protocol::routes::mm::OFFICIAL_WORLD_GAME_SESSIONS,
            post(agent::game_session),
        )
        .route(vm::FREEROAM, any(freeroam))
        .route(vm::KEYS, get(grant_keys))
        .layer(middleware::from_fn_with_state(app.clone(), client_address))
        .with_state(app);
    Router::new()
        .merge(fi_runtime::http::health_router(|| async { Ok(()) }))
        .merge(api)
        .layer(middleware::from_fn(fi_runtime::http::request_context))
}

/// Middleware: the client address ([`crate::config::client_ip`]: the TCP peer, or under
/// `FI_LOBBY_CLIENT_ADDRESS=cf|forwarded` and from a trusted proxy its header) becomes its ip_hash;
/// the address is dropped here. Also runs the deadlines due before the request.
async fn client_address(State(app): State<App>, mut request: Request, next: Next) -> Response {
    let Some(peer) = request
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|c| c.0.ip().to_canonical())
    else {
        return ApiError::unavailable().into_response();
    };
    let settings = &app.0.settings;
    // B1 security review #14, SEAT review I3: a header is believed only from a trusted proxy.
    let ip = crate::config::client_ip(settings, peer, request.headers());
    let from_proxy = settings.client_address != crate::config::ClientAddress::Peer
        && settings.trusted_proxies.iter().any(|n| n.contains(peer));
    if settings.client_address == crate::config::ClientAddress::Peer
        && peer.is_loopback()
        && !app.0.warned_loopback.swap(true, Ordering::Relaxed)
    {
        tracing::warn!(
            "a loopback peer was served in peer mode: behind a local proxy or tunnel every player \
             shares one address (one ip_hash for limits and bans); see FI_LOBBY_CLIENT_ADDRESS"
        );
    }
    let https = from_proxy
        && request
            .headers()
            .get("x-forwarded-proto")
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| v.trim().eq_ignore_ascii_case("https"));
    let hash = fi_registry::ip_hash(&app.0.keys.ip_key, ip);
    request.extensions_mut().insert(ClientHash(hash));
    request.extensions_mut().insert(RoutingAddress(ip));
    let local = request
        .extensions()
        .get::<crate::serve::LocalAddr>()
        .map(|l| l.0);
    request.extensions_mut().insert(Reached {
        default_port: if https { 443 } else { 80 },
        local,
    });
    app.tick();
    next.run(request).await
}

/// A body read that failed: over its cap, or not in time ([`crate::serve::BODY_READ`]).
pub(crate) enum BodyFail {
    /// Over the cap.
    TooLarge,
    /// Not complete before the deadline.
    Slow,
}

/// The whole body up to `limit` bytes.
pub(crate) async fn collect(body: Body, limit: usize) -> Result<axum::body::Bytes, BodyFail> {
    axum::body::to_bytes(body, limit).await.map_err(|e| {
        if crate::serve::is_body_timeout(&e) {
            BodyFail::Slow
        } else {
            BodyFail::TooLarge
        }
    })
}

impl From<BodyFail> for ApiError {
    fn from(f: BodyFail) -> Self {
        match f {
            BodyFail::TooLarge => ApiError::new(ErrorCode::RequestTooLarge),
            BodyFail::Slow => ApiError::invalid("body"),
        }
    }
}

impl From<BodyFail> for SeatError {
    fn from(f: BodyFail) -> Self {
        match f {
            BodyFail::TooLarge => SeatError::new(SeatCode::TooLarge, "the request is too large"),
            BodyFail::Slow => {
                let mut e = SeatError::new(
                    SeatCode::RequestInvalid,
                    "the request body did not arrive in time",
                );
                e.status = Some(400);
                e
            }
        }
    }
}

fn field_of(e: &serde_json::Error) -> String {
    let text = e.to_string();
    for marker in ["unknown field `", "missing field `"] {
        if let Some(rest) = text.split(marker).nth(1)
            && let Some(name) = rest.split('`').next()
        {
            return name.to_owned();
        }
    }
    "body".to_owned()
}

async fn read_json<T: DeserializeOwned>(body: Body, limit: usize) -> Result<T, ApiError> {
    let bytes = collect(body, limit).await?;
    serde_json::from_slice(&bytes).map_err(|e| ApiError::invalid(&field_of(&e)))
}

async fn read_empty(body: Body) -> Result<(), ApiError> {
    let bytes = collect(body, reg::BODY_MAX_BYTES).await?;
    let trimmed: Vec<u8> = bytes
        .iter()
        .copied()
        .filter(|b| !b.is_ascii_whitespace())
        .collect();
    if trimmed.is_empty() || trimmed == b"{}" {
        Ok(())
    } else {
        Err(ApiError::invalid("body"))
    }
}

fn refuse(r: LobbyRefusal) -> ApiError {
    use ErrorCode as C;
    match r {
        LobbyRefusal::NotFound => ApiError::new(C::LobbyNotFound),
        LobbyRefusal::NotHost => ApiError::new(C::LobbyNotHost),
        LobbyRefusal::AlreadyHosting => ApiError::new(C::LobbyAlreadyHosting),
        LobbyRefusal::OwnLobby => ApiError::new(C::LobbyOwnLobby),
        LobbyRefusal::Barred => ApiError::new(C::LobbyBarred),
        LobbyRefusal::NotFriend => ApiError::new(C::LobbyNotFriend),
        LobbyRefusal::Full => ApiError::new(C::LobbyFull),
        LobbyRefusal::RequestOpen => ApiError::new(C::LobbyRequestOpen),
        LobbyRefusal::RequestExpired => ApiError::new(C::LobbyRequestExpired),
        LobbyRefusal::CodeInvalid => ApiError::new(C::LobbyCodeInvalid),
        LobbyRefusal::RateLimited(s) => ApiError::rate_limited(s),
        LobbyRefusal::MaxWorlds => {
            ApiError::new(C::LobbyFull).details(json!({ "reason": "max_worlds" }))
        }
        LobbyRefusal::WorldMismatch(f) => {
            ApiError::new(C::LobbyWorldMismatch).details(json!({ "field": f }))
        }
        LobbyRefusal::Invalid(f) => ApiError::invalid(f),
        LobbyRefusal::Internal => ApiError::internal(),
    }
}

fn private_json<T: serde::Serialize>(status: StatusCode, body: &T) -> Response {
    let mut r = (status, Json(body)).into_response();
    r.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, no-store"),
    );
    r
}

// ---- lobby events (`/vm/v1/events`) ------------------------------------------------------------

#[derive(serde::Deserialize)]
struct EventsQuery {
    epoch: Option<String>,
    after: Option<u64>,
}

async fn events(
    State(app): State<App>,
    headers: HeaderMap,
    Query(q): Query<EventsQuery>,
) -> Result<Response, ApiError> {
    let c = app.lobby_caller(&headers)?;
    let token = c.me.token.clone();
    let wait = Duration::from_secs(reg::EVENTS_WAIT_SECS);
    let (generation, notify) = {
        let mut hub = app.hub();
        let page = hub.page(&c.key, q.epoch.as_deref(), q.after);
        if page.resync || !page.events.is_empty() {
            return Ok(private_json(StatusCode::OK, &page));
        }
        let generation = hub.begin_events_poll(&token);
        (generation, hub.notifier(&c.key))
    };
    let deadline = tokio::time::Instant::now() + wait;
    loop {
        let notified = notify.notified();
        tokio::pin!(notified);
        notified.as_mut().enable();
        {
            let mut hub = app.hub();
            let page = hub.page(&c.key, q.epoch.as_deref(), q.after);
            let ended = !hub.presence_live(&token);
            if !ended && !hub.events_poll_current(&token, generation) {
                let empty = reg::EventPage {
                    epoch: page.epoch,
                    events: Vec::new(),
                    next: q.after.unwrap_or(0),
                    resync: false,
                };
                return Ok(private_json(StatusCode::OK, &empty));
            }
            if ended || page.resync || !page.events.is_empty() {
                return Ok(private_json(StatusCode::OK, &page));
            }
            // The long-poll keeps its presence alive (SEAT_API.md §4.2).
            let now = app.now();
            let _ = hub.touch(&token, now);
        }
        if tokio::time::timeout_at(deadline, notified).await.is_err() {
            let page = app.hub().page(&c.key, q.epoch.as_deref(), q.after);
            return Ok(private_json(StatusCode::OK, &page));
        }
    }
}

// ---- lobbies ----------------------------------------------------------------------------------

fn host_bucket(app: &App, c: &Caller) -> Result<(), ApiError> {
    let now = app.now();
    app.take(|b| b.lobby_host.take(&c.key, now))
}

fn check_create(body: &lb::LobbyCreate, game: &str) -> Result<(), ApiError> {
    let id_ok = uuid::Uuid::parse_str(&body.lobby_id)
        .is_ok_and(|u| u.get_version_num() == 4 && u.hyphenated().to_string() == body.lobby_id);
    if !id_ok {
        return Err(ApiError::invalid("lobbyId"));
    }
    if !(lb::SEATS_MIN..=fi_domain::GameRules::of(game).max_players).contains(&body.seats) {
        return Err(ApiError::invalid("seats"));
    }
    if body
        .name
        .as_ref()
        .is_some_and(|n| !(1..=48).contains(&n.chars().count()) || n.chars().any(char::is_control))
    {
        return Err(ApiError::invalid("name"));
    }
    if body.endpoint.port == 0 {
        return Err(ApiError::invalid("endpoint"));
    }
    if body
        .transport
        .as_deref()
        .is_some_and(|t| !matches!(t, "relay" | "direct"))
    {
        return Err(ApiError::invalid("transport"));
    }
    if body.mods.as_ref().is_some_and(|m| m.len() > 100) {
        return Err(ApiError::invalid("mods"));
    }
    if body
        .nat
        .as_deref()
        .is_some_and(|n| !matches!(n, "open" | "restricted" | "symmetric"))
    {
        return Err(ApiError::invalid("nat"));
    }
    if body
        .relays
        .as_ref()
        .is_some_and(|m| !crate::relays::latencies_ok(m))
    {
        return Err(ApiError::invalid("relays"));
    }
    Ok(())
}

/// A hosted lobby's network at create (LOBBY_API.md §5): its relay, whether it is relay-born,
/// and the host's routing tuple from this request.
fn create_net(
    app: &App,
    body: &lb::LobbyCreate,
    observed: IpAddr,
) -> Result<crate::hub::Net, ApiError> {
    let host = crate::network::tuple(observed, &body.endpoint).map_err(ApiError::invalid)?;
    let relay = crate::relays::choose(&app.0.settings.relays, body.relays.as_ref());
    Ok(crate::hub::Net {
        relay: relay.map(crate::relays::Relay::claim),
        relay_born: body.transport.as_deref() == Some("relay")
            || body.nat.as_deref() == Some("symmetric"),
        host: Some(host),
    })
}

async fn lobby_create(
    State(app): State<App>,
    Extension(RoutingAddress(observed)): Extension<RoutingAddress>,
    headers: HeaderMap,
    body: Body,
) -> Result<Response, ApiError> {
    let c = app.lobby_caller(&headers)?;
    app.consent(&c.me.profile)?;
    let body: lb::LobbyCreate = read_json(body, reg::BODY_MAX_BYTES).await?;
    check_create(&body, &c.game)?;
    let net = create_net(&app, &body, observed)?;
    host_bucket(&app, &c)?;
    let who = c.who().ok_or_else(ApiError::internal)?;
    let now = app.now();
    let (lobby, code) = app
        .hub()
        .create_lobby(who, &c.game, body, net, now)
        .map_err(refuse)?;
    tracing::info!(name = %c.key, lobby = %lobby.lobby_id, "lobby opened");
    Ok(private_json(
        StatusCode::CREATED,
        &lb::HostedLobby { lobby, code },
    ))
}

async fn lobby_heartbeat(
    State(app): State<App>,
    Extension(RoutingAddress(observed)): Extension<RoutingAddress>,
    headers: HeaderMap,
    Path(id): Path<String>,
    body: Body,
) -> Result<Response, ApiError> {
    let c = app.lobby_caller(&headers)?;
    let hb: lb::LobbyHeartbeat = read_json(body, reg::BODY_MAX_BYTES).await?;
    // B1 security review #13: the heartbeat's fields get create's checks.
    if hb
        .name
        .as_ref()
        .is_some_and(|n| !(1..=48).contains(&n.chars().count()) || n.chars().any(char::is_control))
    {
        return Err(ApiError::invalid("name"));
    }
    if hb
        .activity
        .as_deref()
        .is_some_and(|a| !matches!(a, "freeroam" | "carmeet" | "roadtrip"))
    {
        return Err(ApiError::invalid("activity"));
    }
    if hb.endpoint.as_ref().is_some_and(|e| e.port == 0) {
        return Err(ApiError::invalid("endpoint"));
    }
    if hb.peers.len() > fi_domain::game::MAX_SEATS as usize * 2 {
        return Err(ApiError::invalid("peers"));
    }
    let now = app.now();
    app.take(|b| b.lobby_announce.take(&c.key, now))?;
    let answer = app
        .hub()
        .heartbeat(&id, &c.key, hb, Some(observed), &app.0.keys.grant, now)
        .map_err(refuse)?;
    Ok(private_json(StatusCode::OK, &answer))
}

async fn lobby_delete(
    State(app): State<App>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Response, ApiError> {
    let c = app.lobby_caller(&headers)?;
    host_bucket(&app, &c)?;
    let now = app.now();
    app.hub().delete_lobby(&id, &c.key, now).map_err(refuse)?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

async fn lobby_code(
    State(app): State<App>,
    headers: HeaderMap,
    Path(id): Path<String>,
    body: Body,
) -> Result<Response, ApiError> {
    let c = app.lobby_caller(&headers)?;
    read_empty(body).await?;
    host_bucket(&app, &c)?;
    let code = app.hub().replace_code(&id, &c.key).map_err(refuse)?;
    Ok(private_json(StatusCode::OK, &lb::LobbyCode { code }))
}

async fn lobby_get(
    State(app): State<App>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Response, ApiError> {
    let c = app.lobby_caller(&headers)?;
    let host = app.hub().host_of(&id, &c.game);
    let is_friend = match host {
        Some(h) => app.registry().are_friends(&c.key, &h)?,
        None => false,
    };
    let lobby = app
        .hub()
        .lobby_view(&id, &c.key, &c.game, is_friend)
        .map_err(refuse)?;
    Ok(private_json(StatusCode::OK, &lobby))
}

async fn request_by_id(
    State(app): State<App>,
    headers: HeaderMap,
    Path(id): Path<String>,
    body: Body,
) -> Result<Response, ApiError> {
    let c = app.lobby_caller(&headers)?;
    app.consent(&c.me.profile)?;
    read_empty(body).await?;
    let host = app.hub().host_of(&id, &c.game);
    let is_friend = match &host {
        Some(h) => app.registry().are_friends(&c.key, h)?,
        None => false,
    };
    let who = c.who().ok_or_else(ApiError::internal)?;
    let now = app.now();
    let state = app
        .hub()
        .request_join(&id, who, &c.game, false, is_friend, now)
        .map_err(refuse)?;
    Ok(private_json(StatusCode::ACCEPTED, &state))
}

async fn request_by_code(
    State(app): State<App>,
    Extension(ClientHash(ip)): Extension<ClientHash>,
    headers: HeaderMap,
    body: Body,
) -> Result<Response, ApiError> {
    let c = app.lobby_caller(&headers)?;
    app.consent(&c.me.profile)?;
    let j: lb::JoinByCode = read_json(body, reg::BODY_MAX_BYTES).await?;
    let now = app.now();
    let lobby = {
        let mut hub = app.hub();
        let b = &mut hub.buckets;
        let spent = b
            .code_global
            .exceeded("*", now)
            .or_else(|| b.code_name.exceeded(&c.key, now))
            .or_else(|| b.code_ip.exceeded(&ip, now))
            .or_else(|| b.code_day_name.exceeded(&c.key, now))
            .or_else(|| b.code_day_ip.exceeded(&ip, now));
        if let Some(wait) = spent {
            return Err(ApiError::rate_limited(wait));
        }
        let found = lb::normalize_code(&j.code).and_then(|code| hub.lobby_by_code(&c.game, &code));
        if found.is_none() {
            let b = &mut hub.buckets;
            b.code_global.hit("*", now);
            b.code_name.hit(&c.key, now);
            b.code_ip.hit(&ip, now);
            b.code_day_name.hit(&c.key, now);
            b.code_day_ip.hit(&ip, now);
            return Err(ApiError::new(ErrorCode::LobbyCodeInvalid));
        }
        found
    };
    let id = lobby.unwrap_or_default();
    let who = c.who().ok_or_else(ApiError::internal)?;
    let state = app
        .hub()
        .request_join(&id, who, &c.game, true, false, now)
        .map_err(refuse)?;
    Ok(private_json(StatusCode::ACCEPTED, &state))
}

async fn request_get(
    State(app): State<App>,
    headers: HeaderMap,
    Path(rid): Path<String>,
) -> Result<Response, ApiError> {
    let c = app.lobby_caller(&headers)?;
    let state = app.hub().request_state(&rid, &c.key).map_err(refuse)?;
    Ok(private_json(StatusCode::OK, &state))
}

async fn request_withdraw(
    State(app): State<App>,
    headers: HeaderMap,
    Path(rid): Path<String>,
) -> Result<Response, ApiError> {
    let c = app.lobby_caller(&headers)?;
    let now = app.now();
    app.hub().withdraw(&rid, &c.key, now);
    Ok(StatusCode::NO_CONTENT.into_response())
}

async fn request_decide(
    State(app): State<App>,
    headers: HeaderMap,
    Path(rid): Path<String>,
    body: Body,
) -> Result<Response, ApiError> {
    let c = app.lobby_caller(&headers)?;
    let d: lb::JoinDecision = read_json(body, reg::BODY_MAX_BYTES).await?;
    host_bucket(&app, &c)?;
    let now = app.now();
    app.hub()
        .decide(&rid, &c.key, d.accept, &app.0.keys.grant, now)
        .map_err(refuse)?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

async fn lobby_members(
    State(app): State<App>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Response, ApiError> {
    let c = app.lobby_caller(&headers)?;
    let now = app.now();
    app.take(|b| b.lobby_members.take(&c.key, now))?;
    let keys = app
        .hub()
        .member_keys_of(&id)
        .ok_or_else(|| refuse(LobbyRefusal::NotFound))?;
    let mut relations = std::collections::HashMap::new();
    {
        let registry = app.registry();
        for k in keys {
            let r = registry.relation(&c.key, &k)?;
            relations.insert(k, r.as_str());
        }
    }
    let relation = |k: &str| relations.get(k).copied().unwrap_or("none");
    let members = app
        .hub()
        .members(&id, &c.key, &relation, now)
        .map_err(refuse)?;
    Ok(private_json(StatusCode::OK, &members))
}

async fn lobby_kick(
    State(app): State<App>,
    headers: HeaderMap,
    Path((id, xuid)): Path<(String, String)>,
) -> Result<Response, ApiError> {
    let c = app.lobby_caller(&headers)?;
    host_bucket(&app, &c)?;
    let now = app.now();
    app.hub()
        .kick(&id, &c.key, &xuid, &app.0.keys.grant, now)
        .map_err(refuse)?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

async fn punches(State(app): State<App>, headers: HeaderMap) -> Result<Response, ApiError> {
    let c = app.lobby_caller(&headers)?;
    host_bucket(&app, &c)?;
    let now = app.now();
    let items = app
        .hub()
        .punches(&c.key, &app.0.keys.grant, now)
        .map_err(refuse)?;
    Ok(private_json(
        StatusCode::OK,
        &fi_protocol::matchmaking::Punches { items },
    ))
}

/// `POST /vm/v1/lobbies/{lobbyId}/game-sessions` (host; LOBBY_API.md §2 "Car meet sessions",
/// CR-S130): the free-roam session a car meet invite takes its joiners to.
async fn lobby_game_session(
    State(app): State<App>,
    headers: HeaderMap,
    Path(id): Path<String>,
    body: Body,
) -> Result<Response, ApiError> {
    use fi_protocol::matchmaking::{
        GAME_MODE_SESSION_MAX_MEMBERS, GameModeSession, GameModeSessionRequest,
    };
    let c = app.lobby_caller(&headers)?;
    let req: GameModeSessionRequest = read_json(body, reg::BODY_MAX_BYTES).await?;
    if req.kind != "freeroam" {
        return Err(ApiError::invalid("kind"));
    }
    let distinct = req
        .xuids
        .iter()
        .enumerate()
        .all(|(i, x)| !req.xuids[..i].contains(x));
    let decimal = req
        .xuids
        .iter()
        .all(|x| x.parse::<u64>().is_ok_and(|v| v > 0 && v.to_string() == *x));
    if !(1..=GAME_MODE_SESSION_MAX_MEMBERS).contains(&req.xuids.len()) || !distinct || !decimal {
        return Err(ApiError::invalid("xuids"));
    }
    host_bucket(&app, &c)?;
    let now = app.now();
    let key = app
        .hub()
        .host_game_session(&id, &c.key, &c.game, &req.xuids, now)
        .map_err(refuse)?;
    tracing::info!(name = %c.key, lobby = %id, members = req.xuids.len(), "car meet session");
    Ok(private_json(
        StatusCode::CREATED,
        &GameModeSession {
            kind: req.kind,
            scid: key.scid,
            template_name: key.template,
            name: key.name,
            members: req.xuids,
            world: None,
        },
    ))
}

// ---- seats ------------------------------------------------------------------------------------

fn seat_bucket(app: &App, c: &Caller) -> Result<i64, ApiError> {
    let now = app.now();
    app.take(|b| b.lobby_seat.take(&c.key, now))?;
    Ok(now)
}

async fn seat_get(State(app): State<App>, headers: HeaderMap) -> Result<Response, ApiError> {
    let c = app.lobby_caller(&headers)?;
    let now = seat_bucket(&app, &c)?;
    let answer = app.hub().seat_answer(&c.key, false, &app.0.keys.grant, now);
    Ok(private_json(StatusCode::OK, &answer))
}

async fn seat_renew(
    State(app): State<App>,
    headers: HeaderMap,
    body: Body,
) -> Result<Response, ApiError> {
    let c = app.lobby_caller(&headers)?;
    let bytes = collect(body, reg::BODY_MAX_BYTES).await?;
    let renew: lb::LobbySeatRenew = if bytes.iter().all(u8::is_ascii_whitespace) {
        lb::LobbySeatRenew::default()
    } else {
        serde_json::from_slice(&bytes).map_err(|e| ApiError::invalid(&field_of(&e)))?
    };
    let transport: Option<&'static str> = match renew.transport.as_deref() {
        None => None,
        Some("direct") => Some("direct"),
        Some("relay") => Some("relay"),
        Some(_) => return Err(ApiError::invalid("transport")),
    };
    let now = seat_bucket(&app, &c)?;
    if let Some(t) = transport
        && let Err(true) = app.hub().set_seat_transport(&c.key, t)
    {
        return Err(ApiError::new(ErrorCode::LobbyNoRelay));
    }
    let answer = app.hub().seat_answer(&c.key, true, &app.0.keys.grant, now);
    Ok(private_json(StatusCode::OK, &answer))
}

/// `POST /vm/v1/seat/network` (LOBBY_API.md §5 "Network hints"): the caller's routing hint for
/// its exact live grant; answers the host's candidates. Nothing about it is logged.
async fn seat_network(
    State(app): State<App>,
    Extension(RoutingAddress(observed)): Extension<RoutingAddress>,
    headers: HeaderMap,
    body: Body,
) -> Result<Response, ApiError> {
    let c = app.lobby_caller(&headers)?;
    let req: fi_protocol::matchmaking::SeatNetworkRequest =
        read_json(body, reg::BODY_MAX_BYTES).await?;
    let now = app.now();
    app.take(|b| b.lobby_network.take(&c.key, now))?;
    if uuid::Uuid::parse_str(&req.grant_id).is_err() {
        return Err(ApiError::invalid("grantId"));
    }
    if req.revision == 0 {
        return Err(ApiError::invalid("revision"));
    }
    let tuple = crate::network::tuple(observed, &req.endpoint).map_err(ApiError::invalid)?;
    let answer = app
        .hub()
        .seat_network(&c.key, &req, tuple, now)
        .map_err(|r| match r {
            crate::hub::NetworkRefusal::NotFound => ApiError::new(ErrorCode::LobbyNotFound),
            crate::hub::NetworkRefusal::Revision => ApiError::new(ErrorCode::LobbyNetworkRevision),
        })?;
    Ok(private_json(StatusCode::OK, &answer))
}

async fn seat_leave(State(app): State<App>, headers: HeaderMap) -> Result<Response, ApiError> {
    let c = app.lobby_caller(&headers)?;
    let now = seat_bucket(&app, &c)?;
    app.hub().leave(&c.key, now);
    Ok(StatusCode::NO_CONTENT.into_response())
}

// ---- Official Lobbies -------------------------------------------------------------------------

#[derive(serde::Deserialize)]
struct OfficialQuery {
    game: Option<String>,
}

async fn officials(
    State(app): State<App>,
    headers: HeaderMap,
    Query(q): Query<OfficialQuery>,
) -> Result<Response, ApiError> {
    let c = app.lobby_caller(&headers)?;
    let game = q.game.unwrap_or_else(|| c.game.clone());
    if !GAMES.contains(&game.as_str()) {
        return Err(ApiError::invalid("game"));
    }
    let now = app.now();
    app.take(|b| b.lobby_list.take(&c.key, now))?;
    let list = app.hub().officials(&game, now);
    Ok(private_json(StatusCode::OK, &list))
}

async fn official_join(
    State(app): State<App>,
    headers: HeaderMap,
    Path(id): Path<String>,
    body: Body,
) -> Result<Response, ApiError> {
    let c = app.lobby_caller(&headers)?;
    app.consent(&c.me.profile)?;
    read_empty(body).await?;
    let now = app.now();
    app.take(|b| b.lobby_request.take(&c.key, now))?;
    let who = c.who().ok_or_else(ApiError::internal)?;
    let grant = app
        .hub()
        .official_join(&id, who, &c.game, &app.0.keys.grant, now)
        .map_err(refuse)?;
    Ok(private_json(StatusCode::OK, &grant))
}

// ---- free-roam forward (LOBBY_API.md §8) -------------------------------------------------------

async fn freeroam(
    State(app): State<App>,
    Path((host, path)): Path<(String, String)>,
    request: Request,
) -> Result<Response, ApiError> {
    freeroam::forward(app, host, path, request).await
}

// ---- grant keys --------------------------------------------------------------------------------

/// `GET /vm/v1/keys` (LOBBY_API.md §5 "Grant verify keys", CR-S135): public, cacheable.
async fn grant_keys(State(app): State<App>) -> Response {
    let mut r = Json(reg::VmKeys {
        grant_keys: app.grant_keys(),
    })
    .into_response();
    r.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("public, max-age=300"),
    );
    r
}
