// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-or-later; see LICENSE.
using System.ComponentModel;
using System.Diagnostics;
using System.Text;
using System.Text.RegularExpressions;

namespace ForzaMP.Core.Targets.Azimuth;

/// <summary>
/// Azimuth (Almost There Games, almost-there-games.itch.io/azimuth): the runtime that plays the player's own
/// Xbox One games on PC. One install runs several games; each one the player added in Azimuth is a
/// <c>[title-&lt;id&gt;]</c> section of <c>data\azimuth.ini</c> (<see cref="AzimuthIni"/>) with its folder and its
/// own settings, and <c>[launcher] game</c> names the one Azimuth starts. As ForzaMP Launcher does, the launcher
/// starts <c>azimuth.exe --skip-launcher</c> in its folder, so Azimuth goes straight into that game.
/// <para>
/// Not here yet (docs/ROADMAP.md): saves. The player downloads Azimuth from its itch.io page (<see cref="OfficialPage"/>)
/// and points the launcher at its folder: the launcher never downloads it. The session file is kept in <c>data\forzamp\</c> for the hook.
/// </para>
/// </summary>
public sealed partial class AzimuthTarget : IGameTarget
{
    public const string TargetId = "azimuth";

    /// <summary>The Azimuth build ForzaMP supports, known by its version number alone (azimuth.exe's version reads this; no hash is checked).</summary>
    public const string CompatibleVersion = "1.0.4";

    /// <summary>Azimuth's official page: the only place it comes from.</summary>
    public static readonly Uri OfficialPage = new("https://almost-there-games.itch.io/azimuth");

    public Uri? GetPage => OfficialPage;

    public const string Exe = "azimuth.exe";

    /// <summary>Starts the game <c>[launcher] game</c> names, past Azimuth's own start window.</summary>
    public const string SkipLauncher = "--skip-launcher";

    private readonly Action<string> _note;
    private (string Root, DateTime Written, int Generation, GameSettingsSchema? Schema)? _schema;

    public AzimuthTarget(Action<string>? note = null) => _note = note ?? (_ => { });

    public string Id => TargetId;

    public string DisplayName => "Azimuth";

    public string FolderHint => Strings.AzimuthFolderHint;

    public TargetCapabilities Capabilities => TargetCapabilities.Friends | TargetCapabilities.Launch;

    // ---- the runtime: the player's own Azimuth, downloaded from its own page (OfficialPage); the launcher never downloads it ----

    // ---- finding it ----------------------------------------------------------------------------

    public GameInstall? Detect(string folder)
    {
        try
        {
            if (string.IsNullOrWhiteSpace(folder))
            {
                return null;
            }
            var root = Path.GetFullPath(folder).TrimEnd('\\', '/');
            var exe = Path.Combine(root, Exe);
            if (!File.Exists(exe))
            {
                return null;
            }
            return new GameInstall(TargetId, root, exe, ReadVersion(exe), null, Path.Combine(root, "data"));
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException or ArgumentException or NotSupportedException)
        {
            return null;
        }
    }

    public bool LooksLikeInstall(string folder) => File.Exists(Path.Combine(folder, Exe));

    /// <summary>The usual places a player extracts a download to (ForzaMP Launcher's list, plus Downloads\GAMES).</summary>
    public IEnumerable<string> SearchRoots()
    {
        var profile = Environment.GetFolderPath(Environment.SpecialFolder.UserProfile);
        yield return Environment.GetFolderPath(Environment.SpecialFolder.DesktopDirectory);
        yield return Path.Combine(profile, "Downloads");
        yield return Path.Combine(profile, "Downloads", "GAMES");
        yield return Environment.GetFolderPath(Environment.SpecialFolder.MyDocuments);
        DriveInfo[] drives;
        try
        {
            drives = DriveInfo.GetDrives();
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException)
        {
            drives = [];
        }
        foreach (var drive in drives.Where(d => d.DriveType == DriveType.Fixed && d.IsReady))
        {
            yield return Path.Combine(drive.RootDirectory.FullName, "Games");
        }
    }

