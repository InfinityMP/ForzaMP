// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-or-later; see LICENSE.
using System.ComponentModel;
using System.Diagnostics;
using System.IO;

namespace ForzaMP.App.ViewModels;

/// <summary>The few places outside the launcher that its pages open: https pages in the browser, a saved file in the file manager.</summary>
internal static class Links
{
    public const string Repo = "https://github.com/InfinityMP/ForzaMP";
    public const string Issues = Repo + "/issues";

    /// <summary>
    /// The launcher runs under Wine / Proton (Linux, the Steam Deck): <see cref="ForzaMP.Core.Platform.WineHost"/>
    /// decides. FORZAMP_FAKE_WINE=1 only pretends, to look at those states of the pages on Windows.
    /// </summary>
    public static bool IsWine => ForzaMP.Core.Platform.WineHost.Detected || Environment.GetEnvironmentVariable("FORZAMP_FAKE_WINE") == "1";

    /// <summary>Steam Deck Game Mode (gamescope): no system tray there, so closing the window really closes.</summary>
    public static bool GameMode =>
        Environment.GetEnvironmentVariable("SteamGamepadUI") is { Length: > 0 }
        || Environment.GetEnvironmentVariable("GAMESCOPE_WAYLAND_DISPLAY") is { Length: > 0 }
        || string.Equals(Environment.GetEnvironmentVariable("XDG_CURRENT_DESKTOP"), "gamescope", StringComparison.OrdinalIgnoreCase);

    /// <summary>An address without its scheme: "play.example.net".</summary>
    public static string HostOf(string? server)
    {
        var s = (server ?? "").Trim();
        var at = s.IndexOf("://", StringComparison.Ordinal);
        return (at >= 0 ? s[(at + 3)..] : s).TrimEnd('/');
    }

    /// <summary>What a new gamertag may be (<see cref="ForzaMP.Core.Gamertag.Valid"/>).</summary>
    public static bool ValidName(string? name) =>
        ForzaMP.Core.Gamertag.Valid(name);

    /// <summary>Opens an https page in the browser; anything else is ignored. False when nothing could open it.</summary>
    public static bool Open(string? url)
    {
        if (!Uri.TryCreate(url, UriKind.Absolute, out var page) || page.Scheme != Uri.UriSchemeHttps)
        {
            return false;
        }
        return Start(new ProcessStartInfo(page.AbsoluteUri) { UseShellExecute = true });
    }

    public static bool Open(Uri? page) => Open(page?.AbsoluteUri);

    /// <summary>
    /// Opens the page and tells the player where it went: under Wine / Proton the browser may open
    /// behind the launcher (Desktop Mode) or not at all (Game Mode), so the address is always shown there.
    /// </summary>
    public static void Open(ShellViewModel shell, string? url)
    {
        ArgumentNullException.ThrowIfNull(shell);
        if (string.IsNullOrEmpty(url))
        {
            return;
        }
        var opened = Open(url);
        if (!opened)
        {
            shell.ShowToast(shell.S["settings.link_failed"], url, ForzaMP.Core.ToastKind.Error);
        }
        else if (IsWine)
        {
            shell.ShowToast(shell.S["settings.link_opened"], url);
        }
    }

    /// <summary>Shows a file in its folder.</summary>
    public static bool ShowInFolder(string path)
    {
        if (File.Exists(path))
        {
            return Start(new ProcessStartInfo("explorer.exe", $"/select,\"{path}\"") { UseShellExecute = false });
        }
        var folder = Directory.Exists(path) ? path : Path.GetDirectoryName(path);
        return folder is { Length: > 0 } && Directory.Exists(folder) && Start(new ProcessStartInfo(folder) { UseShellExecute = true });
    }

    private static bool Start(ProcessStartInfo info)
    {
        try
        {
            Process.Start(info)?.Dispose();
            return true;
        }
        catch (Exception e) when (e is Win32Exception or InvalidOperationException or IOException)
        {
            App.Log("open: " + e.Message);
            return false;
        }
    }
}
