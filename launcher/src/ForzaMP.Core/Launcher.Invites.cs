// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-or-later; see LICENSE.
using ForzaMP.Core.Net;

namespace ForzaMP.Core;

/// <summary>
/// Lobbies and invites (SEAT_API.md §15, §16; ForzaMP docs/launcher/od253/INVITES.md). Every route needs the presence
/// bearer, the game being played in <c>X-Fi-Game</c> and a seated game session of that game (<see cref="SeatedApi"/>): until the
/// player is seated nothing is asked, no lobby action is offered (<see cref="InviteRules.JoinAction"/>) and the inbox is empty.
/// The inbox (incoming invites, the player's own pending ones, the asks into the lobby the player leads) is a long-poll of
/// <c>GET /seat/v1/invites</c>. Each action's outcome is one notice (<see cref="Notices"/>), its refusals mapped from the bare codes.
/// A seat a join or an accept gives is kept for the hook (<see cref="LobbySeat"/>), which moves the game in.
/// </summary>
public sealed partial class Launcher
{
    /// <summary>One invite or lobby action at a time (INVITES.md §1): a second press while one runs is dropped.</summary>
    private int _inviteBusy;

    public InvitesView Invites => _invitesView;

    private void SetInvites(Func<InvitesView, InvitesView> change) => Mutate(() => _invites = change(_invites));

    /// <summary>
    /// The inbox, with the server's times turned into this PC's (the time left is the server's own <c>expiresAt − generatedAt</c>)
    /// for the lists the window compares with its clock; incoming invites keep the server's times (<see cref="Invite.SecondsLeft"/>).
    /// </summary>
    private InvitesView FromInbox(InviteInbox inbox, InvitesView before, string game)
    {
        var now = _clock.GetUtcNow();
        DateTimeOffset Local(DateTimeOffset expires, DateTimeOffset generated) =>
            now + TimeSpan.FromSeconds(Math.Clamp((expires - (generated == DateTimeOffset.UnixEpoch ? inbox.GeneratedAt : generated)).TotalSeconds, 0, Invite.MaxSeconds));
        return new InvitesView(
            Stamp(inbox.Incoming, game, now),
            [.. inbox.Sent.Select(i => new SentInvite(i.To, i.LobbyId, Local(i.ExpiresAt, i.GeneratedAt)))],
            [.. inbox.Requests.Select(r => r with { ExpiresAt = Local(r.ExpiresAt, r.GeneratedAt) })],
            before.Sending)
        {
            Elsewhere = [.. before.Elsewhere.Where(i => !string.Equals(i.Game, game, StringComparison.OrdinalIgnoreCase))], // the played game's are Incoming now
            Carried = before.Carried,
        };
    }

    /// <summary>The inbox's invites with their game (the inbox's <c>X-Fi-Game</c>) and their deadline on this PC's clock.</summary>
    private static IReadOnlyList<Invite> Stamp(IReadOnlyList<Invite> invites, string game, DateTimeOffset now) =>
        [.. invites.Select(i => i with { Game = game, Until = now + TimeSpan.FromSeconds(i.SecondsLeft) })];

    /// <summary>
    /// Keeps <see cref="Invites"/> current while the player is seated: a long-poll of <c>GET /seat/v1/invites</c> (25 s at the
    /// server), cut short when the seat or the profile changes. Empty otherwise.
    /// </summary>
    private async Task InvitesLoopAsync(CancellationToken life)
    {
        ((Player Who, string Game) Who, long Cursor)? cursor = null;
        (Player Who, string Game)? Wanted() => Consenting() is { } id && SeatedApi() is { } api ? (id, api.Game!) : null;
        while (!life.IsCancellationRequested)
        {
            try
            {
                if (Wanted() is not { } who || SeatedApi() is not { } api)
                {
                    if (cursor is not null || _invites.Incoming.Count + _invites.Sent.Count + _invites.Requests.Count > 0)
                    {
                        cursor = null;
                        SetInvites(v => InvitesView.Empty with { Elsewhere = v.Elsewhere, Carried = v.Carried }); // the other loops' own
                    }
                    await Task.Delay(LobbyCheck, life).ConfigureAwait(false);
                    continue;
                }
                if (cursor is { } old && old.Who != who)
                {
                    cursor = null;
                    SetInvites(v => InvitesView.Empty with { Elsewhere = v.Elsewhere, Carried = v.Carried }); // the other loops' own
                }
                try
                {
                    var token = await PresenceTokenAsync(life).ConfigureAwait(false);
                    var inbox = await PollOrStopAsync(c => api.InvitesAsync(token, cursor?.Cursor, c), () => Wanted() == who, life).ConfigureAwait(false);
                    cursor = (who, inbox.Cursor);
                    SetInvites(v => FromInbox(inbox, v, who.Game));
                    await Task.Delay(TimeSpan.FromMilliseconds(300), life).ConfigureAwait(false);
                }
                catch (OperationCanceledException) when (!life.IsCancellationRequested)
                {
                    cursor = null; // no longer seated, or another profile: look again
                }
                catch (ApiException e) when (e.Kind == ApiError.SignedOut)
                {
                    _presence.Forget();
                    cursor = null;
                }
                catch (ApiException e)
                {
                    ConsentRefused(e);
                    cursor = null;
                    var wait = e.Kind switch
                    {
                        ApiError.Limited => Math.Min(e.Seconds, 900),
                        ApiError.Refused or ApiError.Game => 30,
                        _ => Math.Max(5, Math.Min(e.Seconds, 60)),
                    };
                    await Task.Delay(TimeSpan.FromSeconds(wait), life).ConfigureAwait(false);
                }
            }
            catch (OperationCanceledException) when (life.IsCancellationRequested)
            {
                return;
            }
        }
    }