    /// <summary>The file version of azimuth.exe ("1.0.4"), else the <c>Azimuth x.y.z</c> tag it carries in UTF-16.</summary>
    private static string? ReadVersion(string exe)
    {
        if (FileVersionInfo.GetVersionInfo(exe) is { ProductVersion: { Length: > 0 } product } && VersionPattern().Match(product) is { Success: true } v)
        {
            return v.Value;
        }
        var text = Encoding.Unicode.GetString(File.ReadAllBytes(exe));
        return TaggedVersionPattern().Match(text) is { Success: true } m ? m.Groups[1].Value : null;
    }

    [GeneratedRegex(@"^\d+\.\d+\.\d+")]
    private static partial Regex VersionPattern();

    [GeneratedRegex(@"Azimuth (\d+\.\d+\.\d+)")]
    private static partial Regex TaggedVersionPattern();

    // ---- the gates -----------------------------------------------------------------------------

    public TargetCheck Check(GameInstall install)
    {
        ArgumentNullException.ThrowIfNull(install);
        if (!File.Exists(install.Executable))
        {
            return new TargetCheck(TargetStatus.Missing, Strings.AzimuthMissing, null, OfficialPage, Strings.AzimuthGet(CompatibleVersion)) { Gate = TargetGate.Runtime };
        }
        if (install.Version != CompatibleVersion)
        {
            var problem = install.Version is null ? Strings.AzimuthUnknownVersion(CompatibleVersion) : Strings.AzimuthWrongVersion(install.Version, CompatibleVersion);
            return new TargetCheck(TargetStatus.Unsupported, problem, null, OfficialPage, Strings.AzimuthGet(CompatibleVersion)) { Gate = TargetGate.Runtime };
        }
        // Never run: Azimuth makes data\ (and more than data\bin) the first time it opens. Its own window adds the games.
        if (NeverRun(install.Root))
        {
            return new TargetCheck(TargetStatus.NeedsRebuild, Strings.AzimuthFirstRun, null, null, null) { Gate = TargetGate.Rebuild };
        }
        var ini = AzimuthIni.Read(install.Root);
        if (Titles(ini, install.Root).Count == 0)
        {
            return new TargetCheck(TargetStatus.NeedsRebuild, Strings.AzimuthNoGame, null, null, null) { Gate = TargetGate.Rebuild };
        }
        return new TargetCheck(TargetStatus.Ready, null, Strings.AzimuthReady(CompatibleVersion), null, null);
    }

    /// <summary>data\ is missing, or holds nothing but bin\ (ForzaMP Launcher's rule: azimuth.ini alone is no proof).</summary>
    private static bool NeverRun(string root)
    {
        var data = Path.Combine(root, "data");
        if (!Directory.Exists(data))
        {
            return true;
        }
        return Directory.EnumerateFileSystemEntries(data).All(e => string.Equals(Path.GetFileName(e), "bin", StringComparison.OrdinalIgnoreCase));
    }

    // ---- the games added in Azimuth --------------------------------------------------------------

    /// <param name="Id">The title id as azimuth.ini writes it, lower case ("1a96545b").</param>
    /// <param name="Folder">The game's folder (the one holding Mount\), absolute.</param>
    public sealed record AzimuthTitle(string Id, string Name, string Folder);

    /// <summary>Every game added in Azimuth that has a folder, with its name (Azimuth's, else its id).</summary>
    public static IReadOnlyList<AzimuthTitle> Titles(AzimuthIni ini, string root)
    {
        ArgumentNullException.ThrowIfNull(ini);
        var list = new List<AzimuthTitle>();
        foreach (var id in ini.TitleIds())
        {
            var section = AzimuthIni.TitlePrefix + id;
            if (ini.Get(section, "folder") is not { Length: > 0 } folder)
            {
                continue;
            }
            string full;
            try
            {
                full = Path.GetFullPath(Path.Combine(root, folder));
            }
            catch (Exception e) when (e is ArgumentException or NotSupportedException or PathTooLongException)
            {
                continue;
            }
            var name = ini.Get(section, "name") is { Length: > 0 } n && !n.StartsWith("ms-resource:", StringComparison.OrdinalIgnoreCase) ? n : id.ToUpperInvariant();
            list.Add(new AzimuthTitle(id, name, full));
        }
        return list;
    }

    /// <summary>The game <c>[launcher] game</c> names (lower case), whether or not it is one of <see cref="Titles"/>.</summary>
    private static string? ChosenTitle(AzimuthIni ini) => ini.Get(AzimuthIni.LauncherSection, "game")?.ToLowerInvariant();

