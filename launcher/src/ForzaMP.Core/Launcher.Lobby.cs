// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-or-later; see LICENSE.
using ForzaMP.Core.Net;

namespace ForzaMP.Core;

/// <summary>The lobby roster the overlay's Lobby entry shows (SEAT_API.md §5.3), and the player's lobby seat for the hook.</summary>
public sealed partial class Launcher
{
    /// <summary>The longest the roster poll waits before looking again at whether it should run.</summary>
    private static readonly TimeSpan LobbyCheck = TimeSpan.FromSeconds(2);

    /// <summary>The player's lobby seat (SEAT_API.md §15.4), for the hook to move the game in: it holds a secret, so it is in no view.</summary>
    private volatile LobbySeat? _lobbySeat;

    /// <summary>The last <c>ended</c> a toast was shown for (one toast per ended seat).</summary>
    private LobbyEnded? _endedShown;

    LobbySeat? ILocalApiHost.LobbySeat => _lobbySeat;

    /// <summary>
    /// The seat API for the lobby and invite routes: the session's (its server, its game in <c>X-Fi-Game</c>) while it holds a
    /// seat; null otherwise, as the server takes no lobby action from a queued or absent session (<c>SESSION_REQUIRED</c>).
    /// </summary>
    private SeatApi? SeatedApi() => _seat is { Seated: true, Game: { Length: > 0 } } seat ? seat.Api : null;

    /// <summary>
    /// The roster is wanted: signed in with the consent, a game session holds a seat (the roster is of a game), and the overlay
    /// is up (the launcher stands by for a game as its overlay, or the overlay is open) or a game this launcher started runs.
    /// </summary>
    private ((Player Who, string Game) Who, SeatApi Api, bool Wanted)? LobbyWanted()
    {
        if (Consenting() is not { } id || SeatedApi() is not { } api)
        {
            return null;
        }
        bool game;
        lock (_gate)
        {
            game = _sessionState == SessionState.Running && _gameRunning;
        }
        return ((id, api.Game!), api, game || _local.Instance.ParentPid != 0 || _local.Overlay.IsOpen);
    }

    /// <summary>
    /// The lobby with the friend requests between its players and the player: the server knows the friends only, the
    /// requests are in the network's list. The same view as <paramref name="shown"/> keeps its list, so nothing is drawn again.
    /// </summary>
    internal static LobbyView WithRequests(LobbyView lobby, LobbyView shown, FriendsView friends)
    {
        LobbyFriendState State(LobbyPlayer p) => p.IsYou || p.FriendState == LobbyFriendState.Friend ? p.FriendState
            : friends.Incoming.Any(r => r.Name.Equals(p.Gamertag, StringComparison.OrdinalIgnoreCase)) ? LobbyFriendState.WantsToBeFriend
            : friends.Outgoing.Any(r => r.Name.Equals(p.Gamertag, StringComparison.OrdinalIgnoreCase)) ? LobbyFriendState.RequestSent
            : p.FriendState;
        LobbyPlayer[] players = [.. lobby.Players.Select(p => p with { FriendState = State(p) })];
        return players.SequenceEqual(lobby.Players) ? lobby
            : lobby with { Players = players.SequenceEqual(shown.Players) ? shown.Players : players };
    }

    private void SetLobby(LobbyView view) => Mutate(() => _lobby = view);

