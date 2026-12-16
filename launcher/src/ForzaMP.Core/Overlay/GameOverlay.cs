// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-or-later; see LICENSE.
using System.Globalization;
using System.Text.Json;
using ForzaMP.Core.Net;

namespace ForzaMP.Core.Overlay;

/// <summary>The machine's link, as the top bar's network icon draws it.</summary>
public enum OverlayNetwork { Wifi, Wired, Offline }

/// <summary>Where the battery's power comes from (the battery icon: bolt while charging, plug on the charger without filling).</summary>
public enum OverlayPower { OnBattery, Charging, PluggedIn }

/// <summary>
/// The top bar's right side but the clock, for the in-game overlay page's header (<see cref="GameOverlay.Status"/>).
/// </summary>
/// <param name="WifiBars">Wi-Fi strength 0..3 (wired / offline: 0).</param>
/// <param name="BatteryPercent">0..100; null on a machine without a battery (the header shows none).</param>
public sealed record OverlayStatus(OverlayNetwork Network, int WifiBars, int? BatteryPercent, OverlayPower Power);

/// <summary>
/// The in-game overlay (docs/contracts/LAUNCHER_API.md "In-game overlay"): the whole overlay page is drawn by the game's
/// overlay DLL (forzamp-overlay.dll) inside the game's own frames, in the look of the launcher's overlay page
/// (Views/OverlayPage.xaml, docs/DESIGN.md §11), while the game keeps the screen, the focus and the pad. The launcher decides
/// and the DLL draws: this class gives the DLL the panes' model, already in the player's language, with the theme's colours
/// (GET /local/v1/overlay/view, a long poll on <c>seq</c>), and carries out what the player asks there through
/// <see cref="ILauncher"/> (POST /local/v1/overlay/action). The outcomes are the launcher's own notice toasts, which the DLL
/// draws from GET /local/v1/toasts.
/// <list type="bullet">
/// <item>Game: the running game, "Playing on …", Back to Game, Quit Game (<see cref="ILauncher.CloseGameAsync"/>, asked first).</item>
/// <item>Lobby: OverlayViewModel.Lobby*.cs's: the roster, a private lobby to make, the open ones to join, the leader's settings and
/// Remove from Lobby, Leave Lobby.</item>
/// <item>Friends: FriendsPanelViewModel's: requests, join requests, friends with presence and lobby, join / ask to join, invite.</item>
/// </list>
/// While the DLL polls (<see cref="GameDraws"/>), the launcher does not put its own window over that game: the shortcut is the
/// DLL's. Every member is safe from any thread.
/// </summary>
public sealed class GameOverlay
{
    /// <summary>The longest GET /local/v1/overlay/view waits for a change.</summary>
    public static readonly TimeSpan MaxWait = TimeSpan.FromSeconds(25);

    /// <summary>No poll for this long: the game has no in-game overlay (any more); the launcher's own overlay works again.</summary>
    public static readonly TimeSpan Fallback = TimeSpan.FromSeconds(15);

    /// <summary>An action's answer waits for the launcher this long; after it the answer is 202 and the outcome is a toast.</summary>
    public static readonly TimeSpan ActionWait = TimeSpan.FromSeconds(15);

    /// <summary>The server's limit of a lobby name.</summary>
    public const int MaxLobbyName = 32;

    /// <summary>The panes the DLL may say it shows ("" : it is closed).</summary>
    public static readonly IReadOnlyList<string> Panes = ["game", "lobby", "friends", "connection", "settings"];

    /// <summary>The light theme's colours (Themes/Colors.Light.xaml), by role: what a launcher without a window sends.</summary>
    public static IReadOnlyDictionary<string, string> LightPalette { get; } = new Dictionary<string, string>(StringComparer.Ordinal)
    {
        ["background"] = "#FFEBEBEB", ["surface"] = "#FFFFFFFF", ["surfaceAlt"] = "#FFF6F6F6", ["modal"] = "#FFF0F0F0", ["text"] = "#FF2B2B2B",
        ["textMuted"] = "#FF6C6C6C", ["textFaint"] = "#FFAEAEAE", ["accent"] = "#FF1E64E6", ["accentSoft"] = "#1F1E64E6", ["onAccent"] = "#FFFFFFFF",
        ["rule"] = "#FFC6C6C6", ["bar"] = "#FF2B2B2B", ["good"] = "#FF16A34A", ["warn"] = "#FFD98200", ["bad"] = "#FFE0352B", ["dim"] = "#73000000",
        ["focusFill"] = "#FFFFFFFF", ["track"] = "#FFCFCFCF", ["knob"] = "#FFFFFFFF", ["hover"] = "#0D000000", ["pressed"] = "#1A000000",
        ["glyph"] = "#FF2B2B2B", ["onGlyph"] = "#FFEBEBEB", ["toast"] = "#FFFFFFFF", ["outline"] = "#FF8A8A8A",
    };

    /// <summary>The dark theme's colours (Themes/Colors.Dark.xaml), by role.</summary>
    public static IReadOnlyDictionary<string, string> DarkPalette { get; } = new Dictionary<string, string>(StringComparer.Ordinal)
    {
        ["background"] = "#FF2A2A2D", ["surface"] = "#FF434349", ["surfaceAlt"] = "#FF3A3A3F", ["modal"] = "#FF3E3E44", ["text"] = "#FFF3F3F3",
        ["textMuted"] = "#FFB1B1B6", ["textFaint"] = "#FF737378", ["accent"] = "#FF5CB8FF", ["accentSoft"] = "#2E5CB8FF", ["onAccent"] = "#FF0F1A26",
        ["rule"] = "#FF5E5E64", ["bar"] = "#FFF3F3F3", ["good"] = "#FF3DD27A", ["warn"] = "#FFFFB933", ["bad"] = "#FFFF6B61", ["dim"] = "#99000000",
        ["focusFill"] = "#FF4E4E55", ["track"] = "#FF646469", ["knob"] = "#FFFFFFFF", ["hover"] = "#12FFFFFF", ["pressed"] = "#24FFFFFF",
        ["glyph"] = "#FFF3F3F3", ["onGlyph"] = "#FF2A2A2D", ["toast"] = "#FF4E4E55", ["outline"] = "#FF8E8E94",
    };

