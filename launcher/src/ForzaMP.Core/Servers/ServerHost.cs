// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-or-later; see LICENSE.
using System.ComponentModel;
using System.Diagnostics;
using System.Globalization;
using System.Runtime.InteropServices;
using System.Text;
using Microsoft.Win32.SafeHandles;

namespace ForzaMP.Core.Servers;

/// <summary>
/// "Host online" (docs/design/PLAYER_HOSTED.md §4.1; owner, 2026-12-04: no central server, players host): the launcher
/// starts the <c>forzamp-server</c> program it ships with (<c>server\forzamp-server.exe</c> beside it), reads its ready
/// line, and from then on manages it through <c>/admin/v1</c>. The server is the launcher's child, in a job object that
/// ends it when the launcher ends, however it ends (§9.6: closing the launcher stops hosting; a crash must not leave it
/// running). The always-on mode is the standalone server, started by hand or as a service. Nothing here gates playing.
/// </summary>
public static class ServerHost
{
    public const string ExecutableName = "forzamp-server.exe";

    /// <summary>The folder beside the launcher the program ships in.</summary>
    public const string ProgramFolder = "server";

    /// <summary>The hosted server's data folder, beside the launcher (portable: everything the launcher keeps is beside it).</summary>
    public const string DataFolderName = "server-data";

    /// <summary>The name of the Windows Firewall rules "Fix Firewall" adds.</summary>
    public const string FirewallRule = "ForzaMP Server";

    /// <summary>The games the server builds game data for (SERVER.md §4.1), by server id.</summary>
    public static IReadOnlyList<string> ServedGames { get; } = ["fh2", "fh3", "fm5"];

    /// <summary>How long a first start may take before the launcher stops waiting (it builds game data from the install).</summary>
    public static readonly TimeSpan ReadyTimeout = TimeSpan.FromMinutes(10);

    /// <summary>How long a hosted server may drain after <c>POST /admin/v1/stop</c> before it is ended by force.</summary>
    public static readonly TimeSpan StopTimeout = TimeSpan.FromSeconds(12);

    /// <summary>The program shipped with the launcher in <paramref name="launcherFolder"/>.</summary>
    public static string BundledProgram(string launcherFolder) => Path.Combine(launcherFolder, ProgramFolder, ExecutableName);

    /// <summary>Why a picked file is not a program the launcher can start (any build is fine: no hash, no version, no signature), or null.</summary>
    public static string? ProgramProblem(string path)
    {
        if (string.IsNullOrWhiteSpace(path) || !File.Exists(path))
        {
            return Strings.T("core.srv.program_missing");
        }
        return OperatingSystem.IsWindows() && !path.EndsWith(".exe", StringComparison.OrdinalIgnoreCase) ? Strings.T("core.srv.program_not_exe") : null;
    }

    /// <summary>
    /// <c>host --data &lt;dir&gt; --game-dir &lt;id&gt;=&lt;Mount&gt; … --parent &lt;pid&gt;</c> (SERVER.md §5; one <c>--game-dir</c> per
    /// game the install has, by its server id). <paramref name="name"/> only for a first start (a flag wins over server.toml,
    /// so passing it every time would undo the host's own rename).
    /// </summary>
    public static IReadOnlyList<string> HostArguments(string dataFolder, IEnumerable<(string Game, string Folder)> games, string? name, int parent = 0)
    {
        ArgumentNullException.ThrowIfNull(dataFolder);
        ArgumentNullException.ThrowIfNull(games);
        var args = new List<string> { "host", "--data", dataFolder };
        foreach (var (game, folder) in games.DistinctBy(g => g.Game, StringComparer.OrdinalIgnoreCase))
        {
            args.Add("--game-dir");
            args.Add($"{game}={folder}");
        }
        if (name is { Length: > 0 })
        {
            args.Add("--name");
            args.Add(name);
        }
        if (parent > 0)
        {
            args.Add("--parent");
            args.Add(parent.ToString(CultureInfo.InvariantCulture));
        }
        return args;
    }

    /// <summary>A Windows command line for <paramref name="exe"/> and <paramref name="args"/> (CommandLineToArgvW's rules).</summary>
    public static string CommandLine(string exe, IEnumerable<string> args)
    {
        ArgumentNullException.ThrowIfNull(exe);
        ArgumentNullException.ThrowIfNull(args);
        var b = new StringBuilder();
        Quote(b, exe);
        foreach (var a in args)
        {
            b.Append(' ');
            Quote(b, a);
        }
        return b.ToString();
    }

