// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-or-later; see LICENSE.
using System.Net;
using System.Net.Http;
using System.Text;
using ForzaMP.Core.Net;
using Xunit;

namespace ForzaMP.Core.Tests;

/// <summary>A private lobby's PIN: read from the roster, joined with, offered only where it works, and in no log line.</summary>
public sealed class LobbyPinTests
{
    private const string Seat = """{"lobbyId":"l-1","game":"fh2","kind":"private","activity":"freeroam","state":"reserved","grantId":"g","udpKey":"k","udpEndpoint":"127.0.0.1:1","hostXuid":"1"}""";

    private static LobbyView Private(string? pin = "048291") => new(true, "l-1", null, LobbyKind.Private, 8, [new LobbyPlayer("Sample", true, LobbyFriendState.None)]) { Pin = pin };

    [Theory]
    [InlineData("\"048291\"", "048291")]
    [InlineData("\"48291\"", null)]
    [InlineData("\"04829a\"", null)]
    [InlineData("48291", null)]
    [InlineData("null", null)]
    public async Task The_roster_gives_a_private_lobbys_PIN(string wire, string? pin)
    {
        var (_, view, _) = await Api(HttpStatusCode.OK, $$"""{"cursor":3,"inLobby":true,"lobbyId":"l-1","kind":"private","capacity":8,"players":[],"pin":{{wire}}}""")
            .RosterAsync("t", null, CancellationToken.None);
        Assert.Equal(pin, view.Pin);
    }

    [Fact]
    public async Task A_join_sends_the_digits_and_reads_the_seat()
    {
        string? path = null, body = null, game = null;
        var api = Api(HttpStatusCode.OK, "{\"seat\":" + Seat + "}", r =>
        {
            path = r.Method + " " + r.RequestUri!.AbsolutePath;
            body = r.Content!.ReadAsStringAsync().Result;
            game = r.Headers.GetValues("X-Fi-Game").Single();
        });
        var seat = await api.JoinByPinAsync("t", "048291", CancellationToken.None);
        Assert.Equal(("POST /seat/v1/lobby/pin", """{"pin":"048291"}""", "fh2"), (path, body, game));
        Assert.Equal(("l-1", LobbyKind.Private), (seat.LobbyId, seat.Kind));
    }

    [Fact]
    public async Task A_refusal_keeps_its_code()
    {
        var api = Api(HttpStatusCode.NotFound, """{"error":{"code":"PIN_UNKNOWN","message":"x"}}""");
        var e = await Assert.ThrowsAsync<ApiException>(() => api.JoinByPinAsync("t", "000000", CancellationToken.None));
        Assert.Equal("PIN_UNKNOWN", e.Code);
    }

    [Fact]
    public void Join_with_a_PIN_is_offered_only_where_it_works()
    {
        var open = new LobbyView(true, "o", null, LobbyKind.Open, 12, []);
        Assert.True(InviteRules.PinShown(LobbyView.None, true, "fh2"));
        Assert.True(InviteRules.PinShown(open, true, "fh2")); // online free roam is an open lobby: the join moves the player
        Assert.True(InviteRules.PinShown(LobbyView.None, true, "fm5"));
        Assert.False(InviteRules.PinShown(LobbyView.None, true, "fh3")); // no private lobbies yet
        Assert.False(InviteRules.PinShown(LobbyView.None, false, "fh2"));
        Assert.False(InviteRules.PinShown(LobbyView.None, true, null));
        Assert.False(InviteRules.PinShown(Private(), true, "fh2"));
    }

    [Fact]
    public void A_new_PIN_is_a_change_and_is_never_in_a_log_line()
    {
        Assert.NotEqual(Private("048291"), Private("111111"));
        Assert.Equal(Private(), Private());
        Assert.DoesNotContain("048291", Private().ToString(), StringComparison.Ordinal);
        Assert.Equal("048 291", LobbyPin.Spaced("048291"));
    }

    private static SeatApi Api(HttpStatusCode status, string json, Action<HttpRequestMessage>? seen = null) =>
        new(new HttpClient(new Answer(r =>
        {
            seen?.Invoke(r);
            return new HttpResponseMessage(status) { Content = new StringContent(json, Encoding.UTF8, "application/json") };
        })), "http://127.0.0.1:1", "t", "fh2");

    private sealed class Answer(Func<HttpRequestMessage, HttpResponseMessage> answer) : HttpMessageHandler
    {
        protected override Task<HttpResponseMessage> SendAsync(HttpRequestMessage request, CancellationToken cancellationToken) => Task.FromResult(answer(request));
    }
}