    /// <summary>The window's brush keys of the roles (Themes/Colors.*.xaml): the window reads its live theme with them.</summary>
    public static IReadOnlyList<(string Role, string Key)> PaletteKeys { get; } =
    [
        ("background", "Brush.Background"), ("surface", "Brush.Surface"), ("surfaceAlt", "Brush.SurfaceAlt"), ("modal", "Brush.Modal"),
        ("text", "Brush.Text"), ("textMuted", "Brush.TextMuted"), ("textFaint", "Brush.TextFaint"), ("accent", "Brush.Accent"),
        ("accentSoft", "Brush.AccentSoft"), ("onAccent", "Brush.OnAccent"), ("rule", "Brush.Rule"), ("bar", "Brush.Bar"), ("good", "Brush.Good"),
        ("warn", "Brush.Warn"), ("bad", "Brush.Bad"), ("dim", "Brush.Dim"), ("focusFill", "Brush.Focus.Fill"), ("track", "Brush.Track"),
        ("knob", "Brush.Knob"), ("hover", "Brush.Hover"), ("pressed", "Brush.Pressed"), ("glyph", "Brush.Glyph"), ("onGlyph", "Brush.OnGlyph"),
        ("toast", "Brush.Toast"), ("outline", "Brush.Outline"),
    ];

    private static readonly JsonSerializerOptions Wire = new()
    {
        Encoder = System.Text.Encodings.Web.JavaScriptEncoder.UnsafeRelaxedJsonEscaping, // the DLL reads plain UTF-8 (and \uXXXX)
    };

    private readonly TimeProvider _clock;
    private readonly Lock _gate = new();
    private ILauncher? _launcher;
    private Action<Toast>? _notify;
    private TaskCompletionSource _changed = new(TaskCreationOptions.RunContinuationsAsynchronously);
    private string _key = "";
    private long _seq;
    private long? _seenAt;
    private int _waiting;
    private Dictionary<string, string>? _palette;
    private OverlayStatus? _status;
    private string _pane = "";
    private readonly HashSet<string> _busy = new(StringComparer.Ordinal);
    private readonly Dictionary<string, bool> _invitedOnly = new(StringComparer.Ordinal);

    public GameOverlay(TimeProvider clock)
    {
        _clock = clock ?? throw new ArgumentNullException(nameof(clock));
    }

    /// <summary>
    /// The launcher it shows (its views) and acts on; <paramref name="notify"/> shows a toast of the launcher's (a refusal decided
    /// here, as the window's own pages show it). Once, from the launcher's constructor.
    /// </summary>
    public void Attach(ILauncher launcher, Action<Toast> notify)
    {
        ArgumentNullException.ThrowIfNull(launcher);
        ArgumentNullException.ThrowIfNull(notify);
        lock (_gate)
        {
            _launcher = launcher;
            _notify = notify;
        }
        launcher.Changed += (_, _) => Refresh();
        Strings.Changed += Refresh;
    }

    /// <summary>
    /// The game's overlay DLL is there: it is waiting in a poll now, or asked within <see cref="Fallback"/>. The launcher's own
    /// shortcut watcher and its window over the game then stay off for that game (the shortcut is the DLL's).
    /// </summary>
    public bool GameDraws
    {
        get
        {
            lock (_gate)
            {
                return DrawsLocked;
            }
        }
    }

    private bool DrawsLocked => _waiting > 0 || (_seenAt is { } at && _clock.GetElapsedTime(at) < Fallback);

    /// <summary>The overlay is open in the game now (the DLL said which pane it shows, and still polls).</summary>
    public bool IsOpen
    {
        get
        {
            lock (_gate)
            {
                return _pane.Length > 0 && DrawsLocked;
            }
        }
    }

    /// <summary>The pane the DLL shows ("" while closed).</summary>
    public string Pane
    {
        get
        {
            lock (_gate)
            {
                return _pane;
            }
        }
    }

    public long Seq
    {
        get
        {
            lock (_gate)
            {
                return _seq;
            }
        }
    }

    /// <summary>
    /// The theme's colours by role (<see cref="PaletteKeys"/>), "#AARRGGBB": the window sets its live theme (contrast included);
    /// null: <see cref="LightPalette"/> or <see cref="DarkPalette"/> after the settings' theme.
    /// </summary>
    public IReadOnlyDictionary<string, string>? Palette
    {
        get
        {
            lock (_gate)
            {
                return _palette;
            }
        }
        set
        {
            lock (_gate)
            {
                if (value is not null && _palette is not null && value.Count == _palette.Count
                    && value.All(p => _palette.TryGetValue(p.Key, out var v) && v == p.Value))
                {
                    return;
                }
                _palette = value is null ? null : new Dictionary<string, string>(value, StringComparer.Ordinal);
                RefreshLocked();
            }
        }
    }

    /// <summary>
    /// The top bar's network and battery (the window's ShellViewModel reads them: the Windows APIs, or the Linux kernel's files
    /// under Wine/Proton), drawn in the page's header beside the clock; null: not read yet (only the clock is drawn). A change
    /// moves <c>seq</c> on and answers the waiting poll.
    /// </summary>
    public OverlayStatus? Status
    {
        get
        {
            lock (_gate)
            {
                return _status;
            }
        }
        set
        {
            lock (_gate)
            {
                if (value == _status)
                {
                    return;
                }
                _status = value;
                RefreshLocked();
            }
        }
    }

    /// <summary>Builds the view again; a change moves <c>seq</c> on and answers the waiting poll.</summary>
    public void Refresh()
    {
        lock (_gate)
        {
            RefreshLocked();
        }
    }

    /// <summary>The answer GET /local/v1/overlay/view gives now (the harness writes it as the DLL's test fixture).</summary>
    public string Answer()
    {
        lock (_gate)
        {
            RefreshLocked();
            return AnswerLocked();
        }
    }

    private string AnswerLocked() => "{\"seq\":" + _seq.ToString(CultureInfo.InvariantCulture) + (_key.Length > 2 ? "," + _key[1..] : "}");

