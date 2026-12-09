// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-or-later; see LICENSE.
using ForzaMP.Core;

namespace ForzaMP.App.ViewModels;

/// <summary>The launcher's own update, outside its card (launcher/docs/UPDATES.md).</summary>
public sealed partial class ShellViewModel
{
    private string? _updateOffered;

    /// <summary>
    /// An update that finished downloading in the background is offered once per version: the card with "Install and
    /// Restart" and "Later" when nothing else is going on (no other card, no game, no overlay, not in the welcome),
    /// else a toast. Nothing waits for it and nothing installs by itself; "Later" leaves it in the What's New tile
    /// and Settings › Updates.
    /// </summary>
    private void WatchUpdate()
    {
        var update = Launcher.Update;
        if (update.State != UpdateState.ReadyToInstall || update.AvailableVersion is not { } version || version == _updateOffered || _modal is UpdateModal)
        {
            return;
        }
        _updateOffered = version;
        if (AutoGameUpdate && Launcher.Settings.Ui.SetupDone && Page is not SetupViewModel && _modal is null
            && !update.GameBlocks && !update.AfterGame && !GameRuns && !Launcher.Session.Busy && !IsOverlay)
        {
            ShowUpdateModal();
            return;
        }
        ShowToast(S["update.toast_ready"], S.Format("update.toast_ready_body", ("version", version)), Core.ToastKind.Update, always: false); // news, not an answer: quiet in a lobby
    }
}
