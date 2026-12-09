// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-or-later; see LICENSE.
using System.Globalization;
using System.Net;
using System.Net.Http.Headers;
using System.Text;
using System.Text.Json;
using ForzaMP.Core.Net;

namespace ForzaMP.Core.Servers;

/// <summary>
/// The one client of a server's management API, <c>/admin/v1</c> (ForzaMP docs/contracts/ADMIN_API.md, CR-S160;
/// DESIGN OD-254 §14): every route, field and shape the launcher relies on is in this file and nowhere else. Every request carries <c>Authorization: Bearer &lt;token&gt;</c>; a failure is read from the seat error
/// envelope <c>{"error":{"code","message"}}</c>. Shapes are read leniently (a field that is missing reads as empty), so a
/// server a little newer or older than this launcher is still managed.
/// </summary>
public sealed class AdminClient
{
    public const string Prefix = "/admin/v1";

    /// <summary>The longest a logs long-poll may wait (DESIGN §14.3).</summary>
    public const int MaxLogWait = 25;

    private static readonly TimeSpan Timeout = TimeSpan.FromSeconds(10);
    private readonly HttpClient _http;
    private readonly string _token;
    private readonly string _userAgent;

    public AdminClient(HttpClient http, string baseUrl, string token, string userAgent)
    {
        ArgumentNullException.ThrowIfNull(http);
        ArgumentNullException.ThrowIfNull(baseUrl);
        _http = http;
        _token = token ?? "";
        _userAgent = userAgent ?? "forzamp-launcher";
        Base = ClientConfig.ServerBase(baseUrl);
    }

    /// <summary>The server's base address ("http://127.0.0.1:8140").</summary>
    public string Base { get; }

    // ---- routes ------------------------------------------------------------------------------

    public Task<AdminResult<AdminStatus>> StatusAsync(CancellationToken cancel = default) => GetAsync("/status", ParseStatus, cancel);

    /// <summary><c>GET /version</c>: <c>{version, protocol, commit, target}</c>, the only answer that names the build's commit and target.</summary>
    public Task<AdminResult<AdminVersion>> VersionAsync(CancellationToken cancel = default) =>
        GetAsync("/version", v => v.At("version").Str() is { } version
            ? new AdminVersion(version, (int?)v.At("protocol").Long(), v.At("commit").Str(), v.At("target").Str())
            : null, cancel);

    public Task<AdminResult<IReadOnlyList<AdminPlayer>>> PlayersAsync(CancellationToken cancel = default) => GetAsync("/players", ParsePlayers, cancel);

    public Task<AdminResult<bool>> KickAsync(string gamertag, CancellationToken cancel = default) =>
        ActAsync(HttpMethod.Post, $"/players/{Esc(gamertag)}/kick", null, cancel);

    public Task<AdminResult<IReadOnlyList<AdminBan>>> BansAsync(CancellationToken cancel = default) => GetAsync("/bans", ParseBans, cancel);

    public Task<AdminResult<bool>> BanAsync(string gamertag, bool withIpHash, CancellationToken cancel = default) =>
        ActAsync(HttpMethod.Put, $"/bans/{Esc(gamertag)}", Json(new Dictionary<string, object> { ["withIpHash"] = withIpHash }), cancel);

    public Task<AdminResult<bool>> UnbanAsync(string gamertag, CancellationToken cancel = default) =>
        ActAsync(HttpMethod.Delete, $"/bans/{Esc(gamertag)}", null, cancel);

    /// <summary>The new PIN (<c>{"pin":"123456"}</c>), answered once.</summary>
    public async Task<AdminResult<string>> ResetPinAsync(string gamertag, CancellationToken cancel = default)
    {
        var answer = await SendAsync(HttpMethod.Post, $"/players/{Esc(gamertag)}/reset-pin", null, Timeout, cancel).ConfigureAwait(false);
        if (!answer.Ok)
        {
            return answer.As<string>();
        }
        return answer.Value!.Json.At("pin").Str() is { Length: > 0 } pin
            ? AdminResult<string>.Success(pin)
            : AdminResult<string>.Fail(AdminErrorKind.Server, T("bad_answer"));
    }

