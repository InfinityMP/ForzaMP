// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-or-later; see LICENSE.
using ForzaMP.Core.Targets;

namespace ForzaMP.Core;

/// <summary>
/// Everything the window shows and can ask for. <see cref="Launcher"/> is the real one (port of
/// rust/client's Core); ForzaMP.App also has a design-time fake. All state is immutable records
/// replaced as a whole; <see cref="Changed"/> fires (on any thread) after any of it changes.
/// Methods never throw for expected failures: they leave a note in the matching view.
/// </summary>
public interface ILauncher : IAsyncDisposable
{
    event EventHandler? Changed;

    /// <summary>Raised for a toast (friend online/playing/request, tray hint, test). Any thread.</summary>
    event EventHandler<Toast>? Toasted;

    string Version { get; }

    LauncherSettings Settings { get; }
    ServerView Server { get; }
    ProfileView Profile { get; }

    /// <summary>A sign-in with Discord (or linking it) under way, or how the last one failed.</summary>
    Identity.SignInView SignIn { get; }
    SessionView Session { get; }
    FriendsView Friends { get; }
    GameView Game { get; }
    ReportView Report { get; }
    UpdateView Update { get; }
    int GitHubStars { get; }

    /// <summary>The first thing that blocks PLAY (verbatim), or null. Never null while a row of <see cref="Checklist"/> blocks.</summary>
    string? PlayProblem { get; }

    /// <summary>
    /// The play checklist: everything PLAY needs (the runtime, the player's copy and its version, the setup, ForzaMP's
    /// files, the launcher's update, online play), each with its state and the action that fixes it. Made from the same
    /// views as <see cref="PlayProblem"/>; replaced with them (<see cref="Changed"/>).
    /// </summary>
    PlayChecklist Checklist { get; }

    /// <summary>
    /// Online features are on: a server address is set (Settings › Online). Off by default on a
    /// fresh install: the launcher is then a shell for the game (PLAY starts it offline, no seat,
    /// no server contacted), and friends, seats and reports stay
    /// locked behind "Configure online".
    /// </summary>
    bool OnlineEnabled => !string.IsNullOrWhiteSpace(Settings.Server);


    /// <summary>
    /// Asks a server who it is (its public status), without saving anything: what "Connect" shows
    /// before the address becomes <see cref="LauncherSettings.Server"/> through
    /// <see cref="SaveSettingsAsync"/>. Never throws: the answer says unreachable, not a ForzaMP
    /// server.
    /// </summary>
    Task<ServerProbe> ProbeServerAsync(string address);

    /// <summary>The server in use, or the one left last; "" when there never was one.</summary>
    string LastServer { get; }

    /// <summary>
    /// "Servers on your network" (SERVER.md §11): asks the local network once (a FIDQ broadcast on every IPv4 interface) and
    /// answers what replied within <paramref name="wait"/>, one entry per server. A hint only: choosing one probes it as a
    /// typed address. Never throws for the network.
    /// </summary>
    Task<IReadOnlyList<Net.LanServer>> DiscoverLanAsync(TimeSpan wait, CancellationToken cancel) => Task.FromResult<IReadOnlyList<Net.LanServer>>([]);

    /// <summary>
    /// The servers of the online directory (<see cref="Net.ServerDirectory"/>); null when it did not answer. A hint only, as
    /// <see cref="DiscoverLanAsync"/>.
    /// </summary>
    Task<IReadOnlyList<Net.ListedServer>?> ListServersAsync(CancellationToken cancel) => Task.FromResult<IReadOnlyList<Net.ListedServer>?>([]);

    /// <summary>Starts the background loops (status, friends, notifications, local API, update check).</summary>
    Task StartAsync(CancellationToken cancel);

    /// <summary>Saves the settings, wakes the friends long-poll.</summary>
    Task SaveSettingsAsync(LauncherSettings settings);

    /// <summary>
    /// Gives or withdraws the consent (18+, the privacy policy as <see cref="GetPrivacyPolicyAsync"/> showed it). It belongs
    /// to the Infinity account and holds in every game of the network; <see cref="ProfileView.Consent"/> follows once it is
    /// stored, and <see cref="ProfileView.Message"/> says why it was not.
    /// </summary>
    Task SetConsentAsync(bool accepted);

