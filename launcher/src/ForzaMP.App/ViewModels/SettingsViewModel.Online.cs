// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-or-later; see LICENSE.
using System.Windows.Input;
using ForzaMP.App.Input;
using ForzaMP.Core;

using CoreStrings = ForzaMP.Core.Strings;

namespace ForzaMP.App.ViewModels;

/// <summary>
/// Settings › Online (what Profile, Server and Privacy were), and Settings › Profile's local name.
/// Offline: "Online is off" and Connect to a Server, which is the welcome flow's online part
/// (consent, server, register, PIN) as a page of its own. Online: the server and its status, the
/// profile on it with its PIN (masked), Disconnect, the consent, and deleting the profile there.
/// </summary>
public sealed partial class SettingsViewModel
{
    private string? _localName;

    private void InitOnline()
    {
        ConnectCommand = new RelayCommand(() => Shell.Navigate(SetupViewModel.Connect(Shell)), () => !Busy);
        HostOnlineCommand = new RelayCommand(() => Shell.Navigate(new HostServerViewModel(Shell)));
        PrivacyCommand = new RelayCommand(() => Shell.Navigate(SetupViewModel.PrivacyPolicy(Shell)));
        DisconnectCommand = RelayCommand.Async(DisconnectAsync, () => !Busy && OnlineEnabled);
        ReportCommand = new RelayCommand(() => Shell.Navigate(new ReportViewModel(Shell)), () => ReportViewModel.Allowed(Launcher));
        OnlineCommand = new RelayCommand(Shell.ConfigureOnline);
    }

    public bool IsOnlinePane => _category.Key == Routes.OnlineCategory;

    /// <summary>"Online is off": no server is set. A friend's address, or hosting one from this PC.</summary>
    public bool ShowOnlineOff => OnlineLocked;

    /// <summary>"Host online" (PLAYER_HOSTED.md §4.1): Settings › Servers › Host online.</summary>
    public ICommand HostOnlineCommand { get; private set; } = null!;

    /// <summary>The privacy page (the welcome flow's own, alone): the policy of the server in use and its acceptance.</summary>
    public ICommand PrivacyCommand { get; private set; } = null!;

    /// <summary>
    /// The server row's small line: "ONLINE · 12/32 PLAYERS · 3 in queue · its name", and under it what the server
    /// said when something is wrong. (The seats are in the status itself: no second line repeats them.)
    /// </summary>
    public string ServerSummary
    {
        get
        {
            var server = Launcher.Server;
            var parts = new List<string> { ServerStatus };
            if (server.State == ServerState.Online && server.Queued > 0)
            {
                parts.Add(S.Format("servers.queued", ("n", server.Queued.ToString(System.Globalization.CultureInfo.CurrentCulture))));
            }
            if (!string.IsNullOrWhiteSpace(server.Name) && !string.Equals(server.Name, ServerShort, StringComparison.OrdinalIgnoreCase))
            {
                parts.Add(server.Name);
            }
            var line = string.Join(" · ", parts);
            return string.IsNullOrWhiteSpace(server.Message) ? line : line + "\n" + server.Message;
        }
    }

    /// <summary>Settings › Online › Report Abuse (ReportViewModel): for a registered player who confirmed their age.</summary>
    public ICommand ReportCommand { get; private set; } = null!;

    /// <summary>Under the row: why it is closed, the report that waits, else what a report is.</summary>
    public string ReportCaption => !ReportViewModel.Allowed(Launcher) ? S["settings.report.gate"]
        : ReportViewModel.WaitingText(Launcher, S) is { Length: > 0 } waiting ? waiting
        : S["settings.report.caption"];

    public string TypeAddressLabel => S["settings.online.connect"];

    /// <summary>Signed in, and the server holds no consent for its current policy.</summary>
    public bool ConsentNeeded => Registered && !Launcher.Settings.AdultConsent;

    /// <summary>The Privacy Policy row's mark: this server holds the profile's consent.</summary>
    public bool PrivacyAccepted => PrivacyViewModel.IsAccepted(Launcher);