    /// <summary>Every game added in Azimuth, with its own logo from the player's copy (<c>Mount\Logo.png</c>) copied into the launcher's cache.</summary>
    public IReadOnlyList<TargetGame> Games(GameInstall install, string cacheFolder)
    {
        ArgumentNullException.ThrowIfNull(install);
        return [.. Titles(AzimuthIni.Read(install.Root), install.Root).Select(t => new TargetGame(t.Id, t.Name, Logo(t, cacheFolder)) { GameKey = GameKeys.ForAzimuthTitle(t.Id) })];
    }

    /// <summary>Each game added in Azimuth that the servers know (<c>[title-&lt;id&gt;]</c> → fh2, fm5…), with its <c>Mount</c> folder, where its game data comes from.</summary>
    public IReadOnlyList<(string Game, string Folder)> ServerGameFolders(GameInstall install)
    {
        ArgumentNullException.ThrowIfNull(install);
        var list = new List<(string Game, string Folder)>();
        foreach (var title in Titles(AzimuthIni.Read(install.Root), install.Root))
        {
            if (GameKeys.ForAzimuthTitle(title.Id) is { } key && Path.Combine(title.Folder, "Mount") is var mount && Directory.Exists(mount))
            {
                list.Add((key, mount));
            }
        }
        return list;
    }

    /// <summary>A title's logo, copied into the cache once (again only when the game's own file changed); null when it has none.</summary>
    private static string? Logo(AzimuthTitle title, string cacheFolder)
    {
        try
        {
            var logo = Path.Combine(title.Folder, "Mount", "Logo.png");
            if (!File.Exists(logo))
            {
                return null;
            }
            Directory.CreateDirectory(cacheFolder);
            var cached = Path.Combine(cacheFolder, $"azimuth-{title.Id}-logo.png");
            var source = new FileInfo(logo);
            var copy = new FileInfo(cached);
            if (!copy.Exists || copy.Length != source.Length || copy.LastWriteTimeUtc < source.LastWriteTimeUtc)
            {
                File.Copy(logo, cached, overwrite: true);
            }
            return cached;
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException or ArgumentException or NotSupportedException)
        {
            return null;
        }
    }

    // ---- Azimuth's settings: Azimuth's own, then each game's (data\azimuth.ini) ----------------------

    private const string DisplayId = "launcher.display";

    /// <summary>A game's setting is <c>title.&lt;id&gt;.&lt;key&gt;</c>: <c>[title-&lt;id&gt;] &lt;key&gt;</c> in azimuth.ini.</summary>
    private const string TitleKeyPrefix = "title.";

    private static string TitleSettingId(string titleId, string key) => $"{TitleKeyPrefix}{titleId}.{key}";

    /// <summary>The title id and key of a game's setting id; null for any other id.</summary>
    private static (string Title, string Key)? ParseTitleSetting(string id)
    {
        if (!id.StartsWith(TitleKeyPrefix, StringComparison.Ordinal))
        {
            return null;
        }
        var rest = id[TitleKeyPrefix.Length..];
        var dot = rest.LastIndexOf('.');
        return dot > 0 && dot < rest.Length - 1 ? (rest[..dot], rest[(dot + 1)..]) : null;
    }

    /// <summary>
    /// The per-game keys the launcher offers, with the values azimuth.exe itself knows (read from its own strings;
    /// "" is "Azimuth's default": the key left empty). A value the file already has is always offered too, so a
    /// setting made in Azimuth's own window is never replaced by surprise. Every other key stays Azimuth's.
    /// </summary>
    private static readonly (string Key, string[] Values)[] TitleChoices =
    [
        ("aspect", ["", "16:9", "16:10", "21:9"]),
        ("antialiasing", ["", "off", "msaax2", "msaax4"]),
        ("frame_rate", ["", "60", "uncapped"]),
        ("vsync", ["", "on", "off"]),
        ("audio", ["", "stereo", "multichannel", "system"]),
    ];

