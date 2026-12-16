// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-or-later; see LICENSE.
using System.Net;
using System.Net.Http.Headers;
using System.Text;
using System.Text.Json;
using ForzaMP.Core.Net;

namespace ForzaMP.Core.Identity;

/// <summary>A "Sign in with Discord" that began: the code to show, the page to open, and how to ask how far it is.</summary>
internal sealed record SignInStart(string Code, Uri Url, string PollToken, TimeSpan Lifetime, TimeSpan Interval)
{
    public override string ToString() => "SignInStart"; // the poll token is as good as the sign-in
}

/// <summary>How far a sign-in is.</summary>
internal abstract record SignInStep
{
    /// <summary>The browser has not come back from Discord.</summary>
    public sealed record Waiting : SignInStep;

    /// <summary>The browser shows the confirmation page.</summary>
    public sealed record Confirming : SignInStep;

    /// <summary>This Discord account has no gamertag yet: the player picks one.</summary>
    public sealed record Choose(string Suggested, string DiscordName) : SignInStep;

    /// <param name="Secret">What signs this device in; null for a link (the gamertag keeps what it has).</param>
    public sealed record Done(string Name, string? Secret) : SignInStep
    {
        public override string ToString() => $"Done {{ {Name} }}";
    }

    public sealed record Failed(ApiException Why) : SignInStep;
}

/// <summary>A token that lets the player in on one server.</summary>
/// <param name="RenewAfter">A server that still has the player asks for a newer one by then: 60 % of its life.</param>
internal sealed record IdentityToken(string Value, TimeSpan RenewAfter)
{
    public override string ToString() => "IdentityToken";
}

/// <summary>
/// The network's Identity Provider: the one place that keeps gamertags, friends and consent. The launcher signs in here
/// and nowhere else; a game server only ever gets a token made for it. Failures are <see cref="ApiException"/>, with
/// the server's code.
/// </summary>
internal sealed class IdentityApi(HttpClient http, string provider, string userAgent)
{
    public const string Official = "https://id.anarqz.dev";

    private const string Prefix = "/identity/v1";
    private static readonly TimeSpan Timeout = TimeSpan.FromSeconds(10);

    /// <summary>A long-poll: the Identity Provider holds it up to 25 s.</summary>
    private static readonly TimeSpan PollTimeout = TimeSpan.FromSeconds(40);

    public string Base { get; } = AccountStore.Origin(provider) ?? Official;

    private async Task<JsonElement?> CallAsync(HttpMethod method, string path, object? json, string? bearer, CancellationToken cancel, TimeSpan? timeout = null) =>
        (await AnswerAsync(method, path, json, bearer, cancel, timeout).ConfigureAwait(false)).Body;

    private async Task<(JsonElement? Body, DateTimeOffset? At)> AnswerAsync(HttpMethod method, string path, object? json, string? bearer, CancellationToken cancel, TimeSpan? timeout = null)
    {
        using var req = new HttpRequestMessage(method, Base + Prefix + path);
        req.Headers.TryAddWithoutValidation("User-Agent", userAgent);
        if (bearer is not null)
        {
            req.Headers.Authorization = new AuthenticationHeaderValue("Bearer", bearer);
        }
        if (json is not null)
        {
            req.Content = new StringContent(JsonSerializer.Serialize(json), Encoding.UTF8, "application/json");
        }
        var (status, body, headers) = await SeatApi.ExchangeAsync(http, req, timeout ?? Timeout, cancel).ConfigureAwait(false);
        if ((int)status is >= 200 and < 300)
        {
            return (body, headers.Date);
        }
        throw Failure(status, body, headers);
    }

    /// <summary>The network's own refusals, in the player's words; the rest read as a game server's do.</summary>
    internal static ApiException Failure(HttpStatusCode status, JsonElement? body, HttpResponseHeaders? headers)
    {
        var e = SeatApi.Failure(status, body, headers);
        var seconds = body.At("error").At("retryAfter").Long() ?? e.Seconds;
        return Named(e.Code, e.Kind, e.Message, seconds, (int)status);
    }

