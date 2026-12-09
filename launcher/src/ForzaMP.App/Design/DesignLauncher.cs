// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-or-later; see LICENSE.
using ForzaMP.Core;
using ForzaMP.Core.Targets;
using ForzaMP.Core.Targets.Azimuth;
using CoreStrings = ForzaMP.Core.Strings;

namespace ForzaMP.App.Design;

/// <summary>
/// A launcher that only pretends (<c>--demo</c>, and the screenshot harness): a server with 12 of
/// 32 seats taken, a signed-in player with friends and requests, a found game, an update to
/// download. Nothing touches the network, the disk or the game. Every action answers after a
/// short delay, as the real one would.
/// </summary>
public sealed partial class DesignLauncher : ILauncher
{
    private static readonly string[] Visitors = ["Luna", "Mateus", "Rin", "Sofia", "Kai"];

    private readonly Lock _gate = new();
    private readonly CancellationTokenSource _lifetime = new();
    private CancellationTokenSource? _play;
    private int _visitor;

    public event EventHandler? Changed;

    public event EventHandler<Toast>? Toasted;

    public string Version => "1.4.0";

    /// <summary>
    /// The demo's starting point: <c>--demo</c> = online and set up; <c>--demo-offline</c> = set up,
    /// no server (online features locked); <c>--demo-fresh</c> = a first start (no profile, no
    /// game, no server: the welcome flow).
    /// </summary>
    public DesignLauncher(DemoStart start = DemoStart.Online)
    {
        Start = start;
        ServerAdmin = new DesignServerAdmin(() => Changed?.Invoke(this, EventArgs.Empty));
        GameOverlay.Attach(this, toast => Toasted?.Invoke(this, toast));
        if (start == DemoStart.Offline)
        {
            Settings = Settings with { Server = "", Pin = "", AdultConsent = false };
            SavedServers = [new SavedServer(DemoServer, "Alex", true)]; // disconnected: the PIN is kept for that server
        }
        else if (start == DemoStart.Fresh)
        {
            // A bare machine: no name, no game (the pinned runtime not installed), no server.
            Settings = new LauncherSettings { Server = "", Ui = new UiSettings { SetupDone = false } };
            Game = Game with { Install = null, Check = null, Integration = null };
            Games = [];
            Runtime = Runtime with { State = RuntimeState.NotInstalled, InstalledVersion = null, Folder = @"C:\Users\Alex\AppData\Local\ForzaMP\azimuth" };
            GameSetup = GameSetupView.None;
        }
        Sync();
    }

    private const string DemoServer = "https://play.example.net";
    private const string DemoPin = "482913";

    /// <summary>A problem a <c>--state</c> put there: it stays whatever the settings say.</summary>
    private string? _pretended;
    private bool _noPolicy;

    /// <summary>
    /// What the real launcher derives from its settings, in short: with no server the launcher is
    /// offline (no profile on any server, no friends, the server never asked, PLAY asks only for
    /// the game); with one, the consent, the gamertag and its PIN come first.
    /// </summary>
    private void Sync()
    {
        var s = Settings;
        var online = !string.IsNullOrWhiteSpace(s.Server);
        var named = ForzaMP.Core.Gamertag.Valid(s.Name);
        var signedIn = online && named && s.Pin.Length == 6;
        if (!online)
        {
            Server = new ServerView(ServerState.NotAsked, null, 0, 0, 0, null);
            Friends = new FriendsView(false, [], [], [], null, false, false);
            Profile = new ProfileView(s.Name, "", named, false, Profile.Register == RegisterState.Failed ? RegisterState.Failed : RegisterState.Idle,
                named ? CoreStrings.LocalNameOnly : CoreStrings.PickLocalName, false);
        }
        else
        {
            if (Server.State == ServerState.NotAsked)
            {
                Server = new ServerView(ServerState.Online, "ForzaMP", 32, 12, 0, null);
            }
            if (Profile.Register is not (RegisterState.Working or RegisterState.Taken or RegisterState.Deleted) || signedIn)
            {
                Profile = new ProfileView(s.Name, s.Pin, named, signedIn, RegisterState.Idle, signedIn ? CoreStrings.KeepYourPin : CoreStrings.RegisterToPlay, false);
            }
            if (!signedIn || !s.AdultConsent)
            {
                // friends are the server's, and it gives none before the consent
                Friends = new FriendsView(false, [], [], [], null, false, false);
            }
            else if (!Friends.Loaded)
            {
                Friends = DemoFriends;
            }
        }
        var problem = _pretended
            ?? (online ? !named ? CoreStrings.PickGamertag : !signedIn ? CoreStrings.NeedPin : !s.AdultConsent ? CoreStrings.NoConsent : null : null)
            ?? (Game.Install is null ? CoreStrings.SetGameFolder("the one with azimuth.exe") : null)
            ?? (Runtime.State == RuntimeState.UpdateAvailable ? CoreStrings.RuntimeUpdateNeeded(DemoRuntime.Name, DemoRuntime.Version) : Runtime.Busy ? CoreStrings.RuntimeBusy(DemoRuntime.Name) : null)
            ?? GameSetup.State switch
            {
                GameSetupState.Running => CoreStrings.SetupRunning,
                GameSetupState.NeedsSetup or GameSetupState.Failed => GameSetup.Message ?? CoreStrings.SetupNotSetUp,
                _ => null,
            }
            ?? Game.Integration?.Problem;
        // as the real one: what blocks PLAY is never something the checklist does not show
        PlayProblem = problem ?? PlayChecklist.Build(Facts(null)).Blocking.FirstOrDefault()?.Status;
        if (!Session.Busy)
        {
            Session = problem is null
                ? new SessionView(SessionState.Idle, null, 0, false, false, online ? CoreStrings.Ready : CoreStrings.ReadyOffline, "plain")
                : new SessionView(SessionState.Idle, null, 0, false, false, problem.ToUpperInvariant(), "warn");
        }
    }

    public DemoStart Start { get; }

    /// <summary>The managed servers: one on this PC, one on a VM (Design/DesignServerAdmin.cs).</summary>
    public ForzaMP.Core.Servers.IServerAdmin ServerAdmin { get; }

    public LauncherSettings Settings { get; private set; } = new()
    {
        Server = "https://play.example.net",
        Name = "Alex",
        Pin = "482913",
        Game = @"C:\Games\Azimuth",
        AdultConsent = true,
        Ui = new UiSettings { SetupDone = true },
    };

    public ServerView Server { get; private set; } = new(ServerState.Online, "ForzaMP", 32, 12, 0, null);

    public ProfileView Profile { get; private set; } = new("Alex", "482913", true, true, RegisterState.Idle, null, false);

    public SessionView Session { get; private set; } = new(SessionState.Idle, null, 0, false, false, CoreStrings.Ready, "plain");

    public FriendsView Friends { get; private set; } = DemoFriends;

    private static readonly FriendsView DemoFriends = new(
        true,
        [
            // what each one is doing (CR-S173): FH2 free roam in an open lobby (Join), FH2 private (Ask to join), FH2 single player,
            // FM5 private (another game: no Join while FH2 runs), FM5 race in an open lobby (never a Join), online, offline
            new Friend("Luna", FriendState.Playing, new FriendLobby("demo-lobby-1", LobbyKind.Open, FriendJoinable.Open) { Activity = "freeroam", Game = "fh2" })
            {
                Playing = new FriendPlaying("fh2", PlayingModes.FreeRoam, null),
            },
            new Friend("Kai", FriendState.Playing, new FriendLobby("demo-private-2", LobbyKind.Private, FriendJoinable.Request) { Activity = "freeroam", Game = "fh2" })
            {
                Playing = new FriendPlaying("fh2", PlayingModes.Private, null),
            },
            new Friend("Mateus", FriendState.Playing) { Playing = new FriendPlaying("fh2", PlayingModes.Solo, null) },
            new Friend("Sofia", FriendState.Playing, new FriendLobby("demo-private-3", LobbyKind.Private, FriendJoinable.Request) { Activity = "race", Game = "fm5" })
            {
                Playing = new FriendPlaying("fm5", PlayingModes.Private, null),
            },
            new Friend("Bea", FriendState.Playing, new FriendLobby("demo-lobby-6", LobbyKind.Open, FriendJoinable.Open) { Activity = "race", Game = "fm5" })
            {
                Playing = new FriendPlaying("fm5", PlayingModes.Race, null),
            },
            new Friend("Rin", FriendState.Online) { Excluded = FriendExclusion.WhoCanJoin },
            new Friend("Jonas", FriendState.Offline), new Friend("Theo", FriendState.Offline),
        ],
        [new FriendRequest("Nico", DateTimeOffset.Now.AddMinutes(-12)), new FriendRequest("Yuki", DateTimeOffset.Now.AddHours(-3))],
        [new FriendRequest("Carol", DateTimeOffset.Now.AddDays(-1))],
        null, false, false);

