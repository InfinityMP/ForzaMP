"""4.0 (the ForzaMP launcher's in-game toasts): the 4.0 hook loads <Azimuth>\\data\\forzamp\\forzamp-overlay.dll itself.

Builds the test hook, tests/v4_launch_test.c's child and tests/v4_overlay_load_fake.c (a stand-in overlay that writes the
host it was handed). A fake launcher local API refuses the seat (409: offline; the overlay is loaded online or not). Checked:
- with the DLL there: fi_overlay_start gets ABI 2, size 72 (FiOverlayHostV4, its lapi_send set), flags FI_OVERLAY_V4 (4), an empty UI pipe, the
  port 0 and an empty token (the overlay asks the hook in-process); its log line reaches forzamp.log; the hook says the overlay started;
- no DLL: the hook says there are no toasts in the game, and plays on;
- a DLL that refuses (a 3.x overlay answers FI_OVERLAY_E_PIPE, -4): the hook says so and plays on;
- the launcher's token is never in forzamp.log;
- the game's Invite friends (freeroam.c's slot 9, fi_launch_invite_friends): with the overlay that opens its Invite column
  (fi_overlay_v4_open(1, NULL, NULL) answers 1) it completes here (1); an overlay that cannot open it now (0) or no overlay: the
  call goes to Azimuth as before (0); each said in forzamp.log.

Usage: python tests/v4_overlay_load_test.py <zig>"""
import http.server, json, os, pathlib, subprocess, sys, tempfile, threading, time

hook = pathlib.Path(__file__).resolve().parent.parent
zig = sys.argv[1]
TOKEN = "9a" * 32


class Handler(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, *args):
        pass

    def do_POST(self):
        self.rfile.read(int(self.headers.get("Content-Length") or 0))
        time.sleep(0.5)  # the seat's answer takes a moment, as the launcher's own call to its server does
        data = json.dumps({"state": "refused", "message": "Online is off in the launcher"}).encode()
        self.send_response(409)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)


class Api(http.server.ThreadingHTTPServer):
    daemon_threads = True

    def handle_error(self, request, client_address):
        pass  # the child exits with its connection open


