// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-or-later; see LICENSE.
using System.Collections.ObjectModel;
using System.Globalization;
using System.Windows.Input;
using ForzaMP.App.Controls;
using ForzaMP.App.Input;
using ForzaMP.Core;
using CoreStrings = ForzaMP.Core.Strings;

namespace ForzaMP.App.ViewModels;

/// <summary>A line of the friends panel's list. The same instance while its person stays in the list (the focus stays).</summary>
public abstract class FriendsRow : ObservableObject
{
    private bool _isDefault;

    protected FriendsRow(string key) => Key = key;

    /// <summary>What makes it the same line after the list changed ("friend:Luna").</summary>
    public string Key { get; }

    /// <summary>Gets the focus when the panel opens, or when the line that had it is gone.</summary>
    public bool IsDefault
    {
        get => _isDefault;
        set => Set(ref _isDefault, value);
    }
}

/// <summary>"REQUESTS · 2", "FRIENDS · 5 ONLINE", "SENT · 1".</summary>
public sealed class FriendsSection : FriendsRow
{
    private string _text = "";

    public FriendsSection(string key)
        : base("section:" + key)
    {
    }

    public string Text
    {
        get => _text;
        set => Set(ref _text, value);
    }
}

/// <summary>Someone who wants to be a friend: Accept / Decline (A on Accept, X declines).</summary>
public sealed class FriendRequestRow : FriendsRow
{
    public FriendRequestRow(string name, string note, Action<FriendRequestRow> accept, Action<FriendRequestRow> decline)
        : base("in:" + name)
    {
        Name = name;
        Note = note;
        AcceptCommand = new RelayCommand(() => accept(this));
        DeclineCommand = new RelayCommand(() => decline(this));
    }

    public string Name { get; }

    public string Note { get; }

    public ICommand AcceptCommand { get; }

    public ICommand DeclineCommand { get; }
}

/// <summary>Someone who asks to join the lobby the player leads (INVITES.md §3): Allow (A) / Decline (X).</summary>
public sealed class JoinRequestRow : FriendsRow
{
    public JoinRequestRow(JoinRequest request, string note, Action<JoinRequestRow> allow, Action<JoinRequestRow> decline)
        : base("join:" + request.Id)
    {
        Id = request.Id;
        Name = request.From;
        Note = note;
        AllowCommand = new RelayCommand(() => allow(this));
        DeclineCommand = new RelayCommand(() => decline(this));
    }

    public string Id { get; }

    public string Name { get; }

    public string Note { get; }

    public ICommand AllowCommand { get; }

    public ICommand DeclineCommand { get; }
}

/// <summary>
/// A friend: A opens the gamercard (in invite mode: invites), X joins or asks to join their lobby, Y invites them into the
/// player's (INVITES.md §4). The Invite pill shows while the player leads a private lobby, and always in invite mode.
/// </summary>
public sealed class FriendRow : FriendsRow
{
    private Friend _friend;
    private string _stateText = "";
    private InviteRowState _pill;
    private string _pillText = "";
    private bool _showPill;
    private FriendJoinAction _join;
    private string _joinText = "";

    public FriendRow(Friend friend, Action<FriendRow> open)
        : base("friend:" + friend.Name)
    {
        _friend = friend;
        Name = friend.Name;
        OpenCommand = new RelayCommand(() => open(this));
    }

    public string Name { get; }

    public Friend Friend => _friend;

    public ICommand OpenCommand { get; }

    public FriendState State => _friend.State;

    public AvatarPresence Presence => _friend.State switch
    {
        FriendState.Playing => AvatarPresence.Playing,
        FriendState.Online => AvatarPresence.Online,
        _ => AvatarPresence.Offline,
    };

    /// <summary>"Playing", "Online · Private lobby", "Offline".</summary>
    public string StateText
    {
        get => _stateText;
        private set => Set(ref _stateText, value);
    }

    /// <summary>The Invite pill's state (INVITES.md §1).</summary>
    public InviteRowState Pill
    {
        get => _pill;
        private set
        {
            if (Set(ref _pill, value))
            {
                Raise(nameof(PillAvailable));
            }
        }
    }

