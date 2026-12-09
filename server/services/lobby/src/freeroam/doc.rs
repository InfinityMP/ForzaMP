//! The documents the game reads (a copy of `fi_surfaces::game::freeroam::doc`, which keeps
//! serving the platform unchanged until the OD-253 cutover): fixed game-server-directory answers,
//! MPSD session documents (FH2's contract 105, FM5's 104) with their members and the game-server
//! entry, SmartMatch ticket details. Pure JSON work over the in-memory store. Every access to a
//! client-written shape goes through [`obj`], which never panics on a non-object.

use fi_domain::game::{GameRules, Session};
use serde_json::{Map, Value, json};
use std::net::SocketAddr;
use uuid::Uuid;

/// The game's free-roam variant id (fh2srv.py 86-88).
pub const GAME_VARIANT: &str = "00000000-0000-0000-0000-00000000f001";
/// Its variant schema id.
pub const VARIANT_SCHEMA: &str = "00000000-0000-0000-0000-00000000f002";
/// Its server-image set id.
pub const GSI_SET: &str = "00000000-0000-0000-0000-00000000f003";
/// The server image the game asks for: `Release_` + its build hash + `.FreeRoam`.
pub const GSI_NAME: &str = "Release_6CC152FD.FreeRoam";
/// The game's default datacenter.
pub const LOCATION: &str = "North Central US";
/// The hopper that meets in a world.
pub const FREEROAM_HOPPER: &str = "freeroam_qos";
/// The car meet's hopper, found in the caller's world (the island car meet shares it).
pub const CARMEET_HOPPER: &str = "carmeet_qos";
/// The template of a car meet's target session: the game's target template (other projects used as
/// reference and the §3.8 invite session use it), never the ticket session's `defaultTemplate_qos`.
pub const CARMEET_TARGET_TEMPLATE: &str = "defaultTemplate";
/// Online Road Trip's hopper, found in the caller's world (S8; other projects used as reference).
pub const ROADTRIP_HOPPER: &str = "roadtrip_qos";
/// Base64 of `fh2net-game-server`: the server address when the caller has no world.
pub const PLACEHOLDER_ADDRESS: &str = "ZmgybmV0LWdhbWUtc2VydmVy";
/// The host name when the caller has no world.
pub const PLACEHOLDER_HOST: &str = "127.0.0.1";
/// Prefix of the address text the hook decodes.
pub const ADDRESS_PREFIX: &str = "fh2inf:";
/// The one QoS server's name.
pub const QOS_FQDN: &str = "qos.fh2net.local";
/// Base64 of `fh2net-qos-server`.
pub const QOS_ADDRESS: &str = "ZmgybmV0LXFvcy1zZXJ2ZXI=";
/// The longest gamertag the game shows.
pub const GAME_TAG_CHARS: usize = 15;
/// The title id the game's members carry.
pub const ACTIVE_TITLE_ID: &str = "446059611";
/// The game's own private session template (FH2, FM5: its SmartMatch ticket template).
pub const PRIVATE_TEMPLATE: &str = "defaultTemplate_qos";
/// FH2's service config id (title 0x1A96545B), of its car meet invite sessions.
pub const FH2_INVITE_SCID: &str = "788f0100-a4bc-46c3-b19b-d1001a96545b";
/// The template of FH2's invite sessions.
pub const FH2_INVITE_TEMPLATE: &str = "defaulttemplate";
/// The game port a cluster answer maps (FH2's game socket).
pub const FH2_GAME_PORT: u16 = 5100;

/// The session a server makes for a group of players (a car meet invite session, an Official
/// Lobby's group session; MATCHMAKING_API.md §3.8): its key and its `gameServerPlatform`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InviteProfile {
    /// The service config of its key.
    pub scid: &'static str,
    /// The template of its key.
    pub template: &'static str,
    /// `constants.custom.gameServerPlatform.gameVariantId`.
    pub game_variant: &'static str,
    /// `constants.custom.gameServerPlatform.gsiSetId`.
    pub gsi_set: &'static str,
    /// `constants.custom.gameServerPlatform.maxAllowedPlayers`.
    pub max_players: u32,
}

/// FH2's invite sessions: the values the platform has always written (FM5 writes the same).
pub const FH2_INVITE: InviteProfile = InviteProfile {
    scid: FH2_INVITE_SCID,
    template: FH2_INVITE_TEMPLATE,
    game_variant: GAME_VARIANT,
    gsi_set: GSI_SET,
    max_players: 12,
};

/// Which session templates are the game's own SmartMatch ticket sessions (case-insensitive): a
/// seatless caller may write them (LOBBY_API.md §7.1), and a car meet's never gets a server.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TicketTemplates {
    /// A template ending with this (FH2, FM5: `_qos`).
    pub suffix: Option<&'static str>,
    /// Or exactly one of these.
    pub names: &'static [&'static str],
}

impl TicketTemplates {
    /// Whether `template` is one of them.
    pub fn matches(&self, template: &str) -> bool {
        let lower = template.to_ascii_lowercase();
        self.suffix.is_some_and(|s| lower.ends_with(s))
            || self.names.iter().any(|n| n.eq_ignore_ascii_case(template))
    }
}

/// FH2's (and FM5's) ticket templates: every `_qos` template.
pub const QOS_TICKETS: TicketTemplates = TicketTemplates {
    suffix: Some("_qos"),
    names: &[],
};

/// What a game server directory path answers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Directory {
    /// [`variants`].
    Variants,
    /// [`qos_servers`].
    QosServers,
    /// [`deployments`].
    Deployments,
}

/// One game server directory path: a path ending with `path` (`ends`), or exactly `path`
/// (case-insensitive), any method, as the Beta.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DirectoryPath {
    /// The path or its last part.
    pub path: &'static str,
    /// Whether a path ending with it matches.
    pub ends: bool,
    /// The answer.
    pub answer: Directory,
}