def main():
    problems = []
    api = Api(("127.0.0.1", 0), Handler)
    threading.Thread(target=api.serve_forever, daemon=True).start()
    with tempfile.TemporaryDirectory() as tmp:
        tmp = pathlib.Path(tmp)
        dll = tmp / "forzamp-v4.dll"
        subprocess.run([sys.executable, str(hook / "tests" / "test_build.py"), zig, "--build-dir", str(tmp / "obj"), "--output", str(dll)],
                       check=True, stdout=subprocess.DEVNULL)
        exe = tmp / "v4_launch_test.exe"
        subprocess.run([zig, "cc", "-target", "x86_64-windows-gnu", "-municode", "-O1", "-Wall", "-Wextra", "-Werror",
                        str(hook / "tests" / "v4_launch_test.c"), "-o", str(exe)], check=True)
        fake = tmp / "fake-overlay.dll"
        subprocess.run([zig, "cc", "-target", "x86_64-windows-gnu", "-shared", "-O1", "-Wall", "-Wextra", "-Werror",
                        str(hook / "tests" / "v4_overlay_load_fake.c"), "-o", str(fake)], check=True)

        def child(name, overlay=True, result=None, mode="plain", open_answer=None):
            work = tmp / name
            (work / "data" / "forzamp").mkdir(parents=True)
            (work / "data" / "forzamp" / "forzamp.toml").write_text(
                f'server = "http://127.0.0.1:9"\nname = "DevRider1"\nlauncher = "127.0.0.1:{api.server_address[1]}"\n'
                f'launcher_token = "{TOKEN}"\ngame = "fh2"\n', newline="\r\n")
            if overlay:
                (work / "data" / "forzamp" / "forzamp-overlay.dll").write_bytes(fake.read_bytes())
            env = {k: v for k, v in os.environ.items() if not k.startswith(("FI_LAUNCH", "FI_DEV_", "FI_OFFLINE", "FAKE_OVERLAY"))}
            if result is not None:
                env["FAKE_OVERLAY_RESULT"] = str(result)
            if open_answer is not None:
                env["FAKE_OVERLAY_OPEN"] = str(open_answer)
            run = subprocess.run([str(exe), str(dll), str(work), mode], env=env, capture_output=True, text=True, timeout=120)
            child.output = run.stdout
            record = work / "data" / "forzamp" / "overlay-host.txt"
            host = dict(l.split("=", 1) for l in record.read_text().splitlines()) if record.exists() else {}
            log = (work / "forzamp.log").read_text(errors="replace") if (work / "forzamp.log").exists() else ""
            if TOKEN in log:
                problems.append(f"{name}: the launcher's token reached forzamp.log")
            return host, log

        host, log = child("loaded")
        want = {"abi": "2", "size": "72", "send": "1", "flags": "4", "pipe_len": "0", "port": "0", "token": "", "log": "1"}
        for key, value in want.items():
            if host.get(key) != value:
                problems.append(f"loaded: {key} = {host.get(key)!r}, want {value!r}")
        for line in ("OVERLAY: fake overlay: started by the hook", "4.0: overlay started: the hook's own lobby, invites and toasts are drawn in the game (in-process)."):
            if line not in log:
                problems.append(f"loaded: log line missing: {line}")
        print("loaded".ljust(16), "ok" if not problems else "FAIL", flush=True)

        before = len(problems)
        host, log = child("absent", overlay=False)
        if "4.0: no overlay (data\\forzamp\\forzamp-overlay.dll): no toasts in the game." not in log or host:
            problems.append("absent: no 'no overlay' line, or something was loaded")
        if "4.0 REFUSED: the launcher refused the seat" not in log:
            problems.append("absent: the start went on differently (the seat's refusal is not logged)")
        print("absent".ljust(16), "ok" if len(problems) == before else "FAIL", flush=True)

        before = len(problems)
        host, log = child("refused", result=-4)
        if "4.0: fi_overlay_start refused (" not in log or "not the 4.0 overlay?" not in log:
            problems.append("refused: the refusal is not logged")
        print("refused".ljust(16), "ok" if len(problems) == before else "FAIL", flush=True)

        # the game's Invite friends: the overlay's Invite column (completed here), else Azimuth as before
        for name, overlay, answer, want, line in (
                ("invite", True, None, 1, "4.0: INVITE FRIENDS: completed here; the in-game overlay opens its Invite column."),
                ("invite-not-now", True, 0, 0, "4.0: INVITE FRIENDS: the in-game overlay cannot open its Invite column now: the game's call goes to Azimuth as before."),
                ("invite-absent", False, None, 0, "4.0: INVITE FRIENDS: no in-game overlay with an Invite column: the game's call goes to Azimuth as before.")):
            before = len(problems)
            host, log = child(name, overlay=overlay, mode="invite", open_answer=answer)
            if f"invite={want}" not in child.output:
                problems.append(f"{name}: fi_launch_invite_friends did not answer {want} ({child.output.strip().splitlines()[-1:]})")
            if line not in log:
                problems.append(f"{name}: log line missing: {line}")
            opened = tmp / name / "data" / "forzamp" / "overlay-open.txt"
            if overlay and (not opened.exists() or opened.read_text().strip() != "kind=1 xuid=(null) gamertag=(null)"):
                problems.append(f"{name}: the overlay was not asked for its Invite column (kind 1, no player)")
            print(name.ljust(16), "ok" if len(problems) == before else "FAIL", flush=True)
    api.shutdown()
    for p in problems:
        print("FAIL", p)
    print("v4_overlay_load_test:", "FAIL" if problems else "ok")
    return 1 if problems else 0


sys.exit(main())
