// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-or-later; see LICENSE.

namespace ForzaMP.Core.Servers;

/// <summary>A remote server the player manages: its address, its name when added, and its management token (plain in memory, DPAPI in client.toml).</summary>
/// <param name="PlainHttpAccepted">The player accepted the plain-http warning for it (an http address that is not private).</param>
public sealed record RemoteServerEntry(string Address, string Name, string Token, bool PlainHttpAccepted);

/// <summary>What client.toml keeps of the managed servers (<c>[[managed_servers]]</c>, <c>[server_host]</c>).</summary>
public sealed record ServerAdminConfig
{
    public static ServerAdminConfig Empty { get; } = new();

    public IReadOnlyList<RemoteServerEntry> Remote { get; init; } = [];

    /// <summary>The program "Use a server program I already have" picked; "" for the one shipped with the launcher.</summary>
    public string Program { get; init; } = "";

    /// <summary>Data folders of local servers started with their own <c>--data</c> (§14.2, cases 2 and 3).</summary>
    public IReadOnlyList<string> Folders { get; init; } = [];

    public bool Same(ServerAdminConfig other) =>
        other is not null && Program == other.Program && Remote.SequenceEqual(other.Remote) && Folders.SequenceEqual(other.Folders);
}

/// <summary>What <see cref="ManagedServers"/> needs from the launcher.</summary>
internal sealed record ManagedServersHost
{
    public required HttpClient Http { get; init; }

    public required string UserAgent { get; init; }

    /// <summary>The launcher's folder: the program ships in <c>server\</c>, its output goes to <c>logs\</c>.</summary>
    public required string LauncherFolder { get; init; }

    public required string DefaultDataFolder { get; init; }

    public required Func<ServerAdminConfig> Read { get; init; }

    /// <summary>Saves a change (client.toml); throws <see cref="LauncherException"/> when it cannot be written.</summary>
    public required Action<Func<ServerAdminConfig, ServerAdminConfig>> Write { get; init; }

    public required Action Changed { get; init; }

    public required Action<string> Note { get; init; }

    /// <summary>The player's games as the server knows them (id, its game data folder: Azimuth's <c>Mount</c>).</summary>
    public required Func<IReadOnlyList<(string Game, string Folder)>> Games { get; init; }


    /// <summary>The player's gamertag, for the name of a server started here the first time; null when there is none.</summary>
    public Func<string?> PlayerName { get; init; } = () => null;

    public Func<int, bool> Alive { get; init; } = LocalServers.IsAlive;


    public TimeSpan Poll { get; init; } = TimeSpan.FromSeconds(4);

    public CancellationToken Life { get; init; }
}

/// <summary>
/// The list of servers the player manages and every action on them (<see cref="IServerAdmin"/>): the local server found
/// with zero input (<see cref="LocalServers"/>), remote ones added by address + token, the host's own server
/// (<see cref="ServerHost"/>). Every wire call is <see cref="AdminClient"/>'s. Thread-safe; views are replaced whole.
/// </summary>
internal sealed class ManagedServers : IServerAdmin, IDisposable
{
    private readonly ManagedServersHost _host;
    private readonly Lock _gate = new();
    private readonly SemaphoreSlim _refreshing = new(1, 1);
    private readonly Dictionary<string, Known> _known = new(StringComparer.OrdinalIgnoreCase);
    private readonly Dictionary<string, ReadyLine> _ready = new(StringComparer.OrdinalIgnoreCase);
    private volatile IReadOnlyList<ManagedServerView> _view = [];
    private volatile HostView _hostView;
    private int _followers;
    private CancellationTokenSource? _follow;

    // ---- hosting (under _gate) ----
    private HostRunState _run;
    private (string Text, bool IsError)? _hostNote;
    private (DateTime At, int Port, IReadOnlyList<ShareAddress> List)? _lan;

    /// <summary>The server this launcher started (its child, in the kill-on-close job); null when none runs.</summary>
    private HostedProcess? _hosted;

    /// <summary>What a server last answered.</summary>
    private sealed record Known(ManagedState State, AdminStatus? Status, string? Note);

    /// <summary>A server of the list, with how to reach it.</summary>
    private sealed record Target(string Id, bool IsLocal, string BaseUrl, string? Token, LocalServerFacts? Local, RemoteServerEntry? Remote, bool Removable);

