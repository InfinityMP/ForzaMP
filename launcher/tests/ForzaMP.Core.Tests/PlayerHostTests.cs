// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-or-later; see LICENSE.
using ForzaMP.Core.Net;
using ForzaMP.Core.Servers;
using Xunit;

namespace ForzaMP.Core.Tests;

/// <summary>Private lobbies on the player's own PC: the program's lines and a seat's addresses. Synthetic ids and addresses.</summary>
public sealed class PlayerHostTests
{
    private const string Seat = "\"lobbyId\":\"l\",\"game\":\"fh2\",\"kind\":\"private\",\"state\":\"seated\",\"grantId\":\"g\",\"udpKey\":\"k\",\"udpEndpoint\":\"203.0.113.7:8142\",\"hostXuid\":\"7\"";

    [Fact]
    public void A_seat_names_every_address_of_its_lobby()
    {
        var seat = SeatApi.ParseSeat(Json.Parse("{" + Seat + ",\"udpCandidates\":[\"198.51.100.1:5000\",\"192.168.0.10:5555\"]}"));
        Assert.Equal("198.51.100.1:5000,192.168.0.10:5555", seat!.UdpCandidates);
        Assert.Null(SeatApi.ParseSeat(Json.Parse("{" + Seat + "}"))!.UdpCandidates);
        Assert.Null(SeatApi.ParseSeat(Json.Parse("{" + Seat + ",\"udpCandidates\":[]}"))!.UdpCandidates);
    }

    [Fact]
    public void The_program_is_told_the_session_on_its_input()
    {
        var line = Json.Parse(PlayerHost.StartLine("https://play.example.test", "s1", "key", "fh2"));
        Assert.Equal("https://play.example.test", line.At("server").Str());
        Assert.Equal("s1", line.At("sessionId").Str());
        Assert.Equal("key", line.At("sessionKey").Str());
        Assert.Equal("fh2", line.At("game").Str());
    }

    [Fact]
    public void Its_lines_become_notes_and_anything_else_is_passed_over()
    {
        var notes = new List<string>();
        using var host = new PlayerHost("none.exe", "https://play.example.test", "none.log", notes.Add, TimeProvider.System);
        host.Said("s1", "{\"state\":\"waiting\"}");
        host.Said("s1", "not json");
        host.Said("s1", null);
        Assert.Empty(notes);
        host.Said("s1", "{\"state\":\"ready\"}");
        host.Said("s1", "{\"state\":\"ended\",\"reason\":\"PRIVATE_NOT_SERVED\"}");
        Assert.Equal(2, notes.Count);
        Assert.Contains("PRIVATE_NOT_SERVED", notes[1], StringComparison.Ordinal);
    }
}