    /// <summary>Only an Available pill invites: it is drawn as the accent.</summary>
    public bool PillAvailable => _pill == InviteRowState.Available;

    public string PillText
    {
        get => _pillText;
        private set => Set(ref _pillText, value);
    }

    public bool ShowPill
    {
        get => _showPill;
        private set => Set(ref _showPill, value);
    }

    public FriendJoinAction Join
    {
        get => _join;
        private set
        {
            if (Set(ref _join, value))
            {
                Raise(nameof(ShowJoin));
            }
        }
    }

    /// <summary>"Join" / "Ask to join" (what X does), shown only when the friend's lobby can be joined.</summary>
    public string JoinText
    {
        get => _joinText;
        private set => Set(ref _joinText, value);
    }

    public bool ShowJoin => _join != FriendJoinAction.None;

    internal void Update(Friend friend, string state, InviteRowState pill, string pillText, bool showPill, FriendJoinAction join, string joinText)
    {
        var changed = _friend != friend;
        _friend = friend;
        StateText = state;
        Pill = pill;
        PillText = pillText;
        ShowPill = showPill;
        Join = join;
        JoinText = joinText;
        if (changed)
        {
            Raise(nameof(Friend));
            Raise(nameof(State));
            Raise(nameof(Presence));
        }
    }
}

/// <summary>
/// An invite to the player, pinned at the top of the list while valid (owner, 2026-11-24): "{name} is inviting you to play {game}"
/// and the activity. Accept (A) only in the overlay and only for an invite into the game being played; otherwise only the message.
/// </summary>
public sealed class InviteRow : FriendsRow
{
    private string _note = "";
    private bool _acceptable;

    public InviteRow(Invite invite, Action<InviteRow> accept)
        : base("invite:" + invite.Id)
    {
        Id = invite.Id;
        Name = invite.From;
        AcceptCommand = new RelayCommand(() => accept(this), () => _acceptable);
    }

    public string Id { get; }

    public string Name { get; }

    /// <summary>"is inviting you to play Forza Horizon 2 · Free Roam", or "invites you to play · Free Roam" where it can be accepted.</summary>
    public string Note
    {
        get => _note;
        private set => Set(ref _note, value);
    }

    /// <summary>The Accept button shows (the overlay, the game being played, seated).</summary>
    public bool Acceptable
    {
        get => _acceptable;
        private set
        {
            if (Set(ref _acceptable, value))
            {
                CommandManager.InvalidateRequerySuggested();
            }
        }
    }

    public ICommand AcceptCommand { get; }

    internal void Update(string note, bool acceptable)
    {
        Note = note;
        Acceptable = acceptable;
    }
}

/// <summary>A request the player sent: Cancel.</summary>
public sealed class FriendSentRow : FriendsRow
{
    public FriendSentRow(string name, string note, Action<FriendSentRow> cancel)
        : base("out:" + name)
    {
        Name = name;
        Note = note;
        CancelCommand = new RelayCommand(() => cancel(this));
    }

    public string Name { get; }

    public string Note { get; }

    public ICommand CancelCommand { get; }
}

/// <summary>
/// The friends panel that slides in from the right on any page (Y / RB / F), and the overlay's Friends pane: add a friend by
/// gamertag, one message line, then WANT TO JOIN YOUR LOBBY (the leader's join requests: A allow, X decline), REQUESTS
/// (Accept / Decline), FRIENDS (A: the gamercard; X: Join / Ask to join; Y: Invite to my lobby) and SENT (Cancel).
/// <para>
/// Invite mode (INVITES.md §5: the game's Invite friends, the Lobby pane's Invite Friends): "Invite Players", friends only
/// (online first), each with its Invite pill; A invites, B is Done (<see cref="InviteModeDone"/>). Without a server
/// (<see cref="Locked"/>) it is only the locked state: friends live on a server.
/// </para>
/// </summary>
public sealed class FriendsPanelViewModel : LayerViewModel
{
    private readonly ShellViewModel _shell;
    private string _entry = "";
    private string? _localNote;
    private string? _focusName;
    private bool _inviteMode;

