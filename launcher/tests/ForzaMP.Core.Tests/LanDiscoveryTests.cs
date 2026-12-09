// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-or-later; see LICENSE.
using System.Net;
using System.Text;
using ForzaMP.Core.Net;
using Xunit;

namespace ForzaMP.Core.Tests;

/// <summary>LAN discovery's query and answer (SERVER.md §11).</summary>
public sealed class LanDiscoveryTests
{
    private static readonly byte[] Nonce = [.. Enumerable.Range(0, 16).Select(i => (byte)i)];
    private const string NonceHex = "000102030405060708090a0b0c0d0e0f";
    private static readonly string HostKey = Convert.ToBase64String([.. Enumerable.Range(1, 32).Select(i => (byte)i)]);
    private static readonly IPEndPoint Source = new(IPAddress.Parse("192.168.1.20"), 8141);

    private static string Sample(string? nonce = null, string? extra = null, string? baseUrl = "\"http://192.168.1.20:8140\"") =>
        "{\"v\":1,\"nonce\":\"" + (nonce ?? NonceHex) + "\",\"name\":\"Sample's server\",\"hostKey\":\"" + HostKey + "\",\"httpPort\":8140,"
        + (baseUrl is null ? "" : "\"baseUrl\":" + baseUrl + ",")
        + "\"udpPort\":8140,\"games\":[\"fh2\",\"fh3\",\"fm5\"],\"players\":3,\"capacity\":16,\"queued\":0,\"full\":false,\"version\":\"4.0.0\",\"protocol\":2"
        + (extra ?? ",\"features\":[\"lobbies\",\"invites\",\"voice\",\"queue\",\"admin\",\"lanDiscovery\"]") + "}";

    private static LanServer? Parse(string json, IPEndPoint? from = null) =>
        LanDiscovery.ParseAnswer(Encoding.UTF8.GetBytes(json), from ?? Source, [NonceHex]);

    [Fact]
    public void Query_is_21_bytes_magic_version_nonce()
    {
        var q = LanDiscovery.Query(Nonce);
        Assert.Equal(21, q.Length);
        Assert.Equal("FIDQ"u8.ToArray(), q[..4]);
        Assert.Equal(1, q[4]);
        Assert.Equal(Nonce, q[5..]);
        Assert.Equal(NonceHex, LanDiscovery.NonceHex(Nonce));
    }

    [Fact]
    public void Query_refuses_a_nonce_of_another_length() =>
        Assert.Throws<ArgumentException>(() => LanDiscovery.Query(new byte[15]));

    [Fact]
    public void The_contract_sample_reads_whole()
    {
        var s = Parse(Sample());
        Assert.NotNull(s);
        Assert.Equal("Sample's server", s.Name);
        Assert.Equal("http://192.168.1.20:8140", s.BaseUrl);
        Assert.Equal(HostKey, s.HostKey);
        Assert.Equal(["fh2", "fh3", "fm5"], s.Games);
        Assert.Equal(3, s.Players);
        Assert.Equal(16, s.Capacity);
        Assert.False(s.Full);
        Assert.Equal("4.0.0", s.Version);
        Assert.Equal(2, s.Protocol);
    }

    [Fact]
    public void A_nonce_not_ours_is_dropped() => Assert.Null(Parse(Sample(nonce: "ffffffffffffffffffffffffffffffff")));

    [Fact]
    public void Another_format_version_is_dropped() => Assert.Null(Parse(Sample().Replace("\"v\":1", "\"v\":2", StringComparison.Ordinal)));

    [Fact]
    public void An_answer_past_1200_bytes_is_dropped()
    {
        var big = Sample(extra: ",\"pad\":\"" + new string('x', 1200) + "\"");
        Assert.Null(Parse(big));
    }

    [Fact]
    public void Not_json_is_dropped() => Assert.Null(LanDiscovery.ParseAnswer("FIDQ"u8, Source, [NonceHex]));

    [Fact]
    public void Without_baseUrl_the_source_address_and_httpPort_are_used()
    {
        var s = Parse(Sample(baseUrl: null), new IPEndPoint(IPAddress.Parse("10.0.0.5"), 8141));
        Assert.Equal("http://10.0.0.5:8140", s?.BaseUrl);
    }

    [Theory]
    [InlineData("\"https://192.168.1.20:8140\"")]
    [InlineData("\"http://0.0.0.0:8140\"")]
    [InlineData("\"http://example.net:8140\"")]
    [InlineData("\"http://192.168.1.20:8140/elsewhere\"")]
    [InlineData("42")]
    public void A_baseUrl_that_is_not_http_ipv4_port_falls_back_to_the_source(string baseUrl) =>
        Assert.Equal("http://192.168.1.20:8140", Parse(Sample(baseUrl: baseUrl), new IPEndPoint(IPAddress.Parse("192.168.1.20"), 50000))?.BaseUrl);

    [Fact]
    public void No_name_is_no_server() => Assert.Null(Parse(Sample().Replace("Sample's server", "", StringComparison.Ordinal)));

    [Fact]
    public void Full_comes_from_the_answer_else_from_the_counts()
    {
        Assert.True(Parse(Sample().Replace("\"full\":false", "\"full\":true", StringComparison.Ordinal))!.Full);
        Assert.True(Parse(Sample().Replace("\"full\":false,", "", StringComparison.Ordinal).Replace("\"players\":3", "\"players\":16", StringComparison.Ordinal))!.Full);
    }

    [Fact]
    public void Zero_games_is_a_server()
    {
        var s = Parse(Sample().Replace("[\"fh2\",\"fh3\",\"fm5\"]", "[]", StringComparison.Ordinal));
        Assert.NotNull(s);
        Assert.Empty(s.Games);
    }

    [Fact]
    public void A_bad_hostKey_is_none() => Assert.Null(Parse(Sample().Replace(HostKey, "not-a-key", StringComparison.Ordinal))!.HostKey);

    [Theory]
    [InlineData("192.168.1.20", "255.255.255.0", "192.168.1.255")]
    [InlineData("10.1.2.3", "255.0.0.0", "10.255.255.255")]
    [InlineData("172.16.5.4", "255.255.240.0", "172.16.15.255")]
    public void Directed_broadcast(string ip, string mask, string broadcast) =>
        Assert.Equal(IPAddress.Parse(broadcast), LanDiscovery.DirectedBroadcast(IPAddress.Parse(ip), IPAddress.Parse(mask)));

    [Fact]
    public void A_point_to_point_address_has_no_directed_broadcast() =>
        Assert.Null(LanDiscovery.DirectedBroadcast(IPAddress.Parse("100.64.1.2"), IPAddress.Parse("255.255.255.255")));
}
