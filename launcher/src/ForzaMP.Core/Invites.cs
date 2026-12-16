// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-or-later; see LICENSE.
using System.Text;

namespace ForzaMP.Core;

/// <summary>What the inviter is doing: the second line of an invite toast (INVITES.md §2).</summary>
public enum InviteActivity
{
    /// <summary>"Private lobby": the server named no activity (or one this launcher does not know).</summary>
    PrivateLobby,
    FreeRoam,
    CarMeet,
    RoadTrip,
    Race,
}

/// <summary>
/// An invite addressed to the player (INVITES.md §2, the inbox of §8.2). The time left is the server's own
/// <c>expiresAt − generatedAt</c>, so the PC's clock does not matter; the window counts it down from when it saw it.
/// </summary>
/// <param name="Id">The server's id (<c>[A-Za-z0-9:._-]</c>, at most 64 bytes).</param>
/// <param name="From">The inviter's gamertag.</param>
/// <param name="LobbyId">The lobby the invite is into, when the server said.</param>
/// <param name="ExpiresAt">When the invite lapses (the server's clock).</param>
/// <param name="GeneratedAt">When the server wrote this answer (the server's clock).</param>
public sealed record Invite(string Id, string From, InviteActivity Activity, string? LobbyId, DateTimeOffset ExpiresAt, DateTimeOffset GeneratedAt)
{
    /// <summary>The longest time left a prompt is given (a server that says more is capped).</summary>
    public const int MaxSeconds = 3600;

    /// <summary>The longest id and gamertag, in UTF-8 bytes.</summary>
    public const int MaxBytes = 64;

    /// <summary>The invited gamertag (the inbox's <c>to</c>).</summary>
    public string To { get; init; } = "";

    /// <summary>The leader allowed the player's ask (<c>kind: "allowed"</c>), rather than a member's invite.</summary>
    public bool Allowed { get; init; }

    /// <summary>The game the invite is for: the <c>X-Fi-Game</c> of the inbox that listed it (the inbox lists one game's invites); "" when not known.</summary>
    public string Game { get; init; } = "";

    /// <summary>The address of the server it is into, when the Identity Provider carried it; "" for the server in use.</summary>
    public string Server { get; init; } = "";

    /// <summary><see cref="Server"/> when it is not <paramref name="used"/>, the server in use; else "".</summary>
    public string OtherServer(string used) => Launcher.Audience(used) == Server ? "" : Server;

    /// <summary>One the player sent, to a friend who is not on this server: the Identity Provider tells them.</summary>
    public bool Away { get; init; }

    /// <summary>When it lapses on this PC's clock (set when the launcher read it: now + <see cref="SecondsLeft"/>); the pinned rows go then.</summary>
    public DateTimeOffset Until { get; init; } = DateTimeOffset.MaxValue;

    /// <summary>Whole seconds left when the server answered: <c>expiresAt − generatedAt</c>, 0..<see cref="MaxSeconds"/>.</summary>
    public int SecondsLeft => (int)Math.Clamp(Math.Floor((ExpiresAt - GeneratedAt).TotalSeconds), 0, MaxSeconds);

    /// <summary>A valid id: 1..64 bytes of <c>A-Z a-z 0-9 : . _ -</c>.</summary>
    public static bool ValidId(string? id) =>
        id is { Length: > 0 and <= MaxBytes } && id.All(c => char.IsAsciiLetterOrDigit(c) || c is ':' or '.' or '_' or '-');

    /// <summary>It may prompt (INVITES.md §2 "Which items prompt"): a valid id, a gamertag of at most 64 bytes, at least 1 s left.</summary>
    public bool Prompts => ValidId(Id) && From.Length > 0 && Encoding.UTF8.GetByteCount(From) <= MaxBytes && SecondsLeft >= 1;
}

/// <summary>An invite the player sent that waits for its answer (the inbox's <c>sent</c> list, CR-S106): its friend's row says "Invited".</summary>
public sealed record SentInvite(string To, string? LobbyId, DateTimeOffset ExpiresAt);