    private void RefreshLocked()
    {
        if (_launcher is not { } launcher)
        {
            return;
        }
        var key = Build(launcher);
        if (key != _key)
        {
            _key = key;
            _seq++;
            var done = _changed;
            _changed = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
            done.TrySetResult();
        }
    }

    // ---- the view ---------------------------------------------------------------------------

    private static string T(string key) => Strings.T(key);

    private static string F(string key, params (string Name, string? Value)[] args) => Strings.F(key, args);

    private static string N(long n) => Strings.N(n);

    private static string HostOf(string? server)
    {
        var s = (server ?? "").Trim();
        var at = s.IndexOf("://", StringComparison.Ordinal);
        return (at >= 0 ? s[(at + 3)..] : s).TrimEnd('/');
    }

    /// <summary>"Free Roam", "Car Meet", …; null for an activity the catalogs do not know.</summary>
    private static string? ActivityLabel(string? activity) =>
        activity is { Length: > 0 } && T("invites.activity." + activity) is var label && label != "invites.activity." + activity ? label : null;

    private static string GameName(ILauncher l)
    {
        if (l.Games.FirstOrDefault(g => g.Id == l.RunningGame) is { } running)
        {
            return running.Name;
        }
        if (l.Games.Count > 0)
        {
            return l.Games[0].Name;
        }
        var id = l.Game.Install?.TargetId ?? l.Settings.Target;
        return l.Game.Targets.FirstOrDefault(t => string.Equals(t.Id, id, StringComparison.OrdinalIgnoreCase))?.DisplayName ?? id;
    }

    /// <summary>The whole view but <c>seq</c>, as JSON (what decides "changed").</summary>
    private string Build(ILauncher l)
    {
        var online = l.OnlineEnabled;
        var lobby = l.Lobby;
        var entries = new List<object> { Entry("game", "overlay.game", "gamepad") };
        if (lobby.InLobby || online)
        {
            entries.Add(Entry("lobby", "overlay.lobby", "globe"));
        }
        entries.Add(Entry("friends", "overlay.friends", "friends"));
        entries.Add(Entry("connection", "overlay.connection", "signal", soon: true));
        entries.Add(Entry("settings", "overlay.settings", "settings", separator: true, soon: true));
        var view = new
        {
            shortcut = l.Settings.Ui.OverlayShortcut.WireName(),
            clock = _clock.GetLocalNow().ToString("t", Strings.Culture.Name.Length > 0 ? Strings.Culture : CultureInfo.CurrentCulture),
            status = StatusView(_status),
            palette = _palette ?? (string.Equals(l.Settings.Ui.Theme, "dark", StringComparison.OrdinalIgnoreCase) ? DarkPalette : LightPalette),
            text = new
            {
                title = T("overlay.title"),
                live = T("overlay.live"),
                soon = T("overlay.soon"),
                soonBody = T("overlay.soon_body"),
                typeHint = T("overlay.type_hint"),
                ok = T("hint.ok"),
                back = T("hint.back"),
                backToGame = T("overlay.back"),
                friends = T("hint.friends"),
                invite = T("hint.invite"),
                join = T("hint.join"),
                decline = T("hint.decline"),
                done = T("hint.done"),
                cancel = T("common.cancel"),
                select = T("picker.hint.select"),
            },
            entries,
            busy = _busy.Order(StringComparer.Ordinal).ToList(),
            game = GameView(l, online),
            lobby = LobbyView(l, lobby),
            friends = FriendsView(l, lobby, online),
            report = ReportView(l, online),
        };
        return JsonSerializer.Serialize(view, Wire);
    }

    /// <summary>The header's <c>status</c>: null until the window has read it.</summary>
    private static object? StatusView(OverlayStatus? s) => s is null ? null : new
    {
        network = s.Network switch { OverlayNetwork.Wired => "wired", OverlayNetwork.Offline => "offline", _ => "wifi" },
        wifiBars = s.Network == OverlayNetwork.Wifi ? Math.Clamp(s.WifiBars, 0, 3) : 0,
        battery = s.BatteryPercent is { } percent ? new
        {
            percent = Math.Clamp(percent, 0, 100),
            charging = s.Power == OverlayPower.Charging,
            pluggedIn = s.Power == OverlayPower.PluggedIn,
        } : null,
    };

    private static object Entry(string key, string title, string icon, bool separator = false, bool locked = false, bool soon = false) =>
        new { key, title = T(title), icon, separator, locked, soon };

    private static object GameView(ILauncher l, bool online)
    {
        var host = HostOf(l.Settings.Server);
        var canQuit = l.RunningGame is not null || l.Session.GameRunning;
        return new
        {
            name = GameName(l),
            status = online
                ? F("overlay.playing_on", ("server", host), ("seated", N(l.Server.Seated)), ("total", N(l.Server.SeatsTotal)))
                : T("overlay.playing_offline"),
            backToGame = T("overlay.back_to_game"),
            quit = canQuit ? new
            {
                label = T("home.overlay.quit"),
                title = T("quitgame.title"),
                body = online ? T("quitgame.body") + " " + T("quitgame.seat") : T("quitgame.body"),
                yes = T("quitgame.yes"),
                no = T("common.cancel"),
            } : null,
        };
    }

    private static string Count(LobbyView lobby) => lobby.Capacity is { } capacity
        ? F("overlay.lobby.count", ("n", N(lobby.Players.Count)), ("total", N(capacity)))
        : F("overlay.lobby.count_open", ("n", N(lobby.Players.Count)));

    private bool InvitedOnly(LobbyView lobby) =>
        lobby.WhoCanJoin is { } who ? who == "invited" : lobby.LobbyId is { } id && _invitedOnly.TryGetValue(id, out var only) && only;

