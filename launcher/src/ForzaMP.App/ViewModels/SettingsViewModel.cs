// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-or-later; see LICENSE.
using System.Globalization;
using System.IO;
using System.Windows.Input;
using ForzaMP.App.Controls;
using ForzaMP.Core;

using CoreStrings = ForzaMP.Core.Strings;

namespace ForzaMP.App.ViewModels;

/// <summary>
/// Settings: categories at the left, the chosen one's rows at the right. Everything the Rust
/// window's SETTINGS modal and PLAYER card could change is here (rust/client/src/gui.rs is the
/// reference for every rule and text). A change is saved at once (<c>SaveSettingsAsync</c>);
/// what the old window disabled while playing is disabled while <c>Session.Busy</c>.
/// Settings › Online (with its Report Abuse row, a page of its own: ReportViewModel) in SettingsViewModel.Online.cs.
/// </summary>
public sealed partial class SettingsViewModel : PageViewModel
{
    private CategoryEntry _category;
    private bool _savingLogs;

    public SettingsViewModel(ShellViewModel shell)
        : base(shell)
    {
        Categories =
        [
            new CategoryEntry("profile", S["settings.profile"]),
            new CategoryEntry(Routes.OnlineCategory, S["settings.online"]), // the server, the profile on it, privacy (SettingsViewModel.Online.cs)
            new CategoryEntry(ServersCategory, S["settings.servers"]), // the servers this player manages, hosting from this PC (SettingsViewModel.Servers.cs)
            new CategoryEntry("game", S["settings.game"]),
            new CategoryEntry("notifications", S["settings.notifications"]),
            new CategoryEntry("appearance", S["settings.appearance"], SeparatorBefore: true),
            new CategoryEntry("updates", S["settings.updates"]),
            new CategoryEntry("support", S["settings.support"]),
            new CategoryEntry("about", S["settings.about"]),
        ];
        _category = Categories[0];
        Profile = new ProfileForm(shell);
        Game = new GameForm(shell);
        Game.Refresh();

        SeatCommand = RelayCommand.Async(PickSeatAsync, () => !Busy);
        TestToastCommand = new RelayCommand(Launcher.ShowTestToast);
        GuideCommand = new RelayCommand(() => Links.Open(Shell, CoreStrings.GuideUrl));
        IssuesCommand = new RelayCommand(() => Links.Open(Shell, Links.Issues));
        RepoCommand = new RelayCommand(() => Links.Open(Shell, Links.Repo));
        RuntimeRepoCommand = new RelayCommand(() => Links.Open(Shell, RuntimeRepoUrl));
        RuntimeCreatorCommand = new RelayCommand(() => Links.Open(Shell, RuntimeCreatorUrl));
        RuntimeLicenseCommand = new RelayCommand(() => Links.Open(Shell, RuntimeLicenseUrl));
        RuntimeSourceCommand = new RelayCommand(() => Links.Open(Shell, RuntimeSourceUrl));
        WhatsNewCommand = new RelayCommand(() => Shell.Navigate(new WhatsNewViewModel(Shell)));
        ThemeCommand = RelayCommand.Async(() => Shell.SetThemeAsync(Shell.IsDark ? "light" : "dark"));
        ContrastCommand = RelayCommand.Async(PickContrastAsync);
        LanguageCommand = RelayCommand.Async(Shell.PickLanguageAsync);
        CheckUpdateCommand = RelayCommand.Async(() => Launcher.CheckForUpdatesAsync(), () => Launcher.Update.State is not (UpdateState.Checking or UpdateState.Downloading or UpdateState.Restarting));
        UpdateCommand = new RelayCommand(Shell.ShowUpdateModal);
        SaveLogsCommand = RelayCommand.Async(SaveLogsAsync, () => !_savingLogs);
        FoundBugCommand = RelayCommand.Async(Shell.ReportBugAsync);
        ConfigureOnlineCommand = new RelayCommand(Shell.ConfigureOnline);
        InitGameSettings();
        InitOnline();
        InitManaged();
        Profile.PropertyChanged += (_, e) =>
        {
            if (e.PropertyName == nameof(ProfileForm.PinRevealed))
            {
                RefreshHints(); // the eye was pressed: X now says the other thing
            }
        };
    }