    private static void Quote(StringBuilder b, string arg)
    {
        if (arg.Length > 0 && arg.IndexOfAny([' ', '\t', '"']) < 0)
        {
            b.Append(arg);
            return;
        }
        b.Append('"');
        var slashes = 0;
        foreach (var c in arg)
        {
            if (c == '\\')
            {
                slashes++;
                continue;
            }
            b.Append('\\', c == '"' ? (slashes * 2) + 1 : slashes);
            slashes = 0;
            b.Append(c);
        }
        b.Append('\\', slashes * 2).Append('"');
    }

    /// <summary>The server's exit code (§13 A5), in words for the host.</summary>
    public static string ExitMessage(int code, string? lastLine)
    {
        var text = code switch
        {
            0 => Strings.T("core.srv.exit_0"),
            2 => Strings.T("core.srv.exit_2"),
            3 => Strings.T("core.srv.exit_3"),
            4 => Strings.T("core.srv.exit_4"),
            5 => Strings.T("core.srv.exit_5"),
            70 => Strings.T("core.srv.exit_70"),
            _ => Strings.F("core.srv.exit_other", ("code", code.ToString(CultureInfo.InvariantCulture))),
        };
        return lastLine is { Length: > 0 } ? text + "\n" + lastLine : text;
    }

    /// <summary>
    /// The one elevated command of "Fix Firewall": drops the rules this button added before (so pressing it twice leaves one
    /// pair), then allows <paramref name="exe"/> in on TCP and UDP for private and public networks. One UAC prompt.
    /// </summary>
    public static (string File, string Arguments) FirewallCommand(string exe)
    {
        ArgumentNullException.ThrowIfNull(exe);
        if (exe.Contains('"', StringComparison.Ordinal))
        {
            throw new ArgumentException("a path cannot hold a quote", nameof(exe));
        }
        var rule = $"name=\"{FirewallRule}\"";
        var program = $"program=\"{exe}\"";
        var add = $"netsh advfirewall firewall add rule {rule} dir=in action=allow {program} profile=private,public enable=yes";
        var command = $"netsh advfirewall firewall delete rule {rule} {program} >nul 2>&1 & {add} protocol=TCP && {add} protocol=UDP";
        return ("cmd.exe", $"/d /s /c \"{command}\"");
    }

    /// <summary>Runs <see cref="FirewallCommand"/> elevated (the player's own press of "Fix Firewall": never by itself). Answers what happened.</summary>
    internal static async Task<string> FixFirewallAsync(string exe, Action<string> note)
    {
        if (Platform.WineHost.Detected)
        {
            return Strings.T("core.srv.firewall_wine");
        }
        var (file, arguments) = FirewallCommand(exe);
        note($"server: firewall rules for {exe} (elevated)");
        try
        {
            using var p = Process.Start(new ProcessStartInfo(file, arguments) { UseShellExecute = true, Verb = "runas", WindowStyle = ProcessWindowStyle.Hidden });
            if (p is null)
            {
                return Strings.T("core.srv.firewall_failed");
            }
            await p.WaitForExitAsync().ConfigureAwait(false);
            note($"server: firewall rules: exit {p.ExitCode}");
            return p.ExitCode == 0 ? Strings.T("core.srv.firewall_done") : Strings.F("core.srv.firewall_code", ("code", p.ExitCode.ToString(CultureInfo.InvariantCulture)));
        }
        catch (Win32Exception e) when (e.NativeErrorCode == 1223)
        {
            return Strings.T("core.srv.firewall_cancelled"); // the player said no to the UAC prompt
        }
        catch (Exception e) when (e is Win32Exception or InvalidOperationException)
        {
            note($"server: firewall rules failed: {e.Message}");
            return Strings.T("core.srv.firewall_failed");
        }
    }

    // ---- the start, as the launcher's child ----------------------------------------------------

