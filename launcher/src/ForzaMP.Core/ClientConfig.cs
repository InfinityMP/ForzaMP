// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-or-later; see LICENSE.
using System.Globalization;
using System.Text;
using Tomlyn;
using Tomlyn.Model;

namespace ForzaMP.Core;

/// <summary>
/// client.toml: the one human-facing file, shared with the Rust launcher (same place, same keys,
/// same defaults), so a player can go back and forth between the two. It is the window's
/// <see cref="LauncherSettings"/> plus the server profiles. A <c>[voice]</c> table left by an older launcher is skipped.
/// </summary>
internal sealed record ClientConfig
{
    /// <summary>The project's own server. Not a default any more: a fresh install is offline until the player chooses a server.</summary>
    private const string Header = "# forzamp launcher settings (edited by the launcher window).\n# Guide: https://github.com/InfinityMP/ForzaMP#readme\n\n";

    public LauncherSettings Settings { get; init; } = new();

    /// <summary>
    /// The profile on every server this launcher registered or signed in on (<c>[servers."address"]</c>,
    /// the most recently used last): switching servers, or disconnecting, never loses a PIN.
    /// <see cref="LauncherSettings.Pin"/> is the one of the server in use.
    /// </summary>
    public IReadOnlyList<ServerProfile> Servers { get; init; } = [];

    /// <summary>The online server list's address (<c>directory</c>); "": <see cref="Net.ServerDirectory.DefaultUrl"/>.</summary>
    public string Directory { get; init; } = "";

    /// <summary>
    /// The servers the player manages (OD-254 §14): remote ones by address with their management token
    /// (<c>[[managed_servers]]</c>, the token DPAPI-encrypted), the server program to host with and the custom data folders
    /// of local servers (<c>[server_host]</c>). Portable with the rest of the file.
    /// </summary>
    public global::ForzaMP.Core.Servers.ServerAdminConfig ServerAdmin { get; init; } = global::ForzaMP.Core.Servers.ServerAdminConfig.Empty;

    /// <summary>The same server, however it was typed (scheme, trailing slash, letter case).</summary>
    public static bool SameServer(string a, string b) => string.Equals(ServerBase(a), ServerBase(b), StringComparison.OrdinalIgnoreCase);

    /// <summary>The PIN kept for <paramref name="name"/> on <paramref name="server"/>, or "" (a PIN belongs to one name on one server).</summary>
    public string PinFor(string server, string name) =>
        Servers.FirstOrDefault(p => SameServer(p.Server, server) && string.Equals(p.Name, name, StringComparison.OrdinalIgnoreCase))?.Pin ?? "";

    /// <summary>Whether the consent was given for <paramref name="name"/> on <paramref name="server"/> (false for a server or a name not seen before).</summary>
    public bool ConsentFor(string server, string name) =>
        Servers.FirstOrDefault(p => SameServer(p.Server, server) && string.Equals(p.Name, name, StringComparison.OrdinalIgnoreCase))?.Consent ?? false;

    /// <summary>
    /// The settings' own profile (server + name + PIN, when all three are there) written into
    /// <see cref="Servers"/>, as the last entry. Every load and save goes through it: it is also
    /// how the old single <c>pin</c> becomes the profile of the server it was used on.
    /// </summary>
    public ClientConfig Remembering()
    {
        var s = Settings;
        var server = ServerBase(s.Server);
        if (server.Length == 0 || !ValidName(s.Name) || !ValidPin(s.Pin))
        {
            return this;
        }
        // the server's hostKey stays with its profile (SERVER.md §3.1), whatever name or PIN is used there now
        var entry = new ServerProfile(server, s.Name, s.Pin, s.AdultConsent, HostKeyFor(server));
        if (Servers.Count > 0 && Servers[^1] == entry)
        {
            return this;
        }
        return this with { Servers = [.. Servers.Where(p => !SameServer(p.Server, server)), entry] };
    }

    /// <summary>The <c>hostKey</c> last seen at <paramref name="server"/> (SERVER.md §3.1), or null.</summary>
    public string? HostKeyFor(string server) => Servers.FirstOrDefault(p => SameServer(p.Server, server))?.HostKey;