    public FriendsPanelViewModel(ShellViewModel shell)
    {
        _shell = shell ?? throw new ArgumentNullException(nameof(shell));
        AddCommand = new RelayCommand(Add);
        ConfigureOnlineCommand = new RelayCommand(shell.ConfigureOnline);
        Build();
    }

    public Strings S => _shell.S;

    /// <summary>For the rows' button glyphs (controller or keyboard).</summary>
    public ShellViewModel Shell => _shell;

    private ILauncher Launcher => _shell.Launcher;

    private FriendsView Friends => Launcher.Friends;

    /// <summary>No server is set: no list, no add field, only "Configure online".</summary>
    public bool Locked => !Launcher.OnlineEnabled;

    public bool Unlocked => !Locked;

    /// <summary>The locked state's button: Settings › Online (the panel closes).</summary>
    public ICommand ConfigureOnlineCommand { get; }

    /// <summary>An account that works: without it there is no friends list.</summary>
    public bool SignedIn => !Locked && Launcher.Profile.SignedIn;

    /// <summary>"5 of 8 online"; nothing before the list is there.</summary>
    public string Summary => SignedIn && Friends.Loaded && Friends.Friends.Count > 0
        ? S.Format("friends.summary",
            ("online", Friends.OnlineCount.ToString(CultureInfo.CurrentCulture)),
            ("total", Friends.Friends.Count.ToString(CultureInfo.CurrentCulture)))
        : "";

    // ── invite mode (INVITES.md §5) ──

    /// <summary>The list is for inviting players into the player's private lobby.</summary>
    public bool InviteMode
    {
        get => _inviteMode;
        set
        {
            if (Set(ref _inviteMode, value))
            {
                Raise(nameof(NormalMode));
                Raise(nameof(Title));
                Raise(nameof(InviteSubtitle));
                Raise(nameof(InviteSubtitleWarns));
                Raise(nameof(IsEmpty));
                Raise(nameof(IsInviteEmpty));
                Build();
                ApplyDefault();
                _shell.RefreshHints();
            }
        }
    }

    public bool NormalMode => !_inviteMode;

    /// <summary>B in invite mode: the owner of invite mode ends it (the overlay goes back where it was, or to the game).</summary>
    public event EventHandler? InviteModeDone;

    /// <summary>The panel's heading: "Friends", or "Invite Players".</summary>
    public string Title => _inviteMode ? S["friends.invite_mode.title"] : S["friends.title"];

    /// <summary>"To your private lobby", or (amber) why there is none to invite into.</summary>
    public string InviteSubtitle => CanInvite ? S["friends.invite_mode.subtitle"] : NoLobbyReason;

    public bool InviteSubtitleWarns => !CanInvite;

    /// <summary>
    /// The list is the overlay's Friends pane (the launcher over the game): only there are Invite and Join offered (owner,
    /// 2026-11-24: the launcher's own window has neither; the player isn't playing there).
    /// </summary>
    public bool InOverlay => _shell.IsOverlay;

    /// <summary>The player can invite now (the overlay; an FM5 private lobby they lead, an FH2 lobby of any kind: <see cref="InviteRules"/>).</summary>
    private bool CanInvite => InOverlay && InviteRules.CanInvite(Launcher.Lobby, Launcher.SessionGame);

    /// <summary>"Open a private lobby to invite friends", or "Only the lobby leader can invite" in someone else's.</summary>
    private string NoLobbyReason => InviteRules.InviteShown(Launcher.Lobby, Launcher.SessionGame) ? S["friends.why.not_leader"] : S["friends.why.no_lobby"];

    // ── add a friend ──

    /// <summary>The "add a friend" field. Gamertags have no spaces.</summary>
    public string Entry
    {
        get => _entry;
        set
        {
            var clean = string.Concat((value ?? "").Where(c => !char.IsWhiteSpace(c)));
            var changed = _entry != clean;
            _entry = clean;
            if (changed)
            {
                _localNote = null;
                Raise(nameof(NoteText));
                Raise(nameof(NoteTone));
                Raise(nameof(ShowPlaceholder));
            }
            if (changed || clean != value)
            {
                Raise();
            }
        }
    }

    public bool ShowPlaceholder => _entry.Length == 0;

