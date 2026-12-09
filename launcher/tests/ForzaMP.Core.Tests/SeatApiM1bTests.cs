// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-or-later; see LICENSE.
using ForzaMP.Core.Net;
using ForzaMP.Core.Servers;
using Xunit;

namespace ForzaMP.Core.Tests;

/// <summary>M1b on the launcher's side: status protocol and hostKey (SEAT_API.md §8), UPnP (SERVER.md §7.1).</summary>
public sealed class SeatApiM1bTests
{
    private static readonly string HostKey = Convert.ToBase64String([.. Enumerable.Range(1, 32).Select(i => (byte)i)]);

    [Fact]
    public void An_M1b_status_names_its_protocol_and_hostKey()
    {
        var s = SeatApi.ParseStatus(Json.Parse(
            "{\"name\":\"S\",\"seatsTotal\":16,\"seated\":0,\"queued\":0,\"protocol\":2,\"features\":[\"lobbies\",\"localXuid\"],\"hostKey\":\"" + HostKey + "\"}"));
        Assert.NotNull(s);
        Assert.Equal(2, s.Protocol);
        Assert.Equal(HostKey, s.HostKey);
    }

    [Fact]
    public void An_older_status_reads_as_before()
    {
        var s = SeatApi.ParseStatus(Json.Parse("{\"name\":\"S\",\"seatsTotal\":16,\"seated\":0,\"queued\":0,\"protocol\":1,\"features\":[\"lobbies\",\"lanDiscovery\"]}"));
        Assert.NotNull(s);
        Assert.Null(s.HostKey);
        Assert.Null(SeatApi.ParseStatus(Json.Parse("{\"name\":\"S\",\"seatsTotal\":16,\"seated\":0,\"queued\":0}"))!.Protocol);
    }

    [Theory]
    [InlineData("\"short\"")]
    [InlineData("\"AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA\"")] // 44 characters, 33 bytes: not a 32-byte key
    [InlineData("42")]
    public void A_hostKey_of_another_shape_is_none(string value) =>
        Assert.Null(SeatApi.HostKeyOf(Json.Parse("{\"k\":" + value + "}").At("k")));

    [Fact]
    public void M1b_upnp_reads_gateway_cgnat_and_mappings()
    {
        var u = AdminClient.Upnp(Json.Parse(
            "{\"enabled\":true,\"mapped\":{\"tcp\":false,\"udp\":false},\"externalAddress\":null,\"error\":\"no_gateway\",\"gateway\":null,\"cgnat\":false,"
            + "\"mappings\":[{\"purpose\":\"game\",\"protocol\":\"tcp\",\"internalPort\":8140,\"externalAddress\":null,\"externalPort\":null,\"leaseSecs\":null,\"renewAt\":null,\"state\":\"failed\",\"reason\":\"no_gateway\"},"
            + "{\"purpose\":\"link\",\"protocol\":\"udp\",\"internalPort\":8142,\"state\":\"off\",\"reason\":null},"
            + "{\"purpose\":\"game\",\"protocol\":\"udp\",\"internalPort\":8140,\"state\":\"failed\",\"reason\":\"something_new\"}]}"));
        Assert.False(u.Mapped);
        Assert.Equal(3, u.Mappings.Count);
        var game = u.GameMappings();
        Assert.Equal(2, game.Count);
        Assert.Equal(UpnpReason.NoGateway, game[0].Reason);
        Assert.Equal(UpnpReason.Refused, game[1].Reason); // an unknown reason reads as refused
        Assert.Equal(8140, game[0].InternalPort);
    }

    [Fact]
    public void Upnp_cgnat_and_an_older_shape()
    {
        Assert.True(AdminClient.Upnp(Json.Parse("{\"enabled\":true,\"mapped\":{\"tcp\":true,\"udp\":true},\"externalAddress\":\"100.64.0.9\",\"cgnat\":true,\"mappings\":[]}")).Cgnat);
        var old = AdminClient.Upnp(Json.Parse("{\"enabled\":true,\"mapped\":true,\"externalAddress\":\"203.0.113.7\",\"error\":null}"));
        Assert.True(old.Mapped);
        Assert.Empty(old.Mappings);
        Assert.Null(old.Gateway);
    }

    [Fact]
    public void A_profile_keeps_its_hostKey_and_is_found_by_it()
    {
        var config = new ClientConfig { Settings = new LauncherSettings { Server = "http://192.168.1.20:8140", Name = "Sample", Pin = "123456" } }.Remembering()
            .NotingHostKey("http://192.168.1.20:8140", HostKey);
        Assert.Equal(HostKey, config.HostKeyFor("192.168.1.20:8140"));
        var again = ClientConfig.Parse(config.ToToml());
        Assert.Equal(HostKey, again.HostKeyFor("http://192.168.1.20:8140"));
        Assert.Equal("123456", again.ProfileByHostKey(HostKey, "sample")?.Pin);
        Assert.Null(again.ProfileByHostKey(HostKey, "Other"));
        Assert.Null(again.ProfileByHostKey(null, "Sample"));
        // a save of the same profile keeps the key
        Assert.Equal(HostKey, again.Remembering().HostKeyFor("http://192.168.1.20:8140"));
    }
}
