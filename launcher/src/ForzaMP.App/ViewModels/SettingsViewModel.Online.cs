// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-or-later; see LICENSE.
using System.Windows.Input;
using ForzaMP.Core;

namespace ForzaMP.App.ViewModels;

/// <summary>
/// Settings › Online. Offline: "Online is off" and Connect to a Server, which is the welcome flow's online part
/// (server, sign in, the rules) as a page of its own. Online: the server and its status, Disconnect, the privacy policy,
/// reports. The player's account is Settings › Profile (<see cref="AccountForm"/>).
/// </summary>
public sealed partial class SettingsViewModel
{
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

    /// <summary>The privacy page (the welcome flow's own, alone): the policy and its acceptance.</summary>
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

    /// <summary>Settings › Online › Report Abuse (ReportViewModel): for a signed-in player who accepted the rules.</summary>
    public ICommand ReportCommand { get; private set; } = null!;

    /// <summary>Under the row: why it is closed, the report that waits, else what a report is.</summary>
    public string ReportCaption => !ReportViewModel.Allowed(Launcher) ? S["settings.report.gate"]
        : ReportViewModel.WaitingText(Launcher, S) is { Length: > 0 } waiting ? waiting
        : S["settings.report.caption"];

    public string TypeAddressLabel => S["settings.online.connect"];

    /// <summary>Signed in, and the privacy policy as it is now was not accepted.</summary>
    public bool ConsentNeeded => Profile.SignedIn && !Launcher.Profile.Consent;

    /// <summary>The Privacy Policy row's mark: the account accepted it.</summary>
    public bool PrivacyAccepted => PrivacyViewModel.IsAccepted(Launcher);

    /// <summary>Under the row: what it opens; or that online play waits for the consent (given on that page).</summary>
    public string PrivacyCaption => S[ConsentNeeded ? "settings.privacy.review_caption" : "settings.privacy.policy_caption"];

    // ── Online ──

    /// <summary>The server in use, without its scheme ("play.example.net").</summary>
    public string ServerShort => Links.HostOf(Launcher.Settings.Server);

    /// <summary>The server asked for last (to connect again in one step), when offline.</summary>
    public string LastServer => Links.HostOf(Launcher.LastServer);

    public string ConnectCaption => LastServer.Length > 0 ? S.Format("settings.online.connect_again", ("server", LastServer)) : S["settings.online.connect_caption"];

    public ICommand ConnectCommand { get; private set; } = null!;

    public ICommand DisconnectCommand { get; private set; } = null!;

    /// <summary>Settings › Online, from Settings › Profile.</summary>
    public ICommand OnlineCommand { get; private set; } = null!;

    /// <summary>Disconnect = no server: presence ends, online is locked again; the account stays.</summary>
    private async Task DisconnectAsync()
    {
        var server = ServerShort;
        if (await Shell.ConfirmAsync(
                S["settings.online.disconnect_title"],
                S.Format("settings.online.disconnect_body", ("server", server)),
                S["settings.online.disconnect"]).ConfigureAwait(true))
        {
            await Shell.UpdateSettingsAsync(s => s with { Server = "" }).ConfigureAwait(true);
        }
    }
}
