// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-or-later; see LICENSE.
using System.Globalization;
using System.Net;
using System.Net.Http.Headers;
using System.Text;
using System.Text.Json;

namespace ForzaMP.Core.Net;

internal enum ApiError
{
    /// <summary>The game session's key is gone for good (taken over on another PC, kicked, 24 h unused): it is not taken back by itself.</summary>
    Gone,

    /// <summary>The server refused for a reason the player must fix (wrong PIN, not registered, banned...).</summary>
    Refused,

    /// <summary>REGISTER: the name belongs to someone already.</summary>
    Taken,

    /// <summary>Network or server trouble (also a server restarting or busy): retry.</summary>
    Transient,

    /// <summary>The seat server cannot seat this name right now (gamertag in use, queue full): retry in a while.</summary>
    Busy,

    /// <summary>The launcher's presence is gone (server restart, new PIN): sign in again.</summary>
    SignedOut,

    /// <summary>Too many tries: wait <see cref="ApiException.Seconds"/>.</summary>
    Limited,

    /// <summary>
    /// About the game, not the player (<c>GAME_REQUIRED</c>, <c>GAME_INVALID</c>, <c>GAME_NOT_SERVED</c>, <c>GAME_MISMATCH</c>):
    /// true of this game on this server only, so never kept past a change of game.
    /// </summary>
    Game,

    /// <summary>The seat lapsed (the game went quiet): the key still works, the next heartbeat or game request seats it again.</summary>
    Lapsed,

    /// <summary>
    /// <c>SESSION_QUEUED</c>: the session has waited in the queue since it was made, so the game plane refuses it. Not sticky: the
    /// heartbeat says when the seat comes, and the position shows meanwhile.
    /// </summary>
    Queued,
}

/// <summary>A seat API failure, with the text the player reads (docs/contracts/SEAT_API.md §12).</summary>
/// <param name="seconds">How long to wait (<c>Retry-After</c>), when the server said.</param>
internal sealed class ApiException(ApiError kind, string message, long seconds = 0) : Exception(message)
{
    public ApiError Kind { get; } = kind;
    public long Seconds { get; } = seconds;

    /// <summary>The server's bare code (<c>LOBBY_FULL</c>, <c>SESSION_REQUIRED</c>…); null when nothing coded answered.</summary>
    public string? Code { get; init; }

    /// <summary>The HTTP status of the answer, 0 when there was none.</summary>
    public int Status { get; init; }

    public static ApiException Gone() => new(ApiError.Gone, Strings.SessionEnded) { Code = "SESSION_NOT_FOUND" };
    public static ApiException Taken() => new(ApiError.Taken, Strings.Taken);
    public static ApiException SignedOut() => new(ApiError.SignedOut, Strings.SignedOut) { Code = "PRESENCE_NOT_FOUND" };
    public static ApiException Refused(string message) => new(ApiError.Refused, message);
    public static ApiException Transient(string message) => new(ApiError.Transient, message);
    public static ApiException Busy(string message) => new(ApiError.Busy, message);
    public static ApiException Limited(long seconds) => new(ApiError.Limited, Strings.Limited(seconds), seconds) { Code = "RATE_LIMITED" };
}

/// <summary>
/// A game session (SEAT_API.md §10.2): a player in game on this server. <see cref="Seated"/> is the server's
/// <c>state</c>, read again on every heartbeat (a seat can be lost: seated, then queued). <see cref="SessionKey"/> comes
/// in the create answer only and lives in memory only: a new start takes the session over with the PIN.
/// </summary>
/// <param name="Game">The game id the session is for (the <c>X-Fi-Game</c> it was made with).</param>
/// <param name="GameBase">The origin the game's requests go to (<c>{gameBase}/{host}/{path}</c>), for the hook.</param>
/// <param name="UdpEndpoint">The server's UDP endpoint <c>host:port</c> (game traffic), for the hook.</param>
/// <param name="Xuid">The name's XUID for this game (decimal), for the hook.</param>
/// <param name="ProfileId">The name's profile id for this game, for the hook.</param>
/// <param name="ServerTime">The server's clock in the answer (<c>serverTime</c>: RFC 3339 UTC, six fraction digits); null when it sent none.</param>
/// <param name="ClockOffset">The server's clock minus this PC's when the answer came (<paramref name="ServerTime"/> minus the PC's UTC); null without <c>serverTime</c>.</param>
internal sealed record GameSession(string BootId, string SessionId, string Name, string Game, string State, int? Position, int SeatsTotal, int SeatsFree, int Queued,
    long NextPollMs, string? SessionKey, string? GameBase, string? UdpEndpoint, string? Xuid, string? ProfileId,
    DateTimeOffset? ServerTime = null, TimeSpan? ClockOffset = null)
{
    public bool Seated => State == "seated";

    /// <summary>Never the key: a session in a log line or an exception text must not carry it.</summary>
    public override string ToString() =>
        string.Create(CultureInfo.InvariantCulture, $"GameSession {{ {SessionId}, {Name}, {Game}, {State}, position {Position}, {SeatsTotal - SeatsFree}/{SeatsTotal} }}");
}

/// <summary>The server's public status (SEAT_API.md §8).</summary>
/// <param name="LobbyEndpoint">The server's UDP endpoint as this request reached it; a game session's own <c>udpEndpoint</c> is what the game uses.</param>
/// <param name="PrivacyVersion">The version of the server's privacy policy (SEAT_API.md §6).</param>
/// <param name="PrivacyEnforced">The server refuses seats, friends and reports until the policy is accepted.</param>
/// <param name="Games">The game ids it serves; null when it does not say (then it answers <c>GAME_NOT_SERVED</c> itself).</param>
/// <param name="Protocol">Its protocol number; only shown: a server is never refused for it.</param>
/// <param name="Features">What it carries (<c>lobbies</c>, <c>invites</c>, <c>queue</c>, <c>admin</c>, <c>lanDiscovery</c>).</param>
/// <param name="Lobbies">How many lobbies run, by <c>"&lt;game&gt;-&lt;kind&gt;"</c>.</param>
internal sealed record SeatStatus(string? BootId, string Name, int SeatsTotal, int Seated, int Queued, string? LobbyEndpoint,
    string? PrivacyVersion, bool PrivacyEnforced, IReadOnlyList<string>? Games, int? UdpPort, int? Protocol, IReadOnlyList<string> Features,
    IReadOnlyDictionary<string, int> Lobbies)
{
    /// <summary>(M1b) The server's recognition key (SERVER.md §3.1: padded base64 of 32 bytes); null from an older server.</summary>
    public string? HostKey { get; init; }

    /// <summary>The server plays <paramref name="game"/> (or does not say which games it plays).</summary>
    public bool Serves(string game) => Games is null || Games.Contains(game, StringComparer.Ordinal);

    public bool Has(string feature) => Features.Contains(feature, StringComparer.Ordinal);
}

/// <summary>A sign-in's answer. <paramref name="PrivacyAccepted"/> null: the server does not keep consent (the launcher's own setting decides).</summary>
/// <param name="PrivacyVersion">The server's current policy version.</param>
/// <param name="PrivacyEnforced">The server refuses seats, friends and reports until that version is accepted.</param>
internal sealed record Presence(string Token, bool? PrivacyAccepted, string? PrivacyVersion, bool PrivacyEnforced = false);

