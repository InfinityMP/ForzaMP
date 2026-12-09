// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-or-later; see LICENSE.
using ForzaMP.Core;

namespace ForzaMP.App.Design;

/// <summary>
/// The demo's invites (INVITES.md): a friend invites the player 20 s after the start and every 40 s after (2 minutes each,
/// as the server's TTL), expired ones stop being listed, and every action answers with the real notices after a short
/// delay. <c>--state invites</c> puts four invites up at once (three shown, one next in line); <c>--state private-lobby</c>
/// makes the player the leader of a private lobby with two join requests, an invite waiting for Kai and one being sent to
/// Sofia, so every pill of the friends list shows.
/// </summary>
public sealed partial class DesignLauncher
{
    private static readonly (string From, InviteActivity Activity)[] Inviters =
    [
        ("Luna", InviteActivity.FreeRoam), ("Kai", InviteActivity.RoadTrip), ("Mateus", InviteActivity.Race), ("Sofia", InviteActivity.PrivateLobby),
    ];

    private InvitesView _invites = InvitesView.Empty;
    private int _inviteSeq;

    /// <summary>Names whose "Inviting…" never ends (a still of that pill).</summary>
    private readonly HashSet<string> _frozenSending = new(StringComparer.OrdinalIgnoreCase);

    /// <summary>
    /// The demo's invites as the real launcher splits them (owner, 2026-11-24): into the game being played while seated, the hold-Y
    /// toasts (<see cref="InvitesView.Incoming"/>); any other, only the message (<see cref="InvitesView.Elsewhere"/>).
    /// </summary>
    public InvitesView Invites
    {
        get
        {
            lock (_gate)
            {
                var seated = Session.Seated;
                var game = SessionGame;
                return _invites with
                {
                    Incoming = [.. _invites.Incoming.Where(i => InviteRules.Acceptable(i, seated, game))],
                    Elsewhere = [.. _invites.Incoming.Where(i => !InviteRules.Acceptable(i, seated, game))],
                };
            }
        }
    }

    /// <summary>A new invite from <paramref name="from"/> into <paramref name="game"/> with <paramref name="seconds"/> to answer.</summary>
    public void PretendInvite(string from, InviteActivity activity, int seconds, string game = "fh2")
    {
        var now = DateTimeOffset.UtcNow;
        var id = $"demo-invite-{Interlocked.Increment(ref _inviteSeq)}";
        Change(() => _invites = _invites with
        {
            Incoming = [.. _invites.Incoming, new Invite(id, from, activity, "demo-private-9", now.AddSeconds(seconds), now) { Game = game, Until = now.AddSeconds(seconds) }],
        });
        if (Invites.Elsewhere.Any(i => i.Id == id))
        {
            Notice(Notices.InviteElsewhere(from, GameLabels.Name(game, Games), activity)); // only the message (another game, or no seat)
        }
    }

    /// <summary><c>--state invites</c>: in the game (seated in FH2), four at once, the oldest first; Sofia's is into FM5 (only said).</summary>
    public void PretendInvites()
    {
        Change(() => Session = new SessionView(SessionState.Running, SeatPhase.Seated, 0, true, false, ForzaMP.Core.Strings.SeatedHaveFun, "good"));
        PretendInvite("Luna", InviteActivity.FreeRoam, 112);
        PretendInvite("Kai", InviteActivity.RoadTrip, 64);
        PretendInvite("Mateus", InviteActivity.Race, 12);
        PretendInvite("Sofia", InviteActivity.PrivateLobby, 95, "fm5");
    }

    /// <summary><c>--state private-lobby</c>: the leader's view, with every pill.</summary>
    public void PretendPrivateLobby(bool leader)
    {
        PretendLobby(leader ? DemoLobby.PrivateLeader : DemoLobby.PrivateGuest, always: true);
        if (!leader)
        {
            return;
        }
        var now = DateTimeOffset.UtcNow;
        _frozenSending.Add("Sofia");
        Change(() => _invites = _invites with
        {
            Sent = [new SentInvite("Kai", "demo-private-1", now.AddSeconds(100))],
            Sending = ["Sofia"],
            Requests = [new JoinRequest("demo-join-1", "Pixel", now.AddSeconds(25)), new JoinRequest("demo-join-2", "Marlon", now.AddSeconds(28))],
        });
    }

