// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-or-later; see LICENSE.
namespace ForzaMP.Core.Servers;

/// <summary>
/// The servers the player manages from the launcher (OD-254, owner 2026-11-23: "the launcher only wires a communication
/// with it so it can manage it", local or on a VM): the one on this PC, found with nothing typed, and remote ones added by
/// address and management token. Every call talks to a server's <c>/admin/v1</c> through <see cref="AdminClient"/>.
/// Nothing here gates playing: a server that cannot be managed plays on (DESIGN OD-254 §14.1).
/// <para>Never throws for an expected failure: an <see cref="AdminResult{T}"/> carries what went wrong, in words.</para>
/// </summary>
public interface IServerAdmin
{
    /// <summary>The servers, the ones on this PC first; rebuilt on every change (<c>ILauncher.Changed</c>).</summary>
    IReadOnlyList<ManagedServerView> Servers { get; }

    /// <summary>"Host online": the program shipped with the launcher, its start, its stop.</summary>
    HostView Host { get; }

    /// <summary>The servers' status is asked every few seconds while a page that shows them is open.</summary>
    void Follow(bool on);

    /// <summary>Looks for the local server again and asks every server its status once.</summary>
    Task RefreshAsync();

    /// <summary>
    /// Whether sending a token to <paramref name="address"/> needs the plain-http warning first: http to an address that
    /// is not this PC, a private network or a VPN overlay (DESIGN OD-254 §14.1).
    /// </summary>
    bool NeedsHttpWarning(string address);

    /// <summary>
    /// Adds a remote server (a VM) by its address and pasted management token, once it answered with that token. With
    /// <paramref name="plainHttpAccepted"/> false and an address that needs the warning, nothing is sent and the error is
    /// <see cref="AdminErrorKind.PlainHttp"/>. The same address again replaces its token.
    /// </summary>
    Task<AdminResult<ManagedServerView>> AddAsync(string address, string token, bool plainHttpAccepted);

    /// <summary>Takes a remote server, or a remembered local folder, off the list (nothing is changed on the server).</summary>
    Task RemoveAsync(string id);

    /// <summary>A server on this PC started with its own <c>--data</c> folder: remembered once picked.</summary>
    Task<AdminResult<ManagedServerView>> AddLocalFolderAsync(string folder);

    /// <summary>Why <paramref name="folder"/> is not a server's data folder (no <c>admin-token</c> in it), or null.</summary>
    string? LocalFolderProblem(string folder);

    Task<AdminResult<AdminStatus>> StatusAsync(string id);

    Task<AdminResult<IReadOnlyList<AdminPlayer>>> PlayersAsync(string id);

    Task<AdminResult<bool>> KickAsync(string id, string gamertag);

    Task<AdminResult<IReadOnlyList<AdminBan>>> BansAsync(string id);

    Task<AdminResult<bool>> BanAsync(string id, string gamertag, bool withIpHash);

    Task<AdminResult<bool>> UnbanAsync(string id, string gamertag);

    /// <summary>The new PIN, which the server shows this once.</summary>
    Task<AdminResult<string>> ResetPinAsync(string id, string gamertag);

    /// <param name="state"><c>open</c>, <c>closed</c> or <c>all</c>.</param>
    Task<AdminResult<IReadOnlyList<AdminReport>>> ReportsAsync(string id, string state);

    /// <summary>Marks a report reviewed, with one of the fixed outcomes (ADMIN_API.md §4.5).</summary>
    Task<AdminResult<bool>> CloseReportAsync(string id, string reportId, ReportOutcome outcome);

    Task<AdminResult<bool>> DeleteReportAsync(string id, string reportId);

    Task<AdminResult<AdminSettings>> SettingsAsync(string id);

    /// <summary>Applied live by the server (and written to its server.toml); answers the settings as they are now.</summary>
    Task<AdminResult<AdminSettings>> PatchSettingsAsync(string id, AdminSettingsPatch patch);

    Task<AdminResult<AdminPrivacy>> PrivacyAsync(string id);

    /// <summary>A new text is a new version: every player is asked to accept it again.</summary>
    Task<AdminResult<bool>> SavePrivacyAsync(string id, string markdown);

    /// <summary>Back to the server's built-in policy.</summary>
    Task<AdminResult<bool>> ResetPrivacyAsync(string id);

    /// <summary>The long-poll of the log: lines after <paramref name="cursor"/> (null: from the oldest kept), waiting up to <paramref name="waitSeconds"/> (at most 25).</summary>
    Task<AdminResult<AdminLogs>> LogsAsync(string id, string? cursor, int waitSeconds, CancellationToken cancel);