/// <summary>Someone asks to join the lobby the player leads (INVITES.md §3, "WANT TO JOIN YOUR LOBBY").</summary>
public sealed record JoinRequest(string Id, string From, DateTimeOffset ExpiresAt)
{
    /// <summary>When the server wrote the answer that carried it (the server's clock, as <see cref="ExpiresAt"/>).</summary>
    public DateTimeOffset GeneratedAt { get; init; }
}

/// <summary>
/// Invites and join requests (INVITES.md): the invites addressed to the player (each a hold-Y toast), the ones the player
/// sent (the "Invited" pills), the requests to join the player's lobby, and the friends an invite is being sent to now.
/// </summary>
public sealed record InvitesView(IReadOnlyList<Invite> Incoming, IReadOnlyList<SentInvite> Sent, IReadOnlyList<JoinRequest> Requests, IReadOnlyList<string> Sending)
{
    /// <summary>At most this many join requests are listed (INVITES.md §3).</summary>
    public const int MaxRequests = 8;

    /// <summary>At most this many invites are pinned at the top of a friends list.</summary>
    public const int MaxPinned = 8;

    public static InvitesView Empty { get; } = new([], [], [], []);

    /// <summary>
    /// The invites the player cannot accept from here (owner, 2026-11-24): into another game than the one played, or while no game
    /// session of that game holds a seat. Each is only the message "{name} is inviting you to play {game}" (no hold, no accept);
    /// <see cref="Incoming"/> holds the ones of the game being played (the hold-Y toasts). Both are pinned in the friends lists.
    /// </summary>
    public IReadOnlyList<Invite> Elsewhere { get; init; } = [];

    /// <summary>
    /// The invites that came through the Identity Provider, because the player was not on the inviter's server: said as
    /// <see cref="Elsewhere"/> ones are. Once the player is in that game on that server, its inbox lists the invite, to accept.
    /// </summary>
    public IReadOnlyList<Invite> Carried { get; init; } = [];

    /// <summary>Any list holds the invite <paramref name="id"/>.</summary>
    public bool Knows(string id) => Incoming.Concat(Elsewhere).Concat(Carried).Any(i => i.Id == id);

    /// <summary>
    /// What the friends lists pin at their top while valid (the launcher's friends panel, the overlay's Friends pane): every
    /// invite to the player that may prompt and has not lapsed on this PC's clock, the oldest first, at most <see cref="MaxPinned"/>.
    /// </summary>
    public IReadOnlyList<(Invite Invite, bool Acceptable)> Pinned(DateTimeOffset now) =>
        [.. Incoming.Where(i => i.Prompts && i.Until > now).Select(i => (i, true))
            .Concat(Elsewhere.Concat(Carried).Where(i => i.Prompts && i.Until > now).Select(i => (i, false)))
            .DistinctBy(p => p.Item1.Id)
            .OrderBy(p => p.Item1.Until).ThenBy(p => p.Item1.Id, StringComparer.Ordinal).Take(MaxPinned)];

    public bool IsSending(string name) => Sending.Any(n => string.Equals(n, name, StringComparison.OrdinalIgnoreCase));

    /// <summary>An unexpired invite of the player's waits for <paramref name="name"/>.</summary>
    public bool IsInvited(string name, DateTimeOffset now) =>
        Sent.Any(s => string.Equals(s.To, name, StringComparison.OrdinalIgnoreCase) && s.ExpiresAt > now);
}

/// <summary>How a friend's lobby can be joined (<c>lobby.joinable</c> of a friends-list entry, SEAT_API.md §5.1).</summary>
public enum FriendJoinable
{
    /// <summary>"request": a private lobby whose leader is the player's friend (Ask to join).</summary>
    Request,

    /// <summary>"open": an open lobby with a free seat (Join).</summary>
    Open,
}

/// <summary>The lobby a friend is in, where the server reveals it (SEAT_API.md §5.1 <c>lobby</c>).</summary>
public sealed record FriendLobby(string LobbyId, LobbyKind Kind, FriendJoinable Joinable)
{
    /// <summary>The lobby's activity (<c>freeroam</c>, <c>carmeet</c>, <c>roadtrip</c>, <c>race</c>), when the server said.</summary>
    public string? Activity { get; init; }

