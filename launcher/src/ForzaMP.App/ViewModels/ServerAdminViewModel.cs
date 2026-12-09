// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-or-later; see LICENSE.
using System.Collections.ObjectModel;
using System.Globalization;
using System.Windows.Input;
using ForzaMP.App.Controls;
using ForzaMP.App.Input;
using ForzaMP.Core.Servers;

using CoreStrings = ForzaMP.Core.Strings;

namespace ForzaMP.App.ViewModels;

/// <summary>One line of a list on a server's pages (a player, a ban, a report, a backup, an address to share).</summary>
public sealed class AdminItemRow(string key, string title, string detail, string tone, ICommand command, string icon = "Icon.User", string value = "")
{
    public string Key { get; } = key;

    public string Title { get; } = title;

    public string Detail { get; } = detail;

    /// <summary>good, warn, bad, muted.</summary>
    public string Tone { get; } = tone;

    public string Icon { get; } = icon;

    public string Value { get; } = value;

    public ICommand Command { get; } = command;
}

/// <summary>A log line as the Logs pane draws it.</summary>
public sealed record LogRow(string Time, string Level, string Text, string Tone);

/// <summary>
/// One managed server's pages (Settings › Servers › a server), in the Settings page's pattern: the pages at the left
/// (Overview, Players, Reports, Settings, Privacy, Logs, Backups), the chosen one at the right. Every call goes through
/// <c>ILauncher.ServerAdmin</c> (Core's AdminClient). A page reads what it shows when it is opened; Overview follows the
/// status every few seconds; Logs is a live long-poll while it is open and following.
/// </summary>
public sealed partial class ServerAdminViewModel : PageViewModel, IDisposable
{
    private CategoryEntry _category;
    private string? _note;
    private bool _noteIsError;
    private bool _entered;
    private ReachabilityResult? _reach;
    private bool _testing;

    public ServerAdminViewModel(ShellViewModel shell, string id)
        : base(shell)
    {
        Id = id;
        Categories =
        [
            new CategoryEntry("overview", S["srvadmin.page.overview"]),
            new CategoryEntry("players", S["srvadmin.page.players"]),
            new CategoryEntry("reports", S["srvadmin.page.reports"]),
            new CategoryEntry("settings", S["srvadmin.page.settings"]),
            new CategoryEntry("privacy", S["srvadmin.page.privacy"]),
            new CategoryEntry("logs", S["srvadmin.page.logs"]),
            new CategoryEntry("backups", S["srvadmin.page.backups"]),
        ];
        _category = Categories[0];
        TestCommand = RelayCommand.Async(TestAsync, () => !_testing && Online);
        RestartCommand = RelayCommand.Async(RestartAsync, () => Online);
        StopCommand = RelayCommand.Async(StopAsync, () => Online);
        StartCommand = RelayCommand.Async(StartAsync, () => CanStart);
        RemoveCommand = RelayCommand.Async(RemoveAsync, () => View?.Removable == true);
        FirewallCommand = RelayCommand.Async(FirewallAsync);
        InitPanes();
        SyncShares();
    }

    public string Id { get; }

    public ObservableCollection<CategoryEntry> Categories { get; }

    public CategoryEntry Category
    {
        get => _category;
        set
        {
            if (value is not null && Set(ref _category, value))
            {
                SetNote(null, false);
                Raise(nameof(CategoryKey));
                RefreshHints();
                _ = OpenPaneAsync();
            }
        }
    }

    public string CategoryKey => _category.Key;

    /// <summary>Opens on a page (<c>--server-page players</c>).</summary>
    public ServerAdminViewModel At(string key)
    {
        if (Categories.FirstOrDefault(c => c.Key == key) is { } entry)
        {
            Category = entry;
        }
        return this;
    }

    public override PageViewModel? Recreate() => new ServerAdminViewModel(Shell, Id).At(_category.Key);