    public GameSettingsSchema? GameSettings(GameInstall install)
    {
        ArgumentNullException.ThrowIfNull(install);
        var path = AzimuthIni.PathFor(install.Root);
        var written = File.Exists(path) ? File.GetLastWriteTimeUtc(path) : DateTime.MinValue;
        if (_schema is { } cached && cached.Root == install.Root && cached.Written == written && cached.Generation == Strings.Generation)
        {
            return cached.Schema;
        }
        var ini = AzimuthIni.Read(install.Root);
        var titles = Titles(ini, install.Root);
        GameSettingsSchema? schema = null;
        if (titles.Count > 0)
        {
            // Azimuth's own (every game), then one page per game: there is no "current game", each has its own settings.
            var display = GameSetting.Choice(DisplayId, Strings.AzimuthSettingDisplay, Strings.AzimuthSettingDisplayCaption, "fullscreen", true,
                [.. WithCurrent(["fullscreen", "windowed"], ini.Get(AzimuthIni.LauncherSection, "display")).Select(v => new GameSettingOption(v, Strings.AzimuthValue(v)))]);
            List<GameSettingsCategory> pages = [new GameSettingsCategory("general", Strings.AzimuthCategoryGeneral, "General", [display])];
            foreach (var title in titles)
            {
                var section = AzimuthIni.TitlePrefix + title.Id;
                var settings = TitleChoices.Select(c => GameSetting.Choice(TitleSettingId(title.Id, c.Key), Strings.AzimuthSettingLabel(c.Key), Strings.AzimuthSettingCaption(c.Key), "", true,
                    [.. WithCurrent(c.Values, ini.Get(section, c.Key)).Select(v => new GameSettingOption(v, v.Length == 0 ? Strings.AzimuthDefault : Strings.AzimuthValue(v)))])).ToList();
                pages.Add(new GameSettingsCategory(section, title.Name, "Gamepad", settings, Strings.AzimuthSettingsNote));
            }
            schema = new GameSettingsSchema(pages);
        }
        _schema = (install.Root, written, Strings.Generation, schema);
        return schema;
    }

    private static IEnumerable<string> WithCurrent(IEnumerable<string> values, string? current) =>
        current is { Length: > 0 } && !values.Contains(current, StringComparer.Ordinal) ? values.Append(current) : values;

    public IReadOnlyDictionary<string, string> ReadGameSettings(GameInstall install)
    {
        ArgumentNullException.ThrowIfNull(install);
        var ini = AzimuthIni.Read(install.Root);
        var values = new Dictionary<string, string>(StringComparer.Ordinal);
        var titles = Titles(ini, install.Root);
        if (titles.Count == 0)
        {
            return values;
        }
        if (ini.Get(AzimuthIni.LauncherSection, "display") is { Length: > 0 } display)
        {
            values[DisplayId] = display;
        }
        foreach (var title in titles)
        {
            foreach (var (key, _) in TitleChoices)
            {
                if (ini.Get(AzimuthIni.TitlePrefix + title.Id, key) is { Length: > 0 } value)
                {
                    values[TitleSettingId(title.Id, key)] = value;
                }
            }
        }
        return values;
    }

    public void WriteGameSettings(GameInstall install, IReadOnlyDictionary<string, string?> changes)
    {
        ArgumentNullException.ThrowIfNull(install);
        ArgumentNullException.ThrowIfNull(changes);
        if (IsRunning(install))
        {
            throw new LauncherException(Strings.AzimuthCloseFirst);
        }
        var schema = GameSettings(install) ?? throw new LauncherException(Strings.AzimuthNoGame);
        var settings = schema.Categories.SelectMany(c => c.Settings).ToDictionary(s => s.Id, StringComparer.Ordinal);
        var ini = AzimuthIni.Read(install.Root);
        foreach (var (id, value) in changes)
        {
            if (!settings.TryGetValue(id, out var setting))
            {
                throw new LauncherException(Strings.GameSettingsNotASetting(id));
            }
            var normalized = value is null ? setting.Default : setting.Normalize(value);
            if (id == DisplayId)
            {
                ini.Set(AzimuthIni.LauncherSection, "display", normalized);
            }
            else if (ParseTitleSetting(id) is { } title)
            {
                ini.Set(AzimuthIni.TitlePrefix + title.Title, title.Key, normalized);
            }
            else
            {
                throw new LauncherException(Strings.GameSettingsNotASetting(id));
            }
        }
        try
        {
            ini.Write(install.Root);
            _note($"azimuth.ini: {string.Join(", ", changes.Select(c => $"{c.Key}={c.Value ?? "(default)"}"))}");
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException)
        {
            throw new LauncherException(Strings.AzimuthWriteFailed(e.Message), e);
        }
        _schema = null;
    }

