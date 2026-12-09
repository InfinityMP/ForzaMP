// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-or-later; see LICENSE.
using System.Net.Http;
using System.Text.Json;

namespace ForzaMP.Core.Net;

/// <summary>
/// A server of the online directory. A hint, never trust: choosing it probes <see cref="BaseUrl"/> as a typed address.
/// </summary>
/// <param name="Name">What its owner called it: anyone can use any name, so it never tells a server apart.</param>
/// <param name="BaseUrl"><c>http(s)://host[:port]</c>.</param>
/// <param name="PublicKey">The key the directory checked its announces with (standard base64).</param>
/// <param name="Official">Its key is the official server's.</param>
public sealed record ListedServer(string Name, string BaseUrl, string PublicKey, bool Official, string Region, IReadOnlyList<string> Games,
    int Players, int Capacity, int Queued, string? Version)
{
    public bool Full => Capacity > 0 && Players >= Capacity;
}

/// <summary>
/// The online server list: a Beholder directory (its API v2, <c>GET /v2/forzamp/listings</c>). Asked only while the player
/// chooses a server; a typed address and LAN discovery work without it.
/// </summary>
public static class ServerDirectory
{
    /// <summary>The directory asked unless client.toml's <c>directory</c> names another.</summary>
    public const string DefaultUrl = "https://beholder.anarqz.dev";

    /// <summary>The official server's public key in the directory; "" until there is one, and then no server is official.</summary>
    public const string OfficialKey = "";

    /// <summary>While the list is open, it is asked this often.</summary>
    public static readonly TimeSpan Repeat = TimeSpan.FromSeconds(20);

    private static readonly TimeSpan Limit = TimeSpan.FromSeconds(8);
    private const int MaxAnswer = 1024 * 1024;
    private const int MaxServers = 500;

    /// <summary>The servers listed, the official one first, then as the directory orders them (most players first); null when it did not answer.</summary>
    internal static async Task<IReadOnlyList<ListedServer>?> FetchAsync(HttpClient http, string directory, string userAgent, Action<string>? note, CancellationToken cancel)
    {
        ArgumentNullException.ThrowIfNull(http);
        var url = (directory.Trim() is { Length: > 0 } set ? ClientConfig.ServerBase(set) : DefaultUrl) + "/v2/forzamp/listings";
        using var limit = CancellationTokenSource.CreateLinkedTokenSource(cancel);
        limit.CancelAfter(Limit);
        try
        {
            using var request = new HttpRequestMessage(HttpMethod.Get, url);
            request.Headers.TryAddWithoutValidation("User-Agent", userAgent);
            using var response = await http.SendAsync(request, HttpCompletionOption.ResponseHeadersRead, limit.Token).ConfigureAwait(false);
            if (!response.IsSuccessStatusCode)
            {
                note?.Invoke($"server directory: HTTP {(int)response.StatusCode}");
                return null;
            }
            await response.Content.LoadIntoBufferAsync(MaxAnswer, limit.Token).ConfigureAwait(false);
            var body = await response.Content.ReadAsByteArrayAsync(limit.Token).ConfigureAwait(false);
            var servers = Parse(body, OfficialKey);
            if (servers is null)
            {
                note?.Invoke("server directory: not a server list");
            }
            return servers;
        }
        catch (OperationCanceledException) when (!cancel.IsCancellationRequested)
        {
            note?.Invoke("server directory: no answer in time");
            return null;
        }
        catch (Exception e) when (e is HttpRequestException or IOException or UriFormatException or InvalidOperationException)
        {
            note?.Invoke($"server directory: {e.Message}");
            return null;
        }
    }

    /// <summary>The directory's answer; null when it is not one. An entry that breaks a rule is left out, the others stay.</summary>
    internal static IReadOnlyList<ListedServer>? Parse(ReadOnlySpan<byte> body, string officialKey)
    {
        var v = Json.Parse(body);
        if (v.At("game").Str() != "forzamp" || v.At("items") is not { ValueKind: JsonValueKind.Array } items)
        {
            return null;
        }
        return [.. items.EnumerateArray().Take(MaxServers).Select(i => Entry(i, officialKey)).OfType<ListedServer>()
            .DistinctBy(s => s.PublicKey, StringComparer.Ordinal).OrderByDescending(s => s.Official)];
    }

    private static ListedServer? Entry(JsonElement? e, string officialKey)
    {
        if (e.At("name").Str()?.Trim() is not { Length: > 0 and <= 64 } name || name.Any(char.IsControl)
            || e.At("publicKey").Str() is not { Length: > 0 and <= 64 } key || BaseUrlOf(e.At("endpoint").Str()) is not { } url)
        {
            return null;
        }
        var meta = e.At("meta");
        string[] games = [.. (meta.At("games").Str() ?? "").Split(',', StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries)
            .Where(g => g.Length <= 16 && g.All(char.IsAsciiLetterOrDigit)).Distinct(StringComparer.Ordinal)];
        return new ListedServer(name, url, key, officialKey.Length > 0 && key == officialKey,
            e.At("region").Str() is { Length: <= 16 } region && region.All(c => char.IsAsciiLetterOrDigit(c) || c == '-') ? region : "",
            games, Count(e.At("players")), Count(e.At("capacity")), Count(meta.At("queued")),
            e.At("version").Str() is { Length: > 0 and <= 32 } version && version.All(c => c is > ' ' and < (char)0x7f) ? version : null);
    }

    /// <summary><c>http(s)://host[:port]</c> and nothing more; null otherwise.</summary>
    private static string? BaseUrlOf(string? text) =>
        text is { Length: > 0 and <= 200 } && Uri.TryCreate(text, UriKind.Absolute, out var uri) && uri.Scheme is "http" or "https"
            && uri.Host.Length > 0 && uri.UserInfo.Length == 0 && uri.PathAndQuery is "/" or "" && uri.Fragment.Length == 0
            ? uri.GetLeftPart(UriPartial.Authority)
            : null;

    private static int Count(JsonElement? e) => (int)Math.Clamp(e.Long() ?? 0, 0, 1_000_000);
}
