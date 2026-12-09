// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-or-later; see LICENSE.
using ForzaMP.Core.Targets;
using ForzaMP.Core.Updates;

namespace ForzaMP.Core;

/// <summary>The game folder and ForzaMP's integration in it (the probe or mod files), through the selected <see cref="IGameTarget"/>.</summary>
public sealed partial class Launcher
{
    /// <summary>The bundled integration files: <c>game/</c> next to the launcher, as in the release zip.</summary>
    public const string BundleFolder = "game";

    private readonly SemaphoreSlim _integrationWork = new(1, 1);
    private IntegrationPackage? _package;

    /// <summary>The integration files for this version, once known.</summary>
    private IntegrationPackage? Package
    {
        get
        {
            lock (_gate)
            {
                return _package;
            }
        }
    }

    /// <summary>Looks at the configured folder through the selected target (reads files; no lock held).</summary>
    private void InspectGame(out GameInstall? install, out TargetCheck? check, out IntegrationReport? integration)
    {
        var s = Config.Settings;
        var target = _targets.Get(s.Target);

        install = GameFinder.Detect(target, s.Game);
        (check, integration) = (null, null);
        if (install is null)
        {
            return;
        }
        try
        {
            check = target.Check(install);
            integration = target.Inspect(install, Package);
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException)
        {
            // the folder went away between two looks: the next refresh says so
        }
    }

    /// <summary>Refreshes <see cref="Game"/> from the disk (the player may have updated the runtime, or enabled the mod, with the launcher open).</summary>
    private void RefreshGame()
    {
        InspectGame(out var install, out var check, out var integration);
        var setup = InspectSetup(install);
        var (games, running) = InspectGames(install); // the Home cards and their pictures (Launcher.Games.cs)
        Mutate(() =>
        {
            _install = install;
            _check = check;
            _setupStatus = setup;
            (_games, _runningGame) = (games, running);
            // The same verdict keeps the same object, so the window is not told every two seconds.
            if (integration is null || _integration is null || integration.State != _integration.State || integration.Summary != _integration.Summary
                || !integration.Lines.SequenceEqual(_integration.Lines))
            {
                _integration = integration;
            }
        });
        FollowGameSettings();
        PublishModRecord(); // the mod finds this launcher in its own folder (portable)
    }

    /// <summary>
    /// Looks for the game (ForzaMP Launcher's picker order): the saved folder, the launcher's own
    /// folder and its parent, then a shallow look under the usual places, off the calling thread.
    /// A folder found this way becomes the saved choice (it is one that detects).
    /// </summary>
    public async Task FindGameAsync()
    {
        var already = false;
        Mutate(() =>
        {
            already = _searching;
            _searching = true;
        });
        if (already)
        {
            return;
        }
        try
        {
            var s = Settings;
            var found = await Task.Run(
                () => GameFinder.Find(_targets, null, s.Game, LauncherFolder, s.Target, _options.SearchRoots, _life.Token), _life.Token).ConfigureAwait(false);
            if (found is { } hit && (!PathEquals(hit.Install.Root, s.Game) || hit.Target.Id != s.Target))
            {
                Note($"found {hit.Target.DisplayName} in {hit.Install.Root}");
                await SaveSettingsAsync(Settings with { Game = hit.Install.Root, Target = hit.Target.Id }).ConfigureAwait(false);
            }
        }
        catch (OperationCanceledException)
        {
            // the launcher is closing
        }
        finally
        {
            await Task.Run(RefreshGame).ConfigureAwait(false);
            Mutate(() => _searching = false);
        }
    }

    private static bool PathEquals(string a, string b) =>
        string.Equals(a.TrimEnd('\\', '/'), b.TrimEnd('\\', '/'), StringComparison.OrdinalIgnoreCase);

    /// <summary>The player picked a folder: saved only when a target recognises it (every target is asked).</summary>
    public async Task<bool> ChooseGameFolderAsync(string folder)
    {
        var hit = await Task.Run(() => _targets.Detect(folder, Settings.Target)).ConfigureAwait(false);
        if (hit is not { } found)
        {
            var hints = string.Join(" / ", _targets.All.Select(t => t.FolderHint));
            Mutate(() => _gameNote = (Strings.NotAGameFolder(hints), true));
            return false;
        }
        Mutate(() => _gameNote = null);
        await SaveSettingsAsync(Settings with { Game = found.Install.Root, Target = found.Target.Id }).ConfigureAwait(false);
        await Task.Run(RefreshGame).ConfigureAwait(false);
        return true;
    }

    /// <summary>INSTALL: turn the integration on, save, install or repair it.</summary>
    public Task InstallIntegrationAsync() => IntegrationJobAsync(async () =>
    {
        EditConfig(c => c with { Settings = c.Settings with { Patch = true } }, wakeFriends: false);
        await SyncIntegrationAsync(force: true).ConfigureAwait(false);
        if (Game.Integration is { Ok: false } bad)
        {
            throw new LauncherException($"{bad.Summary}: {string.Join("; ", bad.Lines)}");
        }
        return Game.Integration is { AsMod: true } ? Strings.ModInstalled : Strings.PatchInstalled;
    });

