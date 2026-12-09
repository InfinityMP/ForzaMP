"""4.0 A3 (the ForzaMP launcher's docs/HOOK.md 4.2 A3): POST /local/v1/game/state.

1. Builds tests/v4_state_test.c and runs it: src/forzamp/game_state.h, pure (the mode table, FH2 and FM5; the JSON body; the
   send schedule with an injected clock).
2. Builds the test hook and tests/v4_launch_test.c (mode "state": online, 21 s, then the gameBase's 401 SESSION_NOT_FOUND
   ends online) and serves a fake launcher local API per case (POST /local/v1/seat seated, the lobby intents absent, POST
   /local/v1/game/state answered 204, 404 or 401) and a fake gameBase on 127.0.0.1. No game is mapped. Checked:
   - the first report goes out once online, with the session file's token and Content-Type: application/json, and its body is
     exactly the no-game state (fh2, not loaded, screen -1, no mode);
   - 204: one report per ~10 s while nothing changes (3 in 21 s); 404: one report only (held 60 s), one log line;
     401: the 10 s cadence, one log line; never two reports within 500 ms;
   - once online ends no report follows, and the thread says so once;
   - forzamp.log never holds the session key or the launcher token.
Usage: python tests/v4_state_test.py <zig>   (V4_STATE_TEST_VERBOSE=1 prints the hook's 4.0 lines)
On Linux, FH2_RUN is the command that runs the Windows test programs (its words, then the .exe)."""
import datetime, http.server, json, os, pathlib, shlex, subprocess, sys, tempfile, threading, time, uuid

hook = pathlib.Path(__file__).resolve().parent.parent
zig = sys.argv[1]
run = shlex.split(os.environ.get("FH2_RUN", ""))
KEY = "cd" * 32
TOKEN = "ef" * 32
LOBBY = str(uuid.UUID("0192f0c4-0000-7000-8000-0000000000dd"))
XUID, HOST = "2535400000000001", "2535400000000099"
NO_GAME = {"game": "fh2", "loaded": False, "screen": -1, "racing": False, "activity": "", "inEvent": False,
           "canAcceptInvite": False, "lobbyKind": "", "matchmaking": False}
NO_GAME_TEXT = ('{"game":"fh2","loaded":false,"screen":-1,"racing":false,"activity":"","inEvent":false,'
                '"canAcceptInvite":false,"lobbyKind":"","matchmaking":false}')


def rfc3339(delta):
    return (datetime.datetime.now(datetime.timezone.utc) + datetime.timedelta(seconds=delta)).strftime("%Y-%m-%dT%H:%M:%S.%fZ")


class Fake(http.server.ThreadingHTTPServer):
    daemon_threads = True

    def handle_error(self, request, client_address):
        pass

    def __init__(self, state_status):
        super().__init__(("127.0.0.1", 0), Handler)
        self.state_status = state_status
        self.reports, self.seated_at = [], None
        threading.Thread(target=self.serve_forever, daemon=True).start()


class Handler(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, *args):
        pass

    def answer(self, status, body):
        data = json.dumps(body).encode() if body is not None else b""
        self.send_response(status)
        if body is not None:
            self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def do_GET(self):
        if self.path.endswith("/gone"):  # the gameBase: the session ended on the server
            return self.answer(401, {"error": {"code": "SESSION_NOT_FOUND", "message": "gone"}})
        self.answer(404, None)  # no lobby intents (that poll is v4_intent_test's)

    def do_POST(self):
        s = self.server
        body = self.rfile.read(int(self.headers.get("Content-Length") or 0))
        if self.path == "/local/v1/seat":
            if s.seated_at is None:
                s.seated_at = time.time()
            seat = {"lobbyId": LOBBY, "game": "fh2", "kind": "open", "activity": "freeroam", "state": "seated",
                    "grantId": str(uuid.uuid4()), "udpKey": "AQID" * 10 + "AQI=", "udpEndpoint": "127.0.0.1:8140",
                    "hostXuid": HOST, "expiresAt": None}
            return self.answer(200, {"state": "seated", "name": "DevRider1", "game": "fh2", "sessionKey": KEY,
                                     "gameBase": f"http://127.0.0.1:{s.server_address[1]}", "udpEndpoint": "127.0.0.1:8140",
                                     "xuid": XUID, "profileId": "synthetic-profile", "serverTime": rfc3339(0),
                                     "lobbySeat": seat})
        if self.path == "/local/v1/game/state":
            s.reports.append((time.time(), body.decode("utf-8", "replace"), self.headers.get("Authorization"),
                              self.headers.get("Content-Type")))
            return self.answer(s.state_status, None if s.state_status == 204 else {"error": "synthetic"})
        self.answer(404, None)