    public GameView Game { get; private set; } = new(
        [new TargetInfo(AzimuthTarget.TargetId, "Azimuth", "the folder with azimuth.exe",
            TargetCapabilities.Friends | TargetCapabilities.FriendRooms | TargetCapabilities.Launch) { GameVersions = ["2.0.0"], GetPage = AzimuthTarget.OfficialPage }],
        new GameInstall(AzimuthTarget.TargetId, @"C:\Games\Azimuth", @"C:\Games\Azimuth\azimuth.exe", "1.0.4", "2.0.0", null),
        new TargetCheck(TargetStatus.Ready, null, null, null, null),
        DemoMod,
        false, false, null, false);

    /// <summary>The ForzaMP hook, installed: what a runtime that loads it reports.</summary>
    private static readonly IntegrationReport DemoMod = new(IntegrationState.Installed, CoreStrings.PatchState("mod_installed", "1.4.0"),
        [@"mods/forzamp: v1.4.0 (C:\Games\Azimuth\data\forzamp)", "azimuth.ini [launcher] game: set", "files: 7 of 7 are v1.4.0"]) { AsMod = true };

    /// <summary><c>--state install-fails</c>: INSTALL ends with the error of a launcher that has no package for its version.</summary>
    private bool _installFails;

    public ReportView Report { get; private set; } = new(
        true, null,
        [new ReportReason("cheating", "Cheating"), new ReportReason("abuse", "Abusive behaviour"), new ReportReason("name", "Offensive name"), new ReportReason("other", "Something else")],
        null, false, false);

    public UpdateView Update { get; private set; } = new(
        UpdateState.Available, "1.4.1",
        "• A new full-screen launcher made for controllers\n• Faster friends list after sleep on the Steam Deck\n• Smaller downloads: only what changed",
        0, null, "Version 1.4.1 is available");

    public int GitHubStars => 248;

    /// <summary>A real bridge nobody calls from a game: the harness asks through <c>RequestFromLauncher</c>.</summary>
    public ForzaMP.Core.Overlay.OverlayBridge OverlayBridge { get; } = new(TimeProvider.System);

    public ForzaMP.Core.Overlay.ToastBridge ToastBridge { get; } = new(TimeProvider.System);

    public ForzaMP.Core.Overlay.GameOverlay GameOverlay { get; } = new(TimeProvider.System);

    public string? PlayProblem { get; private set; }

    /// <summary>The play checklist of the pretend state, made by the real builder from the views as they are now.</summary>
    public PlayChecklist Checklist => PlayChecklist.Build(Facts(PlayProblem));

    private ChecklistFacts Facts(string? problem) => new(Settings, Server, Game, Runtime, GameSetup, Update, Version, problem);

    /// <summary>For screenshots and trying things (<c>--state</c>): another situation than the happy one.</summary>
    public void Pretend(string? state)
    {
        if (state is not null && state.Contains(',', StringComparison.Ordinal))
        {
            foreach (var one in state.Split(',', StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries))
            {
                Pretend(one); // several at once: --state named,need-dump
            }
            return;
        }
        var folder = @"C:\Games\Azimuth";
        var bare = new GameInstall(AzimuthTarget.TargetId, folder, folder + @"\azimuth.exe", DemoRuntime.Version, null, null);
        var ready = new TargetCheck(TargetStatus.Ready, null, null, null, null);
        var noMod = new IntegrationReport(IntegrationState.Missing, CoreStrings.PatchState("missing"), [@"mods/forzamp: not installed (C:\Games\Azimuth\data\forzamp)"]) { AsMod = true };
        switch (state)
        {
            case "crashed" or "crashed-solo" or "crashed-exit":
                PretendCrash(state);
                break;
            // ── the welcome flow's situations (with --demo-fresh) ──
            case "named":
                Change(() =>
                {
                    Settings = Settings with { Name = "Alex" };
                    Sync();
                });
                break;
            case "downloading":
                PretendRuntime(RuntimeState.Downloading);
                Change(Sync);
                break;
            case "download-failed":
                PretendRuntime(RuntimeState.Failed);
                break;
            // ── the game on its way to playable, after the welcome: home, Settings › Game, the card (--modal gamework) ──
            case "installing":
                PretendRuntime(RuntimeState.Installing, 0.8);
                Change(Sync);
                break;
            // a launcher update brought a newer runtime: PLAY is locked until it is in (--modal gameupdate: the flow itself)
            case "runtime-update":
                PretendRuntime(RuntimeState.UpdateAvailable);
                Change(Sync);
                break;
            // the runtime changed: the game is set up again from the copy it was built from (no file is asked for)
            case "setup-again":
                PretendGameSetup(GameSetupState.NeedsSetup, GameSetupReason.RuntimeChanged);
                break;
            case "install-fails":
                _installFails = true;
                Change(() =>
                {
                    Game = Game with { Integration = noMod };
                    Sync();
                });
                break;
            case "need-dump" or "setting-up" or "setup-failed":
                Change(() => (Game, Runtime) = (Game with { Install = bare, Check = ready, Integration = noMod }, Runtime with { State = RuntimeState.Installed, InstalledVersion = DemoRuntime.Version }));
                PretendGameSetup(state switch { "need-dump" => GameSetupState.NeedsSetup, "setting-up" => GameSetupState.Running, _ => GameSetupState.Failed });
                break;
            case "need-mod" or "game-ready":
                Change(() =>
                {
                    Game = Game with { Install = bare with { GameVersion = "2.0.0" }, Check = ready, Integration = state == "need-mod" ? noMod : DemoMod };
                    Runtime = Runtime with { State = RuntimeState.Installed, InstalledVersion = DemoRuntime.Version };
                    GameSetup = DemoSetupIdle;
                    Settings = Settings with { Game = folder };
                    Sync();
                });
                break;
            case "connected":
                // a server is chosen, no profile on it yet
                Change(() =>
                {
                    Settings = Settings with { AdultConsent = false, Server = DemoServer, Pin = "" };
                    Sync();
                });
                break;
            case "taken":
                Change(() =>
                {
                    Settings = Settings with { AdultConsent = false, Server = DemoServer, Name = "Luna", Pin = "" };
                    Sync();
                    Profile = new ProfileView("Luna", "", true, false, RegisterState.Taken, CoreStrings.NameIsRegistered, true);
                });
                break;
            case "signed-in":
                // registered on the server, the consent not given yet (it is asked for right after signing in)
                Change(() =>
                {
                    Settings = Settings with { AdultConsent = false, Server = DemoServer, Name = Settings.Name.Length > 0 ? Settings.Name : "Alex", Pin = DemoPin };
                    SavedServers = [new SavedServer(DemoServer, Settings.Name, true)];
                    Sync();
                });
                break;
            case "registered":
                Change(() =>
                {
                    Settings = Settings with { AdultConsent = true, Server = DemoServer, Name = Settings.Name.Length > 0 ? Settings.Name : "Alex", Pin = DemoPin };
                    SavedServers = [new SavedServer(DemoServer, Settings.Name, true)];
                    Sync();
                });
                break;
            case "blocked":
                Change(() =>
                {
                    PlayProblem = "Demo Runtime 0.9.0 is too old for online play: ForzaMP needs 1.0.0";
                    Game = Game with
                    {
                        Install = Game.Install! with { Version = "0.9.0" },
                        Check = new TargetCheck(TargetStatus.Unsupported, PlayProblem,
                            "Download the build below, extract it over your game folder (keep setup\\), then press PLAY again.",
                            new Uri("https://github.com/example/demo-runtime/releases"), "Get 1.0.0"),
                    };
                    _pretended = PlayProblem;
                });
                break;
            // ── the play checklist's situations (--page checklist) ──
            case "ready":
                Change(() => Update = new UpdateView(UpdateState.UpToDate, null, null, 0, null, CoreStrings.UpToDate));
                break;
            // the player's own runtime, one ForzaMP does not run on: ForzaMP's build goes beside it
            case "wrong-runtime":
                Change(() =>
                {
                    var problem = $"{DemoRuntime.Name} 0.9.0: ForzaMP needs {DemoRuntime.Version}";
                    Game = Game with
                    {
                        Install = Game.Install! with { Version = "0.9.0" },
                        Check = new TargetCheck(TargetStatus.Unsupported, problem, null, null, null) { Gate = TargetGate.Runtime },
                    };
                    Runtime = Runtime with { InstalledVersion = "0.9.0", Foreign = true };
                    Sync();
                });
                break;
            // a game set up from another version of the player's copy
            case "wrong-version":
                Change(() =>
                {
                    var problem = CoreStrings.TargetGameProblem("1.0.0", ["1.2.0"]);
                    Game = Game with
                    {
                        Install = Game.Install! with { GameVersion = "1.0.0" },
                        Check = new TargetCheck(TargetStatus.Unsupported, problem, null, null, null) { Gate = TargetGate.GameVersion },
                    };
                    GameSetup = DemoSetupIdle with { GameVersion = "1.0.0" };
                    Sync();
                });
                break;
            // ForzaMP's files changed in the mod folder, and an old winmm.dll beside azimuth.exe
            case "mod-broken":
                Change(() =>
                {
                    Game = Game with
                    {
                        Integration = new IntegrationReport(IntegrationState.Damaged, CoreStrings.PatchState("damaged"),
                            [@"mods/forzamp: v1.4.1 (C:\Games\Azimuth\data\forzamp)", "azimuth.ini [launcher] game: set", "plugin/forzamp.dll: another version, or changed", "files: 6 of 7 are v1.4.1"])
                        { AsMod = true, LeftoverPatch = true },
                    };
                    Sync();
                });
                break;
            // the player updated their copy elsewhere since it was set up
            case "copy-changed":
                Change(() =>
                {
                    GameSetup = DemoSetupIdle with { State = GameSetupState.NeedsSetup, Reason = GameSetupReason.CopyChanged, Message = CoreStrings.SetupCopyChanged };
                    Sync();
                });
                break;
            case "offline":
                Change(() => Server = new ServerView(ServerState.Offline, null, 0, 0, 0, CoreStrings.Unreachable));
                break;
            case "signedout":
                Change(() =>
                {
                    PlayProblem = CoreStrings.PickGamertag;
                    Settings = Settings with { Name = "", Pin = "" };
                    Profile = new ProfileView("", "", false, false, RegisterState.Idle, CoreStrings.RegisterToPlay, false);
                    Friends = new FriendsView(false, [], [], [], null, false, false);
                    Session = Session with { Status = CoreStrings.PickGamertag.ToUpperInvariant(), Tone = "warn" };
                });
                break;
            // INVITES.md: invites up, the player in a lobby (the quiet rule), leading a private one (every pill, join requests), a guest in one
            case "invites":
                PretendInvites();
                break;
            case "in-lobby":
                PretendLobby(DemoLobby.Official, always: true);
                break;
            // seated, in no lobby: the overlay's Lobby entry offers a private lobby to make and the open ones (with queued: greyed)
            case "no-lobby":
                PretendLobby(DemoLobby.None, always: true);
                break;
            case "private-lobby":
                PretendPrivateLobby(leader: true);
                break;
            case "private-guest":
                PretendPrivateLobby(leader: false);
                break;
            case "nofriends":
                Change(() => Friends = new FriendsView(true, [], [], [], null, false, false));
                break;
            case "uptodate":
                Change(() => Update = new UpdateView(UpdateState.UpToDate, null, null, 0, null, CoreStrings.UpToDate));
                break;
            case "update-ready":
                Change(() => Update = Update with { State = UpdateState.ReadyToInstall, Progress = 1, Status = "Version 1.4.1 is downloaded and ready to install" });
                break;
            // a server from before 1.4.0: no GET /privacy
            case "no-policy":
                _noPolicy = true;
                break;
            case "queued":
                Change(() =>
                {
                    Session = new SessionView(SessionState.Running, SeatPhase.Queued, 2, true, false, CoreStrings.Queued(2), "warn");
                    Server = Server with { Seated = 32, Queued = 2 };
                });
                break;
            case "seated":
                Change(() =>
                {
                    Session = new SessionView(SessionState.Running, SeatPhase.Seated, 0, true, false, CoreStrings.SeatedHaveFun, "good");
                    Server = Server with { Seated = 13 };
                });
                break;
        }
    }