    public override IReadOnlyList<Hint> Hints => CategoryKey == "logs"
        ? [new Hint(PadButton.X, LogsFollowing ? S["srvadmin.logs.pause"] : S["srvadmin.logs.follow"]), new Hint(PadButton.B, S["hint.back"]), new Hint(PadButton.A, S["hint.ok"])]
        : CategoryKey is "players" or "reports" or "backups" or "overview"
            ? [new Hint(PadButton.X, S["srvadmin.refresh"]), new Hint(PadButton.B, S["hint.back"]), new Hint(PadButton.A, S["hint.ok"])]
            : [new Hint(PadButton.B, S["hint.back"]), new Hint(PadButton.A, S["hint.ok"])];

    public override bool OnButton(PadButton button)
    {
        if (button != PadButton.X)
        {
            return false;
        }
        if (CategoryKey == "logs")
        {
            LogsFollowing = !LogsFollowing;
            return true;
        }
        _ = OpenPaneAsync();
        return true;
    }

    public override void OnEnter()
    {
        if (!_entered)
        {
            _entered = true;
            Launcher.ServerAdmin.Follow(true);
        }
        _ = OpenPaneAsync();
    }

    public override void OnLeave()
    {
        if (_entered)
        {
            _entered = false;
            Launcher.ServerAdmin.Follow(false);
        }
        StopLogs();
    }

    public override void OnStateChanged()
    {
        SyncShares();
        base.OnStateChanged();
        CommandManager.InvalidateRequerySuggested();
    }

    // ── the server as the list knows it ──

    public ManagedServerView? View => Launcher.ServerAdmin.Servers.FirstOrDefault(v => v.Id == Id);

    private AdminStatus? Status => View?.Status;

    public bool Online => View?.State == ManagedState.Online;

    public string Title => View?.Name ?? S["srvadmin.gone"];

    public string Icon => View?.IsLocal == true ? "Icon.Computer" : "Icon.Globe";

    public string StateText => View is { } v ? ServerAdminText.State(S, v.State) : S["srvadmin.gone"];

    public string Tone => View is { } v ? ServerAdminText.Tone(v.State) : "bad";

    public string Address => View is { IsLocal: true } v ? S["srvadmin.this_pc"] + " · " + v.Address : View?.Address ?? "";

    public string ViewNote => View?.Note ?? "";

    public bool IsLocal => View?.IsLocal == true;

    public bool IsRemote => View is { IsLocal: false };

    public bool PlainHttp => View?.PlainHttp == true;

    public bool CanStart => View is { IsLocal: true, State: ManagedState.Stopped } v
        && string.Equals(v.DataFolder, Launcher.ServerAdmin.Host.DataFolder, StringComparison.OrdinalIgnoreCase)
        && Launcher.ServerAdmin.Host.HasProgram;

    public bool HasStatus => Status is not null;

    /// <summary>"Version 4.0.0 · protocol 1 · up 3 h 12 min".</summary>
    public string VersionLine => Status is { } s
        ? S.Format("srvadmin.ov.version", ("version", s.Version), ("protocol", S.Number(s.Protocol)))
          + (s.StartedAt is { } at && Online ? " · " + S.Format("srvadmin.ov.uptime", ("time", Uptime(DateTimeOffset.UtcNow - at))) : "")
        : "";

    private string Uptime(TimeSpan up) => up.TotalHours >= 24
        ? S.Format("srvadmin.ov.days", ("d", S.Number((long)up.TotalDays)), ("h", S.Number(up.Hours)))
        : up.TotalMinutes >= 60
            ? S.Format("srvadmin.ov.hours", ("h", S.Number((long)up.TotalHours)), ("m", S.Number(up.Minutes)))
            : S.Format("srvadmin.ov.minutes", ("m", S.Number(Math.Max(0, (long)up.TotalMinutes))));

    public string PlayersLine => Status is { } s
        ? S.Format("srvadmin.ov.players", ("n", S.Number(s.Seated)), ("cap", S.Number(s.Capacity)), ("queued", S.Number(s.Queued)), ("lobbies", S.Number(s.Lobbies)))
        : "";

    public string GamesLine
    {
        get
        {
            if (Status is not { } s)
            {
                return "";
            }
            var served = s.Games.Count == 0 ? S["srvadmin.ov.no_games"] : string.Join(", ", s.Games.Select(HostServerViewModel.GameName));
            var refused = s.GamesRefused.Select(g => S.Format("srvadmin.ov.refused", ("game", HostServerViewModel.GameName(g.Game)), ("why", S.Find("srvadmin.refused." + g.Reason) ?? g.Reason)));
            return string.Join("\n", [S.Format("srvadmin.ov.games", ("games", served)), .. refused]);
        }
    }

