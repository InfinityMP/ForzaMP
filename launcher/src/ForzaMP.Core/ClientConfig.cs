// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-or-later; see LICENSE.
using System.Globalization;
using System.Text;
using Tomlyn;
using Tomlyn.Model;

namespace ForzaMP.Core;

/// <summary>
/// client.toml: the one human-facing file. It is the window's <see cref="LauncherSettings"/> plus what no page sets. Nothing
/// of the player's account is in it (<see cref="Identity.AccountStore"/>); what an older launcher left there is skipped.
/// </summary>
internal sealed record ClientConfig
{
    private const string Header = "# forzamp launcher settings (edited by the launcher window).\n# Guide: https://github.com/InfinityMP/ForzaMP#readme\n\n";

    public LauncherSettings Settings { get; init; } = new();

    /// <summary>The server in use, or the one left last: what "Connect" offers again.</summary>
    public string LastServer { get; init; } = "";

    /// <summary>The Identity Provider (<c>identity</c>); "": <see cref="Identity.IdentityApi.Official"/>. Another one only for tests.</summary>
    public string Identity { get; init; } = "";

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

    /// <summary>The server in use is the last one, until another is.</summary>
    public ClientConfig Remembering() => Settings.Server.Length > 0 && Settings.Server != LastServer ? this with { LastServer = Settings.Server } : this;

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
        var host = Table(t, "server_host");
        var managed = new List<global::ForzaMP.Core.Servers.RemoteServerEntry>();
        foreach (var row in Rows(t, "managed_servers"))
        {
            if (ServerBase(Str(row, "address", "")) is { Length: > 0 } address && !managed.Any(m => SameServer(m.Address, address)))
            {
                managed.Add(new global::ForzaMP.Core.Servers.RemoteServerEntry(address, Str(row, "name", ""), Vault.RevealToken(Str(row, "token", "")), Bool(row, "plain_http_ok", false)));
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
            LastServer = ServerBase(Str(t, "last_server", "")),
            Identity = Str(t, "identity", ""),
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
        if (LastServer.Length > 0 && LastServer != s.Server)
        {
            Line(b, "last_server", LastServer);
        }
        if (Identity.Length > 0)
        {
            Line(b, "identity", Identity);
        }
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
            Line(b, "token", Vault.ProtectToken(m.Token));
            Line(b, "plain_http_ok", m.PlainHttpAccepted);
        }
        return b.ToString();
    }

    public bool SameAs(ClientConfig other) =>
        Settings == other.Settings && Directory == other.Directory && LastServer == other.LastServer && Identity == other.Identity && ServerAdmin.Same(other.ServerAdmin);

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

/// <summary>The gamertag rule shared by the window and the core.</summary>
public static class Gamertag
{
    public const int MaxLength = 16;

    /// <summary>What a new gamertag may be: 3 to 16 ASCII letters, digits, <c>_</c> or <c>-</c>.</summary>
    public static bool Valid(string? name) => Identity.InfinityAccount.ValidName(name);

    /// <summary>Another player's gamertag: as above, or one from before that rule.</summary>
    public static bool Known(string? name) =>
        name is { Length: >= 1 and <= 16 } && name.All(c => char.IsAsciiLetterOrDigit(c) || c is '_' or '-');
}
