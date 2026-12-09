// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-or-later; see LICENSE.
using Microsoft.Win32;

namespace ForzaMP.Core.Targets;

/// <summary>Steam's library folders, read from its files only (Steam itself is never started or asked).</summary>
public static class SteamLibraries
{
    public static IEnumerable<string> All()
    {
        var seen = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        var roots = new List<string>();
        try
        {
            if (Registry.CurrentUser.OpenSubKey(@"Software\Valve\Steam")?.GetValue("SteamPath") is string path)
            {
                roots.Add(path.Replace('/', '\\'));
            }
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException or System.Security.SecurityException)
        {
            // no Steam for this user
        }
        roots.Add(Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.ProgramFilesX86), "Steam"));
        foreach (var root in roots.ToArray())
        {
            try
            {
                var vdf = Path.Combine(root, "steamapps", "libraryfolders.vdf");
                if (File.Exists(vdf))
                {
                    roots.AddRange(LibraryPaths(File.ReadAllText(vdf)));
                }
            }
            catch (Exception e) when (e is IOException or UnauthorizedAccessException)
            {
                // unreadable: only the root itself
            }
        }
        return roots.Where(r => r.Length > 0 && seen.Add(r.TrimEnd('\\', '/')));
    }

    /// <summary><c>"path"  "D:\\SteamLibrary"</c> lines of Steam's libraryfolders.vdf.</summary>
    public static IEnumerable<string> LibraryPaths(string vdf)
    {
        ArgumentNullException.ThrowIfNull(vdf);
        foreach (var line in vdf.Split('\n'))
        {
            var parts = line.Split('"').Where(s => s.Trim().Length > 0).ToArray();
            if (parts.Length >= 2 && parts[0] == "path")
            {
                yield return parts[1].Replace(@"\\", @"\", StringComparison.Ordinal);
            }
        }
    }
}
