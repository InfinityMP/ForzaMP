// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-or-later; see LICENSE.
namespace ForzaMP.Core.Targets;

/// <summary>
/// The one build of a game runtime this launcher installs: a release asset named by repository,
/// tag and file name, with an estimate of its size. It is written in the launcher's source and
/// changes only with a launcher release: nothing here, nor in <see cref="RuntimeInstaller"/>,
/// asks a server which release is the newest, so a new upstream release can neither break nor
/// replace what players have. A target hands its pinned entry out as
/// <see cref="IGameTarget.Runtime"/>.
/// <para>
/// A runtime is the program only. The game itself is never part of it: the player brings their
/// own copy, and whatever the runtime makes from it stays on their machine
/// (<see cref="Preserved"/> keeps an update away from all of it).
/// </para>
/// </summary>
public sealed record RuntimeManifest
{
    /// <summary>What the player calls it ("Azimuth").</summary>
    public required string Name { get; init; }

    /// <summary>The runtime's version, as the target's <see cref="GameInstall.Version"/> names it ("0.1.15-forzamp").</summary>
    public required string Version { get; init; }

    /// <summary>The GitHub repository the release is in (<c>owner/name</c>).</summary>
    public required string Repository { get; init; }

    /// <summary>The release's tag ("v0.1.15-forzamp"). Never a moving name such as a branch.</summary>
    public required string Tag { get; init; }

    /// <summary>The asset's file name in that release (a zip).</summary>
    public required string Asset { get; init; }

    /// <summary>The asset's size in bytes as the launcher shows it before a download starts, and its progress when the server gives no length. 0: not known. An estimate: no download is refused for another size, and no hash is checked.</summary>
    public long Size { get; init; }

    /// <summary>The runtime's executable, at the root of the install ("azimuth.exe").</summary>
    public required string Executable { get; init; }

    /// <summary>The size of the files the asset unpacks to, in bytes (measured from the asset).</summary>
    public required long InstalledSize { get; init; }

    /// <summary>
    /// Disk space the runtime's own first-run setup needs on top (what it builds from the
    /// player's game), in bytes. Only counted when checking free space before a new install.
    /// </summary>
    public long SetupSpace { get; init; }

    /// <summary>
    /// Versions ending in this (or in it and a point release, ".1") are builds of the same lineage ("-forzamp": the
    /// fork this launcher installed up to 0.1.16-forzamp.1): an install of one may be updated in place, also to an
    /// official release. Any other install is someone else's and is left alone.
    /// </summary>
    public required string LineageSuffix { get; init; }

    /// <summary>The folder name under the launcher's data folder for the default location.</summary>
    public required string FolderName { get; init; }

    /// <summary>
    /// Top-level names of an install that an update never replaces once they exist: the bundled
    /// toolchain, the setup's state, the player's settings, saves and mods, logs, and everything
    /// made from the player's game. One <c>*</c> stands for any run of characters. Compared in
    /// any case.
    /// </summary>
    public IReadOnlyList<string> Preserved { get; init; } = [];

    /// <summary>
    /// Paths (relative to the install, any separator) inside a <see cref="Preserved"/> name that an update does replace
    /// all the same: what belongs to the runtime build itself (Azimuth's <c>data\bin</c>).
    /// </summary>
    public IReadOnlyList<string> Replaced { get; init; } = [];


    /// <summary>Whose work the runtime is, and its license.</summary>
    public required RuntimeCredit Credit { get; init; }

    /// <summary>
    /// Which of the release's builds this is, in English, when the release has more than one for the
    /// platform ("no AVX2"); null for its main build.
    /// </summary>
    public string? Variant { get; init; }

    /// <summary>The catalog key of <see cref="Variant"/>.</summary>
    public string? VariantKey { get; init; }

    /// <summary><see cref="Variant"/> in the language in use; null for the main build.</summary>
    public string? VariantText => Variant is null ? null : VariantKey is { } key ? Strings.T(key, Variant) : Variant;

    /// <summary>The version as the window names it: "0.1.16-forzamp.1", "0.1.16-forzamp.1 (no AVX2)".</summary>
    public string Label => VariantText is { } variant ? $"{Version} ({variant})" : Version;