    private static ApiException Named(string? code, ApiError kind, string message, long seconds = 0, int status = 0)
    {
        var text = code switch
        {
            "FRIEND_UNKNOWN" => Strings.NoSuchGamertag,
            "PRIVACY_VERSION" => Strings.PrivacyChanged, // the policy changed since it was shown: read it again
            "NAME_INVALID" => Strings.GamertagRule,
            "NAME_REGISTERED" or "NAME_RESERVED" => Strings.GamertagTaken,
            "CREATE_WAIT" => Strings.GamertagWait(seconds),
            "CANCELLED" => Strings.SignInCancelled,
            "SIGN_IN_NOT_FOUND" => Strings.SignInExpired,
            "DISCORD_UNREACHABLE" => Strings.DiscordUnreachable,
            _ => message.Length > 0 ? message : Strings.ServerError,
        };
        return new ApiException(kind, text, seconds) { Code = code, Status = status };
    }

    private static ApiException BadAnswer() => ApiException.Transient(Strings.BadAnswer);

    // ---- sign in with Discord ---------------------------------------------------------------

    /// <param name="device">What this device is called in the account's list of devices.</param>
    public async Task<SignInStart> BeginAsync(string device, CancellationToken cancel) =>
        ParseStart(await CallAsync(HttpMethod.Post, "/discord/oauth/begin", new { device }, null, cancel).ConfigureAwait(false)) ?? throw BadAnswer();

    /// <summary>Ties a gamertag that has no Discord account yet to one; its secret proves that it is the player's.</summary>
    public async Task<SignInStart> BeginLinkAsync(string device, InfinityAccount account, CancellationToken cancel) =>
        ParseStart(await CallAsync(HttpMethod.Post, "/discord/oauth/begin", new { device, mode = "link", name = account.Name, pin = account.Secret }, null, cancel)
            .ConfigureAwait(false)) ?? throw BadAnswer();

    internal static SignInStart? ParseStart(JsonElement? v) =>
        v.At("shownCode").Str() is { Length: > 0 and <= 32 } code && v.At("pollToken").Str() is { Length: > 0 } poll
        && Uri.TryCreate(v.At("url").Str(), UriKind.Absolute, out var url) && url.Scheme is "https" or "http"
            ? new(code, url, poll, TimeSpan.FromSeconds(Math.Clamp(v.At("expiresIn").Long() ?? 600, 30, 3600)),
                TimeSpan.FromSeconds(Math.Clamp(v.At("interval").Long() ?? 2, 1, 30)))
            : null;

    public async Task<SignInStep> PollAsync(string pollToken, CancellationToken cancel) =>
        ParseStep(await CallAsync(HttpMethod.Post, "/discord/oauth/poll", new { pollToken }, null, cancel).ConfigureAwait(false)) ?? throw BadAnswer();

    /// <summary>The gamertag of a <see cref="SignInStep.Choose"/>; a refused name leaves the sign-in there.</summary>
    public async Task<SignInStep.Done> FinishAsync(string pollToken, string name, CancellationToken cancel) =>
        ParseStep(await CallAsync(HttpMethod.Post, "/discord/oauth/finish", new { pollToken, name }, null, cancel).ConfigureAwait(false)) as SignInStep.Done
        ?? throw BadAnswer();

    internal static SignInStep? ParseStep(JsonElement? v)
    {
        switch (v.At("state").Str())
        {
            case "waiting":
                return new SignInStep.Waiting();
            case "confirming":
                return new SignInStep.Confirming();
            case "choose":
                return new SignInStep.Choose(v.At("suggested").Str() ?? "", v.At("discordName").Str() ?? "");
            case "done" when v.At("name").Str() is { } name && InfinityAccount.ValidName(name):
                var secret = v.At("deviceKey").Str() ?? v.At("pin").Str();
                return InfinityAccount.ValidSecret(secret) ? new SignInStep.Done(name, secret)
                    : v.At("linked").Bool() == true ? new SignInStep.Done(name, null)
                    : null;
            case "failed":
                var code = v.At("code").Str();
                return new SignInStep.Failed(code == "DISCORD_HAS_GAMERTAG" && v.At("gamertag").Str() is { Length: > 0 } has
                    ? Named(code, ApiError.Refused, Strings.DiscordHasGamertag(has))
                    : Named(code, ApiError.Refused, v.At("message").Str() ?? ""));
            default:
                return null;
        }
    }

    // ---- the signed-in account --------------------------------------------------------------

