// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-or-later; see LICENSE.
using System.Buffers.Text;
using System.Collections.Concurrent;
using System.Net;
using System.Text;
using ForzaMP.Core.Identity;
using ForzaMP.Core.Net;
using Xunit;

namespace ForzaMP.Core.Tests;

/// <summary>The launcher itself, from signing in to the friends list, against a pretend Identity Provider and server.</summary>
public sealed class AccountTests : IAsyncLifetime, IDisposable
{
    private const string Provider = "https://id.example";
    private const string Server = "https://play.example";
    private const string Key = "d.0123abcd.0123456789abcdef0123456789abcdef";
    private const string Policy = "1d7967ac3a93c3a3c0852b20eb85b54326a0e63c2eed2410730f0abd564a59b9"; // the SHA-256 of "# Policy"
    private readonly string _folder = Path.Combine(Path.GetTempPath(), "forzamp-account-" + Guid.NewGuid().ToString("N"));
    private readonly Network _net = new();
    private readonly List<Uri> _opened = [];
    private Launcher _launcher = null!;

    /// <summary>One player, "Luz", and what each side was asked.</summary>
    private sealed class Network : HttpMessageHandler
    {
        public ConcurrentQueue<(string Call, string Body, string? Bearer)> Calls { get; } = [];
        public volatile bool Accepted;
        public volatile string? Refuse;
        private int _tokens;

        public bool Asked(string call) => Calls.Any(c => c.Call == call);