    /// <summary>How often the other games' inboxes are read (SEAT_API.md §16.1: "launchers without the long-poll may poll every 10 s").</summary>
    internal static readonly TimeSpan ElsewhereEvery = TimeSpan.FromSeconds(10);

    /// <summary>The games always asked for invites besides the installed ones (an invite into a game this PC has not set up still says so).</summary>
    private static readonly string[] KnownGames = [GameLabels.Fh2, GameLabels.Fm5, GameLabels.Fh3];

    /// <summary>
    /// The invites the player cannot take from here (<see cref="InvitesView.Elsewhere"/>; owner, 2026-11-24): every game's inbox but
    /// the one the seated session long-polls, read without the long-poll every <see cref="ElsewhereEvery"/> while signed in with the
    /// consent (a plain <c>GET /seat/v1/invites</c> holds nothing, so the played game's long-poll is never cut short). Each new one
    /// is said once, "{name} is inviting you to play {game}", with no hold and no accept; all of them stay pinned at the top of the
    /// friends lists while valid. A lapsed invite (on this PC's clock) leaves the lists within a second.
    /// </summary>
    private async Task ElsewhereInvitesLoopAsync(CancellationToken life)
    {
        Player? who = null;
        var told = new HashSet<string>(StringComparer.Ordinal);
        var refused = new Dictionary<string, long>(StringComparer.OrdinalIgnoreCase); // a game the server refused: not asked again before then
        long next = 0;
        while (!life.IsCancellationRequested)
        {
            try
            {
                var id = Consenting();
                if (id != who)
                {
                    (who, next) = (id, 0);
                    told.Clear();
                    refused.Clear();
                    SetInvites(v => v.Elsewhere.Count == 0 ? v : v with { Elsewhere = [] });
                }
                PruneLapsedInvites();
                if (who is not { } me || _clock.GetTimestamp() < next)
                {
                    await Task.Delay(TimeSpan.FromSeconds(1), _clock, life).ConfigureAwait(false);
                    continue;
                }
                next = _clock.GetTimestamp() + (long)(ElsewhereEvery.TotalSeconds * _clock.TimestampFrequency);
                await ReadInvitationsAsync(me, life).ConfigureAwait(false);
                var played = SeatedApi()?.Game;
                var games = Games.Select(g => g.GameKey).OfType<string>().Concat(KnownGames)
                    .Where(g => g.Length > 0 && !string.Equals(g, played, StringComparison.OrdinalIgnoreCase)
                        && !(refused.TryGetValue(g, out var until) && _clock.GetTimestamp() < until))
                    .Distinct(StringComparer.OrdinalIgnoreCase).ToList();
                var found = new List<Invite>();
                var asked = new List<string>();
                foreach (var game in games)
                {
                    try
                    {
                        var token = await PresenceTokenAsync(life).ConfigureAwait(false);
                        var inbox = await Api(me.Server, game).InvitesAsync(token, null, life).ConfigureAwait(false);
                        found.AddRange(Stamp(inbox.Incoming, game, _clock.GetUtcNow()));
                        asked.Add(game);
                    }
                    catch (ApiException e) when (e.Kind == ApiError.SignedOut)
                    {
                        _presence.Forget();
                        break;
                    }
                    catch (ApiException e)
                    {
                        ConsentRefused(e);
                        // a game the server does not serve (GAME_NOT_SERVED, GAME_INVALID) is not asked for a minute; a blip, at the next round
                        if (e.Kind is ApiError.Game or ApiError.Refused)
                        {
                            refused[game] = _clock.GetTimestamp() + (long)(60 * _clock.TimestampFrequency);
                        }
                        else if (e.Kind == ApiError.Limited)
                        {
                            next = _clock.GetTimestamp() + (long)(Math.Clamp(e.Seconds, 10, 900) * _clock.TimestampFrequency);
                            break;
                        }
                    }
                }
                if (Ident() != me)
                {
                    continue; // another profile meanwhile: its own round
                }
                var playedNow = SeatedApi()?.Game;
                SetInvites(v => v with
                {
                    // what was asked is replaced; a game not asked this round (refused, a blip) keeps what it had
                    Elsewhere = [.. v.Elsewhere.Where(x => !asked.Contains(x.Game, StringComparer.OrdinalIgnoreCase))
                        .Concat(found).Where(x => !string.Equals(x.Game, playedNow, StringComparison.OrdinalIgnoreCase) && x.Prompts)],
                });
                foreach (var invite in _invites.Elsewhere.Where(x => told.Add(x.Id) && _invites.Carried.All(c => c.Id != x.Id)))
                {
                    Note($"invite: {invite.From} invites to {invite.Game} (another game, or no seat): said, not acceptable here");
                    Toast(Notices.InviteElsewhere(invite.From, GameLabels.Name(invite.Game, Games), invite.Activity));
                }
            }
            catch (OperationCanceledException) when (life.IsCancellationRequested)
            {
                return;
            }
        }
    }