    /// <summary>
    /// Starts <paramref name="exe"/> without a console, inside the launcher's kill-on-close job (<see cref="HostJob"/>), with
    /// stdout and stderr in <paramref name="outputFile"/> and nothing on stdin, then waits for its ready line. Answers the
    /// ready line and the process (null when it failed); the caller keeps the process to know when it ends.
    /// </summary>
    internal static async Task<(AdminResult<ReadyLine> Ready, HostedProcess? Process)> StartAsync(string exe, IReadOnlyList<string> args, string dataFolder, string outputFile,
        TimeSpan timeout, Action<string> note, CancellationToken cancel)
    {
        var commandLine = CommandLine(exe, args);
        note($"server: start {commandLine}");
        HostedProcess process;
        try
        {
            Directory.CreateDirectory(Path.GetDirectoryName(outputFile)!);
            Directory.CreateDirectory(dataFolder);
            process = HostJob.Start(exe, commandLine, Path.GetDirectoryName(exe)!, outputFile);
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException or Win32Exception or ArgumentException)
        {
            note($"server: could not start: {e.Message}");
            return (AdminResult<ReadyLine>.Fail(AdminErrorKind.Local, Strings.F("core.srv.start_failed", ("why", e.Message))), null);
        }
        var deadline = DateTime.UtcNow + timeout;
        long offset = 0;
        var pending = "";
        string? lastLine = null;
        try
        {
            while (true)
            {
                cancel.ThrowIfCancellationRequested();
                (offset, pending, var lines) = ReadNew(outputFile, offset, pending);
                foreach (var line in lines)
                {
                    if (ReadyLine.Parse(line) is { } ready)
                    {
                        note($"server: ready (pid {ready.Pid}, http {ready.HttpPort}, udp {ready.UdpPort}, version {ready.Version}, protocol {ready.Protocol})");
                        return (AdminResult<ReadyLine>.Success(ready with { Pid = ready.Pid > 0 ? ready.Pid : process.Id }), process);
                    }
                    if (line.Trim().Length > 0)
                    {
                        lastLine = line.Trim();
                    }
                }
                // run.json with our pid is as good as the line (a build that prints its ready line late, or elsewhere)
                if (LocalServers.Read(dataFolder) is { Running: true } facts && facts.Pid == process.Id)
                {
                    note($"server: running (run.json, pid {facts.Pid})");
                    return (AdminResult<ReadyLine>.Success(new ReadyLine(facts.Pid, facts.HttpPort, facts.UdpPort, dataFolder, facts.Version, 0)), process);
                }
                if (process.HasExited)
                {
                    (_, _, var rest) = ReadNew(outputFile, offset, pending + "\n");
                    lastLine = rest.LastOrDefault(l => l.Trim().Length > 0)?.Trim() ?? lastLine;
                    var code = process.ExitCode;
                    note($"server: exited before it was ready, code {code}: {lastLine}");
                    process.Dispose();
                    return (AdminResult<ReadyLine>.Fail(new AdminError(AdminErrorKind.Local, ExitMessage(code, lastLine), code.ToString(CultureInfo.InvariantCulture))), null);
                }
                if (DateTime.UtcNow > deadline)
                {
                    // still building game data, or stuck: the launcher does not leave a server it cannot see running
                    note("server: no ready line in time; ended");
                    process.Kill();
                    process.Dispose();
                    return (AdminResult<ReadyLine>.Fail(AdminErrorKind.Local, Strings.F("core.srv.start_slow", ("file", outputFile))), null);
                }
                await Task.Delay(250, cancel).ConfigureAwait(false);
            }
        }
        catch (OperationCanceledException)
        {
            process.Kill(); // the launcher is closing while it starts
            process.Dispose();
            throw;
        }
    }

    /// <summary>The whole lines written to <paramref name="file"/> since <paramref name="offset"/>.</summary>
    private static (long Offset, string Pending, IReadOnlyList<string> Lines) ReadNew(string file, long offset, string pending)
    {
        try
        {
            using var s = new FileStream(file, FileMode.Open, FileAccess.Read, FileShare.ReadWrite | FileShare.Delete);
            if (s.Length <= offset)
            {
                return (offset, pending, pending.EndsWith('\n') ? [pending] : []);
            }
            s.Seek(offset, SeekOrigin.Begin);
            var buffer = new byte[Math.Min(s.Length - offset, 1 << 20)];
            var read = s.Read(buffer, 0, buffer.Length);
            var text = pending + Encoding.UTF8.GetString(buffer, 0, read);
            var cut = text.LastIndexOf('\n');
            var whole = cut < 0 ? "" : text[..cut];
            return (offset + read, cut < 0 ? text : text[(cut + 1)..], whole.Length == 0 && cut < 0 ? [] : whole.Split('\n').Select(l => l.TrimEnd('\r')).ToList());
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException)
        {
            return (offset, pending, []);
        }
    }

    /// <summary>
    /// The launcher's one job object for the servers it hosts: <c>JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE</c>, and its handle is
    /// never closed while the launcher runs. When the launcher's process ends (closed, killed, crashed) Windows closes the
    /// handle and ends every process in the job: the server, and the engine it started (its own job is nested in this one).
    /// </summary>
    internal static class HostJob
    {
        private const int CreateSuspended = 0x00000004;
        private const int DetachedProcess = 0x00000008;
        private const int CreateNewProcessGroup = 0x00000200;
        private const int CreateUnicodeEnvironment = 0x00000400;
        private const int StartfUseStdHandles = 0x00000100;
        private const int HandleFlagInherit = 0x1;
        private const int JobObjectExtendedLimitInformation = 9;
        private const uint JobObjectLimitKillOnJobClose = 0x00002000;

