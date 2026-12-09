// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-or-later; see LICENSE.
namespace ForzaMP.Core.Targets;

/// <summary>
/// One game ForzaMP can run and hook into: a plain executable today; an emulator or a port
/// later. The server is one service for all of them; a target owns everything that
/// differs per solution: finding and identifying an install, the version gates, the files that
/// put ForzaMP into it (a hook beside the exe, or a mod), the session file the hook reads, and
/// how the game starts. The launcher core and the window only ever talk to this interface.
/// </summary>
public interface IGameTarget
{
    /// <summary>Stable id, saved in the settings (<c>target = "executable"</c>).</summary>
    string Id { get; }

    /// <summary>What the player sees, e.g. "Game executable".</summary>
    string DisplayName { get; }

    /// <summary>What a folder must hold, for the folder picker's title and hints ("the folder with the game's .exe").</summary>
    string FolderHint { get; }

    TargetCapabilities Capabilities { get; }

    /// <summary>The install in this folder, or null when the folder is not one (never throws for a bad folder).</summary>
    GameInstall? Detect(string folder);

    /// <summary>Where to look when nothing was chosen yet (shallow look-around roots).</summary>
    IEnumerable<string> SearchRoots();

    /// <summary>Version and rebuild gates for an install: what blocks play, and how to fix it.</summary>
    TargetCheck Check(GameInstall install);

    /// <summary>
    /// The versions of the game ForzaMP plays on with this target; empty: any. <see cref="Check"/>
    /// refuses an install set up from another one (<see cref="TargetGate.GameVersion"/>); the play checklist names them.
    /// </summary>
    IReadOnlyList<string> GameVersions => [];

    /// <summary>The state of ForzaMP's integration in this install (probe/mod files), against the package the launcher carries.</summary>
    IntegrationReport Inspect(GameInstall install, IntegrationPackage? package);

    /// <summary>Installs or repairs the integration. The game must be closed.</summary>
    Task<IntegrationReport> InstallAsync(GameInstall install, IntegrationPackage package, CancellationToken cancel);

    /// <summary>Removes every ForzaMP file and puts back what was there.</summary>
    Task UninstallAsync(GameInstall install, CancellationToken cancel);

    /// <summary>Writes (atomically) what the hook reads at start: the session file (forzamp.toml).</summary>
    void WriteSession(GameInstall install, SessionFile session);

    /// <summary>Drops the game session's lines from the session file (after a profile delete): its ids are that profile's.</summary>
    void ForgetSession(GameInstall install);

    /// <summary>Starts the game; null when the player starts it elsewhere (Steam).</summary>
    IGameProcess? Launch(GameInstall install, LaunchOptions options);

    /// <summary>Whether this target's game is running (also when not started by us).</summary>
    bool IsRunning(GameInstall install);

    /// <summary>
    /// The process ids of this target's running game, as this process sees them (under Wine: this
    /// prefix's): the window looks for the game's window with them. Empty when not running or not known.
    /// </summary>
    IReadOnlyList<int> ProcessIds(GameInstall install) => [];

    /// <summary>Extra files for a bug report (game logs, redacted session file, a system line per file).</summary>
    IEnumerable<SupportItem> SupportItems(GameInstall install);

    // ---- additions with defaults (a target that needs none of them implements nothing) -----

    /// <summary>
    /// The release assets that make this target's <see cref="IntegrationPackage"/>. The launcher
    /// core finds them (the <c>game/</c> folder next to the launcher, else this launcher's
    /// GitHub release) and hands them over; no signature or hash is checked.
    /// </summary>
    IReadOnlyList<PackageAsset> PackageAssets => [];

    /// <summary>
    /// The assets this install needs (when the hook differs by install: a mod on one runtime, a patch
    /// beside the exe on another). The default: <see cref="PackageAssets"/>, whatever the install.
    /// </summary>
    IReadOnlyList<PackageAsset> PackageAssetsFor(GameInstall install) => PackageAssets;

    /// <summary>
    /// False when <see cref="InstallAsync"/> needs no files for this install right now (the game
    /// already carries the hook). The
    /// core then calls it with <see cref="IntegrationPackage.Empty"/> even when offline.
    /// </summary>
    bool NeedsPackage(GameInstall install) => true;

