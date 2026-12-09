// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-or-later; see LICENSE.
using System.Collections.ObjectModel;
using System.Globalization;
using System.Text;
using System.Windows.Input;
using ForzaMP.App.Controls;
using ForzaMP.App.Input;
using ForzaMP.Core;

using CoreStrings = ForzaMP.Core.Strings;

namespace ForzaMP.App.ViewModels;

/// <summary>Where the overlay page wants the focus (its view does it).</summary>
public enum OverlayFocusTarget
{
    /// <summary>The selected entry of the list at the left.</summary>
    List,

    /// <summary>The first stop of the pane at the right.</summary>
    Pane,

    /// <summary>The card of <see cref="OverlayViewModel.LastCard"/> in the lobby's grid.</summary>
    Card,

    /// <summary>The Lobby pane's first stop (the player's lobby changed: made, joined, left, removed).</summary>
    LobbyTop,
}

/// <summary>
/// Overlay mode's page (launcher/docs/OVERLAY.md, DESIGN.md §11): the launcher over a running game, in Settings' shape.
/// A list of entries at the left, the focused one's pane at the right: Game (the game's picture, Back to Game, Quit
/// Game), Lobby (online: the players as cards, a player's actions, the lobby's own actions; out of a lobby, a private one
/// to make and the open ones to join), Friends (the friends panel's
/// content), Connection (the server and a block to copy for a bug report) and Settings (the
/// whole Settings page, over the game). B in a pane goes back to the list; B on the list or the Game pane goes back to the game.
/// The shell opens it (<see cref="ShellViewModel.EnterOverlay"/>) and drops it when overlay mode ends. The lobby's
/// cards and a player's actions are in OverlayViewModel.Lobby.cs.
/// </summary>
public sealed partial class OverlayViewModel : PageViewModel
{
    public const string GameKey = "game";
    public const string LobbyKey = "lobby";
    public const string FriendsKey = "friends";
    public const string ConnectionKey = "connection";
    public const string SettingsKey = "settings";

    private CategoryEntry _entry;
    private bool _inPane;

    public OverlayViewModel(ShellViewModel shell)
        : base(shell)
    {
        Entries = [];
        SyncEntries();
        _entry = Entries[0];
        BackCommand = new RelayCommand(() => Shell.LeaveOverlay());
        QuitCommand = RelayCommand.Async(() => Shell.QuitGameAsync());
        MenuCommand = new RelayCommand(() => Shell.LeaveOverlay(toMenu: true));
        SettingsCommand = new RelayCommand(() => Shell.Navigate(Routes.Settings));
        CopyCommand = new RelayCommand(CopyDetails);
        InitLobby();
    }

    /// <summary>Game, Lobby (online, or in a lobby), Friends, Connection, Settings: changed in place.</summary>
    public ObservableCollection<CategoryEntry> Entries { get; }

    /// <summary>The entry the pane shows (the list's selection follows the focus).</summary>
    public CategoryEntry Entry
    {
        get => _entry;
        set
        {
            if (value is null || !Set(ref _entry, value))
            {
                return;
            }
            if (value.Key != LobbyKey)
            {
                ClosePlayer(focus: false);
            }
            Raise(nameof(EntryKey));
            Raise(nameof(IsGame));
            Raise(nameof(ListFirst));
            Raise(nameof(EntryTitle));
            Raise(nameof(EntrySubtitle));
            RefreshHints();
        }
    }

    public string EntryKey => _entry.Key;

    public bool IsGame => _entry.Key == GameKey;

    /// <summary>The page opens with the focus on the list's entry (every entry but Game, whose Back to Game has it).</summary>
    public bool ListFirst => !IsGame && !(InFriends && Shell.FriendsPanel.InviteMode);

    /// <summary>On an entry (<c>--overlay-page lobby</c>); an entry that is not there leaves the Game.</summary>
    public OverlayViewModel At(string? key)
    {
        if (Entries.FirstOrDefault(e => e.Key == key) is { } entry)
        {
            Entry = entry;
        }
        return this;
    }