    public Task<AdminResult<IReadOnlyList<AdminReport>>> ReportsAsync(string? state, CancellationToken cancel = default) =>
        GetAsync(state is { Length: > 0 } ? "/reports?state=" + Uri.EscapeDataString(state) : "/reports", ParseReports, cancel);

    public Task<AdminResult<bool>> CloseReportAsync(string id, ReportOutcome outcome, CancellationToken cancel = default) =>
        ActAsync(HttpMethod.Post, $"/reports/{Esc(id)}/close", Json(new Dictionary<string, object> { ["outcome"] = ReportOutcomes.Wire(outcome) }), cancel);

    public Task<AdminResult<bool>> DeleteReportAsync(string id, CancellationToken cancel = default) =>
        ActAsync(HttpMethod.Delete, $"/reports/{Esc(id)}", null, cancel);

    public Task<AdminResult<AdminSettings>> SettingsAsync(CancellationToken cancel = default) => GetAsync("/settings", ParseSettings, cancel);

    /// <summary>
    /// A JSON merge patch (RFC 7396): only what changes is in it. Answers the settings
    /// the server now has (its answer, else a second GET).
    /// </summary>
    public async Task<AdminResult<AdminSettings>> PatchSettingsAsync(AdminSettingsPatch patch, CancellationToken cancel = default)
    {
        ArgumentNullException.ThrowIfNull(patch);
        var body = new Dictionary<string, object>();
        if (patch.Name is not null)
        {
            body["name"] = patch.Name;
        }
        if (patch.Capacity is { } capacity)
        {
            body["capacity"] = capacity;
        }

        if (patch.LanDiscovery is { } lan)
        {
            body["lanDiscovery"] = lan;
        }

        var answer = await SendAsync(HttpMethod.Patch, "/settings", Json(body), Timeout, cancel).ConfigureAwait(false);
        if (!answer.Ok)
        {
            return answer.As<AdminSettings>();
        }
        return ParseSettings(answer.Value!.Json) is { } settings ? AdminResult<AdminSettings>.Success(settings) : await SettingsAsync(cancel).ConfigureAwait(false);
    }

    /// <summary>The policy: <c>{text, version, custom}</c> (ADMIN_API.md §4.6).</summary>
    public async Task<AdminResult<AdminPrivacy>> PrivacyAsync(CancellationToken cancel = default)
    {
        var answer = await SendAsync(HttpMethod.Get, "/privacy", null, Timeout, cancel).ConfigureAwait(false);
        if (!answer.Ok)
        {
            return answer.As<AdminPrivacy>();
        }
        var a = answer.Value!;
        if (a.Json is { ValueKind: JsonValueKind.Object } json)
        {
            JsonElement? j = json;
            return AdminResult<AdminPrivacy>.Success(new AdminPrivacy(j.At("text").Str() ?? "", !(j.At("custom").Bool() ?? false), Scalar(j.At("version"))));
        }
        return AdminResult<AdminPrivacy>.Fail(AdminErrorKind.Server, T("bad_answer"));
    }

    /// <summary>A new policy text (Markdown, 1 byte to 64 KiB): <c>PUT {text}</c>.</summary>
    public Task<AdminResult<bool>> SavePrivacyAsync(string markdown, CancellationToken cancel = default)
    {
        ArgumentNullException.ThrowIfNull(markdown);
        if (markdown.Length == 0 || Encoding.UTF8.GetByteCount(markdown) > 64 * 1024 || markdown.Contains('\0', StringComparison.Ordinal))
        {
            return Task.FromResult(AdminResult<bool>.Fail(AdminErrorKind.Local, T("privacy_too_long")));
        }
        return ActAsync(HttpMethod.Put, "/privacy", Json(new Dictionary<string, object> { ["text"] = markdown }), cancel);
    }

    public Task<AdminResult<bool>> ResetPrivacyAsync(CancellationToken cancel = default) => ActAsync(HttpMethod.Delete, "/privacy", null, cancel);