    public Task StartAsync(CancellationToken cancel)
    {
        _ = VisitAsync(_lifetime.Token);
        _ = InviteLoopAsync(_lifetime.Token);
        return Task.CompletedTask;
    }

    private async Task VisitAsync(CancellationToken cancel)
    {
        try
        {
            await Task.Delay(TimeSpan.FromSeconds(14), cancel).ConfigureAwait(false);
            while (true)
            {
                var name = Visitors[_visitor++ % Visitors.Length];
                var playing = _visitor % 2 == 0;
                Toasted?.Invoke(this, new Toast(name, playing ? "is playing online now" : "is online", ToastKind.Friend));
                await Task.Delay(TimeSpan.FromSeconds(24), cancel).ConfigureAwait(false);
            }
        }
        catch (OperationCanceledException)
        {
            // closed
        }
    }

    private void Change(Action change)
    {
        lock (_gate)
        {
            change();
        }
        Changed?.Invoke(this, EventArgs.Empty);
    }

    private static Task Pause(int milliseconds = 500) => Task.Delay(milliseconds);

    public Task SaveSettingsAsync(LauncherSettings settings)
    {
        Change(() =>
        {
            var before = Settings;
            // as the real one: a PIN belongs to one name on one server, and the one kept for a server comes back with it
            if ((settings.Server != before.Server || !string.Equals(settings.Name, before.Name, StringComparison.OrdinalIgnoreCase)) && settings.Pin == before.Pin)
            {
                var kept = SavedServers.Any(p => p.Address == settings.Server && string.Equals(p.Name, settings.Name, StringComparison.OrdinalIgnoreCase));
                settings = settings with { Pin = kept ? DemoPin : "" };
            }
            if (settings.Server != before.Server)
            {
                Server = new ServerView(ServerState.NotAsked, null, 0, 0, 0, null);
                Friends = new FriendsView(false, [], [], [], null, false, false);
                Profile = Profile with { Register = RegisterState.Idle };
            }
            Settings = settings;
            Sync();
        });
        return Task.CompletedTask;
    }

    public Task SetConsentAsync(bool adult) => SaveSettingsAsync(Settings with { AdultConsent = adult });

    /// <summary>Any address answers as a ForzaMP server with 12 players in its 32 seats; one with "down", "other" or "old" in it shows that failure.</summary>
    /// <summary>Two invented servers, the first one official.</summary>
    public Task<IReadOnlyList<ForzaMP.Core.Net.ListedServer>?> ListServersAsync(CancellationToken cancel) =>
        Task.FromResult<IReadOnlyList<ForzaMP.Core.Net.ListedServer>?>(
        [
            new("Infinity", "https://forzamp.example.net", "b2ZmaWNpYWw=", true, "sa-east", ["fh2", "fm5", "fh3"], 12, 64, 0, "1.0.0"),
            new("Sunday Drivers", "https://drivers.example.org:8140", "c3VuZGF5", false, "eu-west", ["fh2"], 3, 16, 0, "1.0.0"),
        ]);

    public async Task<ServerProbe> ProbeServerAsync(string address)
    {
        var typed = (address ?? "").Trim();
        var url = typed.Length == 0 || typed.Contains("://", StringComparison.Ordinal) ? typed.TrimEnd('/') : "http://" + typed.TrimEnd('/');
        if (url.Length == 0)
        {
            return new ServerProbe(ServerProbeState.Invalid, url, null, 0, 0, 0, CoreStrings.ProbeInvalid);
        }
        await Pause(700).ConfigureAwait(false);
        return typed switch
        {
            _ when typed.Contains("down", StringComparison.OrdinalIgnoreCase) => new ServerProbe(ServerProbeState.Unreachable, url, null, 0, 0, 0, CoreStrings.ProbeUnreachable),
            _ when typed.Contains("other", StringComparison.OrdinalIgnoreCase) => new ServerProbe(ServerProbeState.NotForzaMP, url, null, 0, 0, 0, CoreStrings.ProbeNotForzaMP),

            _ => new ServerProbe(ServerProbeState.Ok, url, "ForzaMP", 32, 12, 0, null),
        };
    }