    /// <summary>
    /// The privacy policy of the Infinity network, as Markdown to show inside the launcher (never in a browser). Never throws.
    /// </summary>
    Task<PrivacyPolicy> GetPrivacyPolicyAsync();

    /// <summary>
    /// The games of the install in use, each a card on Home (<see cref="IGameTarget.Games"/>): a runtime that plays
    /// several games lists every one. A game's picture is a file beside the launcher, made from the player's own copy;
    /// shown on this PC only: never uploaded, never put in a report. Empty while there is no install.
    /// </summary>
    IReadOnlyList<TargetGame> Games { get; }

    /// <summary>The id of the game of <see cref="Games"/> that runs now (one at a time), or null when none does.</summary>
    string? RunningGame { get; }

    /// <summary>
    /// Ends the running game without the overlay: its windows are asked to close, and it is ended by force only when
    /// it is still there after a few seconds. True when no game runs any more. Never throws.
    /// </summary>
    Task<bool> CloseGameAsync();

    // The Infinity account: one gamertag for every game of the network

    /// <summary>Signs in with Discord in the browser; <see cref="SignIn"/> follows it. One at a time.</summary>
    void BeginSignIn();

    /// <summary>Links Discord to the account in use, which has none yet.</summary>
    void LinkDiscord();

    /// <summary>The gamertag of a new account (<see cref="Identity.SignInPhase"/> says when it is asked for); false when it cannot be one.</summary>
    bool ChooseGamertag(string name);

    /// <summary>Leaves the sign-in under way, or clears how the last one failed.</summary>
    void CancelSignIn();

    /// <summary>Signs out on this device: here and in every other Infinity game of this user.</summary>
    Task SignOutAsync();

    /// <summary>Deletes the account everywhere: the gamertag, the friends, what the server in use keeps.</summary>
    Task DeleteAccountAsync();

    // Game folder and integration (ForzaMP's picker pattern: explicit, saved choice, launcher folder, look-around)
    Task FindGameAsync();
    /// <summary>False when the folder is not an install of any known target.</summary>
    Task<bool> ChooseGameFolderAsync(string folder);
    Task InstallIntegrationAsync();
    Task UninstallIntegrationAsync();

    // The launcher's own file picker (Files/FileBrowser.cs): what each purpose lists, and the target's own word on a choice
    /// <summary>What the picker lists and marks for a game folder: folders, with the ones a target recognises marked.</summary>
    Files.PickFilter GameFolderFilter => Files.PickFilter.Folders;

    /// <summary>
    /// Why a folder cannot be the game folder (no target recognises it), or null: the check
    /// <see cref="ChooseGameFolderAsync"/> makes, without saving anything. Reads files: call it off the window's thread.
    /// </summary>
    string? GameFolderProblem(string folder) => null;

    /// <summary>What the picker lists and marks for the player's own copy of the game (the target in use says: <see cref="IGameTarget.GameCopyFilter"/>).</summary>
    Files.PickFilter GameCopyFilter => Files.PickFilter.Any;

    /// <summary>
    /// Why a file or a folder is not a copy of the game the setup takes, or null: the setup's own first check
    /// (<see cref="IGameTarget.GameCopyProblem"/>). Reads a few bytes and folders: call it off the window's thread.
    /// </summary>
    string? GameCopyProblem(string path) => null;

    // Play
    /// <summary>
    /// PLAY <paramref name="gameId"/> (one of <see cref="Games"/>; null: the one the install starts by itself): online
    /// when a server is set, else offline. Refused (the session's error) while another game runs.
    /// </summary>
    Task PlayAsync(string? gameId = null);
    Task StopAsync();

    // Friends
    Task AddFriendAsync(string name);
    Task AcceptFriendAsync(string name);
    Task RemoveFriendAsync(string name, FriendRemoval why);