    public ICommand AddCommand { get; }

    /// <summary>A gamertag another player can have.</summary>
    public static bool ValidName(string name) =>
        ForzaMP.Core.Gamertag.Known(name);

    private void Add()
    {
        var entry = _entry.Trim();
        if (!SignedIn || Friends.Busy)
        {
            return;
        }
        if (!ValidName(entry))
        {
            _localNote = CoreStrings.GamertagRule;
            Raise(nameof(NoteText));
            Raise(nameof(NoteTone));
            return;
        }
        Entry = "";
        Run(() => Launcher.AddFriendAsync(entry));
    }

    /// <summary>Enter in the field, or OK on the on-screen keyboard: adds when the gamertag is a valid one.</summary>
    public void Submit()
    {
        if (_entry.Length > 0)
        {
            Add();
        }
    }

    /// <summary>Exactly one message line, as in the Rust launcher: not signed in, the last outcome, loading, or what friends are.</summary>
    public string NoteText => !SignedIn ? CoreStrings.SignInToAddFriends
        : _localNote ?? Friends.Note
        ?? (!Friends.Loaded ? CoreStrings.LoadingFriends : CoreStrings.FriendsAreYours);

    /// <summary>bad / good / muted.</summary>
    public string NoteTone => !SignedIn ? "muted"
        : _localNote is not null ? "bad"
        : Friends.Note is not null ? Friends.NoteIsError ? "bad" : "good"
        : "muted";

    public bool IsLoading => SignedIn && !Friends.Loaded;

    public bool IsEmpty => !_inviteMode && SignedIn && Friends.Loaded && Friends.Friends.Count == 0 && Friends.Incoming.Count == 0 && Friends.Outgoing.Count == 0
        && Launcher.Invites.Requests.Count == 0 && Launcher.Invites.Pinned(DateTimeOffset.UtcNow).Count == 0;

    /// <summary>Invite mode with nobody to invite: "No friends to invite yet".</summary>
    public bool IsInviteEmpty => _inviteMode && SignedIn && Friends.Loaded && Friends.Friends.Count == 0;

    // ── the list ──

    /// <summary>Sections and their lines, changed in place.</summary>
    public ObservableCollection<FriendsRow> Rows { get; } = [];

    /// <summary>
    /// The hint bar: invite mode's Done and Invite; in the overlay Y Invite (while the player can invite) and X Join (while a friend's
    /// lobby can be joined); the launcher's own window has neither (owner, 2026-11-24).
    /// </summary>
    public override IReadOnlyList<Hint> Hints
    {
        get
        {
            if (_inviteMode)
            {
                return [new Hint(PadButton.B, S["hint.done"]), new Hint(PadButton.A, S["hint.invite"])];
            }
            var hints = new List<Hint>();
            if (CanInvite)
            {
                hints.Add(new Hint(PadButton.Y, S["hint.invite"]));
            }
            if (InOverlay && Rows.Any(r => r is FriendRow { ShowJoin: true }))
            {
                hints.Add(new Hint(PadButton.X, S["hint.join"]));
            }
            hints.Add(new Hint(PadButton.B, S["hint.close"]));
            hints.Add(new Hint(PadButton.A, S["hint.ok"]));
            return hints;
        }
    }

    /// <summary>
    /// X and Y on the focused line (INVITES.md §4), in the overlay only: a friend's X joins or asks, Y invites; a request's X declines
    /// (also in the launcher's window). B in invite mode is Done. True when used (a Y off the rows still closes the panel).
    /// </summary>
    public override bool OnButton(PadButton button)
    {
        if (button == PadButton.B && _inviteMode)
        {
            if (InviteModeDone is { } done)
            {
                done(this, EventArgs.Empty);
            }
            else
            {
                InviteMode = false; // nobody opened it here (the side panel shows the same list): just the plain list again
            }
            return true;
        }
        var focused = _shell.FocusedData?.Invoke();
        switch (button, focused)
        {
            case (PadButton.Y, FriendRow row) when InOverlay:
                Invite(row);
                return true;
            case (PadButton.X, FriendRow row) when !_inviteMode && InOverlay:
                JoinFriend(row);
                return true;
            case (PadButton.X, JoinRequestRow request):
                DeclineJoin(request);
                return true;
            case (PadButton.X, FriendRequestRow request):
                Decline(request);
                return true;
            default:
                return false;
        }
    }

