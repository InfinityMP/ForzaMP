// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-or-later; see LICENSE.
using System.Text.Json;
using ForzaMP.Core.Net;
using Xunit;

namespace ForzaMP.Core.Tests;

/// <summary>A server lists friends only; who asked whom comes from the network's list.</summary>
public sealed class LobbyFriendsTests
{
    private static readonly FriendsView Friends = new(true, [], [new FriendRequest("Asker", default)], [new FriendRequest("Asked", default)], null, false, false);

    private static LobbyView Lobby() => LobbyView.None with
    {
        InLobby = true,
        Players =
        [
            new LobbyPlayer("Me", true, LobbyFriendState.None),
            new LobbyPlayer("Mate", false, LobbyFriendState.Friend),
            new LobbyPlayer("ASKER", false, LobbyFriendState.None),
            new LobbyPlayer("asked", false, LobbyFriendState.None),
            new LobbyPlayer("Other", false, LobbyFriendState.None),
        ],
    };

    [Fact]
    public void The_requests_between_the_players_are_shown()
    {
        var view = Launcher.WithRequests(Lobby(), LobbyView.None, Friends);
        Assert.Equal(
            [LobbyFriendState.None, LobbyFriendState.Friend, LobbyFriendState.WantsToBeFriend, LobbyFriendState.RequestSent, LobbyFriendState.None],
            view.Players.Select(p => p.FriendState));
    }

    [Fact]
    public void An_unchanged_lobby_is_the_same_view()
    {
        var lobby = Lobby();
        var shown = Launcher.WithRequests(lobby, LobbyView.None, Friends);
        Assert.Equal(shown, Launcher.WithRequests(lobby, shown, Friends));
    }

    [Fact]
    public void A_servers_friends_list_has_no_requests()
    {
        using var doc = JsonDocument.Parse("""{"cursor":4,"friends":[]}""");
        var list = SeatApi.ParseFriends(doc.RootElement);
        Assert.Equal(4, list.Cursor);
        Assert.Empty(list.Incoming);
        Assert.Empty(list.Outgoing);
    }
}
