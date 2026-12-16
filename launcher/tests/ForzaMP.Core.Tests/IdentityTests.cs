// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-or-later; see LICENSE.
using System.Net;
using System.Text;
using System.Text.Json;
using ForzaMP.Core.Identity;
using ForzaMP.Core.Net;
using Xunit;

namespace ForzaMP.Core.Tests;

/// <summary>The shared account store, in a folder of the test's own (never the user's).</summary>
public sealed class AccountStoreTests : IDisposable
{
    private const string Provider = "https://id.example";
    private const string Key = "d.0123abcd.0123456789abcdef0123456789abcdef";
    private readonly string _folder = Path.Combine(Path.GetTempPath(), "forzamp-store-" + Guid.NewGuid().ToString("N"));
    private static readonly byte[] Entropy = Encoding.ASCII.GetBytes("infinity/accounts/v1");

    public void Dispose()
    {
        if (Directory.Exists(_folder))
        {
            Directory.Delete(_folder, recursive: true);
        }
    }

    private AccountStore Store => new(_folder);

    private string Text() => Encoding.Latin1.GetString(Vault.Crypt(File.ReadAllBytes(Store.FilePath), protect: false, Entropy)!);

    private void Write(string text)
    {
        Directory.CreateDirectory(_folder);
        File.WriteAllBytes(Store.FilePath, Vault.Crypt(Encoding.Latin1.GetBytes(text), protect: true, Entropy)!);
    }

    [Fact]
    public void An_address_has_one_key_however_it_is_written()
    {
        var k = AccountStore.KeyOf(Provider);
        Assert.Equal(16, k!.Length);
        Assert.Equal(k, AccountStore.KeyOf("ID.example/"));
        Assert.Equal(k, AccountStore.KeyOf(" id.example "));
        Assert.NotEqual(k, AccountStore.KeyOf("http://id.example"));
        Assert.Null(AccountStore.KeyOf(""));
        Assert.Null(AccountStore.KeyOf("a b"));
        Assert.Equal("cbf29ce484222325", 14695981039346656037UL.ToString("x16", null)); // FNV-1a's start
    }

    [Fact]
    public void An_account_is_kept_replaced_and_signed_out()
    {
        Assert.Equal(new StoredAccount(true, null), Store.Get(Provider));
        var a = new InfinityAccount("Racer_7", Key, Consent: true, PrivacyVersion: "ab12", Discord: true);
        Assert.True(Store.Put(Provider, a));
        Assert.Equal(a, Store.Get("ID.example").Account);
        Assert.Null(Store.Get("https://play.example").Account);

        var k = AccountStore.KeyOf(Provider);
        var text = Text();
        Assert.StartsWith("v=1\n", text, StringComparison.Ordinal);
        Assert.Contains("rev=1\n", text, StringComparison.Ordinal);
        Assert.Contains($"acct.{k}.origin=https://id.example\n", text, StringComparison.Ordinal);
        Assert.Contains($"acct.{k}.identity=1\n", text, StringComparison.Ordinal);
        Assert.Contains($"acct.{k}.pin={Key}\n", text, StringComparison.Ordinal);
        Assert.Contains($"acct.{k}.discord=1\n", text, StringComparison.Ordinal);
        Assert.DoesNotContain("Racer_7", Encoding.Latin1.GetString(File.ReadAllBytes(Store.FilePath)), StringComparison.Ordinal);

        Assert.True(Store.Put(Provider, a)); // the same again: nothing written
        Assert.Contains("rev=1\n", Text(), StringComparison.Ordinal);

        var b = new InfinityAccount("Luz", "333333");
        Assert.True(Store.Put(Provider, b));
        Assert.Equal(b, Store.Get(Provider).Account);
        Assert.True(Store.Remove(Provider, "Racer_7")); // another gamertag is the one now: it stays
        Assert.Equal(b, Store.Get(Provider).Account);
        Assert.True(Store.Remove(Provider, "luz"));
        Assert.Null(Store.Get(Provider).Account);
        Assert.Contains($"acct.{k}.out_name=luz\n", Text(), StringComparison.Ordinal);
        Assert.DoesNotContain("333333", Text(), StringComparison.Ordinal);
        Assert.False(File.Exists(Path.Combine(_folder, "accounts.lock")));
    }