    /// <summary>Signs this launcher in: online for friends from now on. The token is what every call below takes.</summary>
    public async Task<Presence> PresenceAsync(string name, string secret, CancellationToken cancel)
    {
        JsonElement? v;
        try
        {
            v = await CallAsync(HttpMethod.Post, "/presence", new { name, pin = secret }, null, cancel).ConfigureAwait(false);
        }
        catch (ApiException e) when (e.Code is "PIN_WRONG" or "PROFILE_NOT_FOUND")
        {
            throw new ApiException(ApiError.Refused, Strings.SignInAgain) { Code = e.Code, Status = e.Status }; // this device was signed out, or the gamertag is gone
        }
        return new Presence(v.At("token").Str() ?? throw BadAnswer(), v.At("privacyAccepted").Bool(), v.At("privacyVersion").Str());
    }

    /// <summary>The launcher closes: offline at once. Best effort.</summary>
    public async Task PresenceEndAsync(string token)
    {
        try
        {
            await CallAsync(HttpMethod.Delete, "/presence", null, token, CancellationToken.None, TimeSpan.FromSeconds(3)).ConfigureAwait(false);
        }
        catch (ApiException)
        {
            // it forgets us after its own timeout
        }
    }

    /// <param name="audience">The server's address, exactly as the server knows itself.</param>
    public async Task<IdentityToken> TokenAsync(string token, string audience, CancellationToken cancel)
    {
        var v = await CallAsync(HttpMethod.Post, "/tokens", new { aud = audience }, token, cancel).ConfigureAwait(false);
        return v.At("token").Str() is { Length: > 0 } value ? new(value, Life(value) * 0.6) : throw BadAnswer();
    }

    /// <summary>How long a token lives, by its own two times: this computer's clock may be wrong. Ten minutes when it does not say.</summary>
    internal static TimeSpan Life(string token)
    {
        var usual = TimeSpan.FromMinutes(10);
        if (token.Split('.') is not [_, var payload, ..])
        {
            return usual;
        }
        try
        {
            var v = Json.Parse(System.Buffers.Text.Base64Url.DecodeFromChars(payload));
            return v.At("exp").Long() - v.At("iat").Long() is { } seconds and >= 30 and <= 86_400 ? TimeSpan.FromSeconds(seconds) : usual;
        }
        catch (FormatException)
        {
            return usual;
        }
    }

    /// <summary>Signs a device out for good: its key stops working everywhere.</summary>
    public Task DeviceRemoveAsync(string token, string device, CancellationToken cancel) =>
        CallAsync(HttpMethod.Delete, $"/devices/{Uri.EscapeDataString(device)}", null, token, cancel);

    /// <summary>What friends see: the game, the server, and whether they may join.</summary>
    public Task ActivityAsync(string token, string game, string server, bool joinable, CancellationToken cancel) =>
        CallAsync(HttpMethod.Put, "/presence/activity", new { game, server, joinable }, token, cancel);

    public Task ActivityEndAsync(string token, CancellationToken cancel) => CallAsync(HttpMethod.Delete, "/presence/activity", null, token, cancel);

    /// <summary>Accepts the version of the privacy policy the launcher showed, or withdraws the consent.</summary>
    public Task ConsentAsync(string token, bool accepted, string? version, CancellationToken cancel) =>
        CallAsync(HttpMethod.Put, "/privacy", accepted ? new { accepted, version = version ?? "" } : (object)new { accepted }, token, cancel);

    /// <summary>Deletes the gamertag from the whole network; the name becomes free.</summary>
    public async Task DeleteAsync(InfinityAccount account, CancellationToken cancel)
    {
        try
        {
            await CallAsync(HttpMethod.Delete, $"/profiles/{Uri.EscapeDataString(account.Name)}", new { pin = account.Secret }, null, cancel).ConfigureAwait(false);
        }
        catch (ApiException e) when (e.Code == "PROFILE_NOT_FOUND")
        {
            // gone already
        }
        catch (ApiException e) when (e.Code == "PIN_WRONG")
        {
            throw new ApiException(ApiError.Refused, Strings.SignInAgain) { Code = e.Code, Status = e.Status };
        }
    }

    // ---- friends ----------------------------------------------------------------------------

    /// <summary>Friends and requests. With <paramref name="since"/> (the last cursor) it waits up to 25 s for a change.</summary>
    public async Task<FriendList> FriendsAsync(string token, long? since, CancellationToken cancel) =>
        SeatApi.ParseFriends(await CallAsync(HttpMethod.Get, SeatApi.Since("/friends", since), null, token, cancel, PollTimeout).ConfigureAwait(false));