    public ManagedServers(ManagedServersHost host)
    {
        _host = host ?? throw new ArgumentNullException(nameof(host));
        _hostView = HostNow();
        lock (_gate)
        {
            Rebuild();
        }
    }

    public IReadOnlyList<ManagedServerView> Servers => _view;

    public HostView Host => _hostView;

    public bool NeedsHttpWarning(string address) => AdminAddresses.NeedsHttpWarning(address);

    private static string T(string key) => Strings.T("core.srv." + key);

    private string DefaultFolder => LocalServers.Full(_host.DefaultDataFolder);

    private string BundledProgram => ServerHost.BundledProgram(_host.LauncherFolder);

    private string OutputFile => Path.Combine(_host.LauncherFolder, "logs", "forzamp-server-output.log");

    // ---- the list ------------------------------------------------------------------------------

    private List<Target> Targets()
    {
        var config = _host.Read();
        var list = new List<Target>();
        Dictionary<string, ReadyLine> ready;
        lock (_gate)
        {
            ready = new Dictionary<string, ReadyLine>(_ready, StringComparer.OrdinalIgnoreCase);
        }
        // the launcher's own folder first, then the server's well-known one (a server started by hand), then remembered ones
        foreach (var folder in LocalServers.Candidates(DefaultFolder, config.Folders.Prepend(LocalServers.DefaultDataFolder).Concat(ready.Keys)))
        {
            if (LocalServers.Read(folder, _host.Alive, ready.GetValueOrDefault(folder)) is { } facts)
            {
                var isDefault = string.Equals(folder, DefaultFolder, StringComparison.OrdinalIgnoreCase);
                list.Add(new Target("local:" + folder, true, facts.BaseUrl, facts.Token, facts, null, !isDefault && config.Folders.Contains(folder, StringComparer.OrdinalIgnoreCase)));
            }
        }
        foreach (var r in config.Remote)
        {
            list.Add(new Target(r.Address, false, r.Address, r.Token.Length > 0 ? r.Token : null, null, r, true));
        }
        return list;
    }

    private Target? Find(string id) => Targets().FirstOrDefault(t => string.Equals(t.Id, id, StringComparison.OrdinalIgnoreCase));

    /// <summary>The views from the targets and what each last answered (under the lock); true when one changed.</summary>
    private bool Rebuild()
    {
        var views = new List<ManagedServerView>();
        foreach (var t in Targets())
        {
            var known = _known.GetValueOrDefault(t.Id);
            var state = t switch
            {
                { IsLocal: true, Local.Running: false } => ManagedState.Stopped,
                { Token: null } => ManagedState.NoToken,
                _ => known?.State ?? ManagedState.Checking,
            };
            var note = state switch
            {
                ManagedState.Stopped => null,
                ManagedState.NoToken => t.IsLocal ? T("no_token_local") : T("no_token_remote"),
                _ => known?.Note,
            };
            var status = known?.Status;
            var name = status?.Name is { Length: > 0 } n ? n : t.Remote?.Name is { Length: > 0 } rn ? rn : t.IsLocal ? T("local_name") : ProfileHost(t.BaseUrl);
            var shares = t.IsLocal && t.Local is { Running: true } facts ? Shares(status?.Ports.Http is > 0 and var p ? p : facts.HttpPort, status) : [];
            views.Add(new ManagedServerView(t.Id, name, t.BaseUrl, t.IsLocal, state, status, note)
            {
                PlainHttp = !t.IsLocal && AdminAddresses.NeedsHttpWarning(t.BaseUrl),
                DataFolder = t.Local?.DataFolder,
                ShareAddresses = shares,
                Removable = t.Removable,
            });
        }
        var changed = !views.SequenceEqual(_view);
        _view = views;
        var host = HostNow();
        changed |= !host.Equals(_hostView);
        _hostView = host;
        return changed;
    }