    [Fact]
    public void Keys_of_another_game_stay_and_a_later_version_is_never_written()
    {
        var k = AccountStore.KeyOf(Provider);
        Write($"v=1\r\nrev=7\n# a comment\nfuture.thing=keep mé\nacct.{k}.name=Racer_7\nacct.{k}.pin=123456\nacct.{k}.device=tok\n");
        Assert.Equal("Racer_7", Store.Get(Provider).Account?.Name);
        Assert.True(Store.Put(Provider, new InfinityAccount("Luz", "333333")));
        var text = Text();
        Assert.Contains("future.thing=keep mé\n", text, StringComparison.Ordinal);
        Assert.Contains($"acct.{k}.device=tok\n", text, StringComparison.Ordinal);
        Assert.Contains("rev=8\n", text, StringComparison.Ordinal);

        Write($"v=2\nacct.{k}.name=Racer_7\nacct.{k}.pin=123456\n");
        Assert.Equal("Racer_7", Store.Get(Provider).Account?.Name);
        Assert.False(Store.Put(Provider, new InfinityAccount("Luz", "333333")));
        Assert.False(Store.Remove(Provider, "Racer_7"));
        Assert.StartsWith("v=2\n", Text(), StringComparison.Ordinal);
    }

    [Fact]
    public void A_damaged_file_is_neither_believed_nor_written_over()
    {
        Directory.CreateDirectory(_folder);
        File.WriteAllText(Store.FilePath, "not a store");
        Assert.False(Store.Get(Provider).Readable);
        Assert.False(Store.Put(Provider, new InfinityAccount("Luz", "333333")));
        Assert.Equal("not a store", File.ReadAllText(Store.FilePath));
    }

    [Fact]
    public void A_held_lock_stops_a_write_and_an_old_one_does_not()
    {
        Directory.CreateDirectory(_folder);
        var held = Path.Combine(_folder, "accounts.lock");
        File.WriteAllText(held, "1 1\n");
        Assert.False(Store.Put(Provider, new InfinityAccount("Luz", "333333")));
        File.SetLastWriteTimeUtc(held, DateTime.UtcNow.AddSeconds(-30));
        Assert.True(Store.Put(Provider, new InfinityAccount("Luz", "333333")));
    }

    [Fact]
    public async Task Two_writers_lose_nothing()
    {
        Task Writer(string address) => Task.Run(() =>
        {
            for (var i = 0; i < 25; i++)
            {
                Assert.True(Store.Put(address, new InfinityAccount("Racer_7", i.ToString("d6", null))));
            }
        });
        await Task.WhenAll(Writer(Provider), Writer("https://other.example"));
        Assert.Equal("000024", Store.Get(Provider).Account?.Secret);
        Assert.Equal("000024", Store.Get("https://other.example").Account?.Secret);
        Assert.Contains("rev=50\n", Text(), StringComparison.Ordinal);
    }

    [Fact]
    public void A_change_is_seen_once()
    {
        var store = Store;
        Assert.True(store.Changed());
        Assert.False(store.Changed());
        Assert.True(Store.Put(Provider, new InfinityAccount("Luz", "333333"))); // another game
        Assert.True(store.Changed());
        Assert.False(store.Changed());
    }

    [Theory]
    [InlineData("123456", true)]
    [InlineData(Key, true)]
    [InlineData("12345", false)]
    [InlineData("d.0123ABCD.0123456789abcdef0123456789abcdef", false)]
    [InlineData("", false)]
    public void What_signs_in(string secret, bool ok) => Assert.Equal(ok, InfinityAccount.ValidSecret(secret));

