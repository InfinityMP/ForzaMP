// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-or-later; see LICENSE.
using System.Windows.Input;
using ForzaMP.Core;

namespace ForzaMP.App.ViewModels;

/// <summary>
/// The overlay's Lobby entry, the lobby's own actions (SEAT_API.md §15, through <see cref="ILauncher"/>). Lobbies are made and found
/// in the game only (owner, 2026-11-24): the pane shows the lobby the player is in, and out of one only says so. The leader of a
/// private one renames it, chooses who can join and removes players (from a player's actions); anyone leaves (the game is moved
/// out by the hook). Nothing is offered until a game session holds a seat (the server refuses it then: <c>SESSION_REQUIRED</c>).
/// Every refusal is the Core's notice toast, as for the other lobby actions.
/// </summary>
public sealed partial class OverlayViewModel
{
    private string _lobbyNameEdit = "";
    private string? _seenLobbyId;
    private string? _seenLobbyName;

    /// <summary>A game session holds a seat: the lobby actions work (the roster and every route need one).</summary>
    public bool LobbySeated => Launcher.Session.Seated;

    public bool InLobby => Launcher.Lobby.InLobby;

    /// <summary>
    /// Out of a lobby, the pane's one line: "Load your game to access lobbies." until seated, then "You're not in a lobby…" (lobbies are
    /// made and found in the game); "" in one.
    /// </summary>
    public string LobbyNote => !LobbySeated ? S["core.notice.load_game"] : !InLobby ? S["overlay.lobby.not_in"] : "";

    public bool ShowLobbyNote => LobbyNote.Length > 0;

    /// <summary>The leader's settings of their private lobby: its name, who can join.</summary>
    public bool ShowLobbySettings => Launcher.Lobby.IsLeader;

    /// <summary>The leader's new name for the lobby (starts as its name).</summary>
    public string LobbyNameEdit
    {
        get => _lobbyNameEdit;
        set
        {
            if (Set(ref _lobbyNameEdit, value ?? ""))
            {
                CommandManager.InvalidateRequerySuggested();
            }
        }
    }

    public ICommand RenameLobbyCommand { get; private set; } = null!;

    /// <summary>
    /// Who can join the leader's lobby: invitees only, or the leader's friends too. As the player last set it (the roster does not
    /// say); the server's default, friends, for a lobby made elsewhere.
    /// </summary>
    public bool LobbyInvitedOnly
    {
        // the server's own value when it gives one (CR-S166), else the last choice made here
        get => Launcher.Lobby.WhoCanJoin is { } who ? who == "invited"
            : Launcher.Lobby.LobbyId is { } id && Shell.LobbyInvitedOnly.TryGetValue(id, out var only) && only;
        set
        {
            var lobby = Launcher.Lobby;
            if (!lobby.IsLeader || lobby.LobbyId is not { } id || value == LobbyInvitedOnly)
            {
                return;
            }
            Shell.LobbyInvitedOnly[id] = value;
            Raise(nameof(LobbyInvitedOnly));
            RelayCommand.Async(() => Launcher.SetLobbyAsync(null, value)).Execute(null);
        }
    }

    /// <summary>"048 291": the private lobby's PIN, for its members to pass on; "" without one.</summary>
    public string LobbyPinText => Launcher.Lobby is { IsPrivate: true, Pin: { } pin } ? LobbyPin.Spaced(pin) : "";

    /// <summary>Join with a PIN shows (<see cref="InviteRules.PinShown"/>).</summary>
    public bool JoinPinShown => InviteRules.PinShown(Launcher.Lobby, LobbySeated, Launcher.SessionGame);

    public bool ShowLobbyButtons => InviteShown || JoinPinShown;

    /// <summary>Join with a PIN: the on-screen keyboard's digits (a real keyboard types into it too), OK joins.</summary>
    public ICommand JoinPinCommand { get; private set; } = null!;

    /// <summary>Leave Lobby (asked first).</summary>
    public ICommand LeaveLobbyCommand { get; private set; } = null!;