    Task<AdminResult<AdminBackup>> CreateBackupAsync(string id);

    Task<AdminResult<IReadOnlyList<AdminBackup>>> BackupsAsync(string id);

    /// <summary>Downloads a backup into <paramref name="folder"/>; answers the file. The archive holds PIN hashes and keys (warn first over plain http).</summary>
    Task<AdminResult<string>> DownloadBackupAsync(string id, string backupId, string folder, CancellationToken cancel);

    /// <summary>Drains and restarts in place.</summary>
    Task<AdminResult<bool>> RestartAsync(string id);

    /// <summary>Drains and exits.</summary>
    Task<AdminResult<bool>> StopAsync(string id);

    /// <summary>"Is my server reachable from the internet?": the server's own last check, when it ran one.</summary>
    Task<ReachabilityResult> TestReachabilityAsync(string id);

    // ---- hosting from this PC -----------------------------------------------------------------


    /// <summary>Why <paramref name="path"/> is not a server program the launcher can start, or null.</summary>
    string? ProgramProblem(string path);

    /// <summary>"Use a server program I already have": any build, no check but that it is there.</summary>
    Task<AdminResult<bool>> UseProgramAsync(string path);

    /// <summary>
    /// Starts the server once, as the launcher's child (it ends when the launcher ends: PLAYER_HOSTED.md §9.6), on the
    /// launcher's own data folder with the game data folders of the player's install, and waits for its ready line.
    /// </summary>
    Task<AdminResult<bool>> StartHostAsync();

    /// <summary>"Stop hosting": <c>POST /admin/v1/stop</c> to the server this launcher started; ended by force when it has not exited in time.</summary>
    Task<AdminResult<bool>> StopHostAsync();

    /// <summary>The explicit "Fix Firewall" (admin once): allows the program in, TCP and UDP, private and public. Answers what happened.</summary>
    Task<string> FixFirewallAsync();
}

/// <summary>What went wrong with a management call.</summary>
public enum AdminErrorKind
{
    /// <summary>No answer (offline, wrong address, timed out).</summary>
    Unreachable,

    /// <summary>401 <c>ADMIN_TOKEN</c>: a missing or wrong token.</summary>
    Token,

    /// <summary>429: too many wrong tokens from here; wait.</summary>
    Limited,

    /// <summary>503 <c>ADMIN_LOCKED</c>: too many wrong tokens from anywhere; the API is closed for 15 minutes.</summary>
    Locked,

    /// <summary>409: the server refused the change, with its reason (listing without a public endpoint).</summary>
    Conflict,

    /// <summary>404: no such player, report or backup; or no management API at that address.</summary>
    NotFound,

    /// <summary>Another 4xx, with the server's message.</summary>
    Refused,

    /// <summary>5xx or an answer that is not the expected shape.</summary>
    Server,

    /// <summary>No token is known for this server here (a local one that is not set up, a remote one whose token is unreadable on this PC).</summary>
    NoToken,

    /// <summary>The local server is not running.</summary>
    Stopped,

    /// <summary>Plain http to a public address: the player must accept the warning before the token is sent.</summary>
    PlainHttp,

    /// <summary>The launcher itself cannot do it (a file it cannot write, a program it cannot start).</summary>
    Local,
}

/// <summary>A failure, with the words the player reads.</summary>
/// <param name="Code">The server's own code from the seat error envelope (<c>{"error":{"code","message"}}</c>), when it gave one.</param>
/// <param name="RetryAfterSeconds">With <see cref="AdminErrorKind.Limited"/>: how long to wait.</param>
public sealed record AdminError(AdminErrorKind Kind, string Message, string? Code = null, int RetryAfterSeconds = 0);

/// <summary>A value, or what went wrong.</summary>
public sealed record AdminResult<T>(T? Value, AdminError? Error)
{
    public bool Ok => Error is null;

#pragma warning disable CA1000 // AdminResult<T>.Success(v) reads as what it makes; there is no non-generic AdminResult

    public static AdminResult<T> Success(T value) => new(value, null);

    public static AdminResult<T> Fail(AdminError error) => new(default, error);

    public static AdminResult<T> Fail(AdminErrorKind kind, string message) => new(default, new AdminError(kind, message));
#pragma warning restore CA1000

    /// <summary>The same failure for another kind of value.</summary>
    public AdminResult<TOther> As<TOther>() => new(default, Error);
}

/// <param name="Lan">The LAN discovery port (UDP, 8141 by default, never forwarded: SERVER.md §11); null while discovery is off.</param>
public sealed record AdminPorts(int Http, int Udp, int? Lan);


