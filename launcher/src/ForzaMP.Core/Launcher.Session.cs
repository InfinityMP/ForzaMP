// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-or-later; see LICENSE.
using System.Globalization;
using ForzaMP.Core.Net;
using ForzaMP.Core.Servers;
using ForzaMP.Core.Overlay;
using ForzaMP.Core.Targets;

namespace ForzaMP.Core;

/// <summary>
/// PLAY: take a seat (or queue), write the game's session file, start the game, keep the seat.
/// Offline (no server chosen) it only starts the game: no seat, no server asked, and a session
/// file that names this launcher for the overlay and nothing else.
/// </summary>
public sealed partial class Launcher
{
    private readonly Signal _stop = new();
    private volatile SeatSession? _seat;

    /// <summary>The session under way is an offline one (under <see cref="_gate"/>): its status says so, and it has no seat phase.</summary>
    private bool _offlineSession;

    /// <summary>A session has the game (a seat is held, or an offline game was started): the integration and the setup wait for STOP.</summary>
    private bool SessionHoldsGame
    {
        get
        {
            lock (_gate)
            {
                return _seat is not null || (_offlineSession && _sessionState is SessionState.Starting or SessionState.Running);
            }
        }
    }
    private Task _sessionTask = Task.CompletedTask;

    /// <summary>The running (or last) PLAY session: completes when it ends.</summary>
    internal Task SessionTask
    {
        get
        {
            lock (_gate)
            {
                return _sessionTask;
            }
        }
    }

    /// <summary>
    /// Starts the session in the background and returns at once: <see cref="Session"/> tells how
    /// it goes (a session lasts as long as the player plays). Nothing happens while one runs.
    /// </summary>
    public Task PlayAsync(string? gameId = null)
    {
        Mutate(() =>
        {
            if (_sessionState is SessionState.Starting or SessionState.Running)
            {
                return;
            }
            (_sessionState, _sessionError, _seatSnapshot, _gameRunning) = (SessionState.Starting, null, null, false);
            _playGame = gameId;
            _offlineSession = !IsOnline(_config.Settings);
            _stop.Reset(); // a STOP pressed while idle is not for this session
            _sessionTask = Task.Run(RunSessionAsync);
        });
        return Task.CompletedTask;
    }

    /// <summary>STOP: frees the seat (the game, if running, is left alone) and waits for the session to end.</summary>
    public async Task StopAsync()
    {
        if (!Session.Busy)
        {
            return;
        }
        _stop.Set();
        await Task.WhenAny(SessionTask, Task.Delay(TimeSpan.FromSeconds(5))).ConfigureAwait(false);
    }

    /// <summary>Leaving: free the seat, show offline, give both a moment.</summary>
    private async Task WaitIdleAsync(TimeSpan patience)
    {
        if (Session.Busy)
        {
            _stop.Set();
        }
        await Task.WhenAny(Task.WhenAll(LeaveAsync(), SessionTask), Task.Delay(patience)).ConfigureAwait(false);
    }

    private async Task RunSessionAsync()
    {
        string? error = null;
        try
        {
            await SessionAsync().ConfigureAwait(false);
        }
        catch (LauncherException e)
        {
            error = e.Message;
        }
        catch (ApiException e)
        {
            ConsentRefused(e);
            error = Reason(e);
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException or OperationCanceledException)
        {
            error = e.Message;
        }
        _seat = null;
        _lobbySeat = null;
        if (error is not null)
        {
            Note(error);
        }
        Mutate(() => (_sessionState, _sessionError, _seatSnapshot, _gameRunning) = (error is null ? SessionState.Idle : SessionState.Failed, error, null, false));
    }