internal sealed record FriendList(long Cursor, IReadOnlyList<Friend> Friends, IReadOnlyList<FriendRequest> Incoming, IReadOnlyList<FriendRequest> Outgoing);

/// <summary>
/// A lobby seat (SEAT_API.md §15.4): what the hook needs to move the game in. <see cref="UdpKey"/> is a secret: never logged,
/// never shown, never in a view the window keeps (<see cref="ToString"/> leaves it out).
/// </summary>
internal sealed record LobbySeat(string LobbyId, string Game, LobbyKind Kind, string? Activity, string State, string GrantId, string UdpKey, string UdpEndpoint,
    string HostXuid, long? ExpiresAt, GameSessionRef? GameSession = null)
{
    public override string ToString() => $"LobbySeat {{ {LobbyId}, {Game}, {Kind}, {Activity}, {State} }}";
}

/// <summary>
/// The game's own session a private lobby made in the game is linked to (SEAT_API.md §15.4 <c>gameSession</c>, CR-S174), as the
/// game wrote it: what FM5's GameSessionReady needs to move an invitee in. Not a secret.
/// </summary>
internal sealed record GameSessionRef(string Scid, string TemplateName, string Name);

/// <summary>What <c>POST /seat/v1/lobbies/{id}/join</c> gave: a seat (200), or an ask the leader answers (202).</summary>
internal sealed record JoinOutcome(LobbySeat? Seat, JoinRequest? Request);

/// <summary>The invites inbox (SEAT_API.md §16.1), its times still the server's.</summary>
internal sealed record InviteInbox(long Cursor, IReadOnlyList<Invite> Incoming, IReadOnlyList<Invite> Sent, IReadOnlyList<JoinRequest> Requests, DateTimeOffset GeneratedAt);

internal enum Deleted
{
    Removed,

    /// <summary>The server has no such profile (another server's, or deleted elsewhere).</summary>
    Absent,
}

/// <summary>
/// The seat API client. Every failure becomes an <see cref="ApiException"/> whose kind says what
/// the caller does next (retry, sign in again, tell the player); cancellation by the caller stays an
/// <see cref="OperationCanceledException"/>.
/// </summary>
/// <param name="game">
/// The game being played (<see cref="Targets.GameKeys"/>), sent as <c>X-Fi-Game</c> on the game-scoped routes only (game
/// sessions, the lobby roster, lobbies, invites; SEAT_API.md §1). Null: no game is known, and a game-scoped call is refused
/// here, before anything is sent: the header is never made up.
/// </param>
internal sealed class SeatApi(HttpClient http, string baseUrl, string userAgent, string? game = null)
{
    private static readonly TimeSpan Timeout = TimeSpan.FromSeconds(10);

    /// <summary>A long-poll: the server holds it up to 25 s.</summary>
    private static readonly TimeSpan PollTimeout = TimeSpan.FromSeconds(40);

    public string Base { get; } = ClientConfig.ServerBase(baseUrl);

    private long _clockTicks = long.MinValue;

    /// <summary>The server's clock minus this PC's at the last answer that carried <c>serverTime</c> (session create, heartbeat, roster); null before one.</summary>
    public TimeSpan? ClockOffset => Interlocked.Read(ref _clockTicks) is var t && t != long.MinValue ? TimeSpan.FromTicks(t) : null;

    private void NoteClock(TimeSpan? offset)
    {
        if (offset is { } o)
        {
            Interlocked.Exchange(ref _clockTicks, o.Ticks);
        }
    }

    /// <summary>
    /// <c>serverTime</c> (SEAT_API.md §10.2, §5.3): RFC 3339 UTC with exactly six fraction digits, read to the microsecond
    /// (invariant culture). Anything else (absent, another shape) is null: a time the launcher cannot trust is none.
    /// </summary>
    internal static DateTimeOffset? ParseServerTime(JsonElement? e) => ParseInstant(e.At("serverTime").Str());

    /// <summary>A wire instant (RFC 3339 UTC, exactly six fraction digits); null for anything else.</summary>
    internal static DateTimeOffset? ParseInstant(string? text) =>
        text is { Length: 27 }
        && DateTimeOffset.TryParseExact(text, "yyyy-MM-dd'T'HH:mm:ss.ffffff'Z'", CultureInfo.InvariantCulture,
            DateTimeStyles.AssumeUniversal | DateTimeStyles.AdjustToUniversal, out var time)
            ? time
            : null;

    /// <summary>RFC 3339 UTC with six fraction digits, as the server writes <c>serverTime</c>.</summary>
    internal static string Rfc3339(DateTimeOffset time) =>
        time.UtcDateTime.ToString("yyyy-MM-dd'T'HH:mm:ss.ffffff'Z'", CultureInfo.InvariantCulture);

    /// <summary>The game of the game-scoped routes; null: none.</summary>
    public string? Game { get; } = game is { Length: > 0 } ? game : null;

    /// <summary>A request to the server: the one place that sets what every request carries (User-Agent; <c>X-Fi-Game</c> on game-scoped routes).</summary>
    private HttpRequestMessage NewRequest(HttpMethod method, string path, bool scoped)
    {
        var req = new HttpRequestMessage(method, Base + path);
        req.Headers.TryAddWithoutValidation("User-Agent", userAgent);
        if (scoped)
        {
            req.Headers.TryAddWithoutValidation(Targets.GameKeys.Header, Game ?? throw new ApiException(ApiError.Game, Strings.NoGameForServer) { Code = "GAME_REQUIRED" });
        }
        return req;
    }

    private async Task<(HttpStatusCode Status, JsonElement? Body, HttpResponseHeaders Headers)> SendAsync(
        HttpMethod method, string path, object? json, string? bearer, TimeSpan timeout, CancellationToken cancel, bool scoped = false)
    {
        using var req = NewRequest(method, path, scoped);
        if (bearer is not null)
        {
            req.Headers.Authorization = new AuthenticationHeaderValue("Bearer", bearer);
        }
        if (json is not null)
        {
            req.Content = new StringContent(JsonSerializer.Serialize(json), Encoding.UTF8, "application/json");
        }
        return await ExchangeAsync(http, req, timeout, cancel).ConfigureAwait(false);
    }

    /// <summary>Sends a request and reads its JSON answer, whatever its status; network trouble is an <see cref="ApiException"/>.</summary>
    internal static async Task<(HttpStatusCode Status, JsonElement? Body, HttpResponseHeaders Headers)> ExchangeAsync(
        HttpClient http, HttpRequestMessage req, TimeSpan timeout, CancellationToken cancel)
    {
        using var limit = CancellationTokenSource.CreateLinkedTokenSource(cancel);
        limit.CancelAfter(timeout);
        try
        {
            using var res = await http.SendAsync(req, HttpCompletionOption.ResponseContentRead, limit.Token).ConfigureAwait(false);
            var bytes = await res.Content.ReadAsByteArrayAsync(limit.Token).ConfigureAwait(false);
            return (res.StatusCode, Json.Parse(bytes), res.Headers);
        }
        catch (OperationCanceledException) when (!cancel.IsCancellationRequested)
        {
            throw ApiException.Transient(Strings.CannotReach(Strings.TimedOut));
        }
        catch (Exception e) when (e is HttpRequestException or IOException or InvalidOperationException or UriFormatException)
        {
            throw ApiException.Transient(Strings.CannotReach(e.InnerException?.Message ?? e.Message));
        }
    }