/// <summary>The router's port forward the server asked for (UPnP; ADMIN_API.md §4.1 <c>{enabled, mapped: {tcp, udp}, externalAddress, error}</c>).</summary>
public sealed record AdminUpnp(bool Enabled, bool MappedTcp, bool MappedUdp, string? ExternalAddress, string? Error)
{
    public bool Mapped => MappedTcp && MappedUdp;

    /// <summary>(M1b, SERVER.md §7.1) The gateway's LAN address; null when none answered (or an older server).</summary>
    public string? Gateway { get; init; }

    /// <summary>
    /// (M1b) The router's external address is one no internet host reaches (carrier-grade NAT, a private address): a mapping
    /// may be made and still reach nobody.
    /// </summary>
    public bool Cgnat { get; init; }

    /// <summary>(M1b) Each mapping asked for (<c>game</c> TCP and UDP; M2 adds <c>link</c>); empty from an older server.</summary>
    public IReadOnlyList<AdminUpnpMapping> Mappings { get; init; } = [];

    /// <summary>The game port's mappings (unknown purposes ignored, SERVER.md §7.1).</summary>
    public IReadOnlyList<AdminUpnpMapping> GameMappings() => [.. Mappings.Where(m => m.Purpose == "game")];

    /// <summary>For change detection (the list's own text is its type).</summary>
    public string ToKey() => $"{this}|{string.Join(',', Mappings)}";
}

public enum UpnpState { Off, Failed, Mapped }

/// <summary>Why a mapping failed (SERVER.md §7.1); a reason this launcher does not know reads as <see cref="Refused"/>.</summary>
public enum UpnpReason { None, Pending, NoGateway, Timeout, Refused, Conflict, NoExternalAddress, BadAnswer }

/// <summary>One mapping the server asked its router for (SERVER.md §7.1 <c>mappings[]</c>).</summary>
public sealed record AdminUpnpMapping(string Purpose, string Protocol, int InternalPort, int? ExternalPort, UpnpState State, UpnpReason Reason)
{
    /// <summary><c>mapped</c>, <c>off</c>; anything else is <c>failed</c> (not live).</summary>
    public static UpnpState StateOf(string? state) => state switch
    {
        "mapped" => UpnpState.Mapped,
        "off" => UpnpState.Off,
        _ => UpnpState.Failed,
    };

    /// <summary>The reason of a <c>failed</c> mapping; <see cref="UpnpReason.None"/> otherwise.</summary>
    public static UpnpReason ReasonOf(string? state, string? reason) => StateOf(state) != UpnpState.Failed ? UpnpReason.None : reason switch
    {
        "pending" => UpnpReason.Pending,
        "no_gateway" => UpnpReason.NoGateway,
        "timeout" => UpnpReason.Timeout,
        "conflict" => UpnpReason.Conflict,
        "no_external_address" => UpnpReason.NoExternalAddress,
        "bad_answer" => UpnpReason.BadAnswer,
        _ => UpnpReason.Refused,
    };
}

/// <summary>The last <c>forzamp-server check</c> the server reports: null fields were not tested.</summary>
public sealed record AdminReach(bool? Tcp, bool? Udp, DateTimeOffset? At)
{
    public bool? Both => Tcp is { } tcp && Udp is { } udp ? tcp && udp : Tcp == false || Udp == false ? false : null;
}

public sealed record AdminData(long RegistryBytes, long GameBytes, string? RegistrySchema, string? GameSchema, long GameSoftLimitBytes);

/// <summary>A game the server was asked for but does not serve, and why (<c>title_mismatch</c>, <c>no_folder</c>, <c>build_failed</c>, <c>not_served_by_build</c>).</summary>
public sealed record AdminGameRefused(string Game, string Reason);

/// <summary>A banned gamertag; <paramref name="WithIpHash"/> when the name's last keyed IP hash is banned too.</summary>
public sealed record AdminBan(string Gamertag, DateTimeOffset? Since, bool WithIpHash);