    /// <summary><c>GET /logs?since=&amp;wait=</c>: waits up to <paramref name="waitSeconds"/> (clamped to 0..25) for lines after <paramref name="since"/>.</summary>
    public async Task<AdminResult<AdminLogs>> LogsAsync(string? since, int waitSeconds, CancellationToken cancel = default)
    {
        var wait = Math.Clamp(waitSeconds, 0, MaxLogWait);
        var query = new StringBuilder("/logs?wait=").Append(wait.ToString(CultureInfo.InvariantCulture));
        if (since is { Length: > 0 })
        {
            query.Append("&since=").Append(Uri.EscapeDataString(since));
        }
        var answer = await SendAsync(HttpMethod.Get, query.ToString(), null, TimeSpan.FromSeconds(wait + 10), cancel).ConfigureAwait(false);
        if (!answer.Ok)
        {
            return answer.As<AdminLogs>();
        }
        return ParseLogs(answer.Value!.Json, since) is { } logs ? AdminResult<AdminLogs>.Success(logs) : AdminResult<AdminLogs>.Fail(AdminErrorKind.Server, T("bad_answer"));
    }

    public Task<AdminResult<AdminBackup>> CreateBackupAsync(CancellationToken cancel = default) =>
        SendParsedAsync(HttpMethod.Post, "/backups", ParseBackup, TimeSpan.FromMinutes(2), cancel);

    public Task<AdminResult<IReadOnlyList<AdminBackup>>> BackupsAsync(CancellationToken cancel = default) => GetAsync("/backups", ParseBackups, cancel);

    /// <summary>Streams a backup to a file in <paramref name="folder"/> (through a <c>.part</c> file); answers its path.</summary>
    public async Task<AdminResult<string>> DownloadBackupAsync(string id, string folder, CancellationToken cancel = default)
    {
        ArgumentNullException.ThrowIfNull(id);
        ArgumentNullException.ThrowIfNull(folder);
        using var req = NewRequest(HttpMethod.Get, $"/backups/{Esc(id)}", null);
        try
        {
            using var res = await _http.SendAsync(req, HttpCompletionOption.ResponseHeadersRead, cancel).ConfigureAwait(false);
            if (!res.IsSuccessStatusCode)
            {
                var bytes = await res.Content.ReadAsByteArrayAsync(cancel).ConfigureAwait(false);
                return AdminResult<string>.Fail(ErrorOf((int)res.StatusCode, Net.Json.Parse(bytes), RetryAfter(res.Headers)));
            }
            var name = res.Content.Headers.ContentDisposition?.FileNameStar ?? res.Content.Headers.ContentDisposition?.FileName;
            name = SafeFileName(name?.Trim('"')) ?? $"forzamp-server-backup-{SafeFileName(id) ?? "backup"}{Extension(res.Content.Headers.ContentType?.MediaType)}";
            Directory.CreateDirectory(folder);
            var path = Path.Combine(folder, name);
            var part = path + ".part";
            var source = await res.Content.ReadAsStreamAsync(cancel).ConfigureAwait(false);
            await using (source.ConfigureAwait(false))
            {
                var file = new FileStream(part, FileMode.Create, FileAccess.Write, FileShare.None, 1 << 16, useAsync: true);
                await using (file.ConfigureAwait(false))
                {
                    await source.CopyToAsync(file, cancel).ConfigureAwait(false);
                }
            }
            File.Move(part, path, overwrite: true);
            return AdminResult<string>.Success(path);
        }
        catch (OperationCanceledException) when (cancel.IsCancellationRequested)
        {
            throw;
        }
        catch (Exception e) when (e is HttpRequestException or OperationCanceledException or InvalidOperationException or UriFormatException)
        {
            return AdminResult<string>.Fail(AdminErrorKind.Unreachable, Strings.F("core.srv.unreachable", ("why", e.InnerException?.Message ?? e.Message)));
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException)
        {
            return AdminResult<string>.Fail(AdminErrorKind.Local, e.Message);
        }
    }

    public Task<AdminResult<bool>> RestartAsync(CancellationToken cancel = default) => ActAsync(HttpMethod.Post, "/restart", null, cancel);

    public Task<AdminResult<bool>> StopAsync(CancellationToken cancel = default) => ActAsync(HttpMethod.Post, "/stop", null, cancel);

    // ---- the wire ----------------------------------------------------------------------------

