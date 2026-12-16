// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-or-later; see LICENSE.
using System.Globalization;
using System.Windows.Input;
using ForzaMP.App.Input;
using ForzaMP.Core;

using CoreStrings = ForzaMP.Core.Strings;

namespace ForzaMP.App.ViewModels;

/// <summary>
/// The pages of the welcome flow, in their order. The three before Done are the online part ("Go Online", or Settings ›
/// Online's Connect): a server, the Infinity account (Discord, and a gamertag for a new player), then the rules.
/// </summary>
public enum SetupStep { Welcome, Game, Online, Server, SignIn, Consent, Done }

/// <summary>
/// The first-start welcome, a paged flow (shown while <c>Ui.SetupDone</c> is false; it resumes at
/// the first step that is still open):
/// Welcome → Your Game (download the runtime, the player's own game, the setup,
/// ForzaMP's files: SetupViewModel.Game.cs) → "Want to go online?". "Not Now" ends it: home, with
/// everything online locked behind "Configure Online". "Go Online" continues with the server (from
/// the list, or a typed address), the Infinity account (Join with Discord, and a gamertag for a new player), the privacy
/// policy, then Done. What is there already is passed over.
/// <para>
/// The online part alone is also Settings › Online's "Connect to a Server"
/// (<see cref="Connect"/>), and Settings › Profile's "Sign In" without the server (<see cref="Account"/>): the same pages,
/// pushed over Settings, ending back there.
/// </para>
/// Offline is a complete state: nothing here contacts a server before "Go Online", and the game
/// steps can wait ("Later": PLAY then says what is missing).
/// </summary>
public sealed partial class SetupViewModel : PageViewModel, IDisposable
{
    private readonly bool _connectOnly;
    private SetupStep _step;
    private bool _goOnline;
    private bool _signingIn;
    private PrivacyViewModel? _privacy;
    private string _address;
    private ServerProbe? _probe;
    private bool _probing;

    public SetupViewModel(ShellViewModel shell)
        : this(shell, connectOnly: false)
    {
    }

    private SetupViewModel(ShellViewModel shell, bool connectOnly, SetupStep? start = null, string? address = null)
        : base(shell)
    {
        _connectOnly = connectOnly;

        var s = Launcher.Settings;
        _address = Launcher.OnlineEnabled ? Links.HostOf(s.Server)
            : Links.HostOf(Launcher.LastServer);
        _goOnline = connectOnly || Launcher.OnlineEnabled;
        Profile = new AccountForm(shell);
        Game = new GameForm(shell);
        Game.Refresh();
        PrimaryCommand = RelayCommand.Async(PrimaryAsync, () => CanPrimary);
        SecondaryCommand = RelayCommand.Async(SecondaryAsync, () => ShowSecondary);
        LanguageCommand = RelayCommand.Async(Shell.PickLanguageAsync);
        InitGame();
        _step = start ?? (connectOnly ? SetupStep.Server : FirstOpenStep());
        if (address is { Length: > 0 })
        {
            _address = Links.HostOf(address);
            _pickedAddress = address;
            SubmitAddress(); // a server chosen from the list: asked at once
        }
    }

    /// <summary>
    /// Settings › Online's "Connect to a Server": only the online pages (server, sign in, consent),
    /// then back. <paramref name="address"/>: a server chosen from the list, asked at once.
    /// </summary>
    public static SetupViewModel Connect(ShellViewModel shell, string? address = null) => new(shell, connectOnly: true, address: address);

    /// <summary>Settings › Profile's "Sign In": the account's pages, then back.</summary>
    public static SetupViewModel Account(ShellViewModel shell) => new(shell, connectOnly: true, start: SetupStep.SignIn) { AccountOnly = true };

    private bool AccountOnly { get; init; }

    /// <summary>
    /// Settings › Online's "Privacy Policy": the welcome's consent page alone (the policy, its
    /// acceptance under it), the one privacy page of the launcher. Its button closes it and B leaves it: back to
    /// Settings › Online, never on to the next welcome page.
    /// </summary>
    public static SetupViewModel PrivacyPolicy(ShellViewModel shell) => new(shell, connectOnly: true, start: SetupStep.Consent) { PolicyOnly = true };