    // The lobby (the overlay's Lobby entry): the server's roster (while seated). Lobbies are
    // made and found in the game only (owner, 2026-11-24): the launcher makes none and lists none; it shows the one the player is in.
    /// <summary>The server lobby the player is in; <see cref="LobbyView.None"/> while not in one, and until a game session holds a seat.</summary>
    LobbyView Lobby => LobbyView.None;

    /// <summary>
    /// The game the player's game session is for (its <c>X-Fi-Game</c> id: <c>fh2</c>, <c>fm5</c>), while PLAY holds one; null otherwise.
    /// The overlay's Invite and Join rules and the invites' "same game" are decided with it (<see cref="InviteRules"/>).
    /// </summary>
    string? SessionGame => null;

    /// <summary>The leader renames the lobby, or changes who can join (null: unchanged).</summary>
    Task SetLobbyAsync(string? name, bool? invitedOnly) => Task.CompletedTask;

    /// <summary>Joins the private lobby whose PIN this is (6 digits); how it went is a notice.</summary>
    Task JoinByPinAsync(string pin) => Task.CompletedTask;

    /// <summary>Leaves the lobby the player is in.</summary>
    Task LeaveLobbyAsync() => Task.CompletedTask;

    /// <summary>The leader removes <paramref name="gamertag"/> from the lobby (barred from it for its life).</summary>
    Task KickAsync(string gamertag) => Task.CompletedTask;

    // Invites and join requests (docs: ForzaMP docs/launcher/od253/INVITES.md). Every outcome is a notice toast
    // (Toasted, Always): the window shows it, the views change with it.
    /// <summary>The invites addressed to the player, the ones they sent, the requests to join their lobby.</summary>
    InvitesView Invites { get; }

    /// <summary>Invites <paramref name="gamertag"/> into the private lobby the player leads (one send at a time; a second is dropped).</summary>
    Task SendInviteAsync(string gamertag);

    /// <summary>The player held Y on the invite <paramref name="id"/>: join that lobby (one accept at a time).</summary>
    Task AcceptInviteAsync(string id);

    /// <summary>Turns the invite <paramref name="id"/> down (it also lapses by itself).</summary>
    Task DeclineInviteAsync(string id) => Task.CompletedTask;

    /// <summary>X on a friend in an open lobby with a free seat: take a seat there.</summary>
    Task JoinAsync(string friend);

    /// <summary>X on a friend in a private lobby: ask its leader to let the player in.</summary>
    Task AskToJoinAsync(string friend);

    /// <summary>The leader lets <paramref name="requestId"/>'s player in.</summary>
    Task AllowJoinAsync(string requestId);

    /// <summary>The leader declines <paramref name="requestId"/>.</summary>
    Task DeclineJoinAsync(string requestId);

    // Reports
    Task SendReportAsync(string name, string reason, string? details);
    Task WithdrawReportAsync();

    // Updates (modal with progress; launcher/docs/UPDATES.md)
    Task CheckForUpdatesAsync();

    /// <summary>
    /// Downloads the available release into the staging folder (continuing a download that was cut
    /// short) then <see cref="Update"/> says
    /// <see cref="UpdateState.ReadyToInstall"/>. Nothing installed is touched, the launcher keeps running.
    /// </summary>
    Task DownloadUpdateAsync(CancellationToken cancel);

    /// <summary>
    /// "Install and restart": hands the downloaded release to the helper (updater.exe), frees
    /// the seat and ends this launcher; the helper swaps the files and starts the new one. Downloads
    /// first when that was not done (<c>--headless</c>). Refused while a game runs
    /// (<see cref="UpdateView.GameBlocks"/>): a game is never interrupted.
    /// </summary>
    Task ApplyUpdateAsync(CancellationToken cancel);

    /// <summary>
    /// True: the downloaded update is installed by itself as soon as no game runs any more
    /// (<see cref="UpdateView.AfterGame"/>). False takes that back.
    /// </summary>
    void InstallUpdateAfterGame(bool on);


    /// <summary>Collects logs into a zip; returns its path (or throws IOException with the reason).</summary>
    Task<string> SaveBugReportAsync();

