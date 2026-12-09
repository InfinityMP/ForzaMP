// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-or-later; see LICENSE.
using System.Text.Json;
using ForzaMP.Core.Net;

namespace ForzaMP.Core.Updates;

public sealed record ReleaseAsset(string Name, Uri Url);

/// <summary>A GitHub release of the project (<paramref name="Notes"/>: its description, for the update dialog).</summary>
public sealed record Release(string Tag, bool Draft, string? Notes, IReadOnlyList<ReleaseAsset> Assets)
{
    public SemVer? Version => Tag.StartsWith('v') ? SemVer.TryParse(Tag[1..]) : null;

    public bool Has(string name) => Assets.Any(a => a.Name == name);

    internal Uri Url(string name) => Assets.FirstOrDefault(a => a.Name == name)?.Url ?? throw new LauncherException($"release {Tag} has no {name}");
}

/// <summary>
/// Self-update from GitHub Releases: the release's zip (<see cref="ZipAsset"/>) is downloaded and installed as the release holds it.
/// No signature or hash is checked (docs/UPDATES.md). Any failure leaves what is installed alone; updating never blocks play.
/// </summary>
public sealed class Updater
{
    public const string Repo = "InfinityMP/ForzaMP";
    /// <summary>
    /// The release's zip for Windows (tools/release/make_zips.py): every file of the launcher, the helper and
    /// the game's package (<c>game/</c>) included. The only thing the launcher downloads from a release.
    /// </summary>
    public static string ZipAsset(string version) => $"forzamp-{version}-windows-x64.zip";
    public const string DefaultApi = "https://api.github.com";

    private static readonly TimeSpan Timeout = TimeSpan.FromSeconds(60);
    private readonly HttpClient _http;
    private readonly string _api;
    private readonly string _userAgent;

    public Updater(HttpClient http, string userAgent, string? apiBase = null)
    {
        _http = http;
        _userAgent = userAgent;
        // FORZAMP_UPDATE_API points at a test server.
        _api = (apiBase ?? Environment.GetEnvironmentVariable("FORZAMP_UPDATE_API") ?? DefaultApi).TrimEnd('/');
    }

    /// <summary>The newest non-draft release strictly newer than <paramref name="current"/>.</summary>
    public static Release? Newest(IEnumerable<Release> releases, SemVer current)
    {
        ArgumentNullException.ThrowIfNull(releases);
        return releases.Where(r => !r.Draft && r.Version is { } v && v > current).MaxBy(r => r.Version);
    }

    private async Task<byte[]> GetAsync(Uri url, IProgress<(long Got, long? Total)>? progress, CancellationToken cancel)
    {
        using var limit = CancellationTokenSource.CreateLinkedTokenSource(cancel);
        // A big download on a slow line is fine as long as bytes keep coming.
        limit.CancelAfter(Timeout);
        try
        {
            using var req = new HttpRequestMessage(HttpMethod.Get, url);
            req.Headers.TryAddWithoutValidation("User-Agent", _userAgent);
            using var res = await _http.SendAsync(req, HttpCompletionOption.ResponseHeadersRead, limit.Token).ConfigureAwait(false);
            if (!res.IsSuccessStatusCode)
            {
                throw new LauncherException($"download {url}: HTTP {(int)res.StatusCode}");
            }
            var total = res.Content.Headers.ContentLength;
            using var body = await res.Content.ReadAsStreamAsync(limit.Token).ConfigureAwait(false);
            using var all = new MemoryStream(total is > 0 and < int.MaxValue ? (int)total.Value : 0);
            var buffer = new byte[81920];
            int n;
            while ((n = await body.ReadAsync(buffer, limit.Token).ConfigureAwait(false)) > 0)
            {
                all.Write(buffer, 0, n);
                limit.CancelAfter(Timeout);
                progress?.Report((all.Length, total));
            }
            return all.ToArray();
        }
        catch (OperationCanceledException) when (!cancel.IsCancellationRequested)
        {
            throw new LauncherException($"download {url}: timed out");
        }
        catch (Exception e) when (e is HttpRequestException or IOException)
        {
            throw new LauncherException($"download {url}: {e.InnerException?.Message ?? e.Message}", e);
        }
    }

