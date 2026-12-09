// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-or-later; see LICENSE.
using System.Globalization;

namespace ForzaMP.Core.Overlay;

/// <summary>
/// A player's disc as the launcher draws it (the window's <c>c:Avatar</c>, the invite toasts and the in-game overlay): one or
/// two letters of the name on a colour hashed from it. The same on every run and machine.
/// </summary>
public static class AvatarArt
{
    private static readonly uint[] Discs =
    [
        0xFF2F6BFF, 0xFF7A4DFF, 0xFFE2498A, 0xFFF0443A, 0xFFF08A1A, 0xFF12A86B, 0xFF0E9DB8, 0xFF5B5BD6, 0xFFC0399F, 0xFF4E8F2D,
    ];

    /// <summary>FNV-1a: the same on every run and machine (string.GetHashCode is not).</summary>
    public static uint Hash(string? text)
    {
        var hash = 2166136261u;
        foreach (var c in text ?? "")
        {
            hash = (hash ^ c) * 16777619u;
        }
        return hash;
    }

    /// <summary>The disc's colour of a name as 0xAARRGGBB.</summary>
    public static uint DiscArgb(string? name) => Discs[Hash(name) % (uint)Discs.Length];

    /// <summary>The disc's colour of a name as "#AARRGGBB" (the name trimmed, as the window's Avatar takes it).</summary>
    public static string DiscText(string? name) => "#" + DiscArgb((name ?? "").Trim()).ToString("X8", CultureInfo.InvariantCulture);

    /// <summary>One or two letters of a name, as the disc shows them: "AlexFan" → "AF", "luna" → "L", "Big Kai" → "BK".</summary>
    public static string InitialsOf(string? displayName)
    {
        var name = (displayName ?? "").Trim();
        var parts = name.Split([' ', '_', '-', '.'], StringSplitOptions.RemoveEmptyEntries);
        return parts.Length switch
        {
            0 => "?",
            1 => First(parts[0]) + Second(parts[0]),
            _ => First(parts[0]) + First(parts[^1]),
        };

        static string First(string s) => StringInfo.GetNextTextElement(s).ToUpperInvariant();

        static string Second(string s)
        {
            for (var i = 1; i < s.Length; i++)
            {
                if (char.IsUpper(s[i]) || char.IsDigit(s[i]))
                {
                    return s[i].ToString();
                }
            }
            return "";
        }
    }
}