    private static bool Ok(HttpStatusCode s) => (int)s is >= 200 and < 300;

    private static bool ClientError(HttpStatusCode s) => (int)s is >= 400 and < 500;

    private static long? RetryAfter(HttpResponseHeaders headers) =>
        headers.TryGetValues("Retry-After", out var values) && long.TryParse(values.FirstOrDefault(), NumberStyles.None, CultureInfo.InvariantCulture, out var n) ? Math.Max(1, n) : null;

    /// <summary>
    /// What an answer that is not a success means (SEAT_API.md §12): one table for every route, so a code reads the same
    /// wherever it comes. The code itself travels in <see cref="ApiException.Code"/> for the callers that map it further
    /// (the lobby and invite notices).
    /// </summary>
    internal static ApiException Failure(HttpStatusCode status, JsonElement? body, HttpResponseHeaders? headers)
    {
        var code = body.At("error").At("code").Str() ?? "";
        var text = body.At("error").At("message").Str();
        var wait = headers is null ? null : RetryAfter(headers);
        ApiException e = code switch
        {
            "RATE_LIMITED" => ApiException.Limited(wait ?? 60),
            _ when status == HttpStatusCode.TooManyRequests => ApiException.Limited(wait ?? 60),
            "PRESENCE_NOT_FOUND" => ApiException.SignedOut(),
            "SESSION_NOT_FOUND" => ApiException.Gone(),
            "SESSION_LAPSED" => new ApiException(ApiError.Lapsed, Strings.SeatLapsed),
            "SESSION_QUEUED" => new ApiException(ApiError.Queued, Strings.QueuedWait),
            "PIN_WRONG" => ApiException.Refused(Strings.WrongPin),
            "PROFILE_NOT_FOUND" => ApiException.Refused(Strings.NotRegistered),
            "PRIVACY_REQUIRED" => ApiException.Refused(Strings.NoConsent), // the server holds no consent for the policy it has now
            "BANNED" => ApiException.Refused(Strings.Banned),
            "NAME_TAKEN" => ApiException.Busy(Strings.InUse),
            "QUEUE_FULL" => new ApiException(ApiError.Busy, Strings.QueueFull, wait ?? 30),
            "GAME_REQUIRED" => new ApiException(ApiError.Game, Strings.NoGameForServer),
            "GAME_INVALID" => new ApiException(ApiError.Game, Strings.GameUnknownToServer),
            "GAME_NOT_SERVED" => new ApiException(ApiError.Game, Strings.GameNotServed),
            "GAME_MISMATCH" => new ApiException(ApiError.Game, Strings.GameMismatch),
            "SESSION_REQUIRED" => ApiException.Refused(Strings.LoadGameForLobbies),
            "SHUTTING_DOWN" => new ApiException(ApiError.Transient, Strings.ServerRestarting, wait ?? 5),
            "SERVICE_UNAVAILABLE" => new ApiException(ApiError.Transient, Strings.ServerBusy, wait ?? 5),
            _ when ClientError(status) => ApiException.Refused(text ?? Strings.ServerError),
            _ => ApiException.Transient(text ?? Strings.ServerAnswered((int)status)),
        };
        return new ApiException(e.Kind, e.Message, e.Seconds) { Code = code.Length > 0 ? code : e.Code, Status = (int)status };
    }

    /// <summary>A coded answer: the JSON on success (null for 204), else the <see cref="Failure"/>.</summary>
    private async Task<(JsonElement? Body, HttpStatusCode Status)> CallAsync(HttpMethod method, string path, object? json, string? bearer, TimeSpan timeout,
        CancellationToken cancel, bool scoped = false)
    {
        var (status, v, headers) = await SendAsync(method, path, json, bearer, timeout, cancel, scoped).ConfigureAwait(false);
        if (Ok(status))
        {
            return (status == HttpStatusCode.NoContent ? null : v, status);
        }
        throw Failure(status, v, headers);
    }

    private async Task<JsonElement?> FriendlyAsync(HttpMethod method, string path, object? json, string? bearer, TimeSpan timeout, CancellationToken cancel,
        bool scoped = false) =>
        (await CallAsync(method, path, json, bearer, timeout, cancel, scoped).ConfigureAwait(false)).Body;

    // ---- status ---------------------------------------------------------------------------

    /// <summary>The server's public status.</summary>
    public async Task<SeatStatus> StatusAsync(CancellationToken cancel)
    {
        var (status, v, _) = await SendAsync(HttpMethod.Get, "/seat/v1/status", null, null, Timeout, cancel).ConfigureAwait(false);
        if (!Ok(status))
        {
            throw ApiException.Transient(Strings.ServerAnswered((int)status));
        }
        return ParseStatus(v) ?? throw ApiException.Transient(Strings.NotAForzaMPServer("no name, seatsTotal, seated and queued"));
    }

    internal static SeatStatus? ParseStatus(JsonElement? v)
    {
        if (v.At("name").Str() is not { } name || v.At("seatsTotal").Long() is not { } total || v.At("seated").Long() is not { } seated || v.At("queued").Long() is not { } queued)
        {
            return null;
        }
        var udp = Port(v.At("udpPort"));
        var lobbies = new Dictionary<string, int>(StringComparer.Ordinal);
        if (v.At("lobbies") is { ValueKind: JsonValueKind.Object } counts)
        {
            foreach (var p in counts.EnumerateObject())
            {
                if (((JsonElement?)p.Value).Long() is { } n)
                {
                    lobbies[p.Name] = (int)Math.Clamp(n, 0, int.MaxValue);
                }
            }
        }
        return new SeatStatus(v.At("bootId").Str(), name, (int)total, (int)seated, (int)queued, v.At("lobbyEndpoint").Str(),
            v.At("privacy").At("version").Str(), v.At("privacy").At("enforced").Bool() ?? false,
            v.At("games") is { ValueKind: JsonValueKind.Array } games ? Words(games) : null,
            udp, v.At("protocol").Long() is { } protocol ? (int)Math.Clamp(protocol, 0, int.MaxValue) : null,
            v.At("features") is { ValueKind: JsonValueKind.Array } features ? Words(features) : [],
            lobbies)
        {
            HostKey = HostKeyOf(v.At("hostKey")),
        };
    }

    /// <summary>
    /// A <c>hostKey</c> (SERVER.md §3.1): the standard padded base64 of 32 bytes (44 characters); null when absent or any
    /// other shape. Recognition only, never trust.
    /// </summary>
    internal static string? HostKeyOf(JsonElement? e)
    {
        if (e.Str() is not { Length: 44 } text || !text.EndsWith('='))
        {
            return null;
        }
        Span<byte> bytes = stackalloc byte[33];
        return Convert.TryFromBase64String(text, bytes, out var n) && n == 32 ? text : null;
    }

    private static int? Port(JsonElement? e) => e.Long() is { } n and > 0 and <= 65535 ? (int)n : null;

    private static string[] Words(JsonElement array) =>
        [.. array.EnumerateArray().Select(w => ((JsonElement?)w).Str()).OfType<string>().Where(w => w.Length is > 0 and <= 32).Distinct(StringComparer.Ordinal)];