        private static readonly Lock Gate = new();
        private static SafeFileHandle? _job;

        /// <summary>The job, made once (kept open for the launcher's whole life on purpose).</summary>
        private static SafeFileHandle Job()
        {
            lock (Gate)
            {
                if (_job is { IsInvalid: false } job)
                {
                    return job;
                }
                var made = CreateJobObjectW(0, null);
                if (made.IsInvalid)
                {
                    throw new Win32Exception(Marshal.GetLastPInvokeError());
                }
                var info = new ExtendedLimitInformation { Basic = new BasicLimitInformation { LimitFlags = JobObjectLimitKillOnJobClose } };
                if (!SetInformationJobObject(made, JobObjectExtendedLimitInformation, ref info, Marshal.SizeOf<ExtendedLimitInformation>()))
                {
                    var error = Marshal.GetLastPInvokeError();
                    made.Dispose();
                    throw new Win32Exception(error);
                }
                return _job = made;
            }
        }

        /// <summary>Starts the program suspended, puts it in the job, then lets it run: it is never outside the job, not even for its first instruction.</summary>
        public static unsafe HostedProcess Start(string exe, string commandLine, string folder, string outputFile)
        {
            var job = Job();
            using var output = File.OpenHandle(outputFile, FileMode.Create, FileAccess.Write, FileShare.ReadWrite | FileShare.Delete);
            using var input = File.OpenHandle(@"\\.\NUL", FileMode.Open, FileAccess.Read, FileShare.ReadWrite);
            Inherit(output);
            Inherit(input);
            var line = (commandLine + "\0").ToCharArray();
            var si = new StartupInfo
            {
                Cb = sizeof(StartupInfo),
                Flags = StartfUseStdHandles,
                StdInput = input.DangerousGetHandle(),
                StdOutput = output.DangerousGetHandle(),
                StdError = output.DangerousGetHandle(),
            };
            ProcessInformation pi;
            bool ok;
            fixed (char* cmd = line)
            {
                ok = CreateProcessW(exe, cmd, 0, 0, true, CreateSuspended | DetachedProcess | CreateNewProcessGroup | CreateUnicodeEnvironment, 0, folder, ref si, out pi);
            }
            if (!ok)
            {
                throw new Win32Exception(Marshal.GetLastPInvokeError());
            }
            var process = new SafeProcessHandle(pi.Process, ownsHandle: true);
            try
            {
                if (!AssignProcessToJobObject(job, process))
                {
                    var error = Marshal.GetLastPInvokeError();
                    _ = TerminateProcess(process, 1);
                    throw new Win32Exception(error);
                }
                if (ResumeThread(pi.Thread) == uint.MaxValue)
                {
                    var error = Marshal.GetLastPInvokeError();
                    _ = TerminateProcess(process, 1);
                    throw new Win32Exception(error);
                }
            }
            catch
            {
                process.Dispose();
                throw;
            }
            finally
            {
                CloseHandle(pi.Thread);
            }
            return new HostedProcess(process, pi.ProcessId);
        }

        private static void Inherit(SafeFileHandle handle)
        {
            if (!SetHandleInformation(handle, HandleFlagInherit, HandleFlagInherit))
            {
                throw new Win32Exception(Marshal.GetLastPInvokeError());
            }
        }

        [StructLayout(LayoutKind.Sequential)]
        private struct StartupInfo
        {
            public int Cb;
            public nint Reserved;
            public nint Desktop;
            public nint Title;
            public int X;
            public int Y;
            public int XSize;
            public int YSize;
            public int XCountChars;
            public int YCountChars;
            public int FillAttribute;
            public int Flags;
            public short ShowWindow;
            public short Reserved2Size;
            public nint Reserved2;
            public nint StdInput;
            public nint StdOutput;
            public nint StdError;
        }

        [StructLayout(LayoutKind.Sequential)]
        private struct ProcessInformation
        {
            public nint Process;
            public nint Thread;
            public int ProcessId;
            public int ThreadId;
        }

        [StructLayout(LayoutKind.Sequential)]
        private struct BasicLimitInformation
        {
            public long PerProcessUserTimeLimit;
            public long PerJobUserTimeLimit;
            public uint LimitFlags;
            public nuint MinimumWorkingSetSize;
            public nuint MaximumWorkingSetSize;
            public uint ActiveProcessLimit;
            public nuint Affinity;
            public uint PriorityClass;
            public uint SchedulingClass;
        }