def pure():
    with tempfile.TemporaryDirectory() as tmp:
        exe = pathlib.Path(tmp) / "v4_state_test.exe"
        subprocess.run([zig, "cc", "-target", "x86_64-windows-gnu", "-O1", "-Wall", "-Wextra", "-Werror",
                        "-Wno-unused-function", str(hook / "tests" / "v4_state_test.c"), "-o", str(exe)], check=True)
        return subprocess.run(run + [str(exe)]).returncode == 0


def live():
    problems = []
    with tempfile.TemporaryDirectory() as tmp:
        tmp = pathlib.Path(tmp)
        dll = tmp / "forzamp-v4.dll"
        subprocess.run([sys.executable, str(hook / "tests" / "test_build.py"), zig, "--build-dir", str(tmp / "obj"),
                        "--output", str(dll)], check=True, stdout=subprocess.DEVNULL)
        exe = tmp / "v4_launch_test.exe"
        subprocess.run([zig, "cc", "-target", "x86_64-windows-gnu", "-municode", "-O1", "-Wall", "-Wextra", "-Werror",
                        str(hook / "tests" / "v4_launch_test.c"), "-o", str(exe)], check=True)
        cases = {}
        for name, status in (("ok-204", 204), ("old-404", 404), ("refused-401", 401)):
            api = Fake(status)
            work = tmp / name
            (work / "data" / "forzamp").mkdir(parents=True)
            (work / "data" / "forzamp" / "forzamp.toml").write_text(
                f'server = "http://127.0.0.1:9"\nname = "DevRider1"\nlauncher = "127.0.0.1:{api.server_address[1]}"\n'
                f'launcher_token = "{TOKEN}"\ngame = "fh2"\n', newline="\r\n")
            env = {k: v for k, v in os.environ.items() if not k.startswith(("FI_LAUNCH", "FI_DEV_", "FI_OFFLINE"))}
            proc = subprocess.Popen(run + [str(exe), str(dll), str(work), "state"], env=env, stdout=subprocess.PIPE,
                                    stderr=subprocess.PIPE, text=True)
            cases[name] = (api, work, proc, status)
        for name, (api, work, proc, status) in cases.items():
            before = len(problems)
            try:
                out, err = proc.communicate(timeout=120)
            except subprocess.TimeoutExpired:
                proc.kill()
                out, err = proc.communicate()
                problems.append(f"{name}: the test child did not end")
            api.shutdown()
            log = (work / "forzamp.log").read_text(errors="replace") if (work / "forzamp.log").exists() else ""
            if os.environ.get("V4_STATE_TEST_VERBOSE"):
                print(f"--- {name}\n{out}" + "\n".join(l for l in log.splitlines() if "4.0" in l))
            reports = api.reports
            if "ended.status=503" not in out or "after.live=0" not in out:
                problems.append(f"{name}: online did not end at the gameBase's 401: {out!r}")
            if not reports:
                problems.append(f"{name}: no POST /local/v1/game/state")
            else:
                at, body, auth, ctype = reports[0]
                if auth != "Bearer " + TOKEN or ctype != "application/json":
                    problems.append(f"{name}: reported with {auth!r} {ctype!r}")
                if body != NO_GAME_TEXT or json.loads(body) != NO_GAME:
                    problems.append(f"{name}: body {body!r}, want {NO_GAME_TEXT!r}")
                if api.seated_at is None or at - api.seated_at > 3:
                    problems.append(f"{name}: the first report came {at - (api.seated_at or at):.1f} s after the seat")
                gaps = [b[0] - a[0] for a, b in zip(reports, reports[1:])]
                if any(g < 0.45 for g in gaps):
                    problems.append(f"{name}: two reports within 500 ms: {gaps!r}")
                want = 1 if status == 404 else 3
                if len(reports) != want:
                    problems.append(f"{name}: {len(reports)} reports in 21 s, want {want} (gaps {gaps!r})")
                if status != 404 and any(not 9.5 <= g <= 11.0 for g in gaps):
                    problems.append(f"{name}: an unchanged state was reported at gaps {gaps!r}, want ~10 s")
                print(f"  {name}: {len(reports)} reports, gaps {[round(g, 2) for g in gaps]}")
            line = {204: "4.0: the game's state is reported to the launcher",
                    404: "4.0: the launcher has no game/state route (404",
                    401: "4.0: the launcher refused the game state's token (HTTP status 401"}[status]
            if log.count(line) != 1:
                problems.append(f"{name}: log line {line!r} {log.count(line)} times, want once")
            if log.count("4.0: online ended: the game's state is no longer reported.") != 1:
                problems.append(f"{name}: the report thread did not stop once online ended")
            for secret in (KEY, TOKEN):
                if secret in log or secret in err:
                    problems.append(f"{name}: a secret reached the log")
            print(name.ljust(24), "ok" if len(problems) == before else "FAIL", flush=True)
    if problems:
        print("\n".join(problems))
    return not problems


ok = pure()
ok = live() and ok
print("v4_state_test:", "ok" if ok else "FAILED")
sys.exit(0 if ok else 1)