    /// <summary>The view tells where the focus is: in the pane, or on the list.</summary>
    public bool InPane
    {
        get => _inPane;
        set
        {
            if (Set(ref _inPane, value))
            {
                RefreshHints();
            }
        }
    }

    /// <summary>The view moves the focus there.</summary>
    public event EventHandler<OverlayFocusTarget>? FocusRequested;

    private void RequestFocus(OverlayFocusTarget target) => FocusRequested?.Invoke(this, target);

    private void SyncEntries()
    {
        var wanted = new List<CategoryEntry>
        {
            new(GameKey, S["overlay.game"], Icon: "Gamepad"),
        };
        if (Launcher.Lobby.InLobby || Launcher.OnlineEnabled)
        {
            wanted.Add(new CategoryEntry(LobbyKey, S["overlay.lobby"], Icon: "Globe"));
        }
        wanted.Add(new CategoryEntry(FriendsKey, S["overlay.friends"], Icon: "Friends"));
        wanted.Add(new CategoryEntry(ConnectionKey, S["overlay.connection"], Icon: "Signal"));
        wanted.Add(new CategoryEntry(SettingsKey, S["overlay.settings"], SeparatorBefore: true, Icon: "Settings"));
        if (Entries.SequenceEqual(wanted))
        {
            return;
        }
        var selected = Entries.Count > 0 ? _entry.Key : GameKey;
        for (var i = Entries.Count - 1; i >= 0; i--)
        {
            if (!wanted.Contains(Entries[i]))
            {
                Entries.RemoveAt(i);
            }
        }
        for (var i = 0; i < wanted.Count; i++)
        {
            if (i >= Entries.Count || !Equals(Entries[i], wanted[i]))
            {
                Entries.Insert(i, wanted[i]);
            }
        }
        if (Entries.Count == 0)
        {
            return;
        }
        // the entry shown stays (also when its lock changed); a lobby that ended leaves the pane on the Game
        if (_entry is not null)
        {
            _entry = Entries.FirstOrDefault(e => e.Key == selected) ?? Entries[0];
            Raise(nameof(Entry));
            Raise(nameof(EntryKey));
            Raise(nameof(IsGame));
            Raise(nameof(ListFirst));
        }
    }

    // ── the page ──

    public override IReadOnlyList<Hint> Hints
    {
        get
        {
            if (InFriends && Shell.FriendsPanel.InviteMode)
            {
                return [new Hint(PadButton.B, S["hint.done"]), new Hint(PadButton.A, S["hint.invite"])];
            }
            if (InFriends && _inPane)
            {
                return [new Hint(PadButton.Y, S["hint.invite"]), new Hint(PadButton.X, S["hint.join"]), new Hint(PadButton.B, S["hint.back"]), new Hint(PadButton.A, S["hint.ok"])];
            }
            var hints = new List<Hint> { new(PadButton.Y, S["hint.friends"]) };
            hints.Add((_inPane && !IsGame) || Player is not null ? new Hint(PadButton.B, S["hint.back"]) : new Hint(PadButton.B, S["overlay.back"]));
            hints.Add(new Hint(PadButton.A, S["hint.ok"]));
            return hints;
        }
    }

    /// <summary>B: a player's actions close, a pane gives the focus back to the list; the list and the Game pane go back to the game.</summary>
    public override bool OnBack()
    {
        if (InFriends && Shell.FriendsPanel.InviteMode)
        {
            EndInviteMode();
            return true;
        }
        if (Player is not null)
        {
            ClosePlayer(focus: true);
            return true;
        }
        if (_inPane && !IsGame)
        {
            RequestFocus(OverlayFocusTarget.List);
            return true;
        }
        Shell.LeaveOverlay();
        return true;
    }

    public override void OnEnter()
    {
        Shell.FriendsPanel.InviteModeDone += OnInviteModeDone;
    }

    public override void OnLeave()
    {
        Shell.FriendsPanel.InviteModeDone -= OnInviteModeDone;
    }

    /// <summary>X and Y in the Friends pane are the friends list's (join, invite: INVITES.md §4).</summary>
    public override bool OnButton(PadButton button) =>
        InFriends && (_inPane || Shell.FriendsPanel.InviteMode) && button is PadButton.X or PadButton.Y && Shell.FriendsPanel.OnButton(button);