    /// <summary>Under the row: what it opens; or that this server waits for the consent (given on that page).</summary>
    public string PrivacyCaption => S[ConsentNeeded ? "settings.privacy.review_caption" : "settings.privacy.policy_caption"];

    // ── Online ──

    /// <summary>The server in use, without its scheme ("play.example.net").</summary>
    public string ServerShort => ProfileForm.HostOf(Launcher.Settings.Server);

    /// <summary>The server asked for last (to connect again in one step), when offline.</summary>
    public string LastServer => Launcher.SavedServers.Count > 0 ? ProfileForm.HostOf(Launcher.SavedServers[^1].Address) : "";

    public string ConnectCaption => LastServer.Length > 0 ? S.Format("settings.online.connect_again", ("server", LastServer)) : S["settings.online.connect_caption"];

    /// <summary>Connected and registered: the profile card with its PIN.</summary>
    public bool Registered => OnlineEnabled && Profile.SignedIn;

    /// <summary>Connected, no profile on that server yet (or another gamertag is being entered): the register form.</summary>
    public bool NeedsProfile => OnlineEnabled && Profile.ShowEntry;

    /// <summary>The consent was taken back while connected: nothing reaches the server until it is given again.</summary>
    public bool ConsentMissing => OnlineEnabled && !Launcher.Settings.AdultConsent;

    public ICommand ConnectCommand { get; private set; } = null!;

    public ICommand DisconnectCommand { get; private set; } = null!;

    /// <summary>Settings › Online, from Settings › Profile.</summary>
    public ICommand OnlineCommand { get; private set; } = null!;

    /// <summary>Disconnect = no server: presence ends, online is locked again; the name stays and the PIN is kept for that server.</summary>
    private async Task DisconnectAsync()
    {
        var server = ServerShort;
        if (await Shell.ConfirmAsync(
                S["settings.online.disconnect_title"],
                S.Format("settings.online.disconnect_body", ("server", server)),
                S["settings.online.disconnect"]).ConfigureAwait(true))
        {
            Profile.PinRevealed = false;
            await Shell.UpdateSettingsAsync(s => s with { Server = "" }).ConfigureAwait(true);
        }
    }

    // ── Profile: the local name ──

    /// <summary>
    /// The player's name on this device. Free to change while offline; with a profile on a server it
    /// is that gamertag, changed in Online (a PIN belongs to one name).
    /// </summary>
    public string LocalName
    {
        get => _localName ?? Launcher.Settings.Name;
        set
        {
            var clean = new string([.. (value ?? "").Where(c => !char.IsWhiteSpace(c)).Take(16)]);
            _localName = clean;
            if (Links.ValidName(clean) && CanEditLocalName && clean != Launcher.Settings.Name)
            {
                Save(s => s with { Name = clean });
            }
            Raise();
            Raise(nameof(LocalNameNote));
            Raise(nameof(LocalNameIsError));
        }
    }

    public bool CanEditLocalName => !Busy && !Registered;

    public bool LocalNameIsError => LocalName.Length > 0 && !Links.ValidName(LocalName);

    public string LocalNameNote => LocalNameIsError ? CoreStrings.NameRule
        : Registered ? S.Format("settings.profile.local_registered", ("server", ServerShort))
        : OnlineEnabled ? S["settings.profile.local_online"]
        : S["settings.profile.local_note"];

    public string LocalNameShown => Launcher.Settings.Name.Length > 0 ? Launcher.Settings.Name : S["settings.profile.local_none"];

    // ── the PIN's button (X) while its card is on screen ──

    private bool PinOnScreen => IsOnlinePane && Registered;

    private Hint? PinHintNow => PinOnScreen ? PinHint.For(S, Profile.PinRevealed) : null;

    private bool TogglePin(PadButton button)
    {
        if (button != PadButton.X || !PinOnScreen)
        {
            return false;
        }
        Profile.PinRevealed = !Profile.PinRevealed;
        RefreshHints();
        return true;
    }
}