    /// <summary>The line that gets the focus when the panel opens next (a friend's avatar of the top bar was chosen).</summary>
    public void FocusOn(string? name)
    {
        _focusName = name;
        ApplyDefault();
    }

    public override void OnOpened() => ApplyDefault();

    public override void OnClosed()
    {
        _focusName = null;
        _localNote = null;
        Raise(nameof(NoteText));
        Raise(nameof(NoteTone));
    }

    public override void OnStateChanged()
    {
        Build();
        ApplyDefault();
        base.OnStateChanged();
    }

    private void Build()
    {
        var friends = Friends;
        var lobby = Launcher.Lobby;
        var invites = Launcher.Invites;
        var now = DateTimeOffset.UtcNow;
        var overlay = InOverlay;
        var game = Launcher.SessionGame;
        var canInvite = CanInvite; // the overlay only
        var seated = Launcher.Session.Seated; // no lobby action before a game session holds a seat
        var wanted = new List<(string Key, Func<FriendsRow> Create, Action<FriendsRow> Update)>();
        void Section(string key, string text) =>
            wanted.Add(("section:" + key, () => new FriendsSection(key), row => ((FriendsSection)row).Text = text));
        static string Count(int n) => n.ToString(CultureInfo.CurrentCulture);

        if (SignedIn && friends.Loaded)
        {
            // the invites to the player, pinned at the top while valid (both windows); Accept only in the overlay, for the game played
            IReadOnlyList<(Invite Invite, bool Acceptable)> pinned = _inviteMode ? [] : invites.Pinned(now);
            if (pinned.Count > 0)
            {
                Section("invites", S.Format("friends.section.invites", ("n", Count(pinned.Count))));
                foreach (var (invite, incoming) in pinned)
                {
                    var acceptable = overlay && incoming && InviteRules.Acceptable(invite, seated, game);
                    var note = (acceptable ? S["friends.invite.note_here"] : S.Format("friends.invite.note", ("game", GameLabels.Name(invite.Game, Launcher.Games))))
                        + " · " + Notices.InviteDetail(invite.Activity, invite.OtherServer(Launcher.Settings.Server));
                    wanted.Add(("invite:" + invite.Id, () => new InviteRow(invite, AcceptInvite), row => ((InviteRow)row).Update(note, acceptable)));
                }
            }
            if (!_inviteMode && lobby is { IsPrivate: true, IsLeader: true } && invites.Requests.Count > 0)
            {
                Section("joins", S.Format("friends.section.join_requests", ("n", Count(Math.Min(invites.Requests.Count, InvitesView.MaxRequests)))));
                foreach (var request in invites.Requests.Take(InvitesView.MaxRequests))
                {
                    wanted.Add(("join:" + request.Id, () => new JoinRequestRow(request, S["friends.join_request.note"], AllowJoin, DeclineJoin), _ => { }));
                }
            }
            if (!_inviteMode && friends.Incoming.Count > 0)
            {
                Section("requests", S.Format("friends.section.requests", ("n", Count(friends.Incoming.Count))));
                foreach (var request in friends.Incoming)
                {
                    wanted.Add(("in:" + request.Name, () => new FriendRequestRow(request.Name, S["friends.wants"], Accept, Decline), _ => { }));
                }
            }
            if (friends.Friends.Count > 0)
            {
                Section("friends", S.Format("friends.section.friends", ("n", Count(friends.OnlineCount))));
                foreach (var friend in friends.Friends.OrderBy(f => f.State).ThenBy(f => f.Name, StringComparer.CurrentCultureIgnoreCase))
                {
                    var pill = InviteRules.RowState(friend, lobby, invites, now, game);
                    // the launcher's window: neither; invite mode: only inviting; none until seated, nor where the join would fail
                    var join = _inviteMode || !overlay ? FriendJoinAction.None : InviteRules.JoinAction(friend, seated, game);
                    wanted.Add(("friend:" + friend.Name, () => new FriendRow(friend, OpenFriend), row => ((FriendRow)row).Update(
                        friend, FriendPresence.Text(friend), pill, PillText(pill), overlay && (_inviteMode || canInvite), join,
                        join switch { FriendJoinAction.Join => S["friends.join"], FriendJoinAction.AskToJoin => S["friends.ask_join"], _ => "" })));
                }
            }
            if (!_inviteMode && friends.Outgoing.Count > 0)
            {
                Section("sent", S.Format("friends.section.sent", ("n", Count(friends.Outgoing.Count))));
                foreach (var request in friends.Outgoing)
                {
                    wanted.Add(("out:" + request.Name, () => new FriendSentRow(request.Name, S["friends.sent"], CancelRequest), _ => { }));
                }
            }
        }

        // in place: a line that stays keeps its instance (and the focus on it)
        for (var i = 0; i < wanted.Count; i++)
        {
            var (key, create, update) = wanted[i];
            var at = -1;
            for (var j = i; j < Rows.Count; j++)
            {
                if (Rows[j].Key == key)
                {
                    at = j;
                    break;
                }
            }
            if (at < 0)
            {
                Rows.Insert(i, create());
            }
            else if (at != i)
            {
                Rows.Move(at, i);
            }
            update(Rows[i]);
        }
        while (Rows.Count > wanted.Count)
        {
            Rows.RemoveAt(Rows.Count - 1);
        }
    }