    private async Task SessionAsync()
    {
        var life = _life.Token;
        var s = Settings;
        var target = _targets.Get(s.Target);
        var install = GameFinder.Detect(target, s.Game);
        if (ConfigProblem(s, Profile, install is not null, target.FolderHint) is { } missing)
        {
            throw new LauncherException(missing);
        }
        if (HostedGameProblem is { } hosted)
        {
            throw new LauncherException(hosted); // that game has its own seat: a second one would only fight it
        }
        if (!LocalApiUp)
        {
            throw new LauncherException(Strings.AnotherLauncher(s.LocalPort));
        }
        // Before any file is written or the server asked: the hook only fits some runtimes and game versions.
        Note($"game version: {install!.GameVersion ?? "unknown"}");
        var check = target.Check(install);
        if (check.Problem is { } gate)
        {
            throw new LauncherException(check.Explain is null ? gate : $"{gate} ({check.Explain})");
        }
        // The game must be set up for this runtime (Launcher.GameSetup.cs): the game itself would stop at once, or run old code.
        if (SetupRunning)
        {
            throw new LauncherException(Strings.SetupRunning);
        }
        if (target.SetupNeeded(install) is { } setup)
        {
            throw new LauncherException(setup.Message);
        }
        // The rest of the play checklist (the runtime's update, the game's version): PLAY never starts past a row that
        // blocks it. ForzaMP's files are the exception: PLAY brings them in line itself, below, and refuses if it cannot.
        if (Checklist.Blocking.FirstOrDefault(i => i.Id is CheckId.Runtime or CheckId.GameCopy or CheckId.GameVersion or CheckId.GameSetup) is { } blocked)
        {
            throw new LauncherException(blocked.Status);
        }
        string? gameId;
        lock (_gate)
        {
            gameId = _playGame;
        }
        // The runtime runs one game at a time: a second start would only fight the first (or be refused by it).
        if (LaunchesGame(s) && target.Capabilities.HasFlag(TargetCapabilities.Launch) && target.RunningGame(install) is { } other)
        {
            throw new LauncherException(Strings.GameRunsOther(Games.FirstOrDefault(g => g.Id == other)?.Name ?? target.DisplayName));
        }
        if (!IsOnline(s))
        {
            await OfflineSessionAsync(s, target, install, gameId, life).ConfigureAwait(false);
            return;
        }
        // The game being played is the X-Fi-Game of every game-scoped request: known, or PLAY stops here (never made up).
        var played = PlayedGame(gameId);
        var who = Ident() ?? throw new LauncherException(Profile.Message ?? Strings.SignInFirst);
        var api = Api(s.Server, played.Key);
        var status = await api.StatusAsync(life).ConfigureAwait(false);
        if (!status.Serves(played.Key))
        {
            throw new LauncherException(Strings.GameNotOnServer(played.Name)); // never a refusal of the server itself (SEAT_API.md §8)
        }
        var seat = new SeatSession(api, s.Seat, (fresh, cancel) => IdentityTokenAsync(who, fresh, cancel), Note, _clock, _options.BusyRetry, restarted: ServerRestarted);
        try
        {
            await SyncIntegrationAsync(force: false).ConfigureAwait(false);
        }
        catch (LauncherException e)
        {
            Note($"game patch: {e.Message}");
        }
        var integration = target.Inspect(install, Package);
        if (!integration.Ok)
        {
            throw new LauncherException($"{integration.Summary} ({string.Join("; ", integration.Lines)})");
        }
        var address = string.Create(CultureInfo.InvariantCulture, $"127.0.0.1:{(_local.Port != 0 ? _local.Port : s.LocalPort)}");
        var server = ClientConfig.ServerBase(s.Server);
        // The game session's fields once seated, none before (never a stale session from another server or game). A seat that
        // lapses keeps them: the session and its key live on and the next heartbeat seats it again (SEAT_API.md §10.4), so the
        // file only drops them when the session itself is gone.
        using var host = new PlayerHost(ServerHost.BundledProgram(LauncherFolder), server, Path.Combine(LauncherFolder, "logs", "private-host.log"), Note, _clock);
        SessionGame? written = null;
        void Write(GameSession? seated)
        {
            written = seated switch
            {
                { Seated: true } g => new SessionGame(g.Game, g.GameBase, g.UdpEndpoint, g.Xuid, g.ProfileId),
                { } g when written is { } w && w.Game == g.Game => w,
                _ => null,
            };
            target.WriteSession(install, new SessionFile(server, who.Name, address, Token, written, s.Slot, LauncherExe));
        }

        Write(null);
        // A missing consent, or an account that was signed out, comes back here, before the server is asked for a seat.
        await PresenceTokenAsync(life).ConfigureAwait(false);
        _seat = seat;
        IGameProcess? game = null;
        try
        {
            if (s.Seat == SeatMode.Start)
            {
                Note($"taking a seat on {s.Server} for {played.Key}");
                // The game starts only once seated.
                if (await TakeSeatAsync(seat, life).ConfigureAwait(false) is not { } seated)
                {
                    return; // STOP while queued
                }
                Write(seated);
            }
            else
            {
                Note("you'll get a seat when you go online in the game");
            }
            EnforceOnlineOwned(target, install);
            EnforceOverlayOwned(target, install);
            var launches = LaunchesGame(s) && target.Capabilities.HasFlag(TargetCapabilities.Launch);
            if (launches)
            {
                Note("starting the game");
                GameStarting();
                game = target.Launch(install, new LaunchOptions(s.LaunchCommand.Length == 0 ? null : s.LaunchCommand, gameId));
            }
            else
            {
                Note("ready: start the game from Steam");
                GameStarting();
            }

            var notices = new SessionNotices(_clock);
            while (true)
            {
                FollowGameState(seat); // the hook's mode, reported while seated (CR-S173)
                if (await seat.TickAsync(life).ConfigureAwait(false) is { Changed: true } tick)
                {
                    Write(tick.Session);
                }
                host.Follow(seat.Current); // this PC runs its player's private lobbies while the session lasts
                var snap = await seat.SnapshotAsync().ConfigureAwait(false);
                bool running;
                if (game is not null)
                {
                    if (game.HasExited)
                    {
                        Note(string.Create(CultureInfo.InvariantCulture, $"game exited (exit code: {game.ExitCode}); seat released"));
                        GameEnded(install, game.ExitCode);
                        return;
                    }
                    running = true;
                }
                else
                {
                    running = target.IsRunning(install);
                }
                Mutate(() => (_sessionState, _seatSnapshot, _gameRunning) = (SessionState.Running, snap, running));
                // "Connected, press LB+RB" is for the player in the game: only once the game itself went online through the
                // hook (its first seat ask), not when the process starts and the launcher's window is still in front
                if (notices.Step(snap, running && seat.GameAsked, ServerLabel(s), Strings.T("overlay.shortcut." + s.Ui.OverlayShortcut.WireName())) is { } notice)
                {
                    Toast(notice);
                }
                if (await _stop.WaitAsync(_options.Tick, life).ConfigureAwait(false))
                {
                    Note("stopped; seat released");
                    return;
                }
            }
        }
        finally
        {
            await seat.ReleaseAsync().ConfigureAwait(false);
            game?.Dispose();
        }
    }