    private bool InFriends => _entry.Key == FriendsKey;

    // ── invite mode (INVITES.md §5) ──

    /// <summary>Where Done in invite mode goes: back to the game (it opened the overlay), the Lobby entry, or nowhere.</summary>
    private enum InviteReturn { None, Game, Lobby }

    private InviteReturn _inviteReturn;

    /// <summary>
    /// The friends list in invite mode, in the Friends pane with the focus on it: the game's Invite friends asked
    /// (<paramref name="closesOverlay"/>: the overlay was closed, and Done closes it again), or the Lobby pane's button.
    /// </summary>
    public void OpenInviteMode(bool closesOverlay)
    {
        _inviteReturn = closesOverlay ? InviteReturn.Game : _entry.Key == LobbyKey ? InviteReturn.Lobby : InviteReturn.None;
        if (Entries.FirstOrDefault(e => e.Key == FriendsKey) is { } friends)
        {
            Entry = friends;
        }
        Shell.FriendsPanel.InviteMode = true;
        Raise(nameof(ListFirst));
        Raise(nameof(EntryTitle));
        Raise(nameof(EntrySubtitle));
        RefreshHints();
        RequestFocus(OverlayFocusTarget.Pane);
    }

    private void OnInviteModeDone(object? sender, EventArgs e) => EndInviteMode();

    /// <summary>Done (B): the plain list again, and back where invite mode came from.</summary>
    private void EndInviteMode()
    {
        var back = _inviteReturn;
        _inviteReturn = InviteReturn.None;
        Shell.FriendsPanel.InviteMode = false;
        Raise(nameof(ListFirst));
        Raise(nameof(EntryTitle));
        Raise(nameof(EntrySubtitle));
        RefreshHints();
        switch (back)
        {
            case InviteReturn.Game:
                Shell.LeaveOverlay();
                break;
            case InviteReturn.Lobby when Entries.FirstOrDefault(e => e.Key == LobbyKey) is { } lobby:
                Entry = lobby;
                RequestFocus(OverlayFocusTarget.Pane);
                break;
            default:
                RequestFocus(OverlayFocusTarget.Pane);
                break;
        }
    }

    public override void OnStateChanged()
    {
        SyncEntries();
        SyncLobby();
        base.OnStateChanged();
        RefreshHints();
        CommandManager.InvalidateRequerySuggested();
    }

    /// <summary>The language changed: the page again, on the same entry.</summary>
    public override PageViewModel? Recreate() => new OverlayViewModel(Shell).At(_entry.Key);

    // ── Game ──

    /// <summary>The running game's name: the one of the install's games that runs, else the first, else the target's.</summary>
    public string GameName
    {
        get
        {
            var games = Launcher.Games;
            if (games.FirstOrDefault(g => g.Id == Launcher.RunningGame) is { } running)
            {
                return running.Name;
            }
            if (games.Count > 0)
            {
                return games[0].Name;
            }
            var id = Launcher.Game.Install?.TargetId ?? Launcher.Settings.Target;
            return Launcher.Game.Targets.FirstOrDefault(t => string.Equals(t.Id, id, StringComparison.OrdinalIgnoreCase))?.DisplayName ?? id;
        }
    }

    private string Host => ProfileForm.HostOf(Launcher.Settings.Server);

    private static string Count(int n) => n.ToString(CultureInfo.CurrentCulture);

    /// <summary>"Playing on play.example.net · 12/32", or "Playing offline".</summary>
    public string PlayingText => Launcher.OnlineEnabled
        ? S.Format("overlay.playing_on", ("server", Host), ("seated", Count(Launcher.Server.Seated)), ("total", Count(Launcher.Server.SeatsTotal)))
        : S["overlay.playing_offline"];

    public bool ShowGameMenu => Shell.OverlayHasMenu;

    public string GameMenuLabel => S["overlay.game_menu"];

    /// <summary>Back to the game (the picture grows back over the stage).</summary>
    public ICommand BackCommand { get; }

    /// <summary>"Quit Game": the question, then the game ends (Shell.QuitGameAsync).</summary>
    public ICommand QuitCommand { get; }

