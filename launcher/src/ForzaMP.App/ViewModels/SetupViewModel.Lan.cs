// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-or-later; see LICENSE.
using System.Collections.ObjectModel;
using System.Globalization;
using System.Windows.Input;
using ForzaMP.Core.Net;

namespace ForzaMP.App.ViewModels;

/// <summary>
/// "On your network" under the address on Choose a Server (SERVER.md §11): while that page shows, a LAN discovery round every
/// 5 s (answers for 1 s), each server that answered a row (its name, games, players and capacity, full, version). Choosing one
/// asks its <c>baseUrl</c> as a typed address would be asked (the answer is a hint, never trust), then connects. Nothing is
/// asked while the page is not showing.
/// </summary>
public sealed partial class SetupViewModel
{
    private CancellationTokenSource? _lanStop;
    private bool _lanSearched;

    /// <summary>The servers that answered the last round.</summary>
    public ObservableCollection<AdminItemRow> LanServers { get; } = [];

    public bool HasLanServers => LanServers.Count > 0;

    /// <summary>Under the heading while the list is empty: still looking, or nobody answered.</summary>
    public string LanNote => LanServers.Count > 0 ? "" : _lanSearched ? S["setup.server.lan_none"] : S["setup.server.lan_searching"];

    /// <summary>Starts the rounds while Choose a Server shows, stops them otherwise.</summary>
    private void FollowLan(bool on)
    {
        if (on == _lanStop is not null)
        {
            return;
        }
        if (!on)
        {
            _lanStop!.Cancel();
            _lanStop.Dispose();
            _lanStop = null;
            return;
        }
        _lanStop = new CancellationTokenSource();
        _ = LanLoopAsync(_lanStop.Token);
        _ = OnlineLoopAsync(_lanStop.Token);
    }

    private async Task LanLoopAsync(CancellationToken stop)
    {
        while (!stop.IsCancellationRequested)
        {
            try
            {
                var found = await Launcher.DiscoverLanAsync(LanDiscovery.Window, stop).ConfigureAwait(true);
                ShowLan(found);
                await Task.Delay(LanDiscovery.Repeat - LanDiscovery.Window, stop).ConfigureAwait(true);
            }
            catch (OperationCanceledException)
            {
                return;
            }
        }
    }

    private void ShowLan(IReadOnlyList<LanServer> found)
    {
        var rows = found.Select(s => (s.BaseUrl, s.Name, Detail: LanDetail(s))).ToList();
        var first = !_lanSearched;
        _lanSearched = true;
        if (!LanServers.Select(r => (r.Key, r.Title, r.Detail)).SequenceEqual(rows))
        {
            LanServers.Clear();
            foreach (var (baseUrl, name, detail) in rows)
            {
                LanServers.Add(new AdminItemRow(baseUrl, name, detail, "muted", RelayCommand.Async(() => JoinLanAsync(baseUrl)), "Icon.Server", baseUrl));
            }
        }
        else if (!first)
        {
            return;
        }
        Raise(nameof(HasLanServers));
        Raise(nameof(LanNote));
    }

    /// <summary>"Forza Horizon 2, Forza Horizon 3 · 3/16 players · Full · ForzaMP Server 4.0.0".</summary>
    private string LanDetail(LanServer s)
    {
        var parts = new List<string>
        {
            s.Games.Count == 0 ? S["setup.server.lan_no_games"] : string.Join(", ", s.Games.Select(HostServerViewModel.GameName)),
            S.Format("setup.server.lan_players", ("players", s.Players.ToString(CultureInfo.CurrentCulture)), ("total", s.Capacity.ToString(CultureInfo.CurrentCulture))),
        };
        if (s.Full)
        {
            parts.Add(S["setup.server.lan_full"]);
        }
        if (s.Version is { } version)
        {
            parts.Add(S.Format("setup.server.lan_version", ("version", version)));
        }
        return string.Join(" · ", parts);
    }

    /// <summary>A server from the list: its address asked as a typed one, then Connect when it answered as a ForzaMP server.</summary>
    private async Task JoinLanAsync(string baseUrl)
    {
        if (_probing || Launcher.Session.Busy || _step != SetupStep.Server)
        {
            return;
        }
        Address = ProfileForm.HostOf(baseUrl);
        _pickedAddress = baseUrl;
        await ProbeAsync().ConfigureAwait(true);
        if (_probe is { Ok: true } && _step == SetupStep.Server)
        {
            await PrimaryAsync().ConfigureAwait(true);
        }
        CommandManager.InvalidateRequerySuggested();
    }
}