    /// <summary><c>GET /ping</c> (204, empty, unlimited), for the latency measure. False: the server has none (time its status instead).</summary>
    public async Task<bool> PingAsync(TimeSpan timeout, CancellationToken cancel)
    {
        var (status, _, _) = await SendAsync(HttpMethod.Get, "/ping", null, null, timeout, cancel).ConfigureAwait(false);
        return status == HttpStatusCode.NoContent;
    }

    /// <summary>
    /// The status of a server the player is about to choose, telling apart what the status pill does
    /// not need to: nothing answered (<c>Answered</c> false: no network, a wrong address, a server
    /// in trouble), or something answered that is not a ForzaMP server (no <c>Status</c>).
    /// </summary>
    public async Task<(SeatStatus? Status, bool Answered, string? Why)> ProbeAsync(CancellationToken cancel)
    {
        HttpStatusCode status;
        JsonElement? v;
        try
        {
            (status, v, _) = await SendAsync(HttpMethod.Get, "/seat/v1/status", null, null, Timeout, cancel).ConfigureAwait(false);
        }
        catch (ApiException e)
        {
            return (null, false, e.Message);
        }
        if ((int)status >= 500)
        {
            return (null, false, Strings.ServerAnswered((int)status)); // a gateway without its server, or a server that is failing
        }
        return Ok(status) && ParseStatus(v) is { } parsed ? (parsed, true, null) : (null, true, Strings.ServerAnswered((int)status));
    }

    // ---- game sessions (SEAT_API.md §10) ----------------------------------------------------

    /// <summary>
    /// <c>POST /seat/v1/sessions</c>: a seat, or a place in the queue, for <see cref="Game"/>. With the right PIN this takes over a
    /// session the name already holds (a new key; the old one stops working).
    /// </summary>
    public async Task<GameSession> CreateSessionAsync(string name, string pin, CancellationToken cancel)
    {
        var (body, _) = await CallAsync(HttpMethod.Post, "/seat/v1/sessions", new { name, pin }, null, Timeout, cancel, scoped: true).ConfigureAwait(false);
        if (ParseSession(body, Game!) is not { SessionKey: { Length: > 0 } } session)
        {
            throw ApiException.Transient(Strings.BadAnswerWhy("not a game session"));
        }
        NoteClock(session.ClockOffset);
        return session;
    }

    /// <summary>The heartbeat (<c>GET /seat/v1/sessions/{id}</c>): the session as it is now, seated or queued.</summary>
    public async Task<GameSession> HeartbeatAsync(string sessionId, string key, CancellationToken cancel)
    {
        var (status, body, headers) = await SendAsync(HttpMethod.Get, $"/seat/v1/sessions/{Uri.EscapeDataString(sessionId)}", null, key, Timeout, cancel, scoped: true).ConfigureAwait(false);
        if (Ok(status))
        {
            var session = ParseSession(body, Game!) ?? throw ApiException.Transient(Strings.BadAnswerWhy("not a game session"));
            NoteClock(session.ClockOffset);
            return session;
        }
        // 401 or 404 without a code of its own: the key is gone for good, as SESSION_NOT_FOUND says.
        if (status is HttpStatusCode.NotFound or HttpStatusCode.Unauthorized && (body.At("error").At("code").Str() ?? "") is "" or "SESSION_NOT_FOUND")
        {
            throw ApiException.Gone();
        }
        throw Failure(status, body, headers);
    }

    /// <summary>Ends the session. Best effort: an unheard session gives its seat up by itself.</summary>
    public async Task EndSessionAsync(string sessionId, string key)
    {
        try
        {
            await SendAsync(HttpMethod.Delete, $"/seat/v1/sessions/{Uri.EscapeDataString(sessionId)}", null, key, Timeout, CancellationToken.None, scoped: true).ConfigureAwait(false);
        }
        catch (ApiException)
        {
            // unreachable: the seat goes by itself
        }
    }

    /// <summary>
    /// <c>PUT /seat/v1/sessions/{id}/activity {mode}</c> (§10.6, CR-S173): what the player's game is doing, for the friends lists. 204;
    /// the same mode again is a no-op at the server. It spends the session's <c>poll</c> bucket (shared with the heartbeat) and counts
    /// as heard. A change under 2 s after the last one: 429 <c>RATE_LIMITED</c> with <c>Retry-After</c> (<see cref="ApiError.Limited"/>,
    /// its seconds); an unknown mode: 400 <c>REQUEST_INVALID</c>; the key gone: <see cref="ApiError.Gone"/>.
    /// </summary>
    public async Task ActivityAsync(string sessionId, string key, string mode, CancellationToken cancel)
    {
        var (status, body, headers) = await SendAsync(HttpMethod.Put, $"/seat/v1/sessions/{Uri.EscapeDataString(sessionId)}/activity", new { mode }, key, Timeout, cancel,
            scoped: true).ConfigureAwait(false);
        if (Ok(status))
        {
            return;
        }
        // a bare 404 (no code) is a server without the route (before CR-S173): a refusal (Status 404, no Code), never the session gone
        throw Failure(status, body, headers);
    }

    /// <summary>A <c>GameSession</c> (§10.2); null when it is not that shape. A missing <c>game</c> is the one asked for.</summary>
    internal static GameSession? ParseSession(JsonElement? v, string game, DateTimeOffset? now = null)
    {
        if (v.At("bootId").Str() is not { } boot || v.At("sessionId").Str() is not { Length: > 0 } sid || v.At("name").Str() is not { } name
            || v.At("state").Str() is not ("seated" or "queued") || v.At("seatsTotal").Long() is not { } total || v.At("seatsFree").Long() is not { } free
            || v.At("nextPollMs").Long() is not { } poll)
        {
            return null;
        }
        static string? Text(JsonElement? e) => e.Str() is { Length: > 0 and <= 256 } s ? s : null;
        var serverTime = ParseServerTime(v);
        return new GameSession(boot, sid, name, Text(v.At("game")) ?? game, v.At("state").Str()!, (int?)v.At("position").Long(), (int)Math.Clamp(total, 0, int.MaxValue),
            (int)Math.Clamp(free, 0, int.MaxValue), (int)Math.Clamp(v.At("queued").Long() ?? 0, 0, int.MaxValue), poll, Text(v.At("sessionKey")), Text(v.At("gameBase")),
            Text(v.At("udpEndpoint")), Text(v.At("xuid")) ?? (v.At("xuid").Long() is { } x ? x.ToString(CultureInfo.InvariantCulture) : null), Text(v.At("profileId")),
            serverTime, serverTime - (now ?? DateTimeOffset.UtcNow));
    }

    // ---- profiles -------------------------------------------------------------------------

    /// <summary>Is <paramref name="name"/> registered (or reserved)?</summary>
    public async Task<(bool Registered, bool Reserved)> ProfileAsync(string name, CancellationToken cancel)
    {
        var (_, v, _) = await SendAsync(HttpMethod.Get, $"/seat/v1/profiles/{Uri.EscapeDataString(name)}", null, null, Timeout, cancel).ConfigureAwait(false);
        if (v is null)
        {
            throw ApiException.Transient(Strings.BadAnswer);
        }
        return (v.At("registered").Bool() ?? false, v.At("reserved").Bool() ?? false);
    }

