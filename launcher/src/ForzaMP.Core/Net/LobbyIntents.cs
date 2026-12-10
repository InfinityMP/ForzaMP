// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-or-later; see LICENSE.
using System.Globalization;
using System.Text.Json;

namespace ForzaMP.Core.Net;

/// <summary>
/// One thing the launcher asks the game to do about its lobby seat (docs/HOOK.md §4.2 A4, docs/contracts/LAUNCHER_API.md "Lobby
/// move-in"). <c>move</c>: the launcher seated the player in a new lobby (<c>via</c> <c>join</c>: a friend's, <c>invite</c>: an
/// accepted invite, <c>pin</c>: a private lobby's PIN); the game goes there with its own matchmaking. <c>leave</c>: the launcher left the lobby; the game goes to its
/// single-player world. No secret is in it: the seat's <c>grantId</c> and <c>udpKey</c> stay on <c>POST /local/v1/seat</c>.
/// </summary>
internal sealed record LobbyIntent(long Seq, string Action, string Via, string? Game, string? LobbyId, string? Activity, string? Kind,
    string? HostXuid, DateTimeOffset Deadline, GameSessionRef? GameSession = null);

/// <summary>What the game did with an intent: the hook's <c>POST /local/v1/lobby/moved</c>, or <c>timeout</c> when it said nothing.</summary>
internal sealed record LobbyMoved(LobbyIntent Intent, bool Ok, string Reason);

/// <summary>
/// The launcher's side of the lobby move-in: <c>GET /local/v1/lobby/intent?wait=S&amp;seq=N</c> (a long poll on <c>seq</c>) and
/// <c>POST /local/v1/lobby/moved</c>. One intent is open at a time: a new one replaces it (its <c>moved</c> is no longer taken).
/// An intent the game does not answer within <see cref="MovedWait"/> ends as <c>timeout</c>, once; an answered or ended intent
/// is served as <c>action: "none"</c>, so a hook that starts again never replays it.
/// </summary>
internal sealed class LobbyIntents(TimeProvider clock)
{
    /// <summary>The longest GET /local/v1/lobby/intent waits for a new intent.</summary>
    public static readonly TimeSpan MaxWait = TimeSpan.FromSeconds(25);

    /// <summary>How long the game has to answer an intent with <c>moved</c>.</summary>
    public static readonly TimeSpan MovedWait = TimeSpan.FromSeconds(20);

    /// <summary>The intent's <c>deadline</c>, from its raise: the server holds a new seat for the game this long (SEAT_HOLD_SECS).</summary>
    public static readonly TimeSpan Hold = TimeSpan.FromSeconds(60);

    /// <summary>The hook listens: it waits in a poll now, or asked within this.</summary>
    public static readonly TimeSpan Listening = TimeSpan.FromSeconds(30);

    /// <summary>The reasons a hook may give (LAUNCHER_API.md): what the game did, or why it did nothing.</summary>
    public static readonly IReadOnlySet<string> Reasons = new HashSet<string>(StringComparer.Ordinal)
    {
        "started", "already", "manual", "in_event", "not_ready", "failed", "timeout",
    };

    private readonly Lock _gate = new();
    private TaskCompletionSource _changed = new(TaskCreationOptions.RunContinuationsAsynchronously);
    private LobbyIntent? _open;     // raised, not answered yet
    private LobbyIntent? _last;     // the latest raised (served while open; "none" after)
    private long _openedAt;
    private long _seq;
    private int _waiting;
    private long? _seenAt;
    private ITimer? _timer;

    /// <summary>The game answered an intent, or did not in time (<c>timeout</c>). Called outside the bridge's lock.</summary>
    public Action<LobbyMoved>? Moved { get; set; }

    public long Seq
    {
        get
        {
            lock (_gate)
            {
                return _seq;
            }
        }
    }

    /// <summary>A hook polls the intents: it is in a poll now, or asked within <see cref="Listening"/>.</summary>
    public bool HookListening
    {
        get
        {
            lock (_gate)
            {
                return _waiting > 0 || (_seenAt is { } at && clock.GetElapsedTime(at) < Listening);
            }
        }
    }

    /// <summary>A new intent (it replaces the open one, which then ends without an answer). <paramref name="serverNow"/>: the deadline's clock.</summary>
    public LobbyIntent Raise(string action, string via, string? game, string? lobbyId, string? activity, string? kind, string? hostXuid,
        DateTimeOffset serverNow, GameSessionRef? gameSession = null)
    {
        LobbyIntent intent;
        lock (_gate)
        {
            _seq++;
            intent = new LobbyIntent(_seq, action, via, game, lobbyId, activity, kind, hostXuid, serverNow + Hold, gameSession);
            _open = intent;
            _last = intent;
            _openedAt = clock.GetTimestamp();
            Bump();
            _timer?.Dispose();
            _timer = clock.CreateTimer(_ => Expire(), null, MovedWait + TimeSpan.FromMilliseconds(50), Timeout.InfiniteTimeSpan);
        }
        return intent;
    }

