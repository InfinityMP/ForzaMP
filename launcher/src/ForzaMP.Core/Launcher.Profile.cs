// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-or-later; see LICENSE.
using ForzaMP.Core.Identity;
using ForzaMP.Core.Net;

namespace ForzaMP.Core;

/// <summary>The launcher's presence on the server, friends and reports.</summary>
public sealed partial class Launcher
{
    /// <summary>Wakes the server's friends loop (another account or server).</summary>
    private readonly Signal _friendsWake = new();

    /// <summary>Wakes the network's friends loop (as above, or a friends action).</summary>
    private readonly Signal _networkWake = new();

    private FriendWatch _friendWatch = new();

    /// <summary>The friends as the Identity Provider has them, and as the server in use sees them (their lobby, their XUID). Under <see cref="_gate"/>.</summary>
    private (FriendList? Network, FriendList? Server) _friendSources;

    private readonly SharedSignIn<Player> _presence;
    private Player? _reportAskedFor;

    /// <summary>What PLAY shows for an API error (the details of a network failure go to the log).</summary>
    private string Reason(ApiException e)
    {
        if (e.Kind != ApiError.Transient)
        {
            return e.Message;
        }
        Note(e.Message);
        return Strings.Unreachable;
    }

    private void ClearFriendsAndReport()
    {
        (_friendSources, _friendList, _friendsNote, _friendsBusy) = (default, null, null, false);
        (_reportLoaded, _openReport, _reportNote, _reportBusy) = (null, null, null, false);
        _reportAskedFor = null;
        _friendWatch = new FriendWatch();
        _invites = _invites with { Carried = [] };
    }

    /// <summary>
    /// Another server, or none (Disconnect): this launcher leaves the old one at once, forgets what it knew of it
    /// (friends, the open report, its status), and the loops follow the new one, or go quiet when there is none.
    /// </summary>
    private void ServerChanged()
    {
        var online = IsOnline(Settings);
        Mutate(() =>
        {
            ClearFriendsAndReport();
            _server = online ? new ServerView(ServerState.Checking, null, 0, 0, 0, null) : NotAsked;
        });
        _ = _presence.LeaveAsync();
        if (!online)
        {
            _ = _network.LeaveAsync();
        }
        Note(online ? $"server: {Settings.Server}" : "server: none (offline)");
        _friendsWake.Set();
        _networkWake.Set();
        _statusWake.Set();
    }

    /// <summary>The presence token of the player on the chosen server, signing in if needed.</summary>
    private Task<string> PresenceTokenAsync(CancellationToken cancel)
    {
        if (!IsOnline(Settings))
        {
            throw ApiException.Refused(Strings.OnlineOff); // no server chosen: nobody to ask
        }
        var who = Ident() ?? throw ApiException.Refused(Profile.Message ?? Strings.SignInFirst);
        return Profile.Consent ? _presence.GetAsync(who, cancel) : throw ApiException.Refused(Strings.NoConsent);
    }

    private async Task<string> ServerSignInAsync(Player who)
    {
        var api = Api(who.Server);
        var token = await IdentityTokenAsync(who, fresh: false, _life.Token).ConfigureAwait(false);
        try
        {
            return await api.PresenceAsync(token.Value, _life.Token).ConfigureAwait(false);
        }
        catch (ApiException e) when (e.Code == "TOKEN_INVALID")
        {
            token = await IdentityTokenAsync(who, fresh: true, _life.Token).ConfigureAwait(false);
            return await api.PresenceAsync(token.Value, _life.Token).ConfigureAwait(false);
        }
    }

    /// <summary>Leaving: friends see this launcher offline at once.</summary>
    private Task LeaveAsync() => Task.WhenAll(_presence.LeaveAsync(close: true), _network.LeaveAsync(close: true));

    // ---- friends --------------------------------------------------------------------------

    private void FriendsProblem(ApiException e)
    {
        ConsentRefused(e);
        Mutate(() => _friendsNote = (e.Kind == ApiError.Transient ? Strings.CantReachNow : e.Message, true));
    }