    // ---- integration (none yet: the hook comes in a later milestone) -------------------------------

    public IntegrationReport Inspect(GameInstall install, IntegrationPackage? package) =>
        new(IntegrationState.Unverified, Strings.AzimuthNoHook, []);

    public bool NeedsPackage(GameInstall install) => false;

    public Task<IntegrationReport> InstallAsync(GameInstall install, IntegrationPackage package, CancellationToken cancel) =>
        Task.FromResult(Inspect(install, package));

    /// <summary>Takes out only what the launcher put there: the session folder.</summary>
    public Task UninstallAsync(GameInstall install, CancellationToken cancel)
    {
        ArgumentNullException.ThrowIfNull(install);
        if (IsRunning(install))
        {
            throw new LauncherException(Strings.AzimuthCloseFirst);
        }
        try
        {
            var folder = SessionFolder(install);
            if (Directory.Exists(folder))
            {
                Directory.Delete(folder, recursive: true);
            }
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException)
        {
            _note($"uninstall: {e.Message}");
        }
        return Task.CompletedTask;
    }

    /// <summary><c>&lt;azimuth&gt;\data\forzamp\</c>: where the session file waits for the hook.</summary>
    private static string SessionFolder(GameInstall install) => Path.Combine(install.Root, "data", "forzamp");

    public void WriteSession(GameInstall install, SessionFile session)
    {
        ArgumentNullException.ThrowIfNull(install);
        var folder = SessionFolder(install);
        Directory.CreateDirectory(folder);
        SessionFiles.Write(folder, session);
    }

    public void ForgetSession(GameInstall install)
    {
        ArgumentNullException.ThrowIfNull(install);
        SessionFiles.ForgetSession(SessionFolder(install));
    }

    // ---- running it ---------------------------------------------------------------------------------

    /// <summary>The game this launcher last started (its title id), while Azimuth runs: <see cref="RunningGame"/>.</summary>
    private volatile string? _started;

    /// <summary>
    /// <c>azimuth.exe --skip-launcher</c> in its folder (or the player's own command): Azimuth starts the game
    /// <c>[launcher] game</c> names, so the game asked for (<see cref="LaunchOptions.GameId"/>) is written there first,
    /// that key alone (as ForzaMP Launcher does before each start). With none added, PLAY is blocked by
    /// <see cref="Check"/> and the player adds one in Azimuth's own window first.
    /// </summary>
    public IGameProcess? Launch(GameInstall install, LaunchOptions options)
    {
        ArgumentNullException.ThrowIfNull(install);
        ArgumentNullException.ThrowIfNull(options);
        var ini = AzimuthIni.Read(install.Root);
        var titles = Titles(ini, install.Root);
        var id = options.GameId?.ToLowerInvariant() ?? ChosenTitle(ini);
        var title = titles.FirstOrDefault(t => t.Id == id) ?? (options.GameId is null && titles.Count > 0 ? titles[0] : null)
            ?? throw new LauncherException(Strings.AzimuthNoSuchGame(options.GameId ?? ""));
        if (ChosenTitle(ini) != title.Id)
        {
            ini.Set(AzimuthIni.LauncherSection, "game", title.Id);
            try
            {
                ini.Write(install.Root);
            }
            catch (Exception e) when (e is IOException or UnauthorizedAccessException)
            {
                throw new LauncherException(Strings.AzimuthWriteFailed(e.Message), e);
            }
            _schema = null;
        }
        var command = options.CustomCommand?.Trim() ?? "";
        var start = command.Length == 0
            ? new ProcessStartInfo(install.Executable, SkipLauncher)
            : new ProcessStartInfo(Environment.GetEnvironmentVariable("ComSpec") is { Length: > 0 } cmd ? cmd : "cmd.exe", $"/S /C \"{command}\"") { CreateNoWindow = true };
        start.WorkingDirectory = install.Root;
        start.UseShellExecute = false;
        // The hook takes its session from the session file (data\forzamp\forzamp.toml: the local API's address and token;
        // docs/HOOK.md step 1). An FI_LAUNCH (InfinityHorizon's pipe start, or v1;offline) or FI_DEV_* this launcher
        // inherited would win over that file in the hook, so the game never gets them.
        foreach (var name in start.Environment.Keys.Where(HookEnvironment).ToList())
        {
            start.Environment.Remove(name);
        }
        _note($"starting {(command.Length == 0 ? $"{Exe} {SkipLauncher}" : command)} (game {title.Name}, {title.Id})");
        try
        {
            var game = Process.Start(start) is { } process ? new GameProcess(process) : throw new LauncherException(Strings.TargetStartFailed(Strings.TargetStartNoProcess));
            _started = title.Id;
            return game;
        }
        catch (Exception e) when (e is Win32Exception or IOException or InvalidOperationException)
        {
            throw new LauncherException(Strings.TargetStartFailed(e.Message), e);
        }
    }