    /// <summary>The invite timer: one every 40 s from the 20th second; expired ones are no longer listed (as the server does).</summary>
    private async Task InviteLoopAsync(CancellationToken cancel)
    {
        try
        {
            var next = DateTimeOffset.UtcNow.AddSeconds(20);
            var turn = 0;
            while (true)
            {
                await Task.Delay(TimeSpan.FromSeconds(1), cancel).ConfigureAwait(false);
                var now = DateTimeOffset.UtcNow;
                if (_invites.Incoming.Any(i => i.ExpiresAt <= now) || _invites.Sent.Any(s => s.ExpiresAt <= now) || _invites.Requests.Any(r => r.ExpiresAt <= now))
                {
                    Change(() => _invites = _invites with
                    {
                        Incoming = [.. _invites.Incoming.Where(i => i.ExpiresAt > now)],
                        Sent = [.. _invites.Sent.Where(s => s.ExpiresAt > now)],
                        Requests = [.. _invites.Requests.Where(r => r.ExpiresAt > now)],
                    });
                }
                if (now >= next && Profile.SignedIn && !string.IsNullOrWhiteSpace(Settings.Server))
                {
                    var (from, activity) = Inviters[turn++ % Inviters.Length];
                    PretendInvite(from, activity, 120);
                    next = now.AddSeconds(40);
                }
            }
        }
        catch (OperationCanceledException)
        {
            // closed
        }
    }

    private void Notice(Toast toast) => Toasted?.Invoke(this, toast);

    public async Task SendInviteAsync(string gamertag)
    {
        var lobby = Lobby;
        if (!InviteRules.CanInvite(lobby, SessionGame))
        {
            Notice(Notices.Invite(InviteRules.InviteShown(lobby, SessionGame) ? "private_not_leader" : "invite_private_only"));
            return;
        }
        if (_invites.IsSending(gamertag))
        {
            return; // one at a time
        }
        Change(() => _invites = _invites with { Sending = [.. _invites.Sending, gamertag] });
        await Pause(1200).ConfigureAwait(false);
        if (_frozenSending.Contains(gamertag))
        {
            return;
        }
        Change(() => _invites = _invites with
        {
            Sending = [.. _invites.Sending.Where(n => !string.Equals(n, gamertag, StringComparison.OrdinalIgnoreCase))],
            Sent = [.. _invites.Sent, new SentInvite(gamertag, lobby.LobbyId, DateTimeOffset.UtcNow.AddMinutes(2))],
        });
        Notice(Notices.Invite("invite_sent", gamertag));
    }

    public async Task AcceptInviteAsync(string id)
    {
        await Pause(400).ConfigureAwait(false);
        var invite = _invites.Incoming.FirstOrDefault(i => i.Id == id);
        Change(() => _invites = _invites with { Incoming = [.. _invites.Incoming.Where(i => i.Id != id)] });
        Notice(invite is null || invite.ExpiresAt <= DateTimeOffset.UtcNow ? Notices.Invite("invite_expired") : Notices.Invite("invite_joining"));
    }

    public async Task JoinAsync(string friend)
    {
        await Pause(600).ConfigureAwait(false);
        var f = Friends.Friends.FirstOrDefault(x => string.Equals(x.Name, friend, StringComparison.OrdinalIgnoreCase));
        Notice(f is not null && InviteRules.JoinAction(f, seated: true, SessionGame) == FriendJoinAction.Join ? Notices.Lobby("joined_freeroam", friend) : Notices.Lobby("not_joinable"));
    }

    public async Task AskToJoinAsync(string friend)
    {
        await Pause(600).ConfigureAwait(false);
        var f = Friends.Friends.FirstOrDefault(x => string.Equals(x.Name, friend, StringComparison.OrdinalIgnoreCase));
        Notice(f is not null && InviteRules.JoinAction(f, seated: true, SessionGame) == FriendJoinAction.AskToJoin ? Notices.Lobby("ask_sent", friend) : Notices.Lobby("not_joinable"));
    }

    public Task AllowJoinAsync(string requestId) => AnswerAsync(requestId, allow: true);

    public Task DeclineJoinAsync(string requestId) => AnswerAsync(requestId, allow: false);

    private async Task AnswerAsync(string requestId, bool allow)
    {
        await Pause(400).ConfigureAwait(false);
        var request = _invites.Requests.FirstOrDefault(r => r.Id == requestId);
        Change(() => _invites = _invites with { Requests = [.. _invites.Requests.Where(r => r.Id != requestId)] });
        Notice(request is null ? Notices.Lobby("join_gone") : allow ? Notices.Lobby("join_accepted", request.From) : Notices.Lobby("join_declined"));
    }
}