    /// <summary>
    /// The player's friends: who they are and every request from the Identity Provider; where they play on this server
    /// (the lobby, the mode, the XUID) from the server, for those it knows. The livelier of the two states wins.
    /// </summary>
    internal static FriendList Merge(FriendList network, FriendList? server)
    {
        var here = (server?.Friends ?? []).GroupBy(f => f.Name, StringComparer.OrdinalIgnoreCase).ToDictionary(g => g.Key, g => g.First(), StringComparer.OrdinalIgnoreCase);
        return network with
        {
            Friends = [.. network.Friends
                .Select(f => here.TryGetValue(f.Name, out var s) ? s with { Name = f.Name, State = (FriendState)Math.Min((int)f.State, (int)s.State) } : f)
                .OrderBy(f => f.State)],
        };
    }

    /// <summary>A list came from one of the two sides: the one friends list of the window, and the toasts of what changed in it.</summary>
    private void FriendsCame(FriendList? network, FriendList? server)
    {
        var toasts = new List<Toast>();
        Mutate(() =>
        {
            var before = _friendSources;
            _friendSources = (network ?? before.Network, server ?? before.Server);
            if (_friendSources.Network is not { } list || (_friendSources == before && _friendList is not null))
            {
                return; // who the friends are is the Identity Provider's to say
            }
            if (network is not null && _friendsNote is { IsError: true } && !_friendsBusy)
            {
                _friendsNote = null; // a problem that went away
            }
            _friendList = Merge(list, _friendSources.Server);
            toasts.AddRange(_friendWatch.Diff(_friendList, _config.Settings.Background, _clock, _clock.GetTimestamp()).Select(e => FriendWatch.ToastFor(e.Kind, e.Name)));
        });
        foreach (var toast in toasts)
        {
            Toast(toast);
        }
    }

    /// <summary>The network's friends list, while a server is chosen: a long-poll that answers on any change.</summary>
    private async Task NetworkFriendsLoopAsync(CancellationToken life)
    {
        (Player Who, long Cursor)? cursor = null;
        while (!life.IsCancellationRequested)
        {
            try
            {
                if (Consenting() is not { } who)
                {
                    cursor = null;
                    await _networkWake.WaitAsync(TimeSpan.FromSeconds(5), life).ConfigureAwait(false);
                    continue;
                }
                if (cursor is { } old && old.Who != who)
                {
                    cursor = null;
                }
                string? token = null;
                try
                {
                    token = await _network.GetAsync(who with { Server = "" }, life).ConfigureAwait(false);
                    var (woken, list) = await PollOrWakeAsync(c => _identity.FriendsAsync(token, cursor?.Cursor, c), _networkWake, () => false, life).ConfigureAwait(false);
                    if (list is null)
                    {
                        cursor = null; // something changed here: fetch now
                        continue;
                    }
                    cursor = (who, list.Cursor);
                    if (Consenting() == who)
                    {
                        FriendsCame(list, null);
                    }
                }
                catch (ApiException e) when (e.Kind == ApiError.SignedOut && token is not null)
                {
                    _network.Forget(token);
                    cursor = null;
                }
                catch (ApiException e)
                {
                    FriendsProblem(e);
                    cursor = null;
                    await _networkWake.WaitAsync(FriendsRetry(e), life).ConfigureAwait(false);
                }
            }
            catch (OperationCanceledException) when (life.IsCancellationRequested)
            {
                return;
            }
        }
    }

    private static TimeSpan FriendsRetry(ApiException e) => TimeSpan.FromSeconds(e.Kind switch
    {
        ApiError.Limited => Math.Clamp(e.Seconds, 1, 900),
        ApiError.Refused => 60,
        _ => 5,
    });