    /// <summary>Opened from Settings to read the policy and give or withdraw the consent: one page, no flow around it.</summary>
    private bool PolicyOnly { get; init; }


    public bool IsFirstRun => !_connectOnly;

    /// <summary>The welcome's first page offers the language, before there is anything to read.</summary>
    public bool ShowLanguage => _step == SetupStep.Welcome;

    /// <summary>"Language · English": the word in the language in use, the language in its own name.</summary>
    public string LanguageLabel => S["setup.welcome.language"] + " · " + (Locales.Find(S.Locale)?.Name ?? S.Locale);

    public ICommand LanguageCommand { get; }

    /// <summary>The language changed: the welcome again, where it stands (its first page offers the selector). The connect pages are left.</summary>
    public override PageViewModel? Recreate() => _connectOnly ? null : new SetupViewModel(Shell, connectOnly: false, start: _step);

    public void Dispose()
    {
        FollowLan(false);
        _runtimeCancel?.Dispose();
        _setupCancel?.Dispose();
    }

    /// <summary>Where a welcome that was left half-way goes on.</summary>
    private SetupStep FirstOpenStep()
    {
        if (!Launcher.OnlineEnabled && !Launcher.Profile.SignedIn && Launcher.Settings.Game.Length == 0)
        {
            return SetupStep.Welcome; // nothing was done yet
        }
        if (Stage != GameStage.Ready)
        {
            return SetupStep.Game;
        }
        if (!Launcher.OnlineEnabled)
        {
            return SetupStep.Online;
        }
        return Launcher.Profile.SignedIn ? AfterSignIn : SetupStep.SignIn;
    }

    /// <summary>The pages of this run, in order (the dots).</summary>
    private IReadOnlyList<SetupStep> Path => AccountOnly ? [SetupStep.SignIn, SetupStep.Consent, SetupStep.Done]
        : _connectOnly ? [SetupStep.Server, SetupStep.SignIn, SetupStep.Consent, SetupStep.Done]
        : _goOnline ? [SetupStep.Welcome, SetupStep.Game, SetupStep.Online, SetupStep.Server, SetupStep.SignIn, SetupStep.Consent, SetupStep.Done]
        : [SetupStep.Welcome, SetupStep.Game, SetupStep.Online, SetupStep.Done];

    public int StepCount => PolicyOnly ? 0 : Path.Count;

    public int StepIndex => Math.Max(0, Path.ToList().IndexOf(_step));

    public SetupStep Step
    {
        get => _step;
        private set
        {
            if (!Set(ref _step, value))
            {
                return;
            }
            EnterStep();
            RaiseAll();
            RefreshHints();
            CommandManager.InvalidateRequerySuggested();
        }
    }

    /// <summary>"welcome", "game", "signin"…: which page's content shows.</summary>
    public string StepName => _step.ToString().ToLowerInvariant();

    public string Title => _step switch
    {
        SetupStep.Welcome => S["setup.welcome.title"],
        SetupStep.Game => S["setup.game.title"],
        SetupStep.Online => S["setup.online.title"],
        SetupStep.Consent => S[PolicyOnly ? "settings.privacy.policy" : "setup.consent.title"],
        SetupStep.Server => S["setup.server.title"],
        SetupStep.SignIn => S[Profile.Page == "name" ? "setup.gamertag.title" : "setup.sign_in.title"],
        _ => S[Launcher.Profile is { SignedIn: true, Consent: true } ? "setup.done.thanks_title" : "setup.done.title"],
    };

    public AccountForm Profile { get; }

    public GameForm Game { get; }

    public ICommand PrimaryCommand { get; }

    public ICommand SecondaryCommand { get; }

    // ── the rules (nothing of the player's reaches a server before they are accepted) ──

    /// <summary>
    /// The consent page's content: the privacy component (the policy, and its acceptance under it). Only while that
    /// page shows (it asks for the policy).
    /// </summary>
    public PrivacyViewModel? Privacy
    {
        get
        {
            if (_step != SetupStep.Consent)
            {
                return null;
            }
            return _privacy ??= new PrivacyViewModel(Shell) { Lead = PolicyOnly ? "" : S.Format("setup.consent.text", ("name", Launcher.Profile.Name)) };
        }
    }

    // ── the server ──