    private string PillText(InviteRowState state) => S[state switch
    {
        InviteRowState.Available => "friends.pill.invite",
        InviteRowState.Sending => "friends.pill.sending",
        InviteRowState.Invited => "friends.pill.invited",
        InviteRowState.InLobby => "friends.pill.in_lobby",
        InviteRowState.Offline => "friends.pill.offline",
        InviteRowState.CantJoin => "friends.pill.cant_join",
        _ => "friends.pill.no_lobby",
    }];

    /// <summary>One default line at most: the asked friend, else the first join request or friend request (invite mode: the first friend), else none.</summary>
    private void ApplyDefault()
    {
        FriendsRow? chosen = null;
        if (_focusName is { } name)
        {
            chosen = Rows.FirstOrDefault(r => r is FriendRow friend && string.Equals(friend.Name, name, StringComparison.OrdinalIgnoreCase))
                ?? Rows.FirstOrDefault(r => r is FriendRequestRow request && string.Equals(request.Name, name, StringComparison.OrdinalIgnoreCase));
        }
        chosen ??= _inviteMode ? Rows.FirstOrDefault(r => r is FriendRow) : Rows.FirstOrDefault(r => r is JoinRequestRow or FriendRequestRow);
        foreach (var row in Rows)
        {
            row.IsDefault = ReferenceEquals(row, chosen);
        }
    }

    /// <summary>The line after this one (else the one before) takes the focus when this one goes.</summary>
    private void FocusNextTo(FriendsRow leaving)
    {
        var at = Rows.IndexOf(leaving);
        var next = Rows.Skip(at + 1).FirstOrDefault(r => r is not FriendsSection)
            ?? Rows.Take(Math.Max(0, at)).LastOrDefault(r => r is not FriendsSection);
        _focusName = next switch
        {
            FriendRow friend => friend.Name,
            FriendRequestRow request => request.Name,
            _ => null,
        };
        foreach (var row in Rows)
        {
            row.IsDefault = ReferenceEquals(row, next);
        }
    }

    // ── actions ──

    private static void Run(Func<Task> action) => RelayCommand.Async(action).Execute(null);

    private void Accept(FriendRequestRow row)
    {
        if (!Friends.Busy)
        {
            FocusNextTo(row);
            Run(() => Launcher.AcceptFriendAsync(row.Name));
        }
    }

    private void Decline(FriendRequestRow row)
    {
        if (!Friends.Busy)
        {
            FocusNextTo(row);
            Run(() => Launcher.RemoveFriendAsync(row.Name, FriendRemoval.Reject));
        }
    }

    private void CancelRequest(FriendSentRow row)
    {
        if (!Friends.Busy)
        {
            FocusNextTo(row);
            Run(() => Launcher.RemoveFriendAsync(row.Name, FriendRemoval.Cancel));
        }
    }