    // Crashes and "Found a bug?" (Diagnostics/): nothing is sent by the launcher, the player files the issue
    /// <summary>
    /// The game crashed and the player has not answered yet: the newest crash (a record the game
    /// process wrote in its folder, or only an abnormal exit code), with the count of earlier ones.
    /// Null when there is none. Set when the game ends and when the launcher starts; answered by
    /// <see cref="DismissCrashAsync"/>, after which the same crash is never offered again.
    /// </summary>
    Diagnostics.CrashView? PendingCrash { get; }

    /// <summary>
    /// Builds a report: a zip on the Desktop (the crash record and minidump, the game's and the
    /// launcher's logs, the redacted session file, system.txt; no PIN, ticket or token) and the
    /// GitHub issue to open, with its full text for the clipboard. <paramref name="crashId"/> null:
    /// "Found a bug?", without a crash. Never throws: a zip that could not be written is
    /// <see cref="Diagnostics.BugReport.ZipProblem"/>, and the link and the text are still there.
    /// </summary>
    Task<Diagnostics.BugReport> PrepareReportAsync(string? crashId);

    /// <summary>The player answered the crash (reported or ignored), and the earlier ones shown with it: not offered again.</summary>
    Task DismissCrashAsync(string id);

    void ShowTestToast();

    // The game's own settings (video, sound, controls...), declared by the target in use
    /// <summary>What "Game settings" shows: the target's schema, every value in effect, and whether they can be changed now.</summary>
    GameSettingsView GameSettings { get; }

    /// <summary>
    /// Changes one game setting (a preset also sets what it presets). Never throws: a refusal
    /// (unknown setting, bad value, the game is running) is the view's <see cref="GameSettingsView.Note"/>.
    /// </summary>
    Task SetGameSettingAsync(string id, string value);

    /// <summary>Puts one game setting back to its default.</summary>
    Task ResetGameSettingAsync(string id);

    /// <summary>Puts every game setting of the schema back to its default (locked ones stay).</summary>
    Task ResetGameSettingsAsync();

    // The game's runtime (the runtime), installed by the launcher from one pinned release
    /// <summary>The pinned runtime and its install: not installed, installed, an update of ours to apply, or the install in progress.</summary>
    RuntimeView Runtime { get; }

    /// <summary>
    /// Downloads (continuing a partial download), verifies and installs the pinned runtime, or
    /// updates the install; then makes it the game folder. <paramref name="folder"/> null: the
    /// install in use when it is ForzaMP's build, else <see cref="RuntimeView.Folder"/>. Never
    /// throws: progress and the outcome are in <see cref="Runtime"/>. Cancelling keeps the download.
    /// </summary>
    Task InstallRuntimeAsync(string? folder, CancellationToken cancel);

    /// <summary>Stops an install in progress (what was downloaded stays), or clears a failure's note.</summary>
    Task CancelRuntimeInstall();

    // The game's setup (Azimuth: building the game from the player's own copy), run by the launcher
    /// <summary>
    /// Whether the game must be set up before PLAY and why, the setup in progress (step, fractions, time left), how the
    /// last one ended, the player's copy the last one used and the log of the last run. A setup that is needed is also
    /// <see cref="PlayProblem"/>.
    /// </summary>
    GameSetupView GameSetup { get; }

    /// <summary>
    /// Runs the setup. <paramref name="dumpPath"/>: the player's own copy of the game (a file, or a folder
    /// with its game files), read where it is and never copied; null repeats the last setup (after a runtime update, or
    /// to continue one that stopped). Never throws: progress and the outcome are in <see cref="GameSetup"/>. Cancelling
    /// ends it; the next run continues from the last finished step.
    /// </summary>
    Task RunGameSetupAsync(string? dumpPath, CancellationToken cancel);

    /// <summary>
    /// Why the player's copy of the game cannot be changed now, or null (<see cref="ChangeGameCopyAsync"/>): a game with
    /// no setup of the launcher's, a setup or the runtime's install under way, PLAY holding the game, the game running;
    /// with <paramref name="dumpPath"/>, the first setup's own check of that copy. Off the window's thread.
    /// </summary>
    string? GameCopyChangeProblem(string? dumpPath);