/// FH2's (and FM5's) directory: `…/variants` and `/qosservers`.
pub const FH2_DIRECTORY: &[DirectoryPath] = &[
    DirectoryPath {
        path: "/variants",
        ends: true,
        answer: Directory::Variants,
    },
    DirectoryPath {
        path: "/qosservers",
        ends: false,
        answer: Directory::QosServers,
    },
];

/// FH3's directory: its XSAPI names `POST /titles/{t}/deployments {locale, maxVariants,
/// publisherOnly}` and `GET /xplatqosservers` (and no `/variants` or plain `/qosservers` path).
pub const FH3_DIRECTORY: &[DirectoryPath] = &[
    DirectoryPath {
        path: "/deployments",
        ends: true,
        answer: Directory::Deployments,
    },
    DirectoryPath {
        path: "/xplatqosservers",
        ends: false,
        answer: Directory::QosServers,
    },
];

/// The answer of directory path `path` in `paths`, if one matches.
pub fn directory_answer(paths: &[DirectoryPath], path: &str) -> Option<Directory> {
    paths
        .iter()
        .find(|d| {
            if d.ends {
                path.ends_with(d.path)
            } else {
                path.eq_ignore_ascii_case(d.path)
            }
        })
        .map(|d| d.answer)
}

/// One game's free-roam session values (FM5_LOBBIES.md §3, SERVER.md §9), chosen by the ticket's
/// game through [`GameRules::session`]: every per-game value of the documents is here, none in
/// code.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SessionProfile {
    /// The MPSD contract version written in documents.
    pub contract_version: u32,
    /// The only service config accepted in paths; `None`: any (FH2, as the Beta).
    pub scid: Option<&'static str>,
    /// The `hopperId` of the game's own private session ([`is_private_create`]); `None`: not
    /// known, so no write is one.
    pub private_hopper_id: Option<i64>,
    /// The template of the game's own private session ([`is_private_create`]).
    pub private_template: &'static str,
    /// The template of a car meet's target session (the game's target template).
    pub target_template: &'static str,
    /// `maxMembersCount` / `maxAllowedPlayers`.
    pub max_members: u32,
    /// The `variants` GSI set name.
    pub gsi_set_name: &'static str,
    /// The GSI set id.
    pub gsi_set: &'static str,
    /// The variant id.
    pub game_variant: &'static str,
    /// The variant schema id.
    pub variant_schema: &'static str,
    /// The title id members carry (`activeTitleId`).
    pub title_id: &'static str,
    /// The default datacenter.
    pub location: &'static str,
    /// The QoS server's name in the game server directory's answer ([`qos_servers`]).
    pub qos_fqdn: &'static str,
    /// SmartMatch (`momatch`: FreeRoam, car meet and Road Trip tickets); off: every `momatch`
    /// request is 404 `GAME.NOT_SERVED`.
    pub smartmatch: bool,
    /// Every hopper is a free roam ticket answered with the caller's own world (the lobby is the
    /// world): for a game whose hopper names are not known; `false`: only the named hoppers.
    pub any_hopper: bool,
    /// The game's own ticket session templates.
    pub ticket_templates: TicketTemplates,
    /// The game's party session templates: a plain session document (members, properties, as
    /// written) that a caller without a seat may write and read, and that never gets a server.
    pub party_templates: &'static [&'static str],
    /// `POST /handles/query` (the activity handles of the caller) is answered with none, with or
    /// without a seat; off: it is refused as any other unknown path.
    pub handles_query: bool,
    /// Whether a session document carries `nextTimer` (FH2, FM5: its start time, as the platform
    /// always wrote). Off (FH3): never written, as a past timer makes the game read the session
    /// again on every tick before it sends its own pending writes, which then never leave.
    pub next_timer: bool,
    /// Whether a session document reply carries root `changeNumber` (its revision, the `ETag`'s
    /// number): FH3's client rebuilds its view of a session (the party leader among it) only when
    /// that number rises. FH2, FM5: never written, as before.
    pub change_number: bool,
    /// Whether SmartMatch is also answered under the host name `smartmatch` (FH3's), as `momatch`.
    pub smartmatch_host: bool,
    /// Whether a ticket session (a session of [`ticket_templates`](Self::ticket_templates) that is
    /// not a SmartMatch target) without a `servers.matchmaking` result answers every read and write
    /// with a `nextTimer` [`TICKET_POLL_MS`] ahead: FH3's game never polls a ticket session by
    /// itself, and reads the result only when a timer falls due. FH2, FM5: never, as before.
    pub ticket_poll: bool,
    /// Whether the caller's member of a SmartMatch target carries custom `Joined = true`: FH3's
    /// game counts it as the member it waits for, so a lone player finds its target alive. FH2,
    /// FM5: never, as before.
    pub target_joined: bool,
    /// The `hopperId` of a car meet ticket session, which never gets a server
    /// ([`is_car_meet_ticket_session`]); `None`: no ticket session is one.
    pub car_meet_hopper_id: Option<i64>,
    /// The game server directory's paths.
    pub directory: &'static [DirectoryPath],
    /// `DELETE …/sessions/{name}/members/me` is the caller leaving (FM5's game sends it; the lab's
    /// `sessions.py` answered it).
    pub member_leave_path: bool,
    /// The sessions the server makes for a group.
    pub invite: InviteProfile,
    /// The port a cluster answer's `portMappings` names.
    pub game_port: u16,
    /// Whether a cluster answer also carries the address as `secureContext`.
    pub cluster_secure_context: bool,
}

