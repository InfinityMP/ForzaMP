// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-or-later; see LICENSE.
using System.Runtime.InteropServices;
using System.Text;

namespace ForzaMP.Core;

/// <summary>
/// The PIN at rest in client.toml (owner, 2026-11-23): encrypted with Windows' DPAPI for the current user
/// (<c>pin = "dpapi:&lt;base64&gt;"</c>), so opening the file does not show it. Under Wine/Proton the same
/// crypt32 calls work. The folder stays portable: on another PC or user the value cannot be decrypted,
/// reads as no PIN, and the launcher asks for the PIN once (the player knows it). A plain 6-digit PIN from
/// an older file is still read, and is encrypted at the next save.
/// </summary>
public static class PinVault
{
    private const string Prefix = "dpapi:";
    private const int UiForbidden = 0x1;
    private static readonly byte[] Entropy = Encoding.ASCII.GetBytes("infinity-pin-v1");

    /// <summary>A server's management token (OD-254 §14.1) is kept the same way, under its own entropy: a PIN's value never opens a token or the reverse.</summary>
    private static readonly byte[] TokenEntropy = Encoding.ASCII.GetBytes("infinity-admin-token-v1");

    /// <summary>What client.toml keeps for <paramref name="pin"/>: "" for none, else the encrypted form (the plain PIN only if encryption is unavailable).</summary>
    public static string Protect(string pin)
    {
        if (string.IsNullOrEmpty(pin))
        {
            return "";
        }
        return Crypt(Encoding.UTF8.GetBytes(pin), protect: true, Entropy) is { } sealedBytes ? Prefix + Convert.ToBase64String(sealedBytes) : pin;
    }

    /// <summary>What client.toml keeps for a remote server's management token: "" for none, else <c>dpapi:&lt;base64&gt;</c> (never plain: without DPAPI it is not kept).</summary>
    internal static string ProtectToken(string token) =>
        string.IsNullOrEmpty(token) ? "" : Crypt(Encoding.UTF8.GetBytes(token), protect: true, TokenEntropy) is { } sealedBytes ? Prefix + Convert.ToBase64String(sealedBytes) : "";

    /// <summary>The token from what client.toml keeps, or "" when it cannot be read here (another PC or user: the player pastes it again).</summary>
    internal static string RevealToken(string stored)
    {
        if (string.IsNullOrEmpty(stored) || !stored.StartsWith(Prefix, StringComparison.Ordinal))
        {
            return "";
        }
        try
        {
            return Crypt(Convert.FromBase64String(stored[Prefix.Length..]), protect: false, TokenEntropy) is { } plain ? Encoding.UTF8.GetString(plain) : "";
        }
        catch (FormatException)
        {
            return "";
        }
    }

    /// <summary>The PIN from what client.toml keeps: the decrypted PIN, a legacy plain PIN as it is, or "" when it cannot be read here.</summary>
    public static string Reveal(string stored)
    {
        if (string.IsNullOrEmpty(stored))
        {
            return "";
        }
        if (!stored.StartsWith(Prefix, StringComparison.Ordinal))
        {
            return stored; // an older file's plain PIN: encrypted at the next save
        }
        try
        {
            return Crypt(Convert.FromBase64String(stored[Prefix.Length..]), protect: false, Entropy) is { } plain ? Encoding.UTF8.GetString(plain) : "";
        }
        catch (FormatException)
        {
            return "";
        }
    }

    internal static unsafe byte[]? Crypt(byte[] data, bool protect, byte[] entropyBytes)
    {
        fixed (byte* input = data)
        fixed (byte* entropy = entropyBytes)
        {
            var inBlob = new DataBlob { Size = data.Length, Data = (nint)input };
            var entropyBlob = new DataBlob { Size = entropyBytes.Length, Data = (nint)entropy };
            var outBlob = default(DataBlob);
            try
            {
                var ok = protect
                    ? CryptProtectData(ref inBlob, null, ref entropyBlob, 0, 0, UiForbidden, ref outBlob)
                    : CryptUnprotectData(ref inBlob, 0, ref entropyBlob, 0, 0, UiForbidden, ref outBlob);
                if (!ok || outBlob.Data == 0)
                {
                    return null;
                }
                var result = new byte[outBlob.Size];
                Marshal.Copy(outBlob.Data, result, 0, outBlob.Size);
                return result;
            }
            catch (Exception e) when (e is DllNotFoundException or EntryPointNotFoundException)
            {
                return null;
            }
            finally
            {
                if (outBlob.Data != 0)
                {
                    LocalFree(outBlob.Data);
                }
            }
        }
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct DataBlob
    {
        public int Size;
        public nint Data;
    }

    [DllImport("crypt32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool CryptProtectData(ref DataBlob dataIn, string? description, ref DataBlob entropy, nint reserved, nint prompt, int flags, ref DataBlob dataOut);

    [DllImport("crypt32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool CryptUnprotectData(ref DataBlob dataIn, nint description, ref DataBlob entropy, nint reserved, nint prompt, int flags, ref DataBlob dataOut);

    [DllImport("kernel32.dll")]
    private static extern nint LocalFree(nint memory);
}