        /// <summary>A token whose own times say ten minutes; the launcher never checks its signature.</summary>
        private string Token() => $"nplnid1.{Base64Url.EncodeToString(Encoding.UTF8.GetBytes("{\"iat\":1800000000,\"exp\":1800000600}"))}.sig{Interlocked.Increment(ref _tokens)}";

        protected override async Task<HttpResponseMessage> SendAsync(HttpRequestMessage request, CancellationToken cancellationToken)
        {
            var uri = request.RequestUri!;
            var call = $"{request.Method} {uri.Host}{uri.AbsolutePath}";
            var body = request.Content is null ? "" : await request.Content.ReadAsStringAsync(cancellationToken);
            Calls.Enqueue((call, body, request.Headers.Authorization?.Parameter));
            if (uri.Query.Contains("since=", StringComparison.Ordinal))
            {
                await Task.Delay(Timeout.Infinite, cancellationToken); // nothing changes
            }
            var (status, json) = call switch
            {
                "POST id.example/identity/v1/discord/oauth/begin" => (200, "{\"code\":\"K7Q2M9XD\",\"shownCode\":\"K7Q2-M9XD\",\"url\":\"https://id.example/link?code=K7Q2M9XD\",\"pollToken\":\"p\",\"expiresIn\":600,\"interval\":1}"),
                "POST id.example/identity/v1/discord/oauth/poll" => (200, "{\"state\":\"choose\",\"suggested\":\"Luz_2\",\"discordName\":\"Luz\"}"),
                "POST id.example/identity/v1/discord/oauth/finish" => (200, $"{{\"state\":\"done\",\"name\":\"Luz-9\",\"deviceKey\":\"{Key}\",\"created\":true}}"),
                "POST id.example/identity/v1/presence" when Refuse is { } code => (code == "DISCORD_REQUIRED" ? 403 : 401, $"{{\"error\":{{\"code\":\"{code}\",\"message\":\"no\"}}}}"),
                "POST id.example/identity/v1/presence" => (200, $"{{\"token\":\"net\",\"name\":\"Luz-9\",\"ttlMs\":60000,\"privacyAccepted\":{(Accepted ? "true" : "false")},\"privacyVersion\":\"{Policy}\",\"privacyEnforced\":true}}"),
                "POST id.example/identity/v1/tokens" => (200, $"{{\"token\":\"{Token()}\",\"name\":\"Luz-9\",\"aud\":\"{Server}\",\"expiresAt\":1800000600}}"),
                "GET id.example/identity/v1/friends" => (200, "{\"cursor\":9007199254740000,\"friends\":[{\"name\":\"Mar_io\",\"state\":\"offline\"},{\"name\":\"Rin\",\"state\":\"online\"}],\"incoming\":[{\"name\":\"Kai\"}],\"outgoing\":[]}"),
                "PUT id.example/identity/v1/privacy" => (200, "{}"),
                "POST play.example/seat/v1/presence" => (200, "{\"token\":\"srv\",\"ttlMs\":60000}"),
                "GET play.example/seat/v1/friends" => (200, "{\"cursor\":3,\"friends\":[{\"name\":\"mar_io\",\"state\":\"playing\"}],\"incoming\":[],\"outgoing\":[]}"),
                "DELETE id.example/identity/v1/devices/0123abcd" => (200, "{}"),
                "DELETE id.example/identity/v1/profiles/Luz-9" => (200, "{}"),
                _ when request.Method == HttpMethod.Delete => (200, "{}"),
                _ => (404, "{\"error\":{\"code\":\"NOT_FOUND\",\"message\":\"none\"}}"),
            };
            if (call == "PUT id.example/identity/v1/privacy")
            {
                Accepted = body.Contains("true", StringComparison.Ordinal);
            }
            var answer = new HttpResponseMessage((HttpStatusCode)status) { Content = new StringContent(json, Encoding.UTF8, "application/json") };
            if (call == "GET id.example/privacy")
            {
                answer = new HttpResponseMessage(HttpStatusCode.OK) { Content = new StringContent("# Policy", Encoding.UTF8, "text/markdown") };
                answer.Headers.TryAddWithoutValidation("ETag", $"\"{Policy}\"");
            }
            return answer;
        }
    }

    private AccountStore Store => new(Path.Combine(_folder, "accounts"));

    private async Task StartAsync(string server = Server)
    {
        Directory.CreateDirectory(_folder);
        var config = Path.Combine(_folder, "client.toml");
        await File.WriteAllTextAsync(config, $"server = \"{server}\"\nidentity = \"{Provider}\"\nname = \"Old\"\npin = \"123456\"\n");
        _launcher = new Launcher(config, _folder, new LauncherOptions
        {
            Headless = true, NoUpdate = true, BindLocalApi = false, AccountsFolder = Path.Combine(_folder, "accounts"), OpenPage = _opened.Add, SearchRoots = [],
            ServerDataFolder = Path.Combine(_folder, "server"),
        }, _net);
        await _launcher.StartAsync(CancellationToken.None);
    }

    public Task InitializeAsync() => Task.CompletedTask;

    public void Dispose() => _net.Dispose();

    public async Task DisposeAsync()
    {
        if (_launcher is not null)
        {
            await _launcher.DisposeAsync();
        }
        if (Directory.Exists(_folder))
        {
            Directory.Delete(_folder, recursive: true);
        }
    }

    private static async Task Until(Func<bool> there, string what)
    {
        for (var i = 0; i < 400; i++)
        {
            if (there())
            {
                return;
            }
            await Task.Delay(25);
        }
        Assert.Fail("never: " + what);
    }

    [Fact]
    public async Task From_Discord_to_the_friends_list_and_out_again()
    {
        await StartAsync();
        Assert.Equal(Strings.SignInFirst, _launcher.PlayProblem);
        Assert.False(_launcher.Profile.SignedIn);

        _launcher.BeginSignIn();
        await Until(() => _launcher.SignIn.Phase == SignInPhase.Choosing, "a gamertag to pick");
        Assert.Equal("https://id.example/link?code=K7Q2M9XD", Assert.Single(_opened).ToString());
        Assert.True(_launcher.ChooseGamertag("Luz-9"));
        await Until(() => !_launcher.SignIn.Running && _launcher.Profile.SignedIn, "signed in");
        Assert.Equal("Luz-9", _launcher.Profile.Name);
        Assert.Equal(Key, Store.Get(Provider).Account?.Secret); // every game of the network has it now

        // nothing reaches the server before the rules are accepted
        Assert.False(_launcher.Profile.Consent);
        Assert.Equal(Strings.NoConsent, _launcher.PlayProblem);
        Assert.DoesNotContain(_net.Calls, c => c.Call.Contains("play.example", StringComparison.Ordinal) && c.Body.Length > 0);

        Assert.Equal(Policy, (await _launcher.GetPrivacyPolicyAsync()).Version);
        await _launcher.SetConsentAsync(true);
        Assert.True(_launcher.Profile.Consent);
        Assert.Contains(Policy, _net.Calls.Single(c => c.Call.StartsWith("PUT", StringComparison.Ordinal)).Body, StringComparison.Ordinal);
        Assert.True(Store.Get(Provider).Account?.Consent);

        // the friends are the network's; where one plays is the server's
        await Until(() => _launcher.Friends.Loaded && _launcher.Friends.Friends.Any(f => f.State == FriendState.Playing), "both friends lists");
        Assert.Equal(["Mar_io", "Rin"], _launcher.Friends.Friends.Select(f => f.Name));
        Assert.Equal("Kai", Assert.Single(_launcher.Friends.Incoming).Name);

        // the server only ever saw a token made for its address
        Assert.Contains(_net.Calls, c => c.Call.EndsWith("/tokens", StringComparison.Ordinal) && c.Body == $"{{\"aud\":\"{Server}\"}}");
        Assert.DoesNotContain(_net.Calls, c => c.Call.Contains("play.example", StringComparison.Ordinal) && (c.Body + c.Bearer).Contains(Key, StringComparison.Ordinal));
        Assert.Contains(_net.Calls, c => c.Call == "POST play.example/seat/v1/presence" && c.Body.StartsWith("{\"identityToken\":\"nplnid1.", StringComparison.Ordinal));

        // the settings file holds nothing of it, nor what an older launcher left there
        await _launcher.SaveSettingsAsync(_launcher.Settings with { AutoUpdate = false });
        var toml = await File.ReadAllTextAsync(_launcher.ConfigPath);
        Assert.DoesNotContain("Luz-9", toml, StringComparison.Ordinal);
        Assert.DoesNotContain("pin", toml, StringComparison.Ordinal);
        Assert.Contains(Provider, toml, StringComparison.Ordinal);

        await _launcher.SignOutAsync();
        Assert.False(_launcher.Profile.SignedIn);
        Assert.Null(Store.Get(Provider).Account);
        Assert.True(_net.Asked("DELETE id.example/identity/v1/devices/0123abcd"));
        Assert.Empty(_launcher.Friends.Friends);
        await Until(() => _net.Asked("DELETE play.example/seat/v1/presence"), "the server's presence ended");
    }

    [Fact]
    public async Task Another_game_signs_in_and_out()
    {
        _net.Accepted = true;
        await StartAsync();
        Store.Put(Provider, new InfinityAccount("Luz-9", Key, Discord: true)); // it does not know of the consent
        await Until(() => _launcher.Profile is { SignedIn: true, Consent: true }, "the other game's account, and its consent");
        Store.Remove(Provider, "Luz-9");
        await Until(() => _launcher.Profile.Name.Length == 0, "signed out with it");
    }

    [Fact]
    public async Task Offline_nobody_is_asked()
    {
        Store.Put(Provider, new InfinityAccount("Luz-9", Key, Consent: true, PrivacyVersion: Policy, Discord: true));
        await StartAsync(server: "");
        Assert.True(_launcher.Profile.SignedIn);
        await Task.Delay(2500);
        Assert.Empty(_net.Calls);
    }

    [Theory]
    [InlineData("PIN_WRONG", false)]
    [InlineData("DISCORD_REQUIRED", true)]
    public async Task An_account_that_no_longer_works_says_so_and_stays_in_the_store(string code, bool link)
    {
        _net.Refuse = code;
        Store.Put(Provider, new InfinityAccount("Luz-9", "123456", Consent: true, PrivacyVersion: Policy));
        await StartAsync();
        await Until(() => !_launcher.Profile.SignedIn, "refused");
        Assert.Equal("Luz-9", _launcher.Profile.Name);
        Assert.True(_launcher.Profile.MessageIsError);
        Assert.Equal(link, _launcher.Profile.NeedsDiscord);
        Assert.Equal(_launcher.Profile.Message, _launcher.PlayProblem);
        Assert.NotNull(Store.Get(Provider).Account);
        Assert.False(_net.Asked("POST play.example/seat/v1/presence"));
    }

    [Theory]
    [InlineData("play.example", "http://play.example")]
    [InlineData("HTTPS://Play.Example:443/", "https://play.example")]
    [InlineData("192.168.1.20:8140", "http://192.168.1.20:8140")]
    public void A_token_names_the_address_the_launcher_uses(string typed, string audience) => Assert.Equal(audience, Launcher.Audience(typed));
}

