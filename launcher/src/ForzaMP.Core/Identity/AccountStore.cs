// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-or-later; see LICENSE.
using System.Globalization;
using System.Text;

namespace ForzaMP.Core.Identity;

/// <summary>The account signed in on this computer: its gamertag and what signs it in.</summary>
/// <param name="Secret">A device key (<c>d.&lt;8 hex&gt;.&lt;32 hex&gt;</c>) or six digits. Never shown, never logged (<see cref="ToString"/> leaves it out).</param>
/// <param name="PrivacyVersion">The version of the privacy policy accepted; "" when not known.</param>
/// <param name="Discord">Made or signed in with Discord.</param>
internal sealed record InfinityAccount(string Name, string Secret, bool Consent = false, string PrivacyVersion = "", bool Discord = false)
{
    public override string ToString() => $"InfinityAccount {{ {Name} }}";

    /// <summary>The network's gamertag rule: 3 to 16 of letters, digits, <c>_</c> and <c>-</c>.</summary>
    public static bool ValidName(string? name) =>
        name is { Length: >= 3 and <= 16 } && name.All(c => char.IsAsciiLetterOrDigit(c) || c is '_' or '-');

    public static bool IsDeviceKey(string? secret) =>
        secret is { Length: 43 } && secret.StartsWith("d.", StringComparison.Ordinal) && secret[10] == '.'
        && secret[2..10].All(char.IsAsciiHexDigitLower) && secret[11..].All(char.IsAsciiHexDigitLower);

    public static bool ValidSecret(string? secret) => IsDeviceKey(secret) || (secret is { Length: 6 } && secret.All(char.IsAsciiDigit));

    public bool Same(string name) => string.Equals(Name, name, StringComparison.OrdinalIgnoreCase);
}

/// <summary>What the store said: <see cref="Readable"/> false when it is there and cannot be read (then nothing may be concluded, and nothing is written).</summary>
internal readonly record struct StoredAccount(bool Readable, InfinityAccount? Account);

/// <summary>
/// The network's shared account store: one file per user of the computer that every game of the network reads and writes,
/// so one sign-in holds in all of them. <c>%APPDATA%\Infinity\accounts.dat</c>, protected for the current user; inside,
/// UTF-8 lines <c>key=value</c> that start with <c>v=1</c>, the account of an address under <c>acct.&lt;k&gt;.</c>. Keys
/// this version does not know are kept; a file of a later version is read and never written.
/// <para>
/// A writer holds <c>accounts.lock</c> beside it (older than 10 s: left behind), reads the file again, changes it and
/// replaces it in one step. Reading takes no lock. Every call reads or writes files: never on the window's thread.
/// </para>
/// </summary>
internal sealed class AccountStore
{
    private const int Version = 1;
    private const int MaxBytes = 64 * 1024;
    private static readonly TimeSpan LockStale = TimeSpan.FromSeconds(10);
    private static readonly TimeSpan Retry = TimeSpan.FromMilliseconds(50);
    private const int LockTries = 40;
    private static readonly string[] AccountFields = ["name", "pin", "consent", "privacy", "discord"];
    private static readonly byte[] Entropy = Encoding.ASCII.GetBytes("infinity/accounts/v1");

    private readonly string _folder;
    private (DateTime Written, long Size)? _seen;

