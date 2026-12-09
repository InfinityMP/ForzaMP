// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-or-later; see LICENSE.
using System.Globalization;
using System.Text;

namespace ForzaMP.Core.Diagnostics;

/// <summary>
/// Helpers for the files a bug report carries: the recent files of a folder, a log's tail, and the
/// bundle's index. What a game leaves behind comes from its target (<see cref="Targets.IGameTarget.SupportItems"/>).
/// </summary>
public static class RuntimeFiles
{
    public const long MaxFileBytes = 4L * 1024 * 1024;
    public const long MaxTotalBytes = 20L * 1024 * 1024;
    public const int KeepRecent = 4;

    /// <summary>The folder's files changed since <paramref name="since"/>, plus its newest <see cref="KeepRecent"/>; newest first.</summary>
    internal static List<FileInfo> Pick(string folder, string pattern, DateTimeOffset since)
    {
        try
        {
            if (!Directory.Exists(folder))
            {
                return [];
            }
            var all = new DirectoryInfo(folder).EnumerateFiles(pattern).Where(f => (f.Attributes & FileAttributes.ReparsePoint) == 0)
                .OrderByDescending(f => f.LastWriteTimeUtc).Take(64).ToList();
            return [.. all.Where((f, i) => i < KeepRecent || f.LastWriteTimeUtc >= since.UtcDateTime.AddMinutes(-1))];
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException or ArgumentException)
        {
            return [];
        }
    }

    /// <summary>Copies the last <paramref name="max"/> bytes of a file (from the start of a line, with a first line saying so); returns the bytes written.</summary>
    internal static long Tail(string from, string to, long max)
    {
        try
        {
            if (max <= 0 || !File.Exists(from))
            {
                return 0;
            }
            using var source = new FileStream(from, FileMode.Open, FileAccess.Read, FileShare.ReadWrite | FileShare.Delete);
            using var dest = File.Create(to);
            if (source.Length > max)
            {
                source.Seek(-max, SeekOrigin.End);
                for (int b; (b = source.ReadByte()) >= 0 && b != '\n';)
                {
                    // the rest of the line the cut fell in
                }
                dest.Write(Encoding.UTF8.GetBytes(string.Create(CultureInfo.InvariantCulture,
                    $"[the last {source.Length - source.Position} of {source.Length} bytes: the report keeps the tail]\n")));
            }
            source.CopyTo(dest);
            return dest.Length;
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException)
        {
            return 0;
        }
    }

    /// <summary>The bundle's <c>index.txt</c>: every file in it, with its size and when it was last written.</summary>
    public static void WriteIndex(string bundle)
    {
        try
        {
            var b = new StringBuilder("Files in this report (size in bytes, last written UTC, path). Long logs keep their tail.\n");
            foreach (var file in new DirectoryInfo(bundle).EnumerateFiles("*", SearchOption.AllDirectories).OrderBy(f => f.FullName, StringComparer.OrdinalIgnoreCase))
            {
                b.Append(CultureInfo.InvariantCulture, $"{file.Length,10}  {file.LastWriteTimeUtc:yyyy-MM-dd'T'HH:mm:ss'Z'}  {Path.GetRelativePath(bundle, file.FullName).Replace('\\', '/')}\n");
            }
            File.WriteAllText(Path.Combine(bundle, "index.txt"), b.ToString());
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException)
        {
            // a report without its list
        }
    }
}