    /// <summary>
    /// The friends as the server in use sees them, while the launcher runs (window, tray or headless): a long-poll that
    /// returns on any change. Holds no seat.
    /// </summary>
    private async Task FriendsLoopAsync(CancellationToken life)
    {
        // the cursor is of one player and one game: the list's XUIDs are for the X-Fi-Game it was asked with (CR-S176)
        (Player Who, string? Game, long Cursor)? cursor = null;
        while (!life.IsCancellationRequested)
        {
            try
            {
                if (Consenting() is not { } who)
                {
                    cursor = null;
                    await _friendsWake.WaitAsync(TimeSpan.FromSeconds(5), life).ConfigureAwait(false);
                    continue;
                }
                var game = FriendsGame();
                if (cursor is { } old && (old.Who != who || old.Game != game))
                {
                    cursor = null; // another game: the list again at once, its XUIDs for that game
                }
                string? token = null;
                try
                {
                    token = await PresenceTokenAsync(life).ConfigureAwait(false);
                    MaybeAskForReport(who);
                    var (woken, list) = await PollOrWakeAsync(c => Api(who.Server, game).FriendsAsync(token, cursor?.Cursor, c), _friendsWake, () => FriendsGame() != game, life)
                        .ConfigureAwait(false);
                    if (list is null)
                    {
                        cursor = null; // something changed here (or the game being played did): fetch now
                        continue;
                    }
                    cursor = (who, game, list.Cursor);
                    if (Consenting() == who)
                    {
                        FriendsCame(null, list);
                    }
                }
                catch (ApiException e) when (e.Kind == ApiError.SignedOut && token is not null)
                {
                    _presence.Forget(token);
                    cursor = null;
                }
                catch (ApiException e)
                {
                    // The list itself is the network's: without the server only where friends play is missing.
                    ConsentRefused(e);
                    cursor = null;
                    await _friendsWake.WaitAsync(FriendsRetry(e), life).ConfigureAwait(false);
                }
            }
            catch (OperationCanceledException) when (life.IsCancellationRequested)
            {
                return;
            }
        }
    }

    /// <summary>
    /// The game of the friends list's <c>X-Fi-Game</c> (optional there, SEAT_API.md §5.1, CR-S176: with it each friend carries their
    /// XUID for that game, which the game's own PLAYER DETAILS names them by): the seated game session's, else the game of the session
    /// PLAY holds (the game it was asked for, already checked as served); null without one (the request as before, no XUIDs).
    /// </summary>
    private string? FriendsGame() => SeatedApi()?.Game ?? (_seat?.Game is { Length: > 0 } game ? game : null);

    /// <summary>A friends long-poll, or a wake-up, whichever comes first (the other is cancelled). <paramref name="stale"/>: what it was asked for is no longer wanted.</summary>
    private static async Task<(bool Woken, FriendList? List)> PollOrWakeAsync(Func<CancellationToken, Task<FriendList>> poll, Signal signal, Func<bool> stale, CancellationToken life)
    {
        using var either = CancellationTokenSource.CreateLinkedTokenSource(life);
        var call = poll(either.Token);
        var wake = WakeAsync(either.Token);
        await Task.WhenAny(call, wake).ConfigureAwait(false);
        await either.CancelAsync().ConfigureAwait(false);
        var woken = false;
        try
        {
            woken = await wake.ConfigureAwait(false);
        }
        catch (OperationCanceledException)
        {
            // the poll answered first
        }
        try
        {
            var list = await call.ConfigureAwait(false);
            return woken ? (true, null) : (false, list);
        }
        catch (ApiException) when (woken)
        {
            return (true, null);
        }
        catch (OperationCanceledException)
        {
            life.ThrowIfCancellationRequested();
            return (true, null);
        }

        async Task<bool> WakeAsync(CancellationToken cancel)
        {
            while (!await signal.WaitAsync(LobbyCheck, cancel).ConfigureAwait(false) && !stale())
            {
                // still the same: keep waiting
            }
            return true;
        }
    }

    /// <summary>One friends action (add, accept, reject/cancel/remove) at the Identity Provider, then refresh.</summary>
    private async Task FriendActionAsync(Func<string, Task<string>> run)
    {
        Mutate(() => _friendsBusy = true);
        (string Text, bool IsError) note;
        string? token = null;
        try
        {
            var who = Ident() ?? throw ApiException.Refused(Profile.Message ?? Strings.SignInFirst);
            token = await _network.GetAsync(who with { Server = "" }, _life.Token).ConfigureAwait(false);
            note = (await run(token).ConfigureAwait(false), false);
        }
        catch (ApiException e) when (e.Kind == ApiError.SignedOut && token is not null)
        {
            _network.Forget(token);
            note = (Strings.CantReachNow, true);
        }
        catch (ApiException e)
        {
            ConsentRefused(e);
            note = (e.Kind == ApiError.Transient ? Strings.CantReachNow : e.Message, true);
        }
        catch (OperationCanceledException)
        {
            note = (Strings.CantReachNow, true);
        }
        Mutate(() => (_friendsBusy, _friendsNote) = (false, note));
        Toast(Notices.Friends(note.Text, note.IsError)); // the result also where the friends panel is not open (the overlay's Lobby, over the game)
        _networkWake.Set();
    }

