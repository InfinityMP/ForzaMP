// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-or-later; see LICENSE.
using System.Globalization;
using System.Net;
using System.Net.NetworkInformation;
using System.Net.Sockets;
using System.Security.Cryptography;
using System.Text.Json;

namespace ForzaMP.Core.Net;

/// <summary>
/// A server that answered LAN discovery (SERVER.md §11). A hint, never trust: choosing it probes <see cref="BaseUrl"/> as a
/// typed address, and its <see cref="HostKey"/> is only a way to know the same server again.
/// </summary>
/// <param name="BaseUrl"><c>http://&lt;IPv4&gt;:&lt;port&gt;</c>: the answer's <c>baseUrl</c>, else its source address and <c>httpPort</c>.</param>
/// <param name="Games">The game ids it serves (may be empty: a server with no game yet).</param>
/// <param name="Full">A new game session would queue.</param>
/// <param name="Version">The server's release; null when the answer left it out.</param>
public sealed record LanServer(string Name, string BaseUrl, string? HostKey, IReadOnlyList<string> Games, int Players, int Capacity, int Queued, bool Full,
    string? Version, int? Protocol, IReadOnlyList<string> Features);

/// <summary>
/// LAN discovery's client (SERVER.md §11): a 21-byte <c>FIDQ</c> query (magic, version 1, 16 random nonce bytes) to UDP 8141
/// on the limited broadcast and each IPv4 interface's directed broadcast, sent from each interface's own address so every
/// network the PC is on is asked, and to 127.0.0.1 for a server on this PC; then the JSON answers (one datagram each, at most
/// 1,200 bytes) for about a second. IPv4 only.
/// </summary>
public static class LanDiscovery
{
    /// <summary>The <c>lan_discovery_port</c> every server uses (one fixed number, SERVER.md §5).</summary>
    public const int Port = 8141;

    public const int QueryLength = 21;

    public const int NonceLength = 16;

    /// <summary>The largest answer a server sends; anything longer is not one.</summary>
    public const int MaxAnswer = 1200;

    /// <summary>The query's version byte.</summary>
    public const byte Version = 1;

    /// <summary>A launcher collects answers for about this long per query (SERVER.md §11).</summary>
    public static readonly TimeSpan Window = TimeSpan.FromSeconds(1);

    /// <summary>While the list is open, a query at most this often (SERVER.md §11).</summary>
    public static readonly TimeSpan Repeat = TimeSpan.FromSeconds(5);

    /// <summary><c>FIDQ</c>, <c>0x01</c>, then the nonce.</summary>
    public static byte[] Query(ReadOnlySpan<byte> nonce)
    {
        if (nonce.Length != NonceLength)
        {
            throw new ArgumentException("a nonce is 16 bytes", nameof(nonce));
        }
        var query = new byte[QueryLength];
        "FIDQ"u8.CopyTo(query);
        query[4] = Version;
        nonce.CopyTo(query.AsSpan(5));
        return query;
    }

    /// <summary>The nonce as the answer carries it: 32 lower-case hex.</summary>
    public static string NonceHex(ReadOnlySpan<byte> nonce) => Convert.ToHexStringLower(nonce);

    /// <summary>
    /// One answer datagram, or null when it is not one for these queries: too long, not JSON, another format version, a
    /// nonce not among <paramref name="nonces"/>, no name, or no address to reach it at. Fields it does not know are ignored.
    /// </summary>
    public static LanServer? ParseAnswer(ReadOnlySpan<byte> datagram, IPEndPoint source, IReadOnlyCollection<string> nonces)
    {
        ArgumentNullException.ThrowIfNull(source);
        ArgumentNullException.ThrowIfNull(nonces);
        if (datagram.IsEmpty || datagram.Length > MaxAnswer)
        {
            return null;
        }
        var v = Json.Parse(datagram);
        if (v is not { ValueKind: JsonValueKind.Object } || v.At("v").Long() != 1 || v.At("nonce").Str() is not { Length: 32 } nonce
            || !nonces.Contains(nonce, StringComparer.Ordinal))
        {
            return null;
        }
        if (v.At("name").Str()?.Trim() is not { Length: > 0 and <= 64 } name || name.Any(char.IsControl))
        {
            return null;
        }
        var httpPort = Port16(v.At("httpPort"));
        var baseUrl = BaseUrlOf(v.At("baseUrl").Str()) ?? (httpPort is { } p && Ipv4(source.Address) is { } from && !from.Equals(IPAddress.Any)
            ? Url(from, p)
            : null);
        if (baseUrl is null)
        {
            return null;
        }
        var players = Count(v.At("players"));
        var capacity = Count(v.At("capacity"));
        return new LanServer(name, baseUrl, SeatApi.HostKeyOf(v.At("hostKey")), Words(v.At("games"), GameId), players, capacity, Count(v.At("queued")),
            v.At("full").Bool() ?? (capacity > 0 && players >= capacity),
            v.At("version").Str() is { Length: > 0 and <= 32 } version && version.All(c => c is > ' ' and < (char)0x7f) ? version : null,
            v.At("protocol").Long() is { } protocol and >= 0 and <= int.MaxValue ? (int)protocol : null,
            Words(v.At("features"), w => w.Length is > 0 and <= 32));
    }

