//! The lobby roster and a friend's visible lobby (SEAT_API.md §5.1, §5.3; CR-S154, v1.5 CR-S158):
//! read from the hub's lobbies, gamertags only, plus the caller's own seat (§15.4). The caller
//! decides friendship from the registry (lock order: registry, then hub; neither is held across
//! the other here).
//!
//! v1.5 kinds: a lobby the server's engine keeps for anyone is `open`; a lobby with a leader is
//! `private` (a player-hosted `/vm/v1` lobby, kept until M3 deletes those routes, shows as a
//! private lobby led by its host).

use super::{Hub, LobbyState, Member, Role, SEC};

/// How long the roster shows a seat that ended (SEAT_API.md §5.3).
const ROSTER_ENDED_SECS: i64 = 60;

/// The caller's own seat, as §15.4 shows it (the route adds the UDP endpoint).
pub struct SeatFacts {
    /// The name key of the seat's player.
    pub name: String,
    /// The lobby's game.
    pub game: String,
    /// `reserved` or `seated`.
    pub state: &'static str,
    /// The grant's id.
    pub grant_id: String,
    /// Standard padded base64 of the seat's FIUP key (a secret).
    pub udp_key: String,
    /// The FIUP header's host field (decimal).
    pub host_xuid: String,
    /// While reserved: when it is released unused (Unix ms).
    pub expires_ms: Option<i64>,
    /// CR-S174: the in-game private session the lobby was created from (scid, template, name as
    /// the game named them).
    pub game_session: Option<(String, String, String)>,
}

/// The caller's lobby, as the roster shows it.
pub struct RosterView {
    /// The lobby.
    pub id: String,
    /// A private lobby's name.
    pub name: Option<String>,
    /// `open` or `private`.
    pub kind: &'static str,
    /// The lobby's activity.
    pub activity: String,
    /// Its seats.
    pub capacity: u32,
    /// Private only: the leader's gamertag.
    pub leader: Option<String>,
    /// Private only: `friends` or `invited` (CR-S166).
    pub who_can_join: Option<&'static str>,
    /// A private lobby's PIN (members only).
    pub pin: Option<fi_protocol::seat::LobbyPin>,
    /// (name key, gamertag): the leader first (private), then the members in seat order.
    pub players: Vec<(String, String)>,
    /// The caller's seat (absent for a `/vm/v1` host, which holds no seat).
    pub seat: Option<SeatFacts>,
}

/// A friend's lobby before the caller's friendship with its leader is known.
pub struct FriendLobby {
    /// The lobby.
    pub id: String,
    /// The lobby's game (CR-S173).
    pub game: String,
    /// `open` or `private`.
    pub kind: &'static str,
    /// The lobby's activity.
    pub activity: String,
    /// `None` for an open lobby; the leader's name key for a private one.
    pub leader: Option<String>,
    /// A private lobby lets the leader's friends ask (`whoCanJoin: friends`).
    pub friends_may_ask: bool,
}

/// What a playing friend is doing (SEAT_API.md §5.1 `playing`, CR-S173).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FriendActivityView {
    /// The seated session's game, else the lobby's.
    pub game: String,
    /// One of `PLAYING_MODES`: the lobby's, else the launcher's report.
    pub mode: Option<String>,
    /// When the shown mode (without one: playing) began (Unix ms).
    pub since_ms: i64,
}

/// The caller's last seat, for 60 s after it ended (§15.5).
pub struct EndedView {
    /// The lobby.
    pub lobby_id: String,
    /// `left`, `kicked`, `lobby_ended` or `expired`.
    pub reason: &'static str,
    /// With `kicked`: `leader` or `operator` (CR-S166).
    pub by: Option<&'static str>,
    /// When (Unix ms).
    pub at_ms: i64,
}

impl LobbyState {
    /// `open` or `private` (SEAT_API.md v1.5 §14).
    pub(super) fn kind(&self) -> &'static str {
        if self.host.is_some() || self.private.is_some() {
            "private"
        } else {
            "open"
        }
    }

    /// The leader's name key: a private lobby's leader, or a `/vm/v1` lobby's host.
    pub(super) fn leader_key(&self) -> Option<&str> {
        self.host
            .as_ref()
            .map(|h| h.key.as_str())
            .or_else(|| self.private.as_ref().map(|p| p.leader.as_str()))
    }

    /// The leader's gamertag.
    pub(super) fn leader_gamertag(&self) -> Option<String> {
        if let Some(h) = &self.host {
            return Some(h.gamertag.clone());
        }
        let leader = self.private.as_ref()?.leader.as_str();
        self.members
            .iter()
            .find(|m| m.who.key == leader)
            .map(|m| m.who.gamertag.clone())
    }

    /// The FIUP host field of this lobby (decimal).
    pub(super) fn host_xuid(&self) -> String {
        crate::grant::host_field(
            self.host.as_ref().map(|h| h.xuid.as_str()),
            self.official.as_deref(),
        )
        .unwrap_or_default()
    }

    /// `m`'s seat as §15.4 shows it.
    pub(super) fn seat_facts(&self, m: &Member) -> SeatFacts {
        let reserved = m.role == Role::Reserved;
        SeatFacts {
            name: m.who.key.clone(),
            game: self.game.clone(),
            state: if reserved { "reserved" } else { "seated" },
            grant_id: m.grant_id.clone(),
            udp_key: fi_auth::b64::std_encode(&m.proof.0),
            host_xuid: self.host_xuid(),
            expires_ms: reserved.then(|| m.expires_ms.min(m.hold_until_ms)),
            game_session: self
                .private
                .as_ref()
                .and_then(|p| p.game_session.as_ref())
                .map(|g| (g.scid.clone(), g.template.clone(), g.name.clone())),
        }
    }

    /// (name key, gamertag) of everyone in it: the leader first, then the members in seat order.
    pub(super) fn roster_players(&self) -> Vec<(String, String)> {
        let mut players: Vec<(String, String)> = self
            .host
            .iter()
            .map(|h| (h.key.clone(), h.gamertag.clone()))
            .collect();
        let leader = self.private.as_ref().map(|p| p.leader.as_str());
        if let Some(l) = leader
            && let Some(m) = self.members.iter().find(|m| m.who.key == l)
        {
            players.push((m.who.key.clone(), m.who.gamertag.clone()));
        }
        players.extend(
            self.members
                .iter()
                .filter(|m| Some(m.who.key.as_str()) != leader)
                .map(|m| (m.who.key.clone(), m.who.gamertag.clone())),
        );
        players
    }
}