    /// <summary>The addresses a host shares: this PC, the LAN and VPN adapters, the router's public address (UPnP).</summary>
    private List<ShareAddress> Shares(int port, AdminStatus? status)
    {
        if (_lan is not { } cached || cached.Port != port || DateTime.UtcNow - cached.At > TimeSpan.FromSeconds(30))
        {
            _lan = cached = (DateTime.UtcNow, port, AdminAddresses.LanAddresses(port));
        }
        var list = new List<ShareAddress>(cached.List);
        string? upnp = null;
        if (status?.Upnp.ExternalAddress is { Length: > 0 } external)
        {
            upnp = external.Contains(':', StringComparison.Ordinal) && !external.StartsWith('[') ? external[..external.LastIndexOf(':')] : external;
            list.Add(new ShareAddress($"http://{upnp}:{port.ToString(System.Globalization.CultureInfo.InvariantCulture)}", ShareKind.Internet, "UPnP"));
        }

        list.Insert(0, new ShareAddress($"http://127.0.0.1:{port.ToString(System.Globalization.CultureInfo.InvariantCulture)}", ShareKind.ThisPc, ""));
        return list;
    }

    private static string ProfileHost(string address) => Uri.TryCreate(address, UriKind.Absolute, out var u) ? u.Authority : address;

    private void Update(Action change)
    {
        bool changed;
        lock (_gate)
        {
            change();
            changed = Rebuild();
        }
        if (changed)
        {
            _host.Changed();
        }
    }

    // ---- following and refreshing --------------------------------------------------------------

    public void Follow(bool on)
    {
        lock (_gate)
        {
            _followers = Math.Max(0, _followers + (on ? 1 : -1));
            if (_followers > 0 && _follow is null)
            {
                _follow = CancellationTokenSource.CreateLinkedTokenSource(_host.Life);
                _ = FollowAsync(_follow.Token);
            }
            else if (_followers == 0 && _follow is { } running)
            {
                running.Cancel();
                running.Dispose();
                _follow = null;
            }
        }
    }

    private async Task FollowAsync(CancellationToken cancel)
    {
        try
        {
            while (!cancel.IsCancellationRequested)
            {
                await RefreshAsync().ConfigureAwait(false);
                await Task.Delay(_host.Poll, cancel).ConfigureAwait(false);
            }
        }
        catch (OperationCanceledException)
        {
            // no page shows them any more
        }
        catch (ObjectDisposedException)
        {
            // the launcher closed
        }
    }

    public async Task RefreshAsync()
    {
        if (!await _refreshing.WaitAsync(0).ConfigureAwait(false))
        {
            return; // one runs: its answer is as fresh
        }
        try
        {
            var targets = Targets();
            var answers = await Task.WhenAll(targets.Select(async t => (t.Id, Known: await AskAsync(t).ConfigureAwait(false)))).ConfigureAwait(false);
            Update(() =>
            {
                foreach (var (id, known) in answers)
                {
                    if (known is not null)
                    {
                        _known[id] = known;
                    }
                }
                foreach (var gone in _known.Keys.Where(k => !targets.Any(t => string.Equals(t.Id, k, StringComparison.OrdinalIgnoreCase))).ToList())
                {
                    _known.Remove(gone);
                }
                if (_run == HostRunState.Running && !targets.Any(t => t.IsLocal && t.Local is { Running: true }))
                {
                    _run = HostRunState.Stopped; // stopped from its own page, the CLI or a crash
                }
                if (_hosted is { HasExited: true } ended)
                {
                    _host.Note($"server: the hosted server ended (exit {ended.ExitCode})");
                    ended.Dispose();
                    _hosted = null;
                    if (_run is HostRunState.Running or HostRunState.Stopping)
                    {
                        _run = HostRunState.Stopped;
                    }
                }
            });
        }
        finally
        {
            _refreshing.Release();
        }
    }

