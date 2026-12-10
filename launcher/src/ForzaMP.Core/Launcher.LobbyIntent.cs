// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-or-later; see LICENSE.
using ForzaMP.Core.Net;

namespace ForzaMP.Core;

/// <summary>
/// The lobby move-in (docs/HOOK.md §4.2 A4, docs/contracts/LAUNCHER_API.md "Lobby move-in"): whenever the launcher seats the player
/// in a new lobby (a friend's, from the Friends pane; an accepted invite) or leaves one, it raises an intent the hook long-polls,
/// and the game moves itself (FH2: its own matchmaking into the seat; Horizon Solo on a leave). The hook's <c>moved</c> is turned
/// into one notice. Lobbies the game makes or finds itself (its own matchmaking, its own private session) raise nothing: the game is
/// already where its seat is.
/// </summary>
public sealed partial class Launcher
{
    /// <summary>The server's clock for an intent's deadline (the hook compares it with its seat answer's <c>serverTime</c>).</summary>
    private DateTimeOffset ServerNow() => _seat?.ServerNow ?? _clock.GetUtcNow();

    /// <summary>
    /// A seat in a new lobby: the game is asked to go there. True when a hook listens (it answers with <c>moved</c>, and that answer
    /// says the notice); false when none does: the caller shows its own "choose it in the game's menu" notice, as before.
    /// </summary>
    private bool RaiseMove(string via, LobbySeat seat)
    {
        var listening = _local.Lobby.HookListening;
        var intent = _local.Lobby.Raise("move", via, seat.Game, seat.LobbyId, seat.Activity, seat.Kind == LobbyKind.Private ? "private" : "open",
            seat.HostXuid, ServerNow(), seat.GameSession);
        Note($"lobby: move intent {intent.Seq} ({via}) into {seat.LobbyId} ({seat.Activity ?? "freeroam"}){(listening ? "" : "; no hook listens: the player moves")}");
        return listening;
    }

    /// <summary>The player left the lobby: the game is asked to go to its single-player world (FH2: Horizon Solo).</summary>
    private void RaiseLeave(string? game)
    {
        var listening = _local.Lobby.HookListening;
        var intent = _local.Lobby.Raise("leave", "leave", game, null, null, null, null, ServerNow());
        Note($"lobby: leave intent {intent.Seq}{(listening ? "" : "; no hook listens: the game stays where it is")}");
    }

    /// <summary>The hook's answer (or the bridge's <c>timeout</c>): logged, and one notice when it tells the player something.</summary>
    private void OnLobbyMoved(LobbyMoved moved)
    {
        var i = moved.Intent;
        Note($"lobby: the game's answer to intent {i.Seq} ({i.Action}, {i.Via}): {(moved.Ok ? "ok" : "not done")}, {moved.Reason}");
        if (MoveNotice(moved) is { } notice)
        {
            Toast(notice);
        }
    }

    /// <summary>The notice for a hook's answer (null: none). Pure: the tests read it.</summary>
    internal static Toast? MoveNotice(LobbyMoved moved)
    {
        var i = moved.Intent;
        if (i.Action == "leave")
        {
            return moved.Reason switch
            {
                "started" => Notices.Lobby("left_solo"),
                "already" => null, // the game was in no lobby: nothing to tell
                "in_event" => Notices.Lobby("left_in_event"),
                _ => Notices.Lobby("left_manual"), // not_ready, failed, timeout: the game's own menu does it
            };
        }
        if (i.Action != "move")
        {
            return null;
        }
        return moved.Reason switch
        {
            "started" => Notices.Lobby(i.Via is "invite" or "pin" ? "move_invite" : "move_started"),
            "already" => null,
            "manual" => i.Via == "invite" ? Notices.Invite("invite_joining") : ManualMove(i.Activity),
            "in_event" => Notices.Lobby("move_in_event"),
            "not_ready" => Notices.Lobby("move_not_ready"),
            _ => Notices.Lobby("move_failed"), // failed, timeout
        };
    }

    /// <summary>The seat is kept and the player goes to it from the game's own menu: which one, by the lobby's activity.</summary>
    internal static Toast ManualMove(string? activity) => activity == "race" ? Notices.Invite("invite_joining") : Notices.Lobby(activity switch
    {
        "carmeet" => "move_manual_carmeet",
        "roadtrip" => "move_manual_roadtrip",
        _ => "move_manual",
    });
}