    /// <summary>
    /// The profile kept for the server whose <c>hostKey</c> is <paramref name="hostKey"/> with the gamertag
    /// <paramref name="name"/>, wherever it was reached (SERVER.md §3.1: one server at a LAN address and a public one is one
    /// server); null when none.
    /// </summary>
    public ServerProfile? ProfileByHostKey(string? hostKey, string name) => hostKey is { Length: > 0 }
        ? Servers.LastOrDefault(p => p.HostKey == hostKey && string.Equals(p.Name, name, StringComparison.OrdinalIgnoreCase))
        : null;

    /// <summary>Keeps <paramref name="hostKey"/> with the profile of <paramref name="server"/> (no profile there yet: nothing changes).</summary>
    public ClientConfig NotingHostKey(string server, string hostKey) =>
        Servers.Any(p => SameServer(p.Server, server) && p.HostKey != hostKey)
            ? this with { Servers = [.. Servers.Select(p => SameServer(p.Server, server) ? p with { HostKey = hostKey } : p)] }
            : this;

    /// <summary>Forgets the profile kept for a server (it was deleted there).</summary>
    public ClientConfig Forgetting(string server) => this with { Servers = [.. Servers.Where(p => !SameServer(p.Server, server))] };

    /// <summary>The server's and the game's gamertag rule (<see cref="Gamertag.Valid"/>).</summary>
    public static bool ValidName(string name) =>
        Gamertag.Valid(name);

    public static bool ValidPin(string pin) => pin is { Length: 6 } && pin.All(char.IsAsciiDigit);

    /// <summary>
    /// The server as a base URL: a bare <c>host:port</c> means http (a LAN server), and no
    /// trailing slash, so paths can be appended.
    /// </summary>
    public static string ServerBase(string server)
    {
        var s = server.Trim();
        if (s.Length == 0)
        {
            return ""; // not set: "Set the server URL", not a request to "http://"
        }
        if (!s.Contains("://", StringComparison.Ordinal))
        {
            s = "http://" + s;
        }
        return s.TrimEnd('/');
    }

    /// <summary>
    /// The defaults for a first start: offline (no server), and PLAY starts the game everywhere. On SteamOS too: the
    /// Steam shortcut is the launcher itself (tools/linux/install-forzamp.sh), and the game runs as its child in the same
    /// Proton prefix. (The Rust launcher ran natively and the game had its own Steam shortcut, hence the old SteamOS
    /// default <c>launch = false</c>; see <see cref="Parse"/> for files that still have it.)
    /// </summary>
    public static ClientConfig Default() => new();

    public static ClientConfig LoadOrDefault(string path) => File.Exists(path) ? Load(path) : Default();

    /// <summary>Reads the file. Keys it does not know are skipped: an older or newer launcher's file still loads.</summary>
    public static ClientConfig Load(string path) => Load(path, Platform.WineHost.Detected);

    /// <param name="wine">The file is read under Wine / Proton: a <c>launch = false</c> the player did not choose is the old SteamOS default.</param>
    internal static ClientConfig Load(string path, bool wine)
    {
        string text;
        try
        {
            text = File.ReadAllText(path);
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException)
        {
            throw new LauncherException($"read {path}: {e.Message}", e);
        }
        return Parse(text, path, wine);
    }

