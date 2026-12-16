// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-or-later; see LICENSE.
using System.Collections.ObjectModel;
using System.Windows.Input;
using System.Windows.Threading;
using ForzaMP.Core.Servers;

using CoreStrings = ForzaMP.Core.Strings;

namespace ForzaMP.App.ViewModels;

/// <summary>A server's pages other than Overview: what each reads when it is opened, and its actions.</summary>
public sealed partial class ServerAdminViewModel
{
    private const int LogsKept = 500;
    private int _openGeneration;
    private bool _loading;
    private string _reportState = "open";
    private AdminSettings? _settings;
    private string _nameText = "";
    private int _capacity = 16;
    private DispatcherTimer? _capacitySave;
    private string _privacyText = "";
    private AdminPrivacy? _privacy;
    private string _otherName = "";
    private bool _logsFollowing = true;
    private CancellationTokenSource? _logs;
    private string? _logCursor;
    private bool _logsDropped;
    private IReadOnlyList<AdminBan> _bans = [];

    private void InitPanes()
    {
        ReportStateCommand = RelayCommand.Async(PickReportStateAsync);
        SaveNameCommand = RelayCommand.Async(() => PatchAsync(new AdminSettingsPatch(Name: _nameText.Trim())), () => _settings is not null && _nameText.Trim().Length is > 0 and <= 48);
        SavePrivacyCommand = RelayCommand.Async(SavePrivacyAsync, () => _privacy is not null && _privacyText.Length > 0);
        ResetPrivacyCommand = RelayCommand.Async(ResetPrivacyAsync, () => _privacy is { BuiltIn: false });
        OtherNameCommand = RelayCommand.Async(() => PlayerActionAsync(_otherName.Trim(), online: false), () => ForzaMP.Core.Gamertag.Known(_otherName.Trim()));
        CreateBackupCommand = RelayCommand.Async(CreateBackupAsync, () => Online && !_loading);
        FollowLogsCommand = new RelayCommand(() => LogsFollowing = !LogsFollowing);
    }

    public bool Loading => _loading;

    /// <summary>Reads what the open page shows (the latest call wins).</summary>
    private async Task OpenPaneAsync()
    {
        var generation = ++_openGeneration;
        StopLogs();
        if (!_entered)
        {
            return;
        }
        if (CategoryKey == "logs")
        {
            StartLogs();
            return;
        }
        _loading = true;
        Raise(nameof(Loading));
        try
        {
            switch (CategoryKey)
            {
                case "overview":
                    await Launcher.ServerAdmin.StatusAsync(Id).ConfigureAwait(true);
                    break;
                case "players":
                    var players = await Launcher.ServerAdmin.PlayersAsync(Id).ConfigureAwait(true);
                    var bans = await Launcher.ServerAdmin.BansAsync(Id).ConfigureAwait(true);
                    if (generation == _openGeneration)
                    {
                        FillPlayers(players, bans);
                    }
                    break;
                case "reports":
                    var reports = await Launcher.ServerAdmin.ReportsAsync(Id, _reportState).ConfigureAwait(true);
                    if (generation == _openGeneration)
                    {
                        FillReports(reports);
                    }
                    break;
                case "settings":
                    var settings = await Launcher.ServerAdmin.SettingsAsync(Id).ConfigureAwait(true);
                    if (generation == _openGeneration)
                    {
                        FillSettings(settings);
                    }
                    break;
                case "privacy":
                    var privacy = await Launcher.ServerAdmin.PrivacyAsync(Id).ConfigureAwait(true);
                    if (generation == _openGeneration)
                    {
                        _privacy = privacy.Value;
                        PrivacyText = privacy.Value?.Text ?? "";
                        if (!privacy.Ok)
                        {
                            SetNote(privacy.Error!.Message, true);
                        }
                        Raise(nameof(PrivacyCaption));
                    }
                    break;
                case "backups":
                    var backups = await Launcher.ServerAdmin.BackupsAsync(Id).ConfigureAwait(true);
                    if (generation == _openGeneration)
                    {
                        FillBackups(backups);
                    }
                    break;
            }
        }
        finally
        {
            if (generation == _openGeneration)
            {
                _loading = false;
                Raise(nameof(Loading));
                CommandManager.InvalidateRequerySuggested();
            }
        }
    }