    /// <summary>
    /// "Use another copy of the game" (Settings › Game), once the game is set up: the setup again from
    /// <paramref name="dumpPath"/>, read in place or copied (<paramref name="mode"/>; null: as the last setup did), redoing
    /// only what depends on the copy. Null when it ran (the outcome is in <see cref="GameSetup"/>); else why it did not
    /// start (<see cref="GameCopyChangeProblem"/>), and nothing changed.
    /// </summary>
    Task<string?> ChangeGameCopyAsync(string dumpPath, GameDataMode? mode, CancellationToken cancel);

    /// <summary>
    /// "Set up the game again": every step that builds the game runs again from the copy the last setup used (as long
    /// as the first setup: the game code and its shaders), keeping the saves, the mods and the game's settings. Null when
    /// it ran (the outcome is in <see cref="GameSetup"/>); else why it did not start (the game, PLAY or a setup is
    /// running, the game was never set up), and nothing changed.
    /// </summary>
    Task<string?> RebuildGameAsync(CancellationToken cancel);

    /// <summary>Stops a setup in progress, or clears the note of the last one.</summary>
    Task CancelGameSetup();

// The console-style overlay (launcher/docs/OVERLAY.md)
    /// <summary>The game asks for the launcher over it (<c>Requested</c>); the window answers with <c>ReturnToGame</c>.</summary>
    Overlay.OverlayBridge OverlayBridge { get; }

    /// <summary>The toasts drawn by the game's overlay (GET /local/v1/toasts): the window publishes what its ToastHost shows while it is behind the game.</summary>
    Overlay.ToastBridge ToastBridge { get; }

    /// <summary>
    /// The overlay page the game's overlay DLL draws in the game's own frames (GET /local/v1/overlay/view, POST .../action). While
    /// it polls (<see cref="Overlay.GameOverlay.GameDraws"/>) the launcher does not open its window over that game.
    /// </summary>
    Overlay.GameOverlay GameOverlay { get; }

    /// <summary>The servers the player manages: the one on this PC, VMs added by address and token, and hosting from this PC (Settings › Servers; OD-254 §14).</summary>
    Servers.IServerAdmin ServerAdmin { get; }

    /// <summary>
    /// "Host online" (PLAYER_HOSTED.md §4.1): starts the server shipped with the launcher (<see cref="Servers.IServerAdmin.StartHostAsync"/>),
    /// then makes it this launcher's server (<c>http://127.0.0.1:&lt;port&gt;</c>), unless a game session runs now. The profile
    /// kept for the server used before stays saved, as with any switch.
    /// </summary>
    async Task<Servers.AdminResult<bool>> HostOnlineAsync()
    {
        var started = await ServerAdmin.StartHostAsync().ConfigureAwait(false);
        if (started.Ok && ServerAdmin.Host.Address is { } address && !Session.Busy && !ClientConfig.SameServer(Settings.Server, address))
        {
            await SaveSettingsAsync(Settings with { Server = address }).ConfigureAwait(false);
        }
        return started;
    }
}

/// <summary>The game's own settings, for the window (see <see cref="IGameTarget.GameSettings"/>).</summary>
/// <param name="Schema">The pages and settings; null when there is no game folder or this game has none (see <paramref name="Note"/>).</param>
/// <param name="Values">The value in effect of every setting of the schema, by id: what the game has set, else the default.</param>
/// <param name="Changed">The ids the game has a value set for (the others are at their default; resetting one takes it out).</param>
/// <param name="Editable">False while nothing can be changed: no schema, or the game is running.</param>
/// <param name="Note">Why it is not editable, or what the last change was refused for; null when fine.</param>
public sealed record GameSettingsView(
    GameSettingsSchema? Schema,
    IReadOnlyDictionary<string, string> Values,
    IReadOnlySet<string> Changed,
    bool Editable,
    string? Note,
    bool NoteIsError)
{
    /// <summary>The value in effect of a setting ("" for an id the schema lacks).</summary>
    public string Value(string id) => Values.TryGetValue(id, out var v) ? v : "";

    /// <summary>Whether a setting's condition holds now (<see cref="GameSetting.VisibleWhen"/>).</summary>
    public bool IsVisible(GameSetting setting) => GameSettingsSchema.IsVisible(setting, Values);
}

