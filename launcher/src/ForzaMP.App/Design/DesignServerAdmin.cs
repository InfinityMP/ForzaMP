// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-or-later; see LICENSE.
using System.IO;
using ForzaMP.Core.Servers;

namespace ForzaMP.App.Design;

/// <summary>
/// The demo's managed servers (<c>--demo</c>): "Alex's Server" running on this PC (3 of 16, UPnP mapped, LAN and
/// Tailscale addresses) and "Horizon VM", a remote server over https (9 of 16, one queued). Every action answers after a
/// short delay as the real one would; nothing touches the network, the disk or a process.
/// </summary>
public sealed class DesignServerAdmin : IServerAdmin
{
    private const string LocalId = @"local:C:\Users\Alex\AppData\Local\ForzaMP\Server";
    private const string RemoteId = "https://vm.example.net:8140";
    private readonly Action _changed;
    private readonly Lock _gate = new();
    private readonly Dictionary<string, List<AdminPlayer>> _players;
    private readonly Dictionary<string, List<AdminBan>> _bans;
    private readonly Dictionary<string, List<AdminReport>> _reports;
    private readonly Dictionary<string, AdminSettings> _settings;
    private readonly Dictionary<string, List<AdminBackup>> _backups;
    private readonly Dictionary<string, AdminPrivacy> _privacy;
    private long _logId = 1200;
    private bool _localRunning = true;

    public DesignServerAdmin(Action changed)
    {
        _changed = changed;
        var now = DateTimeOffset.UtcNow;
        _players = new()
        {
            [LocalId] =
            [
                new AdminPlayer("Alex", "fh2", "playing", "fh2-freeroam-1", now.AddMinutes(-42)),
                new AdminPlayer("Luna", "fh2", "playing", "fh2-freeroam-1", now.AddMinutes(-31)),
                new AdminPlayer("Mateus", null, "online", null, now.AddMinutes(-5)),
            ],
            [RemoteId] =
            [
                new AdminPlayer("Kai", "fh2", "playing", "fh2-race-3", now.AddHours(-2)),
                new AdminPlayer("Sofia", "fm5", "playing", "fm5-race-1", now.AddMinutes(-50)),
                new AdminPlayer("Rin", "fh2", "queued", null, now.AddMinutes(-1)),
                new AdminPlayer("Jonas", null, "online", null, now.AddMinutes(-12)),
            ],
        };
        _bans = new()
        {
            [LocalId] = [new AdminBan("DriftKing99", now.AddDays(-3), true)],
            [RemoteId] = [new AdminBan("Spammer01", now.AddDays(-9), false), new AdminBan("Griefer", now.AddDays(-1), true)],
        };
        _reports = new()
        {
            [LocalId] = [new AdminReport("41", "Luna", "DriftKing99", "harassment", "Kept ramming me in free roam.", "open", now.AddHours(-20), null)],
            [RemoteId] =
            [
                new AdminReport("7", "Kai", "Griefer", "disruption", "Blocks the start line every race.", "closed", now.AddDays(-2), "Banned the player"),
                new AdminReport("9", "Sofia", "Shellshock", "hate", "", "open", now.AddHours(-3), null),
            ],
        };
        _settings = new()
        {
            [LocalId] = new AdminSettings("Alex's Server", 16, true),
            [RemoteId] = new AdminSettings("Horizon VM", 16, true),
        };
        _backups = new()
        {
            [LocalId] = [new AdminBackup("20261123T030000Z-auto", 18_400_000, now.AddHours(-9), true)],
            [RemoteId] = [new AdminBackup("20261123T030000Z-auto", 96_200_000, now.AddHours(-9), true), new AdminBackup("20261122T181500Z-manual", 95_800_000, now.AddDays(-1), false)],
        };
        _privacy = new()
        {
            [LocalId] = new AdminPrivacy("# Privacy\n\nThis server keeps your gamertag, a hash of your PIN, your friends and your race times.\n", true, "3f9a1c0d2e7b"),
            [RemoteId] = new AdminPrivacy("# Horizon VM privacy policy\n\nWe keep what the game sends: times, ghosts, liveries. Ask Kai to delete your data.\n", false, "a81b44e09c21"),
        };
    }

    private static readonly IReadOnlyList<ShareAddress> LocalShares =
    [
        new("http://127.0.0.1:8140", ShareKind.ThisPc, ""),
        new("http://192.168.1.20:8140", ShareKind.Lan, "Ethernet"),
        new("http://100.101.7.42:8140", ShareKind.Vpn, "Tailscale"),
        new("http://203.0.113.7:8140", ShareKind.Internet, "UPnP"),
    ];