    /// <summary>
    /// <paramref name="wine"/>: the launcher used to write <c>launch = false</c> as its SteamOS default (it only ever
    /// thought it was on SteamOS under Proton), from when the game had a Steam shortcut of its own. Under Proton the
    /// shortcut is the launcher, so that left PLAY with nothing to start: such a value becomes the default again
    /// (<c>true</c>) unless <c>launch_chosen = true</c> says the player set it. Under Wine a <c>false</c> without it is
    /// taken for that old default (the SteamOS check could not even see the host's os-release from inside Steam's
    /// runtime container): a player who had switched "I start the game from Steam" on there before
    /// <c>launch_chosen</c> existed switches it on once more (docs/LINUX.md says so). On Windows it is kept.
    /// </summary>
    public static ClientConfig Parse(string text, string path = "client.toml", bool wine = false)
    {
        TomlTable t;
        try
        {
            t = Toml.ToModel(text);
        }
        catch (TomlException e)
        {
            throw new LauncherException($"parse {path}: {e.Message}", e);
        }
        var d = new LauncherSettings();
        var bg = Table(t, "background");
        var ui = Table(t, "ui");
        var dev = Table(t, "dev");
        var chosen = Bool(t, "launch_chosen", false);
        var launch = Bool(t, "launch", true) || (wine && !chosen);
        var settings = new LauncherSettings
        {
            Server = ServerBase(Str(t, "server", "")),
            Name = Str(t, "name", ""),
            Pin = PinVault.Reveal(Str(t, "pin", "")),
            Target = Str(t, "target", d.Target),
            Game = Str(t, "game", ""),
            Launch = launch,
            LaunchChosen = chosen,
            Seat = string.Equals(Str(t, "seat", "start"), "online", StringComparison.OrdinalIgnoreCase) ? SeatMode.Online : SeatMode.Start,
            LocalPort = Int(t, "local_port", d.LocalPort, 1, 65535),
            AutoUpdate = Bool(t, "update", true),
            Slot = Int(t, "slot", 1, 0, 255),
            LaunchCommand = Str(t, "launch_command", ""),

            Patch = Bool(t, "patch", true),

            AdultConsent = Bool(t, "adult_consent", false),
            Background = new BackgroundSettings
            {
                CloseToTray = Bool(bg, "close_to_tray", true),
                StartWithSystem = Bool(bg, "start_with_system", false),
                NotifyOnline = Bool(bg, "notify_online", true),
                NotifyPlaying = Bool(bg, "notify_playing", true),
                NotifyRequests = Bool(bg, "notify_requests", true),
                TrayHintShown = Bool(bg, "tray_hint_shown", false),
            },
            Ui = new UiSettings
            {
                Fullscreen = Bool(ui, "fullscreen", true),
                Theme = Str(ui, "theme", "light"),
                Contrast = Str(ui, "contrast", "normal"),
                Locale = Str(ui, "locale", ""),
                SetupDone = Bool(ui, "setup_done", false),
                OverlayShortcut = Overlay.OverlayShortcuts.Parse(Str(ui, "overlay_shortcut", "")),
            },
            Picker = PickerOf(Table(t, "picker")),
        };
        var servers = new List<ServerProfile>();
        if (Table(t, "servers") is { } table)
        {
            foreach (var (address, value) in table)
            {
                if (value is TomlTable row && ServerBase(address) is { Length: > 0 } server && ValidPin(PinVault.Reveal(Str(row, "pin", "")))
                    && !servers.Any(p => SameServer(p.Server, server)))
                {
                    servers.Add(new ServerProfile(server, Str(row, "name", ""), PinVault.Reveal(Str(row, "pin", "")), Bool(row, "consent", false),
                        Str(row, "host_key", "") is { Length: > 0 } hostKey ? hostKey : null));
                }
            }
        }

        var host = Table(t, "server_host");
        var managed = new List<global::ForzaMP.Core.Servers.RemoteServerEntry>();
        foreach (var row in Rows(t, "managed_servers"))
        {
            if (ServerBase(Str(row, "address", "")) is { Length: > 0 } address && !managed.Any(m => SameServer(m.Address, address)))
            {
                managed.Add(new global::ForzaMP.Core.Servers.RemoteServerEntry(address, Str(row, "name", ""), PinVault.RevealToken(Str(row, "token", "")), Bool(row, "plain_http_ok", false)));
            }
        }
        var serverAdmin = new global::ForzaMP.Core.Servers.ServerAdminConfig
        {
            Remote = managed,
            Program = Str(host, "program", ""),
            Folders = [.. StrList(host, "folders")],
        };
        return new ClientConfig
        {
            Servers = servers,
            Directory = Str(t, "directory", ""),
            ServerAdmin = serverAdmin,
            Settings = settings,
        }.Remembering();
    }

    /// <summary>
    /// Writes the file whole (comments are not kept), through a temporary file and a rename: the
    /// game patch and a second launcher never read half of it.
    /// </summary>
    public void Save(string path)
    {
        try
        {
            var tmp = path + ".tmp";
            File.WriteAllText(tmp, ToToml(), new UTF8Encoding(false));
            File.Move(tmp, path, overwrite: true);
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException or NotSupportedException)
        {
            throw new LauncherException($"write {path}: {e.Message}", e);
        }
    }