    /// <summary>A server's answer, read whole.</summary>
    internal sealed record Answer(int Status, JsonElement? Json, string Text, HttpResponseHeaders Headers);

    private HttpRequestMessage NewRequest(HttpMethod method, string path, HttpContent? content)
    {
        var req = new HttpRequestMessage(method, Base + Prefix + path) { Content = content };
        req.Headers.TryAddWithoutValidation("User-Agent", _userAgent);
        req.Headers.Authorization = new AuthenticationHeaderValue("Bearer", _token);
        req.Headers.CacheControl = new CacheControlHeaderValue { NoStore = true };
        return req;
    }

    private async Task<AdminResult<Answer>> SendAsync(HttpMethod method, string path, HttpContent? content, TimeSpan timeout, CancellationToken cancel)
    {
        using var req = NewRequest(method, path, content);
        using var limit = CancellationTokenSource.CreateLinkedTokenSource(cancel);
        limit.CancelAfter(timeout);
        try
        {
            using var res = await _http.SendAsync(req, HttpCompletionOption.ResponseContentRead, limit.Token).ConfigureAwait(false);
            var bytes = await res.Content.ReadAsByteArrayAsync(limit.Token).ConfigureAwait(false);
            var json = Net.Json.Parse(bytes);
            var status = (int)res.StatusCode;
            if (status is < 200 or >= 300)
            {
                return AdminResult<Answer>.Fail(ErrorOf(status, json, RetryAfter(res.Headers)));
            }
            return AdminResult<Answer>.Success(new Answer(status, json, Encoding.UTF8.GetString(bytes), res.Headers));
        }
        catch (OperationCanceledException) when (!cancel.IsCancellationRequested)
        {
            return AdminResult<Answer>.Fail(AdminErrorKind.Unreachable, Strings.F("core.srv.unreachable", ("why", T("timed_out"))));
        }
        catch (Exception e) when (e is HttpRequestException or IOException or InvalidOperationException or UriFormatException)
        {
            return AdminResult<Answer>.Fail(AdminErrorKind.Unreachable, Strings.F("core.srv.unreachable", ("why", e.InnerException?.Message ?? e.Message)));
        }
    }

    private async Task<AdminResult<TValue>> GetAsync<TValue>(string path, Func<JsonElement?, TValue?> parse, CancellationToken cancel)
        where TValue : class => await SendParsedAsync(HttpMethod.Get, path, parse, Timeout, cancel).ConfigureAwait(false);

    private async Task<AdminResult<TValue>> SendParsedAsync<TValue>(HttpMethod method, string path, Func<JsonElement?, TValue?> parse, TimeSpan timeout, CancellationToken cancel)
        where TValue : class
    {
        var answer = await SendAsync(method, path, null, timeout, cancel).ConfigureAwait(false);
        if (!answer.Ok)
        {
            return answer.As<TValue>();
        }
        return parse(answer.Value!.Json) is { } value ? AdminResult<TValue>.Success(value) : AdminResult<TValue>.Fail(AdminErrorKind.Server, T("bad_answer"));
    }

    private async Task<AdminResult<bool>> ActAsync(HttpMethod method, string path, HttpContent? content, CancellationToken cancel)
    {
        var answer = await SendAsync(method, path, content, Timeout, cancel).ConfigureAwait(false);
        return answer.Ok ? AdminResult<bool>.Success(true) : answer.As<bool>();
    }

    private static StringContent Json(Dictionary<string, object> body) => new(JsonSerializer.Serialize(body), Encoding.UTF8, "application/json");

    private static string Esc(string value) => Uri.EscapeDataString(value ?? "");

    private static string T(string key) => Strings.T("core.srv." + key);

    private static TimeSpan? RetryAfter(HttpResponseHeaders headers) =>
        headers.RetryAfter?.Delta ?? (headers.RetryAfter?.Date is { } date ? date - DateTimeOffset.UtcNow : null);

