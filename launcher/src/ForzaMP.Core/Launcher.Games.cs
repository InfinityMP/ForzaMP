// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-or-later; see LICENSE.
using ForzaMP.Core.Targets;

namespace ForzaMP.Core;

/// <summary>
/// The games of the install in use (<see cref="ILauncher.Games"/>): every one is a card on Home, with the picture the
/// target made from the player's own copy (<see cref="IGameTarget.Games"/>) in <c>cache\</c> beside the launcher, and
/// which of them runs (<see cref="ILauncher.RunningGame"/>). Looked at again with the game folder, every two seconds.
/// The pictures stay on this PC: they are in no report, no log and no request.
/// </summary>
public sealed partial class Launcher
{
    /// <summary>The folder of what the launcher can make again (beside the exe: the launcher is portable).</summary>
    public const string CacheFolderName = "cache";

    /// <summary>How long a game's windows get to close it before what is left is ended (<see cref="CloseGameAsync"/>).</summary>
    private static readonly TimeSpan ClosePatience = TimeSpan.FromSeconds(8);

    // under _gate
    private IReadOnlyList<TargetGame> _games = [];
    private string? _runningGame;

    /// <summary>The game PLAY was asked for (<see cref="PlayAsync"/>); null: the one the install starts by itself.</summary>
    private string? _playGame;


    private volatile IReadOnlyList<TargetGame> _gamesView = [];
    private volatile string? _runningGameView;

    public IReadOnlyList<TargetGame> Games => _gamesView;

    public string? RunningGame => _runningGameView;

    /// <summary>The games of an install and which one runs (reads small files and the process list; no lock held). Never throws.</summary>
    private (IReadOnlyList<TargetGame> Games, string? Running) InspectGames(GameInstall? install)
    {
        if (install is null)
        {
            return ([], null);
        }
        var target = _targets.Get(install.TargetId);
        try
        {
            return (target.Games(install, Path.Combine(LauncherFolder, CacheFolderName)), target.RunningGame(install));
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException or InvalidDataException or ArgumentException or NotSupportedException)
        {
            Note($"games: {e.GetType().Name}");
            return ([], null);
        }
    }

    /// <summary>The views of the games (under the lock, from <see cref="Rebuild"/>); true when one changed.</summary>
    private bool RebuildGames()
    {
        var changed = false;
        if (!_gamesView.SequenceEqual(_games))
        {
            _gamesView = _games;
            changed = true;
        }
        if (_runningGameView != _runningGame)
        {
            _runningGameView = _runningGame;
            changed = true;
        }
        return changed;
    }

    /// <summary>
    /// Ends the game that runs: asked to close first (it saves and ends as from its own menu), ended by force only when
    /// it is still there after a few seconds. True when no game runs any more. A session that holds a seat for it ends
    /// with it, as when the player closes the game.
    /// </summary>
    public async Task<bool> CloseGameAsync()
    {
        var s = Settings;
        var target = _targets.Get(s.Target);
        if (GameFinder.Detect(target, s.Game) is not { } install)
        {
            return true;
        }
        Note("closing the game");
        var closed = await Task.Run(() => target.CloseGame(install, ClosePatience)).ConfigureAwait(false);
        Note(closed ? "the game was closed" : "the game could not be closed");
        await Task.Run(RefreshGame).ConfigureAwait(false);
        return closed;
    }
}