    /// <summary>
    /// A developer keeps their own build of the integration in the game (FORZAMP_DEV_PROBE=1): the
    /// core then installs only when the player presses INSTALL, never by itself on start or PLAY.
    /// </summary>
    bool KeepsOwnIntegration => false;

    /// <summary>
    /// A per-player setting that ForzaMP's hook keeps inside the game; null when unset or when this
    /// target has none (the default).
    /// </summary>
    string? ReadModSetting(GameInstall install, string key) => null;

    /// <summary>
    /// Changes such a setting (null removes it) while the game is closed. False: this target has
    /// none. Throws <see cref="LauncherException"/> with what the player must do (close the game,
    /// start it once) or why the file could not be written.
    /// </summary>
    bool WriteModSetting(GameInstall install, string key, string? value) => false;

    /// <summary>
    /// The game's own settings (video, sound, controls...) that the launcher may edit for this
    /// install, as data the window draws (launcher/docs/TARGETS.md, "Game settings"); null when
    /// this target has none. Called often: keep it to reading a small file, and return the same
    /// object while nothing changed. The default: none.
    /// </summary>
    GameSettingsSchema? GameSettings(GameInstall install) => null;

    /// <summary>
    /// The values the game has set, by setting id; a setting at its default is absent (see
    /// <see cref="GameSettingsSchema.Effective"/>). Never throws: an unreadable file reads as empty.
    /// </summary>
    IReadOnlyDictionary<string, string> ReadGameSettings(GameInstall install) => new Dictionary<string, string>();

    /// <summary>
    /// Changes settings (id to value; null puts a setting back to its default), atomically and
    /// keeping everything else in the game's file as it is. Throws <see cref="LauncherException"/>
    /// with a message for the player: an unknown setting, a value it does not take
    /// (<see cref="GameSetting.Normalize"/>), a locked setting, a game that runs and would not see
    /// the change or would write over it, a file that cannot be written.
    /// </summary>
    void WriteGameSettings(GameInstall install, IReadOnlyDictionary<string, string?> changes) => throw new LauncherException(Strings.TargetHasNone);

    /// <summary>
    /// The one build of this target's runtime that the launcher installs and updates itself
    /// (<see cref="RuntimeInstaller"/>), pinned in the launcher's source; null when the player
    /// installs the runtime themselves. Never "the newest release": see <see cref="RuntimeManifest"/>.
    /// </summary>
    RuntimeManifest? Runtime => null;

    /// <summary>Where the player gets the runtime themselves (its own page, opened in the browser); null when it has none.</summary>
    Uri? GetPage => null;

    /// <summary>
    /// The setup that makes the game playable in this install, when the launcher runs it (for
    /// example building the game from the player's own copy): whether one is needed now and
    /// the copy the last one used. Null (the default): this target has none, or the player does it
    /// elsewhere (an emulator needs none). Called every 2 s: read at most a small file.
    /// </summary>
    GameSetupStatus? SetupStatus(GameInstall install) => null;

    /// <summary>Why the game must be set up before PLAY, or null: it blocks PLAY, after the game folder and before the integration.</summary>
    GameSetupPlan? SetupNeeded(GameInstall install) => SetupStatus(install)?.Needed;

    /// <summary>
    /// Runs the setup to its end, reporting where it is. Never throws for a failure: the result
    /// carries a stable code and a message for the player. Refused while the game runs and while
    /// another setup of the install runs. Cancelling ends everything it started and throws
    /// <see cref="OperationCanceledException"/>; a setup that was stopped must continue, not start
    /// over, when it is run again. The player's copy of the game is only read.
    /// </summary>
    Task<GameSetupResult> RunSetupAsync(GameInstall install, GameSetupRequest request, IProgress<GameSetupProgress>? progress, CancellationToken cancel) =>
        Task.FromResult(GameSetupResult.Refused("none", Strings.SetupNone));

    /// <summary>
    /// What the launcher's file picker lists for the player's own copy of the game: the files that can be one (by
    /// extension) and the folders that hold one (marked in the list). The default: every file.
    /// </summary>
    Files.PickFilter GameCopyFilter => Files.PickFilter.Any;

    /// <summary>
    /// Why <paramref name="path"/> is not a copy of the game <see cref="RunSetupAsync"/> takes, in words for the
    /// player; null when it is one (or when this target has no setup). Never throws; reads little.
    /// </summary>
    string? GameCopyProblem(string? path) => null;