/// <summary><c>GET /admin/v1/status</c> (DESIGN OD-254 §14.3). Never a path, an IP of a player, a token or a key.</summary>
public sealed record AdminStatus(
    string Version,
    int Protocol,
    string BootId,
    DateTimeOffset? StartedAt,
    string Name,
    IReadOnlyList<string> Games,
    AdminPorts Ports,
    int Capacity,
    int Seated,
    int Queued,
    int Lobbies,
    AdminUpnp Upnp,
    AdminReach? Reachable,
    AdminData Data,
    DateTimeOffset? LastBackupAt)
{
    /// <summary>What this server can do (<c>lobbies</c>, <c>invites</c>, <c>queue</c>…); the launcher greys what one lacks.</summary>
    public IReadOnlyList<string> Features { get; init; } = [];

    /// <summary>Games asked for and refused (ADMIN_API.md §4.1 <c>gamesRefused</c>).</summary>
    public IReadOnlyList<AdminGameRefused> GamesRefused { get; init; } = [];

    public bool Equals(AdminStatus? other) => other is not null && ToKey() == other.ToKey();

    public override int GetHashCode() => ToKey().GetHashCode(StringComparison.Ordinal);

    private string ToKey() => string.Join('|', Version, Protocol, BootId, StartedAt, Name, string.Join(',', Games), Ports, Capacity, Seated, Queued, Lobbies,
        Upnp.ToKey(), Reachable, Data, LastBackupAt, string.Join(',', Features), string.Join(',', GamesRefused));
}

/// <summary>Who is online: <c>state</c> is <c>online</c>, <c>playing</c> or <c>queued</c>; <paramref name="Game"/> set while playing or queued.</summary>
/// <summary>The server build (ADMIN_API.md <c>GET /admin/v1/version</c>); <paramref name="Commit"/> is "unknown" on builds that do not set it.</summary>
public sealed record AdminVersion(string Version, int? Protocol, string? Commit, string? Target);

public sealed record AdminPlayer(string Gamertag, string? Game, string State, string? LobbyId, DateTimeOffset? Since);

/// <summary>A report players sent about a player (SEAT_API.md §7 <c>Report</c>): <paramref name="State"/> is <c>open</c> or <c>closed</c>.</summary>
public sealed record AdminReport(string Id, string Reporter, string Reported, string Reason, string Details, string State, DateTimeOffset? CreatedAt, string? Outcome)
{
    public DateTimeOffset? ClosedAt { get; init; }
}

/// <summary><c>GET|PATCH /admin/v1/settings</c> (ADMIN_API.md §4.7): applied live.</summary>
public sealed record AdminSettings(string Name, int Capacity, bool LanDiscovery);

/// <summary>How a report was closed: the API's fixed words <c>actioned</c>, <c>dismissed</c>, <c>duplicate</c>.</summary>
public enum ReportOutcome
{
    /// <summary>"actioned": the host did something about it (warned, kicked, banned).</summary>
    Actioned,

    /// <summary>"dismissed": nothing to act on.</summary>
    Dismissed,

    /// <summary>"duplicate": another report covers it.</summary>
    Duplicate,
}

public static class ReportOutcomes
{
    /// <summary>The word on the wire.</summary>
    public static string Wire(ReportOutcome outcome) => outcome switch
    {
        ReportOutcome.Actioned => "actioned",
        ReportOutcome.Dismissed => "dismissed",
        _ => "duplicate",
    };

    /// <summary>A closed report's <c>outcome</c> as one of the words; null for anything else (an older server's free text).</summary>
    public static ReportOutcome? Parse(string? wire) => wire switch
    {
        "actioned" => ReportOutcome.Actioned,
        "dismissed" => ReportOutcome.Dismissed,
        "duplicate" => ReportOutcome.Duplicate,
        _ => null,
    };
}

/// <summary>What a PATCH changes, sent as a JSON merge patch (null: left out, unchanged).</summary>
public sealed record AdminSettingsPatch(string? Name = null, int? Capacity = null, bool? LanDiscovery = null);

public sealed record AdminLogLine(DateTimeOffset? At, string Level, string Id, string Message, IReadOnlyList<KeyValuePair<string, string>> Fields);

/// <summary>A long-poll's answer: <paramref name="Dropped"/> when lines were lost between two calls (or the cursor was unknown).</summary>
public sealed record AdminLogs(string Cursor, IReadOnlyList<AdminLogLine> Lines, bool Dropped);

/// <summary>A backup archive; <paramref name="Automatic"/> for the daily ones.</summary>
public sealed record AdminBackup(string Id, long Bytes, DateTimeOffset? CreatedAt, bool Automatic = false);

/// <summary>The policy the server shows (Markdown, <c>{text, version, custom}</c>); <paramref name="BuiltIn"/> when it is the server's own EN + pt-BR text.</summary>
public sealed record AdminPrivacy(string Text, bool BuiltIn, string? Version);

/// <summary>"Reachable from the internet?": null when it could not be told.</summary>
public sealed record ReachabilityResult(bool? Tcp, bool? Udp, string? Address, string Message);

/// <summary>Where a managed server is.</summary>
public enum ManagedState
{
    /// <summary>Not asked yet.</summary>
    Checking,