        [StructLayout(LayoutKind.Sequential)]
        private struct IoCounters
        {
            public ulong ReadOperationCount;
            public ulong WriteOperationCount;
            public ulong OtherOperationCount;
            public ulong ReadTransferCount;
            public ulong WriteTransferCount;
            public ulong OtherTransferCount;
        }

        [StructLayout(LayoutKind.Sequential)]
        private struct ExtendedLimitInformation
        {
            public BasicLimitInformation Basic;
            public IoCounters Io;
            public nuint ProcessMemoryLimit;
            public nuint JobMemoryLimit;
            public nuint PeakProcessMemoryUsed;
            public nuint PeakJobMemoryUsed;
        }

        [DllImport("kernel32.dll", SetLastError = true, CharSet = CharSet.Unicode, ExactSpelling = true)]
        [DefaultDllImportSearchPaths(DllImportSearchPath.System32)]
        [return: MarshalAs(UnmanagedType.Bool)]
        private static extern unsafe bool CreateProcessW(string application, char* commandLine, nint processAttributes, nint threadAttributes,
            [MarshalAs(UnmanagedType.Bool)] bool inheritHandles, int flags, nint environment, string currentDirectory, ref StartupInfo startup, out ProcessInformation info);

        [DllImport("kernel32.dll", SetLastError = true, CharSet = CharSet.Unicode, ExactSpelling = true)]
        [DefaultDllImportSearchPaths(DllImportSearchPath.System32)]
        private static extern SafeFileHandle CreateJobObjectW(nint attributes, string? name);

        [DllImport("kernel32.dll", SetLastError = true)]
        [DefaultDllImportSearchPaths(DllImportSearchPath.System32)]
        [return: MarshalAs(UnmanagedType.Bool)]
        private static extern bool SetInformationJobObject(SafeFileHandle job, int infoClass, ref ExtendedLimitInformation info, int length);

        [DllImport("kernel32.dll", SetLastError = true)]
        [DefaultDllImportSearchPaths(DllImportSearchPath.System32)]
        [return: MarshalAs(UnmanagedType.Bool)]
        private static extern bool AssignProcessToJobObject(SafeFileHandle job, SafeProcessHandle process);

        [DllImport("kernel32.dll", SetLastError = true)]
        [DefaultDllImportSearchPaths(DllImportSearchPath.System32)]
        private static extern uint ResumeThread(nint thread);

        [DllImport("kernel32.dll", SetLastError = true)]
        [DefaultDllImportSearchPaths(DllImportSearchPath.System32)]
        [return: MarshalAs(UnmanagedType.Bool)]
        internal static extern bool TerminateProcess(SafeProcessHandle process, int exitCode);

        [DllImport("kernel32.dll", SetLastError = true)]
        [DefaultDllImportSearchPaths(DllImportSearchPath.System32)]
        [return: MarshalAs(UnmanagedType.Bool)]
        private static extern bool SetHandleInformation(SafeHandle handle, int mask, int flags);

        [DllImport("kernel32.dll")]
        [DefaultDllImportSearchPaths(DllImportSearchPath.System32)]
        [return: MarshalAs(UnmanagedType.Bool)]
        private static extern bool CloseHandle(nint handle);

        [DllImport("kernel32.dll", SetLastError = true)]
        [DefaultDllImportSearchPaths(DllImportSearchPath.System32)]
        [return: MarshalAs(UnmanagedType.Bool)]
        internal static extern bool GetExitCodeProcess(SafeProcessHandle process, out int exitCode);
    }
}

/// <summary>A server the launcher started, by the handle CreateProcess gave (so its exit code is known however soon it ends).</summary>
internal sealed class HostedProcess(SafeProcessHandle handle, int id) : IDisposable
{
    private const int StillActive = 259;

    public int Id { get; } = id;

    public bool HasExited => handle.IsClosed || (ServerHost.HostJob.GetExitCodeProcess(handle, out var code) && code != StillActive);

    public int ExitCode => !handle.IsClosed && ServerHost.HostJob.GetExitCodeProcess(handle, out var code) ? code : -1;

    /// <summary>Ends it by force (the engine it started goes with it: its own job ends with it).</summary>
    public void Kill()
    {
        if (!HasExited)
        {
            _ = ServerHost.HostJob.TerminateProcess(handle, 1);
        }
    }

    public void Dispose() => handle.Dispose();
}