    /// <summary>The seat error envelope, in the player's words (DESIGN §14.1: a missing or wrong token is always 401 <c>ADMIN_TOKEN</c>).</summary>
    internal static AdminError ErrorOf(int status, JsonElement? body, TimeSpan? retryAfter)
    {
        var code = body.At("error").At("code").Str();
        var message = body.At("error").At("message").Str();
        var seconds = (int)Math.Ceiling(Math.Max(0, retryAfter?.TotalSeconds ?? 60));
        return status switch
        {
            401 => new AdminError(AdminErrorKind.Token, T("token_refused"), code),
            503 when code == "SHUTTING_DOWN" => new AdminError(AdminErrorKind.Server, T("shutting_down"), code, seconds),
            429 => new AdminError(AdminErrorKind.Limited, Strings.F("core.srv.limited", ("seconds", Strings.N(seconds))), code, seconds),
            503 when code == "ADMIN_LOCKED" => new AdminError(AdminErrorKind.Locked, T("locked"), code, seconds),
            // CR-S164: this server build can't apply that setting without a restart (LAN discovery); nothing was written
            409 when code == "SETTING_UNAVAILABLE" => new AdminError(AdminErrorKind.Conflict, body.At("error").At("field").Str() switch
            {
                "lanDiscovery" => T("setting_unavailable_lan"),
                _ => T("setting_unavailable"),
            }, code),
            409 =>new AdminError(AdminErrorKind.Conflict, message ?? T("conflict"), code),
            404 => new AdminError(AdminErrorKind.NotFound, message ?? T("not_found"), code),
            >= 400 and < 500 => new AdminError(AdminErrorKind.Refused, message ?? Strings.F("core.srv.answered", ("status", Strings.N(status))), code),
            _ => new AdminError(AdminErrorKind.Server, message ?? Strings.F("core.srv.answered", ("status", Strings.N(status))), code),
        };
    }

    // ---- shapes ------------------------------------------------------------------------------

    internal static AdminStatus? ParseStatus(JsonElement? v)
    {
        if (v is not { ValueKind: JsonValueKind.Object })
        {
            return null;
        }
        var ports = v.At("ports");
        var lobbies = v.At("lobbies");
        var data = v.At("data");
        return new AdminStatus(
            Scalar(v.At("version")) ?? "",
            Int(v.At("protocol")),
            Scalar(v.At("bootId")) ?? "",
            Time(v.At("startedAt")),
            v.At("name").Str() ?? "",
            Strs(v.At("games")),
            new AdminPorts(Int(ports.At("http")), Int(ports.At("udp")), ports.At("lan").Long() is { } lan ? (int)lan : null),
            Int(v.At("capacity")),
            Int(v.At("seated")),
            Int(v.At("queued")),
            lobbies switch
            {
                { ValueKind: JsonValueKind.Object } counts => counts.EnumerateObject().Sum(c => Int(c.Value)), // {"<game>-<kind>": count}
                { ValueKind: JsonValueKind.Array } list => list.GetArrayLength(),
                _ => Int(lobbies),
            },
            Upnp(v.At("upnp")),
            Reachable(v.At("reachable")),
            new AdminData(Long(data.At("registryBytes")), Long(data.At("gameBytes")), Scalar(data.At("registrySchema")), Scalar(data.At("gameSchema")), Long(data.At("gameSoftLimitBytes"))),
            Time(v.At("lastBackupAt")))
        {
            Features = Strs(v.At("features")),
            GamesRefused = [.. Items(v, "gamesRefused").Select(g => (JsonElement?)g).Where(g => g.At("game").Str() is not null)
                .Select(g => new AdminGameRefused(g.At("game").Str()!, g.At("reason").Str() ?? ""))],
        };
    }

    /// <summary>
    /// <c>{enabled, mapped: {tcp, udp}, externalAddress, error}</c> (a bare <c>mapped: bool</c> counts for both), and from M1b
    /// (SERVER.md §7.1) <c>gateway</c>, <c>cgnat</c> and <c>mappings[]</c>; an older server's answer has none of those three.
    /// </summary>
    internal static AdminUpnp Upnp(JsonElement? u)
    {
        var mapped = u.At("mapped");
        var (tcp, udp) = mapped.Bool() is { } both ? (both, both) : (mapped.At("tcp").Bool() ?? false, mapped.At("udp").Bool() ?? false);
        return new AdminUpnp(u.At("enabled").Bool() ?? true, tcp, udp, u.At("externalAddress").Str(), u.At("error").Str())
        {
            Gateway = u.At("gateway").Str(),
            Cgnat = u.At("cgnat").Bool() ?? false,
            Mappings = [.. Items(u, "mappings").Select(m => (JsonElement?)m).Select(m => new AdminUpnpMapping(
                m.At("purpose").Str() ?? "",
                m.At("protocol").Str() ?? "",
                Int(m.At("internalPort")),
                m.At("externalPort").Long() is { } external ? (int)Math.Clamp(external, 0, 65535) : null,
                AdminUpnpMapping.StateOf(m.At("state").Str()),
                AdminUpnpMapping.ReasonOf(m.At("state").Str(), m.At("reason").Str())))],
        };
    }