    /// <summary>One server's status, as a <see cref="Known"/>; null when it is not asked (stopped, no token).</summary>
    private async Task<Known?> AskAsync(Target t)
    {
        if (t.IsLocal && t.Local is { Running: false } || t.Token is null)
        {
            return null;
        }
        var answer = await Client(t).StatusAsync(_host.Life).ConfigureAwait(false);
        Known? before;
        lock (_gate)
        {
            before = _known.GetValueOrDefault(t.Id);
        }
        if (answer.Ok)
        {
            // a run.json whose server answers another bootId is stale (ADMIN_API.md §3): something else holds the port
            if (t.Local is { BootId: { Length: > 0 } boot } && answer.Value!.BootId.Length > 0 && boot != answer.Value.BootId)
            {
                return new Known(ManagedState.Error, null, T("stale"));
            }
            return new Known(ManagedState.Online, answer.Value, null);
        }
        var error = answer.Error!;
        var state = error.Kind switch
        {
            AdminErrorKind.Token => ManagedState.TokenRefused,
            AdminErrorKind.Limited or AdminErrorKind.Locked => ManagedState.Locked,
            AdminErrorKind.Unreachable => ManagedState.Unreachable,
            _ => ManagedState.Error,
        };
        var note = error.Kind switch
        {
            AdminErrorKind.Token => t.IsLocal ? T("token_refused_local") : T("token_refused_remote"),
            AdminErrorKind.NotFound => T("not_admin"),
            _ => error.Message,
        };
        return new Known(state, before?.Status, note);
    }

    private AdminClient Client(Target t) => new(_host.Http, t.BaseUrl, t.Token ?? "", _host.UserAgent);

    /// <summary>Runs one call on a server; a refused token or a lost server shows on its row at once.</summary>
    private async Task<AdminResult<TValue>> On<TValue>(string id, Func<AdminClient, Task<AdminResult<TValue>>> call, bool refreshAfter = false)
    {
        if (Find(id) is not { } t)
        {
            return AdminResult<TValue>.Fail(AdminErrorKind.NotFound, T("not_listed"));
        }
        if (t.IsLocal && t.Local is { Running: false })
        {
            return AdminResult<TValue>.Fail(AdminErrorKind.Stopped, T("stopped"));
        }
        if (t.Token is null)
        {
            return AdminResult<TValue>.Fail(AdminErrorKind.NoToken, t.IsLocal ? T("no_token_local") : T("no_token_remote"));
        }
        var answer = await call(Client(t)).ConfigureAwait(false);
        if (answer.Error is { Kind: AdminErrorKind.Token or AdminErrorKind.Locked or AdminErrorKind.Limited or AdminErrorKind.Unreachable })
        {
            var known = await AskAsync(t).ConfigureAwait(false);
            Update(() =>
            {
                if (known is not null)
                {
                    _known[t.Id] = known;
                }
            });
        }
        else if (refreshAfter && answer.Ok)
        {
            _ = RefreshAsync();
        }
        return answer;
    }

    // ---- adding and removing -------------------------------------------------------------------

    public async Task<AdminResult<ManagedServerView>> AddAsync(string address, string token, bool plainHttpAccepted)
    {
        var url = ClientConfig.ServerBase(address ?? "");
        if (!Uri.TryCreate(url, UriKind.Absolute, out var uri) || uri.Scheme is not ("http" or "https") || uri.Host.Length == 0)
        {
            return AdminResult<ManagedServerView>.Fail(AdminErrorKind.Local, T("invalid_address"));
        }
        token = (token ?? "").Trim();
        if (token.Length == 0)
        {
            return AdminResult<ManagedServerView>.Fail(AdminErrorKind.NoToken, T("token_empty"));
        }
        var plain = AdminAddresses.NeedsHttpWarning(url);
        if (plain && !plainHttpAccepted)
        {
            return AdminResult<ManagedServerView>.Fail(AdminErrorKind.PlainHttp, T("plain_http")); // nothing was sent
        }
        var status = await new AdminClient(_host.Http, url, token, _host.UserAgent).StatusAsync(_host.Life).ConfigureAwait(false);
        if (!status.Ok)
        {
            var error = status.Error!;
            _host.Note($"server admin: {url} refused the add: {error.Kind} {error.Code}");
            return AdminResult<ManagedServerView>.Fail(error.Kind == AdminErrorKind.NotFound ? error with { Message = T("not_admin") } : error);
        }
        try
        {
            _host.Write(c => c with
            {
                Remote = [.. c.Remote.Where(r => !ClientConfig.SameServer(r.Address, url)), new RemoteServerEntry(url, status.Value!.Name, token, plain)],
            });
        }
        catch (LauncherException e)
        {
            return AdminResult<ManagedServerView>.Fail(AdminErrorKind.Local, e.Message);
        }
        _host.Note($"server admin: added {url} ({status.Value!.Name}, version {status.Value.Version}, protocol {status.Value.Protocol})");
        Update(() => _known[url] = new Known(ManagedState.Online, status.Value, null));
        return _view.FirstOrDefault(v => string.Equals(v.Id, url, StringComparison.OrdinalIgnoreCase)) is { } view
            ? AdminResult<ManagedServerView>.Success(view)
            : AdminResult<ManagedServerView>.Fail(AdminErrorKind.Local, T("not_listed"));
    }

