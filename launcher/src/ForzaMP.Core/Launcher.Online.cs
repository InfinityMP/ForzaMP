// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-or-later; see LICENSE.
using System.Collections.Concurrent;
using ForzaMP.Core.Net;

namespace ForzaMP.Core;

/// <summary>
/// Offline first. A fresh install has no server (<see cref="LauncherSettings.Server"/> is ""): the
/// launcher is then a shell for the game. No server is contacted (no status poll, presence,
/// friends or reports), PLAY starts the game with no seat (Launcher.Session.cs), and the mod gets
/// only what its overlay needs. Choosing a server (<see cref="ProbeServerAsync"/>, then
/// <see cref="SaveSettingsAsync"/> with it) turns online on; clearing it (Disconnect) turns it off
/// again and keeps the name and, per server, the PIN (<see cref="SavedServers"/>).
/// </summary>
public sealed partial class Launcher
{
    /// <summary>The <c>hostKey</c> each address answered with when it was probed (SERVER.md §3.1), by its base address.</summary>
    private readonly ConcurrentDictionary<string, string> _probedHostKeys = new(StringComparer.OrdinalIgnoreCase);

    public async Task<ServerProbe> ProbeServerAsync(string address)
    {
        var url = ClientConfig.ServerBase(address ?? "");
        if (url.Length == 0 || !Uri.TryCreate(url, UriKind.Absolute, out var uri) || uri.Scheme is not ("http" or "https") || uri.Host.Length == 0)
        {
            return new ServerProbe(ServerProbeState.Invalid, url, null, 0, 0, 0, Strings.ProbeInvalid);
        }
        try
        {
            var (status, answered, why) = await Api(url).ProbeAsync(_life.Token).ConfigureAwait(false);
            if (status is null)
            {
                // The details (a DNS error, a status code) go to the log; the player gets which of the two it was.
                Note($"probe {url}: {why}");
                return new ServerProbe(answered ? ServerProbeState.NotForzaMP : ServerProbeState.Unreachable, url, null, 0, 0, 0,
                    answered ? Strings.ProbeNotForzaMP : Strings.ProbeUnreachable);
            }
            // Never refused for its protocol or what it lacks (SEAT_API.md §8): what it does not carry is greyed where it is used.
            Note($"probe {url}: {status.Name}, protocol {status.Protocol?.ToString(System.Globalization.CultureInfo.InvariantCulture) ?? "?"}, games {(status.Games is { } g ? string.Join(",", g) : "?")}, features {string.Join(",", status.Features)}");
            if (status.HostKey is { } hostKey)
            {
                _probedHostKeys[url] = hostKey;
            }
            else
            {
                _probedHostKeys.TryRemove(url, out _);
            }
            return new ServerProbe(ServerProbeState.Ok, url, status.Name, status.SeatsTotal, status.Seated, status.Queued, null);
        }
        catch (OperationCanceledException)
        {
            return new ServerProbe(ServerProbeState.Unreachable, url, null, 0, 0, 0, Strings.ProbeUnreachable);
        }
    }

    /// <summary>The <c>hostKey</c> <paramref name="server"/> gave when it was probed, else the one kept with its profile; null when none.</summary>
    private string? ProbedHostKey(string server) =>
        _probedHostKeys.TryGetValue(ClientConfig.ServerBase(server), out var key) ? key : Config.HostKeyFor(server);

    /// <summary>
    /// The status of the server in use named its <c>hostKey</c>: kept with its profile (SERVER.md §3.1). A different key at a
    /// known address is a server not used here before, never a refusal: it is only noted, and the new key kept.
    /// </summary>
    private void NoteHostKey(string server, string hostKey)
    {
        var known = Config.HostKeyFor(server);
        if (known == hostKey)
        {
            return;
        }
        if (known is not null)
        {
            Note($"{ClientConfig.ServerBase(server)} answers with another hostKey than before: a new server at that address (its players sign in again)");
        }
        try
        {
            EditConfig(c => c.NotingHostKey(server, hostKey), wakeFriends: false);
        }
        catch (LauncherException e)
        {
            Note($"hostKey not kept: {e.Message}");
        }
    }

    /// <summary>
    /// "Servers on your network" (SERVER.md §11): one LAN discovery round, answers for about <paramref name="wait"/>.
    /// Never throws for the network: a PC with no network finds nothing.
    /// </summary>
    public Task<IReadOnlyList<LanServer>> DiscoverLanAsync(TimeSpan wait, CancellationToken cancel) =>
        LanDiscovery.ScanAsync(wait, Note, cancel);

    public Task<IReadOnlyList<ListedServer>?> ListServersAsync(CancellationToken cancel) =>
        ServerDirectory.FetchAsync(_http, Config.Directory, _userAgent, Note, cancel);
}