    /// <summary>The lobby's game (<c>X-Fi-Game</c> id, CR-S173), when the server said.</summary>
    public string? Game { get; init; }
}

/// <summary>
/// What a playing friend is doing (SEAT_API.md §5.1 <c>playing</c>, CR-S173): the game, and the mode when known (the lobby's
/// kind or activity while they hold a lobby seat, else what their launcher reported).
/// </summary>
/// <param name="Game">The <c>X-Fi-Game</c> id of the friend's game.</param>
/// <param name="Mode">One of <see cref="PlayingModes.All"/>; null when the server knows none (or sent one this launcher does not know).</param>
/// <param name="Since">When the shown mode began (or the friend started playing), by the server's clock; null when not read.</param>
public sealed record FriendPlaying(string Game, string? Mode, DateTimeOffset? Since);

/// <summary>The modes of SEAT_API.md §13 <c>PLAYING_MODES</c> (CR-S173): what a friends list shows, and what the launcher reports.</summary>
public static class PlayingModes
{
    public const string FreeRoam = "freeroam";
    public const string Solo = "solo";
    public const string RoadTrip = "roadtrip";
    public const string CarMeet = "carmeet";
    public const string Race = "race";
    public const string Private = "private";
    public const string Menus = "menus";

    public static IReadOnlyList<string> All { get; } = [FreeRoam, Solo, RoadTrip, CarMeet, Race, Private, Menus];

    /// <summary>The mode itself when it is one of <see cref="All"/>; null otherwise (unknown modes are never shown or sent).</summary>
    public static string? Known(string? mode) => mode is not null && All.Contains(mode, StringComparer.Ordinal) ? mode : null;
}

/// <summary>The games a friends list and an invite name (<c>X-Fi-Game</c> ids): the short label ("FH2") and the full name.</summary>
public static class GameLabels
{
    public const string Fh2 = "fh2";
    public const string Fm5 = "fm5";
    public const string Fh3 = "fh3";

    private static readonly Dictionary<string, string> Names = new(StringComparer.OrdinalIgnoreCase)
    {
        [Fh2] = "Forza Horizon 2",
        [Fm5] = "Forza Motorsport 5",
        [Fh3] = "Forza Horizon 3",
    };

    /// <summary>"FH2", "FM5": the id in capitals (any id, so a new game still reads).</summary>
    public static string Abbreviation(string game) => (game ?? "").Trim().ToUpperInvariant();

    /// <summary>"Forza Horizon 2": the installed game's own name when the launcher knows it, else the known one, else <see cref="Abbreviation"/>.</summary>
    public static string Name(string game, IEnumerable<Targets.TargetGame>? installed = null) =>
        installed?.FirstOrDefault(g => string.Equals(g.GameKey, game, StringComparison.OrdinalIgnoreCase))?.Name is { Length: > 0 } own ? own
        : Names.TryGetValue(game ?? "", out var name) ? name
        : Abbreviation(game ?? "");
}

/// <summary>
/// The friend's line under their name in the friends lists (the launcher's friends panel, the overlay's Friends pane; owner,
/// 2026-11-24): "FH2 · Free Roam", "FH2 · Single Player", "FM5 · Private Lobby", "FH2 · Menus"; "Playing FH2" while the mode is
/// not known; "Online", "Offline". In the player's language (<see cref="Strings"/>).
/// </summary>
public static class FriendPresence
{
    public static string Text(Friend friend)
    {
        ArgumentNullException.ThrowIfNull(friend);
        switch (friend.State)
        {
            case FriendState.Offline:
                return Strings.T("friends.offline");
            case FriendState.Online:
                return Strings.T("friends.online");
        }
        var game = friend.Playing?.Game is { Length: > 0 } g ? g : friend.Lobby?.Game;
        var mode = PlayingModes.Known(friend.Playing?.Mode);
        if (game is not { Length: > 0 })
        {
            // a server without CR-S173: "Playing", with the kind of lobby when it says
            var playing = Strings.T("friends.playing");
            return friend.Lobby is { } lobby ? playing + " · " + Strings.T(lobby.Kind == LobbyKind.Private ? "overlay.lobby.private" : "overlay.lobby.open") : playing;
        }
        return mode is null
            ? Strings.F("friends.presence.game", ("game", GameLabels.Abbreviation(game)))
            : Strings.F("friends.presence.game_mode", ("game", GameLabels.Abbreviation(game)), ("mode", Strings.T("friends.presence.mode." + mode)));
    }
}