    public Task RemoveAsync(string id)
    {
        ArgumentNullException.ThrowIfNull(id);
        try
        {
            if (id.StartsWith("local:", StringComparison.Ordinal))
            {
                var folder = id["local:".Length..];
                _host.Write(c => c with { Folders = [.. c.Folders.Where(f => !string.Equals(LocalServers.Full(f), folder, StringComparison.OrdinalIgnoreCase))] });
                lock (_gate)
                {
                    _ready.Remove(folder);
                }
            }
            else
            {
                _host.Write(c => c with { Remote = [.. c.Remote.Where(r => !ClientConfig.SameServer(r.Address, id))] });
            }
        }
        catch (LauncherException e)
        {
            _host.Note($"server admin: {e.Message}");
        }
        Update(() => _known.Remove(id));
        return Task.CompletedTask;
    }

    public string? LocalFolderProblem(string folder)
    {
        if (string.IsNullOrWhiteSpace(folder) || !Directory.Exists(folder))
        {
            return T("folder_missing");
        }
        return File.Exists(Path.Combine(folder, LocalServers.TokenFile)) ? null : T("no_admin_token");
    }

    public Task<AdminResult<ManagedServerView>> AddLocalFolderAsync(string folder)
    {
        if (LocalFolderProblem(folder) is { } problem)
        {
            return Task.FromResult(AdminResult<ManagedServerView>.Fail(AdminErrorKind.Local, problem));
        }
        var full = LocalServers.Full(folder);
        try
        {
            if (!string.Equals(full, DefaultFolder, StringComparison.OrdinalIgnoreCase))
            {
                _host.Write(c => c.Folders.Contains(full, StringComparer.OrdinalIgnoreCase) ? c : c with { Folders = [.. c.Folders, full] });
            }
        }
        catch (LauncherException e)
        {
            return Task.FromResult(AdminResult<ManagedServerView>.Fail(AdminErrorKind.Local, e.Message));
        }
        Update(() => { });
        _ = RefreshAsync();
        return Task.FromResult(_view.FirstOrDefault(v => string.Equals(v.DataFolder, full, StringComparison.OrdinalIgnoreCase)) is { } view
            ? AdminResult<ManagedServerView>.Success(view)
            : AdminResult<ManagedServerView>.Fail(AdminErrorKind.Local, T("not_listed")));
    }

    // ---- the routes ----------------------------------------------------------------------------

    public async Task<AdminResult<AdminStatus>> StatusAsync(string id)
    {
        var answer = await On(id, c => c.StatusAsync(_host.Life)).ConfigureAwait(false);
        if (answer.Ok)
        {
            Update(() => _known[id] = new Known(ManagedState.Online, answer.Value, null));
        }
        return answer;
    }

    public Task<AdminResult<IReadOnlyList<AdminPlayer>>> PlayersAsync(string id) => On(id, c => c.PlayersAsync(_host.Life));

    public Task<AdminResult<bool>> KickAsync(string id, string gamertag) => Audit(id, $"kick {gamertag}", On(id, c => c.KickAsync(gamertag, _host.Life), refreshAfter: true));

    public Task<AdminResult<IReadOnlyList<AdminBan>>> BansAsync(string id) => On(id, c => c.BansAsync(_host.Life));

    public Task<AdminResult<bool>> BanAsync(string id, string gamertag, bool withIpHash) =>
        Audit(id, $"ban {gamertag}{(withIpHash ? " with ip hash" : "")}", On(id, c => c.BanAsync(gamertag, withIpHash, _host.Life), refreshAfter: true));

    public Task<AdminResult<bool>> UnbanAsync(string id, string gamertag) => Audit(id, $"unban {gamertag}", On(id, c => c.UnbanAsync(gamertag, _host.Life)));

    public Task<AdminResult<string>> ResetPinAsync(string id, string gamertag) => Audit(id, $"reset-pin {gamertag}", On(id, c => c.ResetPinAsync(gamertag, _host.Life)));

