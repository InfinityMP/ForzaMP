"""A start that is not Infinity Launcher's never reaches a network: builds the --test hook and tests/offline_network_test.c
for Windows, runs a listener on 127.0.0.1 and writes an Azimuth folder with every old network option on: ForzaMP.cfg
([hook] NetMode=Proxy, Server at the listener, AutoUpdate, FreeRoam) and a legacy FH2_ExtraOptions.ini (Network Mode=Proxy,
Server), both read by the real start (fi_cfg_load, account_apply). There is no standalone network mode: online only through
Infinity Launcher's data\\forzamp\\online.ini. Two starts:
- plain: no INFINITY_LAUNCHER, no online.ini;
- bad-ini: INFINITY_LAUNCHER=1 with an online.ini that does not parse (fail closed).
Checked for each: not classified online; the network mode Off, so the HTTP hook is never installed and the game gets
Azimuth's own offline answer; the proxy gate is closed (no events or free roam), and the start sets no identity of the hook's;
fi_launch_network_allowed is 0 (no world, relay, STUN, livery or UDP proof); and with the mode forced back to Proxy the
backstop holds: a forwarded game request refuses before WinHTTP opens.
The listener must see 0 requests.
Usage: python tests/offline_network_test.py <zig>
On Linux, FH2_RUN is the command that runs the Windows test program (its words, then the .exe),
e.g. a Proton wine: FH2_RUN="/path/to/Proton/files/bin/wine"."""
import http.server, os, pathlib, shlex, subprocess, sys, tempfile, threading

hook = pathlib.Path(__file__).resolve().parent.parent
zig = sys.argv[1]
seen = []


class Server(http.server.BaseHTTPRequestHandler):
    def answer(self):
        seen.append(self.path)
        self.send_response(200)
        self.send_header("Content-Length", "0")
        self.end_headers()

    do_GET = do_POST = do_PUT = do_DELETE = answer

    def log_message(self, *args):
        pass

# one per bit of Fh2TestOfflineNetwork's answer; None: a retired bit (8 AutoUpdate, 128 the GitHub fetch: no self-update;
# 64 the hook's own /forzamp/v1 call: none any more, W12)
GATES = ["classified online", "network mode not Off", "proxy gate open", None,
         "network allowed (world/relay/STUN/livery/UDP proof)", "an identity set without a profile named",
         None, None,
         "a game request forwarded (real WinHTTP)", "WinHTTP opened at all"]

server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Server)
threading.Thread(target=server.serve_forever, daemon=True).start()
failures = 0
with tempfile.TemporaryDirectory() as tmp:
    tmp = pathlib.Path(tmp)
    dll = tmp / "forzamp-test.dll"
    subprocess.run([sys.executable, str(hook / "tests" / "test_build.py"), zig, "--build-dir", str(tmp / "obj"),
                    "--output", str(dll)], check=True, stdout=subprocess.DEVNULL)
    exe = tmp / "offline_network_test.exe"
    subprocess.run([zig, "cc", "-target", "x86_64-windows-gnu", "-O1", "-Wall", "-Wextra", "-Werror",
                    str(hook / "tests" / "offline_network_test.c"), "-o", str(exe)], check=True)
    url = f"http://127.0.0.1:{server.server_address[1]}"
    run = shlex.split(os.environ.get("FH2_RUN", ""))
    base = {k: v for k, v in os.environ.items() if not k.startswith(("FI_LAUNCH", "FI_DEV_", "FI_OFFLINE", "INFINITY_"))}
    for case, launcher, ini in (("plain", False, None), ("bad-ini", True, 'server="not a url"\n')):
        # an Azimuth folder as a player might have it: every old network option on, a legacy Network Mode=Proxy
        root = tmp / case / "azimuth"
        bin = root / "data" / "bin"
        bin.mkdir(parents=True)
        (root / "ForzaMP.cfg").write_text(f"[hook]\r\nNetMode=Proxy\r\nServer={url}\r\nAutoUpdate=1\r\nFreeRoam=1\r\n",
                                          encoding="utf-16", newline="")
        (bin / "FH2_ExtraOptions.ini").write_text(f"[Network]\r\nMode=Proxy\r\nServer={url}\r\n", encoding="utf-8", newline="")
        if ini is not None:
            (root / "data" / "forzamp").mkdir(parents=True)
            (root / "data" / "forzamp" / "online.ini").write_text(ini, newline="\r\n")
        env = dict(base)
        if launcher:
            env["INFINITY_LAUNCHER"] = "1"
        done = subprocess.run(run + [str(exe), str(dll), str(root), str(bin)], capture_output=True, cwd=tmp / case, env=env)
        out = done.stdout.decode().strip()
        if done.returncode != 0 or not out.startswith("bad "):
            print(f"FAIL {case}: the test program answered", repr(out[-300:]), done.stderr[-300:])
            failures += 1
            continue
        bad = int(out.split()[1])
        for i, gate in enumerate(GATES):
            if gate is None:
                continue
            held = not bad & (1 << i)
            print(f"{case:<8} {gate:<56} {'ok' if held else 'FAIL'}")
            failures += not held
    server.shutdown()
    print(f"requests at the listener (the old [hook] Server): {len(seen)}, expected 0")
    failures += len(seen) != 0
    print("offline_network_test: ok" if not failures else f"offline_network_test: {failures} failure(s)")
    sys.exit(1 if failures else 0)