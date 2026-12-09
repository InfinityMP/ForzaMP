"""4.0 H8 (the ForzaMP launcher's docs/HOOK.md 4.2 A4): the hook's lobby intents against a fake launcher.

Builds the test hook and tests/v4_launch_test.c (mode "intent": online, then 9 s for the intents), serves a fake
launcher local API (POST /local/v1/seat seated; GET /local/v1/lobby/intent?wait&seq as a long poll; POST
/local/v1/lobby/moved recorded) on 127.0.0.1 and writes the session file as the launcher does. No game is mapped, so the
hook answers every FH2 intent "failed" (its matchmaking module is not patched here); follow.c's game-thread side is
v4_follow_test's. Checked:
- the first ask is answered at once (wait=0), the long poll then carries the session file's token, wait=15 and the last seq
  the hook saw;
- the intent already there at the first answer (the launcher's past) is never carried out;
- one raised while the hook's first long poll would have waited (an accepted invite right after online) is carried out;
- a new move is answered once with POST /local/v1/lobby/moved {"seq":N,"ok":false,"reason":"failed"}, JSON, the token;
- an intent past its deadline answers "timeout"; action "none" answers nothing; a leave is answered once;
- a launcher without the route (404) ends the poll, logged once;
- forzamp.log never holds the session key or the launcher token.

Usage: python tests/v4_intent_test.py <zig>   (V4_INTENT_TEST_VERBOSE=1 prints the hook's log lines)"""
import datetime, http.server, json, os, pathlib, subprocess, sys, tempfile, threading, time, urllib.parse, uuid

hook = pathlib.Path(__file__).resolve().parent.parent
zig = sys.argv[1]
KEY = "cd" * 32
TOKEN = "ef" * 32
LOBBY = str(uuid.UUID("0192f0c4-0000-7000-8000-0000000000cc"))
XUID, HOST = "2535400000000001", "2535400000000099"


def rfc3339(delta):
    return (datetime.datetime.now(datetime.timezone.utc) + datetime.timedelta(seconds=delta)).strftime("%Y-%m-%dT%H:%M:%S.%fZ")


class Fake(http.server.ThreadingHTTPServer):
    daemon_threads = True

    def handle_error(self, request, client_address):
        pass

    def __init__(self):
        super().__init__(("127.0.0.1", 0), Handler)
        self.lock = threading.Condition()
        self.intent = {"seq": 3, "action": "move", "via": "join", "game": "fh2", "lobbyId": LOBBY, "activity": "freeroam",
                       "kind": "open", "hostXuid": HOST, "deadline": rfc3339(60)}  # raised before the game ran
        self.polls, self.moved, self.seat_calls, self.missing = [], [], [], False
        threading.Thread(target=self.serve_forever, daemon=True).start()

    def raise_intent(self, **intent):
        with self.lock:
            self.intent = intent
            self.lock.notify_all()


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
        s = self.server
        url = urllib.parse.urlsplit(self.path)
        if url.path != "/local/v1/lobby/intent":
            return self.answer(404, None)
        if s.missing:
            return self.answer(404, None)
        q = dict(urllib.parse.parse_qsl(url.query))
        s.polls.append((q, self.headers.get("Authorization")))
        if self.headers.get("Authorization") != "Bearer " + TOKEN:
            return self.answer(401, {"state": "unauthorized"})
        with s.lock:
            if str(s.intent["seq"]) == q.get("seq"):
                s.lock.wait(timeout=min(float(q.get("wait", "0")), 2.0))
            return self.answer(200, s.intent)

    def do_POST(self):
        s = self.server
        body = self.rfile.read(int(self.headers.get("Content-Length") or 0))
        if self.path == "/local/v1/seat":
            s.seat_calls.append(time.time())
            seat = {"lobbyId": LOBBY, "game": "fh2", "kind": "open", "activity": "freeroam", "state": "seated",
                    "grantId": str(uuid.uuid4()), "udpKey": "AQID" * 10 + "AQI=", "udpEndpoint": "127.0.0.1:8140",
                    "hostXuid": HOST, "expiresAt": None}
            return self.answer(200, {"state": "seated", "name": "DevRider1", "game": "fh2", "sessionKey": KEY,
                                     "gameBase": "http://127.0.0.1:9", "udpEndpoint": "127.0.0.1:8140", "xuid": XUID,
                                     "profileId": "synthetic-profile", "serverTime": rfc3339(0), "lobbySeat": seat})
        if self.path == "/local/v1/lobby/moved":
            s.moved.append((json.loads(body or b"null"), self.headers.get("Authorization"), self.headers.get("Content-Type"),
                            time.time()))
            return self.answer(204, None)
        self.answer(404, None)


