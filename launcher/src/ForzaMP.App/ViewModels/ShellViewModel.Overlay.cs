// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-or-later; see LICENSE.
using System.Windows.Media;

namespace ForzaMP.App.ViewModels;

/// <summary>
/// Overlay mode (launcher/docs/OVERLAY.md): the launcher is over a running game, as a console's
/// HOME menu is. The overlay page (<see cref="OverlayViewModel"/>) is then the page: the game's
/// picture with Back to Game, the lobby, friends, the connection; B on its list goes back,
/// and PLAY starts nothing. The window work (showing over the game, the shrink
/// and grow animation, giving the game back) is Overlay/OverlayController's; the shell only holds
/// the state the pages read.
/// </summary>
public sealed partial class ShellViewModel
{
    private bool _isOverlay;
    private ImageSource? _overlayThumb;
    private bool _overlayHasMenu;

    /// <summary>The launcher is shown over a running game.</summary>
    public bool IsOverlay
    {
        get => _isOverlay;
        private set
        {
            if (Set(ref _isOverlay, value))
            {
                FriendsPanel.OnStateChanged(); // Invite and Join live in the overlay only (owner, 2026-11-24)
            }
        }
    }

    /// <summary>The game's picture when the overlay was asked for (a drawn card when the game sent none); null outside overlay mode.</summary>
    public ImageSource? OverlayThumb
    {
        get => _overlayThumb;
        private set => Set(ref _overlayThumb, value);
    }

    /// <summary>
    /// Who can join the private lobbies the player led, by lobby id, as the player last chose it (true: invited only). The
    /// roster does not carry <c>whoCanJoin</c> (SEAT_API.md §5.3), so the overlay page keeps what it set for the launcher's life.
    /// </summary>
    internal Dictionary<string, bool> LobbyInvitedOnly { get; } = new(StringComparer.Ordinal);

    /// <summary>The game can open its own menu when told to: home offers it.</summary>
    public bool OverlayHasMenu
    {
        get => _overlayHasMenu;
        private set => Set(ref _overlayHasMenu, value);
    }

    /// <summary>
    /// The window's way back to the game (the grow animation, then the game gets the focus);
    /// the argument is "with the game's own menu open". Without one, leaving only ends the mode.
    /// </summary>
    public Action<bool>? OverlayReturnSink { get; set; }

    /// <summary>
    /// "Quit Game" (Overlay/OverlayController): ends the running game, cleanly first; the argument
    /// is "and then quit the launcher too". Null where no game can be ended (the harness).
    /// </summary>
    public Func<bool, Task>? QuitGameSink { get; set; }

    /// <summary>A game the launcher can end runs now (set by the controller); over a game it always does.</summary>
    public Func<bool>? GameRunsProbe { get; set; }

    /// <summary>A game runs that "Quit Game" can end: the one under the overlay, one the launcher sees beside it, or one of the install's games (<see cref="ILauncher.RunningGame"/>).</summary>
    public bool GameRuns => IsOverlay || GameRunsProbe?.Invoke() == true || Launcher.RunningGame is not null;

    /// <summary>
    /// "Quit Game": asks first (what is not saved is lost; online, the seat is given back), then
    /// ends the game for real, not only the launcher. <paramref name="thenQuit"/>: the launcher
    /// quits after it. <paramref name="confirmed"/>: the question was already asked.
    /// </summary>
    public async Task QuitGameAsync(bool thenQuit = false, bool confirmed = false)
    {
        if (!GameRuns)
        {
            return;
        }
        var body = Launcher.OnlineEnabled ? S["quitgame.body"] + " " + S["quitgame.seat"] : S["quitgame.body"];
        if (!confirmed && !await ConfirmAsync(S["quitgame.title"], body, S["quitgame.yes"]).ConfigureAwait(true))
        {
            return;
        }
        if (QuitGameSink is { } sink && (IsOverlay || GameRunsProbe?.Invoke() == true))
        {
            await sink(thenQuit).ConfigureAwait(true); // the overlay's way: through the mod first, then the game's window
        }
        else if (Launcher.RunningGame is not null)
        {
            // no overlay over it: the core closes the game's windows, and ends it only when it does not close
            var progress = ShowProgress(S["quitgame.closing"], S["quitgame.closing_body"]);
            bool closed;
            try
            {
                closed = await Launcher.CloseGameAsync().ConfigureAwait(true);
            }
            finally
            {
                progress.Close();
            }
            if (!closed)
            {
                ShowToast(S["quitgame.failed"], "", Core.ToastKind.Error);
            }
            else if (thenQuit)
            {
                Quit();
            }
        }
        else
        {
            EndOverlay(); // nothing behind the picture (the harness)
        }
    }

    /// <summary>
    /// The game asked for the launcher: the overlay page (<see cref="OverlayViewModel"/>) on its Game entry, showing
    /// <paramref name="frame"/>. <paramref name="again"/>: it was already up and only comes to the front again, so
    /// the player stays where they were.
    /// </summary>
    public void EnterOverlay(ImageSource? frame, bool again)
    {
        OverlayThumb = frame;
        OverlayHasMenu = Launcher.OverlayBridge.GameHasMenu;
        if (!(again && IsOverlay))
        {
            // a console's guide: whatever was open is put away, the overlay page is the only page, Back to Game has the focus
            CloseKeyboard();
            CancelPicker();
            CloseSheet();
            IsFriendsOpen = false;
            DismissModal();
            Nav.ResetTo(new OverlayViewModel(this));
        }
        IsOverlay = true;
        Invites.OnStateChanged(); // hidden while the overlay is open (still counting)
        Page?.OnStateChanged();
        RefreshHints();
    }

    /// <summary>
    /// The game's own Invite friends (the hook's <c>POST /local/v1/overlay/invite</c>, INVITES.md §5): the overlay page on the
    /// friends list in invite mode. <paramref name="closesOverlay"/>: the overlay was closed before, so Done closes it again.
    /// </summary>
    public void OpenInviteMode(bool closesOverlay)
    {
        if (IsOverlay && Page is OverlayViewModel overlay)
        {
            CloseModal();
            CloseSheet();
            IsFriendsOpen = false;
            overlay.OpenInviteMode(closesOverlay);
        }
    }

    /// <summary>Back to the game (the Play tile, B on home, the Guide button), or to the game's own menu.</summary>
    public void LeaveOverlay(bool toMenu = false)
    {
        if (!IsOverlay)
        {
            return;
        }
        if (OverlayReturnSink is { } sink)
        {
            sink(toMenu);
        }
        else
        {
            EndOverlay();
        }
    }

    /// <summary>Overlay mode is over (the game has the screen again, or it ended): the ordinary launcher.</summary>
    public void EndOverlay()
    {
        if (!IsOverlay)
        {
            return;
        }
        IsOverlay = false;
        OverlayThumb = null;
        OverlayHasMenu = false;
        FriendsPanel.InviteMode = false; // invite mode lives in the overlay
        Invites.OnStateChanged(); // the invite toasts show again
        if (Nav.Holds<OverlayViewModel>())
        {
            GoHome(); // the ordinary launcher again (the window is usually hidden by now)
        }
        Page?.OnStateChanged();
        RefreshHints();
    }
}