    /// <summary>
    /// Where the asset is downloaded from: the release's own download address for exactly
    /// <see cref="Tag"/> and <see cref="Asset"/>.
    /// </summary>
    public Uri Url => UrlOverride ?? new Uri($"https://github.com/{Repository}/releases/download/{Tag}/{Asset}");

    /// <summary>A server inside a test.</summary>
    internal Uri? UrlOverride { get; init; }

    /// <summary>
    /// Whether an install of <paramref name="version"/> is one this launcher may update in place: this very version, or
    /// a build of the lineage, which ends in <see cref="LineageSuffix"/> or in it and a point release ("0.1.16-forzamp",
    /// "0.1.16-forzamp.1"; never "0.1.16-forzampx").
    /// </summary>
    public bool SameLineage(string? version)
    {
        if (version is null)
        {
            return false;
        }
        if (version == Version)
        {
            return true;
        }
        var at = LineageSuffix.Length > 0 ? version.LastIndexOf(LineageSuffix, StringComparison.Ordinal) : -1;
        if (at <= 0)
        {
            return false;
        }
        var rest = version[(at + LineageSuffix.Length)..];
        return rest.Length == 0 || (rest[0] == '.' && rest.Length > 1 && rest[1..].All(char.IsAsciiDigit));
    }

    /// <summary>Whether a path inside the install (relative, any separator) is under a <see cref="Preserved"/> name.</summary>
    public bool IsPreserved(string relativePath)
    {
        ArgumentNullException.ThrowIfNull(relativePath);
        var top = TopName(relativePath);
        if (!Preserved.Any(p => Matches(p, top)))
        {
            return false;
        }
        var path = relativePath.TrimStart('/', '\\').Replace('/', '\\');
        return !Replaced.Any(r => path.Equals(r, StringComparison.OrdinalIgnoreCase) || path.StartsWith(r.TrimEnd('\\') + "\\", StringComparison.OrdinalIgnoreCase));
    }

    internal static string TopName(string relativePath)
    {
        var path = relativePath.TrimStart('/', '\\');
        var cut = path.IndexOfAny(['/', '\\']);
        return cut < 0 ? path : path[..cut];
    }

    private static bool Matches(string pattern, string name)
    {
        var star = pattern.IndexOf('*', StringComparison.Ordinal);
        if (star < 0)
        {
            return pattern.Equals(name, StringComparison.OrdinalIgnoreCase);
        }
        var (head, tail) = (pattern[..star], pattern[(star + 1)..]);
        return name.Length >= head.Length + tail.Length
            && name.StartsWith(head, StringComparison.OrdinalIgnoreCase)
            && name.EndsWith(tail, StringComparison.OrdinalIgnoreCase);
    }
}

/// <summary>Credit for a runtime the launcher installs: shown in About and on the install step, and kept in NOTICE.</summary>
/// <param name="Summary">One or two sentences for the player, naming the project and its author.</param>
/// <param name="Project">The original project's name.</param>
/// <param name="ProjectUrl">The original project's page.</param>
/// <param name="SourceUrl">The source of the exact build that is installed (the fork, at the pinned tag).</param>
/// <param name="License">The license's short name ("MIT").</param>
/// <param name="Notice">The copyright and permission notice, in full, as the license requires with every copy.</param>
/// <param name="LicensesFolder">The folder of the install that holds this notice and those of the libraries the runtime ships.</param>
public sealed record RuntimeCredit(string Summary, string Project, Uri ProjectUrl, Uri SourceUrl, string License, string Notice, string LicensesFolder)
{
    /// <summary>The catalog key of <see cref="Summary"/> (which is its English), when it has one.</summary>
    public string? SummaryKey { get; init; }

    /// <summary>The original project's creator, as the project's license names them.</summary>
    public string? Author { get; init; }

    /// <summary>The creator's page (Settings › About links it).</summary>
    public Uri? AuthorUrl { get; init; }

    /// <summary>The original project's license file, online.</summary>
    public Uri? LicenseUrl { get; init; }

    /// <summary>This credit with its summary in the language in use.</summary>
    public RuntimeCredit Localized() => SummaryKey is { } key && Strings.T(key, Summary) is var text && text != Summary ? this with { Summary = text } : this;
}