/// FH2's profile: the values the platform has always written.
pub const FH2_SESSION: SessionProfile = SessionProfile {
    contract_version: 105,
    scid: None,
    private_hopper_id: Some(2),
    private_template: PRIVATE_TEMPLATE,
    target_template: CARMEET_TARGET_TEMPLATE,
    max_members: 12,
    gsi_set_name: GSI_NAME,
    gsi_set: GSI_SET,
    game_variant: GAME_VARIANT,
    variant_schema: VARIANT_SCHEMA,
    title_id: ACTIVE_TITLE_ID,
    location: LOCATION,
    qos_fqdn: QOS_FQDN,
    smartmatch: true,
    any_hopper: false,
    ticket_templates: QOS_TICKETS,
    party_templates: &[],
    handles_query: false,
    next_timer: true,
    change_number: false,
    smartmatch_host: false,
    ticket_poll: false,
    target_joined: false,
    car_meet_hopper_id: Some(3),
    directory: FH2_DIRECTORY,
    member_leave_path: false,
    invite: FH2_INVITE,
    game_port: FH2_GAME_PORT,
    cluster_secure_context: false,
};

/// FM5's service config.
pub const FM5_SCID: &str = "a72e0e3d-ce31-4ae0-89b8-741c625ab197";

/// FM5's profile (CR-S99): the lab's working values (`tools/fm5-probe`), with a GSI set name the
/// game matches by `Priv_D6ED0951.*` and the hopper's `cloudGsiSetPattern`. Its templates, invite
/// sessions and cluster answer are FH2's, as they have always been.
pub const FM5_SESSION: SessionProfile = SessionProfile {
    contract_version: 104,
    scid: Some(FM5_SCID),
    private_hopper_id: Some(-1),
    private_template: PRIVATE_TEMPLATE,
    target_template: CARMEET_TARGET_TEMPLATE,
    max_members: 16,
    gsi_set_name: "Priv_D6ED0951.Infinity",
    gsi_set: "00000000-0000-0000-0000-00000000f503",
    game_variant: "00000000-0000-0000-0000-00000000f501",
    variant_schema: "00000000-0000-0000-0000-00000000f502",
    // 0x7B35D917
    title_id: "2067126551",
    location: LOCATION,
    qos_fqdn: QOS_FQDN,
    smartmatch: false,
    any_hopper: false,
    ticket_templates: QOS_TICKETS,
    party_templates: &[],
    handles_query: false,
    next_timer: true,
    change_number: false,
    smartmatch_host: false,
    ticket_poll: false,
    target_joined: false,
    // FM5 has no car meet: its ticket sessions get a server as any other.
    car_meet_hopper_id: None,
    directory: FH2_DIRECTORY,
    member_leave_path: true,
    invite: FH2_INVITE,
    game_port: FH2_GAME_PORT,
    cluster_secure_context: false,
};

/// FH3's service config.
pub const FH3_SCID: &str = "19020100-9575-4c2b-9916-3d664ce1dfab";
/// FH3's session template, of every session type but career co-op.
pub const FH3_GAME_TEMPLATE: &str = "GameSession";
/// FH3's party session template.
pub const FH3_PARTY_TEMPLATE: &str = "LobbySession";
/// FH3's GSI set id.
pub const FH3_GSI_SET: &str = "00000000-0000-0000-0000-00000000f303";
/// FH3's variant id.
pub const FH3_GAME_VARIANT: &str = "00000000-0000-0000-0000-00000000f301";

/// FH3's profile (OD-254 FH3, S-FH3-2): contract 105 and FH2's Active block (the game reads
/// `servers.gameServerPlatform` as FH2 does, [`server_entry`]); its own service config, GSI set,
/// templates and directory paths; SmartMatch off, as `FH3_RULES` has no activity. Values not
/// seen on the wire yet are marked where they are written.
pub const FH3_SESSION: SessionProfile = SessionProfile {
    contract_version: 105,
    scid: Some(FH3_SCID),
    // FH3: inferred, confirm in live capture C1 (the hopperId of FH3's private session is unread;
    // until it is known no write is a private create).
    private_hopper_id: None,
    // FH3: inferred, confirm in live capture C1 (every FH3 session but career co-op is a
    // GameSession; its ticket and private sessions' template is unread).
    private_template: FH3_GAME_TEMPLATE,
    // FH3: inferred, confirm in live capture C1.
    target_template: FH3_GAME_TEMPLATE,
    max_members: 12,
    // The game asks for `Release_DD540000.<anything>`.
    gsi_set_name: "Release_DD540000.Infinity",
    gsi_set: FH3_GSI_SET,
    game_variant: FH3_GAME_VARIANT,
    variant_schema: "00000000-0000-0000-0000-00000000f302",
    // 0x7485AA22: the title FH3's own gameserverds deployments request names (observed live; the
    // package's title is 0x4CE1DFAB). Paths match any title.
    title_id: "1954916898",
    location: LOCATION,
    // The probe is a UDP echo the client runs next to the game.
    qos_fqdn: "127.0.0.1",
    // FH3's hopper names are not known (Hopper.GetList is not served): SmartMatch is on, and any
    // hopper finds the caller's own lobby (the lobby is the world). Confirm in live capture C1.
    smartmatch: true,
    any_hopper: true,
    // FH3: inferred, confirm in live capture C1 (the static RE names no ticket template: FH3
    // writes `GameSession` for every session but career co-op, so a `GameSession` write, or a
    // `_qos` one as FH2's, is a ticket session a seatless caller may write).
    ticket_templates: TicketTemplates {
        suffix: Some("_qos"),
        names: &[FH3_GAME_TEMPLATE],
    },
    // FH3 writes its party (`LobbySession`) before its game session, ticket and QoS.
    party_templates: &[FH3_PARTY_TEMPLATE],
    // FH3 asks for its activity handles after its party write; it has none here.
    handles_query: true,
    // No timer: absent is "never" for the game.
    next_timer: false,
    change_number: true,
    smartmatch_host: true,
    ticket_poll: true,
    target_joined: true,
    // FH3: inferred, confirm in live capture C1 (FH2's car meet hopper 3: such a ticket session
    // gets no server, as FH2's).
    car_meet_hopper_id: Some(3),
    directory: FH3_DIRECTORY,
    // FH3: inferred, confirm in live capture C1 (how FH3 leaves a session is unread).
    member_leave_path: false,
    // FH3: inferred, confirm in live capture C1 (FH3's invite session shape is unread).
    invite: InviteProfile {
        scid: FH3_SCID,
        template: FH3_GAME_TEMPLATE,
        game_variant: FH3_GAME_VARIANT,
        gsi_set: FH3_GSI_SET,
        max_players: 12,
    },
    // FH3: inferred, confirm in live capture C1 (its manifest binds 5001 and 5000; which one a
    // cluster maps is unread).
    game_port: 5001,
    // FH3: inferred, confirm in live capture C1 (FH3's XSAPI reads `secureContext` in a cluster
    // answer, not `secureDeviceAddress`; both are written).
    cluster_secure_context: true,
};