    /// <summary>The whole address of the server the flow was opened for (with its scheme), while the box still shows it.</summary>
    private string? _pickedAddress;

    private string AddressToAsk => _pickedAddress is { } picked && Links.HostOf(picked) == _address ? picked : _address;

    public string Address
    {
        get => _address;
        set
        {
            if (Set(ref _address, (value ?? "").Trim()))
            {
                _probe = null; // the answer was about another address
                RaiseAll();
                CommandManager.InvalidateRequerySuggested();
            }
        }
    }

    public bool Probing => _probing;

    /// <summary>The server answered and is one of ours: Next saves it.</summary>
    public bool ProbeOk => _probe is { Ok: true };

    public bool HasProbe => _probe is not null && !_probing;

    public string ProbeTone => _probing ? "busy" : _probe is null ? "muted" : _probe.Ok ? "good" : "bad";

    public string ProbeText => _probing ? S["setup.server.asking"]
        : _probe is null ? ""
        : _probe.Ok ? CoreStrings.ProbeOk(_probe)
        : _probe.Message ?? CoreStrings.ProbeUnreachable;

    public string ProbeDetail => _probe is { Ok: true } ok
        ? string.Join(" · ", new[] { ok.Name, Links.HostOf(ok.Address) }.Where(t => !string.IsNullOrWhiteSpace(t)))
        : "";

    public IReadOnlyList<StatusLine> ProbeLines => _probing ? [new StatusLine(ProbeTone, ProbeText, ProbeDetail)]
        : _probe is null ? []
        : [new StatusLine(ProbeTone, ProbeText, ProbeDetail)];

    private async Task ProbeAsync()
    {
        if (_probing || _address.Length == 0)
        {
            return;
        }
        var asked = _address;
        _probing = true;
        _probe = null;
        RaiseAll();
        CommandManager.InvalidateRequerySuggested();
        var probe = await Launcher.ProbeServerAsync(AddressToAsk).ConfigureAwait(true);
        _probing = false;
        if (asked == _address)
        {
            _probe = probe;
        }
        RaiseAll();
        CommandManager.InvalidateRequerySuggested();
    }

    /// <summary>Connect from the address box (Enter, or OK on the on-screen keyboard).</summary>
    public void SubmitAddress() => RelayCommand.Async(ProbeAsync).Execute(null);

    // ── the account ──

    public string ServerShort => Links.HostOf(Launcher.Settings.Server);

    /// <summary>After signing in: the rules, unless this account accepted them already (here or in another game).</summary>
    private SetupStep AfterSignIn => Launcher.Profile.Consent ? SetupStep.Done : SetupStep.Consent;

    /// <summary>The browser is done and the account is here: the page moves on by itself.</summary>
    private void FollowSignIn()
    {
        if (_step != SetupStep.SignIn || Profile.Running)
        {
            return;
        }
        var signedIn = _signingIn && Launcher.Profile.SignedIn;
        _signingIn = false;
        if (signedIn)
        {
            Step = AfterSignIn;
        }
    }

    // ── done ──

    /// <summary>What is ready and what waits, with lights.</summary>
    public IReadOnlyList<StatusLine> Summary
    {
        get
        {
            var s = Launcher.Settings;
            var lines = new List<StatusLine>();
            if (Launcher.Profile.SignedIn)
            {
                lines.Add(new StatusLine("good", S.Format("setup.done.name", ("name", Launcher.Profile.Name)), S["setup.done.name_detail"]));
            }
            if (AccountOnly)
            {
                return lines;
            }
            if (Stage == GameStage.Ready && Launcher.Game.Install is { } install)
            {
                lines.Add(new StatusLine("good", S.Format("setup.done.game", ("name", Game.TargetName), ("version", install.Version ?? S["settings.game.unknown"]))));
            }
            else
            {
                lines.Add(new StatusLine("warn", S["setup.done.no_game"], StageProblem));
            }
            lines.Add(!Launcher.OnlineEnabled ? new StatusLine("muted", S["setup.done.offline"], S["setup.done.offline_detail"])
                : Launcher.Profile.SignedIn ? new StatusLine("good", S.Format("setup.done.online", ("server", ServerShort)))
                : new StatusLine("warn", S.Format("setup.done.online_no_profile", ("server", ServerShort)), S["setup.done.online_no_profile_detail"]));
            // how to come back here from the game: the player's overlay shortcut (Settings › Game)
            lines.Add(new StatusLine("muted", S.Format("setup.done.shortcut", ("shortcut", ShortcutText.Name(S, s.Ui.OverlayShortcut))), S["setup.done.shortcut_detail"]));
            return lines;
        }
    }