    /// <summary>
    /// The invitations waiting at the Identity Provider (<see cref="InvitesView.Carried"/>), read every <see cref="ElsewhereEvery"/>:
    /// its friends long-poll does not answer for them. Each new one is said once. A failure waits for the next round.
    /// </summary>
    private async Task ReadInvitationsAsync(Player who, CancellationToken cancel)
    {
        IReadOnlyList<Invite> came;
        string? token = null;
        try
        {
            token = await _network.GetAsync(who with { Server = "" }, cancel).ConfigureAwait(false);
            came = await _identity.InvitesAsync(token, NetworkGame, cancel).ConfigureAwait(false);
        }
        catch (ApiException e)
        {
            if (e.Kind == ApiError.SignedOut && token is not null)
            {
                _network.Forget(token);
            }
            return;
        }
        var now = _clock.GetUtcNow();
        if (came.Count == 0 || Consenting() is not { } me || me.Name != who.Name)
        {
            return;
        }
        foreach (var invite in came.Select(i => i with { Until = now + TimeSpan.FromSeconds(i.SecondsLeft) }).Where(i => i.Prompts && !_invites.Knows(i.Id)))
        {
            SetInvites(v => v with { Carried = [.. v.Carried.TakeLast(InvitesView.MaxPinned - 1), invite] });
            var other = invite.OtherServer(me.Server);
            Note($"invite: {invite.From} invites to {invite.Game}{(other.Length > 0 ? " on " + other : "")}, through the Identity Provider");
            Toast(Notices.InviteElsewhere(invite.From, GameLabels.Name(invite.Game, Games), invite.Activity, other));
        }
    }

    /// <summary>Has the Identity Provider tell a friend who is not on this server. An invite that cannot reach them is taken back.</summary>
    private async Task CarryInviteAsync(SeatApi api, string seatToken, string gamertag, Invite invite)
    {
        try
        {
            var who = Ident() ?? throw ApiException.Refused(Profile.Message ?? Strings.SignInFirst);
            var token = await _network.GetAsync(who with { Server = "" }, _life.Token).ConfigureAwait(false);
            try
            {
                if (!await _identity.InviteAsync(token, NetworkGame, gamertag, invite, who.Server, api.Game!, _life.Token).ConfigureAwait(false))
                {
                    throw new ApiException(ApiError.Refused, Strings.NoSuchGamertag) { Code = "NOT_FRIEND" };
                }
            }
            catch (ApiException e) when (e.Kind == ApiError.SignedOut)
            {
                _network.Forget(token);
                throw;
            }
        }
        catch (ApiException)
        {
            try
            {
                await api.DeclineInviteAsync(seatToken, invite.Id, _life.Token).ConfigureAwait(false);
            }
            catch (ApiException e)
            {
                Note($"invite: take back {invite.Id}: {e.Code ?? e.Message}"); // it lapses by itself
            }
            throw;
        }
    }