impl SessionProfile {
    /// Whether `template` is one of the game's party session templates.
    pub fn is_party(&self, template: &str) -> bool {
        self.party_templates
            .iter()
            .any(|t| t.eq_ignore_ascii_case(template))
    }

    /// The profile of `game`'s rules (a stored test title gets FH2's, as [`GameRules::of`]).
    pub fn of(game: &str) -> &'static SessionProfile {
        match GameRules::of(game).session {
            Session::Fh2 => &FH2_SESSION,
            Session::Fm5 => &FM5_SESSION,
            Session::Fh3 => &FH3_SESSION,
        }
    }

    /// Whether a path's service config is this game's.
    pub fn accepts_scid(&self, scid: &str) -> bool {
        self.scid.is_none_or(|s| s.eq_ignore_ascii_case(scid))
    }
}

/// Top-level fields only the server writes (the world address among them).
pub const SERVER_FIELDS: [&str; 8] = [
    "servers",
    "changeNumber",
    "membersInfo",
    "correlationId",
    "contractVersion",
    "startTime",
    "nextTimer",
    "hostCandidates",
];

/// `secureDeviceAddress`: base64 (standard, padded) of `fh2inf:<ip>:<port>`, IPv6 in brackets.
pub fn secure_device_address(addr: &SocketAddr) -> String {
    fi_auth::b64::std_encode(format!("{ADDRESS_PREFIX}{addr}").as_bytes())
}

/// `servers.gameServerPlatform` for `world` (the placeholder without one): the game reads
/// `properties.custom` `{status, datacenter, secureDeviceAddress, hostName}`.
pub fn server_entry(world: Option<SocketAddr>, location: &str) -> Value {
    let (address, host) = address_and_host(world);
    json!({
        "constants": { "system": {}, "custom": {} },
        "properties": { "system": {}, "custom": {
            "status": "Active", "datacenter": location, "secureDeviceAddress": address, "hostName": host,
        } },
    })
}

/// The address and host name of `world` (the placeholder pair without one).
pub fn address_and_host(world: Option<SocketAddr>) -> (String, String) {
    match world {
        Some(w) => (secure_device_address(&w), w.ip().to_string()),
        None => (PLACEHOLDER_ADDRESS.to_owned(), PLACEHOLDER_HOST.to_owned()),
    }
}

/// `POST gameserverds …/variants`: every value a JSON string (the game's parser throws on
/// numbers and booleans there).
pub fn variants(p: &SessionProfile) -> Value {
    json!({
        "variants": [{
            "gamevariantId": p.game_variant, "name": p.gsi_set_name, "isPublisher": "false", "rank": "1",
            "gameVariantSchemaId": p.variant_schema,
        }],
        "variantSchemas": [{ "variantSchemaId": p.variant_schema, "schemaContent": "{}", "name": p.gsi_set_name }],
        "gsiSets": [{
            "minRequiredPlayers": "1", "maxAllowedPlayers": p.max_members.to_string(), "gsiSetId": p.gsi_set,
            "gsiSetName": p.gsi_set_name, "selectionOrder": "1", "variantSchemaId": p.variant_schema,
        }],
    })
}

/// `POST gameserverds /titles/{t}/deployments` (FH3's directory client): a JSON array of
/// deployments, each named by the GSI set name the game matches, its id and its tags
/// (`DeployedAt`, a decimal sort key).
pub fn deployments(p: &SessionProfile) -> Value {
    json!([{
        "DeploymentName": p.gsi_set_name,
        "DeploymentId": p.gsi_set,
        "Tags": [{ "name": "DeployedAt", "value": "1" }],
    }])
}

/// `GET gameserverds /qosservers`: exactly one key, `qosServers` (with a second spelling the
/// game read an empty list).
pub fn qos_servers(p: &SessionProfile) -> Value {
    json!({
        "qosServers": [{
            "serverFqdn": p.qos_fqdn, "serverSecureDeviceAddress": QOS_ADDRESS, "targetLocation": p.location,
        }],
    })
}

/// `POST gameserverms …/clusters`: fulfilled at once.
pub fn cluster(world: Option<SocketAddr>, p: &SessionProfile) -> Value {
    let (address, host) = address_and_host(world);
    let port = p.game_port;
    let mut answer = json!({
        "pollIntervalMilliseconds": 1000,
        "fulfillmentState": "Fulfilled",
        "hostName": host,
        "region": p.location,
        "secureDeviceAddress": address,
        "portMappings": [{ "name": "Game", "value": port, "internal": port, "external": port }],
    });
    if p.cluster_secure_context {
        answer["secureContext"] = json!(address);
    }
    answer
}

/// The object at `key` of `v`, replacing whatever else is there (a non-object `v` becomes `{}`).
pub fn obj<'a>(v: &'a mut Value, key: &str) -> &'a mut Map<String, Value> {
    if !v.is_object() {
        *v = Value::Object(Map::new());
    }
    let Value::Object(m) = v else {
        unreachable!("made an object above")
    };
    let slot = m
        .entry(key.to_owned())
        .or_insert_with(|| Value::Object(Map::new()));
    if !slot.is_object() {
        *slot = Value::Object(Map::new());
    }
    match slot {
        Value::Object(o) => o,
        _ => unreachable!("made an object above"),
    }
}