    /// <summary>The last <c>check</c>: <c>{tcp, udp, at}</c>, or null when none ran.</summary>
    private static AdminReach? Reachable(JsonElement? r) => r switch
    {
        { ValueKind: JsonValueKind.Object } => new AdminReach(r.At("tcp").Bool(), r.At("udp").Bool(), Time(r.At("at"))),
        { ValueKind: JsonValueKind.True } => new AdminReach(true, true, null),
        { ValueKind: JsonValueKind.False } => new AdminReach(false, false, null),
        _ => null,
    };

    /// <summary>A list, at the top or under <paramref name="key"/>.</summary>
    private static List<JsonElement> Items(JsonElement? v, string key) =>
        v is { ValueKind: JsonValueKind.Array } top ? [.. top.EnumerateArray()]
        : v.At(key) is { ValueKind: JsonValueKind.Array } inner ? [.. inner.EnumerateArray()]
        : [];

    internal static IReadOnlyList<AdminPlayer>? ParsePlayers(JsonElement? v) =>
        v is null ? null : [.. Items(v, "players").Select(p => (JsonElement?)p).Where(p => p.At("gamertag").Str() is { Length: > 0 })
            .Select(p => new AdminPlayer(p.At("gamertag").Str()!, p.At("game").Str(), p.At("state").Str() ?? "online", Scalar(p.At("lobbyId")), Time(p.At("since"))))];

    /// <summary><c>{bans: [{gamertag, since, withIpHash}]}</c>.</summary>
    internal static IReadOnlyList<AdminBan>? ParseBans(JsonElement? v) =>
        v is null ? null : [.. Items(v, "bans").Select(b => (JsonElement?)b).Where(b => b.At("gamertag").Str() is { Length: > 0 })
            .Select(b => new AdminBan(b.At("gamertag").Str()!, Time(b.At("since")), b.At("withIpHash").Bool() ?? false))];

    internal static IReadOnlyList<AdminReport>? ParseReports(JsonElement? v) =>
        v is null ? null : [.. Items(v, "reports").Select(r => (JsonElement?)r).Where(r => Scalar(r.At("id")) is { Length: > 0 })
            .Select(r => new AdminReport(
                Scalar(r.At("id"))!,
                r.At("reporter").Str() ?? "",
                r.At("reported").Str() ?? "",
                r.At("reason").Str() ?? "",
                r.At("details").Str() ?? "",
                r.At("status").Str() ?? "open",
                Time(r.At("created")),
                r.At("outcome").Str())
            {
                ClosedAt = Time(r.At("closed")),
            })];

    internal static AdminSettings? ParseSettings(JsonElement? v) =>
        v is { ValueKind: JsonValueKind.Object } && v.At("name").Str() is { } name
            ? new AdminSettings(name, Int(v.At("capacity")), v.At("lanDiscovery").Bool() ?? true)
            : null;

    internal static AdminLogs? ParseLogs(JsonElement? v, string? since)
    {
        if (v is not { ValueKind: JsonValueKind.Object })
        {
            return null;
        }
        var lines = Items(v, "lines").Select(l => (JsonElement?)l).Select(l => new AdminLogLine(
            Time(l.At("at")),
            l.At("level").Str() ?? "info",
            Scalar(l.At("id")) ?? "",
            l.At("message").Str() ?? "",
            l.At("fields") is { ValueKind: JsonValueKind.Object } fields
                ? [.. fields.EnumerateObject().Select(f => new KeyValuePair<string, string>(f.Name, f.Value.ValueKind == JsonValueKind.String ? f.Value.GetString() ?? "" : f.Value.GetRawText()))]
                : [])).ToList();
        return new AdminLogs(Scalar(v.At("cursor")) ?? since ?? "", lines, v.At("dropped").Bool() ?? false);
    }