    /// <summary>UNINSTALL: turn the integration off (so nothing puts it back), save, and remove every ForzaMP file from the game folder.</summary>
    public Task UninstallIntegrationAsync() => IntegrationJobAsync(async () =>
    {
        if (SessionHoldsGame)
        {
            throw new LauncherException(Strings.PressStopFirst);
        }
        EditConfig(c => c with { Settings = c.Settings with { Patch = false } }, wakeFriends: false);
        var s = Settings;
        var target = _targets.Get(s.Target);
        if (GameFinder.Detect(target, s.Game) is not { } install)
        {
            throw new LauncherException(Strings.SetGameFolder(target.FolderHint));
        }
        await target.UninstallAsync(install, _life.Token).ConfigureAwait(false);
        return Strings.PatchRemoved;
    });

    private async Task IntegrationJobAsync(Func<Task<string>> job)
    {
        Mutate(() => (_gameWorking, _gameNote) = (true, null));
        (string Text, bool IsError) note;
        try
        {
            note = (await job().ConfigureAwait(false), false);
        }
        catch (Exception e) when (e is LauncherException or IOException or UnauthorizedAccessException or OperationCanceledException)
        {
            note = (e.Message, true);
        }
        await Task.Run(RefreshGame).ConfigureAwait(false);
        Mutate(() => (_gameWorking, _gameNote) = (false, note));
    }

    /// <summary>
    /// Learns the files this version's integration must be and, when it is on (or
    /// <paramref name="force"/>: INSTALL), brings the game folder in line. Throws
    /// <see cref="LauncherException"/> with what went wrong; the verdict goes to the log either way.
    /// </summary>
    internal async Task SyncIntegrationAsync(bool force)
    {
        await _integrationWork.WaitAsync(_life.Token).ConfigureAwait(false);
        try
        {
            var s = Settings;
            var target = _targets.Get(s.Target);
            if (GameFinder.Detect(target, s.Game) is not { } install)
            {
                return;
            }
            IntegrationPackage? package = null;
            string? packageProblem = null;
            try
            {
                package = LocalPackage(target, install);
                lock (_gate)
                {
                    _package = package;
                }
            }
            catch (LauncherException e)
            {
                packageProblem = e.Message;
            }
            LauncherException? failure = null;
            try
            {
                if (s.Patch || force)
                {
                    if (!force && target.KeepsOwnIntegration)
                    {
                        Note("game patch: a developer build is kept in the game folder; nothing installed");
                    }
                    else if (!target.NeedsPackage(install))
                    {
                        await target.InstallAsync(install, package ?? IntegrationPackage.Empty(Version), _life.Token).ConfigureAwait(false);
                    }
                    else
                    {
                        await target.InstallAsync(install, package ?? throw new LauncherException(packageProblem ?? Strings.PackageMissing(Version)), _life.Token).ConfigureAwait(false);
                    }
                }
            }
            catch (LauncherException e)
            {
                failure = e;
            }
            catch (Exception e) when (e is IOException or UnauthorizedAccessException)
            {
                failure = new LauncherException(e.Message, e);
            }
            // The verdict, for bug reports.
            RefreshGame();
            if (target.Check(install) is { } check)
            {
                Note($"game: {check.Problem ?? check.Explain ?? check.Status.ToString()}");
            }
            if (Game.Integration is { } report)
            {
                Note($"game patch: {report.Summary} [{string.Join("; ", report.Lines)}]");
            }
            if (failure is not null)
            {
                throw failure;
            }
        }
        finally
        {
            _integrationWork.Release();
        }
    }

    /// <summary>
    /// The integration files for this launcher's version: the <c>game/</c> folder next to the launcher.
    /// The release zip brings that folder with the launcher (and every update installs the whole zip), so
    /// nothing is downloaded here: a folder that is missing is reported.
    /// </summary>
    private IntegrationPackage LocalPackage(IGameTarget target, GameInstall install)
    {
        var assets = target.PackageAssetsFor(install);
        if (assets.Count == 0)
        {
            return IntegrationPackage.Empty(Version);
        }
        return Bundled(Path.Combine(LauncherFolder, BundleFolder), Version, assets) ?? throw new LauncherException(Strings.PackageMissing(Version));
    }

    /// <summary>
    /// The integration files in <paramref name="folder"/>, by name; null when a required one is missing.
    /// No signature or hash is checked. A zip asset may be there unpacked instead
    /// (<see cref="PackageAsset.Unpacked"/>): every file of that folder. A path that leaves the folder is never taken.
    /// </summary>
    internal static IntegrationPackage? Bundled(string folder, string version, IReadOnlyList<PackageAsset> assets)
    {
        try
        {
            var root = Path.GetFullPath(folder) + Path.DirectorySeparatorChar;
            var files = new Dictionary<string, string>(StringComparer.Ordinal);
            foreach (var asset in assets)
            {
                var path = Path.GetFullPath(Path.Combine(folder, asset.Name));
                if (path.StartsWith(root, StringComparison.OrdinalIgnoreCase) && File.Exists(path))
                {
                    files[asset.Name] = path;
                    continue;
                }
                var unpacked = asset.Unpacked is { } prefix ? Path.GetFullPath(Path.Combine(folder, prefix)) : null;
                if (unpacked is not null && unpacked.StartsWith(root, StringComparison.OrdinalIgnoreCase) && Directory.Exists(unpacked))
                {
                    foreach (var file in Directory.EnumerateFiles(unpacked, "*", SearchOption.AllDirectories))
                    {
                        files[Path.GetRelativePath(folder, file).Replace('\\', '/')] = file;
                    }
                }
                else if (asset.Required)
                {
                    return null;
                }
            }
            return new IntegrationPackage(version, files);
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException or ArgumentException)
        {
            return null;
        }
    }
}