    /// <summary>The leader on another player's actions: Remove from Lobby.</summary>
    public bool CanKick => _player is { IsYou: false } && Launcher.Lobby.IsLeader;

    public ICommand KickCommand { get; private set; } = null!;

    private void InitLobbyActions()
    {
        RenameLobbyCommand = RelayCommand.Async(RenameLobbyAsync, () => Launcher.Lobby.IsLeader && LobbyNameEdit.Trim() is { Length: > 0 } name && name != Launcher.Lobby.Name);
        JoinPinCommand = new RelayCommand(() => Shell.OpenKeyboard(new KeyboardViewModel(Shell, S["overlay.lobby.join_pin_title"], "", LobbyPin.Length,
            KeyboardCharset.Digits, masked: false, pin => RelayCommand.Async(() => Launcher.JoinByPinAsync(pin)).Execute(null))), () => JoinPinShown);
        LeaveLobbyCommand = RelayCommand.Async(LeaveLobbyAsync, () => Launcher.Lobby.InLobby);
        KickCommand = RelayCommand.Async(KickAsync, () => CanKick);
        _seenLobbyId = Launcher.Lobby.LobbyId;
    }

    /// <summary>After every change: the leader's name field follows the lobby's name; the focus moves when the lobby changed.</summary>
    private void SyncLobbyActions()
    {
        var lobby = Launcher.Lobby;
        var id = lobby.InLobby ? lobby.LobbyId : null;
        if (id != _seenLobbyId || lobby.Name != _seenLobbyName)
        {
            _seenLobbyName = lobby.Name;
            LobbyNameEdit = lobby.Name ?? "";
        }
        var changedLobby = id != _seenLobbyId;
        _seenLobbyId = id;
        if (changedLobby && _entry.Key == LobbyKey && _inPane && _player is null)
        {
            RequestFocus(OverlayFocusTarget.LobbyTop); // joined in the game, left or removed: the stop that had the focus may be gone
        }
        Raise(nameof(LobbySeated));
        Raise(nameof(InLobby));
        Raise(nameof(LobbyNote));
        Raise(nameof(ShowLobbyNote));
        Raise(nameof(ShowLobbySettings));
        Raise(nameof(LobbyInvitedOnly));
        Raise(nameof(InviteShown));
        Raise(nameof(CanInviteHere));
        Raise(nameof(InviteNotLeader));
        Raise(nameof(LobbyPinText));
        Raise(nameof(JoinPinShown));
        Raise(nameof(ShowLobbyButtons));
    }

    private async Task RenameLobbyAsync()
    {
        if (LobbyNameEdit.Trim() is { Length: > 0 } name)
        {
            await Launcher.SetLobbyAsync(name, null).ConfigureAwait(true);
        }
    }

    private async Task LeaveLobbyAsync()
    {
        var lobby = Launcher.Lobby;
        var body = lobby.IsLeader ? "overlay.lobby.leave_body_leader" : lobby.IsPrivate ? "overlay.lobby.leave_body_private" : "overlay.lobby.leave_body";
        if (await Shell.ConfirmAsync(S["overlay.lobby.leave_title"], S[body], S["overlay.lobby.leave_yes"], S["common.cancel"]).ConfigureAwait(true))
        {
            await Launcher.LeaveLobbyAsync().ConfigureAwait(true);
        }
    }

    /// <summary>Remove from Lobby: asked first (they are barred from the lobby for its life), then the grid again.</summary>
    private async Task KickAsync()
    {
        if (_player is not { } card)
        {
            return;
        }
        if (await Shell.ConfirmAsync(S.Format("overlay.lobby.kick_title", ("name", card.Name)), S.Format("overlay.lobby.kick_body", ("name", card.Name)),
            S["overlay.lobby.kick_yes"], S["common.cancel"]).ConfigureAwait(true))
        {
            await Launcher.KickAsync(card.Name).ConfigureAwait(true);
            if (_player is not null)
            {
                ClosePlayer(focus: true);
            }
            else
            {
                RequestFocus(OverlayFocusTarget.Card); // their card went with them: the grid's first card
            }
        }
    }
}
