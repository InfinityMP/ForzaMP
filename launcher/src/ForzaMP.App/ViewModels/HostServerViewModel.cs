// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-or-later; see LICENSE.
using System.Collections.ObjectModel;
using System.Globalization;
using System.IO;
using System.Windows.Input;
using ForzaMP.App.Input;
using ForzaMP.Core.Files;
using ForzaMP.Core.Servers;

namespace ForzaMP.App.ViewModels;

/// <summary>
/// Settings › Servers › Host online (docs/design/PLAYER_HOSTED.md §4.1; owner, 2026-12-04: no central server, players
/// host): what hosting means and what friends need, in plain words; "Host online" starts the server shipped with
/// ForzaMP and makes it this launcher's server; the addresses friends type (LAN, VPN, the router's when UPnP mapped it),
/// each with Copy; "Stop hosting"; Manage. Closing ForzaMP stops hosting. "Fix Firewall" is an explicit button (admin
/// once), never automatic. Nothing here gates playing.
/// </summary>
public sealed class HostServerViewModel : PageViewModel
{
    private string? _note;
    private bool _noteIsError;

    public HostServerViewModel(ShellViewModel shell)
        : base(shell)
    {
        PickProgramCommand = RelayCommand.Async(PickProgramAsync);
        StartCommand = RelayCommand.Async(StartAsync, () => Host.HasProgram && Host.Run is not (HostRunState.Starting or HostRunState.Running or HostRunState.Stopping));
        StopCommand = RelayCommand.Async(StopAsync, () => Host.Run == HostRunState.Running && Host.Owned);
        ManageCommand = new RelayCommand(Manage, () => LocalId is not null);
        FirewallCommand = RelayCommand.Async(FirewallAsync, () => Host.ProgramPath is not null);
        FolderCommand = RelayCommand.Async(PickFolderAsync);
        SyncShares();
    }

    private HostView Host => Launcher.ServerAdmin.Host;

    public string Title => S["srvadmin.host.title"];

    public override IReadOnlyList<Hint> Hints => [new Hint(PadButton.B, S["hint.back"]), new Hint(PadButton.A, S["hint.ok"])];

    public override PageViewModel? Recreate() => new HostServerViewModel(Shell);

    public override void OnEnter() => Launcher.ServerAdmin.Follow(true);

    public override void OnLeave() => Launcher.ServerAdmin.Follow(false);

    /// <summary>The local server of the launcher's data folder, once it is listed.</summary>
    private ManagedServerView? Local => Launcher.ServerAdmin.Servers.FirstOrDefault(v => v.IsLocal && string.Equals(v.DataFolder, Host.DataFolder, StringComparison.OrdinalIgnoreCase));

    private string? LocalId => Local?.Id;

    // ── the program ──

    public bool ProgramMissing => !Host.HasProgram;

    public string ProgramLine => Host.ProgramPath is { } path ? S.Format("srvadmin.host.program_at", ("path", path)) : S["srvadmin.host.program_missing"];

    public ICommand PickProgramCommand { get; }

    private async Task PickProgramAsync()
    {
        var path = await Shell.PickFileAsync(new PickerRequest(S["srvadmin.host.pick_title"], "server_program", PickKind.File)
        {
            Caption = S["srvadmin.host.pick_caption"],
            Filter = new PickFilter { Files = true, Extensions = [".exe"] },
            Validate = p => Task.FromResult(Launcher.ServerAdmin.ProgramProblem(p)),
            Icon = "Icon.Program",
        }).ConfigureAwait(true);
        if (path is null)
        {
            return;
        }
        var result = await Launcher.ServerAdmin.UseProgramAsync(path).ConfigureAwait(true);
        SetNote(result.Error?.Message, result.Error is not null);
    }

    // ── start, stop, manage ──

    public bool Stopped => Host.Run is HostRunState.Stopped or HostRunState.Failed;

    public bool Busy => Host.Run is HostRunState.Starting or HostRunState.Stopping;

    public bool Running => Host.Run == HostRunState.Running;

    /// <summary>Running and started by this launcher: "Stop hosting" (a server started elsewhere is stopped from Manage).</summary>
    public bool CanStop => Running && Host.Owned;

    public string RunLine => Host.Run switch
    {
        HostRunState.Running => S["srvadmin.host.running"],
        HostRunState.Starting => S["srvadmin.host.starting"],
        HostRunState.Stopping => S["srvadmin.host.stopping"],
        HostRunState.Failed => S["srvadmin.host.failed"],
        _ => S["srvadmin.host.stopped"],
    };

