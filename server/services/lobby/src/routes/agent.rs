//! The Official Lobbies host's agent → VM routes (`/vm/v1/agent/*`, LOBBY_API.md §7 "The agent";
//! WORLDS_OFFICIAL.md §3-§4 byte for byte, ported from `fi-matchmaking`'s `official.rs`). No VM
//! session: an agent is authenticated only by its `FI-World-Agent` signature with a node key
//! pinned in `FI_LOBBY_AGENTS` (the closed trust pairing).
//!
//! Order: the body (at most [`MAX_AGENT_BODY`], else 413), the signature (every failure 401
//! `LOBBY.AGENT_UNAUTHORIZED`, one answer: no oracle), then the fields (400) and the hub. Logs
//! carry the `vmId` and ids, never the header, a key or a body. No bucket: an agent may announce
//! every 3 s per lobby (MATCHMAKING_API.md §2.9).

use super::{App, field_of, private_json, refuse};
use crate::error::ApiError;
use crate::hub::{AgentRef, AgentSettings};
use axum::extract::{Path, Request, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use ed25519_dalek::{Signature, VerifyingKey};
use fi_protocol::ErrorCode;
use fi_protocol::lobby::{self as lb, OfficialLobbySettings};
use fi_protocol::matchmaking::{
    GAME_MODE_SESSION_MAX_MEMBERS, GameModeSession, GameModeSessionRequest, GameModeSessionWorld,
    Heartbeat, Moderation, ModerationResult, OFFICIAL_ACTIVITY_KINDS,
    OFFICIAL_GAME_MODE_SESSION_KINDS, OfficialGrantKey, OfficialHello, WORLD_AGENT_HEADER,
    WORLD_AGENT_PREFIX, WORLD_AGENT_SKEW_SECS,
};
use fi_protocol::registry::GAMES;
use serde::de::DeserializeOwned;
use std::net::SocketAddr;

/// The largest agent body read (16 KiB).
pub const MAX_AGENT_BODY: usize = 16 * 1024;
/// At most this many hosts in `FI_LOBBY_AGENTS`.
pub const AGENTS_MAX: usize = 32;

/// An Official Lobbies host this VM trusts (`FI_LOBBY_AGENTS`, `FI_WORLDS`' shape).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentHost {
    /// `[a-z0-9-]{1,32}`, unique.
    pub vm_id: String,
    /// The node key (Ed25519 public key), unique.
    pub key: [u8; 32],
    /// The engine's public endpoint.
    pub endpoint: SocketAddr,
    /// The operator's name for it, 1-48 characters.
    pub name: String,
    /// Open lobbies at most (`FI_LOBBY_AGENTS` `maxWorlds`, 1-64); `None`: no lobby count limit
    /// (the ForzaMP server's default `max_lobbies = -1`, OD-254 M2): only player capacity limits.
    pub max_lobbies: Option<u32>,
    /// The region it serves.
    pub region: Option<String>,
    /// The player whose PC it is (`None`: a host the operator named).
    pub owner: Option<AgentOwner>,
}

/// The player a hosting PC belongs to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentOwner {
    /// The name key.
    pub name: String,
    /// The game of the player's session: the only one it runs.
    pub game: String,
}

impl AgentOwner {
    fn runs(&self, game: &str, activity: &str) -> bool {
        self.game == game && crate::hub::private_activity(game) == Some(activity)
    }
}

impl AgentHost {
    fn as_ref(&self) -> AgentRef<'_> {
        AgentRef {
            vm_id: &self.vm_id,
            max_lobbies: self.max_lobbies,
            endpoint: self.endpoint,
            owner: self.owner.as_ref().map(|o| o.name.as_str()),
        }
    }
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct AgentEntry {
    vm_id: String,
    public_key: String,
    endpoint: String,
    name: String,
    max_worlds: u32,
    #[serde(default)]
    region: Option<String>,
}