    private AdminStatus StatusOf(string id)
    {
        var s = _settings[id];
        var players = _players[id];
        var local = id == LocalId;
        return new AdminStatus(
            "4.0.0",
            1,
            local ? "b0d7-local" : "b0d7-vm",
            DateTimeOffset.UtcNow.AddHours(local ? -3.2 : -50),
            s.Name,
            local ? ["fh2"] : ["fh2", "fm5"],
            new AdminPorts(8140, 8140, s.LanDiscovery ? 8141 : null),
            s.Capacity,
            players.Count(p => p.State == "playing"),
            players.Count(p => p.State == "queued"),
            local ? 1 : 3,
            local ? new AdminUpnp(true, true, true, "203.0.113.7", null) : new AdminUpnp(false, false, false, null, null),
            local ? null : new AdminReach(true, true, DateTimeOffset.UtcNow.AddHours(-1)),
            new AdminData(local ? 2_100_000 : 9_800_000, local ? 14_300_000 : 86_000_000, "5", "1", 2_000_000_000),
            DateTimeOffset.UtcNow.AddHours(-9))
        {
            Features = ["lobbies", "invites", "queue", "fm5"],
            GamesRefused = local ? [new AdminGameRefused("fm5", "no_folder")] : [],
        };
    }

    public IReadOnlyList<ManagedServerView> Servers
    {
        get
        {
            lock (_gate)
            {
                return
                [
                    new ManagedServerView(LocalId, _settings[LocalId].Name, "http://127.0.0.1:8140", true, _localRunning ? ManagedState.Online : ManagedState.Stopped,
                        _localRunning ? StatusOf(LocalId) : null, null)
                    {
                        DataFolder = LocalId["local:".Length..],
                        ShareAddresses = _localRunning ? LocalShares : [],
                    },
                    new ManagedServerView(RemoteId, _settings[RemoteId].Name, RemoteId, false, ManagedState.Online, StatusOf(RemoteId), null) { Removable = true },
                ];
            }
        }
    }

    public HostView Host => new(@"C:\Games\ForzaMP\server\forzamp-server.exe", _localRunning ? HostRunState.Running : HostRunState.Stopped, null, false, ["fh2"],
        LocalId["local:".Length..], false, _localRunning ? "http://127.0.0.1:8140" : null, _localRunning);

    public void Follow(bool on)
    {
    }

    public Task RefreshAsync() => Task.CompletedTask;

    public bool NeedsHttpWarning(string address) => AdminAddresses.NeedsHttpWarning(address);

    private static Task Pause(int ms = 400) => Task.Delay(ms);

    private void Changed() => _changed();

    public async Task<AdminResult<ManagedServerView>> AddAsync(string address, string token, bool plainHttpAccepted)
    {
        await Pause().ConfigureAwait(false);
        if (NeedsHttpWarning(address) && !plainHttpAccepted)
        {
            return AdminResult<ManagedServerView>.Fail(AdminErrorKind.PlainHttp, ForzaMP.Core.Strings.T("core.srv.plain_http"));
        }
        return token.Trim().Length == 43 && Servers.FirstOrDefault(s => s.Id == RemoteId) is { } vm
            ? AdminResult<ManagedServerView>.Success(vm)
            : AdminResult<ManagedServerView>.Fail(AdminErrorKind.Token, ForzaMP.Core.Strings.T("core.srv.token_refused"));
    }

    public Task RemoveAsync(string id) => Task.CompletedTask;

    public Task<AdminResult<ManagedServerView>> AddLocalFolderAsync(string folder) =>
        Task.FromResult(AdminResult<ManagedServerView>.Fail(AdminErrorKind.Local, ForzaMP.Core.Strings.T("core.srv.no_admin_token")));

    public string? LocalFolderProblem(string folder) => ForzaMP.Core.Strings.T("core.srv.no_admin_token");

    public async Task<AdminResult<AdminStatus>> StatusAsync(string id)
    {
        await Pause(150).ConfigureAwait(false);
        lock (_gate)
        {
            return AdminResult<AdminStatus>.Success(StatusOf(id));
        }
    }

    public async Task<AdminResult<IReadOnlyList<AdminPlayer>>> PlayersAsync(string id)
    {
        await Pause().ConfigureAwait(false);
        lock (_gate)
        {
            return AdminResult<IReadOnlyList<AdminPlayer>>.Success([.. _players[id]]);
        }
    }