/// <summary>One presence, however many ask for it.</summary>
public sealed class SharedSignInTests
{
    private readonly List<string> _ended = [];
    private int _signIns;

    private Task Ended(string who, string token)
    {
        _ended.Add(token);
        return Task.CompletedTask;
    }

    [Fact]
    public async Task Everyone_waits_for_the_same_one()
    {
        var gate = new TaskCompletionSource();
        var shared = new SharedSignIn<string>(async who =>
        {
            await gate.Task;
            return who + Interlocked.Increment(ref _signIns);
        }, Ended);
        var a = shared.GetAsync("Luz", CancellationToken.None);
        var b = shared.GetAsync("Luz", CancellationToken.None);
        gate.SetResult();
        Assert.Equal("Luz1", await a);
        Assert.Equal("Luz1", await b);
        shared.Forget("Luz0"); // an old one
        Assert.Equal("Luz1", await shared.GetAsync("Luz", CancellationToken.None));
        shared.Forget("Luz1"); // gone there: not ended again
        Assert.Equal("Luz2", await shared.GetAsync("Luz", CancellationToken.None));
        Assert.Empty(_ended);
        Assert.Equal("Rin3", await shared.GetAsync("Rin", CancellationToken.None));
        Assert.Equal(["Luz2"], _ended);
    }

    [Fact]
    public async Task One_that_answers_after_the_player_left_is_ended()
    {
        var gate = new TaskCompletionSource<string>();
        var shared = new SharedSignIn<string>(_ => gate.Task, Ended);
        var asked = shared.GetAsync("Luz", CancellationToken.None);
        var left = shared.LeaveAsync(close: true);
        Assert.Empty(_ended);
        gate.SetResult("late");
        await left;
        await asked;
        Assert.Equal(["late"], _ended);
        Assert.Throws<ApiException>(() => { _ = shared.GetAsync("Luz", CancellationToken.None); });
    }

    [Fact]
    public async Task A_failure_is_not_kept()
    {
        var shared = new SharedSignIn<string>(_ => Interlocked.Increment(ref _signIns) == 1 ? throw ApiException.Transient("no") : Task.FromResult("t"), Ended);
        await Assert.ThrowsAsync<ApiException>(() => shared.GetAsync("Luz", CancellationToken.None));
        Assert.Equal("t", await shared.GetAsync("Luz", CancellationToken.None));
    }
}