    /// <summary>The fixed categories, and one per page of the game's own settings (SettingsViewModel.GameSettings.cs).</summary>
    public System.Collections.ObjectModel.ObservableCollection<CategoryEntry> Categories { get; }

    public CategoryEntry Category
    {
        get => _category;
        set
        {
            if (value is not null && Set(ref _category, value))
            {
                FollowManaged(true);
                SyncGameRows();
                RaiseAll();
                RefreshHints();
            }
        }
    }

    /// <summary>The pane to show ("gs" for every page of the game's own settings).</summary>
    public string CategoryKey => IsGameSettings ? "gs" : _category.Key;

    /// <summary>A server is set (Settings › Online).</summary>
    public bool OnlineEnabled => Launcher.OnlineEnabled;

    public bool OnlineLocked => !OnlineEnabled;

    /// <summary>The button of every locked place: Settings › Online.</summary>
    public ICommand ConfigureOnlineCommand { get; }

    /// <summary>Opens on a category (<c>Shell.Navigate(new SettingsViewModel(Shell).At("game"))</c>).</summary>
    public SettingsViewModel At(string key)
    {
        if (Categories.FirstOrDefault(c => c.Key == key) is { } entry)
        {
            Category = entry;
        }
        return this;
    }

    public ProfileForm Profile { get; }

    public GameForm Game { get; }

    /// <summary>Playing (or starting): the Rust window disabled the gamertag, the server and the game folder then.</summary>
    public bool Busy => Launcher.Session.Busy;

    public bool NotBusy => !Busy;

    public string BusyNote => Busy ? S["settings.busy"] : "";

    private void Save(Func<LauncherSettings, LauncherSettings> change) =>
        RelayCommand.Async(() => Shell.UpdateSettingsAsync(change)).Execute(null);

    public override void OnEnter()
    {
        Profile.Refresh();
        Game.Refresh();
        FollowManaged(true);
    }

    public override void OnLeave()
    {
        FollowManaged(false);
        FlushGameRows();
    }

    public override void OnStateChanged()
    {
        if (_localName == Launcher.Settings.Name)
        {
            _localName = null; // saved: the box follows the settings again
        }
        Profile.Refresh();
        Game.Refresh();
        SyncManaged();
        SyncGameCategories();
        base.OnStateChanged();
        RefreshHints();
        CommandManager.InvalidateRequerySuggested();
    }

    // ── game: advanced ──

    public string SeatName => Launcher.Settings.Seat == SeatMode.Online ? S["settings.game.seat_online"] : S["settings.game.seat_start"];

    public ICommand SeatCommand { get; }

    private async Task PickSeatAsync()
    {
        var picked = await Choice.AskAsync(Shell, S["settings.game.seat"], S["settings.game.seat_body"],
        [
            new ChoiceOption("start", S["settings.game.seat_start"], S["settings.game.seat_start_caption"]),
            new ChoiceOption("online", S["settings.game.seat_online"], S["settings.game.seat_online_caption"]),
        ], Launcher.Settings.Seat == SeatMode.Online ? "online" : "start").ConfigureAwait(true);
        if (picked is not null)
        {
            await Shell.UpdateSettingsAsync(s => s with { Seat = picked == "online" ? SeatMode.Online : SeatMode.Start }).ConfigureAwait(true);
        }
    }

    /// <summary>A command that starts the game instead of azimuth.exe ("" = the launcher starts it itself).</summary>
    public string LaunchCommandText
    {
        get => Launcher.Settings.LaunchCommand;
        set => Save(s => s with { LaunchCommand = (value ?? "").Trim() });
    }

    /// <summary>The port of the local API the game calls (1..65535).</summary>
    public string LocalPortText
    {
        get => Launcher.Settings.LocalPort.ToString(CultureInfo.InvariantCulture);
        set
        {
            if (int.TryParse(value, NumberStyles.None, CultureInfo.InvariantCulture, out var port) && port is >= 1 and <= 65535)
            {
                Save(s => s with { LocalPort = port });
            }
            else
            {
                Raise(); // not a port: the box shows the saved one again
            }
        }
    }