/// Deep merge (fh2srv.py 128-132): objects merge, a `null` removes the key, anything else
/// replaces.
pub fn merge(dst: &mut Map<String, Value>, src: Map<String, Value>) {
    for (k, v) in src {
        match v {
            Value::Null => {
                dst.remove(&k);
            }
            Value::Object(o) if dst.get(&k).is_some_and(Value::is_object) => {
                if let Some(Value::Object(d)) = dst.get_mut(&k) {
                    merge(d, o);
                }
            }
            v => {
                dst.insert(k, v);
            }
        }
    }
}

/// How long after a write a party session's `nextTimer` is due: none, so the game reads the
/// session once more at its next tick, which rebuilds its view of the party (its leader among it)
/// without an RTA event before it decides who leads; that read no longer carries the timer.
pub const PARTY_TIMER_MS: i64 = 0;

/// Sets a party session's `nextTimer` to [`PARTY_TIMER_MS`] after `now` (a write): due at once.
pub fn set_party_timer(doc: &mut Value, now: i64) {
    if let Some(o) = doc.as_object_mut() {
        o.insert(
            "nextTimer".into(),
            Value::String(iso_ms(now + PARTY_TIMER_MS)),
        );
    }
}

/// Removes `nextTimer` from a party session read at `now` once it is due: a past timer makes the
/// game read the session again on every tick (absent is "never").
/// Returns whether a timer was there (and is gone now).
pub fn drop_passed_timer(doc: &mut Value, now: i64) -> bool {
    let had = doc.get("nextTimer").is_some();
    let due = doc["nextTimer"].as_str().and_then(|t| {
        let micros = t.strip_suffix('Z').map(|head| format!("{head}000Z"))?;
        fi_protocol::instant::parse_unix_micros(&micros)
    });
    if due.is_none_or(|d| d / 1_000 <= now)
        && let Some(o) = doc.as_object_mut()
    {
        o.remove("nextTimer");
        return had;
    }
    false
}

/// How far ahead a ticket session's `nextTimer` is while it has no result.
pub const TICKET_POLL_MS: i64 = 1000;

/// The name prefix of a SmartMatch target session (`handlers::create`).
pub const TARGET_PREFIX: &str = "fh2inf-";

/// Whether a session named `name` of `template` is a ticket session still waiting for its
/// SmartMatch result: a ticket template, not a target, with no `servers.matchmaking`.
pub fn awaits_result(p: &SessionProfile, template: &str, name: &str, doc: &Value) -> bool {
    p.ticket_poll
        && p.ticket_templates.matches(template)
        && !name.starts_with(TARGET_PREFIX)
        && doc["servers"].get("matchmaking").is_none()
}

/// Sets `nextTimer` to [`TICKET_POLL_MS`] after `now` (a reply only, never stored).
pub fn set_poll_timer(doc: &mut Value, now: i64) {
    if let Some(o) = doc.as_object_mut() {
        o.insert(
            "nextTimer".into(),
            Value::String(iso_ms(now + TICKET_POLL_MS)),
        );
    }
}

/// Marks the caller's member of a target as joined (custom `Joined = true`).
pub fn mark_joined(target: &mut Value, xuid: i64) {
    if let Some(i) = member_of(target, xuid)
        && let Some(slot) = target["members"].get_mut(&i)
    {
        let props = obj(slot, "properties");
        obj_in(props, "custom").insert("Joined".into(), json!(true));
    }
}

/// Unix milliseconds as `2026-10-17T14:00:00.123Z`.
pub fn iso_ms(millis: i64) -> String {
    let wire = fi_protocol::instant::format_unix_ms(millis).unwrap_or_default();
    // `…T14:00:00.123000Z` → `…T14:00:00.123Z`
    match wire.get(..23) {
        Some(head) => format!("{head}Z"),
        None => wire,
    }
}

/// A new session document: the fields the game's session deserializer reads.
pub fn new_session(p: &SessionProfile, correlation: Uuid, now: &str) -> Value {
    let mut doc = json!({
        "contractVersion": p.contract_version, "correlationId": correlation.to_string(), "startTime": now, "nextTimer": now,
        "constants": { "system": {}, "custom": {} },
        "properties": { "system": { "keywords": [], "turn": [], "joinRestriction": "none" }, "custom": {} },
        "servers": {}, "members": {}, "hostCandidates": [],
        "membersInfo": { "first": 0, "next": 0, "count": 0, "accepted": 0, "active": 0 },
    });
    if !p.next_timer
        && let Some(o) = doc.as_object_mut()
    {
        o.remove("nextTimer");
    }
    doc
}

/// A SmartMatch target session: open, the game's members (FH2: 12).
pub fn new_target_session(p: &SessionProfile, correlation: Uuid, now: &str) -> Value {
    let mut doc = new_session(p, correlation, now);
    doc["constants"]["system"] = json!({ "visibility": "open", "maxMembersCount": p.max_members });
    doc
}

/// The caller as a session member.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Me {
    /// XUID.
    pub xuid: i64,
    /// The gamertag the game shows (≤ 15 characters).
    pub gamertag: String,
    /// 32 upper-case hex digits, stable for the play session.
    pub device_token: String,
    /// The game's title id ([`SessionProfile::title_id`]).
    pub title_id: &'static str,
}

/// The device token of a member: stable for one play session, not computable from the public
/// XUID (the Beta used a per-run secret; the play session id is known only to its ticket).
pub fn device_token(play_session: Uuid, profile: Uuid) -> String {
    let mut seed = b"fi-freeroam-device-v1\n".to_vec();
    seed.extend_from_slice(play_session.as_bytes());
    seed.extend_from_slice(profile.as_bytes());
    fi_auth::sha256(&seed)[..16]
        .iter()
        .map(|b| format!("{b:02X}"))
        .collect()
}