impl Hub {
    fn lobby_id_of(&self, key: &str) -> Option<&String> {
        self.hosting.get(key).or_else(|| self.seat_of.get(key))
    }

    /// `GET /seat/v1/lobby`: the lobby `key` holds a seat in (or hosts over `/vm/v1`).
    pub fn roster(&self, key: &str) -> Option<RosterView> {
        let l = self.lobbies.get(self.lobby_id_of(key)?)?;
        let seat = l
            .members
            .iter()
            .find(|m| m.who.key == key)
            .map(|m| l.seat_facts(m));
        Some(RosterView {
            id: l.id.clone(),
            name: if l.kind() == "private" {
                l.name.clone()
            } else {
                None
            },
            kind: l.kind(),
            activity: l.activity.clone(),
            capacity: l.seats,
            leader: l.leader_gamertag(),
            who_can_join: l.private.as_ref().map(|p| p.who_can_join),
            pin: l.private.as_ref().map(|p| p.pin.clone()),
            players: l.roster_players(),
            seat,
        })
    }

    /// The seat of `key` that ended within the last 60 s, when it holds none now.
    pub fn roster_ended(&self, key: &str, now: i64) -> Option<EndedView> {
        if self.lobby_id_of(key).is_some() {
            return None;
        }
        let (e, at) = self.ended.get(key)?;
        if now > at + ROSTER_ENDED_SECS * SEC {
            return None;
        }
        let reason = match e.reason.as_str() {
            "kicked" => "kicked",
            "expired" => "expired",
            "lobby_ended" => "lobby_ended",
            _ => "left",
        };
        let by = (reason == "kicked").then(|| {
            if self.ended_by_operator.contains(key) {
                "operator"
            } else {
                "leader"
            }
        });
        Some(EndedView {
            lobby_id: e.lobby_id.clone(),
            reason,
            by,
            at_ms: *at,
        })
    }

    /// What `friend` is doing while it plays (a seated session or a lobby seat), `None` otherwise.
    /// The lobby wins: private → `private`, open → its activity; else the session's report.
    pub fn friend_activity(&self, friend: &str) -> Option<FriendActivityView> {
        let session = self.seated_session(friend);
        let lobby = self
            .lobby_id_of(friend)
            .and_then(|id| self.lobbies.get(id))
            .map(|l| {
                let seat_ms = l
                    .members
                    .iter()
                    .find(|m| m.who.key == friend)
                    .map_or(l.created_ms, |m| m.since_ms);
                let mode = if l.kind() == "private" {
                    "private".to_owned()
                } else {
                    l.activity.clone()
                };
                (l.game.clone(), mode, seat_ms.max(l.activity_ms))
            });
        match (session, lobby) {
            (_, Some((lobby_game, mode, since_ms))) => Some(FriendActivityView {
                game: session.map_or(lobby_game, |(g, _, _)| g.to_owned()),
                mode: Some(mode),
                since_ms,
            }),
            (Some((game, seated_ms, reported)), None) => Some(match reported {
                Some((mode, at)) => FriendActivityView {
                    game: game.to_owned(),
                    mode: Some(mode.to_owned()),
                    since_ms: at,
                },
                None => FriendActivityView {
                    game: game.to_owned(),
                    mode: None,
                    since_ms: seated_ms,
                },
            }),
            (None, None) => None,
        }
    }

    /// The lobby `friend` sits in (or hosts), when `caller` could open it: not full, the caller
    /// not barred. The route still checks a private lobby's leader is the caller's friend.
    pub fn friend_lobby(&self, friend: &str, caller: &str) -> Option<FriendLobby> {
        let l = self.lobbies.get(self.lobby_id_of(friend)?)?;
        if l.full() || l.barred.contains(caller) || self.is_group(&l.id) {
            return None;
        }
        Some(FriendLobby {
            id: l.id.clone(),
            game: l.game.clone(),
            kind: l.kind(),
            activity: l.activity.clone(),
            leader: l.leader_key().map(str::to_owned),
            friends_may_ask: l
                .private
                .as_ref()
                .is_none_or(|p| p.who_can_join == "friends"),
        })
    }
}