/// <summary>Why a friend cannot be invited into the player's lobby (the server says; INVITES.md §1 "Can't join").</summary>
public enum FriendExclusion
{
    None,

    /// <summary>"Not allowed by Who can join".</summary>
    WhoCanJoin,

    /// <summary>"Cannot join this lobby".</summary>
    CannotJoin,
}

/// <summary>A friend row's Invite pill (INVITES.md §1, the first match wins).</summary>
public enum InviteRowState
{
    /// <summary>The player leads no private lobby: "No lobby".</summary>
    NoLobby,

    /// <summary>The friend is in the player's lobby already.</summary>
    InLobby,

    /// <summary>An invite of the player's waits for them.</summary>
    Invited,

    /// <summary>An invite is being sent to them now.</summary>
    Sending,

    Offline,

    /// <summary>Who can join excludes them, or they cannot join: "Can't join".</summary>
    CantJoin,

    /// <summary>"Invite": the only state that sends.</summary>
    Available,
}

/// <summary>What X does on a friend row (INVITES.md §3).</summary>
public enum FriendJoinAction
{
    /// <summary>"That friend is not in a world you can join".</summary>
    None,

    /// <summary>An open lobby with a free seat: join directly.</summary>
    Join,

    /// <summary>A private lobby: ask its leader.</summary>
    AskToJoin,
}

/// <summary>
/// The invite and join rules (INVITES.md §1 and §3, with the owner's rules of 2026-11-24), decided from the views (no server call),
/// so a button is never shown that the server would then refuse:
/// <list type="bullet">
/// <item>Only the overlay (the player is in the game) offers Invite and Join; the launcher's own window offers neither.</item>
/// <item>Invite: in an FM5 private lobby (its leader), in an FH2 lobby of any kind (an open one: any member; a private one: its
/// leader, as the server says, <c>NOT_LEADER</c>), or in an FH3 open lobby (FH3 is free roam only, with no private lobbies; owner,
/// 2026-12-04).</item>
/// <item>Join on a friend: the friend's <c>lobby</c> ref says it can be joined (<c>joinable</c>), it is of the game being played, and
/// it is a lobby kind its game invites into (above); only while the player's game session holds a seat.</item>
/// </list>
/// </summary>
public static class InviteRules
{
    /// <summary>The lobby kinds each game invites into and joins (open, private); a game not listed: none.</summary>
    private static readonly Dictionary<string, (bool Open, bool Private)> Kinds = new(StringComparer.OrdinalIgnoreCase)
    {
        [GameLabels.Fh2] = (true, true),
        [GameLabels.Fm5] = (false, true),
        [GameLabels.Fh3] = (true, false),
    };

    /// <summary>A lobby of <paramref name="game"/> of that kind takes invites and joins.</summary>
    private static bool Allows(string? game, bool isPrivate) =>
        Kinds.TryGetValue(game ?? "", out var kinds) && (isPrivate ? kinds.Private : kinds.Open);

    /// <summary>
    /// The Invite button is shown (the Lobby pane's Invite Friends): the player is in a lobby of a kind its game invites into
    /// (<see cref="Kinds"/>; <paramref name="game"/>: the game being played). Greyed, with the reason, where <see cref="CanInvite"/> says no.
    /// </summary>
    public static bool InviteShown(LobbyView lobby, string? game)
    {
        ArgumentNullException.ThrowIfNull(lobby);
        return lobby.InLobby && Allows(game, lobby.IsPrivate);
    }