/// A gamertag cut to the game's 15 characters, keeping `#number` visible; `Driver <n>` without
/// one.
pub fn game_tag(gamertag: Option<&str>, xuid: i64) -> String {
    let Some(tag) = gamertag.filter(|t| !t.is_empty()) else {
        return format!("Driver {}", xuid.rem_euclid(10_000));
    };
    if tag.chars().count() <= GAME_TAG_CHARS {
        return tag.to_owned();
    }
    match tag.rsplit_once('#') {
        Some((name, number)) if number.chars().count() < GAME_TAG_CHARS => {
            let room = GAME_TAG_CHARS - 1 - number.chars().count();
            format!("{}#{number}", name.chars().take(room).collect::<String>())
        }
        _ => tag.chars().take(GAME_TAG_CHARS).collect(),
    }
}

fn new_member(me: &Me, index: u64, now: &str, reserved: bool) -> Value {
    json!({
        "constants": { "system": { "xuid": me.xuid.to_string(), "index": index }, "custom": {} },
        "properties": { "system": { "active": false, "ready": false }, "custom": {} },
        "gamertag": me.gamertag,
        "deviceToken": me.device_token,
        "nat": "open",
        "activeTitleId": me.title_id,
        "reserved": reserved,
        "joinTime": now,
        "turn": false,
        "initializationEpisode": 0,
    })
}

/// The member key of `xuid` in `doc`.
pub fn member_of(doc: &Value, xuid: i64) -> Option<String> {
    let wanted = json!(xuid.to_string());
    doc["members"]
        .as_object()?
        .iter()
        .find(|(_, v)| v["constants"]["system"]["xuid"] == wanted)
        .map(|(k, _)| k.clone())
}

fn next_index(doc: &mut Value) -> u64 {
    let info = obj(doc, "membersInfo");
    let next = info.get("next").and_then(Value::as_u64).unwrap_or(0);
    info.insert("next".into(), json!(next + 1));
    next
}

/// Keeps the server-owned shape a body may have nulled out: `constants`, `servers`, `members`
/// and `membersInfo` are objects.
fn ensure_shape(doc: &mut Value) {
    for field in ["constants", "servers", "members"] {
        obj(doc, field);
    }
    let info = obj(doc, "membersInfo");
    for field in ["first", "next", "count", "accepted", "active"] {
        info.entry(field.to_owned()).or_insert(json!(0));
    }
}

/// An MPSD write (`PUT`/`POST …/sessions/{name}`, fh2srv.py 179-202) applied to `doc`: the
/// server's fields dropped from the body, the rest merged, and `members.me` as the caller (an
/// object adds or updates the caller, anything else removes it); other members of the body are
/// ignored, so nobody writes another player into a session (the proxy already refuses such a
/// body, and a `me` naming another XUID, with `GAME.FOREIGN_XUID`: `proxy::foreign`).
pub fn apply_write(doc: &mut Value, mut body: Map<String, Value>, me: &Me, now: &str) {
    let members = match body.remove("members") {
        Some(Value::Object(m)) => m,
        _ => Map::new(),
    };
    for field in SERVER_FIELDS {
        body.remove(field);
    }
    if let Value::Object(d) = doc {
        merge(d, body);
    }
    ensure_shape(doc);
    for (name, member) in members {
        if name != "me" {
            continue;
        }
        let index = member_of(doc, me.xuid);
        let Value::Object(member) = member else {
            if let Some(i) = index {
                obj(doc, "members").remove(&i);
            }
            continue;
        };
        let index = match index {
            Some(i) => i,
            None => {
                let next = next_index(doc);
                let key = next.to_string();
                obj(doc, "members").insert(key.clone(), new_member(me, next, now, false));
                key
            }
        };
        let number: u64 = index.parse().unwrap_or(0);
        let slot = obj(doc, "members")
            .entry(index)
            .or_insert_with(|| Value::Object(Map::new()));
        if let Value::Object(m) = slot {
            merge(m, member);
        }
        // The member stays the caller whatever the body said.
        let constants = obj(slot, "constants");
        let system = obj_in(constants, "system");
        system.insert("xuid".into(), json!(me.xuid.to_string()));
        system.insert("index".into(), json!(number));
    }
}

fn obj_in<'a>(m: &'a mut Map<String, Value>, key: &str) -> &'a mut Map<String, Value> {
    let slot = m
        .entry(key.to_owned())
        .or_insert_with(|| Value::Object(Map::new()));
    if !slot.is_object() {
        *slot = Value::Object(Map::new());
    }
    match slot {
        Value::Object(o) => o,
        _ => unreachable!("made an object above"),
    }
}

/// The datacenter a document asks for (its `constants.custom.gameServerPlatform.location`), else
/// the game's.
pub fn location_of(doc: &Value, p: &SessionProfile) -> String {
    doc["constants"]["custom"]["gameServerPlatform"]["location"]
        .as_str()
        .unwrap_or(p.location)
        .to_owned()
}

/// Whether a write is the game's own private session (WORLDS_OFFICIAL.md §12.8a, T-R2): the
/// **request body** declares `gameServerPlatform` and the private hopper with no `matchmaking`, on
/// the profile's private template (FH2, FM5: `defaultTemplate_qos`), under a name of the game's
/// (every server-made session is `fh2inf-…`);
/// `matchmaking` is looked for at the top, in `constants.custom` and in `properties.system` (where
/// the game's FreeRoam ticket session carries it). SEAT_API.md §15.7 (CR-S174) acts on it.
/// `CreatedPrivateSession` is no trigger: the game does not send it here, and a car meet invitation
/// writes it. Road Trip's marker is unknown: a second run showed this same body. FM5's private
/// session is the same shape with its `hopperId` -1 (FM5_LOBBIES.md §2, T1 #23).
pub fn is_private_create(
    p: &SessionProfile,
    template: &str,
    name: &str,
    body: &serde_json::Map<String, Value>,
) -> bool {
    let custom = body
        .get("constants")
        .and_then(|c| c.get("custom"))
        .unwrap_or(&Value::Null);
    p.private_hopper_id.is_some()
        && template.eq_ignore_ascii_case(p.private_template)
        && !name.starts_with("fh2inf-")
        && custom
            .get("gameServerPlatform")
            .is_some_and(Value::is_object)
        && custom.get("hopperId").and_then(Value::as_i64) == p.private_hopper_id
        && custom.get("matchmaking").is_none()
        && body.get("matchmaking").is_none()
        && body
            .get("properties")
            .and_then(|p| p.get("system"))
            .and_then(|s| s.get("matchmaking"))
            .is_none()
}