    /// <param name="folder">Null: the user's own. Tests pass a folder of theirs.</param>
    public AccountStore(string? folder = null) =>
        _folder = folder ?? Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.ApplicationData), "Infinity");

    public string FilePath => Path.Combine(_folder, "accounts.dat");

    private string LockPath => Path.Combine(_folder, "accounts.lock");

    /// <summary>An address as the store spells it: trimmed, https when it names no scheme, no trailing slash; null when it is none.</summary>
    public static string? Origin(string? address)
    {
        var s = (address ?? "").Trim(' ', '\t').TrimEnd('/', ' ', '\t');
        if (s.Length == 0 || s.Any(c => c is <= ' ' or '"' or '\\'))
        {
            return null;
        }
        return s.StartsWith("http://", StringComparison.Ordinal) || s.StartsWith("https://", StringComparison.Ordinal) ? s : "https://" + s;
    }

    /// <summary>The <c>&lt;k&gt;</c> of an address: FNV-1a 64 of its lower-case bytes, as 16 hex digits.</summary>
    public static string? KeyOf(string? address)
    {
        if (Origin(address) is not { } origin)
        {
            return null;
        }
        var h = 14695981039346656037UL;
        foreach (var b in Encoding.UTF8.GetBytes(origin))
        {
            var lower = b is >= (byte)'A' and <= (byte)'Z' ? (byte)(b + 32) : b;
            h = unchecked((h ^ lower) * 1099511628211UL);
        }
        return h.ToString("x16", CultureInfo.InvariantCulture);
    }

    /// <summary>The account kept for the Identity Provider at <paramref name="provider"/>.</summary>
    public StoredAccount Get(string provider)
    {
        if (KeyOf(provider) is not { } k)
        {
            return new(true, null);
        }
        return Load() is { } doc ? new(true, doc.Account(k)) : new(false, null);
    }

    /// <summary>Keeps <paramref name="account"/> as the one of that Identity Provider. True when the store holds it now.</summary>
    public bool Put(string provider, InfinityAccount account)
    {
        if (KeyOf(provider) is not { } k || !InfinityAccount.ValidName(account.Name) || !InfinityAccount.ValidSecret(account.Secret))
        {
            return false;
        }
        return Change(doc =>
        {
            if (doc.Account(k) == account)
            {
                return false;
            }
            doc.Set(k, "origin", Origin(provider));
            doc.Set(k, "identity", "1");
            doc.Set(k, "name", account.Name);
            doc.Set(k, "pin", account.Secret);
            doc.Set(k, "consent", account.Consent ? "1" : "0");
            doc.Set(k, "privacy", account.PrivacyVersion);
            doc.Set(k, "discord", account.Discord ? "1" : null);
            doc.Set(k, "updated", Now());
            doc.Set(k, "out", null);
            doc.Set(k, "out_name", null);
            return true;
        });
    }

    /// <summary>
    /// The account goes: signed out, or deleted, in every game. Only while the store holds <paramref name="name"/>:
    /// another gamertag that signed in meanwhile stays. True when it is not (or no longer) there.
    /// </summary>
    public bool Remove(string provider, string name)
    {
        if (KeyOf(provider) is not { } k || !InfinityAccount.ValidName(name))
        {
            return false;
        }
        return Change(doc =>
        {
            var was = doc.Account(k);
            var gone = was is null && doc.Get(k, "out").Length > 0 && string.Equals(doc.Get(k, "out_name"), name, StringComparison.OrdinalIgnoreCase);
            if (gone || (was is not null && !was.Same(name)))
            {
                return false;
            }
            foreach (var field in AccountFields)
            {
                doc.Set(k, field, null);
            }
            var now = Now();
            doc.Set(k, "updated", now);
            doc.Set(k, "out", now);
            doc.Set(k, "out_name", name);
            return true;
        });
    }

    /// <summary>True when the file changed since the last call (another game wrote it, or this launcher); the first call says true. Cheap.</summary>
    public bool Changed()
    {
        (DateTime, long) now = default;
        try
        {
            var file = new FileInfo(FilePath);
            if (file.Exists)
            {
                now = (file.LastWriteTimeUtc, file.Length);
            }
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException)
        {
            return false;
        }
        var changed = _seen != now;
        _seen = now;
        return changed;
    }

    private static string Now() => DateTimeOffset.UtcNow.ToUnixTimeSeconds().ToString(CultureInfo.InvariantCulture);

    /// <summary>The file, an empty one when there is none, or null when it cannot be read.</summary>
    private Doc? Load()
    {
        for (var tries = 0; tries < 2; tries++)
        {
            if (tries > 0)
            {
                Thread.Sleep(Retry); // replaced at that very moment: once more
            }
            try
            {
                using var file = new FileStream(FilePath, FileMode.Open, FileAccess.Read, FileShare.ReadWrite | FileShare.Delete);
                if (file.Length > 2 * MaxBytes)
                {
                    return null;
                }
                var sealedBytes = new byte[file.Length];
                file.ReadExactly(sealedBytes);
                if (PinVault.Crypt(sealedBytes, protect: false, Entropy) is { Length: > 0 and <= MaxBytes } plain && Doc.Parse(plain) is { } doc)
                {
                    return doc;
                }
            }
            catch (Exception e) when (e is FileNotFoundException or DirectoryNotFoundException)
            {
                return new Doc();
            }
            catch (Exception e) when (e is IOException or UnauthorizedAccessException)
            {
                // held or half-way: the next try
            }
        }
        return null;
    }

    /// <summary>Read, change, write, under the lock. True when written or nothing was to change.</summary>
    private bool Change(Func<Doc, bool> edit)
    {
        try
        {
            Directory.CreateDirectory(_folder);
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException)
        {
            return false;
        }
        if (!TakeLock())
        {
            return false;
        }
        try
        {
            if (Load() is not { } doc)
            {
                return false;
            }
            if (!edit(doc))
            {
                return true;
            }
            if (doc.Version > Version)
            {
                return false;
            }
            doc.CountWrite();
            return PinVault.Crypt(doc.ToBytes(), protect: true, Entropy) is { } sealedBytes && Replace(sealedBytes);
        }
        finally
        {
            Delete(LockPath);
        }
    }

    private bool Replace(byte[] bytes)
    {
        var tmp = FilePath + ".tmp";
        for (var tries = 0; tries < 5; tries++)
        {
            if (tries > 0)
            {
                Thread.Sleep(Retry); // a reader holds the file a moment
            }
            try
            {
                File.WriteAllBytes(tmp, bytes);
                File.Move(tmp, FilePath, overwrite: true);
                return true;
            }
            catch (Exception e) when (e is IOException or UnauthorizedAccessException)
            {
                // once more
            }
        }
        Delete(tmp);
        return false;
    }

    private bool TakeLock()
    {
        for (var i = 0; i < LockTries; i++)
        {
            try
            {
                using var held = new FileStream(LockPath, FileMode.CreateNew, FileAccess.Write, FileShare.ReadWrite | FileShare.Delete);
                held.Write(Encoding.ASCII.GetBytes(string.Create(CultureInfo.InvariantCulture, $"{Environment.ProcessId} {Now()}\n")));
                return true;
            }
            catch (Exception e) when (e is IOException or UnauthorizedAccessException)
            {
                // another game writes
            }
            try
            {
                var at = File.GetLastWriteTimeUtc(LockPath);
                if (File.Exists(LockPath) && DateTime.UtcNow - at > LockStale)
                {
                    Delete(LockPath); // left behind by a process that ended while it held it
                    continue;
                }
            }
            catch (Exception e) when (e is IOException or UnauthorizedAccessException)
            {
                // gone meanwhile
            }
            Thread.Sleep(Retry);
        }
        return false;
    }

    private static void Delete(string path)
    {
        try
        {
            File.Delete(path);
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException)
        {
            // a stale lock is taken away by the next writer
        }
    }

    /// <summary>The file's lines. Latin-1 both ways: bytes another game wrote come back as they were.</summary>
    private sealed class Doc
    {
        private readonly List<(string Key, string Value)> _lines = [];

        public int Version { get; private set; } = AccountStore.Version;

        /// <summary>Null when it is not a store: no <c>v=</c> first, or a line without <c>=</c>.</summary>
        public static Doc? Parse(byte[] bytes)
        {
            var from = bytes is [0xEF, 0xBB, 0xBF, ..] ? 3 : 0;
            var doc = new Doc { Version = 0 };
            foreach (var raw in Encoding.Latin1.GetString(bytes, from, bytes.Length - from).Split('\n'))
            {
                var line = raw.EndsWith('\r') ? raw[..^1] : raw;
                if (line.Length == 0 || line[0] == '#')
                {
                    continue;
                }
                var eq = line.IndexOf('=', StringComparison.Ordinal);
                if (eq <= 0)
                {
                    return null;
                }
                var (key, value) = (line[..eq], line[(eq + 1)..]);
                if (doc.Version > 0)
                {
                    doc.Put(key, value);
                }
                else if (key != "v" || !int.TryParse(value, NumberStyles.None, CultureInfo.InvariantCulture, out var v) || v < 1)
                {
                    return null;
                }
                else
                {
                    doc.Version = v;
                }
            }
            return doc.Version > 0 ? doc : null;
        }

        public byte[] ToBytes()
        {
            var b = new StringBuilder().Append(CultureInfo.InvariantCulture, $"v={Version}\n");
            foreach (var (key, value) in _lines)
            {
                b.Append(key).Append('=').Append(value).Append('\n');
            }
            return Encoding.Latin1.GetBytes(b.ToString());
        }

        public string Get(string k, string field) => Find($"acct.{k}.{field}") is var i and >= 0 ? _lines[i].Value : "";

        public void Set(string k, string field, string? value) => Put($"acct.{k}.{field}", value);

        public InfinityAccount? Account(string k) =>
            Get(k, "name") is var name && Get(k, "pin") is var secret && InfinityAccount.ValidName(name) && InfinityAccount.ValidSecret(secret)
                ? new(name, secret, Get(k, "consent") == "1", Get(k, "privacy"), Get(k, "discord") == "1")
                : null;

        public void CountWrite()
        {
            var i = Find("rev");
            var rev = i >= 0 && long.TryParse(_lines[i].Value, NumberStyles.None, CultureInfo.InvariantCulture, out var n) ? n : 0;
            Put("rev", (rev + 1).ToString(CultureInfo.InvariantCulture));
        }

        private int Find(string key) => _lines.FindIndex(l => l.Key == key);

        /// <summary>Null or "": the key goes.</summary>
        private void Put(string key, string? value)
        {
            var i = Find(key);
            if (string.IsNullOrEmpty(value))
            {
                if (i >= 0)
                {
                    _lines.RemoveAt(i);
                }
            }
            else if (i >= 0)
            {
                _lines[i] = (key, value);
            }
            else
            {
                _lines.Add((key, value));
            }
        }
    }
}