    [Fact]
    public void A_log_never_holds_what_signs_in() =>
        Assert.Equal("key=<device key> {\"identityToken\":\"nplnid1.<redacted>\"} for Luz-9.", SessionLog.Redact($"key={Key}. {{\"identityToken\":\"nplnid1.eyJh_-x.c2ln\"}} for Luz-9."));

    [Fact]
    public void A_secret_is_never_in_a_text() =>
        Assert.DoesNotContain(Key, $"{new InfinityAccount("Luz", Key)} {new SignInStep.Done("Luz", Key)} {new IdentityToken(Key, default)}", StringComparison.Ordinal);
}

/// <summary>Sign in with Discord against a scripted Identity Provider.</summary>
public sealed class DiscordSignInTests
{
    private const string Key = "d.0123abcd.0123456789abcdef0123456789abcdef";
    private const string Begin = "{\"code\":\"K7Q2M9XD\",\"shownCode\":\"K7Q2-M9XD\",\"url\":\"https://id.example/link?code=K7Q2M9XD\",\"pollToken\":\"poll-secret\",\"expiresIn\":600,\"interval\":1}";

    private sealed class Script(params (string Path, HttpStatusCode Status, string Body)[] answers) : HttpMessageHandler
    {
        private readonly Queue<(string Path, HttpStatusCode Status, string Body)> _answers = new(answers);

        public List<string> Sent { get; } = [];

        protected override async Task<HttpResponseMessage> SendAsync(HttpRequestMessage request, CancellationToken cancellationToken)
        {
            Sent.Add(request.Content is null ? "" : await request.Content.ReadAsStringAsync(cancellationToken));
            var (path, status, body) = _answers.Dequeue();
            Assert.Equal("https://id.example/identity/v1" + path, request.RequestUri!.ToString());
            return new HttpResponseMessage(status) { Content = new StringContent(body, Encoding.UTF8, "application/json") };
        }
    }

    private sealed class Run
    {
        public List<SignInView> Views { get; } = [];
        public List<Uri> Opened { get; } = [];
        public Script Script { get; }
        private readonly DiscordSignIn _flow;
        private readonly Queue<string> _names;

        public Run(Script script, params string[] names)
        {
            Script = script;
            _names = new(names);
            _flow = new DiscordSignIn(new IdentityApi(new HttpClient(script), "https://id.example", "test"), TimeProvider.System, Opened.Add, v =>
            {
                Views.Add(v);
                if (v.Phase == SignInPhase.Choosing)
                {
                    Assert.False(_flow!.Choose("no spaces"));
                    Assert.True(_flow.Choose(_names.Dequeue()));
                }
            });
        }

        public Task<InfinityAccount> GoAsync(InfinityAccount? link = null) => _flow.RunAsync("Windows PC", link, CancellationToken.None);
    }

    [Fact]
    public async Task A_known_player_gets_a_key_for_this_device()
    {
        var run = new Run(new Script(
            ("/discord/oauth/begin", HttpStatusCode.OK, Begin),
            ("/discord/oauth/poll", HttpStatusCode.BadGateway, ""), // asked again
            ("/discord/oauth/poll", HttpStatusCode.OK, "{\"state\":\"confirming\"}"),
            ("/discord/oauth/poll", HttpStatusCode.OK, $"{{\"state\":\"done\",\"name\":\"Racer_7\",\"deviceKey\":\"{Key}\",\"created\":false}}")));
        Assert.Equal(new InfinityAccount("Racer_7", Key, Discord: true), await run.GoAsync());
        Assert.Equal([SignInPhase.Starting, SignInPhase.Waiting, SignInPhase.Confirming], run.Views.Select(v => v.Phase));
        Assert.Equal("K7Q2-M9XD", run.Views[1].Code);
        Assert.Equal("https://id.example/link?code=K7Q2M9XD", Assert.Single(run.Opened).ToString());
        Assert.Contains("poll-secret", run.Script.Sent[1], StringComparison.Ordinal);
    }