    // ── players ──

    public ObservableCollection<AdminItemRow> Players { get; } = [];

    public ObservableCollection<AdminItemRow> Bans { get; } = [];

    public bool NoPlayers => Players.Count == 0 && !_loading;

    public bool HasBans => Bans.Count > 0;

    public string OtherName
    {
        get => _otherName;
        set
        {
            if (Set(ref _otherName, value ?? ""))
            {
                CommandManager.InvalidateRequerySuggested();
            }
        }
    }

    public ICommand OtherNameCommand { get; private set; } = null!;

    private void FillPlayers(AdminResult<IReadOnlyList<AdminPlayer>> players, AdminResult<IReadOnlyList<AdminBan>> bans)
    {
        Players.Clear();
        foreach (var p in players.Value ?? [])
        {
            var state = S.Find("srvadmin.players.state." + p.State) ?? p.State;
            var detail = string.Join(" · ", new[] { state, p.Game is { Length: > 0 } g ? HostServerViewModel.GameName(g) : null, p.Since is { } at ? S.Format("srvadmin.players.since", ("time", When(at))) : null }.Where(x => x is { Length: > 0 }));
            var name = p.Gamertag;
            Players.Add(new AdminItemRow(name, name, detail, p.State == "playing" ? "good" : p.State == "queued" ? "warn" : "muted",
                RelayCommand.Async(() => PlayerActionAsync(name, online: true))));
        }
        _bans = bans.Value ?? [];
        Bans.Clear();
        foreach (var b in _bans)
        {
            var name = b.Gamertag;
            var detail = string.Join(" · ", new[] { b.Since is { } at ? S.Format("srvadmin.bans.since", ("time", When(at))) : null, b.WithIpHash ? S["srvadmin.bans.ip"] : null }.Where(x => x is not null));
            Bans.Add(new AdminItemRow(name, name, detail, "bad", RelayCommand.Async(() => UnbanAsync(name)), "Icon.Block", S["srvadmin.bans.unban"]));
        }
        if (!players.Ok || !bans.Ok)
        {
            SetNote((players.Error ?? bans.Error)!.Message, true);
        }
        Raise(nameof(NoPlayers));
        Raise(nameof(HasBans));
    }

    /// <summary>A on a player (or a typed name): kick, ban (with the IP hash or not), reset the PIN.</summary>
    private async Task PlayerActionAsync(string name, bool online)
    {
        List<ChoiceOption> options = [];
        if (online)
        {
            options.Add(new ChoiceOption("kick", S["srvadmin.players.kick"], S["srvadmin.players.kick_caption"]));
        }
        options.Add(new ChoiceOption("ban", S["srvadmin.players.ban"], S["srvadmin.players.ban_caption"]));
        options.Add(new ChoiceOption("ban-ip", S["srvadmin.players.ban_ip"], S["srvadmin.players.ban_ip_caption"]));
        options.Add(new ChoiceOption("reset-pin", S["srvadmin.players.reset_pin"], S["srvadmin.players.reset_pin_caption"]));
        var picked = await Choice.AskAsync(Shell, name, S["srvadmin.players.what"], options, null).ConfigureAwait(true);
        switch (picked)
        {
            case "kick":
                Report(await Launcher.ServerAdmin.KickAsync(Id, name).ConfigureAwait(true), S.Format("srvadmin.players.kicked", ("name", name)));
                break;
            case "ban" or "ban-ip":
                var withIp = picked == "ban-ip";
                if (await Shell.ConfirmAsync(S.Format("srvadmin.players.ban_title", ("name", name)), withIp ? S["srvadmin.players.ban_ip_body"] : S["srvadmin.players.ban_body"],
                    S["srvadmin.players.ban"], S["common.cancel"]).ConfigureAwait(true))
                {
                    Report(await Launcher.ServerAdmin.BanAsync(Id, name, withIp).ConfigureAwait(true), S.Format("srvadmin.players.banned", ("name", name)));
                }
                break;
            case "reset-pin":
                await ResetPinAsync(name).ConfigureAwait(true);
                break;
            default:
                return;
        }
        await OpenPaneAsync().ConfigureAwait(true);
    }