    /// <summary>A <c>baseUrl</c> the launcher goes to: <c>http://</c>, an IPv4 literal that is not 0.0.0.0, a port; null otherwise.</summary>
    internal static string? BaseUrlOf(string? text)
    {
        if (text is not { Length: > 0 and <= 64 } || !Uri.TryCreate(text, UriKind.Absolute, out var uri) || uri.Scheme != Uri.UriSchemeHttp
            || uri.HostNameType != UriHostNameType.IPv4 || !IPAddress.TryParse(uri.Host, out var ip) || ip.Equals(IPAddress.Any) || uri.IsDefaultPort
            || uri.PathAndQuery is not ("/" or "") || uri.UserInfo.Length > 0)
        {
            return null;
        }
        return Url(ip, uri.Port);
    }

    private static string Url(IPAddress ip, int port) => string.Create(CultureInfo.InvariantCulture, $"http://{ip}:{port}");

    private static IPAddress? Ipv4(IPAddress ip) =>
        ip.AddressFamily == AddressFamily.InterNetwork ? ip : ip.IsIPv4MappedToIPv6 ? ip.MapToIPv4() : null;

    private static int? Port16(JsonElement? e) => e.Long() is { } n and > 0 and <= 65535 ? (int)n : null;

    private static int Count(JsonElement? e) => (int)Math.Clamp(e.Long() ?? 0, 0, 1_000_000);

    private static bool GameId(string id) => id.Length is > 0 and <= 16 && id.All(c => c is >= 'a' and <= 'z' or >= '0' and <= '9');

    private static string[] Words(JsonElement? e, Func<string, bool> keep) =>
        e is { ValueKind: JsonValueKind.Array } a
            ? [.. a.EnumerateArray().Select(w => ((JsonElement?)w).Str()).OfType<string>().Where(keep).Distinct(StringComparer.Ordinal)]
            : [];

    /// <summary>The directed broadcast of <paramref name="ip"/> in a network of <paramref name="mask"/> (<c>ip | ~mask</c>); null for a /31 or /32.</summary>
    internal static IPAddress? DirectedBroadcast(IPAddress ip, IPAddress mask)
    {
        ArgumentNullException.ThrowIfNull(ip);
        ArgumentNullException.ThrowIfNull(mask);
        if (ip.AddressFamily != AddressFamily.InterNetwork || mask.AddressFamily != AddressFamily.InterNetwork)
        {
            return null;
        }
        var a = ip.GetAddressBytes();
        var m = mask.GetAddressBytes();
        if (m[0] == 255 && m[1] == 255 && m[2] == 255 && m[3] >= 254)
        {
            return null; // point to point: no broadcast of its own
        }
        var b = new byte[4];
        for (var i = 0; i < 4; i++)
        {
            b[i] = (byte)(a[i] | ~m[i]);
        }
        return new IPAddress(b);
    }

    /// <summary>Every up IPv4 interface address (not loopback), with its directed broadcast when it has one. Never throws.</summary>
    internal static IReadOnlyList<(IPAddress Local, IPAddress? Broadcast)> Interfaces()
    {
        var list = new List<(IPAddress, IPAddress?)>();
        try
        {
            foreach (var nic in NetworkInterface.GetAllNetworkInterfaces())
            {
                if (nic.OperationalStatus != OperationalStatus.Up || nic.NetworkInterfaceType == NetworkInterfaceType.Loopback || !nic.Supports(NetworkInterfaceComponent.IPv4))
                {
                    continue;
                }
                foreach (var u in nic.GetIPProperties().UnicastAddresses)
                {
                    if (u.Address.AddressFamily == AddressFamily.InterNetwork && !IPAddress.IsLoopback(u.Address))
                    {
                        list.Add((u.Address, u.IPv4Mask is { } mask ? DirectedBroadcast(u.Address, mask) : null));
                    }
                }
            }
        }
        catch (NetworkInformationException)
        {
            // none listed: the loopback query still runs
        }
        return list;
    }