    // ── notifications and background ──

    public bool NotifyOnline
    {
        get => Launcher.Settings.Background.NotifyOnline;
        set => Save(s => s with { Background = s.Background with { NotifyOnline = value } });
    }

    public bool NotifyPlaying
    {
        get => Launcher.Settings.Background.NotifyPlaying;
        set => Save(s => s with { Background = s.Background with { NotifyPlaying = value } });
    }

    public bool NotifyRequests
    {
        get => Launcher.Settings.Background.NotifyRequests;
        set => Save(s => s with { Background = s.Background with { NotifyRequests = value } });
    }

    /// <summary>No system tray in Steam Deck Game Mode: closing quits there.</summary>
#pragma warning disable CA1822 // XAML binds to instance properties
    public bool HasTray => !Links.GameMode;
#pragma warning restore CA1822

    public bool CloseToTray
    {
        get => Launcher.Settings.Background.CloseToTray;
        set => Save(s => s with { Background = s.Background with { CloseToTray = value } });
    }

    public string TrayCaption => HasTray ? S["settings.background.caption"] : S["settings.background.no_tray"] + "\n" + S["settings.background.caption"];

    /// <summary>Under Wine / Proton the registry's Run key starts nothing: Steam starts the launcher there.</summary>
#pragma warning disable CA1822 // XAML binds to instance properties
    public bool CanStartWithSystem => !Links.IsWine;

    public bool IsWine => Links.IsWine;
#pragma warning restore CA1822

    public bool StartWithSystem
    {
        get => Launcher.Settings.Background.StartWithSystem;
        set => Save(s => s with { Background = s.Background with { StartWithSystem = value } });
    }

    public ICommand TestToastCommand { get; }

    // ── server (its address is chosen in the connect flow: SettingsViewModel.Online.cs) ──

    public string ServerStatus => CoreStrings.ServerPill(Launcher.Server);

    public string ServerTone => Launcher.Server.State switch
    {
        ServerState.Online => "good",
        ServerState.Offline => "bad",
        ServerState.Checking => "busy",
        _ => "muted",
    };

    // ── appearance ──

    public string ThemeName => Shell.IsDark ? S["settings.theme_dark"] : S["settings.theme_light"];

    public ICommand ThemeCommand { get; }

    /// <summary>How far cards, rows and the dock stand from the background (Themes/Palette.cs).</summary>
    public string ContrastName => S["settings.contrast." + Shell.Contrast];

    public ICommand ContrastCommand { get; }

    private async Task PickContrastAsync()
    {
        var options = Themes.Palette.Steps.Select(step => new ChoiceOption(step, S["settings.contrast." + step])).ToList();
        if (await Choice.AskAsync(Shell, S["settings.contrast"], S["settings.contrast.caption"], options, Shell.Contrast).ConfigureAwait(true) is { } picked)
        {
            await Shell.SetContrastAsync(picked).ConfigureAwait(true);
            Raise(nameof(ContrastName));
        }
    }

    public bool Fullscreen
    {
        get => Shell.IsFullscreen;
        set => RelayCommand.Async(() => Shell.SetFullscreenAsync(value)).Execute(null);
    }

    /// <summary>The saved language in its own name, or "System default" (the selector and the switch itself: ShellViewModel.Language.cs).</summary>
    public string LanguageName => Shell.LanguageName;

    public string LanguageCaption => Shell.LanguageSetting.Length == 0
        ? S.Format("settings.language.system_caption", ("name", ShellViewModel.SystemLanguageName))
        : S["settings.language.caption"];

    public ICommand LanguageCommand { get; }

    /// <summary>The language changed: Settings again, on the same category.</summary>
    public override PageViewModel? Recreate() => new SettingsViewModel(Shell).At(_category.Key);

    // ── updates ──

    public string VersionText => Launcher.Version;