    public Task<AdminResult<IReadOnlyList<AdminReport>>> ReportsAsync(string id, string state) => On(id, c => c.ReportsAsync(state, _host.Life));

    public Task<AdminResult<bool>> CloseReportAsync(string id, string reportId, ReportOutcome outcome) =>
        Audit(id, $"close report {reportId}", On(id, c => c.CloseReportAsync(reportId, outcome, _host.Life)));

    public Task<AdminResult<bool>> DeleteReportAsync(string id, string reportId) => Audit(id, $"delete report {reportId}", On(id, c => c.DeleteReportAsync(reportId, _host.Life)));

    public Task<AdminResult<AdminSettings>> SettingsAsync(string id) => On(id, c => c.SettingsAsync(_host.Life));

    public Task<AdminResult<AdminSettings>> PatchSettingsAsync(string id, AdminSettingsPatch patch) =>
        Audit(id, "settings", On(id, c => c.PatchSettingsAsync(patch, _host.Life), refreshAfter: true));

    public Task<AdminResult<AdminPrivacy>> PrivacyAsync(string id) => On(id, c => c.PrivacyAsync(_host.Life));

    public Task<AdminResult<bool>> SavePrivacyAsync(string id, string markdown) => Audit(id, "privacy saved", On(id, c => c.SavePrivacyAsync(markdown, _host.Life)));

    public Task<AdminResult<bool>> ResetPrivacyAsync(string id) => Audit(id, "privacy reset", On(id, c => c.ResetPrivacyAsync(_host.Life)));

    public Task<AdminResult<AdminLogs>> LogsAsync(string id, string? cursor, int waitSeconds, CancellationToken cancel) =>
        On(id, c => c.LogsAsync(cursor, waitSeconds, cancel));

    public Task<AdminResult<AdminBackup>> CreateBackupAsync(string id) => Audit(id, "backup", On(id, c => c.CreateBackupAsync(_host.Life), refreshAfter: true));

    public Task<AdminResult<IReadOnlyList<AdminBackup>>> BackupsAsync(string id) => On(id, c => c.BackupsAsync(_host.Life));

    public Task<AdminResult<string>> DownloadBackupAsync(string id, string backupId, string folder, CancellationToken cancel) =>
        Audit(id, $"download backup {backupId}", On(id, c => c.DownloadBackupAsync(backupId, folder, cancel)));

    public Task<AdminResult<bool>> RestartAsync(string id) => Audit(id, "restart", On(id, c => c.RestartAsync(_host.Life), refreshAfter: true));

    public async Task<AdminResult<bool>> StopAsync(string id)
    {
        var answer = await Audit(id, "stop", On(id, c => c.StopAsync(_host.Life))).ConfigureAwait(false);
        if (answer.Ok)
        {
            _ = Task.Run(async () =>
            {
                // the server drains, then exits: the row turns "stopped" when its run.json is gone
                for (var i = 0; i < 10 && !_host.Life.IsCancellationRequested; i++)
                {
                    await Task.Delay(1000, _host.Life).ConfigureAwait(false);
                    await RefreshAsync().ConfigureAwait(false);
                }
            });
        }
        return answer;
    }

    /// <summary>The launcher's own line for what it asked (never a token or a PIN); the server writes its audit line too.</summary>
    private async Task<AdminResult<TValue>> Audit<TValue>(string id, string action, Task<AdminResult<TValue>> call)
    {
        var answer = await call.ConfigureAwait(false);
        _host.Note($"server admin: {action} on {id}: {(answer.Ok ? "done" : $"{answer.Error!.Kind} {answer.Error.Code}")}");
        return answer;
    }

    public Task<ReachabilityResult> TestReachabilityAsync(string id)
    {
        if (Find(id) is not { } t)
        {
            return Task.FromResult(new ReachabilityResult(null, null, null, T("not_listed")));
        }
        AdminStatus? status;
        lock (_gate)
        {
            status = _known.GetValueOrDefault(t.Id)?.Status;
        }
        // the server's own last `check` (ADMIN_API.md §4.1): never probed by the status route itself, and nobody else is asked
        return Task.FromResult(status?.Reachable is { Both: { } reachable } check
            ? new ReachabilityResult(check.Tcp, check.Udp, status.Upnp.ExternalAddress, reachable ? T("reach_yes") : check.Tcp == true ? T("reach_tcp_only") : T("reach_no"))
            : new ReachabilityResult(null, null, null, T("reach_cant")));
    }