    private object LobbyView(ILauncher l, LobbyView lobby)
    {
        var seated = l.Session.Seated;
        var kindText = lobby.Kind switch
        {
            LobbyKind.Open => T("overlay.lobby.open"),
            LobbyKind.Private => T("overlay.lobby.private"),
            _ => "",
        };
        var subtitle = !lobby.InLobby ? T("overlay.lobby.none") : kindText.Length > 0 ? kindText + " · " + Count(lobby) : Count(lobby);
        var title = lobby.Name is { Length: > 0 } name ? name
            : lobby.InLobby && ActivityLabel(lobby.Activity) is { } activity ? activity
            : T("overlay.lobby");
        var leader = lobby.IsLeader;
        var players = lobby.InLobby ? lobby.Players.OrderByDescending(p => p.IsYou).Select(p => Player(p, leader)).ToList() : [];
        var game = l.SessionGame;
        var canInvite = InviteRules.CanInvite(lobby, game);
        return new
        {
            title,
            subtitle,
            seated,
            inLobby = lobby.InLobby,
            kind = lobby.Kind switch { LobbyKind.Open => "open", LobbyKind.Private => "private", _ => "" },
            leader,
            // lobbies are made and found in the game (owner, 2026-11-24): out of one, only that is said
            note = !seated ? T("core.notice.load_game") : !lobby.InLobby ? T("overlay.lobby.not_in") : "",
            you = T("overlay.lobby.you"),
            // an FM5 private lobby, an FH2 lobby of any kind; greyed with the reason where only the leader can invite
            invite = InviteRules.InviteShown(lobby, game) ? new { label = T("overlay.lobby.invite"), enabled = canInvite, why = canInvite ? "" : T("friends.why.not_leader") } : null,
            // a private lobby's PIN, for its members to pass on; out of one, Join with a PIN (a game with private lobbies, seated)
            pin = lobby is { IsPrivate: true, Pin: { } pin } ? new { label = T("overlay.lobby.pin"), text = LobbyPin.Spaced(pin), caption = T("overlay.lobby.pin_caption") } : null,
            joinPin = InviteRules.PinShown(lobby, seated, game) ? new
            {
                label = T("overlay.lobby.join_pin"),
                title = T("overlay.lobby.join_pin_title"),
                body = T("overlay.lobby.join_pin_body"),
                yes = T("overlay.lobby.join_pin_yes"),
                no = T("common.cancel"),
                erase = T("keyboard.backspace"),
            } : null,
            players,
            settings = leader ? new
            {
                header = T("overlay.lobby.settings"),
                nameLabel = T("overlay.lobby.name"),
                name = lobby.Name ?? "",
                rename = T("overlay.lobby.rename"),
                invitedOnly = new { label = T("overlay.lobby.invited_only"), caption = T("overlay.lobby.invited_only_caption"), on = InvitedOnly(lobby) },
            } : null,
            leave = lobby.InLobby ? new
            {
                label = T("overlay.lobby.leave"),
                title = T("overlay.lobby.leave_title"),
                body = T(leader ? "overlay.lobby.leave_body_leader" : lobby.IsPrivate ? "overlay.lobby.leave_body_private" : "overlay.lobby.leave_body"),
                yes = T("overlay.lobby.leave_yes"),
                no = T("common.cancel"),
            } : null,
            player = new
            {
                kick = T("overlay.lobby.kick"),
                kickCaption = T("overlay.lobby.kick_caption"),
                kickYes = T("overlay.lobby.kick_yes"),
                no = T("common.cancel"),
            },
        };
    }

    private static object Player(LobbyPlayer p, bool leader)
    {
        var relation = p.IsYou ? "" : p.FriendState switch
        {
            LobbyFriendState.Friend => T("overlay.lobby.friend"),
            LobbyFriendState.RequestSent => T("overlay.lobby.sent"),
            LobbyFriendState.WantsToBeFriend => T("overlay.lobby.wants"),
            _ => "",
        };
        var canFriend = !p.IsYou && p.FriendState is LobbyFriendState.None or LobbyFriendState.WantsToBeFriend;
        return new
        {
            name = p.Gamertag,
            initials = AvatarArt.InitialsOf(p.Gamertag),
            disc = AvatarArt.DiscText(p.Gamertag),
            you = p.IsYou,
            relation,
            relationTone = p.FriendState switch { LobbyFriendState.Friend => "good", LobbyFriendState.WantsToBeFriend => "accent", _ => "" },
            canFriend,
            friendLabel = canFriend ? T(p.FriendState == LobbyFriendState.WantsToBeFriend ? "overlay.lobby.accept" : "overlay.lobby.add") : "",
            canKick = leader && !p.IsYou,
            kickTitle = F("overlay.lobby.kick_title", ("name", p.Gamertag)),
            kickBody = F("overlay.lobby.kick_body", ("name", p.Gamertag)),
            xuid = p.Xuid, // the roster's (CR-S176): the game's PLAYER DETAILS names the player by it; null when the server did not say
        };
    }