    public async Task<AdminResult<bool>> KickAsync(string id, string gamertag)
    {
        await Pause().ConfigureAwait(false);
        lock (_gate)
        {
            _players[id].RemoveAll(p => p.Gamertag == gamertag);
        }
        Changed();
        return AdminResult<bool>.Success(true);
    }

    public async Task<AdminResult<IReadOnlyList<AdminBan>>> BansAsync(string id)
    {
        await Pause(150).ConfigureAwait(false);
        lock (_gate)
        {
            return AdminResult<IReadOnlyList<AdminBan>>.Success([.. _bans[id]]);
        }
    }

    public async Task<AdminResult<bool>> BanAsync(string id, string gamertag, bool withIpHash)
    {
        await Pause().ConfigureAwait(false);
        lock (_gate)
        {
            _players[id].RemoveAll(p => p.Gamertag == gamertag);
            _bans[id].RemoveAll(b => b.Gamertag == gamertag);
            _bans[id].Add(new AdminBan(gamertag, DateTimeOffset.UtcNow, withIpHash));
        }
        Changed();
        return AdminResult<bool>.Success(true);
    }

    public async Task<AdminResult<bool>> UnbanAsync(string id, string gamertag)
    {
        await Pause().ConfigureAwait(false);
        lock (_gate)
        {
            _bans[id].RemoveAll(b => b.Gamertag == gamertag);
        }
        return AdminResult<bool>.Success(true);
    }

    public async Task<AdminResult<string>> ResetPinAsync(string id, string gamertag)
    {
        await Pause().ConfigureAwait(false);
        return AdminResult<string>.Success("730148");
    }

    public async Task<AdminResult<IReadOnlyList<AdminReport>>> ReportsAsync(string id, string state)
    {
        await Pause().ConfigureAwait(false);
        lock (_gate)
        {
            return AdminResult<IReadOnlyList<AdminReport>>.Success([.. _reports[id].Where(r => state == "all" || r.State == state)]);
        }
    }

    public async Task<AdminResult<bool>> CloseReportAsync(string id, string reportId, ReportOutcome outcome)
    {
        await Pause().ConfigureAwait(false);
        lock (_gate)
        {
            var list = _reports[id];
            var at = list.FindIndex(r => r.Id == reportId);
            if (at >= 0)
            {
                list[at] = list[at] with { State = "closed", Outcome = ReportOutcomes.Wire(outcome) };
            }
        }
        return AdminResult<bool>.Success(true);
    }

    public async Task<AdminResult<bool>> DeleteReportAsync(string id, string reportId)
    {
        await Pause().ConfigureAwait(false);
        lock (_gate)
        {
            _reports[id].RemoveAll(r => r.Id == reportId);
        }
        return AdminResult<bool>.Success(true);
    }

    public async Task<AdminResult<AdminSettings>> SettingsAsync(string id)
    {
        await Pause(150).ConfigureAwait(false);
        lock (_gate)
        {
            return AdminResult<AdminSettings>.Success(_settings[id]);
        }
    }

    public async Task<AdminResult<AdminSettings>> PatchSettingsAsync(string id, AdminSettingsPatch patch)
    {
        ArgumentNullException.ThrowIfNull(patch);
        await Pause().ConfigureAwait(false);
        AdminSettings now;
        lock (_gate)
        {
            var s = _settings[id];

            now = _settings[id] = s with
            {
                Name = patch.Name ?? s.Name,
                Capacity = patch.Capacity ?? s.Capacity,
                LanDiscovery = patch.LanDiscovery ?? s.LanDiscovery,
            };
        }
        Changed();
        return AdminResult<AdminSettings>.Success(now);
    }

    public async Task<AdminResult<AdminPrivacy>> PrivacyAsync(string id)
    {
        await Pause(150).ConfigureAwait(false);
        lock (_gate)
        {
            return AdminResult<AdminPrivacy>.Success(_privacy[id]);
        }
    }

    public async Task<AdminResult<bool>> SavePrivacyAsync(string id, string markdown)
    {
        await Pause().ConfigureAwait(false);
        lock (_gate)
        {
            _privacy[id] = new AdminPrivacy(markdown, false, "c0ffee123456");
        }
        return AdminResult<bool>.Success(true);
    }

    public async Task<AdminResult<bool>> ResetPrivacyAsync(string id)
    {
        await Pause().ConfigureAwait(false);
        lock (_gate)
        {
            _privacy[id] = new AdminPrivacy("# Privacy\n\nThe server's built-in policy.\n", true, "3f9a1c0d2e7b");
        }
        return AdminResult<bool>.Success(true);
    }