/// `Some(location)` when the document is a game session (`constants.custom.gameServerPlatform`)
/// still without its server (fh2srv.py 203-211).
pub fn needs_server(doc: &Value, p: &SessionProfile) -> Option<String> {
    let platform = &doc["constants"]["custom"]["gameServerPlatform"];
    if platform.is_null() || doc["servers"].get("gameServerPlatform").is_some() {
        return None;
    }
    Some(location_of(doc, p))
}

/// A car meet invite session as a member reads it (an official group session, and since CR-S93 a
/// player world's too: its world server is `servers.gameServerPlatform` either way, so no member
/// needs another as its host): that member first (index 0), the others after it in their order. The game
/// joins such a session only from index 0 with nobody named host: as index 1 it left whatever the
/// rest showed (a named host, an active first member, filled addresses; local test 2026-11-03, 6 of
/// 6), while every read at index 0 joined. The world server is `servers.gameServerPlatform`, so no
/// member needs another as its host. Only the answer changes, never the stored document; a member's
/// writes still land on its own entry by XUID.
pub fn reader_first(doc: &mut Value, reader: i64) {
    // the reader's own host claim, or none, whatever another stored (CR-S93: a private car meet's
    // joiner saw the owner's stored host as index 1 and claimed the role ~20/s, live 2026-11-04)
    let claim = doc[FI_HOST_CLAIMS][reader.to_string()]
        .as_str()
        .map(str::to_owned);
    if let Value::Object(props) = &mut doc["properties"] {
        let system = obj_in(props, "system");
        match &claim {
            Some(c) => system.insert("host".into(), json!(c)),
            None => system.remove("host"),
        };
    }
    let Some(members) = doc.get_mut("members").and_then(Value::as_object_mut) else {
        return;
    };
    let me = json!(reader.to_string());
    let mut entries: Vec<(u64, Value)> = members
        .iter()
        .filter_map(|(k, m)| k.parse::<u64>().ok().map(|i| (i, m.clone())))
        .collect();
    if !entries
        .iter()
        .any(|(_, m)| m["constants"]["system"]["xuid"] == me)
    {
        return;
    }
    entries.sort_by_key(|(i, m)| (m["constants"]["system"]["xuid"] != me, *i));
    members.clear();
    let mut reader_active = false;
    for (index, (_, mut m)) in entries.into_iter().enumerate() {
        if let Value::Object(o) = &mut m {
            obj_in(obj_in(o, "constants"), "system").insert("index".into(), json!(index));
            let system = obj_in(obj_in(o, "properties"), "system");
            if index == 0 {
                reader_active = system.get("active").and_then(Value::as_bool) == Some(true);
            } else {
                // the others shown inactive: a reader that saw another member active claimed the
                // host role in a loop instead of joining (local test 2026-11-03, 01a1a396)
                system.insert("active".into(), json!(false));
            }
        }
        members.insert(index.to_string(), m);
    }
    let count = members.len();
    if let Value::Object(info) = &mut doc["membersInfo"] {
        info.insert("first".into(), json!(0));
        info.insert("next".into(), json!(count));
        info.insert("active".into(), json!(u64::from(reader_active)));
    }
}

/// The server-only marker of an official car meet's group session (never answered).
pub const FI_OFFICIAL: &str = "fiOfficial";
/// The server-only per-member host claims of an official group session (never answered).
pub const FI_HOST_CLAIMS: &str = "fiHostClaims";

/// Removes the server-only fields before a document is answered.
pub fn strip_server_fields(doc: &mut Value) {
    if let Value::Object(o) = doc {
        o.remove(FI_OFFICIAL);
        o.remove(FI_HOST_CLAIMS);
    }
}

/// A shared session as a member reads it: every member without a `secureDeviceAddress` shows
/// the reader's own route to the world (`servers.gameServerPlatform`'s address). A joiner looks the
/// host's member up by `properties.system.host` and connects to its address; an empty one made it
/// report "the session you were trying to join no longer exists" (live, 2026-11-02 14:16). Every
/// address leads to the same world server. Only the answer changes, never the stored document.
/// Only a session that names a host (`properties.system.host`, written by a hosting game) is
/// filled: in a host-less one (an official car meet's group session) a joiner that found every
/// member already holding an address left it instead of marking itself active (local test
/// 2026-11-03); other projects used as reference leave those addresses empty.
/// The reader's own entry is never filled: a member's address is its own device, and a car meet
/// joiner that found the world's address on its own not-yet-joined entry left the session (local
/// test 2026-11-03, 01a1a38a).
pub fn fill_member_addresses(doc: &mut Value, reader: Option<i64>) {
    let reader = reader.map(|x| json!(x.to_string()));
    let names_host = doc["properties"]["system"]["host"]
        .as_str()
        .is_some_and(|h| !h.is_empty());
    if !names_host {
        return;
    }
    let Some(address) =
        doc["servers"]["gameServerPlatform"]["properties"]["custom"]["secureDeviceAddress"]
            .as_str()
            .filter(|a| !a.is_empty())
            .map(str::to_owned)
    else {
        return;
    };
    let Some(members) = doc.get_mut("members").and_then(Value::as_object_mut) else {
        return;
    };
    for member in members.values_mut() {
        if reader.is_some() && member["constants"]["system"]["xuid"] == *reader.as_ref().unwrap() {
            continue;
        }
        let Value::Object(m) = member else { continue };
        let system = obj_in(obj_in(m, "properties"), "system");
        let empty = system
            .get("secureDeviceAddress")
            .and_then(Value::as_str)
            .is_none_or(str::is_empty);
        if empty {
            system.insert("secureDeviceAddress".into(), json!(address));
        }
    }
}