    [Fact]
    public async Task A_new_player_picks_a_gamertag_and_a_taken_one_is_asked_for_again()
    {
        var run = new Run(new Script(
            ("/discord/oauth/begin", HttpStatusCode.OK, Begin),
            ("/discord/oauth/poll", HttpStatusCode.OK, "{\"state\":\"choose\",\"suggested\":\"Luz_2\",\"discordName\":\"Luz\"}"),
            ("/discord/oauth/finish", HttpStatusCode.Conflict, "{\"error\":{\"code\":\"NAME_REGISTERED\",\"message\":\"taken\"}}"),
            ("/discord/oauth/finish", HttpStatusCode.OK, "{\"state\":\"done\",\"name\":\"Luz-9\",\"pin\":\"123456\",\"created\":true}")), "Luz", "Luz-9");
        Assert.Equal(new InfinityAccount("Luz-9", "123456", Discord: true), await run.GoAsync());
        var asked = run.Views.Where(v => v.Phase == SignInPhase.Choosing).ToList();
        Assert.Equal(2, asked.Count);
        Assert.Equal("Luz_2", asked[0].Suggested);
        Assert.Null(asked[0].Error);
        Assert.Equal(Strings.GamertagTaken, asked[1].Error);
    }

    [Fact]
    public async Task A_link_keeps_what_the_gamertag_has()
    {
        var run = new Run(new Script(
            ("/discord/oauth/begin", HttpStatusCode.OK, Begin),
            ("/discord/oauth/poll", HttpStatusCode.OK, "{\"state\":\"done\",\"name\":\"Racer_7\",\"linked\":true}")));
        var had = new InfinityAccount("Racer_7", "123456", Consent: true, PrivacyVersion: "ab");
        Assert.Equal(had with { Discord = true }, await run.GoAsync(had));
        Assert.Contains("\"mode\":\"link\"", run.Script.Sent[0], StringComparison.Ordinal);
    }

    [Theory]
    [InlineData("{\"state\":\"failed\",\"code\":\"CANCELLED\",\"message\":\"no\"}", "CANCELLED")]
    [InlineData("{\"state\":\"failed\",\"code\":\"BANNED\",\"message\":\"banned\"}", "BANNED")]
    public async Task A_failure_says_why(string poll, string code)
    {
        var run = new Run(new Script(("/discord/oauth/begin", HttpStatusCode.OK, Begin), ("/discord/oauth/poll", HttpStatusCode.OK, poll)));
        var e = await Assert.ThrowsAsync<ApiException>(() => run.GoAsync());
        Assert.Equal(code, e.Code);
        Assert.NotEmpty(e.Message);
    }

    [Fact]
    public async Task A_lapsed_code_ends_it()
    {
        var run = new Run(new Script(("/discord/oauth/begin", HttpStatusCode.OK, Begin),
            ("/discord/oauth/poll", HttpStatusCode.NotFound, "{\"error\":{\"code\":\"SIGN_IN_NOT_FOUND\",\"message\":\"gone\"}}")));
        Assert.Equal(Strings.SignInExpired, (await Assert.ThrowsAsync<ApiException>(() => run.GoAsync())).Message);
    }

    private static readonly Invite Sent = new("inv-1", "Ann", InviteActivity.PrivateLobby, "lobby-1", DateTimeOffset.UnixEpoch, DateTimeOffset.UnixEpoch);

    private static string Invitation(string from, string data, long at = 1_000_000) =>
        $"{{\"from\":\"{from}\",\"data\":\"{Convert.ToHexStringLower(Encoding.UTF8.GetBytes(data))}\",\"at\":{at}}}";