    internal static AdminBackup? ParseBackup(JsonElement? b) =>
        Scalar(b.At("id")) is { Length: > 0 } id ? new AdminBackup(id, Long(b.At("bytes")), Time(b.At("createdAt")), b.At("automatic").Bool() ?? false) : null;

    internal static IReadOnlyList<AdminBackup>? ParseBackups(JsonElement? v) =>
        v is null ? null : [.. Items(v, "backups").Select(b => ParseBackup(b)).OfType<AdminBackup>()];

    /// <summary>A string, or a number's text (ids and cursors may be either).</summary>
    private static string? Scalar(JsonElement? e) => e switch
    {
        { ValueKind: JsonValueKind.String } s => s.GetString(),
        { ValueKind: JsonValueKind.Number } n => n.GetRawText(),
        _ => null,
    };

    private static int Int(JsonElement? e) => (int)Math.Clamp(e.Long() ?? 0, int.MinValue, int.MaxValue);

    private static long Long(JsonElement? e) => e.Long() ?? 0;

    private static IReadOnlyList<string> Strs(JsonElement? e) =>
        e is { ValueKind: JsonValueKind.Array } a ? [.. a.EnumerateArray().Select(x => x.ValueKind == JsonValueKind.String ? x.GetString() : ((JsonElement?)x).At("id").Str()).OfType<string>()] : [];

    /// <summary>An RFC 3339 time, or seconds / milliseconds since 1970.</summary>
    internal static DateTimeOffset? Time(JsonElement? e)
    {
        if (e.Str() is { } text)
        {
            return DateTimeOffset.TryParse(text, CultureInfo.InvariantCulture, DateTimeStyles.AssumeUniversal, out var at) ? at : null;
        }
        if (e.Long() is { } n && n > 0)
        {
            return n > 100_000_000_000 ? DateTimeOffset.FromUnixTimeMilliseconds(n) : DateTimeOffset.FromUnixTimeSeconds(n);
        }
        return null;
    }

    private static string? SafeFileName(string? name)
    {
        if (string.IsNullOrWhiteSpace(name))
        {
            return null;
        }
        var clean = new string([.. Path.GetFileName(name).Select(c => Path.GetInvalidFileNameChars().Contains(c) ? '_' : c)]);
        return clean.Trim('.', ' ').Length == 0 ? null : clean;
    }

    private static string Extension(string? mediaType) => mediaType?.ToUpperInvariant() switch
    {
        "APPLICATION/ZIP" => ".zip",
        "APPLICATION/X-TAR" => ".tar",
        "APPLICATION/GZIP" or "APPLICATION/X-GZIP" => ".tar.gz",
        "APPLICATION/ZSTD" => ".tar.zst",
        _ => ".bin",
    };
}

/// <summary>Which addresses are this PC, a private network or a VPN overlay: the plain-http warning is for the others.</summary>
public static class AdminAddresses
{
    /// <summary>http (not https) to an address that is not loopback, private, link-local, CGNAT/Tailscale or a local name (DESIGN OD-254 §14.1).</summary>
    public static bool NeedsHttpWarning(string address)
    {
        if (!Uri.TryCreate(ClientConfig.ServerBase(address ?? ""), UriKind.Absolute, out var uri) || uri.Scheme != Uri.UriSchemeHttp)
        {
            return false;
        }
        return !IsPrivateHost(uri.IdnHost);
    }

    public static bool IsPrivateHost(string host)
    {
        ArgumentNullException.ThrowIfNull(host);
        var h = host.Trim('[', ']').TrimEnd('.');
        if (IPAddress.TryParse(h, out var ip))
        {
            return IsPrivate(ip);
        }
        return h.Equals("localhost", StringComparison.OrdinalIgnoreCase)
            || !h.Contains('.', StringComparison.Ordinal) // a single-label LAN name
            || h.EndsWith(".local", StringComparison.OrdinalIgnoreCase) || h.EndsWith(".lan", StringComparison.OrdinalIgnoreCase)
            || h.EndsWith(".home.arpa", StringComparison.OrdinalIgnoreCase) || h.EndsWith(".internal", StringComparison.OrdinalIgnoreCase)
            || h.EndsWith(".ts.net", StringComparison.OrdinalIgnoreCase); // Tailscale's names
    }