/// Parses `FI_LOBBY_AGENTS`: `[{vmId, publicKey, endpoint, name, maxWorlds, region?}]`, the
/// rules of matchmaking's `FI_WORLDS` (a bad value stops the service; the error never quotes it).
pub fn parse_agents(text: &str) -> Result<Vec<AgentHost>, crate::config::ConfigError> {
    let bad = |reason: &str| crate::config::ConfigError(format!("FI_LOBBY_AGENTS: {reason}"));
    let entries: Vec<AgentEntry> = serde_json::from_str(text)
        .map_err(|_| bad("a JSON array of {vmId, publicKey, endpoint, name, maxWorlds}"))?;
    if entries.len() > AGENTS_MAX {
        return Err(bad("at most 32 hosts"));
    }
    let mut out: Vec<AgentHost> = Vec::with_capacity(entries.len());
    for e in entries {
        if !fi_protocol::matchmaking::is_vm_id(&e.vm_id) {
            return Err(bad("vmId: [a-z0-9-]{1,32}"));
        }
        let key: [u8; 32] = fi_auth::b64::std_decode(&e.public_key)
            .filter(|_| e.public_key.len() == 44)
            .and_then(|k| k.try_into().ok())
            .ok_or_else(|| bad("publicKey: the standard base64 of 32 bytes"))?;
        if VerifyingKey::from_bytes(&key).is_err() {
            return Err(bad("publicKey: not an Ed25519 public key"));
        }
        if out.iter().any(|w| w.vm_id == e.vm_id) {
            return Err(bad("a vmId appears twice"));
        }
        if out.iter().any(|w| w.key == key) {
            return Err(bad("a publicKey appears twice"));
        }
        let endpoint = e
            .endpoint
            .parse::<SocketAddr>()
            .ok()
            .filter(|a| a.port() != 0 && !a.ip().is_unspecified())
            .ok_or_else(|| bad("endpoint: an IP literal and a port (ip:port, [ipv6]:port)"))?;
        let name = e.name.trim();
        if name.is_empty() || name.chars().count() > 48 || name.chars().any(char::is_control) {
            return Err(bad("name: 1 to 48 characters"));
        }
        if !(1..=64).contains(&e.max_worlds) {
            return Err(bad("maxWorlds: 1 to 64"));
        }
        if e.region
            .as_deref()
            .is_some_and(|r| !fi_protocol::matchmaking::is_vm_id(r))
        {
            return Err(bad("region: [a-z0-9-]{1,32}"));
        }
        out.push(AgentHost {
            vm_id: e.vm_id,
            key,
            endpoint,
            name: name.to_owned(),
            max_lobbies: Some(e.max_worlds),
            region: e.region,
            owner: None,
        });
    }
    Ok(out)
}

/// The signed message (WORLDS_OFFICIAL.md §4.1): `"fi-world-agent-v1\n" ‖ method ‖ "\n" ‖
/// path-and-query ‖ "\n" ‖ seconds ‖ "\n" ‖ hex(SHA-256(body))`, no trailing newline.
pub fn agent_message(method: &str, path_and_query: &str, secs: &str, body: &[u8]) -> Vec<u8> {
    let digest = fi_auth::sha256(body);
    let mut m = Vec::with_capacity(WORLD_AGENT_PREFIX.len() + path_and_query.len() + 96);
    m.extend_from_slice(WORLD_AGENT_PREFIX);
    m.extend_from_slice(method.as_bytes());
    m.push(b'\n');
    m.extend_from_slice(path_and_query.as_bytes());
    m.push(b'\n');
    m.extend_from_slice(secs.as_bytes());
    m.push(b'\n');
    for b in digest.iter() {
        m.extend_from_slice(format!("{b:02x}").as_bytes());
    }
    m
}