    private async Task UnbanAsync(string name)
    {
        if (await Shell.ConfirmAsync(S.Format("srvadmin.bans.unban_title", ("name", name)), S["srvadmin.bans.unban_body"], S["srvadmin.bans.unban"], S["common.cancel"]).ConfigureAwait(true))
        {
            Report(await Launcher.ServerAdmin.UnbanAsync(Id, name).ConfigureAwait(true), S.Format("srvadmin.bans.unbanned", ("name", name)));
            await OpenPaneAsync().ConfigureAwait(true);
        }
    }

    /// <summary>The new PIN is shown once, masked until its eye (or X), as every PIN (DESIGN §13).</summary>
    private async Task ResetPinAsync(string name)
    {
        if (!await Shell.ConfirmAsync(S.Format("srvadmin.pin.title", ("name", name)), S["srvadmin.pin.body"], S["srvadmin.players.reset_pin"], S["common.cancel"]).ConfigureAwait(true))
        {
            return;
        }
        var result = await Launcher.ServerAdmin.ResetPinAsync(Id, name).ConfigureAwait(true);
        if (!Report(result, S.Format("srvadmin.pin.done", ("name", name))))
        {
            return;
        }
        var closed = new TaskCompletionSource();
        var modal = new PinModal(S, new PinRevealViewModel(name, result.Value!))
        {
            Title = S.Format("srvadmin.pin.new_title", ("name", name)),
            Body = S["srvadmin.pin.new_body"],
        };
        modal.Bottom = new ModalAction(S["common.done"], () =>
        {
            Shell.CloseModal(modal);
            closed.TrySetResult();
        });
        modal.Dismissed += (_, _) => closed.TrySetResult();
        Shell.ShowModal(modal);
        await closed.Task.ConfigureAwait(true);
    }

    // ── reports ──

    public ObservableCollection<AdminItemRow> Reports { get; } = [];

    public bool NoReports => Reports.Count == 0 && !_loading;

    public string ReportStateName => S["srvadmin.reports.show_" + _reportState];

    public ICommand ReportStateCommand { get; private set; } = null!;

    private async Task PickReportStateAsync()
    {
        var picked = await Choice.AskAsync(Shell, S["srvadmin.reports.show"], "",
        [
            new ChoiceOption("open", S["srvadmin.reports.show_open"]),
            new ChoiceOption("closed", S["srvadmin.reports.show_closed"]),
            new ChoiceOption("all", S["srvadmin.reports.show_all"]),
        ], _reportState).ConfigureAwait(true);
        if (picked is not null && picked != _reportState)
        {
            _reportState = picked;
            Raise(nameof(ReportStateName));
            await OpenPaneAsync().ConfigureAwait(true);
        }
    }

    private void FillReports(AdminResult<IReadOnlyList<AdminReport>> reports)
    {
        Reports.Clear();
        foreach (var r in reports.Value ?? [])
        {
            var report = r;
            var title = S.Format("srvadmin.reports.line", ("reporter", r.Reporter), ("reported", r.Reported));
            var reason = S.Find("srvadmin.reason." + r.Reason) ?? r.Reason;
            var detail = string.Join(" · ", new[] { reason, When(r.CreatedAt), r.State == "closed" ? S.Format("srvadmin.reports.closed", ("outcome", OutcomeText(r.Outcome))) : null }.Where(x => x is { Length: > 0 }))
                + (r.Details.Length > 0 ? "\n“" + r.Details + "”" : "");
            Reports.Add(new AdminItemRow(r.Id, title, detail, r.State == "closed" ? "muted" : "warn", RelayCommand.Async(() => ReportActionAsync(report)), "Icon.Flag"));
        }
        if (!reports.Ok)
        {
            SetNote(reports.Error!.Message, true);
        }
        Raise(nameof(NoReports));
    }

