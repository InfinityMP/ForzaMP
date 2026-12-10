// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-or-later; see LICENSE.
namespace ForzaMP.Core;

/// <summary>Who a player of the lobby is to the player (<c>friendState</c> of <c>GET /seat/v1/lobby</c>).</summary>
public enum LobbyFriendState
{
    /// <summary>Nobody yet ("none"): "Add friend" is offered.</summary>
    None,

    /// <summary>A friend ("friend").</summary>
    Friend,

    /// <summary>The player asked them to be friends; no answer yet ("requestSent").</summary>
    RequestSent,

    /// <summary>They asked the player ("wantsToBeFriend"): "Accept request" is offered.</summary>
    WantsToBeFriend,
}

/// <summary>What kind of lobby it is (<c>kind</c>, SEAT_API.md §14): every lobby runs on the server.</summary>
public enum LobbyKind
{
    /// <summary>"open": one the server keeps per game and activity; anyone seated in that game joins; no leader.</summary>
    Open,

    /// <summary>"private": made by a player, who leads it; one joins by an invite or an ask the leader allows.</summary>
    Private,
}

/// <summary>A player of the lobby the player is in (<see cref="LobbyView.Players"/>).</summary>
/// <param name="Gamertag">Their gamertag (the server's).</param>
/// <param name="IsYou">The player themself (the server's).</param>
/// <param name="FriendState">Who they are to the player (the server's).</param>
public sealed record LobbyPlayer(string Gamertag, bool IsYou, LobbyFriendState FriendState)
{
    /// <summary>
    /// Their XUID for the roster's game (decimal, SEAT_API.md §5.3 <c>xuid</c>, CR-S176): how the game's own PLAYER DETAILS names
    /// them to the overlay; null from an older server.
    /// </summary>
    public string? Xuid { get; init; }
}

/// <summary>The shape of a private lobby's PIN.</summary>
public static class LobbyPin
{
    public const int Length = 6;

    public static bool Valid(string? pin) => pin is { Length: Length } && pin.All(char.IsAsciiDigit);

    /// <summary>"048 291": how a page shows it.</summary>
    public static string Spaced(string pin) => Valid(pin) ? pin[..3] + " " + pin[3..] : "";
}

/// <summary>The player's lobby seat ended (<c>ended</c> of the roster, for 60 s): <paramref name="Reason"/> is <c>left</c>, <c>kicked</c>, <c>lobby_ended</c> or <c>expired</c>.</summary>
public sealed record LobbyEnded(string LobbyId, string Reason, DateTimeOffset At)
{
    /// <summary>With <c>kicked</c>: <c>leader</c> or <c>operator</c> (the server's host); null when the server did not say (CR-S166).</summary>
    public string? By { get; init; }
}

/// <summary>A lobby as the lobby routes list it (SEAT_API.md §15.1).</summary>
/// <param name="Activity">Fixed for its life: <c>freeroam</c>, <c>carmeet</c>, <c>roadtrip</c> (fh2), <c>race</c> (fm5).</param>
/// <param name="Name">A private lobby's name, when it has one.</param>
/// <param name="Leader">A private lobby's leader.</param>
/// <param name="Players">Seated plus reserved.</param>
/// <param name="WhoCanJoin">A private lobby's <c>friends</c> or <c>invited</c>.</param>
public sealed record LobbyEntry(string LobbyId, string Game, LobbyKind Kind, string? Activity, string? Name, string? Leader, int Players, int Capacity, bool InProgress,
    string? WhoCanJoin);

/// <summary>
/// The server lobby the player is in, for the overlay's Lobby entry (<see cref="ILauncher.Lobby"/>): the shape of the
/// server's <c>GET /seat/v1/lobby</c> (SEAT_API.md §5.3). The seat itself (what the hook moves the game in with) is not part
/// of it: it holds a secret.
/// </summary>
/// <param name="InLobby">The player is in a lobby of a server now; false: none of the rest means anything (but <see cref="Ended"/>).</param>
/// <param name="LobbyId">The server's id of the lobby, when it gave one.</param>
/// <param name="Name">The lobby's name, when it has one (private lobbies).</param>
/// <param name="Kind">Open or private, when the server said.</param>
/// <param name="Capacity">How many players it takes, when known.</param>
public sealed record LobbyView(bool InLobby, string? LobbyId, string? Name, LobbyKind? Kind, int? Capacity, IReadOnlyList<LobbyPlayer> Players)
{
    /// <summary>Not in a lobby.</summary>
    public static LobbyView None { get; } = new(false, null, null, null, null, []);

    /// <summary>A private lobby's <c>friends</c> or <c>invited</c>, as the roster says (CR-S166); null for an open lobby or an older server.</summary>
    public string? WhoCanJoin { get; init; }

    /// <summary>
    /// A private lobby's PIN (6 digits, made by the server; the roster gives it to its members only): who types it joins. Null for an
    /// open lobby or an older server. It opens the lobby: never logged (<see cref="PrintMembers"/> leaves it out).
    /// </summary>
    public string? Pin { get; init; }

    /// <summary>The lobby's activity (<c>freeroam</c>, <c>carmeet</c>, <c>roadtrip</c>, <c>race</c>), when the server said.</summary>
    public string? Activity { get; init; }

    /// <summary>A private lobby's leader (the server's <c>leader</c>); null for an open lobby.</summary>
    public string? Leader { get; init; }

    /// <summary>The player's last seat ended, for a minute after (why: <see cref="LobbyEnded.Reason"/>).</summary>
    public LobbyEnded? Ended { get; init; }

    /// <summary>A player's private lobby.</summary>
    public bool IsPrivate => InLobby && Kind == LobbyKind.Private;

    /// <summary>The player leads it: the server's <c>leader</c> is the player's own row.</summary>
    public bool IsLeader => IsPrivate && Leader is { } leader
        && Players.Any(p => p.IsYou && string.Equals(p.Gamertag, leader, StringComparison.OrdinalIgnoreCase));

    /// <summary>What <c>ToString</c> says of it: never the PIN.</summary>
    private bool PrintMembers(System.Text.StringBuilder text)
    {
        text.Append(System.Globalization.CultureInfo.InvariantCulture, $"{LobbyId}, {Kind}, {Activity}, {Players.Count} of {Capacity}");
        return true;
    }

    // Records compare their lists by reference: two rosters with the same players are the same view.
    public bool Equals(LobbyView? other) =>
        other is not null && InLobby == other.InLobby && LobbyId == other.LobbyId && Name == other.Name && Kind == other.Kind && Capacity == other.Capacity
        && Activity == other.Activity && Leader == other.Leader && Pin == other.Pin && WhoCanJoin == other.WhoCanJoin && Ended == other.Ended && Players.SequenceEqual(other.Players);

    public override int GetHashCode() => HashCode.Combine(InLobby, LobbyId, Name, Kind, Capacity, Leader, Players.Count);
}