    public static bool IsPrivate(IPAddress ip)
    {
        ArgumentNullException.ThrowIfNull(ip);
        if (ip.IsIPv4MappedToIPv6)
        {
            ip = ip.MapToIPv4();
        }
        if (IPAddress.IsLoopback(ip))
        {
            return true;
        }
        if (ip.AddressFamily == System.Net.Sockets.AddressFamily.InterNetworkV6)
        {
            var b6 = ip.GetAddressBytes();
            return ip.IsIPv6LinkLocal || ip.IsIPv6SiteLocal || (b6[0] & 0xFE) == 0xFC; // fc00::/7
        }
        var b = ip.GetAddressBytes();
        return b[0] == 10
            || (b[0] == 172 && b[1] is >= 16 and <= 31)
            || (b[0] == 192 && b[1] == 168)
            || (b[0] == 169 && b[1] == 254)
            || (b[0] == 100 && b[1] is >= 64 and <= 127); // CGNAT, and Tailscale's addresses
    }

    /// <summary>The VPN overlays a host may share: Tailscale (100.64/10), Radmin (26/8), Hamachi (25/8), or an adapter named so.</summary>
    internal static bool IsVpn(IPAddress ip, string adapter)
    {
        var b = ip.GetAddressBytes();
        return (b[0] == 100 && b[1] is >= 64 and <= 127) || b[0] is 25 or 26
            || adapter.Contains("ZeroTier", StringComparison.OrdinalIgnoreCase) || adapter.Contains("Tailscale", StringComparison.OrdinalIgnoreCase)
            || adapter.Contains("Radmin", StringComparison.OrdinalIgnoreCase) || adapter.Contains("Hamachi", StringComparison.OrdinalIgnoreCase)
            || adapter.Contains("WireGuard", StringComparison.OrdinalIgnoreCase);
    }

    /// <summary>
    /// This PC's addresses for a server on <paramref name="port"/>: every up, non-loopback IPv4 adapter (the one with a
    /// default gateway first), VPN overlays after the LAN, as <c>http://ip:port</c>. Never throws.
    /// </summary>
    public static IReadOnlyList<ShareAddress> LanAddresses(int port)
    {
        var found = new List<(ShareAddress Address, bool Gateway)>();
        try
        {
            foreach (var nic in System.Net.NetworkInformation.NetworkInterface.GetAllNetworkInterfaces())
            {
                if (nic.OperationalStatus != System.Net.NetworkInformation.OperationalStatus.Up
                    || nic.NetworkInterfaceType == System.Net.NetworkInformation.NetworkInterfaceType.Loopback)
                {
                    continue;
                }
                var props = nic.GetIPProperties();
                var gateway = props.GatewayAddresses.Any(g => g.Address.AddressFamily == System.Net.Sockets.AddressFamily.InterNetwork && !g.Address.Equals(IPAddress.Any));
                foreach (var u in props.UnicastAddresses)
                {
                    var ip = u.Address;
                    if (ip.AddressFamily != System.Net.Sockets.AddressFamily.InterNetwork || IPAddress.IsLoopback(ip) || ip.GetAddressBytes() is [169, 254, ..])
                    {
                        continue;
                    }
                    var kind = IsVpn(ip, nic.Description + " " + nic.Name) ? ShareKind.Vpn : ShareKind.Lan;
                    found.Add((new ShareAddress($"http://{ip}:{port.ToString(CultureInfo.InvariantCulture)}", kind, nic.Name), gateway));
                }
            }
        }
        catch (System.Net.NetworkInformation.NetworkInformationException)
        {
            // none listed
        }
        return [.. found.OrderBy(f => f.Address.Kind == ShareKind.Vpn).ThenByDescending(f => f.Gateway).Select(f => f.Address)];
    }
}