    private static object FriendsView(ILauncher l, LobbyView lobby, bool online)
    {
        var friends = l.Friends;
        var signedIn = online && l.Profile.SignedIn;
        var invites = l.Invites;
        var game = l.SessionGame;
        var seated = l.Session.Seated;
        var canInvite = InviteRules.CanInvite(lobby, game); // in the overlay only: an FM5 private lobby, an FH2 lobby of any kind
        var now = DateTimeOffset.UtcNow;
        var sections = new List<object>();
        if (signedIn && friends.Loaded)
        {
            // the invites to the player, pinned at the top while valid; only one into the game being played can be accepted here
            var pinned = invites.Pinned(now);
            if (pinned.Count > 0)
            {
                sections.Add(new
                {
                    key = "invites",
                    title = F("friends.section.invites", ("n", N(pinned.Count))),
                    rows = pinned.Select(p => InviteRow(l, p.Invite, p.Acceptable && InviteRules.Acceptable(p.Invite, seated, game))).ToList<object>(),
                });
            }
            if (lobby is { IsPrivate: true, IsLeader: true } && invites.Requests.Count > 0)
            {
                sections.Add(new
                {
                    key = "joins",
                    title = F("friends.section.join_requests", ("n", N(Math.Min(invites.Requests.Count, InvitesView.MaxRequests)))),
                    rows = invites.Requests.Take(InvitesView.MaxRequests).Select(r => new
                    {
                        kind = "join", id = r.Id, name = r.From, initials = AvatarArt.InitialsOf(r.From), disc = AvatarArt.DiscText(r.From),
                        note = T("friends.join_request.note"), accept = T("friends.allow"), decline = T("friends.decline"),
                    }).ToList<object>(),
                });
            }
            if (friends.Incoming.Count > 0)
            {
                sections.Add(new
                {
                    key = "requests",
                    title = F("friends.section.requests", ("n", N(friends.Incoming.Count))),
                    rows = friends.Incoming.Select(r => new
                    {
                        kind = "request", id = r.Name, name = r.Name, initials = AvatarArt.InitialsOf(r.Name), disc = AvatarArt.DiscText(r.Name),
                        note = T("friends.wants"), accept = T("friends.accept"), decline = T("friends.decline"),
                    }).ToList<object>(),
                });
            }
            if (friends.Friends.Count > 0)
            {
                sections.Add(new
                {
                    key = "friends",
                    title = F("friends.section.friends", ("n", N(friends.OnlineCount))),
                    rows = friends.Friends.OrderBy(f => f.State).ThenBy(f => f.Name, StringComparer.CurrentCultureIgnoreCase).Select(f =>
                    {
                        var pill = InviteRules.RowState(f, lobby, invites, now, game);
                        var join = InviteRules.JoinAction(f, seated, game); // no button where the join would fail
                        return new
                        {
                            kind = "friend", id = f.Name, name = f.Name, initials = AvatarArt.InitialsOf(f.Name), disc = AvatarArt.DiscText(f.Name),
                            presence = f.State switch { FriendState.Playing => "playing", FriendState.Online => "online", _ => "offline" },
                            state = FriendPresence.Text(f),
                            join = join switch
                            {
                                FriendJoinAction.Join => new { label = T("friends.join"), action = "join" },
                                FriendJoinAction.AskToJoin => new { label = T("friends.ask_join"), action = "ask" },
                                _ => null,
                            },
                            pill = new { text = PillText(pill), state = PillState(pill) },
                            showPill = canInvite,
                            canInvite,
                            removeBody = F("friends.remove.body", ("name", f.Name)),
                            xuid = f.Xuid, // for the game being played (CR-S176): its PLAYER DETAILS names the friend by it; null unknown
                        };
                    }).ToList<object>(),
                });
            }
            if (friends.Outgoing.Count > 0)
            {
                sections.Add(new
                {
                    key = "sent",
                    title = F("friends.section.sent", ("n", N(friends.Outgoing.Count))),
                    rows = friends.Outgoing.Select(r => new
                    {
                        kind = "sent", id = r.Name, name = r.Name, initials = AvatarArt.InitialsOf(r.Name), disc = AvatarArt.DiscText(r.Name),
                        note = T("friends.sent"), decline = T("friends.cancel"),
                    }).ToList<object>(),
                });
            }
        }
        var note = !signedIn ? Strings.SignInToAddFriends
            : friends.Note ?? (!friends.Loaded ? Strings.LoadingFriends : Strings.FriendsAreYours);
        var tone = !signedIn ? "muted" : friends.Note is not null ? friends.NoteIsError ? "bad" : "good" : "muted";
        var empty = signedIn && friends.Loaded && friends.Friends.Count == 0 && friends.Incoming.Count == 0 && friends.Outgoing.Count == 0 && invites.Requests.Count == 0
            && invites.Pinned(now).Count == 0;
        return new
        {
            title = T("friends.title"),
            subtitle = signedIn && friends.Loaded && friends.Friends.Count > 0
                ? F("friends.summary", ("online", N(friends.OnlineCount)), ("total", N(friends.Friends.Count)))
                : "",
            locked = online ? null : new { title = T("friends.locked.title"), text = T("friends.locked.text") },
            signedIn,
            loading = signedIn && !friends.Loaded,
            empty = empty ? T("friends.empty") : "",
            add = new { placeholder = T("friends.add_hint"), label = T("friends.add"), title = T("friends.add_title") },
            card = new
            {
                join = T("friends.card.join"),
                askJoin = T("friends.card.ask_join"),
                invite = T("friends.card.invite"),
                remove = T("friends.remove"),
                removeTitle = T("friends.remove.title"),
                removeYes = T("friends.remove.yes"),
                close = T("common.close"),
                no = T("common.cancel"),
                // the gamercard column's friend row (the lobby player pane's texts): a player who is not a friend yet
                add = T("overlay.lobby.add"),
                acceptRequest = T("overlay.lobby.accept"),
                sent = T("overlay.lobby.sent"),
            },
            note,
            noteTone = tone,
            invite = new
            {
                title = T("friends.invite_mode.title"),
                subtitle = canInvite ? T("friends.invite_mode.subtitle") : InviteRules.InviteShown(lobby, game) ? T("friends.why.not_leader") : T("friends.why.no_lobby"),
                warns = !canInvite,
                empty = T("friends.invite_mode.empty"),
                search = T("friends.invite_mode.search"),     // the Invite column's search field (filters by gamertag)
                noMatch = T("friends.invite_mode.no_match"),
            },
            sections,
        };
    }

    /// <summary>Signed in and 18+ confirmed: a report may be sent (Settings › Online › Report Abuse's own rule).</summary>
    private static bool ReportAllowed(ILauncher l) => l is { OnlineEnabled: true, Profile: { SignedIn: true, Consent: true } };

    /// <summary>
    /// The gamercard column's Report (the lobby player pane's row, Settings › Report Abuse's reasons): null off a server. Enabled
    /// when a report may be sent now; else <c>why</c> says why (not registered, or one is already waiting for review).
    /// </summary>
    private static object? ReportView(ILauncher l, bool online)
    {
        if (!online || l.Report is not { } r)
        {
            return null;
        }
        var allowed = ReportAllowed(l);
        var why = !allowed ? T("settings.report.gate")
            : r.Open is { } open ? F("settings.report.waiting", ("name", open.Reported), ("reason", r.Reasons.FirstOrDefault(x => x.Code == open.Reason)?.Label ?? open.Reason))
            : r.Loaded != true ? (r.Busy || r.Loaded is null ? Strings.ReportChecking : Strings.ReportCantCheck)
            : "";
        return new
        {
            label = T("overlay.lobby.report"),
            caption = T("overlay.lobby.report_caption"),
            title = T("settings.report.title"),
            what = T("settings.report.what"),
            send = T("settings.report.send"),
            no = T("common.cancel"),
            enabled = why.Length == 0 && !r.Busy && r.Reasons.Count > 0,
            why,
            reasons = r.Reasons.Select(x => new { code = x.Code, label = x.Label }).ToList(),
        };
    }