    public string DoneText => AccountOnly ? S["setup.done.account"]
        : Stage != GameStage.Ready ? S["setup.done.almost"]
        : Launcher.OnlineEnabled && Launcher.Profile.SignedIn ? S["setup.done.ready"]
        : S["setup.done.ready_offline"];

    // ── the two buttons under every page ──

    public string PrimaryLabel => _step switch
    {
        SetupStep.Game => GamePrimaryLabel,
        SetupStep.Consent when PolicyOnly => S["common.close"],
        SetupStep.Online => S["setup.online.go"],
        SetupStep.Server => ProbeOk ? S["common.next"] : S["setup.server.connect"],
        SetupStep.SignIn => Profile.Page switch
        {
            "code" => S["setup.sign_in.open_again"],
            "name" => Profile.Choosing ? S["setup.gamertag.go"] : "…",
            _ => Profile.Running ? "…" : S["setup.sign_in.go"],
        },
        SetupStep.Done => S[_connectOnly ? "common.close" : "setup.done.start"],
        _ => S["common.next"],
    };

    public bool CanPrimary => _step switch
    {
        SetupStep.Game => GameCanPrimary,
        SetupStep.Consent => PolicyOnly || Launcher.Profile is { Consent: true, Working: false },
        SetupStep.Server => !_probing && _address.Length > 0 && !Launcher.Session.Busy,
        SetupStep.SignIn => Profile.Page switch
        {
            "code" => true,
            "name" => Profile.Choosing && Profile.GamertagValid,
            _ => Profile.CanChange,
        },
        _ => true,
    };

    public string SecondaryLabel => S[_step == SetupStep.Online ? "setup.online.not_now" : _step == SetupStep.SignIn && Profile.Running ? "common.cancel" : "setup.later"];

    /// <summary>"Not Now" on the online question; "Later" where a step can wait (the game, the account); "Cancel" while signing in.</summary>
    public bool ShowSecondary => _step switch
    {
        SetupStep.Online => true,
        SetupStep.Game => GameCanWait,
        SetupStep.SignIn => IsFirstRun || Profile.Running,
        _ => false,
    };

    private async Task PrimaryAsync()
    {
        switch (_step)
        {
            case SetupStep.Game:
                await GamePrimaryAsync().ConfigureAwait(true);
                break;
            case SetupStep.Online:
                _goOnline = true;
                Step = SetupStep.Server;
                break;
            case SetupStep.Consent when PolicyOnly:
                Shell.GoBack(); // read, accepted or withdrawn: back to Settings › Online
                break;
            case SetupStep.Consent:
                Step = SetupStep.Done; // the switch on the page stored it
                break;
            case SetupStep.Server:
                if (_probe is not { Ok: true } probe)
                {
                    await ProbeAsync().ConfigureAwait(true);
                    break;
                }
                // Connect: the address becomes the server.
                await Shell.UpdateSettingsAsync(s => s with { Server = probe.Address }).ConfigureAwait(true);
                Profile.Refresh();
                if (_connectOnly && Launcher.Profile is { SignedIn: true, Consent: true })
                {
                    Shell.GoBack(); // nothing is left to ask
                    break;
                }
                Step = Launcher.Profile.SignedIn ? AfterSignIn : SetupStep.SignIn;
                break;
            case SetupStep.SignIn:
                switch (Profile.Page)
                {
                    case "code":
                        Profile.OpenPage();
                        break;
                    case "name":
                        Profile.Choose();
                        break;
                    default:
                        Profile.Start();
                        _signingIn = true;
                        break;
                }
                break;
            case SetupStep.Done when _connectOnly:
                Shell.GoBack();
                break;
            case SetupStep.Done:
                await FinishAsync().ConfigureAwait(true);
                break;
            default:
                Step = SetupStep.Game;
                break;
        }
    }