public enum ServerProbeState
{
    /// <summary>A ForzaMP server answered: its name and seats are in the probe.</summary>
    Ok,

    /// <summary>The address is empty or not one.</summary>
    Invalid,

    /// <summary>Nothing answered there (no network, wrong address, the server is down).</summary>
    Unreachable,

    /// <summary>Something answered, but it is not a ForzaMP server.</summary>
    NotForzaMP,
}

/// <summary>What <see cref="ILauncher.ProbeServerAsync"/> learned.</summary>
/// <param name="Address">The address as it would be saved (a bare host:port is http).</param>
/// <param name="Name">The server's own name; null unless <see cref="ServerProbeState.Ok"/>.</param>
/// <param name="Message">What went wrong, for the player; null when <see cref="ServerProbeState.Ok"/>.</param>
public sealed record ServerProbe(ServerProbeState State, string Address, string? Name, int SeatsTotal, int Seated, int Queued, string? Message)
{
    public bool Ok => State == ServerProbeState.Ok;

    public int SeatsFree => Math.Max(0, SeatsTotal - Seated);
}

/// <summary>A privacy policy to show (<see cref="ILauncher.GetPrivacyPolicyAsync"/>).</summary>
/// <param name="Markdown">The text, as Markdown.</param>
/// <param name="Version">The sha256 of the server's text (what a consent names); null for the built-in text.</param>
/// <param name="FromServer">The server's own policy; false: there is none to show (the server publishes none, could not be reached, or no server is chosen).</param>
/// <param name="Link">Where the server serves it (<c>{server}/privacy</c>); null without one. The launcher renders the Markdown itself.</param>
/// <param name="Note">Why there is no policy to show; else null.</param>
public sealed record PrivacyPolicy(string Markdown, string? Version, bool FromServer, string? Link, string? Note)
{
    /// <summary>
    /// No policy: the launcher has none of its own (the server's is the only one), so <paramref name="note"/>
    /// says why there is nothing, and no other page stands in for it.
    /// </summary>
    public static PrivacyPolicy None(string note) => new("", null, false, null, note);
}

/// <summary>A toast (docs/DESIGN.md §10): its look is <paramref name="Kind"/>.</summary>
public sealed record Toast(string Title, string Body, ToastKind Kind)
{
    /// <summary>
    /// Shown even while the player is in a lobby (the quiet rule: in a lobby only these show): the results the player asked
    /// for, the invite and lobby notices (INVITES.md §6). Anything else is dropped there.
    /// </summary>
    public bool Always { get; init; }

    /// <summary>
    /// How long a toast stays fully shown: 5 s for news, 6 s for warnings, updates and the toasts marked always (the invite and
    /// lobby notices, as InfinityHorizon's notices), 8 s for an error. The window's toasts and the in-game overlay's keep it.
    /// </summary>
    public static TimeSpan StayFor(ToastKind kind, bool always) => kind switch
    {
        ToastKind.Error => TimeSpan.FromSeconds(8),
        ToastKind.Warning or ToastKind.Update => TimeSpan.FromSeconds(6),
        _ when always => TimeSpan.FromSeconds(6),
        _ => TimeSpan.FromSeconds(5),
    };
}

/// <summary>A toast's look and how long it stays (InfinityHorizon's toast kinds).</summary>
public enum ToastKind { Info, Success, Warning, Error, Friend, Update }

public enum FriendRemoval { Reject, Cancel, Unfriend }