    /// <summary>
    /// What it serves: once running, the server's own word (its <c>games</c>, and each of <c>gamesRefused</c> with why; SERVER.md
    /// §4.2a); before, the games of the player's install it will be started with. None is fine (M1b, §4.2): it starts for
    /// identity and friends.
    /// </summary>
    public string GamesLine
    {
        get
        {
            if (Running && Local?.Status is { } s)
            {
                var served = s.Games.Count == 0 ? S["srvadmin.host.no_games_served"] : S.Format("srvadmin.host.games", ("games", string.Join(", ", s.Games.Select(GameName))));
                var refused = s.GamesRefused.Select(g => S.Format("srvadmin.ov.refused", ("game", GameName(g.Game)), ("why", S.Find("srvadmin.refused." + g.Reason) ?? g.Reason)));
                return string.Join("\n", [served, .. refused]);
            }
            return Host.Games.Count == 0
                ? S["srvadmin.host.no_games"]
                : S.Format("srvadmin.host.games", ("games", string.Join(", ", Host.Games.Select(GameName))));
        }
    }

    internal static string GameName(string id) => id switch
    {
        "fh2" => "Forza Horizon 2",
        "fm5" => "Forza Motorsport 5",
        "fh3" => "Forza Horizon 3",
        _ => id,
    };

    public string DataLine => S.Format("srvadmin.host.data", ("path", Host.DataFolder));

    public bool Experimental => Host.Experimental;

    public string Note => _note ?? Host.Note ?? "";

    public bool NoteIsError => _note is not null ? _noteIsError : Host.NoteIsError;

    public ICommand StartCommand { get; }

    public ICommand StopCommand { get; }

    public ICommand ManageCommand { get; }

    public ICommand FirewallCommand { get; }

    public ICommand FolderCommand { get; }

    private async Task StartAsync()
    {
        SetNote(null, false);
        var result = await Launcher.HostOnlineAsync().ConfigureAwait(true);
        if (!result.Ok)
        {
            SetNote(result.Error!.Message, true);
        }
    }

    private async Task StopAsync()
    {
        var seated = Local?.Status?.Seated ?? 0;
        if (!await Shell.ConfirmAsync(S["srvadmin.stop.title"], S.Format("srvadmin.stop.body", ("n", S.Number(seated))), S["srvadmin.stop.yes"], S["common.cancel"]).ConfigureAwait(true))
        {
            return;
        }
        SetNote(null, false);
        var result = await Launcher.ServerAdmin.StopHostAsync().ConfigureAwait(true);
        if (!result.Ok)
        {
            SetNote(result.Error!.Message, true);
        }
    }

    private void Manage()
    {
        if (LocalId is { } id)
        {
            Shell.Navigate(new ServerAdminViewModel(Shell, id));
        }
    }

    // ── what friends type ──

    /// <summary>The addresses friends join with (this PC's own is left out: the launcher joins it by itself), each with Copy.</summary>
    public ObservableCollection<AdminItemRow> Shares { get; } = [];

    public bool HasShares => Running && Shares.Count > 0;

    /// <summary>Running, and no address a friend could use was found (no network adapter up).</summary>
    public bool NoShares => Running && Shares.Count == 0;

    /// <summary>The router's mapping, in words: mapped (the internet address is in the list), or why not and what to do.</summary>
    public string UpnpLine => Local?.Status is { } s ? UpnpText(S, s).Text : "";

    /// <summary>The router line is a warning: friends outside the network may not get in as things are.</summary>
    public bool UpnpWarns => Local?.Status is { } s && UpnpText(S, s).Warn;