    /// <summary>
    /// Keeps <see cref="Lobby"/> current: a long-poll of <c>GET /seat/v1/lobby</c> while it is wanted
    /// (<see cref="LobbyWanted"/>), nothing otherwise. Being a request with the presence token every
    /// 25 s at most, it also keeps the presence alive (the server drops a presence 90 s after its last request)
    /// for as long as a game runs, with the overlay open or not.
    /// </summary>
    private async Task LobbyLoopAsync(CancellationToken life)
    {
        ((Player Who, string Game) Who, long Cursor)? cursor = null;
        while (!life.IsCancellationRequested)
        {
            try
            {
                if (LobbyWanted() is not { Wanted: true } want)
                {
                    if (cursor is not null || _lobby.InLobby)
                    {
                        cursor = null;
                        SetLobby(LobbyView.None);
                    }
                    if (SeatedApi() is null)
                    {
                        _lobbySeat = null; // no game session, no lobby seat (the server ends it with the session)
                    }
                    await Task.Delay(LobbyCheck, life).ConfigureAwait(false);
                    continue;
                }
                var id = want.Who;
                if (cursor is { } old && old.Who != id)
                {
                    cursor = null;
                    SetLobby(LobbyView.None);
                }
                ApiException? error = null;
                try
                {
                    var token = await PresenceTokenAsync(life).ConfigureAwait(false);
                    var (next, view, seat) = await LobbyOrStopAsync(want.Api, token, cursor?.Cursor, id, life).ConfigureAwait(false);
                    cursor = (id, next);
                    _lobbySeat = seat;
                    var before = _lobby;
                    if (_lobby != view)
                    {
                        SetLobby(view);
                    }
                    SeatEnded(view.Ended, before.LobbyId == view.Ended?.LobbyId ? before.Kind : null);
                    await Task.Delay(TimeSpan.FromMilliseconds(300), life).ConfigureAwait(false); // never faster than the limit allows
                    continue;
                }
                catch (ApiException e)
                {
                    error = e;
                }
                catch (OperationCanceledException) when (!life.IsCancellationRequested)
                {
                    cursor = null; // no longer wanted, or another profile: look again
                    continue;
                }
                if (error is null)
                {
                    continue;
                }
                if (error.Kind == ApiError.SignedOut)
                {
                    _presence.Forget();
                    cursor = null;
                    continue;
                }
                ConsentRefused(error);
                cursor = null;
                if (error.Kind != ApiError.Transient && _lobby.InLobby)
                {
                    SetLobby(LobbyView.None); // a refusal leaves nothing true to show; a blip keeps the last roster
                }
                var wait = error.Kind switch
                {
                    ApiError.Limited => Math.Min(error.Seconds, 900),
                    ApiError.Refused or ApiError.Game => 60,
                    _ => Math.Max(5, Math.Min(error.Seconds, 60)),
                };
                await Task.Delay(TimeSpan.FromSeconds(wait), life).ConfigureAwait(false);
            }
            catch (OperationCanceledException) when (life.IsCancellationRequested)
            {
                return;
            }
        }
    }

    /// <summary>The seat ended by someone else's doing (a kick, the lobby closing, a seat never used): one notice for it.</summary>
    /// <param name="kind">The kind of the lobby the seat was in, when known: an open lobby has no leader, so a kick there is the server's host.</param>
    private void SeatEnded(LobbyEnded? ended, LobbyKind? kind = null)
    {
        if (ended is null || ended == _endedShown)
        {
            return;
        }
        _endedShown = ended;
        Note($"lobby: the seat in {ended.LobbyId} ended ({ended.Reason})");
        if (ended.Reason switch
        {
            // CR-S166 says who; an older server (no by) is read from the lobby's kind: an open lobby has no leader
            "kicked" => ended.By switch
            {
                "operator" => "lobby_removed_by_host",
                "leader" => "lobby_kicked",
                _ => kind == LobbyKind.Open ? "lobby_removed_by_host" : "lobby_kicked",
            },
            "lobby_ended" => "closed",
            "expired" => "seat_expired",
            _ => null, // left: the player's own doing
        } is { } key)
        {
            Toast(Notices.Lobby(key));
        }
    }

    /// <summary>The roster poll, cut short (<see cref="OperationCanceledException"/>) when it is no longer wanted or the profile changed.</summary>
    private async Task<(long Cursor, LobbyView View, LobbySeat? Seat)> LobbyOrStopAsync(SeatApi api, string token, long? since,
        (Player Who, string Game) id, CancellationToken life)
    {
        using var either = CancellationTokenSource.CreateLinkedTokenSource(life);
        var call = api.RosterAsync(token, since, either.Token);
        var watch = Task.Run(
            async () =>
            {
                while (!either.IsCancellationRequested)
                {
                    await Task.Delay(LobbyCheck, either.Token).ConfigureAwait(false);
                    if (LobbyWanted() is not { Wanted: true } now || now.Who != id)
                    {
                        await either.CancelAsync().ConfigureAwait(false);
                    }
                }
            },
            CancellationToken.None);
        try
        {
            return await call.ConfigureAwait(false);
        }
        finally
        {
            await either.CancelAsync().ConfigureAwait(false);
            try
            {
                await watch.ConfigureAwait(false);
            }
            catch (OperationCanceledException)
            {
                // stopped with the call
            }
        }
    }
}