    /// <summary>Takes the invites whose time ran out on this PC's clock off the lists (the pinned rows go with them).</summary>
    private void PruneLapsedInvites()
    {
        var now = _clock.GetUtcNow();
        var invites = _invites;
        if (invites.Incoming.Concat(invites.Elsewhere).Concat(invites.Carried).Any(i => i.Until <= now))
        {
            SetInvites(v => v with
            {
                Incoming = [.. v.Incoming.Where(i => i.Until > now)],
                Elsewhere = [.. v.Elsewhere.Where(i => i.Until > now)],
                Carried = [.. v.Carried.Where(i => i.Until > now)],
            });
        }
    }

    /// <summary>A long-poll, cut short (<see cref="OperationCanceledException"/>) as soon as <paramref name="stillWanted"/> says no.</summary>
    private static async Task<T> PollOrStopAsync<T>(Func<CancellationToken, Task<T>> poll, Func<bool> stillWanted, CancellationToken life)
    {
        using var either = CancellationTokenSource.CreateLinkedTokenSource(life);
        var call = poll(either.Token);
        var watch = Task.Run(
            async () =>
            {
                while (!either.IsCancellationRequested)
                {
                    await Task.Delay(LobbyCheck, either.Token).ConfigureAwait(false);
                    if (!stillWanted())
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

    /// <summary>The seat API and the presence token for a lobby action; null (with the notice said) when the player is not seated.</summary>
    private async Task<(SeatApi Api, string Token)?> LobbyCallerAsync()
    {
        if (SeatedApi() is not { } api)
        {
            Toast(Notices.Lobby("load_game"));
            return null;
        }
        return (api, await PresenceTokenAsync(_life.Token).ConfigureAwait(false));
    }

    public Task SendInviteAsync(string gamertag) => OnceAsync(async () =>
    {
        var lobby = Lobby;
        if (!InviteRules.InviteShown(lobby, SessionGame))
        {
            Toast(Notices.Invite("invite_private_only")); // invites: an FM5 private lobby, an FH2 lobby of any kind, an FH3 open lobby (InviteRules)
            return;
        }
        if (!InviteRules.CanInvite(lobby, SessionGame))
        {
            Toast(Notices.Invite("private_not_leader"));
            return;
        }
        if (await LobbyCallerAsync().ConfigureAwait(false) is not { } call)
        {
            return;
        }
        SetInvites(v => v with { Sending = [.. v.Sending, gamertag] });
        try
        {
            var invite = await call.Api.SendInviteAsync(call.Token, gamertag, _life.Token).ConfigureAwait(false);
            if (invite.Away)
            {
                await CarryInviteAsync(call.Api, call.Token, gamertag, invite).ConfigureAwait(false);
            }
            Note($"invite: sent to {gamertag}{(invite.Away ? ", through the Identity Provider" : "")}");
            var expires = _clock.GetUtcNow() + TimeSpan.FromSeconds(invite.SecondsLeft);
            SetInvites(v => v with { Sent = [.. v.Sent.Where(s => !string.Equals(s.To, gamertag, StringComparison.OrdinalIgnoreCase)), new SentInvite(gamertag, invite.LobbyId, expires)] });
            Toast(Notices.Invite("invite_sent", gamertag));
        }
        catch (ApiException e)
        {
            Note($"invite: {gamertag}: {e.Code ?? e.Message}");
            Toast(Notices.InviteRefusal(e.Code, accepting: false));
        }
        finally
        {
            SetInvites(v => v with { Sending = [.. v.Sending.Where(n => !string.Equals(n, gamertag, StringComparison.OrdinalIgnoreCase))] });
        }
    });

    public Task AcceptInviteAsync(string id) => OnceAsync(async () =>
    {
        if (await LobbyCallerAsync().ConfigureAwait(false) is not { } call)
        {
            return;
        }
        try
        {
            var seat = await call.Api.AcceptInviteAsync(call.Token, id, _life.Token).ConfigureAwait(false);
            _lobbySeat = seat;
            Note($"invite: accepted {id}: a seat in {seat.LobbyId}");
            if (!RaiseMove("invite", seat))
            {
                Toast(Notices.Invite("invite_joining")); // no hook moves the game: the player does (the hook's moved says the rest)
            }
        }
        catch (ApiException e)
        {
            Note($"invite: accept {id}: {e.Code ?? e.Message}");
            Toast(Notices.InviteRefusal(e.Code, accepting: true));
        }
        SetInvites(v => v with { Incoming = [.. v.Incoming.Where(i => i.Id != id)] }); // answered either way; the next inbox says the rest
    });

    public Task DeclineInviteAsync(string id) => OnceAsync(async () =>
    {
        if (SeatedApi() is not { } api)
        {
            return; // nothing to decline: the inbox is empty while not seated
        }
        try
        {
            await api.DeclineInviteAsync(await PresenceTokenAsync(_life.Token).ConfigureAwait(false), id, _life.Token).ConfigureAwait(false);
        }
        catch (ApiException e)
        {
            Note($"invite: decline {id}: {e.Code ?? e.Message}"); // it lapses by itself anyway
        }
        SetInvites(v => v with { Incoming = [.. v.Incoming.Where(i => i.Id != id)] });
    });

    public Task JoinAsync(string friend) => JoinOrAskAsync(friend, FriendJoinAction.Join);

    public Task AskToJoinAsync(string friend) => JoinOrAskAsync(friend, FriendJoinAction.AskToJoin);

    /// <summary>
    /// X on a friend: <c>POST /seat/v1/lobbies/{id}/join</c> into the friend's lobby. A seat (an open lobby, or a private one that
    /// had an invite or an allowed ask waiting) is the hook's to move into; a 202 is an ask the leader answers.
    /// </summary>
    private Task JoinOrAskAsync(string friend, FriendJoinAction action) => OnceAsync(async () =>
    {
        if (FriendNamed(friend) is not { Lobby: { } lobby } f)
        {
            Toast(Notices.Lobby("not_joinable"));
            return;
        }
        if (InviteRules.JoinAction(f, seated: true, SessionGame) != action)
        {
            Toast(Notices.Lobby("not_joinable"));
            return;
        }
        await JoinByIdAsync(lobby.LobbyId, lobby.Activity, friend).ConfigureAwait(false);
    });

    /// <summary>
    /// <c>POST /seat/v1/lobbies/{id}/join</c>: into <paramref name="friend"/>'s lobby (X on a friend in the overlay). A seat is the
    /// hook's to move into; a 202 is an ask the leader answers.
    /// </summary>
    private async Task JoinByIdAsync(string lobbyId, string? activity, string friend)
    {
        if (await LobbyCallerAsync().ConfigureAwait(false) is not { } call)
        {
            return;
        }
        try
        {
            var outcome = await call.Api.JoinLobbyAsync(call.Token, lobbyId, _life.Token).ConfigureAwait(false);
            if (outcome.Seat is { } seat)
            {
                _lobbySeat = seat;
                Note($"lobby: a seat in {friend}'s lobby {seat.LobbyId}");
                // a friend's lobby: the game is moved in (owner, 2026-11-24)
                if (!RaiseMove("join", seat))
                {
                    Toast(Notices.Joined(seat.Activity ?? activity, friend));
                }
            }
            else
            {
                Note($"lobby: asked to join {friend}'s lobby {lobbyId}");
                Toast(Notices.Lobby("ask_sent", friend));
            }
        }
        catch (ApiException e)
        {
            Note($"lobby: join {friend}'s lobby {lobbyId}: {e.Code ?? e.Message}");
            // a private lobby answers as an ask: INVITE_ONLY, FRIENDS_ONLY, OWN_LOBBY, REQUEST_LIMIT…
            Toast(Notices.AskRefusal(e.Code, friend));
        }
    }

    /// <summary>Join with a PIN: <c>POST /seat/v1/lobby/pin</c>. The seat is the hook's to move into. The PIN is never logged.</summary>
    public Task JoinByPinAsync(string pin) => OnceAsync(async () =>
    {
        if (!LobbyPin.Valid(pin))
        {
            Toast(Notices.Lobby("pin_digits"));
            return;
        }
        if (await LobbyCallerAsync().ConfigureAwait(false) is not { } call)
        {
            return;
        }
        try
        {
            var seat = await call.Api.JoinByPinAsync(call.Token, pin, _life.Token).ConfigureAwait(false);
            _lobbySeat = seat;
            Note($"lobby: a seat by PIN in {seat.LobbyId}");
            if (!RaiseMove("pin", seat))
            {
                Toast(ManualMove(seat.Activity)); // no hook listens: the player goes there from the game's menu
            }
        }
        catch (ApiException e)
        {
            Note($"lobby: join by PIN: {e.Code ?? e.Message}");
            Toast(Notices.PinRefusal(e.Code));
        }
    });

    public Task AllowJoinAsync(string requestId) => AnswerAsync(requestId, allow: true);

    public Task DeclineJoinAsync(string requestId) => AnswerAsync(requestId, allow: false);

    private Task AnswerAsync(string requestId, bool allow) => OnceAsync(async () =>
    {
        var from = _invites.Requests.FirstOrDefault(r => r.Id == requestId)?.From ?? "";
        if (await LobbyCallerAsync().ConfigureAwait(false) is not { } call)
        {
            return;
        }
        var drops = true;
        try
        {
            await call.Api.AnswerRequestAsync(call.Token, requestId, allow, _life.Token).ConfigureAwait(false);
            Note($"lobby: {(allow ? "allowed" : "declined")} request {requestId}");
            Toast(allow ? Notices.Lobby("join_accepted", from) : Notices.Lobby("join_declined"));
        }
        catch (ApiException e)
        {
            Note($"lobby: answer {requestId}: {e.Code ?? e.Message}");
            (var notice, drops) = Notices.AnswerRefusal(e.Code, from);
            Toast(notice);
        }
        if (drops)
        {
            SetInvites(v => v with { Requests = [.. v.Requests.Where(r => r.Id != requestId)] });
        }
    });

    // ---- the player's own lobby (SEAT_API.md §15) -----------------------------------------------

    public Task SetLobbyAsync(string? name, bool? invitedOnly) => OnceAsync(async () =>
    {
        if (await LobbyCallerAsync().ConfigureAwait(false) is not { } call)
        {
            return;
        }
        try
        {
            await call.Api.PatchLobbyAsync(call.Token, name, invitedOnly is { } only ? only ? "invited" : "friends" : null, _life.Token).ConfigureAwait(false);
        }
        catch (ApiException e)
        {
            Note($"lobby: change: {e.Code ?? e.Message}");
            Toast(e.Code == "NOT_LEADER" ? Notices.Lobby("lobby_not_leader") : Notices.Lobby("lobby_failed"));
        }
    });

    public Task LeaveLobbyAsync() => OnceAsync(async () =>
    {
        if (_seat?.Api is not { Game: { Length: > 0 } } api)
        {
            return;
        }
        try
        {
            await api.LeaveLobbyAsync(await PresenceTokenAsync(_life.Token).ConfigureAwait(false), _life.Token).ConfigureAwait(false);
            _lobbySeat = null;
            Note("lobby: left");
            RaiseLeave(api.Game); // the game goes to its single-player world (FH2: Horizon Solo)
        }
        catch (ApiException e)
        {
            Note($"lobby: leave: {e.Code ?? e.Message}");
            Toast(Notices.Lobby("lobby_failed"));
        }
    });

    public Task KickAsync(string gamertag) => OnceAsync(async () =>
    {
        if (await LobbyCallerAsync().ConfigureAwait(false) is not { } call)
        {
            return;
        }
        try
        {
            await call.Api.KickAsync(call.Token, gamertag, _life.Token).ConfigureAwait(false);
            Note($"lobby: removed {gamertag}");
        }
        catch (ApiException e)
        {
            Note($"lobby: remove {gamertag}: {e.Code ?? e.Message}");
            Toast(e.Code switch
            {
                "NOT_LEADER" => Notices.Lobby("lobby_not_leader"),
                "LOBBY_NOT_FOUND" => Notices.Lobby("kick_gone", gamertag), // no seat in this lobby any more: already left
                _ => Notices.Lobby("lobby_failed"),
            });
        }
    });

    private Friend? FriendNamed(string name)
    {
        lock (_gate)
        {
            return _friendList?.Friends.FirstOrDefault(f => string.Equals(f.Name, name, StringComparison.OrdinalIgnoreCase));
        }
    }

    /// <summary>Runs one invite or lobby action unless another is running (then it is dropped, INVITES.md §1). Never throws for a server's refusal.</summary>
    private async Task OnceAsync(Func<Task> action)
    {
        if (Interlocked.Exchange(ref _inviteBusy, 1) == 1)
        {
            return;
        }
        try
        {
            await action().ConfigureAwait(false);
        }
        catch (ApiException e)
        {
            // the presence could not be had (signed out, no consent): the action did not happen
            ConsentRefused(e);
            Note($"lobby: {e.Message}");
            Toast(Notices.Lobby("lobby_failed"));
        }
        catch (OperationCanceledException)
        {
            // the launcher is closing
        }
        finally
        {
            Volatile.Write(ref _inviteBusy, 0);
        }
    }
}