    /// <summary>
    /// The router's mapping in plain words (SERVER.md §7.1): opened by itself; carrier-grade NAT (no address outside reaches this
    /// PC, mapped or not); or why not, with the port to forward. A server before M1b (no <c>mappings</c>) says less: its
    /// <c>mapped</c> and <c>error</c>.
    /// </summary>
    internal static (string Text, bool Warn) UpnpText(Strings text, AdminStatus status)
    {
        var upnp = status.Upnp;
        var game = upnp.GameMappings();
        var internalPort = game.Count > 0 ? game[0].InternalPort : 0;
        var port = (internalPort > 0 ? internalPort : status.Ports.Http > 0 ? status.Ports.Http : 8140).ToString(CultureInfo.InvariantCulture);
        if (upnp.Cgnat)
        {
            return (text["srvadmin.host.upnp_cgnat"], true);
        }
        if (upnp.Mapped || (game.Count > 0 && game.All(m => m.State == UpnpState.Mapped)))
        {
            return (text.Format("srvadmin.host.upnp_mapped", ("port", port)), false);
        }
        if (!upnp.Enabled || (game.Count > 0 && game.All(m => m.State == UpnpState.Off)))
        {
            return (text.Format("srvadmin.host.upnp_off", ("port", port)), true);
        }
        if (game.Count > 0)
        {
            // the first mapping that is not live says why (TCP and UDP usually fail alike)
            var reason = game.FirstOrDefault(m => m.State == UpnpState.Failed)?.Reason ?? UpnpReason.Refused;
            var key = reason switch
            {
                UpnpReason.Pending => "srvadmin.host.upnp_pending",
                UpnpReason.NoGateway => "srvadmin.host.upnp_no_gateway",
                UpnpReason.Timeout => "srvadmin.host.upnp_timeout",
                UpnpReason.Conflict => "srvadmin.host.upnp_conflict",
                _ => "srvadmin.host.upnp_refused",
            };
            return (text.Format(key, ("port", port)), reason != UpnpReason.Pending);
        }
        return upnp.Error is { Length: > 0 } error
            ? (text.Format("srvadmin.host.upnp_failed", ("why", error), ("port", port)), true)
            : (text.Format("srvadmin.host.upnp_none", ("port", port)), true);
    }

    private void SyncShares()
    {
        var list = Running ? (Local?.ShareAddresses ?? []).Where(s => s.Kind != ShareKind.ThisPc).ToList() : [];
        if (Shares.Select(s => s.Key + s.Value).SequenceEqual(list.Select(s => s.Address + s.Adapter)))
        {
            return;
        }
        Shares.Clear();
        foreach (var share in list)
        {
            var kind = share.Kind switch
            {
                ShareKind.Vpn => S.Format("srvadmin.share.vpn", ("adapter", share.Adapter)),
                ShareKind.Internet => S["srvadmin.share.internet"],
                _ => S.Format("srvadmin.share.lan", ("adapter", share.Adapter)),
            };
            var address = share.Address;
            Shares.Add(new AdminItemRow(address, address, kind, "muted", new RelayCommand(() => Copy(address)), "Icon.Copy", share.Adapter));
        }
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

    private async Task FirewallAsync()
    {
        if (!await Shell.ConfirmAsync(S["srvadmin.firewall.title"], S["srvadmin.firewall.body"], S["srvadmin.firewall.yes"], S["common.cancel"]).ConfigureAwait(true))
        {
            return;
        }
        var said = await Launcher.ServerAdmin.FixFirewallAsync().ConfigureAwait(true);
        await Shell.MessageAsync(S["srvadmin.firewall.title"], said).ConfigureAwait(true);
    }

    /// <summary>"My server uses another folder": a server started elsewhere with its own <c>--data</c> (asked once, kept).</summary>
    private async Task PickFolderAsync()
    {
        var folder = await Shell.PickFolderAsync(new PickerRequest(S["srvadmin.host.folder_title"], "server_data")
        {
            Caption = S["srvadmin.host.folder_caption"],
            Filter = new PickFilter { FolderMatches = f => File.Exists(Path.Combine(f, LocalServers.TokenFile)) },
            Validate = f => Task.FromResult(Launcher.ServerAdmin.LocalFolderProblem(f)),
            MatchBadge = S["srvadmin.host.folder_badge"],
        }).ConfigureAwait(true);
        if (folder is null)
        {
            return;
        }
        var result = await Launcher.ServerAdmin.AddLocalFolderAsync(folder).ConfigureAwait(true);
        if (result.Ok)
        {
            Shell.Navigate(new ServerAdminViewModel(Shell, result.Value!.Id));
        }
        else
        {
            SetNote(result.Error!.Message, true);
        }
    }

    private void SetNote(string? text, bool error)
    {
        (_note, _noteIsError) = (text, error);
        Raise(nameof(Note));
        Raise(nameof(NoteIsError));
    }

    public override void OnStateChanged()
    {
        SyncShares();
        base.OnStateChanged();
        CommandManager.InvalidateRequerySuggested();
    }
}
