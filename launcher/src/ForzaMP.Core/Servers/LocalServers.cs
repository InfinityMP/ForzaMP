// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-or-later; see LICENSE.
using System.Globalization;
using System.Text.Json;
using ForzaMP.Core.Net;

namespace ForzaMP.Core.Servers;

/// <summary>
/// A server's facts as its data folder tells them (DESIGN OD-254 §14.2): the management token in <c>admin-token</c>, and
/// <c>run.json</c> <c>{pid, http, udp, version, startedAt}</c>, written at start and removed at a clean stop.
/// </summary>
/// <param name="Token">The management token; null when the folder has none (not set up, or unreadable).</param>
/// <param name="Running">run.json is there and its <c>pid</c> is alive (a stale one is ignored).</param>
/// <param name="BaseUrl">Where this PC reaches it: <c>http://127.0.0.1:&lt;http port&gt;</c>.</param>
public sealed record LocalServerFacts(string DataFolder, string? Token, bool Running, int Pid, string BaseUrl, int HttpPort, int UdpPort, string? Version, DateTimeOffset? StartedAt)
{
    /// <summary>run.json's <c>bootId</c>: a status with another one means the run.json is stale.</summary>
    public string? BootId { get; init; }
}

/// <summary>
/// Finds a server on this PC with nothing typed, in the design's order (§14.2): the well-known default folder, then the
/// folder a <c>ready</c> line named (a server the launcher started with a custom <c>--data</c>), then a folder the player
/// pointed at once. Loopback is not trusted for anything: only the token is (§14.1).
/// </summary>
public static class LocalServers
{
    public const string TokenFile = "admin-token";
    public const string RunFile = "run.json";
    public const int DefaultPort = 8140;

    /// <summary>The server's default data folder (§3.2): <c>%LOCALAPPDATA%\ForzaMP\Server</c>.</summary>
    public static string DefaultDataFolder =>
        Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData, Environment.SpecialFolderOption.DoNotVerify), "ForzaMP", "Server");

    /// <summary>Whether a process id is alive on this PC.</summary>
    public static bool IsAlive(int pid)
    {
        if (pid <= 0)
        {
            return false;
        }
        try
        {
            using var p = System.Diagnostics.Process.GetProcessById(pid);
            return !p.HasExited;
        }
        catch (Exception e) when (e is ArgumentException or InvalidOperationException or System.ComponentModel.Win32Exception or NotSupportedException)
        {
            return false;
        }
    }

    /// <summary>
    /// The facts of the server whose data folder is <paramref name="folder"/>; null when no server ever ran there (neither
    /// file). <paramref name="alive"/> tells whether a pid runs (tests); <paramref name="ready"/> is the ready line of a
    /// server this launcher started there, used while run.json is not written yet.
    /// </summary>
    public static LocalServerFacts? Read(string folder, Func<int, bool>? alive = null, ReadyLine? ready = null)
    {
        ArgumentNullException.ThrowIfNull(folder);
        alive ??= IsAlive;
        string? token = null;
        try
        {
            var tokenPath = Path.Combine(folder, TokenFile);
            if (File.Exists(tokenPath))
            {
                token = File.ReadAllText(tokenPath).Trim();
                token = token.Length > 0 ? token : null;
            }
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException or ArgumentException or NotSupportedException)
        {
            token = null; // another user's folder: the API answers 401 without it, nothing more
        }
        JsonElement? run = null;
        try
        {
            var runPath = Path.Combine(folder, RunFile);
            if (File.Exists(runPath))
            {
                run = Json.Parse(File.ReadAllBytes(runPath));
            }
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException or ArgumentException or NotSupportedException)
        {
            run = null;
        }
        if (token is null && run is null && ready is null)
        {
            return null;
        }
        var pid = (int)(run.At("pid").Long() ?? 0);
        var running = run is not null && alive(pid);
        if (!running && ready is not null && alive(ready.Pid))
        {
            (pid, running) = (ready.Pid, true);
        }
        var http = running && run is not null ? Port(run.At("http")) : 0;
        var udp = running && run is not null ? Port(run.At("udp")) : 0;
        if (http == 0 && ready is not null)
        {
            (http, udp) = (ready.HttpPort, ready.UdpPort);
        }
        http = http > 0 ? http : DefaultPort;
        return new LocalServerFacts(
            folder,
            token,
            running,
            running ? pid : 0,
            $"http://127.0.0.1:{http.ToString(CultureInfo.InvariantCulture)}",
            http,
            udp > 0 ? udp : http,
            run.At("version").Str() ?? ready?.Version,
            AdminClient.Time(run.At("startedAt")))
        {
            BootId = running ? run.At("bootId").Str() : null,
        };
    }

    /// <summary>A port from a <c>run.json</c> / ready-line field (<c>http</c>, <c>udp</c>): a bare integer (ADMIN_API.md §3); 0 for anything else.</summary>
    internal static int Port(JsonElement? e) => e.Long() is { } n and > 0 and <= 65535 ? (int)n : 0;
    /// <summary>The folders to look in, in order, each once: the default, then the remembered ones.</summary>
    public static IReadOnlyList<string> Candidates(string defaultFolder, IEnumerable<string> remembered)
    {
        ArgumentNullException.ThrowIfNull(defaultFolder);
        ArgumentNullException.ThrowIfNull(remembered);
        var list = new List<string> { Full(defaultFolder) };
        foreach (var f in remembered)
        {
            if (f.Length > 0 && !list.Contains(Full(f), StringComparer.OrdinalIgnoreCase))
            {
                list.Add(Full(f));
            }
        }
        return list;
    }

    internal static string Full(string folder)
    {
        try
        {
            return Path.TrimEndingDirectorySeparator(Path.GetFullPath(folder));
        }
        catch (Exception e) when (e is ArgumentException or NotSupportedException or PathTooLongException)
        {
            return folder;
        }
    }
}

/// <summary>
/// The one JSON line a server prints on stdout when it is ready (§13 A5):
/// <c>{"event":"ready","pid","http","udp","dataDir","version","protocol","games"}</c> (SERVER.md §6: the only line ever on stdout).
/// </summary>
public sealed record ReadyLine(int Pid, int HttpPort, int UdpPort, string? DataDir, string? Version, int Protocol)
{
    /// <summary>The games it serves (<c>status.games</c>).</summary>
    public IReadOnlyList<string> Games { get; init; } = [];

    /// <summary>The line, or null when it is not a ready line.</summary>
    public static ReadyLine? Parse(string line)
    {
        if (string.IsNullOrWhiteSpace(line) || !line.TrimStart().StartsWith('{'))
        {
            return null;
        }
        var v = Json.Parse(line.Trim());
        if (v.At("event").Str() != "ready")
        {
            return null;
        }
        var http = LocalServers.Port(v.At("http"));
        var udp = LocalServers.Port(v.At("udp"));
        return new ReadyLine((int)(v.At("pid").Long() ?? 0), http, udp > 0 ? udp : http, v.At("dataDir").Str(), v.At("version").Str(), (int)(v.At("protocol").Long() ?? 0))
        {
            Games = v.At("games") is { ValueKind: JsonValueKind.Array } games ? [.. games.EnumerateArray().Where(g => g.ValueKind == JsonValueKind.String).Select(g => g.GetString()!)] : [],
        };
    }
}