    /// <summary>
    /// Deletes the profile (needs its PIN); the name becomes free. A profile the server does not
    /// have is as good as deleted; a wrong PIN and server trouble are errors.
    /// </summary>
    public async Task<Deleted> DeleteProfileAsync(string name, string pin, CancellationToken cancel)
    {
        var (status, v, headers) = await SendAsync(HttpMethod.Delete, $"/seat/v1/profiles/{Uri.EscapeDataString(name)}", new { pin }, null, Timeout, cancel).ConfigureAwait(false);
        if (Ok(status))
        {
            return Deleted.Removed;
        }
        return (v.At("error").At("code").Str() ?? "") switch
        {
            "PROFILE_NOT_FOUND" => Deleted.Absent,
            "" when status == HttpStatusCode.NotFound => Deleted.Absent,
            _ => throw Failure(status, v, headers),
        };
    }

    /// <summary>Registers <paramref name="name"/>; returns its PIN.</summary>
    public Task<string> RegisterAsync(string name, CancellationToken cancel) => RegisterWithAsync(name, null, cancel);

    /// <summary>
    /// Registers <paramref name="name"/> again with the PIN this launcher already has (the name was
    /// deleted or reset on the server, or was never on it). Returns the PIN the server registered.
    /// </summary>
    public Task<string> RestoreAsync(string name, string pin, CancellationToken cancel) => RegisterWithAsync(name, pin, cancel);

    private async Task<string> RegisterWithAsync(string name, string? pin, CancellationToken cancel)
    {
        object body = pin is null ? new { name } : new { name, pin };
        var (status, v, headers) = await SendAsync(HttpMethod.Post, "/seat/v1/profiles", body, null, Timeout, cancel).ConfigureAwait(false);
        if (Ok(status) && v.At("pin").Str() is { } got)
        {
            return got;
        }
        // A reserved gamertag is also someone's (the admin registered it for them): ask for its
        // PIN the same way. A reserved one never registered fails at sign-in.
        if (v.At("error").At("code").Str() is "NAME_REGISTERED" or "NAME_RESERVED")
        {
            throw ApiException.Taken();
        }
        throw Ok(status) ? ApiException.Transient(Strings.BadAnswer) : Failure(status, v, headers);
    }

    // ---- launcher presence and friends (no seat) ------------------------------------------

    /// <summary>
    /// Signs the launcher in (no seat): the presence token, and what the server holds of the
    /// player's consent (<c>privacyAccepted</c>, <c>privacyVersion</c>).
    /// </summary>
    public async Task<Presence> PresenceAsync(string name, string pin, CancellationToken cancel)
    {
        var v = await FriendlyAsync(HttpMethod.Post, "/seat/v1/presence", new { name, pin }, null, Timeout, cancel).ConfigureAwait(false);
        return new Presence(v.At("token").Str() ?? throw ApiException.Transient(Strings.BadAnswer), v.At("privacyAccepted").Bool(), v.At("privacyVersion").Str(),
            v.At("privacyEnforced").Bool() ?? false);
    }

    /// <summary>The largest privacy policy the launcher reads.</summary>
    public const int MaxPrivacyBytes = 256 * 1024;

    /// <summary>
    /// The server's own privacy policy (<c>GET /privacy</c>, Markdown, no sign-in), or null when the
    /// server has none to give (older than it, or anything that is not Markdown text): the caller
    /// then shows the project's policy link. Network trouble is an <see cref="ApiException"/>.
    /// </summary>
    public async Task<(string Markdown, string Version)?> PrivacyTextAsync(CancellationToken cancel)
    {
        using var req = NewRequest(HttpMethod.Get, "/privacy", scoped: false);
        req.Headers.TryAddWithoutValidation("Accept", "text/markdown");
        using var limit = CancellationTokenSource.CreateLinkedTokenSource(cancel);
        limit.CancelAfter(Timeout);
        try
        {
            using var res = await http.SendAsync(req, HttpCompletionOption.ResponseHeadersRead, limit.Token).ConfigureAwait(false);
            var type = res.Content.Headers.ContentType?.MediaType ?? "";
            if (!Ok(res.StatusCode) || !(type.Equals("text/markdown", StringComparison.OrdinalIgnoreCase) || type.Equals("text/plain", StringComparison.OrdinalIgnoreCase))
                || res.Content.Headers.ContentLength is > MaxPrivacyBytes)
            {
                return null;
            }
            await using var body = await res.Content.ReadAsStreamAsync(limit.Token).ConfigureAwait(false);
            var bytes = new byte[MaxPrivacyBytes + 1];
            var read = 0;
            for (int n; read < bytes.Length && (n = await body.ReadAsync(bytes.AsMemory(read), limit.Token).ConfigureAwait(false)) > 0;)
            {
                read += n;
            }
            if (read is 0 or > MaxPrivacyBytes)
            {
                return null;
            }
            // The version is the ETag (quoted, as HTTP wants): the lower-case hex SHA-256 of these bytes, which is what
            // stands in when a proxy dropped the header.
            var tag = res.Headers.ETag?.Tag.Trim('"') ?? "";
            var version = tag.Length == 64 && tag.All(char.IsAsciiHexDigitLower)
                ? tag
                : Convert.ToHexStringLower(System.Security.Cryptography.SHA256.HashData(bytes.AsSpan(0, read)));
            return (new UTF8Encoding(false).GetString(bytes, 0, read), version);
        }
        catch (OperationCanceledException) when (!cancel.IsCancellationRequested)
        {
            throw ApiException.Transient(Strings.CannotReach(Strings.TimedOut));
        }
        catch (Exception e) when (e is HttpRequestException or IOException or InvalidOperationException or UriFormatException)
        {
            throw ApiException.Transient(Strings.CannotReach(e.InnerException?.Message ?? e.Message));
        }
    }

    /// <summary>
    /// Stores the player's consent on the server (<c>PUT /seat/v1/privacy</c>): accepted, with the
    /// version (sha256) of the policy the launcher showed, or withdrawn. False: the server has no
    /// such route, so the launcher's own setting is all there is.
    /// </summary>
    public async Task<bool> PrivacyPutAsync(string token, bool accepted, string? version, CancellationToken cancel)
    {
        object body = accepted ? new { accepted, version = version ?? "" } : new { accepted };
        var (status, v, headers) = await SendAsync(HttpMethod.Put, "/seat/v1/privacy", body, token, Timeout, cancel).ConfigureAwait(false);
        if (Ok(status))
        {
            return true;
        }
        var code = v.At("error").At("code").Str() ?? "";
        if (status is HttpStatusCode.NotFound or HttpStatusCode.MethodNotAllowed && code.Length == 0)
        {
            return false;
        }
        throw code == "PRIVACY_VERSION" ? new ApiException(ApiError.Refused, Strings.PrivacyChanged) { Code = code } : Failure(status, v, headers); // the policy changed since it was shown: read it again
    }

    /// <summary>The launcher quits: friends see it offline at once. Best effort, short.</summary>
    public async Task PresenceEndAsync(string token)
    {
        try
        {
            await SendAsync(HttpMethod.Delete, "/seat/v1/presence", null, token, TimeSpan.FromSeconds(3), CancellationToken.None).ConfigureAwait(false);
        }
        catch (ApiException)
        {
            // the server forgets us after its own timeout
        }
    }

    internal static string Since(string path, long? since) => since is { } c ? $"{path}?since={c.ToString(CultureInfo.InvariantCulture)}" : path;

    private static DateTimeOffset Time(JsonElement? e) => DateTimeOffset.FromUnixTimeSeconds(Math.Clamp(e.Long() ?? 0, 0, 253_402_300_799));

