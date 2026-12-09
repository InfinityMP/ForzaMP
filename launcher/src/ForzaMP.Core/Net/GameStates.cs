// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-or-later; see LICENSE.
using System.Globalization;
using System.Text.Json;

namespace ForzaMP.Core.Net;

/// <summary>
/// What the game is doing, as the hook says (<c>POST /local/v1/game/state</c>, HOOK.md §4.2 A3; docs/contracts/LAUNCHER_API.md
/// "Game state"). Every field is the hook's reading of the title's own screens; <see cref="Mode"/> is what the friends lists show
/// (SEAT_API.md §10.6: the launcher reports it for the session).
/// </summary>
/// <param name="Game">The title (<c>fh2</c>, <c>fm5</c>): the <c>X-Fi-Game</c> id.</param>
/// <param name="Loaded">The title is past its start (a profile is loaded).</param>
/// <param name="Screen">The title's raw screen id (FH2: RichPresence; FM5: the top-screen chain); -1 when not known.</param>
/// <param name="Racing">A race screen is up (FH2 4-8 and 18; FM5 98 and 68).</param>
/// <param name="Activity">The hook's raw name of what the title is in ("" when none).</param>
/// <param name="InEvent">A Road Trip, a car meet or a race: the game cannot be moved now.</param>
/// <param name="CanAcceptInvite">The title takes an invite on this screen (FM5's hoppers, FH2's free roam).</param>
/// <param name="LobbyKind">The title's own online session: <c>open</c>, <c>private</c>, or "" (none).</param>
/// <param name="Matchmaking">The title's own matchmaking is in flight.</param>
/// <param name="Mode">One of <see cref="PlayingModes.All"/>; null when the hook does not know (then nothing is reported).</param>
public sealed record GameState(string Game, bool Loaded, int Screen, bool Racing, string Activity, bool InEvent, bool CanAcceptInvite, string LobbyKind,
    bool Matchmaking, string? Mode);

/// <summary>
/// The hook's <c>POST /local/v1/game/state</c>: the last state it posted, and when. It posts on every change and at least every
/// 10 s; a state not posted again within <see cref="Stale"/> is no longer believed (<see cref="Current"/> is null), so a game
/// that went quiet (paused by the system, ended, the hook gone) reports nothing more.
/// </summary>
internal sealed class GameStates(TimeProvider clock)
{
    /// <summary>A state older than this is not believed (the hook posts at least every 10 s).</summary>
    public static readonly TimeSpan Stale = TimeSpan.FromSeconds(30);

    private readonly Lock _gate = new();
    private GameState? _last;
    private long _at;

    /// <summary>A state the hook posted that differs from the one before (any thread).</summary>
    public event Action<GameState>? Changed;

    /// <summary>The last state the hook posted, while it is fresh (within <see cref="Stale"/>); null otherwise.</summary>
    public GameState? Current
    {
        get
        {
            lock (_gate)
            {
                return _last is not null && clock.GetElapsedTime(_at) < Stale ? _last : null;
            }
        }
    }

    /// <summary>
    /// The body as a state: <c>game</c> is required (1-16 of <c>a-z 0-9</c>); a <c>mode</c> outside <c>PLAYING_MODES</c> is read as
    /// none, so it is never reported; the rest default (false, -1, "") when absent. Null: not a state.
    /// </summary>
    internal static GameState? Parse(JsonElement? v)
    {
        if (v is not { ValueKind: JsonValueKind.Object } || v.At("game").Str() is not { Length: > 0 and <= 16 } game
            || !game.All(c => c is >= 'a' and <= 'z' or >= '0' and <= '9'))
        {
            return null;
        }
        static string Word(JsonElement? e) => e.Str() is { Length: <= 64 } s ? LocalApi.Text(s) : "";
        var screen = v.At("screen").Long() is { } n and >= int.MinValue and <= int.MaxValue ? (int)n : -1;
        var kind = v.At("lobbyKind").Str() is "open" or "private" ? v.At("lobbyKind").Str()! : "";
        return new GameState(game, v.At("loaded").Bool() ?? false, screen, v.At("racing").Bool() ?? false, Word(v.At("activity")),
            v.At("inEvent").Bool() ?? false, v.At("canAcceptInvite").Bool() ?? false, kind, v.At("matchmaking").Bool() ?? false,
            PlayingModes.Known(v.At("mode").Str()));
    }

    /// <summary>The route: 204 when it is a state, 400 when not.</summary>
    internal LocalResponse Post(ReadOnlyMemory<byte> body)
    {
        if (Json.Parse(body.Span) is not { } parsed || Parse(parsed) is not { } state)
        {
            return new LocalResponse(400, JsonSerializer.Serialize(new { state = "invalid", message = "a game state: {game, loaded, screen, racing, activity, inEvent, canAcceptInvite, lobbyKind, matchmaking, mode?}" }));
        }
        bool changed;
        lock (_gate)
        {
            changed = _last != state || clock.GetElapsedTime(_at) >= Stale;
            _last = state;
            _at = clock.GetTimestamp();
        }
        if (changed)
        {
            Changed?.Invoke(state);
        }
        return new LocalResponse(204);
    }

    /// <summary>For the log: the state in one line (no secret is in it).</summary>
    internal static string Describe(GameState s) => string.Create(CultureInfo.InvariantCulture,
        $"{s.Game} screen {s.Screen}{(s.Racing ? " racing" : "")}{(s.InEvent ? " in an event" : "")}{(s.LobbyKind.Length > 0 ? " " + s.LobbyKind + " session" : "")} mode {s.Mode ?? "unknown"}");
}
