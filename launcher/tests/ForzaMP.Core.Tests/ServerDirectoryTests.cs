// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-or-later; see LICENSE.
using System.Net;
using System.Net.Http;
using System.Text;
using ForzaMP.Core.Net;
using Xunit;

namespace ForzaMP.Core.Tests;

/// <summary>The online server list (a Beholder directory's <c>/v2/forzamp/listings</c>).</summary>
public sealed class ServerDirectoryTests
{
    private static string Item(string name = "Club", string key = "a2V5QQ==", string endpoint = "https://play.example.net", string games = "fh2,fm5") =>
        $$"""{"capacity":16,"endpoint":"{{endpoint}}","firstSeen":"2026-12-09T18:18:23Z","id":"x","lastSeen":"2026-12-09T18:18:23Z","meta":{"games":"{{games}}","queued":2},"name":"{{name}}","players":3,"publicKey":"{{key}}","region":"sa-east","version":"0.1.0"}""";

    private static string List(params string[] items) => $$"""{"game":"forzamp","kind":"server","items":[{{string.Join(',', items)}}]}""";

    private static IReadOnlyList<ListedServer>? Parse(string json, string official = "") => ServerDirectory.Parse(Encoding.UTF8.GetBytes(json), official);

    [Fact]
    public void A_listing_reads_whole()
    {
        var s = Assert.Single(Parse(List(Item()))!);
        Assert.Equal(("Club", "https://play.example.net", "sa-east", 3, 16, 2), (s.Name, s.BaseUrl, s.Region, s.Players, s.Capacity, s.Queued));
        Assert.Equal(["fh2", "fm5"], s.Games);
        Assert.Equal("0.1.0", s.Version);
        Assert.False(s.Official);
        Assert.False(s.Full);
    }

    [Fact]
    public void The_official_server_is_known_by_its_key_and_comes_first()
    {
        var list = Parse(List(Item("Official", "ZmFrZQ=="), Item("Any name", "cmVhbA==")), "cmVhbA==")!;
        Assert.Equal(["Any name", "Official"], list.Select(s => s.Name));
        Assert.Equal([true, false], list.Select(s => s.Official));
    }

    [Theory]
    [InlineData("play.example.net")]
    [InlineData("ftp://play.example.net")]
    [InlineData("https://play.example.net/path")]
    [InlineData("https://play.example.net?x=1")]
    [InlineData("https://user@play.example.net")]
    [InlineData("file:///c:/x")]
    public void An_entry_with_a_bad_endpoint_is_left_out(string endpoint) =>
        Assert.Equal(["Good"], Parse(List(Item("Bad", "YmFk", endpoint), Item("Good")))!.Select(s => s.Name));

    [Theory]
    [InlineData("")]
    [InlineData("<html>")]
    [InlineData("{\"game\":\"mkwmp\",\"items\":[]}")]
    [InlineData("{\"game\":\"forzamp\"}")]
    public void Anything_else_is_not_a_list(string body) => Assert.Null(Parse(body));

    [Fact]
    public async Task The_directory_of_the_settings_is_asked_and_silence_is_no_list()
    {
        Uri? asked = null;
        using var http = new HttpClient(new Answer(r =>
        {
            asked = r.RequestUri;
            return new HttpResponseMessage(HttpStatusCode.OK) { Content = new StringContent(List(Item())) };
        }));
        Assert.Single((await ServerDirectory.FetchAsync(http, "127.0.0.1:7190/", "t", null, CancellationToken.None))!);
        Assert.Equal("http://127.0.0.1:7190/v2/forzamp/listings", asked!.ToString());
        await ServerDirectory.FetchAsync(http, "", "t", null, CancellationToken.None);
        Assert.Equal(ServerDirectory.DefaultUrl + "/v2/forzamp/listings", asked.ToString());

        using var down = new HttpClient(new Answer(_ => throw new HttpRequestException("refused")));
        Assert.Null(await ServerDirectory.FetchAsync(down, "", "t", null, CancellationToken.None));
        using var error = new HttpClient(new Answer(_ => new HttpResponseMessage(HttpStatusCode.BadGateway)));
        Assert.Null(await ServerDirectory.FetchAsync(error, "", "t", null, CancellationToken.None));
    }

    [Fact]
    public void The_directory_setting_survives_a_save()
    {
        Assert.DoesNotContain("directory", ClientConfig.Default().ToToml(), StringComparison.Ordinal);
        var kept = ClientConfig.Parse("directory = \"http://127.0.0.1:7190\"\n");
        Assert.Equal("http://127.0.0.1:7190", ClientConfig.Parse(kept.ToToml()).Directory);
    }

    private sealed class Answer(Func<HttpRequestMessage, HttpResponseMessage> answer) : HttpMessageHandler
    {
        protected override Task<HttpResponseMessage> SendAsync(HttpRequestMessage request, CancellationToken cancel) => Task.FromResult(answer(request));
    }
}