    /// <summary>"TCP 8140 · UDP 8140 · LAN discovery UDP 8141".</summary>
    public string PortsLine => Status is { } s
        ? S.Format("srvadmin.ov.ports", ("tcp", Port(s.Ports.Http)), ("udp", Port(s.Ports.Udp)))
          + (s.Ports.Lan is { } lan ? " · " + S.Format("srvadmin.ov.lan_port", ("port", Port(lan))) : "")
        : "";

    private static string Port(int port) => port.ToString(CultureInfo.InvariantCulture);

    public string UpnpLine => Status?.Upnp switch
    {
        null => "",
        { Enabled: false } => S["srvadmin.ov.upnp_off"],
        { Mapped: true } => S.Format("srvadmin.ov.upnp_mapped", ("port", Port(Status.Ports.Udp))),
        { MappedTcp: true } or { MappedUdp: true } => S.Format("srvadmin.ov.upnp_half", ("proto", Status.Upnp.MappedTcp ? "TCP" : "UDP")),
        { Error: { Length: > 0 } error } => S.Format("srvadmin.ov.upnp_error", ("error", error)),
        _ => S["srvadmin.ov.upnp_none"],
    };

    public string UpnpTone => Status?.Upnp is { Mapped: true } ? "good" : "warn";

    public string ExternalLine => Status?.Upnp.ExternalAddress is { Length: > 0 } a ? S.Format("srvadmin.ov.external", ("address", a)) : "";

    public string ReachLine => _testing ? S["srvadmin.ov.testing"]
        : _reach is { } r ? r.Message + (r.Address is { Length: > 0 } a && Status is { } s ? "\n" + S.Format("srvadmin.ov.internet", ("address", $"http://{a}:{Port(s.Ports.Http)}")) : "")
        : Status?.Reachable is { At: var at } check && check.Both is { } both
            ? (both ? S["srvadmin.ov.reach_yes"] : check.Tcp == true ? S["srvadmin.ov.reach_tcp"] : S["srvadmin.ov.reach_no"]) + (at is { } t ? " · " + t.ToLocalTime().ToString("g", S.Culture) : "")
            : IsLocal ? S["srvadmin.ov.reach_untested"] : S["srvadmin.ov.reach_remote"];

    public string DataLine => Status is { } s
        ? S.Format("srvadmin.ov.data", ("registry", CoreStrings.Size(s.Data.RegistryBytes)), ("game", CoreStrings.Size(s.Data.GameBytes)),
            ("backup", s.LastBackupAt is { } b ? b.ToLocalTime().ToString("g", S.Culture) : S["srvadmin.ov.never"]))
        : "";

    public string FolderLine => View?.DataFolder is { Length: > 0 } f ? S.Format("srvadmin.host.data", ("path", f)) : "";

    /// <summary>The addresses a host shares, each with Copy (a local server only).</summary>
    public ObservableCollection<AdminItemRow> Shares { get; } = [];

    public bool HasShares => Shares.Count > 0;

    private void SyncShares()
    {
        var list = View?.ShareAddresses ?? [];
        if (Shares.Select(s => s.Key + s.Value).SequenceEqual(list.Select(s => s.Address + s.Kind)))
        {
            return;
        }
        Shares.Clear();
        foreach (var share in list)
        {
            var kind = share.Kind switch
            {
                ShareKind.ThisPc => S["srvadmin.share.this_pc"],
                ShareKind.Vpn => S.Format("srvadmin.share.vpn", ("adapter", share.Adapter)),
                ShareKind.Internet => S["srvadmin.share.internet"],
                _ => S.Format("srvadmin.share.lan", ("adapter", share.Adapter)),
            };
            var address = share.Address;
            Shares.Add(new AdminItemRow(address, address, kind, "muted", new RelayCommand(() => Copy(address)), "Icon.Copy", S["srvadmin.copy"]));
        }
        Raise(nameof(HasShares));
    }