    public string ToToml()
    {
        var s = Settings;
        var b = new StringBuilder(Header);
        Line(b, "server", s.Server);
        if (Directory.Length > 0)
        {
            Line(b, "directory", Directory); // only when another one than the default is set
        }
        Line(b, "name", s.Name);
        Line(b, "pin", PinVault.Protect(s.Pin));
        Line(b, "target", s.Target);
        Line(b, "game", s.Game);
        Line(b, "launch", s.Launch);
        if (s.LaunchChosen)
        {
            Line(b, "launch_chosen", true); // only once the player set it (Settings › Game): see Parse
        }
        Line(b, "seat", s.Seat == SeatMode.Online ? "online" : "start");
        Line(b, "local_port", s.LocalPort);
        Line(b, "update", s.AutoUpdate);
        Line(b, "slot", s.Slot);
        Line(b, "launch_command", s.LaunchCommand);

        Line(b, "patch", s.Patch);
        Line(b, "adult_consent", s.AdultConsent);

        b.Append("\n[background]\n");
        Line(b, "close_to_tray", s.Background.CloseToTray);
        Line(b, "start_with_system", s.Background.StartWithSystem);
        Line(b, "notify_online", s.Background.NotifyOnline);
        Line(b, "notify_playing", s.Background.NotifyPlaying);
        Line(b, "notify_requests", s.Background.NotifyRequests);
        Line(b, "tray_hint_shown", s.Background.TrayHintShown);

        b.Append("\n[ui]\n");
        Line(b, "fullscreen", s.Ui.Fullscreen);
        Line(b, "theme", s.Ui.Theme);
        Line(b, "contrast", s.Ui.Contrast);
        Line(b, "locale", s.Ui.Locale);
        Line(b, "setup_done", s.Ui.SetupDone);
        Line(b, "overlay_shortcut", Overlay.OverlayShortcuts.WireName(s.Ui.OverlayShortcut));

        // Where the file picker was last used, per purpose (nothing is written until it was used).
        if (s.Picker.All.Count > 0)
        {
            b.Append("\n[picker]\n");
            foreach (var (purpose, folder) in s.Picker.All)
            {
                Line(b, purpose, folder);
            }
        }


        // The server program and the local servers' own data folders ("Host a server from my PC"; nothing until used).
        var admin = ServerAdmin;
        if (admin.Program.Length > 0 || admin.Folders.Count > 0)
        {
            b.Append("\n[server_host]\n");
            Line(b, "program", admin.Program);
            b.Append("folders = [").Append(string.Join(", ", admin.Folders.Select(Quote))).Append("]\n");
        }
        // The servers managed remotely, each with its management token (encrypted for this user on this PC).
        foreach (var m in admin.Remote)
        {
            b.Append("\n[[managed_servers]]\n");
            Line(b, "address", m.Address);
            Line(b, "name", m.Name);
            Line(b, "token", PinVault.ProtectToken(m.Token));
            Line(b, "plain_http_ok", m.PlainHttpAccepted);
        }
        // The profile on each server (the top-level `pin` stays the one of `server`, as the Rust launcher reads it).
        foreach (var p in Servers)
        {
            b.Append("\n[servers.").Append(Quote(p.Server)).Append("]\n");
            Line(b, "name", p.Name);
            Line(b, "pin", PinVault.Protect(p.Pin));
            Line(b, "consent", p.Consent);
            if (p.HostKey is { Length: > 0 } hostKey)
            {
                Line(b, "host_key", hostKey); // public: the server's recognition key (SERVER.md §3.1), never a secret
            }
        }
        return b.ToString();
    }

    public bool SameAs(ClientConfig other) =>
        Settings == other.Settings && Directory == other.Directory && Servers.SequenceEqual(other.Servers) && ServerAdmin.Same(other.ServerAdmin);

    private static void Line(StringBuilder b, string key, string value) => b.Append(key).Append(" = ").Append(Quote(value)).Append('\n');

    private static void Line(StringBuilder b, string key, bool value) => b.Append(key).Append(" = ").Append(value ? "true" : "false").Append('\n');

    private static void Line(StringBuilder b, string key, int value) => b.Append(key).Append(" = ").Append(value.ToString(CultureInfo.InvariantCulture)).Append('\n');