    // ---- hosting -------------------------------------------------------------------------------

    private string? ProgramPath()
    {
        var picked = _host.Read().Program;
        if (picked.Length > 0 && File.Exists(picked))
        {
            return picked;
        }
        return File.Exists(BundledProgram) ? BundledProgram : null;
    }

    private HostView HostNow()
    {
        var local = _view.FirstOrDefault(v => v.IsLocal && v.State is not ManagedState.Stopped && string.Equals(v.DataFolder, DefaultFolder, StringComparison.OrdinalIgnoreCase));
        var run = _run switch
        {
            HostRunState.Starting or HostRunState.Stopping or HostRunState.Failed => _run,
            _ => local is not null ? HostRunState.Running : HostRunState.Stopped,
        };
        return new HostView(
            ProgramPath(),
            run,
            _hostNote?.Text,
            _hostNote?.IsError ?? false,
            [.. SafeGames().Select(g => g.Game)],
            DefaultFolder,
            Platform.WineHost.Detected,
            run == HostRunState.Running ? local?.Address : null,
            _hosted is { HasExited: false });
    }

    private IReadOnlyList<(string Game, string Folder)> SafeGames()
    {
        try
        {
            // every installed title the servers know (SERVER.md §4.1, §4.2a); a refused --game-dir costs that game only, never the start
            return [.. _host.Games().Where(g => ServerHost.ServedGames.Contains(g.Game, StringComparer.OrdinalIgnoreCase))];
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException or LauncherException)
        {
            return [];
        }
    }

    public string? ProgramProblem(string path) => ServerHost.ProgramProblem(path);

    public Task<AdminResult<bool>> UseProgramAsync(string path)
    {
        if (ProgramProblem(path) is { } problem)
        {
            return Task.FromResult(AdminResult<bool>.Fail(AdminErrorKind.Local, problem));
        }
        try
        {
            _host.Write(c => c with { Program = Path.GetFullPath(path) });
        }
        catch (LauncherException e)
        {
            return Task.FromResult(AdminResult<bool>.Fail(AdminErrorKind.Local, e.Message));
        }
        _host.Note($"server: using the program {path}");
        Update(() => _hostNote = (T("program_chosen"), false));
        return Task.FromResult(AdminResult<bool>.Success(true));
    }

    public async Task<AdminResult<bool>> StartHostAsync()
    {
        if (ProgramPath() is not { } exe)
        {
            return AdminResult<bool>.Fail(AdminErrorKind.Local, T("no_program"));
        }
        var folder = DefaultFolder;
        if (LocalServers.Read(folder, _host.Alive) is { Running: true })
        {
            await RefreshAsync().ConfigureAwait(false);
            return AdminResult<bool>.Success(true); // already running: the launcher never starts a second one
        }
        var games = SafeGames();
        lock (_gate)
        {
            if (_run is HostRunState.Starting or HostRunState.Stopping)
            {
                return AdminResult<bool>.Success(true);
            }
            _run = HostRunState.Starting;
        }
        // Zero games is fine (M1b, SERVER.md §4.2): the server starts for identity and friends; a game added later needs a new start.
        Update(() => _hostNote = (T("starting"), false));
        // --name only on a first start (no server.toml yet): the flag wins over server.toml, so passing it again would undo
        // the host's own rename.
        var name = File.Exists(Path.Combine(folder, "server.toml")) || _host.PlayerName() is not { Length: > 0 } player ? null : Strings.F("core.srv.default_name", ("name", player));
        var args = ServerHost.HostArguments(folder, games, name, Environment.ProcessId);
        AdminResult<ReadyLine> result;
        HostedProcess? process;
        try
        {
            (result, process) = await ServerHost.StartAsync(exe, args, folder, OutputFile, ServerHost.ReadyTimeout, _host.Note, _host.Life).ConfigureAwait(false);
        }
        catch (OperationCanceledException)
        {
            return AdminResult<bool>.Fail(AdminErrorKind.Local, T("stopped"));
        }
        if (!result.Ok)
        {
            Update(() => (_run, _hostNote) = (HostRunState.Failed, (result.Error!.Message, true)));
            return result.As<bool>();
        }
        var ready = result.Value!;
        var at = ready.DataDir is { Length: > 0 } dir ? LocalServers.Full(dir) : folder;
        Update(() =>
        {
            _hosted = process;
            _ready[at] = ready;
            (_run, _hostNote) = (HostRunState.Running, (T("running"), false));
        });
        await RefreshAsync().ConfigureAwait(false);
        return AdminResult<bool>.Success(true);
    }