    private void AllowJoin(JoinRequestRow row)
    {
        FocusNextTo(row);
        Run(() => Launcher.AllowJoinAsync(row.Id));
    }

    private void DeclineJoin(JoinRequestRow row)
    {
        FocusNextTo(row);
        Run(() => Launcher.DeclineJoinAsync(row.Id));
    }

    /// <summary>
    /// Y (or A in invite mode) on a friend: only an Available row sends (once: the launcher drops a second press while one runs);
    /// no lobby to invite into, or a friend who cannot join, says why; any other state's reason is on the row already.
    /// </summary>
    private void Invite(FriendRow row)
    {
        if (!InOverlay)
        {
            return; // the launcher's own window invites nobody (owner, 2026-11-24)
        }
        switch (InviteRules.RowState(row.Friend, Launcher.Lobby, Launcher.Invites, DateTimeOffset.UtcNow, Launcher.SessionGame))
        {
            case InviteRowState.Available:
                Run(() => Launcher.SendInviteAsync(row.Name));
                break;
            case InviteRowState.NoLobby:
                _shell.ShowToast(S["friends.title"], NoLobbyReason, ToastKind.Warning);
                break;
            case InviteRowState.CantJoin:
                _shell.ShowToast(S["friends.title"], S[row.Friend.Excluded == FriendExclusion.WhoCanJoin ? "friends.why.who_can_join" : "friends.why.cannot_join"], ToastKind.Warning);
                break;
        }
    }

    /// <summary>A on a pinned invite that can be taken here: the same accept as the toast's hold (one at a time in the launcher).</summary>
    private void AcceptInvite(InviteRow row)
    {
        if (row.Acceptable)
        {
            FocusNextTo(row);
            Run(() => Launcher.AcceptInviteAsync(row.Id));
        }
    }
    /// <summary>X on a friend: join their open lobby, ask to join their private one, or say there is nothing to join.</summary>
    private void JoinFriend(FriendRow row)
    {
        switch (row.Join)
        {
            case FriendJoinAction.Join:
                Run(() => Launcher.JoinAsync(row.Name));
                break;
            case FriendJoinAction.AskToJoin:
                Run(() => Launcher.AskToJoinAsync(row.Name));
                break;
            default:
                var notice = Notices.Lobby("not_joinable");
                _shell.ShowToast(notice.Title, notice.Body, notice.Kind);
                break;
        }
    }

    /// <summary>A on a friend: the gamercard (Join / Ask to join, Invite to my game, Remove friend); in invite mode, invites.</summary>
    private void OpenFriend(FriendRow row)
    {
        if (_inviteMode)
        {
            Invite(row);
            return;
        }
        var modal = new ModalViewModel { Title = row.Name, Body = row.StateText };
        if (row.Join != FriendJoinAction.None)
        {
            modal.Actions.Add(new ModalAction(S[row.Join == FriendJoinAction.Join ? "friends.card.join" : "friends.card.ask_join"], () =>
            {
                _shell.CloseModal(modal);
                JoinFriend(row);
            }));
        }
        if (CanInvite)
        {
            modal.Actions.Add(new ModalAction(S["friends.card.invite"], () =>
            {
                _shell.CloseModal(modal);
                Invite(row);
            }));
        }
        modal.Actions.Add(new ModalAction(S["friends.remove"], () =>
        {
            _shell.CloseModal(modal);
            Run(() => RemoveAsync(row));
        }));
        modal.Bottom = new ModalAction(S["common.close"], () => _shell.CloseModal(modal));
        _shell.ShowModal(modal);
    }

    private async Task RemoveAsync(FriendRow row)
    {
        var sure = await _shell.ConfirmAsync(
            S["friends.remove.title"],
            S.Format("friends.remove.body", ("name", row.Name)),
            S["friends.remove.yes"]).ConfigureAwait(true);
        if (sure && !Friends.Busy)
        {
            FocusNextTo(row);
            await Launcher.RemoveFriendAsync(row.Name, FriendRemoval.Unfriend).ConfigureAwait(true);
        }
    }
}
