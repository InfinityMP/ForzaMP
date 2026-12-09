// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-or-later; see LICENSE.
using ForzaMP.Core.Servers;
using ForzaMP.Core.Targets;

namespace ForzaMP.Core;

/// <summary>
/// The servers the player manages (Settings › Servers; OD-254 §14) and the one it hosts (PLAYER_HOSTED.md §4.1):
/// <see cref="ManagedServers"/>, built once, saving into client.toml through the same config write as everything else.
/// Nothing of it gates playing.
/// </summary>
public sealed partial class Launcher
{
    private ManagedServers? _serverAdmin;
    private readonly Lock _serverAdminStart = new();

    public IServerAdmin ServerAdmin
    {
        get
        {
            lock (_serverAdminStart)
            {
                return _serverAdmin ??= new ManagedServers(new ManagedServersHost
                {
                    Http = _http,
                    UserAgent = _userAgent,
                    LauncherFolder = LauncherFolder,
                    DefaultDataFolder = _options.ServerDataFolder ?? Path.Combine(LauncherFolder, ServerHost.DataFolderName),
                    Read = () => Config.ServerAdmin,
                    Write = change => EditConfig(c => c with { ServerAdmin = change(c.ServerAdmin) }, wakeFriends: false),
                    Changed = RaiseChanged,
                    Note = Note,
                    Games = ServerGameFolders,
                    PlayerName = () => ClientConfig.ValidName(Settings.Name) ? Settings.Name : null,
                    Life = _life.Token,
                });
            }
        }
    }

    /// <summary>The player's games as a server is started with them: the selected target's install, by server game id.</summary>
    private IReadOnlyList<(string Game, string Folder)> ServerGameFolders()
    {
        GameInstall? install;
        lock (_gate)
        {
            install = _install;
        }
        return install is null ? [] : _targets.Get(install.TargetId).ServerGameFolders(install);
    }
}