    private static readonly (string Level, string Message, (string, string)[] Fields)[] DemoLines =
    [
        ("info", "session started", [("gamertag", "g:4f1a"), ("game", "fh2")]),
        ("info", "lobby seat taken", [("lobby", "fh2-freeroam-1"), ("seats", "3")]),
        ("debug", "heartbeat", [("sessions", "3")]),
        ("warn", "upnp lease renewal slow", [("ms", "2400")]),
        ("info", "report filed", [("report", "41")]),
        ("info", "management action", [("action", "kick"), ("via", "api")]),
        ("error", "engine restarted", [("lobby", "fh2-race-2"), ("after_ms", "1000")]),
    ];

    public async Task<AdminResult<AdminLogs>> LogsAsync(string id, string? cursor, int waitSeconds, CancellationToken cancel)
    {
        var lines = new List<AdminLogLine>();
        if (cursor is null)
        {
            await Pause(150).ConfigureAwait(false);
            for (var i = 0; i < 14; i++)
            {
                lines.Add(Line(DateTimeOffset.UtcNow.AddSeconds(-(14 - i) * 9)));
            }
        }
        else
        {
            await Task.Delay(TimeSpan.FromSeconds(Math.Min(2.5, Math.Max(0.2, waitSeconds))), cancel).ConfigureAwait(false);
            lines.Add(Line(DateTimeOffset.UtcNow));
        }
        return AdminResult<AdminLogs>.Success(new AdminLogs("boot1:" + _logId, lines, false));
    }

    private AdminLogLine Line(DateTimeOffset at)
    {
        var n = Interlocked.Increment(ref _logId);
        var (level, message, fields) = DemoLines[n % DemoLines.Length];
        return new AdminLogLine(at, level, n.ToString(System.Globalization.CultureInfo.InvariantCulture), message, [.. fields.Select(f => new KeyValuePair<string, string>(f.Item1, f.Item2))]);
    }

    public async Task<AdminResult<AdminBackup>> CreateBackupAsync(string id)
    {
        await Pause(900).ConfigureAwait(false);
        var backup = new AdminBackup(DateTimeOffset.UtcNow.ToString("yyyyMMdd'T'HHmmss'Z'-'manual'", System.Globalization.CultureInfo.InvariantCulture), 18_600_000, DateTimeOffset.UtcNow);
        lock (_gate)
        {
            _backups[id].Add(backup);
        }
        return AdminResult<AdminBackup>.Success(backup);
    }

    public async Task<AdminResult<IReadOnlyList<AdminBackup>>> BackupsAsync(string id)
    {
        await Pause(150).ConfigureAwait(false);
        lock (_gate)
        {
            return AdminResult<IReadOnlyList<AdminBackup>>.Success([.. _backups[id]]);
        }
    }

    public async Task<AdminResult<string>> DownloadBackupAsync(string id, string backupId, string folder, CancellationToken cancel)
    {
        await Pause(900).ConfigureAwait(false);
        return AdminResult<string>.Success(Path.Combine(folder, backupId + ".zip"));
    }

    public async Task<AdminResult<bool>> RestartAsync(string id)
    {
        await Pause().ConfigureAwait(false);
        return AdminResult<bool>.Success(true);
    }

    public async Task<AdminResult<bool>> StopAsync(string id)
    {
        await Pause().ConfigureAwait(false);
        if (id == LocalId)
        {
            lock (_gate)
            {
                _localRunning = false;
            }
            Changed();
        }
        return AdminResult<bool>.Success(true);
    }

    public async Task<ReachabilityResult> TestReachabilityAsync(string id)
    {
        await Pause(1200).ConfigureAwait(false);
        return new ReachabilityResult(true, true, "203.0.113.7", ForzaMP.Core.Strings.T("core.srv.reach_yes"));
    }


    public string? ProgramProblem(string path) => ServerHost.ProgramProblem(path);

    public Task<AdminResult<bool>> UseProgramAsync(string path) => Task.FromResult(AdminResult<bool>.Success(true));

    public async Task<AdminResult<bool>> StartHostAsync()
    {
        await Pause(1500).ConfigureAwait(false);
        lock (_gate)
        {
            _localRunning = true;
        }
        Changed();
        return AdminResult<bool>.Success(true);
    }

    public async Task<AdminResult<bool>> StopHostAsync()
    {
        await Pause().ConfigureAwait(false);
        lock (_gate)
        {
            _localRunning = false;
        }
        Changed();
        return AdminResult<bool>.Success(true);
    }

    public async Task<string> FixFirewallAsync()
    {
        await Pause().ConfigureAwait(false);
        return ForzaMP.Core.Strings.T("core.srv.firewall_done");
    }
}