    public async Task<AdminResult<bool>> StopHostAsync()
    {
        HostedProcess? hosted;
        lock (_gate)
        {
            hosted = _hosted;
            if (_run == HostRunState.Stopping)
            {
                return AdminResult<bool>.Success(true);
            }
        }
        if (hosted is null || hosted.HasExited)
        {
            return AdminResult<bool>.Fail(AdminErrorKind.Stopped, T("stopped"));
        }
        Update(() => (_run, _hostNote) = (HostRunState.Stopping, (T("stopping"), false)));
        var stopped = await StopOwnedAsync(hosted, ServerHost.StopTimeout, _host.Life).ConfigureAwait(false);
        Update(() =>
        {
            if (ReferenceEquals(_hosted, hosted))
            {
                _hosted.Dispose();
                _hosted = null;
            }
            (_run, _hostNote) = (HostRunState.Stopped, (stopped ? T("stopped_clean") : T("stopped_forced"), false));
        });
        await RefreshAsync().ConfigureAwait(false);
        return AdminResult<bool>.Success(true);
    }

    /// <summary>
    /// <c>POST /admin/v1/stop</c> (Bearer: the data folder's admin-token), then waits for the process to end; ends it by force
    /// after <paramref name="timeout"/>. True when it stopped by itself.
    /// </summary>
    private async Task<bool> StopOwnedAsync(HostedProcess hosted, TimeSpan timeout, CancellationToken cancel)
    {
        var deadline = DateTime.UtcNow + timeout;
        if (LocalServers.Read(DefaultFolder, _host.Alive) is { Token: { } token } facts)
        {
            using var limit = CancellationTokenSource.CreateLinkedTokenSource(cancel);
            limit.CancelAfter(timeout);
            var answer = await new AdminClient(_host.Http, facts.BaseUrl, token, _host.UserAgent).StopAsync(limit.Token).ConfigureAwait(false);
            _host.Note($"server: stop asked: {(answer.Ok ? "done" : $"{answer.Error!.Kind} {answer.Error.Code}")}");
        }
        try
        {
            while (!hosted.HasExited && DateTime.UtcNow < deadline)
            {
                await Task.Delay(200, cancel).ConfigureAwait(false);
            }
        }
        catch (OperationCanceledException)
        {
            // the launcher closes: no more waiting
        }
        if (hosted.HasExited)
        {
            _host.Note($"server: stopped (exit {hosted.ExitCode})");
            return true;
        }
        _host.Note("server: did not stop in time; ended");
        hosted.Kill();
        return false;
    }

    /// <summary>
    /// The launcher is closing (PLAYER_HOSTED.md §9.6): the server it started is asked to stop and given
    /// <paramref name="timeout"/>, then ended. Should even this not run (a crash, a kill), the job object ends it.
    /// </summary>
    internal async Task ShutdownAsync(TimeSpan timeout)
    {
        HostedProcess? hosted;
        lock (_gate)
        {
            hosted = _hosted;
            _hosted = null;
        }
        if (hosted is null)
        {
            return;
        }
        using (hosted)
        {
            if (!hosted.HasExited)
            {
                await StopOwnedAsync(hosted, timeout, CancellationToken.None).ConfigureAwait(false);
            }
        }
    }

    public Task<string> FixFirewallAsync() =>
        ProgramPath() is { } exe ? ServerHost.FixFirewallAsync(Path.GetFullPath(exe), _host.Note) : Task.FromResult(T("no_program"));

    public void Dispose()
    {
        lock (_gate)
        {
            _follow?.Cancel();
            _follow?.Dispose();
            _follow = null;
            _hosted?.Kill();
            _hosted?.Dispose();
            _hosted = null;
        }
        _refreshing.Dispose();
    }
}