    /// <summary>
    /// One round: the query from every interface (and loopback), the answers for <paramref name="wait"/>, one entry per server
    /// (by <c>hostKey</c>, else by address), sorted by name. Never throws for the network; cancelled by <paramref name="cancel"/>.
    /// </summary>
    public static async Task<IReadOnlyList<LanServer>> ScanAsync(TimeSpan wait, Action<string>? note, CancellationToken cancel)
    {
        var nonce = RandomNumberGenerator.GetBytes(NonceLength);
        var query = Query(nonce);
        string[] nonces = [NonceHex(nonce)];
        var sockets = new List<(Socket Socket, IPEndPoint[] Targets)>();
        var limited = new IPEndPoint(IPAddress.Broadcast, Port);
        foreach (var (local, broadcast) in Interfaces().Append((IPAddress.Loopback, null)))
        {
            // loopback: a server on this PC, also when the PC is on no network
            IPEndPoint[] targets = IPAddress.IsLoopback(local) ? [new IPEndPoint(IPAddress.Loopback, Port)]
                : broadcast is { } b ? [limited, new IPEndPoint(b, Port)]
                : [limited];
            try
            {
                sockets.Add((Open(local), targets));
            }
            catch (SocketException e)
            {
                note?.Invoke($"lan discovery: no socket on {local}: {e.SocketErrorCode}");
            }
        }
        var found = new List<LanServer>();
        var gate = new Lock();
        using var limit = CancellationTokenSource.CreateLinkedTokenSource(cancel);
        try
        {
            var problems = 0;
            foreach (var (socket, targets) in sockets)
            {
                foreach (var target in targets)
                {
                    try
                    {
                        await socket.SendToAsync(query, SocketFlags.None, target, cancel).ConfigureAwait(false);
                    }
                    catch (SocketException)
                    {
                        problems++; // an interface without a route for that target, or down meanwhile: the others still ask
                    }
                }
            }
            if (problems > 0)
            {
                note?.Invoke(string.Create(CultureInfo.InvariantCulture, $"lan discovery: {problems} of the queries could not be sent"));
            }
            limit.CancelAfter(wait);
            await Task.WhenAll(sockets.Select(s => ReceiveAsync(s.Socket, nonces, found, gate, limit.Token))).ConfigureAwait(false);
        }
        finally
        {
            foreach (var (socket, _) in sockets)
            {
                socket.Dispose();
            }
        }
        cancel.ThrowIfCancellationRequested();
        lock (gate)
        {
            return [.. found.DistinctBy(s => s.HostKey ?? s.BaseUrl, StringComparer.Ordinal).OrderBy(s => s.Name, StringComparer.CurrentCultureIgnoreCase)];
        }
    }

    private static Socket Open(IPAddress local)
    {
        var socket = new Socket(AddressFamily.InterNetwork, SocketType.Dgram, ProtocolType.Udp) { EnableBroadcast = !IPAddress.IsLoopback(local) };
        if (OperatingSystem.IsWindows())
        {
            // SIO_UDP_CONNRESET off: a port nobody listens on (no server on this PC) must not end the receive with a reset
            const int SioUdpConnReset = -1744830452;
            try
            {
                socket.IOControl(SioUdpConnReset, [0, 0, 0, 0], null);
            }
            catch (SocketException)
            {
                // Wine may not know it: a reset is skipped in the receive loop anyway
            }
        }
        try
        {
            socket.Bind(new IPEndPoint(local, 0));
        }
        catch (SocketException)
        {
            socket.Dispose(); // the address went away meanwhile: this interface is not asked
            throw;
        }
        return socket;
    }

    private static async Task ReceiveAsync(Socket socket, string[] nonces, List<LanServer> found, Lock gate, CancellationToken stop)
    {
        var buffer = new byte[MaxAnswer + 1];
        while (!stop.IsCancellationRequested)
        {
            SocketReceiveFromResult got;
            try
            {
                got = await socket.ReceiveFromAsync(buffer, SocketFlags.None, new IPEndPoint(IPAddress.Any, 0), stop).ConfigureAwait(false);
            }
            catch (OperationCanceledException)
            {
                return;
            }
            catch (SocketException e) when (e.SocketErrorCode is SocketError.ConnectionReset or SocketError.MessageSize)
            {
                continue; // an ICMP "port unreachable", or a datagram past 1,200 bytes: not an answer
            }
            catch (SocketException)
            {
                return;
            }
            if (got.RemoteEndPoint is IPEndPoint from && ParseAnswer(buffer.AsSpan(0, got.ReceivedBytes), from, nonces) is { } server)
            {
                lock (gate)
                {
                    found.Add(server);
                }
            }
        }
    }
}