    /// <summary>
    /// Friends and requests. With <paramref name="since"/> (the last cursor) the server waits up to 25 s for a change. <c>X-Fi-Game</c>
    /// is optional here (SEAT_API.md §5.1, CR-S176): sent when this API has a game, and then each friend carries their XUID for it.
    /// </summary>
    public async Task<FriendList> FriendsAsync(string token, long? since, CancellationToken cancel)
    {
        return ParseFriends(await FriendlyAsync(HttpMethod.Get, Since("/seat/v1/friends", since), null, token, PollTimeout, cancel, scoped: Game is not null).ConfigureAwait(false));
    }

    internal static FriendList ParseFriends(JsonElement? v)
    {
        if (v.At("cursor").Long() is not { } cursor || v.At("friends") is not { ValueKind: JsonValueKind.Array } friends
            || v.At("incoming") is not { ValueKind: JsonValueKind.Array } incoming || v.At("outgoing") is not { ValueKind: JsonValueKind.Array } outgoing)
        {
            throw ApiException.Transient(Strings.BadAnswerWhy("not a friends list"));
        }
        static FriendRequest Request(JsonElement r) => new(((JsonElement?)r).At("name").Str() ?? "", Time(((JsonElement?)r).At("since")));
        return new FriendList(
            cursor,
            [.. friends.EnumerateArray().Select(f => ParseFriend(f))],
            [.. incoming.EnumerateArray().Select(Request)],
            [.. outgoing.EnumerateArray().Select(Request)]);
    }

    internal static LobbyKind? Kind(JsonElement? e) => e.Str() switch
    {
        "open" => LobbyKind.Open,
        "private" => LobbyKind.Private,
        _ => null,
    };

    /// <summary>
    /// A friend's <c>lobby: {lobbyId, kind, activity, joinable}</c> (SEAT_API.md §5.1), only where the server reveals it.
    /// Tolerant: an unknown kind or activity is still the lobby; only a lobby that cannot be joined in a way this launcher
    /// knows (no id, an unknown <c>joinable</c>) is none.
    /// </summary>
    internal static FriendLobby? ParseFriendLobby(JsonElement? l)
    {
        if (l.At("lobbyId").Str() is not { Length: > 0 } id)
        {
            return null;
        }
        FriendJoinable? joinable = l.At("joinable").Str() switch
        {
            "request" => FriendJoinable.Request,
            "open" => FriendJoinable.Open,
            _ => null,
        };
        if (joinable is not { } j)
        {
            return null;
        }
        // An ask goes to a private lobby's leader, a join into an open one: what joinable says, whatever kind came with it.
        var kind = Kind(l.At("kind")) ?? (j == FriendJoinable.Request ? LobbyKind.Private : LobbyKind.Open);
        return new FriendLobby(id, kind, j) { Activity = l.At("activity").Str(), Game = GameId(l.At("game")) };
    }

    /// <summary>A friends-list entry (§5.1): name, state, the lobby ref where shown, what a playing friend does (CR-S173).</summary>
    internal static Friend ParseFriend(JsonElement? f) =>
        new(f.At("name").Str() ?? "", f.At("state").Str() switch
        {
            "playing" => FriendState.Playing,
            "online" => FriendState.Online,
            _ => FriendState.Offline,
        }, ParseFriendLobby(f.At("lobby")))
        {
            Playing = f.At("state").Str() == "playing" ? ParsePlaying(f.At("playing")) : null,
            Xuid = XuidOf(f.At("xuid")),
        };

    /// <summary>
    /// A player's <c>xuid</c> (CR-S176, SEAT_API.md §5.1 and §5.3): a decimal string of 1..20 digits (a JSON number is read the same
    /// way); null when absent or anything else.
    /// </summary>
    internal static string? XuidOf(JsonElement? e)
    {
        var text = e.Str() ?? (e.Long() is { } n and >= 0 ? n.ToString(CultureInfo.InvariantCulture) : null);
        return text is { Length: > 0 and <= 20 } && text.All(char.IsAsciiDigit) && ulong.TryParse(text, NumberStyles.None, CultureInfo.InvariantCulture, out _) ? text : null;
    }

    /// <summary>
    /// <c>playing: {game, mode?, since}</c> (§5.1, CR-S173): null without a game id; a mode outside <c>PLAYING_MODES</c> is read as
    /// none (it is never shown), a <c>since</c> that is not the wire instant as unknown.
    /// </summary>
    internal static FriendPlaying? ParsePlaying(JsonElement? p) =>
        GameId(p.At("game")) is { } game
            ? new FriendPlaying(game, PlayingModes.Known(p.At("mode").Str()), ParseInstant(p.At("since").Str()))
            : null;

    /// <summary>An <c>X-Fi-Game</c> id as the server writes it (1-16 of <c>a-z 0-9</c>); null otherwise.</summary>
    private static string? GameId(JsonElement? e) =>
        e.Str() is { Length: > 0 and <= 16 } id && id.All(c => c is >= 'a' and <= 'z' or >= '0' and <= '9') ? id : null;

    /// <summary>
    /// The lobby the player is in (<c>GET /seat/v1/lobby</c>, SEAT_API.md §5.3). With <paramref name="since"/> (the last cursor)
    /// the server waits up to 25 s for a change. Not in a lobby: <see cref="LobbyView.None"/> (with <c>ended</c> when the seat just
    /// ended). The player's own <see cref="LobbySeat"/> comes apart from the view: it is the hook's, and secret.
    /// </summary>
    public async Task<(long Cursor, LobbyView View, LobbySeat? Seat)> RosterAsync(string token, long? since, CancellationToken cancel)
    {
        var v = await FriendlyAsync(HttpMethod.Get, Since("/seat/v1/lobby", since), null, token, PollTimeout, cancel, scoped: true).ConfigureAwait(false);
        if (v.At("cursor").Long() is not { } cursor)
        {
            throw ApiException.Transient(Strings.BadAnswerWhy("not a lobby roster"));
        }
        NoteClock(ParseServerTime(v) is { } serverTime ? serverTime - DateTimeOffset.UtcNow : null);
        var e = v.At("ended");
        var ended = e.At("lobbyId").Str() is { Length: > 0 } endedId ? new LobbyEnded(endedId, e.At("reason").Str() ?? "", Time(e.At("at"))) { By = e.At("by").Str() } : null;
        if (v.At("inLobby").Bool() is not true)
        {
            return (cursor, ended is null ? LobbyView.None : LobbyView.None with { Ended = ended }, null);
        }
        var players = new List<LobbyPlayer>();
        if (v.At("players") is { ValueKind: JsonValueKind.Array } list)
        {
            foreach (var p in list.EnumerateArray())
            {
                var pe = (JsonElement?)p;
                if (pe.At("gamertag").Str() is not { Length: > 0 } tag)
                {
                    continue;
                }
                var state = pe.At("friendState").Str() switch
                {
                    "friend" => LobbyFriendState.Friend,
                    "requestSent" => LobbyFriendState.RequestSent,
                    "wantsToBeFriend" => LobbyFriendState.WantsToBeFriend,
                    _ => LobbyFriendState.None,
                };
                players.Add(new LobbyPlayer(tag, pe.At("isYou").Bool() ?? false, state) { Xuid = XuidOf(pe.At("xuid")) });
            }
        }
        var name = v.At("name").Str();
        var view = new LobbyView(true, v.At("lobbyId").Str(), string.IsNullOrEmpty(name) ? null : name, Kind(v.At("kind")),
            v.At("capacity").Long() is { } cap ? (int)Math.Clamp(cap, 0, int.MaxValue) : null, players)
        {
            Activity = v.At("activity").Str(),
            Leader = v.At("leader").Str() is { Length: > 0 } leader ? leader : null,
            Ended = ended,
            WhoCanJoin = v.At("whoCanJoin").Str() is { Length: > 0 } who ? who : null,
            Pin = v.At("pin").Str() is { } pin && LobbyPin.Valid(pin) ? pin : null,
        };
        return (cursor, view, ParseSeat(v.At("seat")));
    }