    Online,

    /// <summary>A server on this PC that does not run now (its data folder is there).</summary>
    Stopped,

    Unreachable,

    /// <summary>The token was refused: paste it again (remote), or the server rotated it (local: found again by itself).</summary>
    TokenRefused,

    /// <summary>Too many wrong tokens: the API waits.</summary>
    Locked,

    /// <summary>No token known here.</summary>
    NoToken,

    Error,
}

/// <summary>An address the host shares, and what kind of network it is on.</summary>
public enum ShareKind
{
    /// <summary>This PC's own launcher (loopback: home routers often do not hairpin the public address).</summary>
    ThisPc,

    /// <summary>The local network.</summary>
    Lan,

    /// <summary>A VPN overlay (Tailscale, ZeroTier, Radmin, Hamachi): the no-router way over the internet.</summary>
    Vpn,

    /// <summary>The router's public address (UPnP's external address).</summary>
    Internet,
}

public sealed record ShareAddress(string Address, ShareKind Kind, string Adapter);

/// <summary>One server of <see cref="IServerAdmin.Servers"/>.</summary>
/// <param name="Id">Stable: <c>local:&lt;data folder&gt;</c> or the remote base address.</param>
/// <param name="Address">The address the launcher manages it at ("http://127.0.0.1:8140", "https://vm.example.net:8140").</param>
/// <param name="Status">The last status answer; kept while it is not reachable, for the page to show what it was.</param>
/// <param name="Note">What went wrong last, in words; null when fine.</param>
public sealed record ManagedServerView(string Id, string Name, string Address, bool IsLocal, ManagedState State, AdminStatus? Status, string? Note)
{
    /// <summary>A remote server over plain http to a public address: the page reminds that the token travels in the clear.</summary>
    public bool PlainHttp { get; init; }

    /// <summary>A local server's data folder.</summary>
    public string? DataFolder { get; init; }

    /// <summary>A local server's addresses to share (LAN, VPN, internet), the default-route adapter first.</summary>
    public IReadOnlyList<ShareAddress> ShareAddresses { get; init; } = [];

    /// <summary>Whether it can be taken off the list (a remote one, a remembered folder; not the default local one).</summary>
    public bool Removable { get; init; }

    public bool Equals(ManagedServerView? other) => other is not null && Id == other.Id && Name == other.Name && Address == other.Address && IsLocal == other.IsLocal
        && State == other.State && Equals(Status, other.Status) && Note == other.Note && PlainHttp == other.PlainHttp && DataFolder == other.DataFolder
        && ShareAddresses.SequenceEqual(other.ShareAddresses) && Removable == other.Removable;

    public override int GetHashCode() => HashCode.Combine(Id, State, Note, Status);
}

public enum HostRunState
{
    Stopped,

    /// <summary>Started; waiting for its ready line (a first start builds game data: minutes).</summary>
    Starting,

    Running,

    /// <summary>"Stop hosting" was pressed: it drains (at most a few seconds), then ends.</summary>
    Stopping,

    /// <summary>It ended before it was ready: <see cref="HostView.Note"/> says why (its exit code, in words).</summary>
    Failed,
}

/// <summary>"Host online".</summary>
/// <param name="ProgramPath">The program the launcher starts (shipped beside it, or one the player picked); null while missing.</param>
/// <param name="Games">The games the server is started with (server ids: fh2, fh3, fm5), from the player's install.</param>
/// <param name="DataFolder">The hosted server's data folder (<c>server-data</c> beside the launcher).</param>
/// <param name="Experimental">Hosting from a Steam Deck / Wine: works for LAN parties, unverified otherwise.</param>
/// <param name="Address">Where this PC reaches the running server (<c>http://127.0.0.1:8140</c>); null while it does not run.</param>
/// <param name="Owned">The running server is the launcher's own child (it stops with the launcher); false for one started elsewhere.</param>
public sealed record HostView(
    string? ProgramPath,
    HostRunState Run,
    string? Note,
    bool NoteIsError,
    IReadOnlyList<string> Games,
    string DataFolder,
    bool Experimental,
    string? Address,
    bool Owned)
{
    public bool HasProgram => ProgramPath is not null;

    public bool Equals(HostView? other) => other is not null && ProgramPath == other.ProgramPath && Run == other.Run && Note == other.Note && NoteIsError == other.NoteIsError
        && Games.SequenceEqual(other.Games) && DataFolder == other.DataFolder && Experimental == other.Experimental && Address == other.Address && Owned == other.Owned;

    public override int GetHashCode() => HashCode.Combine(ProgramPath, Run, Note, Address);
}