/// The host a header proves (`None`: refused). `header` is the `FI-World-Agent` value.
pub fn verify_agent<'w>(
    hosts: &'w [AgentHost],
    header: Option<&str>,
    method: &str,
    path_and_query: &str,
    body: &[u8],
    now: i64,
) -> Option<&'w AgentHost> {
    let mut fields = header?.split(' ');
    let (Some("v1"), Some(vm_id), Some(secs), Some(sig), None) = (
        fields.next(),
        fields.next(),
        fields.next(),
        fields.next(),
        fields.next(),
    ) else {
        return None;
    };
    let host = hosts.iter().find(|w| w.vm_id == vm_id)?;
    let at: i64 = secs.parse().ok()?;
    // The canonical decimal only (no sign, no leading zeros): the signed text is the header's.
    if at < 0 || at.to_string() != secs || (now - at).abs() > WORLD_AGENT_SKEW_SECS {
        return None;
    }
    if sig.len() != 88 {
        return None;
    }
    let sig: [u8; 64] = fi_auth::b64::std_decode(sig)?.try_into().ok()?;
    let key = VerifyingKey::from_bytes(&host.key).ok()?;
    key.verify_strict(
        &agent_message(method, path_and_query, secs, body),
        &Signature::from_bytes(&sig),
    )
    .ok()?;
    Some(host)
}

/// A verified agent call: its host and its body.
struct Call {
    host: AgentHost,
    body: Vec<u8>,
}

impl Call {
    fn parse<T: DeserializeOwned>(&self) -> Result<T, ApiError> {
        serde_json::from_slice(&self.body).map_err(|e| ApiError::invalid(&field_of(&e)))
    }
}

/// Reads the body (413 past [`MAX_AGENT_BODY`]) and verifies the signature (401 otherwise).
async fn agent(app: &App, request: Request) -> Result<Call, ApiError> {
    let (parts, body) = request.into_parts();
    let body = super::collect(body, MAX_AGENT_BODY).await?.to_vec();
    let header = parts
        .headers
        .get(WORLD_AGENT_HEADER)
        .and_then(|v| v.to_str().ok());
    let target = parts
        .uri
        .path_and_query()
        .map(|p| p.as_str())
        .unwrap_or(parts.uri.path());
    let now = app.now() / 1000;
    // a player's PC, registered under the player's game session (hub/hosting.rs)
    let player = match header.and_then(|h| h.split(' ').nth(1)) {
        Some(vm) if vm.starts_with("p-") => {
            let s = app.settings();
            let ip = s.agents.first().map_or(s.bind.ip(), |a| a.endpoint.ip());
            let relay = SocketAddr::new(ip, s.relay_port.unwrap_or(s.udp_port));
            app.hub().player_agent(vm, relay)
        }
        _ => None,
    };
    let hosts = player
        .as_ref()
        .map_or(app.0.settings.agents.as_slice(), std::slice::from_ref);
    match verify_agent(hosts, header, parts.method.as_str(), target, &body, now) {
        // signed calls only: nobody else can use up a PC's share
        Some(host)
            if host.owner.is_some() && !app.hub().player_agent_called(&host.vm_id, app.now()) =>
        {
            Err(ApiError::rate_limited(1))
        }
        Some(host) => Ok(Call {
            host: host.clone(),
            body,
        }),
        None => {
            tracing::warn!("agent call refused");
            Err(ApiError::new(ErrorCode::LobbyAgentUnauthorized))
        }
    }
}

fn lobby_id(id: &str) -> Result<(), ApiError> {
    uuid::Uuid::parse_str(id)
        .ok()
        .filter(|u| u.hyphenated().to_string() == id)
        .map(|_| ())
        .ok_or_else(|| ApiError::invalid("lobbyId"))
}