    /// <summary>
    /// Whether a folder looks like an install, for the picker's mark: one or two file checks, no
    /// reading (<see cref="Detect"/> stays the judge of a choice).
    /// </summary>
    bool LooksLikeInstall(string folder) => Detect(folder) is not null;

    /// <summary>
    /// Writes the game settings the launcher keeps for an install it manages (shown locked in
    /// <see cref="GameSettings"/>). Called after the launcher installed or updated the runtime and
    /// before a setup; does nothing while the game runs. Returns what it changed, for the log.
    /// </summary>
    IReadOnlyList<string> ApplyOwnedSettings(GameInstall install) => [];

    /// <summary>
    /// Settings every player of an online session must share: locked in the launcher while a server is
    /// chosen, and written before an online session. (Id, value, why: shown on the locked row.)
    /// </summary>
    IReadOnlyList<(string Id, string Value, string Why)> OnlineOwnedSettings => [];

    /// <summary>
    /// The game's own settings that would fight the overlay for the player's
    /// <paramref name="shortcut"/> (e.g. its menu's pad shortcut), with the value that does
    /// not. Online or not: the launcher writes them before every start and whenever the shortcut
    /// changes (not while the game runs), and never shows their rows. (Id, value.)
    /// </summary>
    IReadOnlyList<(string Id, string Value)> OverlayOwnedSettings(Overlay.OverlayShortcut shortcut) => [];

    /// <summary>
    /// The games this install runs, each a card on Home (a runtime that plays several games lists every one; the
    /// default: the install's one game, id ""). A game's <see cref="TargetGame.CoverPath"/> is an image file (PNG or
    /// JPEG) under <paramref name="cacheFolder"/> (the launcher's <c>cache\</c>, beside its exe), made once from the
    /// player's own copy and found again on later calls; null when there is none. Never throws (an unreadable install
    /// lists nothing); called every couple of seconds off the window's thread: read small files, copy only what changed.
    /// The pictures are the player's own: shown on this PC only, never sent anywhere, never in a report or a release.
    /// </summary>
    IReadOnlyList<TargetGame> Games(GameInstall install, string cacheFolder) => [new TargetGame("", DisplayName, null)];

    /// <summary>
    /// Which of <see cref="Games"/> runs now (its id), or null when none does. The default: the one game, while
    /// <see cref="IsRunning"/>. Reads the process list: not for a tight loop.
    /// </summary>
    string? RunningGame(GameInstall install) => IsRunning(install) ? "" : null;

    /// <summary>
    /// Ends the running game: its windows are asked to close (the game saves and ends as from its own menu), and only
    /// what still runs after <paramref name="patience"/> is ended by force. True when nothing of it runs any more.
    /// Blocks up to about twice <paramref name="patience"/>: call it off the window's thread.
    /// </summary>
    bool CloseGame(GameInstall install, TimeSpan patience) => GameProcesses.Close(ProcessIds(install), patience);

    /// <summary>
    /// The games of this install a self-hosted server can serve, by the server's game id (<see cref="GameKeys"/>), each with
    /// the folder its game data is built from (<c>forzamp-server host --game-dir &lt;id&gt;=&lt;folder&gt;</c>, OD-254 §5.4).
    /// Only read: nothing of the install is changed. The default: none.
    /// </summary>
    IReadOnlyList<(string Game, string Folder)> ServerGameFolders(GameInstall install) => [];
}

/// <summary>A game an install runs (<see cref="IGameTarget.Games"/>).</summary>
/// <param name="Id">Stable within the install ("" for an install's one game); what <see cref="LaunchOptions.GameId"/> names.</param>
/// <param name="Name">What the player sees on its card and its settings page.</param>
/// <param name="CoverPath">Its picture, from the player's own copy, cached beside the launcher; null when none.</param>
public sealed record TargetGame(string Id, string Name, string? CoverPath)
{
    /// <summary>
    /// The game's id in the server's GameDefinition catalog (<see cref="GameKeys"/>: <c>fh2</c>, <c>fm5</c>, <c>fh3</c>), sent as
    /// <c>X-Fi-Game</c> on every request to a server; null when the title is not one the servers know (no header).
    /// </summary>
    public string? GameKey { get; init; }
}

/// <summary>The one table from a runtime's title ids to the server's game ids (DESIGN section 8, A10).</summary>
public static class GameKeys
{
    /// <summary>The header every request to a server carries: the game it is for.</summary>
    public const string Header = "X-Fi-Game";

