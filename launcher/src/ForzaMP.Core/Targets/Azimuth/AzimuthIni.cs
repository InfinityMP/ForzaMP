// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-or-later; see LICENSE.
using System.Text;

namespace ForzaMP.Core.Targets.Azimuth;

/// <summary>
/// Azimuth's own settings file, <c>&lt;azimuth&gt;\data\azimuth.ini</c>: a <c>[launcher]</c> section (the game
/// it starts, display, player name...) and one <c>[title-&lt;id&gt;]</c> section per game added in Azimuth
/// (<c>folder</c>, <c>name</c>, and that game's own settings). Azimuth writes it as UTF-16LE with a BOM and CRLF.
/// Edited in place, line by line, the way ForzaMP Launcher does: only the keys asked for change, every other
/// line (comments, unknown keys, order, other sections) stays; written to a temporary file and moved over.
/// </summary>
public sealed class AzimuthIni
{
    public const string FileName = "azimuth.ini";
    public const string LauncherSection = "launcher";
    public const string TitlePrefix = "title-";

    private const int MaxBytes = 1 << 20;

    private readonly List<string> _lines;

    private AzimuthIni(List<string> lines) => _lines = lines;

    public static string PathFor(string azimuthRoot) => Path.Combine(azimuthRoot, "data", FileName);

    /// <summary>The file as it is now; an empty one when it is missing, too large or unreadable (never throws).</summary>
    public static AzimuthIni Read(string azimuthRoot)
    {
        try
        {
            var path = PathFor(azimuthRoot);
            var info = new FileInfo(path);
            if (!info.Exists || info.Length > MaxBytes)
            {
                return new AzimuthIni([]);
            }
            // A BOM picks the encoding (Azimuth's own file is UTF-16LE); without one, UTF-8.
            var text = File.ReadAllText(path);
            return new AzimuthIni([.. text.Replace("\r\n", "\n", StringComparison.Ordinal).Split('\n')]);
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException or ArgumentException or NotSupportedException)
        {
            return new AzimuthIni([]);
        }
    }

    /// <summary>The value of <paramref name="key"/> in <c>[section]</c> (trimmed), or null when either is missing.</summary>
    public string? Get(string section, string key)
    {
        var (start, end) = Bounds(section);
        if (start < 0)
        {
            return null;
        }
        for (var i = start + 1; i < end; i++)
        {
            if (KeyAt(_lines[i]) is { } k && string.Equals(k, key, StringComparison.OrdinalIgnoreCase))
            {
                return _lines[i][(_lines[i].IndexOf('=', StringComparison.Ordinal) + 1)..].Trim();
            }
        }
        return null;
    }

    /// <summary>Sets <paramref name="key"/> in <c>[section]</c>: the line rewritten where it is, else added at the section's end (the section added at the file's end when missing).</summary>
    public void Set(string section, string key, string value)
    {
        var line = $"{key}={value}";
        var (start, end) = Bounds(section);
        if (start < 0)
        {
            while (_lines.Count > 0 && _lines[^1].Trim().Length == 0)
            {
                _lines.RemoveAt(_lines.Count - 1);
            }
            _lines.Add($"[{section}]");
            _lines.Add(line);
            return;
        }
        for (var i = start + 1; i < end; i++)
        {
            if (KeyAt(_lines[i]) is { } k && string.Equals(k, key, StringComparison.OrdinalIgnoreCase))
            {
                _lines[i] = line;
                return;
            }
        }
        // after the section's last non-empty line
        var at = end;
        while (at - 1 > start && _lines[at - 1].Trim().Length == 0)
        {
            at--;
        }
        _lines.Insert(at, line);
    }

    /// <summary>The ids of every <c>[title-&lt;id&gt;]</c> section, lower case, in file order.</summary>
    public IReadOnlyList<string> TitleIds() =>
    [
        .. _lines.Select(l => l.Trim())
            .Where(l => l.Length > TitlePrefix.Length + 2 && l[0] == '[' && l[^1] == ']' && l[1..].StartsWith(TitlePrefix, StringComparison.OrdinalIgnoreCase))
            .Select(l => l[(1 + TitlePrefix.Length)..^1].Trim().ToLowerInvariant())
            .Distinct(StringComparer.Ordinal),
    ];

    /// <summary>Writes the file back atomically enough (a temporary file, then a move), as UTF-16LE with a BOM and CRLF, as Azimuth does.</summary>
    public void Write(string azimuthRoot)
    {
        var path = PathFor(azimuthRoot);
        var lines = _lines.ToList();
        while (lines.Count > 0 && lines[^1].Length == 0)
        {
            lines.RemoveAt(lines.Count - 1);
        }
        var text = string.Join("\r\n", lines) + "\r\n";
        var tmp = path + ".forzamp-new";
        File.WriteAllText(tmp, text, new UnicodeEncoding(bigEndian: false, byteOrderMark: true));
        File.Move(tmp, path, overwrite: true);
    }

    /// <summary>The line index of <c>[section]</c> and the index where it ends (the next section or the file's end); (-1, -1) when missing.</summary>
    private (int Start, int End) Bounds(string section)
    {
        var header = $"[{section}]";
        var start = _lines.FindIndex(l => string.Equals(l.Trim(), header, StringComparison.OrdinalIgnoreCase));
        if (start < 0)
        {
            return (-1, -1);
        }
        var end = start + 1;
        while (end < _lines.Count && !_lines[end].TrimStart().StartsWith('['))
        {
            end++;
        }
        return (start, end);
    }

    private static string? KeyAt(string line)
    {
        var trimmed = line.TrimStart();
        if (trimmed.StartsWith(';') || trimmed.StartsWith('#'))
        {
            return null;
        }
        var eq = line.IndexOf('=', StringComparison.Ordinal);
        return eq > 0 ? line[..eq].Trim() : null;
    }
}