    /// <summary>A closed report's outcome in the player's language (an outcome that is not one of the API's words, as it came).</summary>
    private string OutcomeText(string? outcome) => ReportOutcomes.Parse(outcome) is { } known ? S["srvadmin.outcome." + ReportOutcomes.Wire(known)] : outcome ?? "";

    private async Task ReportActionAsync(AdminReport report)
    {
        var picked = await Choice.AskAsync(Shell, S.Format("srvadmin.reports.line", ("reporter", report.Reporter), ("reported", report.Reported)), S["srvadmin.reports.what"],
        [
            new ChoiceOption("close", S["srvadmin.reports.close"], S["srvadmin.reports.close_caption"]),
            new ChoiceOption("player", S.Format("srvadmin.reports.player", ("name", report.Reported)), S["srvadmin.reports.player_caption"]),
            new ChoiceOption("delete", S["srvadmin.reports.delete"], S["srvadmin.reports.delete_caption"]),
        ], null).ConfigureAwait(true);
        switch (picked)
        {
            case "close":
                var outcome = await Choice.AskAsync(Shell, S["srvadmin.reports.outcome"], S["srvadmin.reports.outcome_body"],
                [
                    new ChoiceOption("actioned", S["srvadmin.outcome.actioned"], S["srvadmin.outcome.actioned_caption"]),
                    new ChoiceOption("dismissed", S["srvadmin.outcome.dismissed"], S["srvadmin.outcome.dismissed_caption"]),
                    new ChoiceOption("duplicate", S["srvadmin.outcome.duplicate"], S["srvadmin.outcome.duplicate_caption"]),
                ], null).ConfigureAwait(true);
                if (ReportOutcomes.Parse(outcome) is { } chosen)
                {
                    // one of the API's fixed words (ADMIN_API.md §4.5); the window shows it in the player's language
                    Report(await Launcher.ServerAdmin.CloseReportAsync(Id, report.Id, chosen).ConfigureAwait(true), S["srvadmin.reports.closed_done"]);
                }
                break;
            case "player":
                await PlayerActionAsync(report.Reported, online: false).ConfigureAwait(true);
                return;
            case "delete":
                if (await Shell.ConfirmAsync(S["srvadmin.reports.delete"], S["srvadmin.reports.delete_body"], S["srvadmin.reports.delete"], S["common.cancel"]).ConfigureAwait(true))
                {
                    Report(await Launcher.ServerAdmin.DeleteReportAsync(Id, report.Id).ConfigureAwait(true), S["srvadmin.reports.deleted"]);
                }
                break;
            default:
                return;
        }
        await OpenPaneAsync().ConfigureAwait(true);
    }

    // ── settings: applied live ──

    public bool HasSettings => _settings is not null;

    public string NameText
    {
        get => _nameText;
        set
        {
            if (Set(ref _nameText, value ?? ""))
            {
                CommandManager.InvalidateRequerySuggested();
            }
        }
    }

    public ICommand SaveNameCommand { get; private set; } = null!;

    /// <summary>Players at once; a change is sent a moment after the slider stops (lowering it never kicks anyone).</summary>
    public double Capacity
    {
        get => _capacity;
        set
        {
            var n = (int)Math.Clamp(Math.Round(value), 1, 200);
            if (n == _capacity)
            {
                return;
            }
            _capacity = n;
            Raise();
            if (_settings is null)
            {
                return;
            }
            _capacitySave ??= new DispatcherTimer(TimeSpan.FromMilliseconds(700), DispatcherPriority.Normal, (_, _) =>
            {
                _capacitySave!.Stop();
                _ = PatchAsync(new AdminSettingsPatch(Capacity: _capacity));
            }, Dispatcher.CurrentDispatcher);
            _capacitySave.Stop();
            _capacitySave.Start();
        }
    }


    public bool LanDiscovery
    {
        get => _settings?.LanDiscovery ?? true;
        set
        {
            if (_settings is not null && value != _settings.LanDiscovery)
            {
                _ = PatchAsync(new AdminSettingsPatch(LanDiscovery: value));
            }
        }
    }