    public IReadOnlyList<SavedServer> SavedServers { get; private set; } = [];

    /// <summary>Three neutral games (no real title, no art: the generic icon), unless a screenshot gives the first a picture (<c>--cover file</c>).</summary>
    public IReadOnlyList<TargetGame> Games { get; private set; } = DemoGames;

    private static readonly IReadOnlyList<TargetGame> DemoGames =
    [
        new("demo1", "Demo Game One", null),
        new("demo2", "Demo Game Two", null),
        new("demo3", "Demo Game Three", null),
    ];

    /// <summary>The demo game that "runs": started by PLAY, or set by the harness (<c>--game-running id</c>).</summary>
    public string? RunningGame { get; private set; }

    public void PretendCover(string? path) => Change(() => Games = [.. Games.Select((g, i) => i == 0 ? g with { CoverPath = path } : g)]);

    public void PretendRunning(string? id) => Change(() => RunningGame = Games.Any(g => g.Id == id) ? id : null);

    public async Task<bool> CloseGameAsync()
    {
        if (RunningGame is null)
        {
            return true;
        }
        await Pause(900).ConfigureAwait(false);
        if (Session.Busy)
        {
            await StopAsync().ConfigureAwait(false);
        }
        Change(() => RunningGame = null);
        return true;
    }

    // ---- the server's own privacy policy, as Markdown ------------------------------------
    private const string DemoPrivacy =
        "# Privacy Policy\n\n"
        + "*Example Club, updated on 2 November 2026.*\n\n"
        + "This server is run by volunteers. Online play and friends are for adults: you must be **18 or older**.\n\n"
        + "## What we keep\n\n"
        + "- your **gamertag**\n- a hash of your PIN (never the PIN itself)\n- your friends list\n- reports you file, until they are reviewed\n\n"
        + "## What we never keep\n\n"
        + "1. Your game: your copy stays on your device.\n"
        + "2. Your PIN: only a hash of it is stored.\n\n"
        + "## Deleting your data\n\n"
        + "Use *Settings, Online, Delete My Profile on This Server*. Unused gamertags are deleted after a month.\n\n"
        + "> If something here is unclear, ask before you agree.\n\n"
        + "## Contact\n\n"
        + "Write to the host at [play.example.net/contact](https://play.example.net/contact). The server's source is `forzamp-server 1.4.0`.\n";

    public async Task<PrivacyPolicy> GetPrivacyPolicyAsync()
    {
        if (!((ILauncher)this).OnlineEnabled)
        {
            return PrivacyPolicy.None(CoreStrings.PrivacyNoServer);
        }
        await Pause(400).ConfigureAwait(false);
        if (_noPolicy)
        {
            return PrivacyPolicy.None(CoreStrings.PrivacyNone);
        }
        return new PrivacyPolicy(DemoPrivacy, "3f6c0a1d9b2e47c58a6f1d0e9c7b5a43210fedcba9876543210fedcba9876543", true, Settings.Server + "/privacy", null);
    }

    public async Task RegisterAsync(string name)
    {
        if (!((ILauncher)this).OnlineEnabled)
        {
            Change(() => Profile = Profile with { Register = RegisterState.Failed, Message = CoreStrings.OnlineOff, MessageIsError = true });
            return;
        }
        Change(() =>
        {
            Settings = Settings with { Name = name, Pin = "" };
            Profile = new ProfileView(name, "", true, false, RegisterState.Working, null, false);
        });
        await Pause(900).ConfigureAwait(false);
        Change(() =>
        {
            // a name of the demo's friends is someone's: the page asks for its PIN ("It's mine")
            if (DemoFriends.Friends.Any(f => string.Equals(f.Name, name, StringComparison.OrdinalIgnoreCase)))
            {
                Profile = new ProfileView(name, "", true, false, RegisterState.Taken, CoreStrings.NameIsRegistered, true);
                return;
            }
            Settings = Settings with { Name = name, Pin = DemoPin };
            SavedServers = [.. SavedServers.Where(p => p.Address != Settings.Server), new SavedServer(Settings.Server, name, true)];
            Profile = Profile with { Register = RegisterState.Idle };
            Sync();
        });
    }

    public async Task UsePinAsync(string name, string pin)
    {
        Change(() => Profile = Profile with { Register = RegisterState.Working });
        await Pause(700).ConfigureAwait(false);
        Change(() =>
        {
            Settings = Settings with { Name = name, Pin = pin };
            Profile = Profile with { Register = RegisterState.Idle };
            Sync();
        });
    }

    public async Task DeleteProfileAsync()
    {
        await Pause(700).ConfigureAwait(false);
        Change(() =>
        {
            SavedServers = [.. SavedServers.Where(p => p.Address != Settings.Server)];
            Settings = Settings with { Name = "", Pin = "" };
            Sync();
            Profile = new ProfileView("", "", false, false, RegisterState.Deleted, CoreStrings.ProfileDeleted, false);
        });
    }

    public async Task FindGameAsync()
    {
        Change(() => Game = Game with { Searching = true });
        await Pause(1200).ConfigureAwait(false);
        Change(() => Game = Game with { Searching = false });
    }

    public async Task<bool> ChooseGameFolderAsync(string folder)
    {
        await Pause(400).ConfigureAwait(false);
        return true;
    }

    // The file picker judges with the real target's rules, so the demo refuses what the launcher would.
    private static readonly IGameTarget PickerTarget = new ForzaMP.Core.Targets.Azimuth.AzimuthTarget();

    public ForzaMP.Core.Files.PickFilter GameFolderFilter { get; } = new() { FolderMatches = PickerTarget.LooksLikeInstall };

    public string? GameFolderProblem(string folder) =>
        PickerTarget.LooksLikeInstall(folder) ? null : CoreStrings.NotAGameFolder(PickerTarget.FolderHint);

    public ForzaMP.Core.Files.PickFilter GameCopyFilter => PickerTarget.GameCopyFilter;

    public string? GameCopyProblem(string path) => PickerTarget.GameCopyProblem(path);

    public async Task InstallIntegrationAsync()
    {
        Change(() => Game = Game with { Working = true, Note = null, NoteIsError = false });
        await Pause(1500).ConfigureAwait(false);
        Change(() =>
        {
            Game = _installFails
                ? Game with { Working = false, Note = CoreStrings.PackageMissing(Version), NoteIsError = true }
                : Game with { Working = false, Integration = DemoMod, Note = CoreStrings.ModInstalled, NoteIsError = false };
            Sync();
        });
    }

    public async Task UninstallIntegrationAsync()
    {
        Change(() => Game = Game with { Working = true });
        await Pause(1000).ConfigureAwait(false);
        Change(() =>
        {
            Game = Game with
            {
                Working = false, Note = CoreStrings.PatchRemoved, NoteIsError = false,
                Integration = new IntegrationReport(IntegrationState.Missing, CoreStrings.PatchState("missing"), ["mods/forzamp: not installed"]) { AsMod = true },
            };
            Sync();
        });
    }