    /// <summary>The player can invite now: <see cref="InviteShown"/>, and a private lobby is theirs to lead (the server's rule).</summary>
    public static bool CanInvite(LobbyView lobby, string? game) => InviteShown(lobby, game) && (!lobby.IsPrivate || lobby.IsLeader);

    /// <summary>
    /// Join with a PIN is offered: a game session holds a seat, the game played has private lobbies (<see cref="Kinds"/>), and the
    /// player is in none now (an open lobby is fine: the join moves them).
    /// </summary>
    public static bool PinShown(LobbyView lobby, bool seated, string? game)
    {
        ArgumentNullException.ThrowIfNull(lobby);
        return seated && !lobby.IsPrivate && Allows(game, isPrivate: true);
    }

    private static bool Is(string? game, string key) => string.Equals(game, key, StringComparison.OrdinalIgnoreCase);

    /// <summary>The Invite pill of <paramref name="friend"/> in the overlay (<paramref name="game"/>: the game being played).</summary>
    public static InviteRowState RowState(Friend friend, LobbyView lobby, InvitesView invites, DateTimeOffset now, string? game)
    {
        ArgumentNullException.ThrowIfNull(friend);
        ArgumentNullException.ThrowIfNull(lobby);
        ArgumentNullException.ThrowIfNull(invites);
        if (!CanInvite(lobby, game))
        {
            return InviteRowState.NoLobby;
        }
        if (lobby.Players.Any(p => string.Equals(p.Gamertag, friend.Name, StringComparison.OrdinalIgnoreCase)))
        {
            return InviteRowState.InLobby;
        }
        if (invites.IsInvited(friend.Name, now))
        {
            return InviteRowState.Invited;
        }
        if (invites.IsSending(friend.Name))
        {
            return InviteRowState.Sending;
        }
        if (friend.State == FriendState.Offline)
        {
            return InviteRowState.Offline;
        }
        return friend.Excluded != FriendExclusion.None ? InviteRowState.CantJoin : InviteRowState.Available;
    }

    /// <summary>
    /// What X on <paramref name="friend"/> does in the overlay: join an open lobby, ask a private one, or nothing. Something only
    /// when the friend's <c>lobby</c> ref says it can be joined, it is of <paramref name="game"/> (the game being played: another
    /// game's lobby is refused, <c>GAME_MISMATCH</c>), and it is a lobby kind its game joins (<see cref="Kinds"/>); and only while the
    /// player is <paramref name="seated"/> (a game session holds a seat: the server takes no lobby action before, <c>SESSION_REQUIRED</c>).
    /// The lobby's game is the ref's <c>game</c>, else the friend's <c>playing.game</c>; neither: nothing (it is not known to work).
    /// </summary>
    public static FriendJoinAction JoinAction(Friend friend, bool seated, string? game)
    {
        ArgumentNullException.ThrowIfNull(friend);
        if (!seated || friend.State == FriendState.Offline || friend.Lobby is not { } lobby)
        {
            return FriendJoinAction.None;
        }
        var lobbyGame = lobby.Game is { Length: > 0 } g ? g : friend.Playing?.Game;
        if (lobbyGame is not { Length: > 0 } || !Is(lobbyGame, game ?? ""))
        {
            return FriendJoinAction.None;
        }
        if (!Allows(lobbyGame, lobby.Kind == LobbyKind.Private))
        {
            return FriendJoinAction.None;
        }
        return lobby.Joinable switch
        {
            FriendJoinable.Open => FriendJoinAction.Join,
            FriendJoinable.Request => FriendJoinAction.AskToJoin,
            _ => FriendJoinAction.None,
        };
    }

    /// <summary>
    /// An invite the player can take from here: the hold-Y toast and the overlay's Accept (owner, 2026-11-24). Only one into the
    /// game being played (<paramref name="game"/>) while its session holds a seat; any other is only "{name} is inviting you to play {game}".
    /// </summary>
    public static bool Acceptable(Invite invite, bool seated, string? game)
    {
        ArgumentNullException.ThrowIfNull(invite);
        return seated && invite.Game.Length > 0 && Is(invite.Game, game ?? "");
    }
}