    /// <summary>
    /// A pinned invite (kind <c>invite</c>): "{name} invites you to play · Free Roam" with Accept when it can be taken here (the game being
    /// played, seated), else "{name} is inviting you to play {game} · Free Roam" and nothing to press.
    /// </summary>
    private static object InviteRow(ILauncher l, Invite invite, bool acceptable) => new
    {
        kind = "invite",
        id = invite.Id,
        name = invite.From,
        initials = AvatarArt.InitialsOf(invite.From),
        disc = AvatarArt.DiscText(invite.From),
        note = (acceptable ? T("friends.invite.note_here") : F("friends.invite.note", ("game", GameLabels.Name(invite.Game, l.Games)))) + " · " + Notices.ActivityText(invite.Activity),
        accept = acceptable ? T("friends.accept") : "",
    };
    private static string PillText(InviteRowState state) => T(state switch
    {
        InviteRowState.Available => "friends.pill.invite",
        InviteRowState.Sending => "friends.pill.sending",
        InviteRowState.Invited => "friends.pill.invited",
        InviteRowState.InLobby => "friends.pill.in_lobby",
        InviteRowState.Offline => "friends.pill.offline",
        InviteRowState.CantJoin => "friends.pill.cant_join",
        _ => "friends.pill.no_lobby",
    });

    private static string PillState(InviteRowState state) => state switch
    {
        InviteRowState.Available => "available",
        InviteRowState.Sending => "sending",
        InviteRowState.Invited => "invited",
        InviteRowState.InLobby => "inLobby",
        InviteRowState.Offline => "offline",
        InviteRowState.CantJoin => "cantJoin",
        _ => "noLobby",
    };

    // ---- the routes (LocalApi) ------------------------------------------------------------

    /// <summary>GET /local/v1/overlay/view[?wait=S&amp;seq=N]: now, or when the view is no longer N (at most S seconds later).</summary>
    internal async Task<LocalResponse> ViewAsync(IReadOnlyDictionary<string, string> query, CancellationToken cancel)
    {
        var wait = TimeSpan.Zero;
        if (query.TryGetValue("wait", out var rawWait))
        {
            if (!int.TryParse(rawWait, NumberStyles.None, CultureInfo.InvariantCulture, out var seconds))
            {
                return Invalid("wait: seconds");
            }
            wait = TimeSpan.FromSeconds(Math.Min(seconds, MaxWait.TotalSeconds));
        }
        long? known = null;
        if (query.TryGetValue("seq", out var rawSeq))
        {
            if (!long.TryParse(rawSeq, NumberStyles.None, CultureInfo.InvariantCulture, out var seq))
            {
                return Invalid("seq: a number");
            }
            known = seq;
        }
        Task changed;
        TimeSpan until;
        lock (_gate)
        {
            _seenAt = _clock.GetTimestamp();
            if (_launcher is null)
            {
                return new LocalResponse(503, JsonSerializer.Serialize(new { state = "unavailable", message = "the launcher is starting" }));
            }
            RefreshLocked();
            if (wait == TimeSpan.Zero || known != _seq)
            {
                return new LocalResponse(200, AnswerLocked());
            }
            changed = _changed.Task;
            // the clock on the page changes at the next minute: the answer comes then at the latest
            var local = _clock.GetLocalNow();
            var minute = TimeSpan.FromSeconds(60 - local.Second) - TimeSpan.FromMilliseconds(local.Millisecond) + TimeSpan.FromMilliseconds(50);
            until = minute < wait ? minute : wait;
            _waiting++;
        }
        try
        {
            await changed.WaitAsync(until, _clock, cancel).ConfigureAwait(false);
        }
        catch (TimeoutException)
        {
            // nothing changed (or only the clock): the state again
        }
        finally
        {
            lock (_gate)
            {
                _waiting--;
                _seenAt = _clock.GetTimestamp();
            }
        }
        lock (_gate)
        {
            RefreshLocked();
            return new LocalResponse(200, AnswerLocked());
        }
    }

