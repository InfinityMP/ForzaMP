// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-or-later; see LICENSE.
using ForzaMP.Core.Net;

namespace ForzaMP.Core;

/// <summary>
/// The status toasts of an online session (InfinityHorizon's overlay status, ShellViewModel.Overlay.cs): "Connected to
/// {server}" with how to open ForzaMP in the game, the first time the player is seated with the game running; "Connection
/// unstable" when the seat stops reaching the server (at most once a minute); "Back online" when it reaches it again after
/// that warning. One per PLAY session; fed once a tick by the session loop.
/// </summary>
internal sealed class SessionNotices(TimeProvider clock)
{
    /// <summary>"Connection unstable" is said at most this often.</summary>
    public static readonly TimeSpan WarnEvery = TimeSpan.FromMinutes(1);

    private bool _connected;
    private bool _warned;
    private long? _warnedAt;

    /// <summary>The toast this moment of the session calls for, or null.</summary>
    /// <param name="server">The server's name (or host) for the texts.</param>
    /// <param name="shortcut">The player's overlay shortcut, as the window names it.</param>
    public Toast? Step(SeatSnapshot seat, bool running, string server, string shortcut)
    {
        ArgumentNullException.ThrowIfNull(seat);
        var seated = seat.Phase == SeatPhase.Seated && !seat.Unstable;
        if (!_connected)
        {
            if (!seated || !running)
            {
                return null;
            }
            _connected = true;
            return new Toast(Strings.F("core.toast.connected", ("server", server)), Strings.F("core.toast.connected_body", ("shortcut", shortcut)), ToastKind.Success);
        }
        if (seated)
        {
            if (!_warned)
            {
                return null;
            }
            _warned = false;
            return new Toast(Strings.T("core.toast.back_online"), Strings.F("core.toast.back_online_body", ("server", server)), ToastKind.Success);
        }
        if (_warned || seat.Phase is SeatPhase.Refused || _warnedAt is { } at && clock.GetElapsedTime(at) < WarnEvery)
        {
            return null;
        }
        _warned = true;
        _warnedAt = clock.GetTimestamp();
        return new Toast(Strings.T("core.toast.unstable"), Strings.T("core.toast.unstable_body"), ToastKind.Warning);
    }
}