    /// <summary>Back to the game with its own menu open (only when the game can be told to).</summary>
    public ICommand MenuCommand { get; }

    // ── the pane's title (every entry but Game) ──

    public string EntryTitle => _entry.Key switch
    {
        LobbyKey => Launcher.Lobby.Name is { Length: > 0 } name ? name
            : Launcher.Lobby.InLobby && ActivityLabel(Launcher.Lobby.Activity) is { } activity ? activity // an open lobby has no name
            : S["overlay.lobby"],
        FriendsKey => Shell.FriendsPanel.Title,
        _ => _entry.Title,
    };

    public string EntrySubtitle => _entry.Key switch
    {
        LobbyKey => LobbySubtitle,
        FriendsKey => Shell.FriendsPanel.InviteMode ? "" : Shell.FriendsPanel.Summary,
        ConnectionKey => Launcher.OnlineEnabled ? Host : S["overlay.playing_offline"],
        SettingsKey => S["overlay.settings.caption"],
        _ => "",
    };

    // ── Connection ──

    public bool Online => Launcher.OnlineEnabled;

    public string ServerName => Launcher.Server.Name is { Length: > 0 } name ? name : Host;

    public string ServerAddress => Host;

    public string ServerStatus => CoreStrings.ServerPill(Launcher.Server);

    public string ServerTone => Launcher.Server.State switch
    {
        ServerState.Online => "good",
        ServerState.Offline => "bad",
        ServerState.Checking => "busy",
        _ => "muted",
    };

    public string PlayersText => S.Format("overlay.connection.players_value",
        ("seated", Count(Launcher.Server.Seated)), ("total", Count(Launcher.Server.SeatsTotal)), ("queued", Count(Launcher.Server.Queued)));

    public string SeatText => Launcher.Session.Status;

    /// <summary>What the player copies into a bug report: in English on purpose, as the bug reports are (DESIGN.md §7).</summary>
    public string Details
    {
        get
        {
            var s = Launcher.Server;
            var session = Launcher.Session;
            var install = Launcher.Game.Install;
            var text = new StringBuilder();
            if (Launcher.OnlineEnabled)
            {
                text.Append(CultureInfo.InvariantCulture, $"Server: {Host}{(s.Name is { Length: > 0 } n ? $" ({n})" : "")}\n");
                text.Append(CultureInfo.InvariantCulture, $"Server state: {s.State}, {s.Seated}/{s.SeatsTotal} seated, {s.Queued} queued\n");
                text.Append(CultureInfo.InvariantCulture, $"Seat: {session.State}{(session.Phase is { } phase ? " / " + phase : "")}{(session.Phase == SeatPhase.Queued ? $" #{session.QueuePosition}" : "")}\n");
            }
            else
            {
                text.Append("Server: none (offline)\n");
            }
            var lobby = Launcher.Lobby;
            if (lobby.InLobby)
            {
                text.Append(CultureInfo.InvariantCulture, $"Lobby: {lobby.LobbyId ?? "?"} ({lobby.Kind?.ToString() ?? "unknown kind"}), {lobby.Players.Count}/{(lobby.Capacity is { } cap ? cap.ToString(CultureInfo.InvariantCulture) : "?")}\n");
            }
            text.Append(CultureInfo.InvariantCulture, $"Game: {GameName}{(install is null ? "" : $" ({install.TargetId} {install.GameVersion}, runtime {install.Version})")}\n");
            text.Append(CultureInfo.InvariantCulture, $"Launcher: ForzaMP {Launcher.Version}");
            return text.ToString();
        }
    }

    public ICommand CopyCommand { get; }

    private void CopyDetails()
    {
        try
        {
            System.Windows.Clipboard.SetDataObject(Details, copy: true);
            Shell.ShowToast(S["overlay.connection.copied"], "", ToastKind.Success);
        }
        catch (System.Runtime.InteropServices.ExternalException)
        {
            Shell.ShowToast(S["overlay.connection.copy_failed"], "", ToastKind.Error);
        }
    }

    // ── Settings ──

    /// <summary>The whole Settings page, over the game (B comes back here).</summary>
    public ICommand SettingsCommand { get; }
}