    public async Task PlayAsync(string? gameId = null)
    {
        if (Session.Busy)
        {
            return;
        }
        if (RunningGame is { } other)
        {
            // as the real one: one game at a time
            Change(() => Session = new SessionView(SessionState.Failed, null, 0, false, false, CoreStrings.GameRunsOther(Games.FirstOrDefault(g => g.Id == other)?.Name ?? other), "bad"));
            return;
        }
        var game = Games.FirstOrDefault(g => g.Id == gameId)?.Id ?? (Games.Count > 0 ? Games[0].Id : null);
        var play = new CancellationTokenSource();
        _play = play;
        try
        {
            if (!((ILauncher)this).OnlineEnabled)
            {
                // no server: the game alone, no seat
                Change(() => Session = new SessionView(SessionState.Starting, null, 0, false, false, CoreStrings.StartingGame, "info"));
                await Task.Delay(1500, play.Token).ConfigureAwait(false);
                Change(() =>
                {
                    Session = new SessionView(SessionState.Running, null, 0, true, false, CoreStrings.PlayingOffline, "good");
                    RunningGame = game;
                });
                return;
            }
            Change(() => Session = new SessionView(SessionState.Starting, null, 0, false, false, CoreStrings.Connecting, "info"));
            await Task.Delay(1500, play.Token).ConfigureAwait(false);
            Change(() =>
            {
                Session = new SessionView(SessionState.Running, SeatPhase.Joining, 0, true, false, CoreStrings.TakingASeat, "info");
                RunningGame = game;
            });
            await Task.Delay(1500, play.Token).ConfigureAwait(false);
            Change(() =>
            {
                Session = new SessionView(SessionState.Running, SeatPhase.Queued, 2, true, false, CoreStrings.Queued(2), "warn");
                Server = Server with { Queued = 2 };
            });
            await Task.Delay(1800, play.Token).ConfigureAwait(false);
            Change(() =>
            {
                Session = new SessionView(SessionState.Running, SeatPhase.Seated, 0, true, false, CoreStrings.SeatedHaveFun, "good");
                Server = Server with { Queued = 0, Seated = 13 };
            });
        }
        catch (OperationCanceledException)
        {
            // stopped
        }
    }

    public Task StopAsync()
    {
        _play?.Cancel();
        _play?.Dispose();
        _play = null;
        Change(() =>
        {
            Session = new SessionView(SessionState.Idle, null, 0, false, false, CoreStrings.Ready, "plain");
            RunningGame = null; // the demo has no game left behind a STOP
            if (Server.State == ServerState.Online)
            {
                Server = Server with { Queued = 0, Seated = 12 };
            }
            Sync();
        });
        return Task.CompletedTask;
    }

    public async Task AddFriendAsync(string name)
    {
        Change(() => Friends = Friends with { Busy = true });
        await Pause().ConfigureAwait(false);
        Change(() => Friends = Friends with
        {
            Busy = false,
            Outgoing = [.. Friends.Outgoing, new FriendRequest(name, DateTimeOffset.Now)],
            Note = CoreStrings.RequestSent(name),
            NoteIsError = false,
        });
    }

    public async Task AcceptFriendAsync(string name)
    {
        await Pause(300).ConfigureAwait(false);
        Change(() => Friends = Friends with
        {
            Incoming = [.. Friends.Incoming.Where(r => r.Name != name)],
            Friends = [.. Friends.Friends, new Friend(name, FriendState.Online)],
        });
    }

    public async Task RemoveFriendAsync(string name, FriendRemoval why)
    {
        await Pause(300).ConfigureAwait(false);
        Change(() => Friends = Friends with
        {
            Incoming = [.. Friends.Incoming.Where(r => r.Name != name)],
            Outgoing = [.. Friends.Outgoing.Where(r => r.Name != name)],
            Friends = [.. Friends.Friends.Where(f => f.Name != name)],
        });
    }

    public async Task SendReportAsync(string name, string reason, string? details)
    {
        Change(() => Report = Report with { Busy = true });
        await Pause(800).ConfigureAwait(false);
        Change(() => Report = Report with { Busy = false, Open = new OpenReport(name, reason, details, DateTimeOffset.Now), Note = "Report sent.", NoteIsError = false });
    }

    public Task WithdrawReportAsync()
    {
        Change(() => Report = Report with { Open = null, Note = "Report withdrawn." });
        return Task.CompletedTask;
    }

    public async Task CheckForUpdatesAsync()
    {
        var found = Update;
        Change(() => Update = Update with { State = UpdateState.Checking, Status = "Checking for updates…" });
        await Pause(1200).ConfigureAwait(false);
        Change(() => Update = found with { State = found.AvailableVersion is null ? UpdateState.UpToDate : UpdateState.Available });
    }

    private const long DemoUpdateBytes = 78L * 1024 * 1024;

    public async Task DownloadUpdateAsync(CancellationToken cancel)
    {
        const int Steps = 160;
        try
        {
            for (var i = 0; i <= Steps; i++)
            {
                var fraction = (double)i / Steps;
                var left = TimeSpan.FromSeconds((Steps - i) * 0.05 * 60); // pretend minutes, so the text is worth reading
                Change(() => Update = Update with
                {
                    State = UpdateState.Downloading, Progress = fraction, Remaining = left, Status = "Downloading 1.4.1…",
                    Received = (long)(fraction * DemoUpdateBytes), Total = DemoUpdateBytes, BytesPerSecond = 2.4 * 1024 * 1024,
                });
                await Task.Delay(50, cancel).ConfigureAwait(false);
            }
            ReadyToInstall();
        }
        catch (OperationCanceledException)
        {
            Change(() => Update = Update with { State = UpdateState.Available, Progress = 0, Remaining = null, Status = "Version 1.4.1 is available" });
        }
    }

    public async Task ApplyUpdateAsync(CancellationToken cancel)
    {
        if (Update.State != UpdateState.ReadyToInstall)
        {
            await DownloadUpdateAsync(cancel).ConfigureAwait(false);
        }
        if (Update.State != UpdateState.ReadyToInstall)
        {
            return;
        }
        if (Session.Busy || Session.GameRunning)
        {
            Change(() => Update = Update with { GameBlocks = true, Status = "Ready to install: close the game first" });
            return;
        }
        Change(() => Update = Update with { State = UpdateState.Restarting, Progress = 1, Remaining = null, Status = "Installing 1.4.1; ForzaMP restarts… (not in the demo)" });
        await Task.Delay(2500, CancellationToken.None).ConfigureAwait(false);
        Change(() => Update = new UpdateView(UpdateState.UpToDate, null, null, 0, null, "Up to date"));
    }

    /// <summary>For screenshots: the update that could not be installed (--modal update-failed).</summary>
    public void FailUpdate(string failure) =>
        Change(() => Update = Update with { State = UpdateState.Failed, Progress = 0, Remaining = null, Status = failure });

    public void InstallUpdateAfterGame(bool on) =>
        Change(() => Update = Update with { AfterGame = on, GameBlocks = on || Session.Busy || Session.GameRunning, Status = on ? "Will be installed when the game closes" : "Version 1.4.1 is downloaded and ready to install" });

    /// <summary>For screenshots: the download frozen at a fraction.</summary>
    public void FreezeDownloadAt(double fraction) =>
        Change(() => Update = Update with
        {
            State = UpdateState.Downloading, Progress = fraction, Remaining = TimeSpan.FromSeconds(20), Status = "Downloading 1.4.1…",
            Received = (long)(fraction * DemoUpdateBytes), Total = DemoUpdateBytes, BytesPerSecond = 2.4 * 1024 * 1024,
        });

    /// <summary>For screenshots: the update downloaded (<paramref name="gameRuns"/>: with a game running).</summary>
    public void ReadyToInstall(bool gameRuns = false) =>
        Change(() => Update = Update with
        {
            State = UpdateState.ReadyToInstall, Progress = 1, Remaining = null, GameBlocks = gameRuns, AfterGame = false,
            Status = gameRuns ? "Ready to install: close the game first" : "Version 1.4.1 is downloaded and ready to install",
        });

    public async Task<string> SaveBugReportAsync()
    {
        await Pause(900).ConfigureAwait(false);
        return @"C:\Users\Alex\Desktop\forzamp-report-demo.zip";
    }

    // ---- crashes and "Found a bug?": a crash on demand (--state crashed | crashed-solo | crashed-exit), a made-up report

    public ForzaMP.Core.Diagnostics.CrashView? PendingCrash { get; private set; }

    /// <summary>The game "crashed": online in a room of four as the host, offline with no room, or with only an exit code.</summary>
    public void PretendCrash(string kind) => Change(() => PendingCrash = kind switch
    {
        "crashed-solo" => new("20261120T183245Z-9164", "ACCESS_VIOLATION in game.dll+0x1a2f4c0", DemoCrashTime, null, null, true, true, 0),
        "crashed-exit" => new("exit-20261120T183245Z-c0000409", "exit code 0xC0000409 (FAIL_FAST)", DemoCrashTime, null, null, false, false, 0),
        _ => new("20261120T183245Z-9164", "ACCESS_VIOLATION in game.dll+0x1a2f4c0", DemoCrashTime, 4, true, true, true, 2),
    });

