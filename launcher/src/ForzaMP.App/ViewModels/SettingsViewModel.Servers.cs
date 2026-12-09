// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-or-later; see LICENSE.
using System.Collections.ObjectModel;
using System.Windows.Input;
using ForzaMP.Core.Servers;

namespace ForzaMP.App.ViewModels;

/// <summary>A managed server as its row in Settings › Servers shows it: the status dot, name, players, address.</summary>
public sealed class ManagedServerRow : ObservableObject
{
    private ManagedServerView _view;
    private readonly Strings _s;

    internal ManagedServerRow(ManagedServerView view, Strings s, Action<string> open)
    {
        _view = view;
        _s = s;
        Id = view.Id;
        OpenCommand = new RelayCommand(() => open(Id));
    }

    public string Id { get; }

    public ICommand OpenCommand { get; }

    public string Name => _view.Name;

    public bool IsLocal => _view.IsLocal;

    public string Icon => _view.IsLocal ? "Icon.Computer" : "Icon.Globe";

    /// <summary>"3/16".</summary>
    public string Players => _view.Status is { } s && _view.State == ManagedState.Online
        ? _s.Number(s.Seated) + "/" + _s.Number(s.Capacity) + (s.Queued > 0 ? " +" + _s.Number(s.Queued) : "")
        : "";

    /// <summary>"Online · This PC · http://127.0.0.1:8140".</summary>
    public string Caption
    {
        get
        {
            var where = _view.IsLocal ? _s["srvadmin.this_pc"] + " · " + _view.Address : _view.Address;
            var text = ServerAdminText.State(_s, _view.State) + " · " + where;
            return _view.Note is { Length: > 0 } note ? text + "\n" + note : text;
        }
    }

    public string Tone => ServerAdminText.Tone(_view.State);

    internal void Update(ManagedServerView view)
    {
        if (!Equals(view, _view))
        {
            _view = view;
            RaiseAll();
        }
    }
}

/// <summary>Words for a managed server's state, shared by the list and the server's page.</summary>
internal static class ServerAdminText
{
    public static string State(Strings s, ManagedState state) => s["srvadmin.state." + state.ToString().ToLowerInvariant()];

    public static string Tone(ManagedState state) => state switch
    {
        ManagedState.Online => "good",
        ManagedState.Checking => "busy",
        ManagedState.Stopped or ManagedState.NoToken => "muted",
        ManagedState.Locked or ManagedState.TokenRefused => "warn",
        _ => "bad",
    };
}

/// <summary>
/// Settings › Servers (OD-254 §14, owner O2/O4): the servers this player manages, the one on this PC first (found with
/// nothing typed), then the VMs added by address and token; "Host a Server From My PC"; "Add a Server". Each row opens the
/// server's own pages (<see cref="ServerAdminViewModel"/>). The list is asked for its status only while it is on screen.
/// </summary>
public sealed partial class SettingsViewModel
{
    private bool _followingManaged;

    private void InitManaged()
    {
        HostServerCommand = new RelayCommand(() => Shell.Navigate(new HostServerViewModel(Shell)));
        AddServerCommand = new RelayCommand(() => Shell.Navigate(new AddServerViewModel(Shell)));
        SyncManaged();
    }

    public bool IsServersPane => _category.Key == ServersCategory;

    /// <summary>The key of Settings › Servers.</summary>
    public const string ServersCategory = "servers";

    public ObservableCollection<ManagedServerRow> ManagedRows { get; } = [];

    public bool HasManaged => ManagedRows.Count > 0;

    public ICommand HostServerCommand { get; private set; } = null!;

    public ICommand AddServerCommand { get; private set; } = null!;

    /// <summary>The host row's caption: what state hosting from this PC is in.</summary>
    public string HostServerCaption
    {
        get
        {
            var host = Launcher.ServerAdmin.Host;
            return host.Run switch
            {
                HostRunState.Running => S["srvadmin.host.caption_running"],
                HostRunState.Starting => S["srvadmin.host.caption_starting"],
                HostRunState.Failed => S["srvadmin.host.caption_failed"],
                HostRunState.Stopping => S["srvadmin.host.caption_stopping"],
                _ => host.HasProgram ? S["srvadmin.host.caption_ready"] : S["srvadmin.host.caption"],
            };
        }
    }

    private void OpenManaged(string id) => Shell.Navigate(new ServerAdminViewModel(Shell, id));

    /// <summary>The rows follow the launcher's list in place (the focused one is kept).</summary>
    private void SyncManaged()
    {
        var list = Launcher.ServerAdmin.Servers;
        for (var i = ManagedRows.Count - 1; i >= 0; i--)
        {
            if (!list.Any(v => v.Id == ManagedRows[i].Id))
            {
                ManagedRows.RemoveAt(i);
            }
        }
        for (var i = 0; i < list.Count; i++)
        {
            if (i < ManagedRows.Count && ManagedRows[i].Id == list[i].Id)
            {
                ManagedRows[i].Update(list[i]);
            }
            else
            {
                var at = ManagedRows.ToList().FindIndex(r => r.Id == list[i].Id);
                if (at >= 0)
                {
                    ManagedRows.Move(at, i);
                    ManagedRows[i].Update(list[i]);
                }
                else
                {
                    ManagedRows.Insert(i, new ManagedServerRow(list[i], S, OpenManaged));
                }
            }
        }
    }

    /// <summary>The list's status is asked for every few seconds only while Settings › Servers is on screen.</summary>
    private void FollowManaged(bool visible)
    {
        var on = visible && IsServersPane;
        if (on == _followingManaged)
        {
            return;
        }
        _followingManaged = on;
        Launcher.ServerAdmin.Follow(on);
    }
}