    public string UpdateStatus => Launcher.Update.Status;

    public bool UpdateBusy => Launcher.Update.State is UpdateState.Checking or UpdateState.Downloading or UpdateState.Restarting;

    public bool UpdateAvailable => Launcher.Update.State is UpdateState.Available or UpdateState.Downloading or UpdateState.ReadyToInstall or UpdateState.Failed && Launcher.Update.AvailableVersion is not null;

    public string UpdateInstallLabel => S.Format(Launcher.Update.State == UpdateState.ReadyToInstall ? "settings.updates.ready" : "settings.updates.install", ("version", Launcher.Update.AvailableVersion ?? ""));

    public string UpdateNotes => Launcher.Update.Notes ?? "";

    public ICommand CheckUpdateCommand { get; }

    public ICommand UpdateCommand { get; }

    // ── support ──

    public ICommand SaveLogsCommand { get; }

    /// <summary>"Found a bug?": the report flow (a zip on the Desktop, the GitHub issue opened with the details).</summary>
    public ICommand FoundBugCommand { get; }

    public ICommand IssuesCommand { get; }

    public ICommand GuideCommand { get; }

    public ICommand RepoCommand { get; }

    /// <summary>Whose work the game's runtime is (About's runtime rows), when the target pins one; null otherwise.</summary>
    private ForzaMP.Core.Targets.RuntimeCredit? RuntimeCredit => Launcher.Runtime.Credit;

    public bool HasRuntimeCredit => RuntimeCredit is not null;

    public string RuntimeRepoUrl => RuntimeCredit?.ProjectUrl.AbsoluteUri ?? "";

    public string RuntimeCreatorUrl => RuntimeCredit?.AuthorUrl?.AbsoluteUri ?? RuntimeRepoUrl;

    /// <summary>The creator's GitHub name, from their page's address.</summary>
    public string RuntimeCreatorHandle => RuntimeCredit?.AuthorUrl?.AbsolutePath.Trim('/') ?? "";

    public string RuntimeLicenseUrl => RuntimeCredit?.LicenseUrl?.AbsoluteUri ?? RuntimeRepoUrl;

    public string RuntimeLicense => RuntimeCredit?.License ?? "";

    /// <summary>The source of the exact build ForzaMP installs (the pinned tag): MIT and GPL both want it reachable.</summary>
    public string RuntimeSourceUrl => RuntimeCredit?.SourceUrl.AbsoluteUri ?? "";

    public ICommand RuntimeRepoCommand { get; }

    public ICommand RuntimeCreatorCommand { get; }

    public ICommand RuntimeLicenseCommand { get; }

    public ICommand RuntimeSourceCommand { get; }

    /// <summary>The What's New page (the launcher's changelog), also from Settings › Updates.</summary>
    public ICommand WhatsNewCommand { get; }

    public string StarsText => Launcher.GitHubStars > 0 ? S.Format("settings.support.stars", ("n", Launcher.GitHubStars.ToString("N0", CultureInfo.CurrentCulture))) : "";

    /// <summary>The Rust window's SAVE LOGS FOR A BUG REPORT: a zip without PIN or ticket, then the folder it is in.</summary>
    private async Task SaveLogsAsync()
    {
        _savingLogs = true;
        var progress = Shell.ShowProgress(S["settings.support.saving"], S["settings.support.logs_caption"]);
        string zip;
        try
        {
            zip = await Launcher.SaveBugReportAsync().ConfigureAwait(true);
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException or LauncherException)
        {
            progress.Close();
            _savingLogs = false;
            await Shell.MessageAsync(S["settings.support.failed"], e.Message).ConfigureAwait(true);
            return;
        }
        progress.Close();
        _savingLogs = false;
        if (await Shell.ConfirmAsync(CoreStrings.LogsSavedTitle, CoreStrings.Saved(zip) + "\n\n" + S["settings.support.saved_body"], S["settings.support.open_folder"], S["common.close"]).ConfigureAwait(true))
        {
            Links.ShowInFolder(zip);
        }
    }
}