    /// <summary>A TOML basic string.</summary>
    internal static string Quote(string value)
    {
        var b = new StringBuilder(value.Length + 2).Append('"');
        foreach (var c in value)
        {
            switch (c)
            {
                case '"': b.Append("\\\""); break;
                case '\\': b.Append("\\\\"); break;
                case '\n': b.Append("\\n"); break;
                case '\r': b.Append("\\r"); break;
                case '\t': b.Append("\\t"); break;
                default:
                    if (c < 0x20 || c == 0x7f)
                    {
                        b.Append("\\u").Append(((int)c).ToString("X4", CultureInfo.InvariantCulture));
                    }
                    else
                    {
                        b.Append(c);
                    }
                    break;
            }
        }
        return b.Append('"').ToString();
    }

    /// <summary><c>[picker]</c>: a folder per purpose; anything else in it is skipped.</summary>
    private static Files.PickerFolders PickerOf(TomlTable? table)
    {
        var folders = Files.PickerFolders.Empty;
        if (table is not null)
        {
            foreach (var (purpose, value) in table)
            {
                if (value is string folder)
                {
                    folders = folders.With(purpose, folder);
                }
            }
        }
        return folders;
    }

    /// <summary>A string (<c>"a, b"</c>) or an array of strings, as one comma-separated string; "" when neither.</summary>
    private static string DevList(TomlTable? t, string key) => t is not null && t.TryGetValue(key, out var v)
        ? v switch
        {
            string s => s,
            TomlArray a => string.Join(',', a.OfType<string>()),
            _ => "",
        }
        : "";

    /// <summary>An array of strings (anything else in it is skipped).</summary>
    private static IEnumerable<string> StrList(TomlTable? t, string key) =>
        t is not null && t.TryGetValue(key, out var v) && v is TomlArray a ? a.OfType<string>().Where(s => s.Length > 0) : [];

    private static TomlTable? Table(TomlTable? t, string key) => t is not null && t.TryGetValue(key, out var v) ? v as TomlTable : null;

    private static string Str(TomlTable? t, string key, string fallback) => t is not null && t.TryGetValue(key, out var v) && v is string s ? s : fallback;

    private static bool Bool(TomlTable? t, string key, bool fallback) => t is not null && t.TryGetValue(key, out var v) && v is bool b ? b : fallback;

    private static int Int(TomlTable? t, string key, int fallback, int min, int max) =>
        t is not null && t.TryGetValue(key, out var v) && v is long n ? (int)Math.Clamp(n, min, max) : fallback;

    private static IEnumerable<TomlTable> Rows(TomlTable? t, string key)
    {
        if (t is null || !t.TryGetValue(key, out var v))
        {
            return [];
        }
        return v switch
        {
            TomlTableArray rows => rows,
            TomlArray inline => inline.OfType<TomlTable>(),
            _ => [],
        };
    }
}

/// <summary>
/// The profile kept for one server: the gamertag registered there, its PIN, and whether the
/// consent was given for that server (each server has its own policy; one that keeps consent
/// itself says so again at every sign-in). <paramref name="HostKey"/> (M1b, SERVER.md §3.1): the server's recognition key as
/// last seen there, so the same server reached at another address is known again; null before an M1b server said one.
/// </summary>
internal sealed record ServerProfile(string Server, string Name, string Pin, bool Consent = false, string? HostKey = null);

/// <summary>The gamertag rule shared by the window and the core.</summary>
public static class Gamertag
{
    /// <summary>The longest gamertag: the game's own limit, which the server enforces too (NAME_INVALID beyond it).</summary>
    public const int MaxLength = 15;

    /// <summary>1-15 ASCII letters or digits, the first a letter (the game's rule; the server compares names case-insensitively).</summary>
    public static bool Valid(string? name) =>
        name is { Length: >= 1 and <= MaxLength } && char.IsAsciiLetter(name[0]) && name.All(char.IsAsciiLetterOrDigit);

    /// <summary>Another player's gamertag: the rule above, or an Identity Provider's (up to 16 characters, also <c>_</c> and <c>-</c>).</summary>
    public static bool Known(string? name) =>
        name is { Length: >= 1 and <= 16 } && name.All(c => char.IsAsciiLetterOrDigit(c) || c is '_' or '-');
}