    /// <summary>
    /// Downloads <paramref name="url"/> into <paramref name="path"/>, through <c>&lt;path&gt;.part</c>. A part
    /// left by an earlier try (the launcher was closed, the line dropped) is continued with an HTTP
    /// Range request; a server that ignores the range sends the whole file and the part starts over.
    /// A download that ends short fails and leaves its part for the next try.
    /// </summary>
    public async Task DownloadAsync(Uri url, string path, IProgress<(long Got, long? Total)>? progress, CancellationToken cancel)
    {
        ArgumentNullException.ThrowIfNull(url);
        ArgumentNullException.ThrowIfNull(path);
        var part = path + ".part";
        using var limit = CancellationTokenSource.CreateLinkedTokenSource(cancel);
        limit.CancelAfter(Timeout);
        try
        {
            for (var attempt = 0; ; attempt++)
            {
                var have = File.Exists(part) ? new FileInfo(part).Length : 0;
                using var req = new HttpRequestMessage(HttpMethod.Get, url);
                req.Headers.TryAddWithoutValidation("User-Agent", _userAgent);
                if (have > 0)
                {
                    req.Headers.Range = new System.Net.Http.Headers.RangeHeaderValue(have, null);
                }
                using var res = await _http.SendAsync(req, HttpCompletionOption.ResponseHeadersRead, limit.Token).ConfigureAwait(false);
                if (res.StatusCode == System.Net.HttpStatusCode.RequestedRangeNotSatisfiable && attempt == 0)
                {
                    File.Delete(part); // longer than the file: not this file's part
                    continue;
                }
                if (!res.IsSuccessStatusCode)
                {
                    throw new LauncherException($"download {url}: HTTP {(int)res.StatusCode}");
                }
                var resumed = have > 0 && res.StatusCode == System.Net.HttpStatusCode.PartialContent;
                var start = resumed ? have : 0;
                var total = res.Content.Headers.ContentLength is { } length ? start + length : (long?)null;
                using var body = await res.Content.ReadAsStreamAsync(limit.Token).ConfigureAwait(false);
                using (var file = new FileStream(part, resumed ? FileMode.Append : FileMode.Create, FileAccess.Write, FileShare.Read))
                {
                    var buffer = new byte[81920];
                    var got = start;
                    progress?.Report((got, total));
                    int n;
                    while ((n = await body.ReadAsync(buffer, limit.Token).ConfigureAwait(false)) > 0)
                    {
                        await file.WriteAsync(buffer.AsMemory(0, n), limit.Token).ConfigureAwait(false);
                        got += n;
                        limit.CancelAfter(Timeout);
                        progress?.Report((got, total));
                    }
                    if (total is { } all && got != all)
                    {
                        throw new LauncherException($"download {url}: the connection closed early"); // the part stays: the next try continues it
                    }
                }
                File.Move(part, path, overwrite: true);
                return;
            }
        }
        catch (OperationCanceledException) when (!cancel.IsCancellationRequested)
        {
            throw new LauncherException($"download {url}: timed out");
        }
        catch (Exception e) when (e is HttpRequestException or IOException or UnauthorizedAccessException)
        {
            throw new LauncherException($"download {url}: {e.InnerException?.Message ?? e.Message}", e);
        }
    }

    public async Task<IReadOnlyList<Release>> ReleasesAsync(CancellationToken cancel)
    {
        var body = await GetAsync(new Uri($"{_api}/repos/{Repo}/releases?per_page=20"), null, cancel).ConfigureAwait(false);
        if (Json.Parse(body) is not { ValueKind: JsonValueKind.Array } list)
        {
            throw new LauncherException("release list: not a list");
        }
        var releases = new List<Release>();
        foreach (var item in list.EnumerateArray())
        {
            JsonElement? r = item;
            if (r.At("tag_name").Str() is not { } tag || r.At("assets") is not { ValueKind: JsonValueKind.Array } assets)
            {
                throw new LauncherException("release list: not a release");
            }
            var files = new List<ReleaseAsset>();
            foreach (var a in assets.EnumerateArray())
            {
                if (((JsonElement?)a).At("name").Str() is { } name && Uri.TryCreate(((JsonElement?)a).At("browser_download_url").Str(), UriKind.Absolute, out var url))
                {
                    files.Add(new ReleaseAsset(name, url));
                }
            }
            releases.Add(new Release(tag, r.At("draft").Bool() ?? false, r.At("body").Str(), files));
        }
        return releases;
    }

    /// <summary>Removes the <c>&lt;exe&gt;.old</c> left by an update of a launcher from before the helper (it renamed the running executable aside).</summary>
    public static void CleanOld(string exe)
    {
        try
        {
            File.Delete(exe + ".old");
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException)
        {
            // the previous launcher is still closing: next start
        }
    }
}