    /// <summary>
    /// PLAY with no server: the game, and nothing online. The integration is still brought in line
    /// (the overlay is ForzaMP's), and the session file names only this launcher's local API
    /// (<c>launcher</c>, <c>launcher_token</c>, <c>launcher_exe</c>): with no <c>server</c>,
    /// <c>name</c> or game session the mod stays dormant for online play (its Online Play asks the
    /// local API for a seat and is refused with <see cref="Strings.OnlineOffInGame"/>) and still
    /// brings the launcher over the game. The session lasts while the game runs.
    /// </summary>
    private async Task OfflineSessionAsync(LauncherSettings s, IGameTarget target, GameInstall install, string? gameId, CancellationToken life)
    {
        try
        {
            await SyncIntegrationAsync(force: false).ConfigureAwait(false);
        }
        catch (LauncherException e)
        {
            Note($"game patch: {e.Message}");
        }
        var integration = target.Inspect(install, Package);
        if (!integration.Ok)
        {
            throw new LauncherException($"{integration.Summary} ({string.Join("; ", integration.Lines)})");
        }
        var address = string.Create(CultureInfo.InvariantCulture, $"127.0.0.1:{(_local.Port != 0 ? _local.Port : s.LocalPort)}");
        // Also takes away what an online session left there: the server, the name, the game session.
        target.WriteSession(install, SessionFile.Offline(address, Token, LauncherExe));
        Note("playing offline: no server is set (SETTINGS > ONLINE), so no seat is taken and no server is contacted");

        IGameProcess? game = null;
        try
        {
            EnforceOverlayOwned(target, install);
            var launches = LaunchesGame(s) && target.Capabilities.HasFlag(TargetCapabilities.Launch);
            if (launches)
            {
                Note("starting the game");
                GameStarting();
                game = target.Launch(install, new LaunchOptions(s.LaunchCommand.Length == 0 ? null : s.LaunchCommand, gameId));
            }
            else
            {
                Note("ready: start the game from Steam");
                GameStarting();
            }
            var seen = false; // started elsewhere (Steam): the session ends when that game does
            while (true)
            {
                bool running;
                if (game is not null)
                {
                    if (game.HasExited)
                    {
                        Note(string.Create(CultureInfo.InvariantCulture, $"game exited (exit code: {game.ExitCode})"));
                        GameEnded(install, game.ExitCode);
                        return;
                    }
                    running = true;
                }
                else
                {
                    running = target.IsRunning(install);
                    if (seen && !running)
                    {
                        Note("the game was closed");
                        GameEnded(install, null);
                        return;
                    }
                    seen |= running;
                }
                Mutate(() => (_sessionState, _gameRunning) = (SessionState.Running, running));
                if (await _stop.WaitAsync(_options.Tick, life).ConfigureAwait(false))
                {
                    Note("stopped");
                    return;
                }
            }
        }
        finally
        {
            game?.Dispose();
        }
    }