    private void FillSettings(AdminResult<AdminSettings> settings)
    {
        _settings = settings.Value;
        if (_settings is { } s)
        {
            _nameText = s.Name;
            _capacity = Math.Max(1, s.Capacity);
        }
        else
        {
            SetNote(settings.Error!.Message, true);
        }
        RaiseAll();
    }

    private async Task PatchAsync(AdminSettingsPatch patch)
    {
        var result = await Launcher.ServerAdmin.PatchSettingsAsync(Id, patch).ConfigureAwait(true);
        if (result.Ok)
        {
            FillSettings(result);
            SetNote(S["srvadmin.settings.saved"], false);
        }
        else
        {
            // 409 SETTING_UNAVAILABLE and the like: the server's reason, and the switch shows what the server has
            SetNote(result.Error!.Message, true);
            RaiseAll();
        }
    }

    // ── privacy ──

    public string PrivacyText
    {
        get => _privacyText;
        set
        {
            if (Set(ref _privacyText, value ?? ""))
            {
                CommandManager.InvalidateRequerySuggested();
            }
        }
    }

    public string PrivacyCaption => _privacy is { } p
        ? (p.BuiltIn ? S["srvadmin.privacy.builtin"] : S["srvadmin.privacy.custom"]) + (p.Version is { Length: > 0 } v ? " · " + S.Format("srvadmin.privacy.version", ("version", v.Length > 12 ? v[..12] : v)) : "")
        : "";

    public ICommand SavePrivacyCommand { get; private set; } = null!;

    public ICommand ResetPrivacyCommand { get; private set; } = null!;

    private async Task SavePrivacyAsync()
    {
        if (!await Shell.ConfirmAsync(S["srvadmin.privacy.save_title"], S["srvadmin.privacy.save_body"], S["srvadmin.privacy.save"], S["common.cancel"]).ConfigureAwait(true))
        {
            return;
        }
        if (Report(await Launcher.ServerAdmin.SavePrivacyAsync(Id, _privacyText).ConfigureAwait(true), S["srvadmin.privacy.saved"]))
        {
            await OpenPaneAsync().ConfigureAwait(true);
        }
    }

    private async Task ResetPrivacyAsync()
    {
        if (!await Shell.ConfirmAsync(S["srvadmin.privacy.reset_title"], S["srvadmin.privacy.reset_body"], S["srvadmin.privacy.reset"], S["common.cancel"]).ConfigureAwait(true))
        {
            return;
        }
        if (Report(await Launcher.ServerAdmin.ResetPrivacyAsync(Id).ConfigureAwait(true), S["srvadmin.privacy.reset_done"]))
        {
            await OpenPaneAsync().ConfigureAwait(true);
        }
    }

    // ── logs: the live long-poll ──

    public ObservableCollection<LogRow> Logs { get; } = [];

    public bool LogsFollowing
    {
        get => _logsFollowing;
        set
        {
            if (Set(ref _logsFollowing, value))
            {
                Raise(nameof(LogsState));
                RefreshHints();
                if (value && CategoryKey == "logs")
                {
                    StartLogs();
                }
                else
                {
                    StopLogs();
                }
            }
        }
    }

    public string LogsState => (_logsFollowing ? S["srvadmin.logs.following"] : S["srvadmin.logs.paused"]) + (_logsDropped ? "\n" + S["srvadmin.logs.dropped"] : "");

    public ICommand FollowLogsCommand { get; private set; } = null!;

    private void StartLogs()
    {
        if (_logs is not null || !_logsFollowing || !_entered)
        {
            return;
        }
        _logs = new CancellationTokenSource();
        _ = PollLogsAsync(_logs.Token);
    }

    /// <summary>The live log poll ends with the page.</summary>
    public void Dispose() => StopLogs();

    private void StopLogs()
    {
        _logs?.Cancel();
        _logs?.Dispose();
        _logs = null;
    }