    /// <summary>A <c>LobbySeat</c> (§15.4); null when absent or not that shape. Its fields are opaque: only their presence is checked.</summary>
    internal static LobbySeat? ParseSeat(JsonElement? s)
    {
        if (s.At("lobbyId").Str() is not { Length: > 0 } lobby || s.At("grantId").Str() is not { Length: > 0 } grant || s.At("udpKey").Str() is not { Length: > 0 } key
            || s.At("udpEndpoint").Str() is not { Length: > 0 } endpoint)
        {
            return null;
        }
        var host = s.At("hostXuid").Str() ?? (s.At("hostXuid").Long() is { } x ? x.ToString(CultureInfo.InvariantCulture) : null);
        if (host is not { Length: > 0 })
        {
            return null;
        }
        return new LobbySeat(lobby, s.At("game").Str() ?? "", Kind(s.At("kind")) ?? LobbyKind.Open, s.At("activity").Str(), s.At("state").Str() ?? "reserved",
            grant, key, endpoint, host, s.At("expiresAt").Long(), ParseGameSession(s.At("gameSession")));
    }

    /// <summary>A seat's <c>gameSession</c> {scid, templateName, name}; null when absent or not that shape.</summary>
    internal static GameSessionRef? ParseGameSession(JsonElement? g) =>
        g.At("scid").Str() is { Length: > 0 } scid && g.At("templateName").Str() is { Length: > 0 } template && g.At("name").Str() is { Length: > 0 } name
            ? new GameSessionRef(scid, template, name)
            : null;

    // ---- lobbies (SEAT_API.md §15): presence bearer, X-Fi-Game, a seated game session ------------

    internal static LobbyEntry? ParseEntry(JsonElement? e)
    {
        if (e.At("lobbyId").Str() is not { Length: > 0 } id)
        {
            return null;
        }
        return new LobbyEntry(id, e.At("game").Str() ?? "", Kind(e.At("kind")) ?? LobbyKind.Open, e.At("activity").Str(), e.At("name").Str(), e.At("leader").Str(),
            (int)Math.Clamp(e.At("players").Long() ?? 0, 0, 1000), (int)Math.Clamp(e.At("capacity").Long() ?? 0, 0, 1000), e.At("inProgress").Bool() ?? false,
            e.At("whoCanJoin").Str());
    }

    /// <summary>
    /// <c>POST /seat/v1/lobbies/{id}/join</c>: an open lobby (or a private one with an invite or an allowed ask) seats the
    /// player (200); otherwise a private lobby takes an ask its leader answers (202).
    /// </summary>
    public async Task<JoinOutcome> JoinLobbyAsync(string token, string lobbyId, CancellationToken cancel)
    {
        var (v, status) = await CallAsync(HttpMethod.Post, $"/seat/v1/lobbies/{Uri.EscapeDataString(lobbyId)}/join", null, token, Timeout, cancel, scoped: true).ConfigureAwait(false);
        if (status == HttpStatusCode.Accepted)
        {
            return ParseRequest(v.At("request")) is { } request ? new JoinOutcome(null, request) : throw ApiException.Transient(Strings.BadAnswerWhy("not a join request"));
        }
        return ParseSeat(v.At("seat")) is { } seat ? new JoinOutcome(seat, null) : throw ApiException.Transient(Strings.BadAnswerWhy("not a lobby seat"));
    }

    /// <summary><c>POST /seat/v1/lobby/pin</c>: the private lobby of that PIN seats the player, with no ask.</summary>
    public async Task<LobbySeat> JoinByPinAsync(string token, string pin, CancellationToken cancel)
    {
        var v = await FriendlyAsync(HttpMethod.Post, "/seat/v1/lobby/pin", new { pin }, token, Timeout, cancel, scoped: true).ConfigureAwait(false);
        return ParseSeat(v.At("seat")) ?? throw ApiException.Transient(Strings.BadAnswerWhy("not a lobby seat"));
    }

    /// <summary><c>PATCH /seat/v1/lobby</c> (the leader): the lobby's name and who can join; what is null stays.</summary>
    public async Task<LobbyEntry> PatchLobbyAsync(string token, string? name, string? whoCanJoin, CancellationToken cancel)
    {
        var body = new Dictionary<string, object>();
        if (name is not null)
        {
            body["name"] = name;
        }
        if (whoCanJoin is not null)
        {
            body["whoCanJoin"] = whoCanJoin;
        }
        var v = await FriendlyAsync(HttpMethod.Patch, "/seat/v1/lobby", body, token, Timeout, cancel, scoped: true).ConfigureAwait(false);
        return ParseEntry(v.At("lobby")) ?? throw ApiException.Transient(Strings.BadAnswerWhy("not a lobby"));
    }

    /// <summary><c>DELETE /seat/v1/lobby</c>: leaves the lobby (idempotent).</summary>
    public Task LeaveLobbyAsync(string token, CancellationToken cancel) =>
        FriendlyAsync(HttpMethod.Delete, "/seat/v1/lobby", null, token, Timeout, cancel, scoped: true);

    /// <summary><c>DELETE /seat/v1/lobby/players/{gamertag}</c>: the leader's kick.</summary>
    public Task KickAsync(string token, string gamertag, CancellationToken cancel) =>
        FriendlyAsync(HttpMethod.Delete, $"/seat/v1/lobby/players/{Uri.EscapeDataString(gamertag)}", null, token, Timeout, cancel, scoped: true);

    /// <summary><c>POST /seat/v1/lobby/requests/{id} {allow}</c>: the leader lets an asker in, or not.</summary>
    public Task AnswerRequestAsync(string token, string requestId, bool allow, CancellationToken cancel) =>
        FriendlyAsync(HttpMethod.Post, $"/seat/v1/lobby/requests/{Uri.EscapeDataString(requestId)}", new { allow }, token, Timeout, cancel, scoped: true);

    // ---- invites (SEAT_API.md §16) ----------------------------------------------------------

    internal static JoinRequest? ParseRequest(JsonElement? r) =>
        r.At("requestId").Str() is { Length: > 0 } id && r.At("from").Str() is { Length: > 0 } from
            ? new JoinRequest(id, from, Time(r.At("expiresAt"))) { GeneratedAt = Time(r.At("generatedAt")) }
            : null;

