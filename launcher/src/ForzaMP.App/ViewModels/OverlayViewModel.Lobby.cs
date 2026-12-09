// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-or-later; see LICENSE.
using System.Collections.ObjectModel;
using System.Windows.Input;
using ForzaMP.Core;

namespace ForzaMP.App.ViewModels;

/// <summary>A player of the lobby as a gamercard. The same instance while they stay in the lobby (the focus stays).</summary>
public sealed class LobbyCard : ObservableObject
{
    private LobbyPlayer _player;
    private string _relationText = "";

    public LobbyCard(LobbyPlayer player, Action<LobbyCard> open)
    {
        _player = player ?? throw new ArgumentNullException(nameof(player));
        Name = player.Gamertag;
        OpenCommand = new RelayCommand(() => open(this));
    }

    public string Name { get; }

    public LobbyPlayer Player => _player;

    public bool IsYou => _player.IsYou;

    public LobbyFriendState Relation => _player.FriendState;

    /// <summary>"Friend", "Request sent", "Wants to be your friend", or "".</summary>
    public string RelationText
    {
        get => _relationText;
        private set => Set(ref _relationText, value);
    }

    public ICommand OpenCommand { get; }

    internal void Update(LobbyPlayer player, string relation)
    {
        var changed = _player != player;
        _player = player;
        RelationText = relation;
        if (changed)
        {
            Raise(nameof(Player));
            Raise(nameof(Relation));
            Raise(nameof(IsYou));
        }
    }
}

/// <summary>The overlay's Lobby entry: the players as cards, and one player's actions in the pane (A on a card).</summary>
public sealed partial class OverlayViewModel
{
    private LobbyCard? _player;

    /// <summary>The lobby's players, the player first: changed in place.</summary>
    public ObservableCollection<LobbyCard> Cards { get; } = [];

    /// <summary>The card whose actions are open in the pane; null: the grid.</summary>
    public LobbyCard? Player
    {
        get => _player;
        private set
        {
            if (Set(ref _player, value))
            {
                Raise(nameof(PlayerOpen));
                RaisePlayer();
                RefreshHints();
            }
        }
    }

    public bool PlayerOpen => _player is not null;

    /// <summary>The card the grid gives the focus to when a player's actions close.</summary>
    public LobbyCard? LastCard { get; private set; }

    /// <summary>"6 of 12 players" (only "6 players" while the server gives no capacity).</summary>
    public string LobbyCount => Launcher.Lobby.Capacity is { } capacity
        ? S.Format("overlay.lobby.count", ("n", Count(Launcher.Lobby.Players.Count)), ("total", Count(capacity)))
        : S.Format("overlay.lobby.count_open", ("n", Count(Launcher.Lobby.Players.Count)));

    /// <summary>"Open lobby" / "Private lobby" (the server's kind), or "" when it did not say.</summary>
    public string LobbyKindText => Launcher.Lobby.Kind switch
    {
        LobbyKind.Open => S["overlay.lobby.open"],
        LobbyKind.Private => S["overlay.lobby.private"],
        _ => "",
    };

    /// <summary>The Lobby pane's line under its title: the kind and the count ("Not in a lobby" out of one).</summary>
    public string LobbySubtitle => !Launcher.Lobby.InLobby ? S["overlay.lobby.none"]
        : LobbyKindText.Length > 0 ? LobbyKindText + " · " + LobbyCount : LobbyCount;

    /// <summary>Invite Friends shows: an FM5 private lobby, an FH2 lobby of any kind, an FH3 open lobby (<see cref="InviteRules.InviteShown"/>).</summary>
    public bool InviteShown => InviteRules.InviteShown(Launcher.Lobby, Launcher.SessionGame);

    /// <summary>Invite Friends works; a private lobby's other members see it greyed with "Only the lobby leader can invite".</summary>
    public bool CanInviteHere => InviteRules.CanInvite(Launcher.Lobby, Launcher.SessionGame);

    public bool InviteNotLeader => InviteShown && !CanInviteHere;

    /// <summary>"Free Roam", "Car Meet", "Road Trip", "Race"; null for an activity the catalogs do not know.</summary>
    private string? ActivityLabel(string? activity) =>
        activity is { Length: > 0 } && S["invites.activity." + activity] is var label && label != "invites.activity." + activity ? label : null;

    /// <summary>Invite Friends: the friends list in invite mode (Done comes back here).</summary>
    public ICommand InviteFriendsCommand { get; private set; } = null!;

