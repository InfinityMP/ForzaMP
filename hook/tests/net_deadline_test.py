"""The hook's own forward deadline: a game request whose forward never answers still gets exactly one OnError
within the deadline, whether closing the WinHTTP handle unblocks the call or not. Builds the --test hook and
tests/net_deadline_test.c for Windows and runs a raw HTTP server on 127.0.0.1 as the [hook] Server; the last part
of the original URL's path picks what it does: ok answers 200, hang accepts and never answers. Then forzamp.log
must have the deadline's "no answer" lines (no URL) and the per-request diagnostics (Send, worker, WinHTTP's send
and receive, the result), bounded.
Usage: python tests/net_deadline_test.py <zig>
On Linux, FH2_RUN is the command that runs the Windows test program (its words, then the .exe)."""
import os, pathlib, re, shlex, socket, subprocess, sys, tempfile, threading

hook = pathlib.Path(__file__).resolve().parent.parent
zig = sys.argv[1]
held = []  # the hung connections, kept open until the end
stop = threading.Event()


def serve(connection):
    try:
        connection.settimeout(30)
        data = b""
        while b"\r\n\r\n" not in data:
            chunk = connection.recv(4096)
            if not chunk:
                return
            data += chunk
        head = data.split(b"\r\n\r\n", 1)[0].decode("latin-1")
        original = re.search(r"(?im)^X-Fh2-Original-Url: *(\S+)", head)
        what = (original.group(1) if original else head.split(" ")[1]).split("?")[0].rsplit("/", 1)[-1]
        if what == "hang":
            held.append(connection)
            stop.wait(60)
            return
        body = b'{"ok":true}'
        connection.sendall(b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: " +
                           str(len(body)).encode() + b"\r\nConnection: close\r\n\r\n" + body)
        connection.close()
    except OSError:
        pass


listener = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
listener.bind(("127.0.0.1", 0))
listener.listen(16)


def accept():
    while not stop.is_set():
        try:
            connection, _ = listener.accept()
        except OSError:
            return
        threading.Thread(target=serve, args=(connection,), daemon=True).start()


threading.Thread(target=accept, daemon=True).start()
try:
    with tempfile.TemporaryDirectory() as tmp:
        tmp = pathlib.Path(tmp)
        dll = tmp / "forzamp-test.dll"
        subprocess.run([sys.executable, str(hook / "tests" / "test_build.py"), zig, "--build-dir", str(tmp / "obj"),
                        "--output", str(dll)], check=True, stdout=subprocess.DEVNULL)
        exe = tmp / "net_deadline_test.exe"
        subprocess.run([zig, "cc", "-target", "x86_64-windows-gnu", "-O1", "-Wall", "-Wextra", "-Werror",
                        str(hook / "tests" / "net_deadline_test.c"), "-o", str(exe)], check=True)
        run = shlex.split(os.environ.get("FH2_RUN", ""))
        done = subprocess.run(run + [str(exe), str(dll), f"http://127.0.0.1:{listener.getsockname()[1]}"],
                              capture_output=True, cwd=tmp, timeout=120)
        out = done.stdout.decode(errors="replace").replace("\r\n", "\n")
        print(out, end="")
        log = (tmp / "forzamp.log").read_text(errors="replace") if (tmp / "forzamp.log").exists() else ""
finally:
    stop.set()
    listener.close()
    for connection in held:
        try:
            connection.close()
        except OSError:
            pass
failures = 0 if done.returncode == 0 and "net_deadline_test: all passed" in out else 1
lines = [l for l in log.splitlines() if " no answer (" in l]
trace = [l for l in log.splitlines() if re.search(r"NETWORK: #\d+ (send|worker|http_|result|deadline)", l)]
print("the log")
checks = [
    (any("no answer (deadline, Win32 12002)" in l and "0x800C0005" in l for l in lines),
     "the deadline closed a hung forward's handle: its line (Win32 12002), the game's error 0x800C0005"),
    (any("no answer (deadline, WinHTTP still blocked after the close" in l for l in lines),
     "a forward left behind: its line"),
    (all("example.test" not in l for l in lines + trace), "no URL in a line"),
    (any(re.search(r"#\d+ send -> 0x00000000", l) for l in trace), "Send's result traced"),
    (any(re.search(r"#\d+ worker$", l) for l in trace), "the worker's start traced"),
    (any(re.search(r"#\d+ http_send done -> 0x00000000", l) for l in trace), "around WinHTTP's send"),
    (any(re.search(r"#\d+ http_receive$", l) for l in trace), "before WinHTTP's receive"),
    (any(re.search(r"#\d+ result: OnError -> 0x800C0005", l) for l in trace), "an OnError result traced"),
    (any(re.search(r"#\d+ deadline: the forward's handle is closed", l) for l in trace), "the deadline traced"),
    (len(trace) <= 64 * 8, f"bounded: {len(trace)} trace line(s)"),
]
for ok, what in checks:
    print(f"  {what:<90} {'ok' if ok else 'FAIL'}")
    failures += not ok
if done.stderr:
    print(done.stderr.decode(errors="replace")[-600:])
print("net_deadline_test: ok" if not failures else f"net_deadline_test: {failures} failure(s)")
sys.exit(1 if failures else 0)