/// `GET /vm/v1/agent/hello`.
pub(super) async fn hello(State(app): State<App>, request: Request) -> Result<Response, ApiError> {
    let call = agent(&app, request).await?;
    tracing::info!(vm_id = %call.host.vm_id, "agent hello");
    let answer = OfficialHello {
        server_time_ms: app.now(),
        grant_verify_keys: app
            .0
            .keys
            .grant
            .public_keys()
            .into_iter()
            .map(|(kid, key)| OfficialGrantKey {
                kid,
                public_key: fi_auth::b64::std_encode(&key),
            })
            .collect(),
        activities: app
            .settings()
            .games
            .iter()
            .filter(|g| GAMES.contains(&g.as_str()))
            .filter_map(|g| {
                let rules = fi_domain::GameRules::of(g);
                let list: Vec<String> = OFFICIAL_ACTIVITY_KINDS
                    .iter()
                    .filter(|a| rules.official_activity(a))
                    .filter(|a| call.host.owner.as_ref().is_none_or(|o| o.runs(g, a)))
                    .map(|a| (*a).to_owned())
                    .collect();
                (!list.is_empty()).then(|| (g.clone(), list))
            })
            .collect(),
    };
    Ok(private_json(StatusCode::OK, &answer))
}

/// `PUT /vm/v1/agent/lobbies/{lobbyId}` (`OfficialLobbySettings`) → 201 opened / 200 changed
/// `LobbyAnnounced` (no code: an Official Lobby has none).
pub(super) async fn open(
    State(app): State<App>,
    Path(id): Path<String>,
    request: Request,
) -> Result<Response, ApiError> {
    let mm = request.uri().path().starts_with("/mm/v1/");
    let call = agent(&app, request).await?;
    lobby_id(&id)?;
    let s: OfficialLobbySettings = if mm {
        // The agent child's own body (WORLDS_OFFICIAL.md §3, OD-254 M1): a pool world is refused
        // (no pools).
        let w: fi_protocol::matchmaking::OfficialWorldSettings = call.parse()?;
        if w.pool {
            return Err(ApiError::invalid("pool"));
        }
        OfficialLobbySettings {
            game: w.game,
            activity: w.activity,
            max_players: w.max_players,
        }
    } else {
        call.parse()?
    };
    if !GAMES.contains(&s.game.as_str()) {
        return Err(ApiError::invalid("game"));
    }
    let rules = fi_domain::GameRules::of(&s.game);
    let activity = s.activity.unwrap_or_else(|| "freeroam".into());
    if !OFFICIAL_ACTIVITY_KINDS.contains(&activity.as_str()) || !rules.official_activity(&activity)
    {
        return Err(ApiError::invalid("activity"));
    }
    if call
        .host
        .owner
        .as_ref()
        .is_some_and(|o| !o.runs(&s.game, &activity))
    {
        return Err(ApiError::invalid("activity"));
    }
    let seats = u32::from(s.max_players);
    // A lobby's seats are its game's own (FH2 12, FM5 16; OD-254 M2 lobby limits).
    if !(lb::SEATS_MIN..=rules.max_players).contains(&seats) {
        return Err(ApiError::invalid("maxPlayers"));
    }
    let now = app.now();
    let settings = AgentSettings {
        game: s.game,
        activity,
        seats,
    };
    let (answer, opened) = app
        .hub()
        .agent_put(&call.host.as_ref(), &id, settings, &app.0.keys.grant, now)
        .map_err(refuse)?;
    tracing::info!(vm_id = %call.host.vm_id, lobby = %id, opened, "official lobby put");
    let status = if opened {
        StatusCode::CREATED
    } else {
        StatusCode::OK
    };
    Ok(private_json(status, &answer))
}