    public Task AddFriendAsync(string name) => FriendActionAsync(async token =>
    {
        var (who, state) = await _identity.FriendRequestAsync(token, name, _life.Token).ConfigureAwait(false);
        return state == "accepted" ? Strings.FriendsNow(who) : Strings.RequestSent(who);
    });

    public Task AcceptFriendAsync(string name) => FriendActionAsync(async token =>
    {
        await _identity.FriendAcceptAsync(token, name, _life.Token).ConfigureAwait(false);
        return Strings.FriendsNow(name);
    });

    /// <summary>Reject a request, cancel yours, or remove a friend.</summary>
    public Task RemoveFriendAsync(string name, FriendRemoval why) => FriendActionAsync(async token =>
    {
        await _identity.FriendRemoveAsync(token, name, _life.Token).ConfigureAwait(false);
        return why switch
        {
            FriendRemoval.Reject => Strings.RequestDeclined(name),
            FriendRemoval.Cancel => Strings.RequestCancelled(name),
            _ => Strings.FriendRemoved(name),
        };
    });

    // ---- reports --------------------------------------------------------------------------

    /// <summary>Once per sign-in: is a report of this profile waiting for review?</summary>
    private void MaybeAskForReport(Player id)
    {
        lock (_gate)
        {
            if (_reportAskedFor == id)
            {
                return;
            }
            _reportAskedFor = id;
        }
        _ = RefreshReportAsync();
    }

    /// <summary>Asks the server for this profile's open report.</summary>
    public Task RefreshReportAsync() => ReportActionAsync(async (api, token) => (true, await api.ReportAsync(token, _life.Token).ConfigureAwait(false), null));

    /// <summary>Reports <paramref name="name"/> to the server's host.</summary>
    public Task SendReportAsync(string name, string reason, string? details) => ReportActionAsync(async (api, token) =>
    {
        var report = await api.ReportFileAsync(token, name, reason, details ?? "", _life.Token).ConfigureAwait(false);
        return (true, report, Strings.ReportSent(report.Reported));
    });

    /// <summary>Takes back the report waiting for review.</summary>
    public Task WithdrawReportAsync() => ReportActionAsync(async (api, token) =>
    {
        await api.ReportWithdrawAsync(token, _life.Token).ConfigureAwait(false);
        return (true, null, Strings.ReportWithdrawn);
    });

    /// <summary>One report call; <paramref name="run"/> answers the open report (when it knows) and a note.</summary>
    private async Task ReportActionAsync(Func<SeatApi, string, Task<(bool Known, OpenReport? Open, string? Note)>> run)
    {
        Mutate(() =>
        {
            _reportBusy = true;
            _reportLoaded ??= false;
        });
        (bool Known, OpenReport? Open, string? Note) outcome = default;
        string? error = null;
        string? token = null;
        try
        {
            token = await PresenceTokenAsync(_life.Token).ConfigureAwait(false);
            outcome = await run(Api(), token).ConfigureAwait(false);
        }
        catch (ApiException e) when (e.Kind == ApiError.SignedOut && token is not null)
        {
            _presence.Forget(token);
            error = Strings.CantReachNow;
        }
        catch (ApiException e)
        {
            ConsentRefused(e);
            error = e.Kind == ApiError.Transient ? Strings.CantReachNow : e.Message;
        }
        catch (OperationCanceledException)
        {
            error = Strings.CantReachNow;
        }
        Mutate(() =>
        {
            _reportBusy = false;
            if (error is not null)
            {
                _reportNote = (error, true);
                return;
            }
            if (outcome.Known)
            {
                (_reportLoaded, _openReport) = (true, outcome.Open);
            }
            _reportNote = outcome.Note is null ? null : (outcome.Note, false);
        });
    }
}