    internal static Invite? ParseInvite(JsonElement? i)
    {
        if (i.At("inviteId").Str() is not { Length: > 0 } id || i.At("from").Str() is not { } from)
        {
            return null;
        }
        var activity = Kind(i.At("lobbyKind")) == LobbyKind.Private ? InviteActivity.PrivateLobby : i.At("activity").Str() switch
        {
            "freeroam" => InviteActivity.FreeRoam,
            "carmeet" => InviteActivity.CarMeet,
            "roadtrip" => InviteActivity.RoadTrip,
            "race" => InviteActivity.Race,
            _ => InviteActivity.PrivateLobby,
        };
        return new Invite(id, from, activity, i.At("lobbyId").Str(), Time(i.At("expiresAt")), Time(i.At("generatedAt")))
        {
            To = i.At("to").Str() ?? "",
            Allowed = i.At("kind").Str() == "allowed",
        };
    }

    /// <summary>
    /// <c>GET /seat/v1/invites</c>: the invites to the player, the player's own pending ones and the asks into the lobby the
    /// player leads. With <paramref name="since"/> (the last cursor) the server waits up to 25 s for a change.
    /// </summary>
    public async Task<InviteInbox> InvitesAsync(string token, long? since, CancellationToken cancel)
    {
        var v = await FriendlyAsync(HttpMethod.Get, Since("/seat/v1/invites", since), null, token, PollTimeout, cancel, scoped: true).ConfigureAwait(false);
        if (v.At("cursor").Long() is not { } cursor)
        {
            throw ApiException.Transient(Strings.BadAnswerWhy("not an invites inbox"));
        }
        static IEnumerable<JsonElement> Items(JsonElement? list) => list is { ValueKind: JsonValueKind.Array } a ? a.EnumerateArray() : [];
        return new InviteInbox(
            cursor,
            [.. Items(v.At("incoming")).Select(i => ParseInvite(i)).OfType<Invite>()],
            [.. Items(v.At("sent")).Select(i => ParseInvite(i)).OfType<Invite>()],
            [.. Items(v.At("requests")).Select(r => ParseRequest(r)).OfType<JoinRequest>().Take(InvitesView.MaxRequests)],
            Time(v.At("generatedAt")));
    }

    /// <summary><c>POST /seat/v1/invites {name}</c>: an invite into the player's lobby (201, or 200 with the one already pending).</summary>
    public async Task<Invite> SendInviteAsync(string token, string name, CancellationToken cancel)
    {
        var v = await FriendlyAsync(HttpMethod.Post, "/seat/v1/invites", new { name }, token, Timeout, cancel, scoped: true).ConfigureAwait(false);
        return ParseInvite(v.At("invite")) ?? throw ApiException.Transient(Strings.BadAnswerWhy("not an invite"));
    }

    /// <summary><c>POST /seat/v1/invites/{id}/accept</c>: a seat in the invite's lobby.</summary>
    public async Task<LobbySeat> AcceptInviteAsync(string token, string inviteId, CancellationToken cancel)
    {
        var v = await FriendlyAsync(HttpMethod.Post, $"/seat/v1/invites/{Uri.EscapeDataString(inviteId)}/accept", null, token, Timeout, cancel, scoped: true).ConfigureAwait(false);
        return ParseSeat(v.At("seat")) ?? throw ApiException.Transient(Strings.BadAnswerWhy("not a lobby seat"));
    }

    /// <summary><c>POST /seat/v1/invites/{id}/decline</c> (idempotent).</summary>
    public Task DeclineInviteAsync(string token, string inviteId, CancellationToken cancel) =>
        FriendlyAsync(HttpMethod.Post, $"/seat/v1/invites/{Uri.EscapeDataString(inviteId)}/decline", null, token, Timeout, cancel, scoped: true);

    // ---- friends' actions, reports ----------------------------------------------------------

    /// <summary>Asks <paramref name="name"/> to be friends; "pending" or "accepted" (they had asked).</summary>
    public async Task<(string Name, string State)> FriendRequestAsync(string token, string name, CancellationToken cancel)
    {
        var v = await FriendlyAsync(HttpMethod.Post, "/seat/v1/friends", new { name }, token, Timeout, cancel).ConfigureAwait(false);
        return (v.At("name").Str() ?? name, v.At("state").Str() ?? "pending");
    }

    public Task FriendAcceptAsync(string token, string name, CancellationToken cancel) =>
        FriendlyAsync(HttpMethod.Post, $"/seat/v1/friends/{Uri.EscapeDataString(name)}/accept", null, token, Timeout, cancel);

    /// <summary>Reject, cancel or unfriend.</summary>
    public Task FriendRemoveAsync(string token, string name, CancellationToken cancel) =>
        FriendlyAsync(HttpMethod.Delete, $"/seat/v1/friends/{Uri.EscapeDataString(name)}", null, token, Timeout, cancel);

    /// <summary>This profile's report waiting for review, if any.</summary>
    public async Task<OpenReport?> ReportAsync(string token, CancellationToken cancel) =>
        ParseReport(await FriendlyAsync(HttpMethod.Get, "/seat/v1/reports", null, token, Timeout, cancel).ConfigureAwait(false), required: false);

    /// <summary>Reports <paramref name="name"/> (one report waiting at a time).</summary>
    public async Task<OpenReport> ReportFileAsync(string token, string name, string reason, string details, CancellationToken cancel) =>
        ParseReport(await FriendlyAsync(HttpMethod.Post, "/seat/v1/reports", new { name, reason, details }, token, Timeout, cancel).ConfigureAwait(false), required: true)!;

    /// <summary>Takes back the report waiting for review.</summary>
    public Task ReportWithdrawAsync(string token, CancellationToken cancel) =>
        FriendlyAsync(HttpMethod.Delete, "/seat/v1/reports", null, token, Timeout, cancel);

    private static OpenReport? ParseReport(JsonElement? v, bool required)
    {
        var r = v.At("report");
        if (r is null or { ValueKind: JsonValueKind.Null })
        {
            return required ? throw ApiException.Transient(Strings.BadAnswerWhy("no report")) : null;
        }
        if (r.At("reported").Str() is not { } reported || r.At("reason").Str() is not { } reason || r.At("created").Long() is not { } created)
        {
            throw ApiException.Transient(Strings.BadAnswerWhy("not a report"));
        }
        var details = r.At("details").Str();
        return new OpenReport(reported, reason, string.IsNullOrEmpty(details) ? null : details, DateTimeOffset.FromUnixTimeSeconds(Math.Clamp(created, 0, 253_402_300_799)));
    }
}

/// <summary>Reading JSON whose shape is not trusted: every step answers null instead of throwing.</summary>
internal static class Json
{
    public static JsonElement? Parse(ReadOnlySpan<byte> utf8)
    {
        if (utf8.IsEmpty)
        {
            return null;
        }
        try
        {
            var reader = new Utf8JsonReader(utf8);
            return JsonElement.ParseValue(ref reader);
        }
        catch (JsonException)
        {
            return null;
        }
    }

    public static JsonElement? Parse(string text) => Parse(Encoding.UTF8.GetBytes(text));

    public static JsonElement? At(this JsonElement? e, string key) =>
        e is { ValueKind: JsonValueKind.Object } o && o.TryGetProperty(key, out var v) ? v : null;

    public static string? Str(this JsonElement? e) => e is { ValueKind: JsonValueKind.String } s ? s.GetString() : null;

    public static bool? Bool(this JsonElement? e) => e switch
    {
        { ValueKind: JsonValueKind.True } => true,
        { ValueKind: JsonValueKind.False } => false,
        _ => null,
    };

    public static long? Long(this JsonElement? e) => e is { ValueKind: JsonValueKind.Number } n && n.TryGetInt64(out var v) ? v : null;
}