    /// <summary>An environment variable that starts the hook another way than the session file: <c>FI_LAUNCH</c>, <c>FI_DEV_*</c>, <c>FI_OFFLINE*</c>.</summary>
    internal static bool HookEnvironment(string name) =>
        name.Equals("FI_LAUNCH", StringComparison.OrdinalIgnoreCase) || name.StartsWith("FI_DEV_", StringComparison.OrdinalIgnoreCase)
        || name.StartsWith("FI_OFFLINE", StringComparison.OrdinalIgnoreCase);

    /// <summary>Every azimuth.exe of this session (or Wine prefix), whatever game it runs.</summary>
    public IReadOnlyList<int> ProcessIds(GameInstall install)
    {
        try
        {
            var found = Process.GetProcessesByName("azimuth");
            var ids = found.Select(p => p.Id).ToList();
            foreach (var p in found)
            {
                p.Dispose();
            }
            return ids;
        }
        catch (Exception e) when (e is InvalidOperationException or Win32Exception or NotSupportedException)
        {
            return [];
        }
    }

    public bool IsRunning(GameInstall install) => ProcessIds(install).Count > 0;

    /// <summary>Azimuth runs one game at a time: the one this launcher last started, else the one <c>[launcher] game</c> names (started elsewhere).</summary>
    public string? RunningGame(GameInstall install)
    {
        ArgumentNullException.ThrowIfNull(install);
        if (!IsRunning(install))
        {
            _started = null;
            return null;
        }
        if (_started is { } started)
        {
            return started;
        }
        var ini = AzimuthIni.Read(install.Root);
        var titles = Titles(ini, install.Root);
        var id = ChosenTitle(ini);
        return titles.FirstOrDefault(t => t.Id == id)?.Id ?? (titles.Count > 0 ? titles[0].Id : null);
    }

    public IEnumerable<SupportItem> SupportItems(GameInstall install)
    {
        ArgumentNullException.ThrowIfNull(install);
        yield return new SupportItem("azimuth.log", Path.Combine(install.Root, "data", "logs", "azimuth.log"), null);
        if (SessionFiles.Support(SessionFolder(install)) is { } session)
        {
            yield return session;
        }
        var ini = AzimuthIni.Read(install.Root);
        var titles = Titles(ini, install.Root);
        var lines = new StringBuilder();
        lines.Append(System.Globalization.CultureInfo.InvariantCulture, $"azimuth folder: {install.Root}\nazimuth: {install.Version ?? "unknown"}\n");
        lines.Append(System.Globalization.CultureInfo.InvariantCulture, $"azimuth game: {ChosenTitle(ini) ?? "(none)"}\n");
        foreach (var t in titles)
        {
            lines.Append(System.Globalization.CultureInfo.InvariantCulture, $"  title {t.Id}: {t.Name} ({(Directory.Exists(Path.Combine(t.Folder, "Mount")) ? "Mount found" : "no Mount folder")})\n");
        }
        yield return new SupportItem(SupportBundle.SystemFile, null, lines.ToString());
    }

    private sealed class GameProcess(Process process) : IGameProcess
    {
        public bool HasExited
        {
            get
            {
                try
                {
                    return process.HasExited;
                }
                catch (Exception e) when (e is InvalidOperationException or Win32Exception)
                {
                    return true;
                }
            }
        }

        public int? ExitCode
        {
            get
            {
                try
                {
                    return process.HasExited ? process.ExitCode : null;
                }
                catch (Exception e) when (e is InvalidOperationException or Win32Exception)
                {
                    return null;
                }
            }
        }

        public void Dispose() => process.Dispose();
    }
}