    /// <summary>Asks <paramref name="name"/> to be friends; "pending", or "accepted" when they had asked.</summary>
    public async Task<(string Name, string State)> FriendRequestAsync(string token, string name, CancellationToken cancel)
    {
        var v = await CallAsync(HttpMethod.Post, "/friends", new { name }, token, cancel).ConfigureAwait(false);
        return (v.At("name").Str() ?? name, v.At("state").Str() ?? "pending");
    }

    public Task FriendAcceptAsync(string token, string name, CancellationToken cancel) =>
        CallAsync(HttpMethod.Post, $"/friends/{Uri.EscapeDataString(name)}/accept", null, token, cancel);

    /// <summary>Reject, cancel or unfriend.</summary>
    public Task FriendRemoveAsync(string token, string name, CancellationToken cancel) =>
        CallAsync(HttpMethod.Delete, $"/friends/{Uri.EscapeDataString(name)}", null, token, cancel);

    // ---- invitations ------------------------------------------------------------------------

    /// <summary>How long the Identity Provider keeps an invitation.</summary>
    internal static readonly TimeSpan InvitationLife = TimeSpan.FromMinutes(5);

    /// <summary>
    /// Tells the friend <paramref name="to"/>, wherever they are on the network, of an invite into a lobby of <paramref name="server"/>.
    /// It lets nobody in: the server seats only the player it was made for. False when they are not a friend there.
    /// </summary>
    public async Task<bool> InviteAsync(string token, string network, string to, Invite invite, string server, string game, CancellationToken cancel)
    {
        var isPrivate = invite.Activity == InviteActivity.PrivateLobby;
        var data = JsonSerializer.SerializeToUtf8Bytes(new
        {
            server,
            game,
            inviteId = invite.Id,
            lobbyKind = isPrivate ? "private" : "open",
            activity = isPrivate ? "" : invite.Activity.ToString().ToLowerInvariant(),
        });
        var v = await CallAsync(HttpMethod.Post, "/invites", new { to = new[] { to }, data = Convert.ToHexStringLower(data), game = network }, token, cancel).ConfigureAwait(false);
        return Items(v.At("sent")).Any(n => string.Equals(((JsonElement?)n).Str(), to, StringComparison.OrdinalIgnoreCase));
    }

    /// <summary>The invitations waiting for the player; each is given only once. What does not read as one of ours is left out.</summary>
    public async Task<IReadOnlyList<Invite>> InvitesAsync(string token, string network, CancellationToken cancel)
    {
        var (v, at) = await AnswerAsync(HttpMethod.Get, $"/invites?game={network}", null, token, cancel).ConfigureAwait(false);
        return [.. Items(v.At("invites")).Select(i => ParseInvitation(i, at)).OfType<Invite>()];
    }

    private static JsonElement[] Items(JsonElement? list) => list is { ValueKind: JsonValueKind.Array } l ? [.. l.EnumerateArray()] : [];

    /// <param name="now">The Identity Provider's clock, as <c>at</c> is: this computer's may be wrong.</param>
    internal static Invite? ParseInvitation(JsonElement i, DateTimeOffset? now)
    {
        JsonElement? data;
        try
        {
            data = Json.Parse(Convert.FromHexString(((JsonElement?)i).At("data").Str() ?? ""));
        }
        catch (FormatException)
        {
            return null;
        }
        if (((JsonElement?)i).At("from").Str() is not { } from || !InfinityAccount.ValidName(from)
            || data.At("inviteId").Str() is not { } id || !Invite.ValidId(id)
            || data.At("game").Str() is not { Length: > 0 and <= 16 } game || !game.All(char.IsAsciiLetterOrDigit)
            || AccountStore.Origin(data.At("server").Str() ?? "") is not { Length: <= 200 } server)
        {
            return null;
        }
        var sent = DateTimeOffset.FromUnixTimeMilliseconds(Math.Clamp(((JsonElement?)i).At("at").Long() ?? 0, 0, 253_402_300_799_999));
        var answered = now is { } n && n > sent ? n : sent;
        return new Invite(id, from, SeatApi.ParseActivity(data), null, sent + InvitationLife, answered) { Game = game, Server = server };
    }
}