    /// <summary>The open intent, past <see cref="MovedWait"/> without an answer, ends as <c>timeout</c> (once). The timer calls it; tests do.</summary>
    internal void Expire()
    {
        LobbyMoved? ended = null;
        lock (_gate)
        {
            if (_open is { } open && clock.GetElapsedTime(_openedAt) >= MovedWait)
            {
                _open = null;
                ended = new LobbyMoved(open, false, "timeout");
                Bump();
            }
        }
        if (ended is not null)
        {
            Moved?.Invoke(ended);
        }
    }

    /// <summary>Under the gate: a new answer for the waiting poll.</summary>
    private void Bump()
    {
        var done = _changed;
        _changed = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        done.TrySetResult();
    }

    /// <summary>Under the gate: the answer. Only the open intent is served as itself; the rest is <c>none</c> (same <c>seq</c>).</summary>
    private string AnswerJson()
    {
        var i = _open;
        return JsonSerializer.Serialize(new
        {
            seq = _seq,
            action = i?.Action ?? "none",
            via = i?.Via,
            game = i?.Game,
            lobbyId = i?.LobbyId,
            activity = i?.Activity,
            kind = i?.Kind,
            hostXuid = i?.HostXuid,
            deadline = i is null ? null : SeatApi.Rfc3339(i.Deadline),
            gameSession = i?.GameSession is { } g ? new { scid = g.Scid, templateName = g.TemplateName, name = g.Name } : null,
        }, Plain);
    }

    /// <summary>Every value as it is: the hook's reader takes no escapes (a session name with "+" or a template with "-" stays plain).</summary>
    private static readonly JsonSerializerOptions Plain = new() { Encoder = System.Text.Encodings.Web.JavaScriptEncoder.UnsafeRelaxedJsonEscaping };

    private static LocalResponse Invalid(string message) => new(400, JsonSerializer.Serialize(new { state = "invalid", message }));

    /// <summary>GET /local/v1/lobby/intent[?wait=S&amp;seq=N]: now, or when <c>seq</c> is no longer N (at most S seconds later).</summary>
    internal async Task<LocalResponse> StateAsync(IReadOnlyDictionary<string, string> query, CancellationToken cancel)
    {
        var wait = TimeSpan.Zero;
        if (query.TryGetValue("wait", out var rawWait))
        {
            if (!int.TryParse(rawWait, NumberStyles.None, CultureInfo.InvariantCulture, out var seconds))
            {
                return Invalid("wait: seconds");
            }
            wait = TimeSpan.FromSeconds(Math.Min(seconds, MaxWait.TotalSeconds));
        }
        long? known = null;
        if (query.TryGetValue("seq", out var rawSeq))
        {
            if (!long.TryParse(rawSeq, NumberStyles.None, CultureInfo.InvariantCulture, out var seq))
            {
                return Invalid("seq: a number");
            }
            known = seq;
        }
        Task changed;
        lock (_gate)
        {
            _seenAt = clock.GetTimestamp();
            if (wait == TimeSpan.Zero || known != _seq)
            {
                return new LocalResponse(200, AnswerJson());
            }
            changed = _changed.Task;
            _waiting++;
        }
        try
        {
            await changed.WaitAsync(wait, TimeProvider.System, cancel).ConfigureAwait(false);
        }
        catch (TimeoutException)
        {
            // nothing new: the same answer again
        }
        finally
        {
            lock (_gate)
            {
                _waiting--;
                _seenAt = clock.GetTimestamp();
            }
        }
        lock (_gate)
        {
            return new LocalResponse(200, AnswerJson());
        }
    }

    /// <summary>
    /// POST /local/v1/lobby/moved with <c>{"seq":N,"ok":bool,"reason":"started"|...}</c>. 204 when it answers the open intent;
    /// 409 <c>stale</c> when N is not the open intent (replaced, answered, or timed out); 400 when it is not that shape.
    /// </summary>
    internal LocalResponse MovedRoute(ReadOnlyMemory<byte> body)
    {
        if (Json.Parse(body.Span) is not { } parsed)
        {
            return Invalid("not JSON");
        }
        JsonElement? v = parsed;
        if (v.At("seq") is not { ValueKind: JsonValueKind.Number } rawSeq || !rawSeq.TryGetInt64(out var seq) || v.At("ok").Bool() is not { } ok
            || v.At("reason").Str() is not { } reason || !Reasons.Contains(reason))
        {
            return Invalid("seq (number), ok (bool), reason: started, already, manual, in_event, not_ready, failed or timeout");
        }
        LobbyMoved moved;
        lock (_gate)
        {
            if (_open is not { } open || open.Seq != seq)
            {
                return new LocalResponse(409, """{"state":"stale"}""");
            }
            _open = null;
            _timer?.Dispose();
            _timer = null;
            moved = new LobbyMoved(open, ok, reason);
            Bump();
        }
        Moved?.Invoke(moved);
        return new LocalResponse(204);
    }
}