/// <summary>client.toml, as the window edits it.</summary>
public sealed record LauncherSettings
{
    /// <summary>The server's address; "" (a fresh install) is offline: no server is contacted and online features are locked.</summary>
    public string Server { get; init; } = "";
    /// <summary>The game target id (<c>azimuth</c>).</summary>
    public string Target { get; init; } = Targets.Azimuth.AzimuthTarget.TargetId;
    public string Game { get; init; } = "";
    /// <summary>PLAY starts the game (also under Proton, where the launcher is the Steam shortcut and the game its child); false: the player starts it some other way.</summary>
    public bool Launch { get; init; } = true;
    /// <summary>
    /// <c>launch_chosen = true</c>: <see cref="Launch"/> was set by the player (Settings › Game), not left at a default.
    /// Only then is a <c>launch = false</c> kept on SteamOS, where the launcher once wrote it as its default.
    /// </summary>
    public bool LaunchChosen { get; init; }
    public SeatMode Seat { get; init; } = SeatMode.Start;
    public int LocalPort { get; init; } = 47820;
    public bool AutoUpdate { get; init; } = true;
    public int Slot { get; init; } = 1;
    public string LaunchCommand { get; init; } = "";
    public bool Patch { get; init; } = true;

    public BackgroundSettings Background { get; init; } = new();
    public UiSettings Ui { get; init; } = new();
    /// <summary>Where the launcher's file picker was last used, per purpose (<c>[picker]</c>).</summary>
    public Files.PickerFolders Picker { get; init; } = Files.PickerFolders.Empty;
}

public enum SeatMode { Start, Online }

public sealed record BackgroundSettings
{
    public bool CloseToTray { get; init; } = true;
    public bool StartWithSystem { get; init; }
    public bool NotifyOnline { get; init; } = true;
    public bool NotifyPlaying { get; init; } = true;
    public bool NotifyRequests { get; init; } = true;
    public bool TrayHintShown { get; init; }
}

public sealed record UiSettings
{
    public bool Fullscreen { get; init; } = true;
    /// <summary>"light" or "dark".</summary>
    public string Theme { get; init; } = "light";
    /// <summary>How far the surfaces stand from the background: "low", "normal", "high" or "higher".</summary>
    public string Contrast { get; init; } = "normal";
    public string Locale { get; init; } = "";
    /// <summary>The first-start welcome flow (name, game, "go online?") finished, or was never needed (a server and an account were already here).</summary>
    public bool SetupDone { get; init; }
    /// <summary>The controller shortcut that opens the overlay in the game (<c>overlay_shortcut</c>; the mod takes a change at its next poll).</summary>
    public Overlay.OverlayShortcut OverlayShortcut { get; init; } = Overlay.OverlayShortcuts.Default;
}

public enum ServerState { Checking, NotAsked, Online, Offline }

public sealed record ServerView(ServerState State, string? Name, int SeatsTotal, int Seated, int Queued, string? Message)
{
    public int SeatsFree => Math.Max(0, SeatsTotal - Seated);

    /// <summary>The server's <c>protocol</c> (SEAT_API.md §8; 2 from M1b); null when it says none. Shown, never a reason to refuse it.</summary>
    public int? Protocol { get; init; }

    /// <summary>(M1b) The server's <c>hostKey</c> (SERVER.md §3.1); null from an older server.</summary>
    public string? HostKey { get; init; }
}

/// <summary>The player's Infinity account on this device.</summary>
/// <param name="Name">The gamertag; "" without an account.</param>
/// <param name="SignedIn">There is an account, and it still works.</param>
/// <param name="Consent">The privacy policy was accepted.</param>
/// <param name="Working">An account action is under way (signing out, deleting, the consent).</param>
/// <param name="Message">Why the account does not work, or how the last action went.</param>
public sealed record ProfileView(string Name, bool SignedIn, bool Consent, bool Working, string? Message, bool MessageIsError)
{
    public static ProfileView None { get; } = new("", false, false, false, null, false);

    /// <summary>The account is from before Discord sign-in and has none linked.</summary>
    public bool NeedsDiscord { get; init; }
}

public enum SessionState { Idle, Starting, Running, Failed }

public enum SeatPhase { Joining, Queued, Seated, WaitingForGame, Busy, Refused }

/// <param name="Status">The status pill text (verbatim from the Rust launcher's state machine).</param>
/// <param name="Tone">good / warn / bad / info / plain.</param>
public sealed record SessionView(SessionState State, SeatPhase? Phase, int QueuePosition, bool GameRunning, bool FromSteam, string Status, string Tone)
{
    public bool Busy => State is SessionState.Starting or SessionState.Running;

