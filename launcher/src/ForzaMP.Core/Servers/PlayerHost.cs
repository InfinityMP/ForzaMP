// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-or-later; see LICENSE.
using System.ComponentModel;
using System.Diagnostics;
using System.Text.Json;
using ForzaMP.Core.Net;

namespace ForzaMP.Core.Servers;

/// <summary>
/// This PC as the host of its player's private lobbies: the shipped <c>forzamp-server private-host</c>, running while the
/// player holds a game session. It gets the session on its standard input, never in its arguments, and ends when that input
/// closes, so it never outlives the launcher. Without it (no program, a server or a game that does not take it) private
/// lobbies run on the server: nothing here ever gets in the way of playing.
/// </summary>
internal sealed class PlayerHost(string program, string server, string logFile, Action<string> note, TimeProvider clock) : IDisposable
{
    /// <summary>A program that ended by itself is started again after this.</summary>
    public static readonly TimeSpan Retry = TimeSpan.FromSeconds(30);

    /// <summary>How long it may take to close its lobbies once its input is closed.</summary>
    public static readonly TimeSpan StopTimeout = TimeSpan.FromSeconds(12);

    private Process? _process;
    private string? _session;
    private long? _startedAt;

    /// <summary>The session the server wants no host for (a game without private lobbies, an older server).</summary>
    private volatile string? _refused;
    private bool _missing;

    /// <summary>Called about once a second with the game session as it is now.</summary>
    public void Follow(GameSession? current)
    {
        if (current?.SessionId != _session)
        {
            Stop();
            _session = current?.SessionId;
            _startedAt = null;
        }
        if (_process is { HasExited: true })
        {
            Stop();
        }
        if (current is not { Seated: true, SessionKey: { Length: > 0 } key } || _process is not null || _refused == current.SessionId || _missing
            || (_startedAt is { } at && clock.GetElapsedTime(at) < Retry))
        {
            return;
        }
        _startedAt = clock.GetTimestamp();
        if (!File.Exists(program))
        {
            _missing = true;
            note("private lobbies run on the server (no server program beside the launcher)");
            return;
        }
        try
        {
            _process = Start(current.SessionId, key, current.Game);
        }
        catch (Exception e) when (e is Win32Exception or InvalidOperationException or IOException)
        {
            note($"this PC cannot host private lobbies: {e.Message}");
        }
    }

    /// <summary>The line the program reads first.</summary>
    internal static string StartLine(string server, string sessionId, string sessionKey, string game) =>
        JsonSerializer.Serialize(new { server, sessionId, sessionKey, game });

    private Process? Start(string sessionId, string key, string game)
    {
        var info = new ProcessStartInfo(program)
        {
            UseShellExecute = false,
            CreateNoWindow = true,
            RedirectStandardInput = true,
            RedirectStandardOutput = true,
            RedirectStandardError = true,
            WorkingDirectory = Path.GetDirectoryName(program),
        };
        info.ArgumentList.Add("private-host");
        if (Process.Start(info) is not { } p)
        {
            return null;
        }
        p.OutputDataReceived += (_, e) => Said(sessionId, e.Data);
        p.BeginOutputReadLine();
        _ = LogAsync(p.StandardError);
        p.StandardInput.WriteLine(StartLine(server, sessionId, key, game));
        p.StandardInput.Flush();
        return p;
    }

    /// <summary>One line of its output: <c>{"state":"ready|waiting|ended","reason":…}</c>.</summary>
    internal void Said(string sessionId, string? line)
    {
        if (string.IsNullOrEmpty(line))
        {
            return;
        }
        try
        {
            using var document = JsonDocument.Parse(line);
            JsonElement? said = document.RootElement;
            var reason = said.At("reason").Str();
            switch (said.At("state").Str())
            {
                case "ready":
                    note("friends can reach private lobbies on this PC");
                    break;
                case "ended" when reason != "failed":
                    _refused = sessionId;
                    note($"private lobbies run on the server ({reason})");
                    break;
                case "ended":
                    note("hosting private lobbies on this PC stopped; trying again");
                    break;
                default:
                    break;
            }
        }
        catch (JsonException)
        {
            // not a line of its own
        }
    }

    /// <summary>Its log, this run's only.</summary>
    private async Task LogAsync(StreamReader from)
    {
        try
        {
            Directory.CreateDirectory(Path.GetDirectoryName(logFile)!);
            var file = new FileStream(logFile, FileMode.Create, FileAccess.Write, FileShare.ReadWrite | FileShare.Delete);
            await using (file.ConfigureAwait(false))
            {
                await from.BaseStream.CopyToAsync(file).ConfigureAwait(false);
            }
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException or ObjectDisposedException)
        {
            try
            {
                await from.BaseStream.CopyToAsync(Stream.Null).ConfigureAwait(false); // read on: a full pipe would stop it
            }
            catch (Exception x) when (x is IOException or ObjectDisposedException)
            {
                // it ended
            }
        }
    }

    private void Stop()
    {
        var p = _process;
        _process = null;
        if (p is not null)
        {
            _ = EndAsync(p);
        }
    }

    private static async Task EndAsync(Process p)
    {
        using (p)
        {
            try
            {
                p.StandardInput.Close();
            }
            catch (IOException)
            {
                // it ended first
            }
            using var late = new CancellationTokenSource(StopTimeout);
            try
            {
                await p.WaitForExitAsync(late.Token).ConfigureAwait(false);
            }
            catch (OperationCanceledException)
            {
                try
                {
                    p.Kill(entireProcessTree: true);
                }
                catch (Exception e) when (e is InvalidOperationException or Win32Exception)
                {
                    // it ended just now
                }
            }
        }
    }

    public void Dispose() => Stop();
}