    [Fact]
    public async Task An_invitation_reaches_the_friend_as_it_was_sent()
    {
        var script = new Script(("/invites", HttpStatusCode.OK, "{\"sent\":[\"Bob\"]}"), ("/invites", HttpStatusCode.OK, "{\"sent\":[]}"));
        var api = new IdentityApi(new HttpClient(script), "https://id.example", "test");
        Assert.True(await api.InviteAsync("t", "forzamp", "bob", Sent, "https://play.example", "fh2", CancellationToken.None));
        Assert.False(await api.InviteAsync("t", "forzamp", "bob", Sent, "https://play.example", "fh2", CancellationToken.None)); // no friend there
        using var body = JsonDocument.Parse(script.Sent[0]);
        Assert.Equal("forzamp", body.RootElement.GetProperty("game").GetString());
        Assert.Equal("bob", body.RootElement.GetProperty("to")[0].GetString());
        var data = body.RootElement.GetProperty("data").GetString()!;
        Assert.True(data.Length <= 1024); // the Identity Provider's limit

        var list = $"{{\"invites\":[{{\"from\":\"Ann\",\"data\":\"{data}\",\"at\":1000000}}]}}";
        api = new IdentityApi(new HttpClient(new Script(("/invites?game=forzamp", HttpStatusCode.OK, list))), "https://id.example", "test");
        var got = Assert.Single(await api.InvitesAsync("t", "forzamp", CancellationToken.None));
        Assert.Equal(("inv-1", "Ann", "fh2", "https://play.example", InviteActivity.PrivateLobby), (got.Id, got.From, got.Game, got.Server, got.Activity));
        Assert.Equal(300, got.SecondsLeft);
    }

    [Fact]
    public void An_invitations_time_is_the_identity_providers()
    {
        using var v = JsonDocument.Parse(Invitation("Ann", "{\"server\":\"https://play.example\",\"game\":\"fh2\",\"inviteId\":\"a\"}"));
        Assert.Equal(60, IdentityApi.ParseInvitation(v.RootElement, DateTimeOffset.FromUnixTimeSeconds(1240))!.SecondsLeft);
        Assert.False(IdentityApi.ParseInvitation(v.RootElement, DateTimeOffset.FromUnixTimeSeconds(9999))!.Prompts);
    }

    [Theory]
    [InlineData("Ann", "not json")]
    [InlineData("Ann", "[]")]
    [InlineData("Ann", "{\"server\":\"https://play.example\",\"game\":\"fh2\"}")]
    [InlineData("Ann", "{\"server\":\"https://play.example\",\"game\":\"f h\",\"inviteId\":\"a\"}")]
    [InlineData("Ann", "{\"server\":\"a b\",\"game\":\"fh2\",\"inviteId\":\"a\"}")]
    [InlineData("Ann", "{\"server\":7,\"game\":\"fh2\",\"inviteId\":\"a/../b\"}")]
    [InlineData("a name with spaces", "{\"server\":\"https://play.example\",\"game\":\"fh2\",\"inviteId\":\"a\"}")]
    public void An_invitation_that_does_not_read_is_left_out(string from, string data)
    {
        using var v = JsonDocument.Parse(Invitation(from, data));
        Assert.Null(IdentityApi.ParseInvitation(v.RootElement, null));
    }

    [Fact]
    public void An_invite_that_came_both_ways_is_one_row_and_the_server_s_wins()
    {
        var now = DateTimeOffset.UnixEpoch;
        var invite = Sent with { ExpiresAt = now.AddSeconds(60), Until = now.AddSeconds(60) };
        var both = InvitesView.Empty with { Incoming = [invite], Carried = [invite with { Server = "https://play.example" }] };
        Assert.Equal((invite, true), Assert.Single(both.Pinned(now)));
        Assert.False(Assert.Single((both with { Incoming = [] }).Pinned(now)).Acceptable);
    }

    [Fact]
    public async Task A_token_is_for_one_server()
    {
        var script = new Script(("/tokens", HttpStatusCode.OK, "{\"token\":\"nplnid1.a.b\",\"name\":\"Luz\",\"aud\":\"https://play.example\",\"expiresAt\":1800000600}"));
        var token = await new IdentityApi(new HttpClient(script), "https://id.example", "test").TokenAsync("t", "https://play.example", CancellationToken.None);
        Assert.Equal("nplnid1.a.b", token.Value);
        Assert.Equal(TimeSpan.FromMinutes(6), token.RenewAfter); // it does not say how long it lives
        Assert.Equal("{\"aud\":\"https://play.example\"}", Assert.Single(script.Sent));
    }
}