    private Task SecondaryAsync()
    {
        switch (_step)
        {
            case SetupStep.Online:
                _goOnline = Launcher.OnlineEnabled;
                Step = SetupStep.Done;
                break;
            case SetupStep.Game:
                Step = SetupStep.Online;
                break;
            case SetupStep.SignIn when Profile.Running:
                Profile.Cancel();
                break;
            case SetupStep.SignIn:
                Step = SetupStep.Done;
                break;
        }
        return Task.CompletedTask;
    }

    private async Task FinishAsync()
    {
        await Shell.UpdateSettingsAsync(s => s with { Ui = s.Ui with { SetupDone = true } }).ConfigureAwait(true);
        Shell.GoHome();
    }

    public override IReadOnlyList<Hint> Hints
    {
        get
        {
            var hints = new List<Hint>();
            if (_connectOnly || StepIndex > 0)
            {
                hints.Add(new Hint(PadButton.B, S["hint.back"]));
            }
            hints.Add(new Hint(PadButton.A, S["hint.ok"]));
            return hints;
        }
    }

    public override bool OnButton(PadButton button)
    {
        return button is PadButton.Start; // no Settings from inside the flow: it would be a way around it
    }

    public override void OnEnter()
    {
        Profile.Refresh();
        Game.Refresh();
        EnterStep();
    }

    public override void OnLeave()
    {
        FollowLan(false);
        if (Profile.Running)
        {
            Profile.Cancel();
        }
    }

    public override void OnStateChanged()
    {
        Profile.Refresh();
        Game.Refresh();
        FollowGame();
        FollowSignIn();
        _privacy?.OnStateChanged();
        base.OnStateChanged();
        RefreshHints();
        CommandManager.InvalidateRequerySuggested();
    }

    public override bool OnBack()
    {
        var path = Path;
        var at = StepIndex;
        if (_step == SetupStep.SignIn && Profile.Running)
        {
            Profile.Cancel();
            return true;
        }
        if (_connectOnly && _step == SetupStep.Done)
        {
            return false;
        }
        if (at <= 0)
        {
            return !_connectOnly; // the welcome cannot be left with B; the connect pages go back to Settings
        }
        var back = path[at - 1];
        // Pages that have nothing to ask any more are passed over: a consent already given, an account already there.
        if (back == SetupStep.Consent && Launcher.Profile.Consent)
        {
            back = SetupStep.SignIn;
        }
        if (back == SetupStep.SignIn && Launcher.Profile.SignedIn)
        {
            if (_connectOnly)
            {
                return false; // signed in already: B leaves the pages (the server is changed from Settings)
            }
            back = SetupStep.Server;
        }
        Step = back;
        return true;
    }

    private void EnterStep()
    {
        FollowLan(_step == SetupStep.Server);
        if (_step == SetupStep.Game)
        {
            EnterGame();
        }
        else if (_step == SetupStep.SignIn)
        {
            Profile.Refresh();
        }
    }

    /// <summary>For the screenshot harness (<c>--step server=play.example.net</c>): that page, with what was typed on it.</summary>
    public void JumpTo(string step)
    {
        ArgumentNullException.ThrowIfNull(step);
        var (name, arg) = step.Split('=', 2) is [var n, var a] ? (n, a) : (step, "");
        if (!Enum.TryParse<SetupStep>(name, ignoreCase: true, out var to))
        {
            return;
        }
        _goOnline |= to is SetupStep.Consent or SetupStep.Server or SetupStep.SignIn || Launcher.OnlineEnabled;
        Step = to;
        if (arg.Length == 0)
        {
            return;
        }
        switch (to)
        {
            case SetupStep.Consent:
                if (arg is "1" or "yes")
                {
                    RelayCommand.Async(() => Launcher.SetConsentAsync(true)).Execute(null);
                }
                break;
            case SetupStep.Server:
                Address = arg;
                SubmitAddress();
                break;
        }
    }

    internal static string Minutes(Strings s, TimeSpan left) => left.TotalMinutes >= 1.5
        ? s.Format("update.minutes_left", ("n", Math.Round(left.TotalMinutes).ToString(CultureInfo.CurrentCulture)))
        : s.Format("update.seconds_left", ("n", Math.Max(1, Math.Round(left.TotalSeconds)).ToString(CultureInfo.CurrentCulture)));

    internal static string Bytes(long bytes) => CoreStrings.Size(bytes);
}