    /// <summary>
    /// POST /local/v1/overlay/action with <c>{"action": "...", "args": {...}}</c> (LAUNCHER_API.md "In-game overlay"): 200
    /// <c>{"ok":true}</c> when the launcher did it (its notice toast says how it went), 202 when it is still at it after
    /// <see cref="ActionWait"/>; 409 when it cannot be done now (the message says why, in the player's language); 404 when
    /// what it names is not there (any more); 400 when it is not an action.
    /// </summary>
    internal async Task<LocalResponse> ActionAsync(ReadOnlyMemory<byte> body, CancellationToken cancel)
    {
        if (Json.Parse(body.Span) is not { } parsed)
        {
            return Invalid("not JSON");
        }
        JsonElement? root = parsed;
        var action = root.At("action").Str();
        var args = root.At("args");
        if (args is { } a && a.ValueKind != JsonValueKind.Object)
        {
            return Invalid("args: an object");
        }
        string Arg(string key) => LocalApi.Text(args.At(key).Str() ?? "").Trim();
        ILauncher l;
        lock (_gate)
        {
            _seenAt = _clock.GetTimestamp();
            if (_launcher is null)
            {
                return new LocalResponse(503, JsonSerializer.Serialize(new { state = "unavailable", message = "the launcher is starting" }));
            }
            l = _launcher;
        }
        var lobby = l.Lobby;
        var seated = l.Session.Seated;
        switch (action)
        {
            case "show":
            {
                var pane = Arg("pane");
                if (pane.Length > 0 && !Panes.Contains(pane))
                {
                    return Invalid("pane: " + string.Join(", ", Panes) + " or \"\"");
                }
                lock (_gate)
                {
                    _pane = pane;
                    RefreshLocked();
                }
                return Ok();
            }
            case "renameLobby":
            {
                if (!lobby.IsLeader)
                {
                    return Refused(T("core.notice.lobby_not_leader"));
                }
                var name = Arg("name");
                if (name.Length == 0 || name.Length > MaxLobbyName)
                {
                    return Invalid("name: 1 to 32 characters");
                }
                if (name == lobby.Name)
                {
                    return Ok();
                }
                return await RunAsync("renameLobby", () => l.SetLobbyAsync(name, null), cancel).ConfigureAwait(false);
            }
            case "setInvitedOnly":
            {
                if (!lobby.IsLeader || lobby.LobbyId is not { } id)
                {
                    return Refused(T("core.notice.lobby_not_leader"));
                }
                if (args.At("on").Bool() is not { } on)
                {
                    return Invalid("on: true or false");
                }
                lock (_gate)
                {
                    _invitedOnly[id] = on;
                    RefreshLocked();
                }
                return await RunAsync("setInvitedOnly", () => l.SetLobbyAsync(null, on), cancel).ConfigureAwait(false);
            }
            case "joinPin":
            {
                // one PIN at a time (busy): its answer is a notice, as a friend's Join
                var pin = Arg("pin");
                if (!LobbyPin.Valid(pin))
                {
                    return Invalid("pin: 6 digits");
                }
                if (!InviteRules.PinShown(lobby, seated, l.SessionGame))
                {
                    var notice = Notices.Lobby(!seated ? "load_game" : lobby.IsPrivate ? "pin_in_private" : "pin_not_served");
                    Notify(notice);
                    return Refused(notice.Body);
                }
                return await RunAsync("joinPin", () => l.JoinByPinAsync(pin), cancel).ConfigureAwait(false);
            }
            case "leaveLobby":
                if (!lobby.InLobby)
                {
                    return Gone("not in a lobby");
                }
                return await RunAsync("leaveLobby", l.LeaveLobbyAsync, cancel).ConfigureAwait(false);
            case "kick":
            {
                var name = Arg("name");
                if (!lobby.IsLeader)
                {
                    return Refused(T("core.notice.lobby_not_leader"));
                }
                if (lobby.Players.FirstOrDefault(p => string.Equals(p.Gamertag, name, StringComparison.OrdinalIgnoreCase)) is not { IsYou: false } player)
                {
                    return Gone("no such player in the lobby");
                }
                return await RunAsync("kick:" + player.Gamertag, () => l.KickAsync(player.Gamertag), cancel).ConfigureAwait(false);
            }
            case "befriend":
            {
                var name = Arg("name");
                if (lobby.Players.FirstOrDefault(p => string.Equals(p.Gamertag, name, StringComparison.OrdinalIgnoreCase)) is not { IsYou: false } player)
                {
                    return Gone("no such player in the lobby");
                }
                if (l.Friends.Busy)
                {
                    return Refused(Strings.LoadingFriends);
                }
                return player.FriendState switch
                {
                    LobbyFriendState.WantsToBeFriend => await RunAsync("befriend:" + player.Gamertag, () => l.AcceptFriendAsync(player.Gamertag), cancel).ConfigureAwait(false),
                    LobbyFriendState.None => await RunAsync("befriend:" + player.Gamertag, () => l.AddFriendAsync(player.Gamertag), cancel).ConfigureAwait(false),
                    _ => Refused(T(player.FriendState == LobbyFriendState.Friend ? "overlay.lobby.friend" : "overlay.lobby.sent")),
                };
            }
            case "removeFriend":
            {
                if (Friend(l, Arg("name")) is not { } friend)
                {
                    return Gone("no such friend");
                }
                if (l.Friends.Busy)
                {
                    return Refused(Strings.LoadingFriends);
                }
                return await RunAsync("removeFriend:" + friend.Name, () => l.RemoveFriendAsync(friend.Name, FriendRemoval.Unfriend), cancel).ConfigureAwait(false);
            }
            case "addFriend":
            {
                var name = Arg("name");
                if (!l.OnlineEnabled || !l.Profile.SignedIn)
                {
                    return Refused(Strings.SignInToAddFriends);
                }
                if (!Gamertag.Known(name))
                {
                    return Refused(Strings.GamertagRule);
                }
                return await RunAsync("addFriend", () => l.AddFriendAsync(name), cancel).ConfigureAwait(false);
            }
            case "acceptFriend":
            case "declineFriend":
            case "cancelRequest":
            {
                var name = Arg("name");
                var list = action == "cancelRequest" ? l.Friends.Outgoing : l.Friends.Incoming;
                if (list.FirstOrDefault(r => string.Equals(r.Name, name, StringComparison.OrdinalIgnoreCase)) is not { } request)
                {
                    return Gone("no such friend request");
                }
                if (l.Friends.Busy)
                {
                    return Refused(Strings.LoadingFriends);
                }
                return await RunAsync(action + ":" + request.Name, action switch
                {
                    "acceptFriend" => () => l.AcceptFriendAsync(request.Name),
                    "declineFriend" => () => l.RemoveFriendAsync(request.Name, FriendRemoval.Reject),
                    _ => () => l.RemoveFriendAsync(request.Name, FriendRemoval.Cancel),
                }, cancel).ConfigureAwait(false);
            }
            case "joinFriend":
            {
                if (Friend(l, Arg("name")) is not { } friend)
                {
                    return Gone("no such friend");
                }
                switch (InviteRules.JoinAction(friend, seated, l.SessionGame))
                {
                    case FriendJoinAction.Join:
                        return await RunAsync("joinFriend:" + friend.Name, () => l.JoinAsync(friend.Name), cancel).ConfigureAwait(false);
                    case FriendJoinAction.AskToJoin:
                        return await RunAsync("joinFriend:" + friend.Name, () => l.AskToJoinAsync(friend.Name), cancel).ConfigureAwait(false);
                    default:
                        var notice = seated ? Notices.Lobby("not_joinable") : new Toast(T("core.notice.lobby"), T("core.notice.load_game"), ToastKind.Warning) { Always = true };
                        Notify(notice);
                        return Refused(notice.Body.Length > 0 ? notice.Body : notice.Title);
                }
            }
            case "invite":
            {
                if (Friend(l, Arg("name")) is not { } friend)
                {
                    return Gone("no such friend");
                }
                switch (InviteRules.RowState(friend, lobby, l.Invites, DateTimeOffset.UtcNow, l.SessionGame))
                {
                    case InviteRowState.Available:
                        return await RunAsync("invite:" + friend.Name, () => l.SendInviteAsync(friend.Name), cancel).ConfigureAwait(false);
                    case InviteRowState.NoLobby:
                    {
                        var why = T(InviteRules.InviteShown(lobby, l.SessionGame) ? "friends.why.not_leader" : "friends.why.no_lobby");
                        Notify(new Toast(T("friends.title"), why, ToastKind.Warning) { Always = true });
                        return Refused(why);
                    }
                    case InviteRowState.CantJoin:
                    {
                        var why = T(friend.Excluded == FriendExclusion.WhoCanJoin ? "friends.why.who_can_join" : "friends.why.cannot_join");
                        Notify(new Toast(T("friends.title"), why, ToastKind.Warning) { Always = true });
                        return Refused(why);
                    }
                    case var other:
                        return Refused(PillText(other)); // the row says it already (Invited, In lobby, Offline, …)
                }
            }
            case "acceptInvite":
            {
                // only an invite into the game being played, while seated (the others are only said: owner, 2026-11-24)
                var id = Arg("id");
                if (l.Invites.Incoming.FirstOrDefault(i => i.Id == id) is not { } invite || invite.Until <= DateTimeOffset.UtcNow)
                {
                    return Gone("no such invite to accept here");
                }
                if (!InviteRules.Acceptable(invite, seated, l.SessionGame))
                {
                    return Refused(Notices.InviteElsewhereText(invite.From, GameLabels.Name(invite.Game, l.Games)));
                }
                return await RunAsync("acceptInvite:" + invite.Id, () => l.AcceptInviteAsync(invite.Id), cancel).ConfigureAwait(false);
            }
            case "allowJoin":
            case "declineJoin":
            {
                var id = Arg("id");
                if (l.Invites.Requests.FirstOrDefault(r => r.Id == id) is not { } request)
                {
                    return Gone("no such join request");
                }
                return await RunAsync(action + ":" + request.Id, action == "allowJoin" ? () => l.AllowJoinAsync(request.Id) : () => l.DeclineJoinAsync(request.Id), cancel)
                    .ConfigureAwait(false);
            }
            case "report":
            {
                // the gamercard column's Report (the DLL asks first: the reason, then Send Report); one report waits at a time
                var name = Arg("name");
                var reason = Arg("reason");
                if (!l.OnlineEnabled || !ReportAllowed(l))
                {
                    return Refused(T("settings.report.gate"));
                }
                if (!Gamertag.Known(name) || string.Equals(name, l.Profile.Name, StringComparison.OrdinalIgnoreCase))
                {
                    return Invalid("name: another player's gamertag");
                }
                if (l.Report.Reasons.All(r => r.Code != reason))
                {
                    return Invalid("reason: one of the view's report.reasons");
                }
                if (l.Report.Open is not null)
                {
                    return Refused(T("settings.report.one"));
                }
                return await RunAsync("report", () => l.SendReportAsync(name, reason, null), cancel).ConfigureAwait(false);
            }
            case "quitGame":
                if (l.RunningGame is null && !l.Session.GameRunning)
                {
                    return Gone("no game runs");
                }
                // the launcher's own way to end a game it does not hold an overlay over: its windows are asked to close (the game
                // saves and ends as from its menu; the hook gives the seat back), and it is ended only if it is still there after
                // a few seconds. The game ends with this request in flight: the answer may never reach it.
                return await RunAsync("quitGame", async () =>
                {
                    if (!await l.CloseGameAsync().ConfigureAwait(false))
                    {
                        Notify(new Toast(T("quitgame.failed"), "", ToastKind.Error) { Always = true });
                    }
                }, cancel).ConfigureAwait(false);
            default:
                return Invalid("action: show, renameLobby, setInvitedOnly, joinPin, leaveLobby, kick, befriend, "
                    + "addFriend, acceptFriend, declineFriend, cancelRequest, removeFriend, joinFriend, invite, acceptInvite, allowJoin, declineJoin, report or quitGame");
        }
    }