    private async Task PollLogsAsync(CancellationToken cancel)
    {
        try
        {
            while (!cancel.IsCancellationRequested)
            {
                var answer = await Launcher.ServerAdmin.LogsAsync(Id, _logCursor, _logCursor is null ? 0 : AdminClient.MaxLogWait, cancel).ConfigureAwait(true);
                if (cancel.IsCancellationRequested)
                {
                    return;
                }
                if (!answer.Ok)
                {
                    SetNote(answer.Error!.Message, true);
                    await Task.Delay(5000, cancel).ConfigureAwait(true);
                    continue;
                }
                var logs = answer.Value!;
                _logCursor = logs.Cursor;
                _logsDropped |= logs.Dropped;
                foreach (var line in logs.Lines)
                {
                    Logs.Add(new LogRow(line.At?.ToLocalTime().ToString("HH:mm:ss", S.Culture) ?? "", line.Level.ToUpperInvariant(),
                        line.Message + (line.Fields.Count > 0 ? "  " + string.Join("  ", line.Fields.Select(f => f.Key + "=" + f.Value)) : ""),
                        line.Level switch { "error" => "bad", "warn" => "warn", "debug" => "muted", _ => "plain" }));
                }
                while (Logs.Count > LogsKept)
                {
                    Logs.RemoveAt(0);
                }
                if (_note is not null && _noteIsError)
                {
                    SetNote(null, false);
                }
                Raise(nameof(LogsState));
            }
        }
        catch (OperationCanceledException)
        {
            // paused, or the page closed
        }
    }

    // ── backups ──

    public ObservableCollection<AdminItemRow> Backups { get; } = [];

    public bool NoBackups => Backups.Count == 0 && !_loading;

    public ICommand CreateBackupCommand { get; private set; } = null!;

    private void FillBackups(AdminResult<IReadOnlyList<AdminBackup>> backups)
    {
        Backups.Clear();
        foreach (var b in (backups.Value ?? []).OrderByDescending(b => b.CreatedAt))
        {
            var id = b.Id;
            var detail = CoreStrings.Size(b.Bytes) + " · " + (b.Automatic ? S["srvadmin.backups.automatic"] : S["srvadmin.backups.manual"]);
            Backups.Add(new AdminItemRow(id, b.CreatedAt is { } at ? When(at) : id, detail, "muted", RelayCommand.Async(() => DownloadAsync(id)), "Icon.Package", S["srvadmin.backups.download"]));
        }
        if (!backups.Ok)
        {
            SetNote(backups.Error!.Message, true);
        }
        Raise(nameof(NoBackups));
    }

    private async Task CreateBackupAsync()
    {
        SetNote(S["srvadmin.backups.making"], false);
        if (Report(await Launcher.ServerAdmin.CreateBackupAsync(Id).ConfigureAwait(true), S["srvadmin.backups.made"]))
        {
            var note = _note;
            await OpenPaneAsync().ConfigureAwait(true);
            SetNote(note, false);
        }
    }

    /// <summary>The archive holds PIN hashes and the server's keys: over plain http it is asked first.</summary>
    private async Task DownloadAsync(string backupId)
    {
        if (View?.Address is { } address && address.StartsWith("http://", StringComparison.OrdinalIgnoreCase) && !View.IsLocal
            && Launcher.ServerAdmin.NeedsHttpWarning(address)
            && !await Shell.ConfirmAsync(S["srvadmin.http.backup_title"], S["srvadmin.http.backup_body"], S["srvadmin.backups.download"], S["common.cancel"]).ConfigureAwait(true))
        {
            return;
        }
        var folder = await Shell.PickFolderAsync(new PickerRequest(S["srvadmin.backups.pick_title"], "server_backup") { Caption = S["srvadmin.backups.pick_caption"] }).ConfigureAwait(true);
        if (folder is null)
        {
            return;
        }
        SetNote(S["srvadmin.backups.downloading"], false);
        var result = await Launcher.ServerAdmin.DownloadBackupAsync(Id, backupId, folder, CancellationToken.None).ConfigureAwait(true);
        Report(result, result.Ok ? S.Format("srvadmin.backups.saved", ("path", result.Value!)) : "");
    }
}
