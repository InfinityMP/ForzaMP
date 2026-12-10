// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-or-later; see LICENSE.
using ForzaMP.Core;
using CoreStrings = ForzaMP.Core.Strings;

namespace ForzaMP.App.Design;

/// <summary>Which lobby the demo is in (<c>--state in-lobby | private-lobby | private-guest | no-lobby</c>).</summary>
public enum DemoLobby
{
    /// <summary>None: seated, in no lobby (lobbies are made and found in the game: the overlay only says so).</summary>
    None,

    /// <summary>"Sunset Free Roam", an open lobby, while the overlay is open or a demo game runs (as the real roster poll).</summary>
    Official,

    /// <summary>The player's own private lobby: they lead it, so they can invite and get join requests.</summary>
    PrivateLeader,

    /// <summary>Someone else's private lobby: Invite Friends is greyed.</summary>
    PrivateGuest,
}

/// <summary>
/// The demo's lobby (the overlay's Lobby entry): "Sunset Free Roam", 6 of 12, with the player, a friend, someone who
/// asked to be a friend, someone the player asked and one nobody knows. Who is a friend follows the demo's friends list.
/// As the real launcher it is there only while the overlay is open or a game runs (<c>--state in-lobby</c>: always), so the
/// quiet rule of the toasts holds then too.
/// </summary>
public sealed partial class DesignLauncher
{
    private static readonly string[] LobbyRoster = ["Alex", "Luna", "Nico", "Carol", "Shellshock", "Juniper"];

    /// <summary>The private lobby's roster: its host first (the player, or Juniper when the player is a guest).</summary>
    private static readonly string[] PrivateRoster = ["Alex", "Luna", "Shellshock"];

    private DemoLobby _lobbyKind = DemoLobby.Official;
    private bool _alwaysInLobby;

    /// <summary>The demo's lobby now (<c>--state private-lobby</c> and the others). A lobby seat needs a seated game session: the demo is seated.</summary>
    public void PretendLobby(DemoLobby kind, bool always) => Change(() =>
    {
        (_lobbyKind, _alwaysInLobby) = (kind, always);
        Session = new SessionView(SessionState.Running, SeatPhase.Seated, 0, true, false, CoreStrings.SeatedHaveFun, "good");
    });

    public LobbyView Lobby
    {
        get
        {
            if (string.IsNullOrWhiteSpace(Settings.Server) || !Profile.SignedIn || _lobbyKind == DemoLobby.None || !(_alwaysInLobby || OverlayBridge.IsOpen || RunningGame is not null || Session.GameRunning))
            {
                return LobbyView.None;
            }
            lock (_gate)
            {
                var me = Settings.Name;
                var roster = _lobbyKind == DemoLobby.Official ? LobbyRoster
                    : _lobbyKind == DemoLobby.PrivateLeader ? PrivateRoster
                    : ["Juniper", .. PrivateRoster];
                var players = roster.Where(p => !_kicked.Contains(p)).Select(p =>
                {
                    var you = string.Equals(p, "Alex", StringComparison.Ordinal);
                    var name = you ? me : p;
                    return new LobbyPlayer(name, you, you ? LobbyFriendState.None : RelationOf(name));
                }).ToList();
                return _lobbyKind == DemoLobby.Official
                    ? new LobbyView(true, _openLobby.Id, _openLobby.Id == "demo-lobby-1" ? "Sunset Free Roam" : null, LobbyKind.Open, 12, players) { Activity = _openLobby.Activity }
                    : new LobbyView(true, "demo-private-1", _lobbyKind == DemoLobby.PrivateLeader ? _privateName ?? $"{me}'s lobby" : "Juniper's lobby", LobbyKind.Private, 8, players)
                    {
                        Activity = "freeroam",
                        Leader = players[0].Gamertag, // the leader comes first
                        Pin = "048291",
                    };
            }
        }
    }

    /// <summary>The open lobby the demo is in (<see cref="DemoLobby.Official"/>).</summary>
    private readonly (string Id, string Activity) _openLobby = ("demo-lobby-1", "freeroam");

    /// <summary>The game the demo plays (<c>--game fm5</c>: FM5's rules for Invite and Join).</summary>
    public string DemoGame { get; set; } = "fh2";

    public string? SessionGame => Session.Seated ? DemoGame : null;

    /// <summary>The name the player gave their private lobby (null: "{name}'s lobby").</summary>
    private string? _privateName;

    /// <summary>Who the player removed from their lobby (barred for its life).</summary>
    private readonly HashSet<string> _kicked = new(StringComparer.OrdinalIgnoreCase);

    public async Task SetLobbyAsync(string? name, bool? invitedOnly)
    {
        await Pause(300).ConfigureAwait(false);
        if (!Lobby.IsLeader)
        {
            Notice(Notices.Invite("private_not_leader"));
            return;
        }
        if (name is not null)
        {
            Change(() => _privateName = name);
        }
    }

    /// <summary>The demo's one private lobby is Juniper's; any PIN but its own is unknown.</summary>
    public async Task JoinByPinAsync(string pin)
    {
        await Pause(300).ConfigureAwait(false);
        if (pin != "048291")
        {
            Notice(Notices.PinRefusal(LobbyPin.Valid(pin) ? "PIN_UNKNOWN" : null));
            return;
        }
        Change(() => _lobbyKind = DemoLobby.PrivateGuest);
        Notice(Notices.Lobby("move_invite"));
    }

    public async Task LeaveLobbyAsync()
    {
        await Pause(300).ConfigureAwait(false);
        Change(() => _lobbyKind = DemoLobby.None);
    }

    public async Task KickAsync(string gamertag)
    {
        await Pause(300).ConfigureAwait(false);
        if (!Lobby.IsLeader)
        {
            Notice(Notices.Lobby("join_not_leader", gamertag));
            return;
        }
        Change(() => _kicked.Add(gamertag));
    }

    private LobbyFriendState RelationOf(string name) =>
        Friends.Friends.Any(f => string.Equals(f.Name, name, StringComparison.OrdinalIgnoreCase)) ? LobbyFriendState.Friend
        : Friends.Outgoing.Any(r => string.Equals(r.Name, name, StringComparison.OrdinalIgnoreCase)) ? LobbyFriendState.RequestSent
        : Friends.Incoming.Any(r => string.Equals(r.Name, name, StringComparison.OrdinalIgnoreCase)) ? LobbyFriendState.WantsToBeFriend
        : LobbyFriendState.None;
}
