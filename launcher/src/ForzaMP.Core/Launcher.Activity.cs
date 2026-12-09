// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-or-later; see LICENSE.
using ForzaMP.Core.Net;

namespace ForzaMP.Core;

/// <summary>
/// What the player's game is doing, for the friends lists (CR-S173): the hook says it (<c>POST /local/v1/game/state</c>, its
/// <c>mode</c>), and the seat reports it to the server (<c>PUT /seat/v1/sessions/{id}/activity</c>, SEAT_API.md §10.6) while the
/// session holds a seat; a lobby seat overrides it at the server. No mode, a stale state (30 s) or another game's state: nothing
/// is reported.
/// </summary>
public sealed partial class Launcher
{
    /// <summary>The game's state as the hook last posted it, while fresh; null otherwise.</summary>
    internal GameState? GameState => _local.GameState.Current;

    public string? SessionGame => _seat?.Game;

    private void OnGameState(GameState state)
    {
        Note($"game state: {Net.GameStates.Describe(state)}");
        if (_seat is { } seat)
        {
            seat.Mode = ModeFor(seat, state);
        }
    }

    /// <summary>The mode to report for <paramref name="seat"/>: the state's, when it is of the session's game and fresh.</summary>
    private static string? ModeFor(SeatSession seat, GameState? state) =>
        state is { Mode: { } mode } && string.Equals(state.Game, seat.Game, StringComparison.OrdinalIgnoreCase) ? mode : null;

    /// <summary>Each tick of PLAY: the seat reports what the hook says now (a stale state reports nothing more).</summary>
    private void FollowGameState(SeatSession seat) => seat.Mode = ModeFor(seat, _local.GameState.Current);
}