/// Whether `doc`, stored under `template`, is the game's own car meet ticket session: a ticket
/// template of the profile ([`SessionProfile::ticket_templates`]; FH2: `_qos`) whose constants
/// carry the profile's car meet `hopperId` (FH2: 3). It never gets a server: other projects used as reference leave every `_qos`
/// session without one, and a ticket session already holding an Active server made the game drop
/// its car meet ticket 0.9 s after the POST, before any poll (live, 2026-11-02 13:05).
pub fn is_car_meet_ticket_session(p: &SessionProfile, template: &str, doc: &Value) -> bool {
    let Some(id) = p.car_meet_hopper_id else {
        return false;
    };
    let hopper = &doc["constants"]["custom"]["hopperId"];
    p.ticket_templates.matches(template)
        && (hopper.as_i64() == Some(id) || hopper.as_str() == Some(id.to_string().as_str()))
}

/// Removes `servers.gameServerPlatform`.
pub fn clear_server(doc: &mut Value) {
    if let Some(servers) = doc.get_mut("servers").and_then(Value::as_object_mut) {
        servers.remove("gameServerPlatform");
    }
}

/// Sets `servers.gameServerPlatform`.
pub fn set_server(doc: &mut Value, entry: Value) {
    obj(doc, "servers").insert("gameServerPlatform".into(), entry);
}

/// `membersInfo.count`, `accepted`, `active` and `first` from the members (fh2srv.py 212-214).
pub fn count_members(doc: &mut Value) {
    let (count, active, first) = match doc["members"].as_object() {
        Some(m) => (
            m.len(),
            m.values()
                .filter(|v| v["properties"]["system"]["active"] == json!(true))
                .count(),
            m.keys().filter_map(|k| k.parse::<u64>().ok()).min(),
        ),
        None => (0, 0, None),
    };
    let info = obj(doc, "membersInfo");
    info.insert("count".into(), json!(count));
    info.insert("accepted".into(), json!(count));
    info.insert("active".into(), json!(active));
    if let Some(first) = first {
        info.insert("first".into(), json!(first));
    }
}

/// The ticket session's SmartMatch result: `servers.matchmaking` says found, with the target.
pub fn set_found(ticket_session: &mut Value, target_ref: &Value) {
    obj(ticket_session, "servers").insert(
        "matchmaking".into(),
        json!({
            "constants": { "system": {}, "custom": {} },
            "properties": { "system": {
                "status": "found", "statusDetails": "", "typicalWait": 0, "targetSessionRef": target_ref,
            }, "custom": {} },
        }),
    );
}

/// The caller reserved in a target session (SmartMatch did this; the game then writes `me`
/// active), unless already a member.
pub fn reserve(target: &mut Value, me: &Me, now: &str) {
    if member_of(target, me.xuid).is_some() {
        return;
    }
    let next = next_index(target);
    obj(target, "members").insert(next.to_string(), new_member(me, next, now, true));
    let count = obj(target, "members").len();
    let info = obj(target, "membersInfo");
    info.insert("count".into(), json!(count));
    info.insert("accepted".into(), json!(count));
}

/// Puts `me` into a car meet invite session (MATCHMAKING_API.md §3.8) as an inactive member that is
/// not reserved: the game looks for itself there and PUTs `properties.system.active = true`. A
/// reserved entry sends a joiner's game down the invite-accept path, which never completes here,
/// and it leaves the session again (local test 2026-11-03; other projects used as reference list invitees unreserved too).
pub fn invite(target: &mut Value, me: &Me, now: &str) {
    if member_of(target, me.xuid).is_some() {
        return;
    }
    let next = next_index(target);
    obj(target, "members").insert(next.to_string(), new_member(me, next, now, false));
    let count = obj(target, "members").len();
    let info = obj(target, "membersInfo");
    info.insert("count".into(), json!(count));
    info.insert("accepted".into(), json!(count));
}

/// Why a document cannot be stored.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unstorable {
    /// A key or string holds U+0000 (SQL's jsonb refuses it).
    Nul,
    /// Over the limit as SQL writes it out.
    TooLarge,
}

/// Checks a document against what the platform's SQL stores (kept so a document the platform
/// refuses is refused here too): no U+0000 in keys or strings, and at most
/// `max` bytes in jsonb's text form, where separators carry a space and a number is written out
/// in full (`1e308` is 309 digits there), so a small body can never grow past the limit in the
/// database. Stops counting as soon as the limit is passed.
pub fn storable(doc: &Value, max: usize) -> Result<(), Unstorable> {
    let mut total = 0usize;
    stored_len(doc, max, &mut total)?;
    Ok(())
}

fn add(total: &mut usize, n: usize, max: usize) -> Result<(), Unstorable> {
    *total = total.saturating_add(n);
    if *total > max {
        return Err(Unstorable::TooLarge);
    }
    Ok(())
}

fn text_len(s: &str, max: usize, total: &mut usize) -> Result<(), Unstorable> {
    if s.contains('\0') {
        return Err(Unstorable::Nul);
    }
    add(
        total,
        serde_json::to_string(s).map_or(usize::MAX, |t| t.len()),
        max,
    )
}

fn stored_len(v: &Value, max: usize, total: &mut usize) -> Result<(), Unstorable> {
    match v {
        Value::Null | Value::Bool(_) => add(total, 5, max),
        Value::Number(n) => {
            let len = match n.as_f64().filter(|_| n.is_f64()) {
                Some(f) => format!("{f}").len(),
                None => n.to_string().len(),
            };
            add(total, len, max)
        }
        Value::String(s) => text_len(s, max, total),
        Value::Array(a) => {
            add(total, 2 + 2 * a.len(), max)?;
            a.iter().try_for_each(|x| stored_len(x, max, total))
        }
        Value::Object(m) => {
            add(total, 2 + 4 * m.len(), max)?;
            m.iter().try_for_each(|(k, x)| {
                text_len(k, max, total)?;
                stored_len(x, max, total)
            })
        }
    }
}