    /// <summary>A game session holds a seat now: only then are lobby actions (join, ask, invite) offered (the server takes none before).</summary>
    public bool Seated => State == SessionState.Running && Phase == SeatPhase.Seated;
}

public enum FriendState { Playing, Online, Offline }

/// <param name="Lobby">The lobby the friend is in, where the server reveals it (SEAT_API.md §5.1); null otherwise.</param>
public sealed record Friend(string Name, FriendState State, FriendLobby? Lobby = null)
{
    /// <summary>The server says this friend cannot be invited into the player's lobby (INVITES.md §1 "Can't join").</summary>
    public FriendExclusion Excluded { get; init; }

    /// <summary>What the friend is doing while <see cref="FriendState.Playing"/> (SEAT_API.md §5.1 <c>playing</c>, CR-S173); null otherwise, and from an older server.</summary>
    public FriendPlaying? Playing { get; init; }

    /// <summary>
    /// The friend's XUID for the game in the request's <c>X-Fi-Game</c> (decimal, SEAT_API.md §5.1 <c>xuid</c>, CR-S176): how the game's
    /// own PLAYER DETAILS names them to the overlay; null when the list was asked for without a game, and from an older server.
    /// </summary>
    public string? Xuid { get; init; }
}

public sealed record FriendRequest(string Name, DateTimeOffset Since);

/// <param name="Loaded">False until the first list arrives (or when not signed in).</param>
public sealed record FriendsView(bool Loaded, IReadOnlyList<Friend> Friends, IReadOnlyList<FriendRequest> Incoming, IReadOnlyList<FriendRequest> Outgoing, string? Note, bool NoteIsError, bool Busy)
{
    public int OnlineCount => Friends.Count(f => f.State != FriendState.Offline);
}

/// <param name="Searching">The look-around for an install is running.</param>
public sealed record GameView(
    IReadOnlyList<TargetInfo> Targets,
    GameInstall? Install,
    TargetCheck? Check,
    IntegrationReport? Integration,
    bool Searching,
    bool Working,
    string? Note,
    bool NoteIsError);

public sealed record TargetInfo(string Id, string DisplayName, string FolderHint, TargetCapabilities Capabilities)
{
    /// <summary>The game versions ForzaMP plays on with this target (<see cref="IGameTarget.GameVersions"/>); empty: any.</summary>
    public IReadOnlyList<string> GameVersions { get; init; } = [];

    /// <summary>Where the player gets the runtime (<see cref="IGameTarget.GetPage"/>).</summary>
    public Uri? GetPage { get; init; }
}

public sealed record ReportReason(string Code, string Label);

public sealed record OpenReport(string Reported, string Reason, string? Details, DateTimeOffset Created);

/// <param name="Loaded">null: not asked / not signed; false: checking or failed (see Note).</param>
public sealed record ReportView(bool? Loaded, OpenReport? Open, IReadOnlyList<ReportReason> Reasons, string? Note, bool NoteIsError, bool Busy);

/// <summary>
/// <see cref="ReadyToInstall"/>: the release is downloaded, waiting for "Install and
/// restart" (also after the launcher was closed and opened again). <see cref="Restarting"/>: the
/// helper has the update and this launcher is closing.
/// </summary>
public enum UpdateState { Off, Checking, UpToDate, Available, Downloading, ReadyToInstall, Restarting, Failed }

/// <param name="Progress">0..1 while downloading.</param>
/// <param name="Received">Bytes downloaded so far, of <paramref name="Total"/> (0: not known).</param>
/// <param name="BytesPerSecond">The download's speed over the last seconds.</param>
/// <param name="GameBlocks">Ready, but a game runs: installing would restart the launcher under it.</param>
/// <param name="AfterGame">Ready, and it is installed when the game closes (<see cref="ILauncher.InstallUpdateAfterGame"/>).</param>

public sealed record UpdateView(
    UpdateState State, string? AvailableVersion, string? Notes, double Progress, TimeSpan? Remaining, string Status,
    long Received = 0, long Total = 0, double BytesPerSecond = 0, bool GameBlocks = false, bool AfterGame = false);
