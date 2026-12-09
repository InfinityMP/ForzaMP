"""T32: every forwarded game request ends, with a definite answer, within its bound. Builds the --test
hook and tests/net_bound_test.c for Windows and runs a raw HTTP server on 127.0.0.1 as the [hook]
Server; the last part of the original URL's path picks what it does: ok answers 200, hang accepts and
never answers, drop declares 1000 bytes, sends 10 and closes, reset closes without a reply, trickle
sends one byte every 700 ms. The program drives the hook's XHR object as the game does (timeout,
Abort and Release while in flight, 24 at once during a teardown). Then forzamp.log must have one
bounded "no answer" line per failed forward (no URL), and none for an aborted one.
Usage: python tests/net_bound_test.py <zig>
On Linux, FH2_RUN is the command that runs the Windows test program (its words, then the .exe),
e.g. a Proton wine: FH2_RUN="/path/to/Proton/files/bin/wine"."""
import os, pathlib, re, shlex, socket, subprocess, sys, tempfile, threading, time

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
            stop.wait(120)
            return
        if what == "reset":
            connection.close()
            return
        if what == "drop":
            connection.sendall(b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 1000\r\n\r\n"
                               b'{"members"')
            time.sleep(0.2)
            connection.close()
            return
        if what == "trickle":
            connection.sendall(b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 50\r\n\r\n")
            for _ in range(50):
                if stop.wait(0.7):
                    return
                connection.sendall(b" ")
            connection.close()
            return
        body = b'{"members":{"0":{}}}'
        connection.sendall(b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: " +
                           str(len(body)).encode() + b"\r\nConnection: close\r\n\r\n" + body)
        connection.close()
    except OSError:
        pass


listener = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
listener.bind(("127.0.0.1", 0))
listener.listen(64)


def accept():
    while not stop.is_set():
        try:
            connection, _ = listener.accept()
        except OSError:
            return
        threading.Thread(target=serve, args=(connection,), daemon=True).start()


threading.Thread(target=accept, daemon=True).start()
with tempfile.TemporaryDirectory() as tmp:
    tmp = pathlib.Path(tmp)
    dll = tmp / "forzamp-test.dll"
    subprocess.run([sys.executable, str(hook / "tests" / "test_build.py"), zig, "--build-dir", str(tmp / "obj"),
                    "--output", str(dll)], check=True, stdout=subprocess.DEVNULL)
    exe = tmp / "net_bound_test.exe"
    subprocess.run([zig, "cc", "-target", "x86_64-windows-gnu", "-O1", "-Wall", "-Wextra", "-Werror",
                    str(hook / "tests" / "net_bound_test.c"), "-o", str(exe)], check=True)
    run = shlex.split(os.environ.get("FH2_RUN", ""))
    done = subprocess.run(run + [str(exe), str(dll), f"http://127.0.0.1:{listener.getsockname()[1]}"],
                          capture_output=True, cwd=tmp, timeout=240)
    stop.set()
    listener.close()
    out = done.stdout.decode(errors="replace").replace("\r\n", "\n")
    print(out, end="")
    log = (tmp / "forzamp.log").read_text(errors="replace") if (tmp / "forzamp.log").exists() else ""
    lines = [l for l in log.splitlines() if " no answer (" in l]
    failures = 0 if done.returncode == 0 and "net_bound_test: all passed" in out else 1
    print("the log")
    checks = [
        (any("no answer (timeout, Win32 12002)" in l and "0x800C0005" in l for l in lines),
         "a hung upstream: a timeout line (Win32 12002), the game's error 0x800C0005"),
        (any("no answer (connection reset" in l or "no answer (transport error" in l for l in lines),
         "a dropped connection: its line"),
        (any("0x80072EE2" in l for l in lines), "a trickle past the bound: a timeout line"),
        (all("xboxlive" not in l and "sessions" not in l for l in lines), "no URL in a line"),
        (len(lines) <= 32 + 8, f"bounded: {len(lines)} line(s)"),
    ]
    for ok, what in checks:
        print(f"  {what:<82} {'ok' if ok else 'FAIL'}")
        failures += not ok
    for l in lines[:3]:
        print("   ", l)
    if done.stderr:
        print(done.stderr.decode(errors="replace")[-600:])
    print("net_bound_test: ok" if not failures else f"net_bound_test: {failures} failure(s)")
    sys.exit(1 if failures else 0)