    private static DateTimeOffset DemoCrashTime => new(2026, 11, 20, 18, 32, 45, TimeSpan.Zero);

    public async Task<ForzaMP.Core.Diagnostics.BugReport> PrepareReportAsync(string? crashId)
    {
        await Pause(700).ConfigureAwait(false);
        var crash = crashId is not null;
        var zip = crash ? $@"C:\Users\Alex\Desktop\forzamp-crash-{crashId}.zip" : @"C:\Users\Alex\Desktop\forzamp-bug-20261120-183245.zip";
        var title = crash ? "Crash: ACCESS_VIOLATION in game.dll+0x1a2f4c0 (4 players, host)" : "";
        var text = crash ? "**The game stopped unexpectedly.**\n\n- **Crash**: `ACCESS_VIOLATION in game.dll+0x1a2f4c0`\n" : "**What happened?**\n";
        var url = ForzaMP.Core.Diagnostics.BugReportBuilder.Url(crash ? "crash.yml" : "bug_report.yml", crash ? "crash" : "bug", title, crash ? "report" : "what", crash ? text : "");
        return new(crash, title, url, text, zip, true, null);
    }

    public Task DismissCrashAsync(string id)
    {
        Change(() => PendingCrash = PendingCrash?.Id == id ? null : PendingCrash);
        return Task.CompletedTask;
    }

    public void ShowTestToast() => Toasted?.Invoke(this, new Toast("Luna", "is playing online now", ToastKind.Friend));

    // ---- the game's own settings: a few pages with every kind of row --------------------------

    /// <summary>The sample below in the language in use, through the catalogs the real schema uses (gs.*), as the game's own settings are.</summary>
    private static GameSettingsSchema DemoGameSettings
    {
        get
        {
            var generation = CoreStrings.Generation;
            if (_demoGameSettings is not { } cached || cached.Generation != generation)
            {
                var localized = DemoGameSettingsEnglish;
                // as Azimuth's: the runtime's own page, then one page per game (no "current game"), then the advanced one
                List<GameSettingsCategory> pages = [localized.Categories[0], .. DemoGames.Select(DemoGamePage), .. localized.Categories.Skip(1)];
                localized = localized with
                {
                    Categories = [.. pages.Select(c => c with
                    {
                        Settings = [.. c.Settings.Select(s => s.Locked is null ? s : s with { Locked = CoreStrings.GameSettingsLockedByEnv("GAME_" + s.Id.ToUpperInvariant()) })],
                    })],
                };
                _demoGameSettings = cached = (generation, localized);
            }
            return cached.Schema;
        }
    }

    /// <summary>A demo game's own page: the keys Azimuth keeps per game, with its strings, ids <c>title.&lt;id&gt;.&lt;key&gt;</c>.</summary>
    private static GameSettingsCategory DemoGamePage(TargetGame game)
    {
        (string Key, string[] Values)[] keys =
        [
            ("aspect", ["", "16:9", "16:10", "21:9"]),
            ("antialiasing", ["", "off", "msaax2", "msaax4"]),
            ("frame_rate", ["", "60", "uncapped"]),
            ("vsync", ["", "on", "off"]),
            ("audio", ["", "stereo", "multichannel", "system"]),
        ];
        return new GameSettingsCategory("title-" + game.Id, game.Name, "Gamepad",
        [
            .. keys.Select(k => GameSetting.Choice($"title.{game.Id}.{k.Key}", CoreStrings.AzimuthSettingLabel(k.Key), CoreStrings.AzimuthSettingCaption(k.Key), "", true,
                [.. k.Values.Select(v => new GameSettingOption(v, v.Length == 0 ? CoreStrings.AzimuthDefault : CoreStrings.AzimuthValue(v)))])),
        ], CoreStrings.AzimuthSettingsNote);
    }

    private static (int Generation, GameSettingsSchema Schema)? _demoGameSettings;

    private static readonly GameSettingsSchema DemoGameSettingsEnglish = new(
    [
        new("general", "General", "Settings",
        [
            GameSetting.Toggle("fullscreen", "Fullscreen", "Fills the screen with the game; F11 toggles it.", false, false),
            GameSetting.Choice("window_size", "Window size", "Size of the game window when not fullscreen.", "1920x1080", false,
                new("1280x720", "1280 × 720"), new("1600x900", "1600 × 900"), new("1920x1080", "1920 × 1080"), new("2560x1440", "2560 × 1440"))
                with { VisibleWhen = new("fullscreen", ["0"]) },
            GameSetting.Choice("vk_present", "Presentation", "How finished frames reach the screen.", "mailbox", false,
                new("mailbox", "Mailbox"), new("fifo", "VSync"), new("immediate", "Immediate")),
            GameSetting.Choice("aspect", "Aspect ratio", "Wider than 16:9 shows more of the scene at the sides, for ultrawide screens.", "16:9", true,
                new("16:9", "16:9"), new("window", "Window"), new("21:9", "21:9"), new("32:9", "32:9")) with { Group = "Picture" },
            GameSetting.Choice("hdr", "HDR", "Automatic shows the game's own HDR picture when the display is in HDR.", "auto", false,
                new("auto", "Automatic"), new("off", "Off")) with { Group = "Picture" },
            GameSetting.Range("volume", "Volume", "Master volume of the game.", 100, false, 0, 100, 5, "%") with { Group = "Sound" },
            GameSetting.Choice("audio_channels", "Speakers", "Automatic gives 5.1 surround when the sound output has 6 channels or more.", "auto", true,
                new("auto", "Automatic"), new("2", "Stereo"), new("6", "5.1 surround")) with { Group = "Sound" },
            GameSetting.Toggle("background_mute", "Mute in background", "No sound while the game window is not in front.", false, false) with { Group = "Sound" },
            GameSetting.Choice("pad_layout", "Button layout", "Which button confirms and accelerates, the same in the game and in this launcher.", "auto", false,
                new("auto", "Automatic"), new("nintendo", "A on the right"), new("xbox", "A at the bottom")) with { Group = "Controls" },
            GameSetting.Toggle("pad_p2", "First controller to player 2", "The first controller plays as player 2 and the keyboard as player 1.", false, false) with { Group = "Controls" },
            GameSetting.Toggle("motion", "Motion controls", "Moving by tilting the controller.", true, false) with { Group = "Controls" },
            GameSetting.Range("rumble_strength", "Vibration strength", "How strong the controller vibrates.", 130, false, 0, 300, 10, "%") with { Group = "Controls" },
            GameSetting.Range("rumble_curve", "Vibration curve", "Lower values make weak vibration stronger.", 0.6, false, 0.2, 1.5, 0.05) with { Group = "Controls" },
            GameSetting.Toggle("dsu", "Motion from a DSU server", "The gyro of a controller that gives none to the game, from a Cemuhook / DSU server.", false, false) with { Group = "Controls" },
            GameSetting.Text("dsu_server", "DSU server", "The DSU server's address and port.", "127.0.0.1:26760", false, 64, @"[A-Za-z0-9.\-]+:[0-9]{1,5}")
                with { VisibleWhen = new("dsu", ["1"]), Group = "Controls" },
        ]),
        new("advanced", "Advanced", "Settings",
        [
            GameSetting.Toggle("gpl", "Graphics pipeline library", "Uses the Vulkan pipeline library extension.", true, true) with { Group = "Shaders and pipelines" },
            GameSetting.Toggle("vk_validation", "Validation layer", "Checks every Vulkan call and slows the game down a lot.", false, true) with { Group = "Vulkan" },
        ], "These settings are for testing and troubleshooting. Change them only when you know why.", Advanced: true),
    ], "Changes apply the next time the game starts.");

    private readonly Dictionary<string, string> _gameValues = new(StringComparer.OrdinalIgnoreCase) { ["fullscreen"] = "1", ["volume"] = "85", ["title.demo1.aspect"] = "21:9", ["title.demo2.frame_rate"] = "uncapped" };
    private string? _gameSettingsNote;