    private static Friend? Friend(ILauncher l, string name) =>
        l.Friends.Friends.FirstOrDefault(f => string.Equals(f.Name, name, StringComparison.OrdinalIgnoreCase));

    private void Notify(Toast toast)
    {
        Action<Toast>? notify;
        lock (_gate)
        {
            notify = _notify;
        }
        notify?.Invoke(toast);
    }

    /// <summary>
    /// Runs one of the launcher's actions (marked busy meanwhile: the DLL greys its button); its answer once it is done, or 202
    /// after <see cref="ActionWait"/>. The same action twice at once: the second is refused.
    /// </summary>
    private async Task<LocalResponse> RunAsync(string name, Func<Task> work, CancellationToken cancel)
    {
        lock (_gate)
        {
            if (!_busy.Add(name))
            {
                return Refused("busy");
            }
            RefreshLocked();
        }
        var task = Task.Run(work, CancellationToken.None);
        _ = task.ContinueWith(_ =>
        {
            lock (_gate)
            {
                _busy.Remove(name);
                RefreshLocked();
            }
        }, CancellationToken.None, TaskContinuationOptions.ExecuteSynchronously, TaskScheduler.Default);
        try
        {
            await task.WaitAsync(ActionWait, cancel).ConfigureAwait(false);
            return Ok();
        }
        catch (TimeoutException)
        {
            return new LocalResponse(202, """{"state":"pending"}""");
        }
        catch (Exception e) when (e is not OperationCanceledException and not OutOfMemoryException)
        {
            return new LocalResponse(500, JsonSerializer.Serialize(new { state = "error", message = e.Message }));
        }
    }

    private static LocalResponse Ok() => new(200, """{"ok":true}""");

    private static LocalResponse Refused(string message) => new(409, JsonSerializer.Serialize(new { state = "refused", message }, Wire));

    private static LocalResponse Gone(string message) => new(404, JsonSerializer.Serialize(new { state = "gone", message }));

    private static LocalResponse Invalid(string message) => new(400, JsonSerializer.Serialize(new { state = "invalid", message }));
}