    /// <summary>The server as its toasts name it: its own name, else the host of its address.</summary>
    private string ServerLabel(LauncherSettings s) =>
        Server.Name is { Length: > 0 } name ? name
        : Uri.TryCreate(ClientConfig.ServerBase(s.Server), UriKind.Absolute, out var uri) ? uri.Host : s.Server;

    /// <summary>
    /// The game PLAY was asked for, as the server knows it: its <see cref="TargetGame.GameKey"/> (the <c>X-Fi-Game</c>) and
    /// its name. <paramref name="gameId"/> null is the one the install starts by itself, known only when it has one game.
    /// Refuses (before anything is written or asked) when no game id is known: the header is never guessed.
    /// </summary>
    private (string Key, string Name) PlayedGame(string? gameId)
    {
        var games = Games;
        var game = gameId is null ? games.Count == 1 ? games[0] : null : games.FirstOrDefault(g => g.Id == gameId);
        if (game is null)
        {
            throw new LauncherException(Strings.PlayNoGame);
        }
        return game.GameKey is { Length: > 0 } key ? (key, game.Name) : throw new LauncherException(Strings.PlayUnknownGame(game.Name));
    }

    /// <summary>
    /// The server restarted (a new <c>bootId</c>): the game session is kept (its key outlives a restart), and the presence,
    /// which lived in the server's memory, signs in again at the next request of the loops.
    /// </summary>
    private void ServerRestarted()
    {
        _presence.Forget();
        _friendsWake.Set();
    }

    /// <summary>
    /// seat = "start": create the game session and wait (queued) until seated. The seated session; null if STOP was pressed
    /// while waiting. A refusal or an unreachable server is an error (the game is not started).
    /// </summary>
    private async Task<GameSession?> TakeSeatAsync(SeatSession seat, CancellationToken life)
    {
        switch (await seat.WantAsync(life).ConfigureAwait(false))
        {
            case SeatAnswer.Seated s:
                return s.Session;
            case SeatAnswer.Refused r:
                throw new LauncherException(r.Message);
            case SeatAnswer.Unavailable u:
                Note($"no seat: {u.Message}");
                if ((await seat.SnapshotAsync().ConfigureAwait(false)).Phase != SeatPhase.Busy)
                {
                    throw new LauncherException(Strings.Unreachable);
                }
                break; // busy (gamertag in use, queue full): wait here, retrying
            default:
                break;
        }
        while (true)
        {
            var (session, _) = await seat.TickAsync(life).ConfigureAwait(false);
            var snap = await seat.SnapshotAsync().ConfigureAwait(false);
            if (snap.Phase == SeatPhase.Refused)
            {
                throw new LauncherException(snap.Message ?? "");
            }
            if (session is { Seated: true })
            {
                return session;
            }
            Mutate(() => (_sessionState, _seatSnapshot, _gameRunning) = (SessionState.Running, snap, false));
            if (await _stop.WaitAsync(_options.Tick, life).ConfigureAwait(false))
            {
                Note("stopped; seat released");
                return null;
            }
        }
    }
}