    private void InitLobby()
    {
        FriendCommand = RelayCommand.Async(FriendAsync, () => _player is { Relation: LobbyFriendState.None or LobbyFriendState.WantsToBeFriend, IsYou: false } && !Launcher.Friends.Busy);
        ReportPlayerCommand = new RelayCommand(() =>
        {
            if (_player is { } card)
            {
                Shell.Navigate(new ReportViewModel(Shell, card.Name));
            }
        }, () => _player is { IsYou: false } && ReportViewModel.Allowed(Launcher));
        InviteFriendsCommand = new RelayCommand(() => OpenInviteMode(closesOverlay: false), () => CanInviteHere);
        InitLobbyActions();
        SyncLobby();
    }

    private string RelationText(LobbyPlayer player) => player.IsYou ? "" : player.FriendState switch
    {
        LobbyFriendState.Friend => S["overlay.lobby.friend"],
        LobbyFriendState.RequestSent => S["overlay.lobby.sent"],
        LobbyFriendState.WantsToBeFriend => S["overlay.lobby.wants"],
        _ => "",
    };

    /// <summary>In place: a player who stays keeps their card (and the focus on it).</summary>
    private void SyncLobby()
    {
        var lobby = Launcher.Lobby;
        var players = lobby.InLobby ? lobby.Players.OrderByDescending(p => p.IsYou).ToList() : [];
        for (var i = Cards.Count - 1; i >= 0; i--)
        {
            if (players.All(p => !string.Equals(p.Gamertag, Cards[i].Name, StringComparison.OrdinalIgnoreCase)))
            {
                Cards.RemoveAt(i);
            }
        }
        for (var i = 0; i < players.Count; i++)
        {
            var player = players[i];
            var at = -1;
            for (var j = i; j < Cards.Count; j++)
            {
                if (string.Equals(Cards[j].Name, player.Gamertag, StringComparison.OrdinalIgnoreCase))
                {
                    at = j;
                    break;
                }
            }
            if (at < 0)
            {
                Cards.Insert(i, new LobbyCard(player, OpenPlayer));
            }
            else if (at != i)
            {
                Cards.Move(at, i);
            }
            Cards[i].Update(player, RelationText(player));
        }
        if (_player is { } open && (!Cards.Contains(open) || !lobby.InLobby))
        {
            Player = null; // they left the lobby
        }
        SyncLobbyActions();
        RaisePlayer();
    }

    private void OpenPlayer(LobbyCard card)
    {
        if (card.IsYou)
        {
            return; // nothing to do to yourself here
        }
        LastCard = card;
        Player = card;
        RequestFocus(OverlayFocusTarget.Pane);
    }

    private void ClosePlayer(bool focus)
    {
        if (_player is null)
        {
            return;
        }
        Player = null;
        if (focus)
        {
            RequestFocus(OverlayFocusTarget.Card);
        }
    }

    // ── a player's actions ──

    private void RaisePlayer()
    {
        Raise(nameof(FriendLabel));
        Raise(nameof(CanFriend));
        Raise(nameof(FriendStatus));
        Raise(nameof(CanKick));
        CommandManager.InvalidateRequerySuggested();
    }

    /// <summary>"Add Friend" or "Accept Request".</summary>
    public string FriendLabel => _player?.Relation == LobbyFriendState.WantsToBeFriend ? S["overlay.lobby.accept"] : S["overlay.lobby.add"];

    /// <summary>Not friends yet, and no request of the player's waits: the friend button is there.</summary>
    public bool CanFriend => _player is { Relation: LobbyFriendState.None or LobbyFriendState.WantsToBeFriend };

    /// <summary>What they are to the player when there is nothing to ask ("Friend", "Request sent").</summary>
    public string FriendStatus => CanFriend ? "" : _player?.RelationText ?? "";

    public ICommand FriendCommand { get; private set; } = null!;

    private async Task FriendAsync()
    {
        if (_player is not { } card)
        {
            return;
        }
        if (card.Relation == LobbyFriendState.WantsToBeFriend)
        {
            await Launcher.AcceptFriendAsync(card.Name).ConfigureAwait(true);
        }
        else
        {
            await Launcher.AddFriendAsync(card.Name).ConfigureAwait(true);
        }
    }

    /// <summary>Report Abuse, with the name filled in (registered and 18+ only, as in Settings › Online).</summary>
    public ICommand ReportPlayerCommand { get; private set; } = null!;
}