    private static readonly Dictionary<string, string> AzimuthTitles = new(StringComparer.OrdinalIgnoreCase)
    {
        ["1a96545b"] = "fh2",
        ["7b35d917"] = "fm5",
        ["4ce1dfab"] = "fh3",
    };

    /// <summary>The server's id for an Azimuth title id; null for an unknown title.</summary>
    public static string? ForAzimuthTitle(string titleId) => AzimuthTitles.GetValueOrDefault(titleId);
}

/// <summary>Ending a game's processes, gracefully first (<see cref="IGameTarget.CloseGame"/>).</summary>
public static class GameProcesses
{
    /// <summary>Asks each process's main window to close, waits up to <paramref name="patience"/>, then kills what is left. True when all are gone.</summary>
    public static bool Close(IReadOnlyList<int> ids, TimeSpan patience)
    {
        ArgumentNullException.ThrowIfNull(ids);
        var processes = new List<System.Diagnostics.Process>();
        foreach (var id in ids)
        {
            try
            {
                processes.Add(System.Diagnostics.Process.GetProcessById(id));
            }
            catch (ArgumentException)
            {
                // already gone
            }
        }
        try
        {
            foreach (var p in processes)
            {
                Try(() => p.CloseMainWindow());
            }
            var gone = processes.All(p => Try(() => p.WaitForExit(patience)) ?? true);
            if (gone)
            {
                return true;
            }
            foreach (var p in processes)
            {
                Try(() =>
                {
                    p.Kill(entireProcessTree: true);
                    return true;
                });
            }
            return processes.All(p => Try(() => p.WaitForExit(patience)) ?? true);
        }
        finally
        {
            foreach (var p in processes)
            {
                p.Dispose();
            }
        }
    }

    /// <summary>A process call that may find it gone (or not ours to touch): null then.</summary>
    private static bool? Try(Func<bool> call)
    {
        try
        {
            return call();
        }
        catch (Exception e) when (e is InvalidOperationException or System.ComponentModel.Win32Exception or NotSupportedException or AggregateException)
        {
            return null;
        }
    }
}

/// <param name="Name">The file's name in the release.</param>
/// <param name="Required">A release without it has no integration for this target.</param>
/// <param name="Label">What the player calls it, for errors ("game patch download failed: …").</param>
/// <param name="Unpacked">
/// For a zip: the folder that may stand for it in the launcher's <c>game/</c> folder, with every
/// file under it (<c>mods/forzamp</c> for
/// <c>forzamp-mod.zip</c>). The package then carries those files by their path under <c>game/</c>.
/// </param>
public sealed record PackageAsset(string Name, bool Required, string Label, string? Unpacked = null);

[Flags]
public enum TargetCapabilities
{
    None = 0,
    Friends = 1,
    FriendRooms = 8,
    /// <summary>The launcher can start the game itself (else: "start it from Steam / the emulator").</summary>
    Launch = 16,
}

/// <summary>A found install. <paramref name="Version"/> is the runtime's, <paramref name="GameVersion"/> the game's.</summary>
public sealed record GameInstall(string TargetId, string Root, string Executable, string? Version, string? GameVersion, string? DataRoot);

public enum TargetStatus { Missing, Unsupported, NeedsRebuild, NoIntegration, Ready }

/// <param name="Problem">What blocks play, verbatim for the player; null when nothing does.</param>
/// <param name="Explain">Longer text (hover/details).</param>
/// <param name="FixUrl">Where to get a supported build (opened in the browser), if any.</param>
/// <param name="FixLabel">Button text for <paramref name="FixUrl"/>, e.g. "Get 1.2.0".</param>
public sealed record TargetCheck(TargetStatus Status, string? Problem, string? Explain, Uri? FixUrl, string? FixLabel)
{
    /// <summary>Which gate <see cref="Problem"/> is: the runtime, the game's version, or a game built for another runtime.</summary>
    public TargetGate Gate { get; init; }
}

/// <summary>What a <see cref="TargetCheck"/> refuses: the play checklist puts it on the row it belongs to.</summary>
public enum TargetGate
{
    /// <summary>Nothing, or not said (a target that does not tell: the runtime's row).</summary>
    None,

    /// <summary>The runtime is missing, unknown or not one ForzaMP supports.</summary>
    Runtime,