    public GameSettingsView GameSettings
    {
        get
        {
            lock (_gate)
            {
                // as the real one: nothing can be changed while the game runs
                var running = Session.GameRunning || RunningGame is not null;
                return new GameSettingsView(
                    DemoGameSettings,
                    DemoGameSettings.Effective(_gameValues),
                    new HashSet<string>(_gameValues.Keys, StringComparer.OrdinalIgnoreCase),
                    !running,
                    _gameSettingsNote ?? (running ? CoreStrings.GameSettingsRunning : null),
                    _gameSettingsNote is not null);
            }
        }
    }

    private Task ChangeGameSettings(Func<IReadOnlyDictionary<string, string?>> changes)
    {
        Change(() =>
        {
            try
            {
                if (Session.GameRunning)
                {
                    throw new LauncherException("Close the game first: it reads these settings when it starts");
                }
                foreach (var (id, value) in changes())
                {
                    if (DemoGameSettings.Find(id) is { Locked: { } why } locked)
                    {
                        throw new LauncherException($"{locked.Label}: {why}");
                    }
                    if (string.IsNullOrEmpty(value))
                    {
                        _gameValues.Remove(id);
                    }
                    else
                    {
                        _gameValues[id] = value;
                    }
                }
                _gameSettingsNote = null;
            }
            catch (LauncherException e)
            {
                _gameSettingsNote = e.Message;
            }
        });
        return Task.CompletedTask;
    }

    public Task SetGameSettingAsync(string id, string value) => ChangeGameSettings(() => DemoGameSettings.Changes(id, value));

    public Task ResetGameSettingAsync(string id) => ChangeGameSettings(() => DemoGameSettings.Changes(id, null));

    public Task ResetGameSettingsAsync() => ChangeGameSettings(() => _gameValues.Keys.ToDictionary(id => id, _ => (string?)null));

    // ---- the game's runtime: a pretend runtime the launcher installs (Azimuth itself is the player's own download) ----
    private static readonly RuntimeManifest DemoRuntime = new()
    {
        Name = "Demo Runtime",
        Version = "1.0.0",
        Repository = "example/demo-runtime",
        Tag = "v1.0.0",
        Asset = "demo-runtime.zip",
        Size = 6_835_590,
        Executable = "demo.exe",
        InstalledSize = 27_489_180,
        LineageSuffix = "",
        FolderName = "Demo",
        Credit = new RuntimeCredit("A demo runtime.", "Demo Runtime", new Uri("https://example.com/demo"), new Uri("https://example.com/demo"), "MIT", "", ""),
    };
    private CancellationTokenSource? _runtimeInstall;

    public RuntimeView Runtime { get; private set; } = new(
        RuntimeState.Installed, DemoRuntime.Version, DemoRuntime.Version, @"C:\Games\Azimuth", false,
        0, 0, 0, 0, null, DemoRuntime.Size, DemoRuntime.Size + DemoRuntime.InstalledSize + DemoRuntime.SetupSpace, null, DemoRuntime.Credit);

    /// <summary>For screenshots and trying things: the runtime as not installed, to update, or frozen mid-download.</summary>
    public void PretendRuntime(RuntimeState state, double fraction = 0.42)
    {
        var done = (long)(DemoRuntime.Size * fraction);
        Change(() => Runtime = state switch
        {
            RuntimeState.NotInstalled => Runtime with { State = state, InstalledVersion = null, Folder = @"C:\Users\Alex\AppData\Local\ForzaMP\azimuth", Note = null },
            RuntimeState.UpdateAvailable => Runtime with { State = state, InstalledVersion = "0.9.5", Note = null },
            RuntimeState.Downloading => Runtime with
            {
                State = state, Progress = fraction, BytesDone = done, BytesTotal = DemoRuntime.Size, BytesPerSecond = 6_300_000,
                Remaining = TimeSpan.FromSeconds((DemoRuntime.Size - done) / 6_300_000.0), Note = null,
            },
            RuntimeState.Failed => Runtime with { State = state, Note = CoreStrings.RuntimeBadDownload(DemoRuntime.Asset) },
            _ => Runtime with { State = state, Progress = fraction, Note = null },
        });
    }

    public async Task InstallRuntimeAsync(string? folder, CancellationToken cancel)
    {
        if (Runtime.Busy)
        {
            return;
        }
        var before = Runtime;
        using var both = CancellationTokenSource.CreateLinkedTokenSource(cancel, _lifetime.Token);
        _runtimeInstall = both;
        try
        {
            const int Steps = 120;
            const double Speed = 6_300_000;
            foreach (var (state, total) in new[] { (RuntimeState.Downloading, DemoRuntime.Size), (RuntimeState.Extracting, DemoRuntime.InstalledSize) })
            {
                var steps = state == RuntimeState.Downloading ? Steps : Steps / 4;
                for (var i = 0; i <= steps; i++)
                {
                    var done = total * i / steps;
                    Change(() => Runtime = Runtime with
                    {
                        State = state, Folder = folder ?? before.Folder, Progress = (double)done / total, BytesDone = done, BytesTotal = total,
                        BytesPerSecond = Speed, Remaining = TimeSpan.FromSeconds((total - done) / Speed), Note = null,
                    });
                    await Task.Delay(50, both.Token).ConfigureAwait(false);
                }
            }
            Change(() =>
            {
                Runtime = Runtime with
                {
                    State = RuntimeState.Installed, InstalledVersion = DemoRuntime.Version, Foreign = false, Progress = 0, BytesDone = 0, BytesTotal = 0,
                    BytesPerSecond = 0, Remaining = null, Note = CoreStrings.RuntimeInstalled(DemoRuntime.Name, DemoRuntime.Version),
                };
                if (Game.Install is null)
                {
                    // a new install: the game is not built yet, and ForzaMP's files are not in it
                    var root = Runtime.Folder ?? @"C:\Games\Azimuth";
                    Game = Game with
                    {
                        Install = new GameInstall(AzimuthTarget.TargetId, root, root + @"\azimuth.exe", DemoRuntime.Version, null, null),
                        Check = new TargetCheck(TargetStatus.Ready, null, null, null, null),
                        Integration = new IntegrationReport(IntegrationState.Missing, "Not installed: press INSTALL", []),
                    };
                    Settings = Settings with { Game = root };
                    GameSetup = DemoSetupIdle with { State = GameSetupState.NeedsSetup, Reason = GameSetupReason.NotSetUp, Message = CoreStrings.SetupNotSetUp, NeedsDump = true, DumpPath = null, GameVersion = null };
                }
                Sync();
            });
        }
        catch (OperationCanceledException)
        {
            Change(() => Runtime = before with { Note = CoreStrings.RuntimePaused });
        }
        finally
        {
            _runtimeInstall = null;
        }
    }

    public Task CancelRuntimeInstall()
    {
        if (_runtimeInstall is { } running)
        {
            try
            {
                running.Cancel();
            }
            catch (ObjectDisposedException)
            {
                // it ended by itself
            }
        }
        else if (Runtime.State == RuntimeState.Failed || Runtime.Note is not null)
        {
            Change(() => Runtime = Runtime with { State = Runtime.InstalledVersion is null ? RuntimeState.NotInstalled : RuntimeState.Installed, Note = null });
        }
        return Task.CompletedTask;
    }

    // ---- the game's setup (a pretend run of the runtime's setup, with its steps and their measured share of the time) ----
    private const string DemoDump = @"D:\Games\Azimuth Copy";
    private static readonly (string Step, double Seconds)[] DemoSetupSteps =
        [("check", 4), ("exefs", 6), ("romfs", 1), ("generate", 160), ("compile", 186), ("shaders", 80), ("warm", 76), ("cleanup", 24)];

    private static readonly GameSetupView DemoSetupIdle = GameSetupView.None with { Available = true, DumpPath = DemoDump, GameVersion = "2.0.0" };
    private CancellationTokenSource? _gameSetup;

    public GameSetupView GameSetup { get; private set; } = DemoSetupIdle;

