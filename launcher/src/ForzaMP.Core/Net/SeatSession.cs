// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-or-later; see LICENSE.
using System.Globalization;
using ForzaMP.Core.Identity;

namespace ForzaMP.Core.Net;

/// <summary>What the local API answers the game.</summary>
internal abstract record SeatAnswer
{
    /// <summary>Seated: the game session, with what the hook needs (its key, the game base, the UDP endpoint, the ids).</summary>
    public sealed record Seated(GameSession Session) : SeatAnswer;

    public sealed record Queued(int Position, int SeatsTotal) : SeatAnswer;

    public sealed record Refused(string Message) : SeatAnswer;

    public sealed record Unavailable(string Message) : SeatAnswer;
}

/// <summary>The seat as the window shows it (<paramref name="Message"/>: why, for Busy and Refused).</summary>
/// <param name="Unstable">The last heartbeat did not reach the server (it is retried): the connection may be lost.</param>
internal sealed record SeatSnapshot(SeatPhase Phase, int Position, string? Message, bool Unstable = false);

/// <summary>
/// The launcher's game session (SEAT_API.md §10): the one place that creates it, heartbeats it and, in
/// <see cref="SeatMode.Online"/>, lets it go once the game stops asking for it. Seated is the server's <c>state</c>, read
/// again on every heartbeat (a seat can be lost and come back). The key lives here only, never on disk: a launcher that
/// starts again takes the session over. A server restart (a new <c>bootId</c>) keeps the session, whose key
/// outlives it; <paramref name="restarted"/> lets the launcher sign its presence in again. The game reaches it through the
/// local API (<see cref="WantAsync"/>); <see cref="TickAsync"/> is called about once a second by the PLAY loop.
/// </summary>
/// <param name="identity">The player's token for this server; true: a new one, whatever is in hand.</param>
internal sealed class SeatSession(SeatApi api, SeatMode mode, Func<bool, CancellationToken, Task<IdentityToken>> identity, Action<string> note, TimeProvider clock, TimeSpan? busyRetry = null,
    Action? restarted = null) : IDisposable
{
    /// <summary>The game stops asking (left Online Play, quit): the seat goes after this.</summary>
    public static readonly TimeSpan IdleRelease = TimeSpan.FromSeconds(90);

    /// <summary>A create that failed (busy, unreachable) is retried after this.</summary>
    public static readonly TimeSpan DefaultBusyRetry = TimeSpan.FromSeconds(5);

    /// <summary>A refusal about the game (not served, a mismatch) is asked again after this: it is never kept.</summary>
    public static readonly TimeSpan GameRetry = TimeSpan.FromSeconds(30);

    private readonly SemaphoreSlim _gate = new(1, 1);
    private readonly TimeSpan _busyRetry = busyRetry ?? DefaultBusyRetry;
    private (string Sid, string Key, string Boot)? _session;
    private volatile GameSession? _view;
    private long _nextPoll = clock.GetTimestamp();
    private long? _lastWant;

    /// <summary>When the server wants a newer token of the player: before the last one ends, and at once after it restarted.</summary>
    private long _identityDue;

    /// <summary>Only refusals the player must fix (no consent, banned, the key gone for good) stick for the session; a busy create is retried.</summary>
    private string? _refused;

    /// <summary>Why there is no seat for now, retried (busy, the game refused, the seat lapsed).</summary>
    private string? _busy;
    private int? _shownPosition;
    private bool _unstable;

    /// <summary>The server's limit between two real changes of the reported mode (SEAT_API.md §13 <c>ACTIVITY_MIN_MS</c>).</summary>
    public static readonly TimeSpan ActivityMinGap = TimeSpan.FromMilliseconds(2000);

    private volatile string? _wantMode;
    private string? _sentMode;
    private string? _refusedMode;
    private long _activityAt = long.MinValue;
    private bool _activityUnserved;

    public SeatApi Api => api;

    /// <summary>The game this session is for (the <c>X-Fi-Game</c> of all its requests).</summary>
    public string? Game => api.Game;

    /// <summary>The server says the session holds a seat now (any thread). Lobby actions wait for it.</summary>
    public bool Seated => _view is { Seated: true };

    /// <summary>The game itself has asked for its seat (POST /local/v1/seat, the hook going online): it is up and in front.</summary>
    public bool GameAsked => _lastWant is not null;

    /// <summary>The session as the server last said, or null (any thread).</summary>
    public GameSession? Current => _view;

    /// <summary>
    /// The server's clock minus this PC's, from the latest <c>serverTime</c> (session create, heartbeat or roster); null before one.
    /// For the hook's UDP proof clock, which the server refuses when the PC's is off.
    /// </summary>
    public TimeSpan? ClockOffset => api.ClockOffset ?? _view?.ClockOffset;

    /// <summary>The server's clock now (this PC's UTC plus <see cref="ClockOffset"/>); null while the server has told no time.</summary>
    public DateTimeOffset? ServerNow => ClockOffset is { } o ? DateTimeOffset.UtcNow + o : null;

    private bool Due => clock.GetTimestamp() >= _nextPoll;

    /// <summary>
    /// What the game is doing, as the hook last said (<c>POST /local/v1/game/state</c>'s <c>mode</c>, one of <c>PLAYING_MODES</c>); null
    /// when not known. Reported to the server (<c>PUT /seat/v1/sessions/{id}/activity</c>, §10.6) by <see cref="TickAsync"/> while
    /// seated: only a change is sent, at most one per <see cref="ActivityMinGap"/>; a 429 waits its <c>Retry-After</c>. Null never sends
    /// anything (the last report stands until the server clears it). Any thread.
    /// </summary>
    public string? Mode
    {
        get => _wantMode;
        set => _wantMode = PlayingModes.Known(value);
    }

    /// <summary>The mode the server holds for this session, as far as this launcher knows (null: none reported, or cleared).</summary>
    public string? ReportedMode => _sentMode;

    /// <summary>The server forgot the mode (a new session, a lapsed seat, a restart): the next tick reports the wanted one again.</summary>
    private void ForgetMode()
    {
        _sentMode = null;
        _refusedMode = null;
    }

    /// <summary>Under the gate, seated: sends the wanted mode when it changed and the server's rate allows it.</summary>
    private async Task ReportModeAsync(CancellationToken cancel)
    {
        if (_activityUnserved || _session is not { } s || _view is not { Seated: true } || _wantMode is not { } mode || mode == _sentMode || mode == _refusedMode)
        {
            return;
        }
        var now = clock.GetTimestamp();
        if (_activityAt != long.MinValue && now < _activityAt)
        {
            return; // the 2 s between changes, or a 429's Retry-After, not over yet
        }
        try
        {
            await api.ActivityAsync(s.Sid, s.Key, mode, cancel).ConfigureAwait(false);
            _sentMode = mode;
            _activityAt = clock.GetTimestamp() + Ticks(ActivityMinGap);
        }
        catch (ApiException e) when (e.Kind == ApiError.Limited)
        {
            _activityAt = clock.GetTimestamp() + Ticks(TimeSpan.FromSeconds(Math.Clamp(e.Seconds, 1, 60)));
        }
        catch (ApiException e) when (e.Status == 404 && e.Code is null)
        {
            _activityUnserved = true; // a server before CR-S173: nothing more is sent this session
            note("the server does not take the game's activity (no PUT /seat/v1/sessions/{id}/activity): friends see no mode");
        }
        catch (ApiException e) when (e.Status == 400 || e.Code == "REQUEST_INVALID")
        {
            _refusedMode = mode; // not sent again until the game says another
            note($"the server refused the activity mode {mode}");
        }
        catch (ApiException)
        {
            _activityAt = clock.GetTimestamp() + Ticks(TimeSpan.FromSeconds(5)); // unreachable, the key gone (the heartbeat says): later
        }
    }

    private long Ticks(TimeSpan span) => (long)(span.TotalSeconds * clock.TimestampFrequency);

    private void PollIn(TimeSpan delay) => _nextPoll = clock.GetTimestamp() + (long)(delay.TotalSeconds * clock.TimestampFrequency);

    private void PollAsSaid(GameSession v) => PollIn(TimeSpan.FromMilliseconds(Math.Clamp(v.NextPollMs, 1_000, 30_000)));

    /// <summary>The game asks for a seat (POST /local/v1/seat). Creates the session if needed.</summary>
    public async Task<SeatAnswer> WantAsync(CancellationToken cancel = default)
    {
        await _gate.WaitAsync(cancel).ConfigureAwait(false);
        try
        {
            _lastWant = clock.GetTimestamp();
            if (_refused is not null)
            {
                return new SeatAnswer.Refused(_refused);
            }
            if (_session is null)
            {
                // A busy create retries at most every BusyRetry.
                if (_busy is not null && !Due)
                {
                    return new SeatAnswer.Unavailable(_busy);
                }
                if (await CreateAsync(cancel).ConfigureAwait(false) is { } failed)
                {
                    return failed;
                }
            }
            return Answer();
        }
        finally
        {
            _gate.Release();
        }
    }

    private SeatAnswer Answer() => _view switch
    {
        { Seated: true } v => new SeatAnswer.Seated(v),
        { } v when _busy is null => new SeatAnswer.Queued(v.Position ?? 0, v.SeatsTotal),
        _ => new SeatAnswer.Unavailable(_busy ?? Strings.NotConnectedYet),
    };

    /// <summary>Null when created; else what to answer the game.</summary>
    private async Task<SeatAnswer?> CreateAsync(CancellationToken cancel)
    {
        try
        {
            var token = await identity(false, cancel).ConfigureAwait(false);
            GameSession v;
            try
            {
                v = await api.CreateSessionAsync(token.Value, cancel).ConfigureAwait(false);
            }
            catch (ApiException e) when (e.Code == "TOKEN_INVALID")
            {
                token = await identity(true, cancel).ConfigureAwait(false);
                v = await api.CreateSessionAsync(token.Value, cancel).ConfigureAwait(false);
            }
            _identityDue = clock.GetTimestamp() + Ticks(token.RenewAfter);
            _session = (v.SessionId, v.SessionKey ?? "", v.BootId);
            ForgetMode(); // a new session holds no mode
            PollAsSaid(v);
            Show(v);
            _view = v;
            _busy = null;
            return null;
        }
        catch (ApiException e) when (e.Kind is ApiError.Busy or ApiError.Game)
        {
            // Busy (the name plays elsewhere, the queue is full) and the game's own refusals are retried, never kept:
            // another game, or the server serving this one again, needs nothing from the player.
            if (_busy != e.Message)
            {
                note(e.Kind == ApiError.Game ? $"the server refused the game {Game}: {e.Message}" : e.Message);
            }
            _busy = e.Message;
            PollIn(e.Kind == ApiError.Game ? GameRetry : e.Seconds > 0 ? TimeSpan.FromSeconds(Math.Min(e.Seconds, 300)) : _busyRetry);
            return e.Kind == ApiError.Game ? new SeatAnswer.Refused(e.Message) : new SeatAnswer.Unavailable(e.Message);
        }
        catch (ApiException e) when (e.Kind == ApiError.Refused)
        {
            note($"the server refused: {e.Message}");
            _refused = e.Message;
            return new SeatAnswer.Refused(e.Message);
        }
        catch (ApiException e)
        {
            return new SeatAnswer.Unavailable(e.Message);
        }
    }

    /// <summary>
    /// Called about once a second. Returns the session when what the hook reads of it changed (seated or not, the game base, the
    /// UDP endpoint, the ids), so the launcher writes it again for the game; null when nothing did.
    /// </summary>
    public async Task<(GameSession? Session, bool Changed)> TickAsync(CancellationToken cancel = default)
    {
        await _gate.WaitAsync(cancel).ConfigureAwait(false);
        try
        {
            var before = _view;
            var wanted = mode switch
            {
                SeatMode.Start => _refused is null,
                _ => _lastWant is { } t && clock.GetElapsedTime(t) < IdleRelease,
            };
            if (!wanted)
            {
                if (_session is { } s)
                {
                    _session = null;
                    note("the game stopped asking; releasing the seat");
                    await api.EndSessionAsync(s.Sid, s.Key).ConfigureAwait(false);
                    _view = null;
                }
                return (_view, Differs(before, _view));
            }
            if (_session is null)
            {
                if (Due && await CreateAsync(cancel).ConfigureAwait(false) is not null && _busy is null)
                {
                    PollIn(_busyRetry);
                }
            }
            else if (Due)
            {
                await HeartbeatAsync(cancel).ConfigureAwait(false);
            }
            await RenewIdentityAsync(cancel).ConfigureAwait(false);
            if (_view is not { Seated: true })
            {
                ForgetMode(); // a lapsed or queued seat: the server cleared the mode; reported again once seated
            }
            else
            {
                await ReportModeAsync(cancel).ConfigureAwait(false);
            }
            return (_view, Differs(before, _view));
        }
        finally
        {
            _gate.Release();
        }
    }

    /// <summary>Under the gate: gives the server a newer token when it is time. A failure is tried again; whether the player may stay is the server's to say.</summary>
    private async Task RenewIdentityAsync(CancellationToken cancel)
    {
        if (_session is not { } s || clock.GetTimestamp() < _identityDue)
        {
            return;
        }
        _identityDue = clock.GetTimestamp() + Ticks(TimeSpan.FromSeconds(30));
        try
        {
            var token = await identity(true, cancel).ConfigureAwait(false);
            await api.IdentityAsync(s.Sid, s.Key, token.Value, cancel).ConfigureAwait(false);
            _identityDue = clock.GetTimestamp() + Ticks(token.RenewAfter);
        }
        catch (ApiException e)
        {
            note($"the server did not get a new sign-in of the player ({e.Message}); retrying");
        }
    }

    /// <summary>What the session file carries changed (never the key: it is not written).</summary>
    private static bool Differs(GameSession? a, GameSession? b) =>
        (a?.Seated ?? false) != (b?.Seated ?? false) || a?.GameBase != b?.GameBase || a?.UdpEndpoint != b?.UdpEndpoint || a?.Xuid != b?.Xuid
        || a?.ProfileId != b?.ProfileId || a?.Game != b?.Game;

    private async Task HeartbeatAsync(CancellationToken cancel)
    {
        var (sid, key, boot) = _session!.Value;
        try
        {
            // The key comes with the create answer only: the session keeps it for the hook.
            var v = await api.HeartbeatAsync(sid, key, cancel).ConfigureAwait(false) with { SessionKey = key };
            v = v with { ClockOffset = v.ClockOffset ?? _view?.ClockOffset }; // keep the last server-clock offset when an answer carries no serverTime
            if (v.BootId != boot)
            {
                // The key outlives a restart (SEAT_API.md §10.4): the session stays, only the presence signs in again.
                note("the server restarted; the seat is kept, signing in again");
                _session = (sid, key, v.BootId);
                ForgetMode(); // the restart cleared it
                _identityDue = clock.GetTimestamp();
                restarted?.Invoke();
            }
            PollAsSaid(v);
            if (_busy == Strings.SeatLapsed)
            {
                _busy = null;
            }
            Show(v);
            _view = v;
            _unstable = false;
        }
        catch (ApiException e) when (e.Kind == ApiError.Gone)
        {
            // Gone for good: taken over on another PC, kicked, banned, 24 h unused. Taking it back by
            // itself would only take it from that other PC again; PLAY again does it, when the player wants.
            note("the game session ended on the server (taken over elsewhere, or ended by its host)");
            _session = null;
            _view = null;
            _refused = e.Message;
        }
        catch (ApiException e) when (e.Kind == ApiError.Lapsed)
        {
            // The seat went while the game was quiet; the key still works and the next heartbeat seats it again.
            if (_busy != e.Message)
            {
                note(e.Message);
            }
            _busy = e.Message;
            _view = _view is { } last ? last with { State = "queued", Position = null } : null;
            PollIn(TimeSpan.FromSeconds(5));
        }
        catch (ApiException e) when (e.Kind == ApiError.Queued)
        {
            // The session has been queued since it was made: not sticky, nothing to fix. It stays in the queue (the window shows its
            // place) and the heartbeat says when the seat comes.
            _view = _view is { } last ? last with { State = "queued" } : null;
            PollIn(TimeSpan.FromSeconds(5));
        }
        catch (ApiException e)
        {
            note($"{e.Message}; retrying");
            _unstable = true;
            PollIn(e.Seconds > 0 ? TimeSpan.FromSeconds(Math.Min(e.Seconds, 60)) : TimeSpan.FromSeconds(5));
        }
    }

    private void Show(GameSession v)
    {
        if (!v.Seated && _shownPosition != v.Position)
        {
            note(string.Create(CultureInfo.InvariantCulture, $"server full ({v.SeatsTotal - v.SeatsFree}/{v.SeatsTotal} seats); you are {Ordinal(v.Position ?? 0)} in queue"));
        }
        if (v.Seated && _view?.Seated != true)
        {
            note(_view is null ? "seated" : "seated again");
        }
        else if (!v.Seated && _view?.Seated == true)
        {
            note("the seat was lost; queued");
        }
        _shownPosition = v.Seated ? null : v.Position;
    }

    /// <summary>What the window shows: the seat's state.</summary>
    public async Task<SeatSnapshot> SnapshotAsync()
    {
        await _gate.WaitAsync().ConfigureAwait(false);
        try
        {
            if (_refused is not null)
            {
                return new SeatSnapshot(SeatPhase.Refused, 0, _refused);
            }
            return _view switch
            {
                { Seated: true } => new SeatSnapshot(SeatPhase.Seated, 0, null, _unstable),
                not null when _busy is not null => new SeatSnapshot(SeatPhase.Busy, 0, _busy),
                { } v => new SeatSnapshot(SeatPhase.Queued, v.Position ?? 0, null),
                null when _session is null && _busy is not null => new SeatSnapshot(SeatPhase.Busy, 0, _busy),
                null when _session is null && mode == SeatMode.Online => new SeatSnapshot(SeatPhase.WaitingForGame, 0, null),
                null => new SeatSnapshot(SeatPhase.Joining, 0, null),
            };
        }
        finally
        {
            _gate.Release();
        }
    }

    /// <summary>Ends the session (game exited, STOP, the launcher closes).</summary>
    public async Task ReleaseAsync()
    {
        await _gate.WaitAsync().ConfigureAwait(false);
        try
        {
            if (_session is { } s)
            {
                _session = null;
                _view = null;
                await api.EndSessionAsync(s.Sid, s.Key).ConfigureAwait(false);
            }
        }
        finally
        {
            _gate.Release();
        }
    }

    internal static string Ordinal(int n) => n.ToString(CultureInfo.InvariantCulture) + ((n % 10, n % 100) switch
    {
        (_, >= 11 and <= 13) => "th",
        (1, _) => "st",
        (2, _) => "nd",
        (3, _) => "rd",
        _ => "th",
    });

    public void Dispose() => _gate.Dispose();
}