def main():
    problems = []
    with tempfile.TemporaryDirectory() as tmp:
        tmp = pathlib.Path(tmp)
        dll = tmp / "forzamp-v4.dll"
        subprocess.run([sys.executable, str(hook / "tests" / "test_build.py"), zig, "--build-dir", str(tmp / "obj"),
                        "--output", str(dll)], check=True, stdout=subprocess.DEVNULL)
        exe = tmp / "v4_launch_test.exe"
        subprocess.run([zig, "cc", "-target", "x86_64-windows-gnu", "-municode", "-O1", "-Wall", "-Wextra", "-Werror",
                        str(hook / "tests" / "v4_launch_test.c"), "-o", str(exe)], check=True)

        def child(name, api):
            work = tmp / name
            (work / "data" / "forzamp").mkdir(parents=True)
            (work / "data" / "forzamp" / "forzamp.toml").write_text(
                f'server = "http://127.0.0.1:9"\nname = "DevRider1"\nlauncher = "127.0.0.1:{api.server_address[1]}"\n'
                f'launcher_token = "{TOKEN}"\ngame = "fh2"\n', newline="\r\n")
            env = {k: v for k, v in os.environ.items() if not k.startswith(("FI_LAUNCH", "FI_DEV_", "FI_OFFLINE"))}
            proc = subprocess.Popen([str(exe), str(dll), str(work), "intent"], env=env, stdout=subprocess.PIPE,
                                    stderr=subprocess.PIPE, text=True)
            return proc, work

        def log_of(work):
            p = work / "forzamp.log"
            return p.read_text(errors="replace") if p.exists() else ""

        def until(what, timeout=6.0):
            end = time.time() + timeout
            while time.time() < end:
                if what():
                    return True
                time.sleep(0.05)
            return False

        # 1. the intents' flow
        api = Fake()
        proc, work = child("flow", api)
        try:
            if not until(lambda: len(api.polls) >= 1):
                problems.append("flow: the hook never polled GET /local/v1/lobby/intent")
            else:
                q, auth = api.polls[0]
                if auth != "Bearer " + TOKEN or q.get("wait") != "0" or q.get("seq") != "0":
                    problems.append(f"flow: first ask {q!r} {auth!r}, want wait=0 seq=0 with the token")
            until(lambda: any(p[0].get("seq") == "3" for p in api.polls))
            time.sleep(0.3)
            if api.moved:
                problems.append(f"flow: the launcher's past intent (seq 3) was carried out: {api.moved!r}")
            raised = time.time()
            api.raise_intent(seq=4, action="move", via="invite", game="fh2", lobbyId=LOBBY, activity="freeroam", kind="private",
                             hostXuid=HOST, deadline=rfc3339(60))
            if not until(lambda: len(api.moved) >= 1):
                problems.append("flow: the move (seq 4) was never answered")
            else:
                body, auth, ctype, at = api.moved[0]
                if body != {"seq": 4, "ok": False, "reason": "failed"}:
                    problems.append(f"flow: moved {body!r}, want seq 4, ok false, failed (no module patched)")
                if auth != "Bearer " + TOKEN or ctype != "application/json":
                    problems.append(f"flow: moved sent with {auth!r} {ctype!r}")
                print(f"  moved: {json.dumps(body)} {at - raised:.2f} s after the intent")
            api.raise_intent(seq=5, action="leave", via="leave", game="fh2", deadline=rfc3339(-5))
            if not until(lambda: len(api.moved) >= 2) or api.moved[1][0] != {"seq": 5, "ok": False, "reason": "timeout"}:
                problems.append(f"flow: an intent past its deadline: {api.moved[1:2]!r}, want timeout")
            api.raise_intent(seq=6, action="none", via=None, game=None, deadline=None)
            until(lambda: any(p[0].get("seq") == "6" for p in api.polls))
            api.raise_intent(seq=7, action="leave", via="leave", game="fh2", deadline=rfc3339(60))
            if not until(lambda: len(api.moved) >= 3) or api.moved[2][0] != {"seq": 7, "ok": False, "reason": "failed"}:
                problems.append(f"flow: the leave (seq 7): {api.moved[2:3]!r}")
            if any(m[0]["seq"] == 6 for m in api.moved):
                problems.append("flow: action none was answered")
            # another game's intents (FM5's, CR-S174) while this hook runs FH2's row: never this game's move, with or without a
            # gameSession; tests/fm5_intent_test.py has FM5's own (its GameSessionReady)
            api.raise_intent(seq=8, action="move", via="invite", game="fm5", lobbyId=LOBBY, activity=None, kind="private",
                             hostXuid=HOST, deadline=rfc3339(60))
            if not until(lambda: len(api.moved) >= 4) or api.moved[3][0] != {"seq": 8, "ok": False, "reason": "manual"}:
                problems.append(f"flow: an FM5 move without gameSession: {api.moved[3:4]!r}, want manual")
            api.raise_intent(seq=9, action="move", via="invite", game="fm5", lobbyId=LOBBY, activity=None, kind="private",
                             hostXuid=HOST, deadline=rfc3339(60),
                             gameSession={"scid": "a72e0e3d-0000-4000-8000-000000000001", "templateName": "defaultTemplate_qos",
                                          "name": "0192F0C4-0000-7000-8000-0000000000EE"})
            if not until(lambda: len(api.moved) >= 5) or api.moved[4][0] != {"seq": 9, "ok": False, "reason": "manual"}:
                problems.append(f"flow: an FM5 move with gameSession: {api.moved[4:5]!r}, want manual (not the running game)")
            api.raise_intent(seq=10, action="leave", via="leave", game="fm5", deadline=rfc3339(60))
            if not until(lambda: len(api.moved) >= 6) or api.moved[5][0] != {"seq": 10, "ok": False, "reason": "manual"}:
                problems.append(f"flow: an FM5 leave: {api.moved[5:6]!r}, want manual")
            time.sleep(0.5)
            if len(api.moved) != 6:
                problems.append(f"flow: {len(api.moved)} answers, want 6 (each once)")
            if not any(p[0].get("seq") == "10" and p[0].get("wait") == "15" for p in api.polls):
                problems.append("flow: the poll did not carry on with the last seq")
        finally:
            out, err = proc.communicate(timeout=60)
        log = log_of(work)
        for line in ("4.0: the launcher's lobby intents are followed", "4.0: lobby intent answered: failed", "FOLLOW: 4.0: a lobby intent, but the matchmaking module is not patched here",
                     "4.0: a lobby intent came after its deadline"):
            if line not in log:
                problems.append(f"flow: log line missing: {line}")
        for secret in (KEY, TOKEN):
            if secret in log or secret in err:
                problems.append("flow: a secret reached the log")
        if os.environ.get("V4_INTENT_TEST_VERBOSE"):
            print("\n".join(l for l in log.splitlines() if "4.0" in l or "LAPI" in l))
        api.shutdown()
        print("flow".ljust(24), "ok" if not problems else "FAIL", flush=True)

        # 2. the first-ask race: no intent yet (seq 0), then a move raised as soon as the hook asked (the launcher holds a
        # long poll with that seq; a first long poll would have taken the move for the past and never answered it)
        before = len(problems)
        api = Fake()
        api.intent = {"seq": 0, "action": "none"}
        proc, work = child("first-ask", api)
        try:
            if not until(lambda: len(api.polls) >= 1):
                problems.append("first-ask: the hook never polled")
            api.raise_intent(seq=1, action="move", via="invite", game="fh2", lobbyId=LOBBY, activity="freeroam", kind="private",
                             hostXuid=HOST, deadline=rfc3339(60))
            if not until(lambda: len(api.moved) >= 1, timeout=8.0) or api.moved[0][0] != {"seq": 1, "ok": False, "reason": "failed"}:
                problems.append(f"first-ask: the move raised right after the first ask: {api.moved!r}, want it answered")
        finally:
            out, err = proc.communicate(timeout=60)
        api.shutdown()
        print("first-ask".ljust(24), "ok" if len(problems) == before else "FAIL", flush=True)

        # 3. a launcher without the routes
        before = len(problems)
        api = Fake()
        api.missing = True
        proc, work = child("no-route", api)
        out, err = proc.communicate(timeout=60)
        log = log_of(work)
        if log.count("4.0: the launcher has no lobby intents (an older launcher)") != 1:
            problems.append("no-route: the 404 did not end the poll with one line")
        if "after.live=1" not in out:
            problems.append(f"no-route: online did not stay up: {out!r}")
        api.shutdown()
        print("no-route".ljust(24), "ok" if len(problems) == before else "FAIL", flush=True)

    if problems:
        print("\n".join(problems))
        print("v4_intent_test: FAILED")
        sys.exit(1)
    print("v4_intent_test: ok")


main()