/// `POST /vm/v1/agent/lobbies/{lobbyId}/announce` (`Heartbeat`; `endpoint`, `activity`,
/// `hostAway` and `leader` ignored) → 200 `LobbyAnnounced` with the joiners' own grants.
pub(super) async fn announce(
    State(app): State<App>,
    Path(id): Path<String>,
    request: Request,
) -> Result<Response, ApiError> {
    let call = agent(&app, request).await?;
    lobby_id(&id)?;
    let h: Heartbeat = call.parse()?;
    if h.peers.len() > fi_domain::game::MAX_SEATS as usize
        || h.peers
            .iter()
            .any(|x| x.is_empty() || !x.bytes().all(|b| b.is_ascii_digit()))
    {
        return Err(ApiError::invalid("peers"));
    }
    let now = app.now();
    let answer = app
        .hub()
        .agent_announce(&call.host.as_ref(), &id, &h, &app.0.keys.grant, now)
        .map_err(refuse)?;
    // every second or two per lobby: too many for the log of a running server
    tracing::debug!(vm_id = %call.host.vm_id, lobby = %id, players = answer.lobby.players,
        punch_count = answer.punches.len(), "official lobby announced");
    Ok(private_json(StatusCode::OK, &answer))
}

/// `DELETE /vm/v1/agent/lobbies/{lobbyId}` → 204 (idempotent).
pub(super) async fn close(
    State(app): State<App>,
    Path(id): Path<String>,
    request: Request,
) -> Result<Response, ApiError> {
    let call = agent(&app, request).await?;
    lobby_id(&id)?;
    let now = app.now();
    app.hub()
        .agent_close(&call.host.as_ref(), &id, now)
        .map_err(refuse)?;
    tracing::info!(vm_id = %call.host.vm_id, lobby = %id, "official lobby closed");
    Ok(StatusCode::NO_CONTENT.into_response())
}

/// `POST /vm/v1/agent/lobbies/{lobbyId}/moderation` `{action: "kick", xuid}` → 200
/// `ModerationResult`.
pub(super) async fn moderate(
    State(app): State<App>,
    Path(id): Path<String>,
    request: Request,
) -> Result<Response, ApiError> {
    let call = agent(&app, request).await?;
    lobby_id(&id)?;
    let m: Moderation = call.parse()?;
    if m.action != "kick" || m.until.is_some() || m.reason.is_some() {
        return Err(ApiError::invalid("action"));
    }
    if m.xuid.is_empty() || !m.xuid.bytes().all(|b| b.is_ascii_digit()) {
        return Err(ApiError::invalid("xuid"));
    }
    let now = app.now();
    app.hub()
        .agent_kick(&call.host.as_ref(), &id, &m.xuid, &app.0.keys.grant, now)
        .map_err(refuse)?;
    tracing::info!(vm_id = %call.host.vm_id, lobby = %id, "official lobby kick");
    Ok(private_json(
        StatusCode::OK,
        &ModerationResult {
            action: m.action,
            xuid: m.xuid,
            until: None,
        },
    ))
}

/// `POST /vm/v1/agent/lobbies/{lobbyId}/game-sessions` (`GameModeSessionRequest`) → 201
/// `GameModeSession` with the group lobby in `world` (`worldId` = its `lobbyId`).
pub(super) async fn game_session(
    State(app): State<App>,
    Path(id): Path<String>,
    request: Request,
) -> Result<Response, ApiError> {
    let call = agent(&app, request).await?;
    lobby_id(&id)?;
    let req: GameModeSessionRequest = call.parse()?;
    if !OFFICIAL_GAME_MODE_SESSION_KINDS.contains(&req.kind.as_str()) {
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
    let now = app.now();
    let (group, session) = app
        .hub()
        .agent_game_session(
            &call.host.as_ref(),
            &id,
            &req.kind,
            &req.xuids,
            &app.0.keys.grant,
            now,
        )
        .map_err(refuse)?;
    tracing::info!(vm_id = %call.host.vm_id, lobby = %id, group = %group,
        members = req.xuids.len(), "official group lobby and game-mode session");
    let answer = GameModeSession {
        kind: req.kind.clone(),
        scid: session.scid,
        template_name: session.template,
        name: session.name,
        members: req.xuids,
        world: Some(GameModeSessionWorld {
            world_id: group,
            activity: req.kind,
        }),
    };
    Ok(private_json(StatusCode::CREATED, &answer))
}
