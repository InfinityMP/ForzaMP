// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-or-later; see LICENSE.
using System.Collections.ObjectModel;
using System.Globalization;
using ForzaMP.Core.Net;

namespace ForzaMP.App.ViewModels;

/// <summary>
/// "Online Servers" on Choose a Server: the directory's list (<see cref="ServerDirectory"/>), asked every 20 s while that page
/// shows and never otherwise. Choosing one asks its address as a typed one would be, then connects, like the LAN list.
/// </summary>
public sealed partial class SetupViewModel
{
    private bool _onlineAsked;
    private bool _onlineFailed;

    public ObservableCollection<AdminItemRow> OnlineServers { get; } = [];

    public bool HasOnlineServers => OnlineServers.Count > 0;

    /// <summary>In the list's place while it is empty: still asking, the directory did not answer, or nobody is listed.</summary>
    public string OnlineNote => OnlineServers.Count > 0 ? ""
        : !_onlineAsked ? S["setup.server.online_searching"]
        : _onlineFailed ? S["setup.server.online_failed"]
        : S["setup.server.online_none"];

    private async Task OnlineLoopAsync(CancellationToken stop)
    {
        while (!stop.IsCancellationRequested)
        {
            try
            {
                ShowOnline(await Launcher.ListServersAsync(stop).ConfigureAwait(true));
                await Task.Delay(ServerDirectory.Repeat, stop).ConfigureAwait(true);
            }
            catch (OperationCanceledException)
            {
                return;
            }
        }
    }

    /// <summary>A round that failed keeps the list already shown; the rows are replaced only when something changed, so focus stays.</summary>
    private void ShowOnline(IReadOnlyList<ListedServer>? found)
    {
        (_onlineAsked, _onlineFailed) = (true, found is null);
        if (found is not null)
        {
            var rows = found.Select(s => (Key: s.PublicKey, s.BaseUrl, s.Name, Detail: OnlineDetail(s), Icon: s.Official ? "Icon.Star" : "Icon.Globe")).ToList();
            if (!OnlineServers.Select(r => (r.Key, r.Value, r.Title, r.Detail, r.Icon)).SequenceEqual(rows))
            {
                OnlineServers.Clear();
                foreach (var (key, baseUrl, name, detail, icon) in rows)
                {
                    OnlineServers.Add(new AdminItemRow(key, name, detail, "muted", RelayCommand.Async(() => JoinLanAsync(baseUrl)), icon, baseUrl));
                }
            }
        }
        Raise(nameof(HasOnlineServers));
        Raise(nameof(OnlineNote));
    }

    /// <summary>"Official · sa-east · Forza Horizon 2, Forza Motorsport 5 · 3/16 players".</summary>
    private string OnlineDetail(ListedServer s)
    {
        var parts = new List<string>();
        if (s.Official)
        {
            parts.Add(S["setup.server.online_official"]);
        }
        if (s.Region.Length > 0)
        {
            parts.Add(s.Region);
        }
        parts.Add(s.Games.Count == 0 ? S["setup.server.lan_no_games"] : string.Join(", ", s.Games.Select(HostServerViewModel.GameName)));
        parts.Add(S.Format("setup.server.lan_players", ("players", s.Players.ToString(CultureInfo.CurrentCulture)), ("total", s.Capacity.ToString(CultureInfo.CurrentCulture))));
        if (s.Full)
        {
            parts.Add(S["setup.server.lan_full"]);
        }
        return string.Join(" · ", parts);
    }
}