    private void Copy(string text)
    {
        for (var attempt = 0; attempt < 3; attempt++)
        {
            try
            {
                System.Windows.Clipboard.SetDataObject(text, copy: true);
                Shell.ShowToast(S["srvadmin.copied"], text);
                return;
            }
            catch (Exception e) when (e is System.Runtime.InteropServices.COMException or System.Runtime.InteropServices.ExternalException or InvalidOperationException)
            {
                Thread.Sleep(60);
            }
        }
        Shell.ShowToast(S["srvadmin.copy_failed"], text, ForzaMP.Core.ToastKind.Warning);
    }

    public ICommand TestCommand { get; }

    public ICommand RestartCommand { get; }

    public ICommand StopCommand { get; }

    public ICommand StartCommand { get; }

    public ICommand RemoveCommand { get; }

    public ICommand FirewallCommand { get; }

    private async Task TestAsync()
    {
        _testing = true;
        Raise(nameof(ReachLine));
        _reach = await Launcher.ServerAdmin.TestReachabilityAsync(Id).ConfigureAwait(true);
        _testing = false;
        Raise(nameof(ReachLine));
    }

    private async Task RestartAsync()
    {
        if (!await Shell.ConfirmAsync(S["srvadmin.restart.title"], S.Format("srvadmin.restart.body", ("n", S.Number(Status?.Seated ?? 0))), S["srvadmin.restart.yes"], S["common.cancel"]).ConfigureAwait(true))
        {
            return;
        }
        Report(await Launcher.ServerAdmin.RestartAsync(Id).ConfigureAwait(true), S["srvadmin.restart.done"]);
    }

    private async Task StopAsync()
    {
        if (!await Shell.ConfirmAsync(S["srvadmin.stop.title"], S.Format("srvadmin.stop.body", ("n", S.Number(Status?.Seated ?? 0))), S["srvadmin.stop.yes"], S["common.cancel"]).ConfigureAwait(true))
        {
            return;
        }
        Report(await Launcher.ServerAdmin.StopAsync(Id).ConfigureAwait(true), S["srvadmin.stop.done"]);
    }

    private async Task StartAsync()
    {
        SetNote(S["srvadmin.host.starting"], false);
        var result = await Launcher.ServerAdmin.StartHostAsync().ConfigureAwait(true);
        Report(result, S["srvadmin.host.running"]);
    }

    private async Task RemoveAsync()
    {
        if (!await Shell.ConfirmAsync(S["srvadmin.remove.title"], S["srvadmin.remove.body"], S["srvadmin.remove.yes"], S["common.cancel"]).ConfigureAwait(true))
        {
            return;
        }
        await Launcher.ServerAdmin.RemoveAsync(Id).ConfigureAwait(true);
        if (ReferenceEquals(Shell.Page, this))
        {
            Shell.GoBack();
        }
    }

    private async Task FirewallAsync()
    {
        if (!await Shell.ConfirmAsync(S["srvadmin.firewall.title"], S["srvadmin.firewall.body"], S["srvadmin.firewall.yes"], S["common.cancel"]).ConfigureAwait(true))
        {
            return;
        }
        await Shell.MessageAsync(S["srvadmin.firewall.title"], await Launcher.ServerAdmin.FixFirewallAsync().ConfigureAwait(true)).ConfigureAwait(true);
    }

    // ── the note under a pane: what the last action did ──

    public string Note => _note ?? "";

    public bool NoteIsError => _noteIsError;

    private void SetNote(string? text, bool error)
    {
        (_note, _noteIsError) = (text, error);
        Raise(nameof(Note));
        Raise(nameof(NoteIsError));
    }

    /// <summary>An action's answer as the note: <paramref name="done"/>, or what went wrong.</summary>
    private bool Report<TValue>(AdminResult<TValue> result, string done)
    {
        SetNote(result.Ok ? done : result.Error!.Message, !result.Ok);
        return result.Ok;
    }

    /// <summary>A time: only the clock for today, else the date too.</summary>
    private string When(DateTimeOffset? at) => at is { } t
        ? t.ToLocalTime().Date == DateTime.Today ? t.ToLocalTime().ToString("t", S.Culture) : t.ToLocalTime().ToString("g", S.Culture)
        : "";
}