    /// <summary>The game was set up from a version ForzaMP does not play on (<see cref="IGameTarget.GameVersions"/>).</summary>
    GameVersion,

    /// <summary>The game was built for another runtime and must be set up again.</summary>
    Rebuild,
}

/// <summary><c>Disabled</c>: the files are in the game, and the game is not told to load them.</summary>
public enum IntegrationState { Installed, Unverified, Missing, Outdated, Damaged, HostMissing, Mod, Disabled }

/// <param name="Lines">Per-file lines ("winmm.dll: v1.4.0").</param>
public sealed record IntegrationReport(IntegrationState State, string Summary, IReadOnlyList<string> Lines)
{
    public bool Ok => State is IntegrationState.Installed or IntegrationState.Unverified or IntegrationState.Mod;

    /// <summary>The integration of this install is a mod of the game, not files beside its executable: the window words it so.</summary>
    public bool AsMod { get; init; }

    /// <summary>The mod is in use and the launcher's older game patch (beside the game's exe) is still there: INSTALL takes it out.</summary>
    public bool LeftoverPatch { get; init; }

    /// <summary>Under Wine / Proton the game patch is there but the DLL override that makes Wine load it is not: INSTALL sets it.</summary>
    public bool OverrideMissing { get; init; }

    /// <summary>What blocks PLAY about ForzaMP's files in the game, for the player; null when nothing does.</summary>
    public string? Problem => !Ok ? Summary
        : LeftoverPatch ? Strings.PatchState("leftover")
        : OverrideMissing ? Strings.PatchState("no_override")
        : null;
}

/// <summary>The files the launcher carries for this version (name → path on disk).</summary>
public sealed record IntegrationPackage(string Version, IReadOnlyDictionary<string, string> Files)
{
    /// <summary>No files: for an install whose target says <see cref="IGameTarget.NeedsPackage"/> is false.</summary>
    public static IntegrationPackage Empty(string version) => new(version, new Dictionary<string, string>());
}
/// <summary>What the hook reads (forzamp.toml): see docs/TARGETS.md, "What the hook inside the game must speak".</summary>
/// <param name="Server">The server's address (<c>http(s)://host[:port]</c>); "" offline.</param>
/// <param name="Game">The game session once seated (null before, and while not seated): what the hook needs of it but its key.</param>
/// <param name="LauncherExe">The launcher's executable with forward slashes, for the mod to start it as its overlay host later; null when unknown (run from the dotnet host).</param>
public sealed record SessionFile(string Server, string Name, string Launcher, string LauncherToken, SessionGame? Game, int Slot, string? LauncherExe = null)
{
    /// <summary>
    /// The session file of a game started with no server chosen: only how to reach this launcher
    /// (for the overlay). A target writes no server, name or game session for it, so the hook
    /// stays out of the game's online play.
    /// </summary>
    public static SessionFile Offline(string launcher, string launcherToken, string? launcherExe) =>
        new("", "", launcher, launcherToken, null, 1, launcherExe);

    /// <summary>No server: see <see cref="Offline"/>.</summary>
    public bool IsOffline => Server.Length == 0;
}

/// <summary>
/// The seated game session as the hook reads it from the session file (SEAT_API.md §10.2). Its key is not here: it never
/// goes to disk (a new start takes the session over with the PIN), and the hook gets it from the local API's seat answer.
/// </summary>
/// <param name="Game">The game id (<see cref="GameKeys"/>): the hook's <c>X-Fi-Game</c>.</param>
/// <param name="GameBase">Where the game's requests go: <c>{GameBase}/{original host}/{path}</c>.</param>
/// <param name="UdpEndpoint">The server's UDP endpoint, <c>host:port</c>.</param>
/// <param name="Xuid">The player's XUID for this game (decimal).</param>
/// <param name="ProfileId">The player's profile id for this game.</param>
public sealed record SessionGame(string Game, string? GameBase, string? UdpEndpoint, string? Xuid, string? ProfileId);

/// <param name="CustomCommand">The player's own command line; null: the target's own start.</param>
/// <param name="GameId">Which of <see cref="IGameTarget.Games"/> to start; null: the one the install would start by itself.</param>
public sealed record LaunchOptions(string? CustomCommand, string? GameId = null);

public interface IGameProcess : IDisposable
{
    bool HasExited { get; }
    int? ExitCode { get; }
}

public sealed record SupportItem(string Name, string? SourcePath, string? Text);