    /// <summary>The setup's view <paramref name="seconds"/> into a run on the reference machine.</summary>
    private static GameSetupView DemoSetupAt(double seconds)
    {
        var total = DemoSetupSteps.Sum(s => s.Seconds);
        var (index, before) = (0, 0.0);
        while (index < DemoSetupSteps.Length - 1 && before + DemoSetupSteps[index].Seconds <= seconds)
        {
            before += DemoSetupSteps[index++].Seconds;
        }
        var (step, length) = DemoSetupSteps[index];
        return DemoSetupIdle with
        {
            State = GameSetupState.Running,
            Step = step,
            StepLabel = CoreStrings.SetupStep(step, copy: false),
            StepIndex = index,
            StepCount = DemoSetupSteps.Length,
            StepProgress = Math.Clamp((seconds - before) / length, 0, 1),
            StepIndeterminate = step is "check" or "romfs" or "generate" or "cleanup",
            Progress = Math.Clamp(seconds / total, 0, 1),
            Remaining = TimeSpan.FromSeconds(Math.Max(0, total - seconds)),
        };
    }

    /// <summary>For screenshots and trying things: the setup as needed, frozen mid-run, failed or done.</summary>
    public void PretendGameSetup(GameSetupState state, GameSetupReason reason = GameSetupReason.NotSetUp, double fraction = 0.42)
    {
        var message = reason switch
        {
            GameSetupReason.Unfinished => CoreStrings.SetupUnfinished,
            GameSetupReason.RuntimeChanged => CoreStrings.SetupRuntimeChanged(DemoRuntime.Name, DemoRuntime.Version),
            GameSetupReason.GameMismatch => CoreStrings.SetupGameMismatch,
            GameSetupReason.DumpMissing => CoreStrings.SetupDumpGone(DemoDump),
            _ => CoreStrings.SetupNotSetUp,
        };
        var needsDump = reason is GameSetupReason.NotSetUp or GameSetupReason.DumpMissing;
        var needed = DemoSetupIdle with
        {
            State = GameSetupState.NeedsSetup, Reason = reason, Message = message, NeedsDump = needsDump,
            DumpPath = reason == GameSetupReason.NotSetUp ? null : DemoDump, GameVersion = reason == GameSetupReason.NotSetUp ? null : "2.0.0",
        };
        Change(() =>
        {
            GameSetup = state switch
            {
                GameSetupState.NeedsSetup => needed,
                GameSetupState.Running => DemoSetupAt(DemoSetupSteps.Sum(s => s.Seconds) * fraction),
                GameSetupState.Failed => needed with
                {
                    State = state, ErrorCode = "failed", LastLog = @"C:\Games\ForzaMP\logs\setup-20261120-203015.log",
                    Message = CoreStrings.SetupError("failed", "compiling the game code failed: out of memory", CoreStrings.SetupStep("compile", false), 1),
                },
                GameSetupState.Done => DemoSetupIdle with { State = state, Message = CoreStrings.SetupDone },
                _ => DemoSetupIdle,
            };
            PlayProblem = GameSetup.State switch
            {
                GameSetupState.Running => CoreStrings.SetupRunning,
                GameSetupState.NeedsSetup or GameSetupState.Failed => message,
                _ => null,
            };
        });
    }

    public string? GameCopyChangeProblem(string? dumpPath) =>
        Runtime.Busy ? CoreStrings.SetupWaitForInstall
        : GameSetup.Busy ? CoreStrings.SetupAlreadyRunning
        : Session.Busy ? CoreStrings.PressStopFirst
        : Session.GameRunning ? CoreStrings.SetupCloseGame
        : dumpPath is null ? null
        : GameCopyProblem(dumpPath);

    /// <summary>The real one redoes only what depends on the copy (a few seconds): here the same few steps, in four seconds.</summary>
    public async Task<string?> ChangeGameCopyAsync(string dumpPath, GameDataMode? mode, CancellationToken cancel)
    {
        if (await Task.Run(() => GameCopyChangeProblem(dumpPath), cancel).ConfigureAwait(false) is { } why)
        {
            return why;
        }
        var before = GameSetup;
        var data = mode ?? before.Mode;
        using var both = CancellationTokenSource.CreateLinkedTokenSource(cancel, _lifetime.Token);
        _gameSetup = both;
        try
        {
            string[] steps = ["check", "exefs", "romfs", "cleanup"];
            for (var i = 0; i < 40; i++)
            {
                var (index, at) = (i / 10, i);
                Change(() =>
                {
                    GameSetup = DemoSetupIdle with
                    {
                        State = GameSetupState.Running, Step = steps[index], StepLabel = CoreStrings.SetupStep(steps[index], data == GameDataMode.Copy),
                        StepIndex = index, StepCount = steps.Length, StepProgress = (at % 10) / 10.0, Progress = at / 40.0,
                        Remaining = TimeSpan.FromSeconds((40 - at) / 10.0), DumpPath = dumpPath, Mode = data,
                    };
                    PlayProblem = CoreStrings.SetupRunning;
                });
                await Task.Delay(100, both.Token).ConfigureAwait(false);
            }
            Change(() =>
            {
                GameSetup = DemoSetupIdle with { State = GameSetupState.Done, Message = CoreStrings.SetupDone, DumpPath = dumpPath, Mode = data };
                Sync();
            });
        }
        catch (OperationCanceledException)
        {
            Change(() =>
            {
                GameSetup = before with { Message = CoreStrings.SetupCancelled };
                PlayProblem = null;
            });
        }
        finally
        {
            _gameSetup = null;
        }
        return null;
    }

    /// <summary>"Set up the game again": the whole pretend setup, from the copy it knows.</summary>
    public async Task<string?> RebuildGameAsync(CancellationToken cancel)
    {
        if (GameCopyChangeProblem(null) is { } why)
        {
            return why;
        }
        if (GameSetup.DumpPath is null)
        {
            return CoreStrings.SetupNotYet;
        }
        await RunGameSetupAsync(null, cancel).ConfigureAwait(false);
        return null;
    }

    public async Task RunGameSetupAsync(string? dumpPath, CancellationToken cancel)
    {
        if (GameSetup.Busy)
        {
            return;
        }
        var before = GameSetup;
        using var both = CancellationTokenSource.CreateLinkedTokenSource(cancel, _lifetime.Token);
        _gameSetup = both;
        try
        {
            if (before.NeedsDump && string.IsNullOrWhiteSpace(dumpPath))
            {
                Change(() => GameSetup = before with { State = GameSetupState.Failed, ErrorCode = "source", Message = CoreStrings.SetupPickDump });
                return;
            }
            // Ten minutes of setup in forty seconds.
            var total = DemoSetupSteps.Sum(s => s.Seconds);
            for (var seconds = 0.0; seconds < total; seconds += total / 400)
            {
                var at = seconds;
                Change(() =>
                {
                    GameSetup = DemoSetupAt(at) with { DumpPath = dumpPath ?? before.DumpPath ?? DemoDump };
                    PlayProblem = CoreStrings.SetupRunning;
                });
                await Task.Delay(100, both.Token).ConfigureAwait(false);
            }
            Change(() =>
            {
                GameSetup = DemoSetupIdle with { State = GameSetupState.Done, Message = CoreStrings.SetupDone, DumpPath = dumpPath ?? before.DumpPath ?? DemoDump };
                if (Game.Install is { GameVersion: null } built)
                {
                    Game = Game with { Install = built with { GameVersion = "2.0.0" } };
                }
                Sync();
            });
        }
        catch (OperationCanceledException)
        {
            Change(() =>
            {
                GameSetup = before with { State = before.Reason is null ? GameSetupState.Idle : GameSetupState.NeedsSetup, Message = CoreStrings.SetupCancelled, ErrorCode = null };
                PlayProblem = before.Reason is null ? null : before.Message;
            });
        }
        finally
        {
            _gameSetup = null;
        }
    }

    public Task CancelGameSetup()
    {
        if (_gameSetup is { } running)
        {
            try
            {
                running.Cancel();
            }
            catch (ObjectDisposedException)
            {
                // it ended by itself
            }
        }
        else if (GameSetup.State is GameSetupState.Failed or GameSetupState.Done || GameSetup.Message is not null)
        {
            Change(() => GameSetup = GameSetup.Reason is null
                ? DemoSetupIdle
                : GameSetup with { State = GameSetupState.NeedsSetup, ErrorCode = null });
        }
        return Task.CompletedTask;
    }

    public ValueTask DisposeAsync()
    {
        _lifetime.Cancel();
        _lifetime.Dispose();
        _play?.Dispose();
        return ValueTask.CompletedTask;
    }
}

/// <summary>Where the demo starts (see <see cref="DesignLauncher(DemoStart)"/>).</summary>
public enum DemoStart { Online, Offline, Fresh }
