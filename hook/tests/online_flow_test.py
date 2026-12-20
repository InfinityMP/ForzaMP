"""Infinity Launcher's start (docs/contracts/MOD_ONLINE.md): the hook signs in, takes and keeps the seat, follows the lobby seat.

Builds the test hook and tests/online_flow_test.c, writes <work>\\data\\forzamp\\online.ini as Infinity Launcher does, sets
INFINITY_LAUNCHER=1 and serves on 127.0.0.1 a fake Identity Provider (POST /identity/v1/presence, /tokens: tokens that live
30 s) and a fake ForzaMP server (/seat/v1/presence, /sessions with heartbeat, identity, activity and end, the /lobby long poll).
No game is mapped. Cases:
- flow (identity on its own origin): presence -> token (aud = the server) -> session (X-Fi-Game fh2) -> launch.c goes online
  on the in-process seat answer (its sessionKey, its xuid); the answer carries the roster's lobbySeat; a seat the server moves
  reaches the in-process answer within 1.5 s; the token is renewed before it ends (PUT .../identity with a new token); a
  restart (new bootId) signs the presence in again and sends a fresh token at once; the game state's mode is reported
  (PUT .../activity freeroam); lobby intent answers none, moved is stale, friends/toasts/overlay answer 404 at once, a wrong
  method 405; fi_online_end deletes the session and the presence, and the seat answer is refused after;
- queued-gone (identity "": the server is the IdP): the session waits in the queue (answer queued, position 2) then is seated;
  a heartbeat answered 401 ends it for good: the answer turns refused within 2.5 s and nothing more is asked of the server;
- pin-wrong: the IdP refuses the device key: the answer is refused (409) and launch.c plays offline;
- slow-renew: the IdP's sign-in answers after 6 s and the game asks who plays at once: the identity wait of an Infinity
  start (20 s) still goes online; the renewal at ~18 s answered 403 with no code is retried in 30 s, the seat and its
  heartbeats kept, never refused;
- queued-full: still queued when the 20 s wait ends: offline, with a log line saying the server was full;
- redirect: every answer is a 307 to another loopback origin: never followed (the target gets nothing: no pin, no bearer);
- game-refused: GAME_NOT_SERVED at the create: the answer is 409 refused, as in C#, and retried, not refused for good.
In every case forzamp.log holds no key, token, pin, udpKey or server address on its ONLINE: lines, and no secret at all.
Usage: python tests/online_flow_test.py <zig>   (ONLINE_FLOW_TEST_VERBOSE=1 prints the child's output and the ONLINE: lines)"""
import base64, datetime, http.server, json, os, pathlib, subprocess, sys, tempfile, threading, time, urllib.parse, uuid

hook = pathlib.Path(__file__).resolve().parent.parent
zig = sys.argv[1]
PIN = "d.0a1b2c3d." + "e4" * 16
NAME = "TestRider_7"
KEY = "sk" + "9f" * 31
XUID = "2535400000000007"
HOST = "2535400000000099"
UDPKEY = "AQIDBAUGBwgJCgsMDQ4PEBESExQVFhcYGRobHB0eHyA="
LOBBY = str(uuid.UUID("0192f0c4-0000-7000-8000-0000000000dd"))
VERBOSE = os.environ.get("ONLINE_FLOW_TEST_VERBOSE")


def rfc3339(delta=0.0):
    return (datetime.datetime.now(datetime.timezone.utc) + datetime.timedelta(seconds=delta)).strftime("%Y-%m-%dT%H:%M:%S.%fZ")


def b64url(data):
    return base64.urlsafe_b64encode(data).rstrip(b"=").decode()


class Fake(http.server.ThreadingHTTPServer):
    daemon_threads = True

    def handle_error(self, request, client_address):
        pass

    def __init__(self, idp_only=False):
        super().__init__(("127.0.0.1", 0), Handler)
        self.url = f"http://127.0.0.1:{self.server_address[1]}"
        self.idp_only = idp_only
        self.lock = threading.Condition()
        self.calls = []            # (time, method, path, headers, body)
        self.idp_presences, self.tokens, self.seat_presences = set(), [], {}
        self.audience = None       # what /tokens must be asked for
        self.pin_wrong = False
        self.boot = "boot-1"
        self.cursor = 1
        self.grant = str(uuid.uuid4())
        self.queued_until = 0.0    # the session is queued (position 2) until then
        self.gone = False
        self.sid = str(uuid.uuid4())
        self.idp_delay = 0.0       # the IdP's presence answers after this many seconds
        self.token_refused = set() # the /tokens calls (1-based) answered 403 with no code, as a proxy might
        self.tokens_asked = 0
        self.redirect_to = None    # every request answered 307 to this origin
        self.game_refused = False  # the create answers GAME_NOT_SERVED
        threading.Thread(target=self.serve_forever, daemon=True).start()

    def bump(self, **changes):
        with self.lock:
            for k, v in changes.items():
                setattr(self, k, v)
            self.cursor += 1
            self.lock.notify_all()

    def seen(self, method, prefix):
        return [c for c in list(self.calls) if c[1] == method and c[2].startswith(prefix)]


class Handler(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, *args):
        pass

    def answer(self, status, body=None):
        data = json.dumps(body).encode() if body is not None else b""
        self.send_response(status)
        if body is not None:
            self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def error(self, status, code):
        self.answer(status, {"error": {"code": code, "message": "synthetic"}})

    def bearer(self):
        auth = self.headers.get("Authorization") or ""
        return auth[7:] if auth.startswith("Bearer ") else None

    def handle_any(self, method):
        s = self.server
        length = int(self.headers.get("Content-Length") or 0)
        raw = self.rfile.read(length) if length else b""
        body = json.loads(raw) if raw else None
        url = urllib.parse.urlsplit(self.path)
        s.calls.append((time.time(), method, url.path, dict(self.headers), body))
        path = url.path
        if s.redirect_to:
            self.send_response(307)
            self.send_header("Location", s.redirect_to + self.path)
            self.send_header("Content-Length", "0")
            self.end_headers()
            return
        # ---- the Identity Provider
        if path == "/identity/v1/presence" and method == "DELETE":
            return self.answer(204)
        if path == "/identity/v1/presence" and method == "POST":
            time.sleep(s.idp_delay)
            if s.pin_wrong or body != {"name": NAME, "pin": PIN}:
                return self.error(401, "PIN_WRONG")
            token = f"idp-presence-{len(s.idp_presences) + 1}"
            s.idp_presences.add(token)
            return self.answer(200, {"token": token, "privacyAccepted": True, "privacyVersion": "v1"})
        if path == "/identity/v1/tokens" and method == "POST":
            if self.bearer() not in s.idp_presences:
                return self.error(401, "PRESENCE_NOT_FOUND")
            if body != {"aud": s.audience}:
                return self.error(400, "AUDIENCE_NOT_ALLOWED")
            s.tokens_asked += 1
            if s.tokens_asked in s.token_refused:
                return self.answer(403)
            now = int(time.time())
            token = "nplnid1." + b64url(json.dumps({"iat": now, "exp": now + 30, "aud": s.audience}).encode()) + \
                    f".sig{len(s.tokens) + 1}"
            s.tokens.append(token)
            return self.answer(200, {"token": token})
        if s.idp_only:
            return self.answer(404)
        # ---- the ForzaMP server
        game = self.headers.get("X-Fi-Game")
        if path == "/seat/v1/presence" and method == "POST":
            if not body or body.get("identityToken") not in s.tokens:
                return self.error(401, "TOKEN_INVALID")
            token = f"seat-presence-{s.boot}-{len(s.seat_presences) + 1}"
            s.seat_presences[token] = s.boot
            return self.answer(200, {"token": token})
        if path == "/seat/v1/presence" and method == "DELETE":
            return self.answer(204)
        if path == "/seat/v1/sessions" and method == "POST":
            if game != "fh2":
                return self.error(400, "GAME_REQUIRED")
            if s.game_refused:
                return self.error(400, "GAME_NOT_SERVED")
            if not body or body.get("identityToken") not in s.tokens:
                return self.error(401, "TOKEN_INVALID")
            return self.answer(201, self.session(key=True))
        if path.startswith("/seat/v1/sessions/"):
            rest = path[len("/seat/v1/sessions/"):]
            sid, _, what = rest.partition("/")
            if sid != s.sid or self.bearer() != KEY or game != "fh2":
                return self.answer(401)
            if s.gone:
                return self.answer(401)
            if what == "" and method == "GET":
                return self.answer(200, self.session(key=False))
            if what == "" and method == "DELETE":
                return self.answer(204)
            if what == "identity" and method == "PUT":
                return self.answer(204) if body and body.get("identityToken") in s.tokens else self.error(401, "TOKEN_INVALID")
            if what == "activity" and method == "PUT":
                return self.answer(204)
            return self.answer(404)
        if path == "/seat/v1/lobby" and method == "GET":
            token = self.bearer()
            if game != "fh2":
                return self.error(400, "GAME_REQUIRED")
            if s.seat_presences.get(token) != s.boot:
                return self.error(401, "PRESENCE_NOT_FOUND")
            since = dict(urllib.parse.parse_qsl(url.query)).get("since")
            with s.lock:
                if since is not None and int(since) == s.cursor:
                    s.lock.wait(timeout=25)
                seat = {"lobbyId": LOBBY, "game": "fh2", "kind": "open", "activity": "freeroam", "state": "seated",
                        "grantId": s.grant, "udpKey": UDPKEY, "udpEndpoint": "127.0.0.1:9", "hostXuid": HOST,
                        "expiresAt": None, "udpCandidates": ["127.0.0.1:10", "", "127.0.0.1:11"]}
                return self.answer(200, {"cursor": s.cursor, "inLobby": True, "lobbyId": LOBBY, "kind": "open",
                                         "activity": "freeroam", "players": [], "seat": seat, "serverTime": rfc3339()})
        self.answer(404)

    def session(self, key):
        s = self.server
        queued = time.time() < s.queued_until
        v = {"bootId": s.boot, "sessionId": s.sid, "name": NAME, "game": "fh2", "state": "queued" if queued else "seated",
             "position": 2 if queued else None, "seatsTotal": 8, "seatsFree": 0 if queued else 3, "queued": 2 if queued else 0,
             "nextPollMs": 1000, "gameBase": "http://127.0.0.1:9", "udpEndpoint": "127.0.0.1:9", "xuid": XUID,
             "profileId": "synthetic-profile", "serverTime": rfc3339()}
        if key:
            v["sessionKey"] = KEY
        return v

    def do_GET(self):
        self.handle_any("GET")

    def do_POST(self):
        self.handle_any("POST")

    def do_PUT(self):
        self.handle_any("PUT")

    def do_DELETE(self):
        self.handle_any("DELETE")


class Child:
    """The test program, its output lines kept with their arrival times."""

    def __init__(self, exe, dll, work, mode, seconds, env):
        self.lines = []
        self.proc = subprocess.Popen([str(exe), str(dll), str(work), mode, str(seconds)], env=env, stdout=subprocess.PIPE,
                                     stderr=subprocess.PIPE, text=True)
        self.reader = threading.Thread(target=self.read, daemon=True)
        self.reader.start()

    def read(self):
        for line in self.proc.stdout:
            self.lines.append((time.time(), line.rstrip("\n")))

    def values(self):
        return dict(l.split("=", 1) for _, l in self.lines if "=" in l and not l.startswith("seat "))

    def seats(self):
        out = []
        for at, l in self.lines:
            if l.startswith("seat "):
                fields = dict(p.split("=", 1) for p in l.split()[1:])
                out.append(fields)
        return out

    def finish(self, timeout):
        try:
            self.proc.wait(timeout=timeout)
        finally:
            if self.proc.poll() is None:
                self.proc.kill()
                self.proc.wait()
        self.reader.join(timeout=5)
        if VERBOSE:
            print(f"child exit 0x{self.proc.returncode & 0xffffffff:08x}")
        return self.proc.stderr.read()


def until(what, timeout):
    end = time.time() + timeout
    while time.time() < end:
        if what():
            return True
        time.sleep(0.05)
    return False


def main():
    problems = []
    with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as tmp:  # a log still held a moment after its process ends
        tmp = pathlib.Path(tmp)
        dll = tmp / "forzamp-test.dll"
        subprocess.run([sys.executable, str(hook / "tests" / "test_build.py"), zig, "--build-dir", str(tmp / "obj"), "--output",
                        str(dll)], check=True, stdout=subprocess.DEVNULL)
        exe = tmp / "online_flow_test.exe"
        subprocess.run([zig, "cc", "-target", "x86_64-windows-gnu", "-municode", "-O1", "-Wall", "-Wextra", "-Werror",
                        str(hook / "tests" / "online_flow_test.c"), "-o", str(exe)], check=True)

        def start(name, server, identity, mode, seconds):
            work = tmp / name
            (work / "data" / "forzamp").mkdir(parents=True)
            (work / "data" / "forzamp" / "online.ini").write_text(
                f'server="{server.url}/"\nidentity="{identity}"\npin_name="{NAME}"\npin="{PIN}"\nconsent18="1"\n'
                f'pin_discord="1"\ninfinity.store="1"\n', newline="\r\n")
            env = {k: v for k, v in os.environ.items() if not k.startswith(("FI_LAUNCH", "FI_DEV_", "FI_OFFLINE", "INFINITY_"))}
            env["INFINITY_LAUNCHER"] = "1"
            env["RECOMPLAUNCHER"] = "1"
            return Child(exe, dll, work, mode, seconds, env), work

        def log_checks(name, work, secrets, servers):
            p = work / "forzamp.log"
            log = p.read_text(errors="replace") if p.exists() else ""
            for secret in secrets:
                if secret and secret in log:
                    problems.append(f"{name}: a secret reached forzamp.log ({secret[:6]}...)")
            for line in log.splitlines():
                if "ONLINE:" in line and any(s in line for s in servers):
                    problems.append(f"{name}: an ONLINE: line names a server address: {line!r}")
            if VERBOSE:
                print("\n".join(l for l in log.splitlines() if "ONLINE:" in l or "CFG:" in l or "4.0" in l))
            return log

        # ------------------------------------------------------------------ 1. flow
        before = len(problems)
        server, idp = Fake(), Fake(idp_only=True)
        server.audience = idp.audience = server.url
        idp.tokens = server.tokens  # the server takes the IdP's tokens
        child, work = start("flow", server, idp.url + "/", "flow", 34)
        try:
            if not until(lambda: any(s.get("grant") == server.grant for s in child.seats()), 15):
                problems.append(f"flow: the seat answer never carried the roster's lobby seat: {child.seats()!r}")
            time.sleep(1.0)
            moved_at, new_grant = time.time(), str(uuid.uuid4())
            server.bump(grant=new_grant)
            if not until(lambda: any(s.get("grant") == new_grant for s in child.seats()), 5):
                problems.append("flow: the moved seat never reached the seat answer")
            else:
                seen = next(s for s in child.seats() if s.get("grant") == new_grant)
                delay = int(seen["t"]) / 1000.0 - moved_at
                print(f"  moved seat in the answer {delay:.2f} s after the server moved it")
                if delay > 1.5:
                    problems.append(f"flow: the moved seat took {delay:.2f} s to reach the seat answer (want <= 1.5 s)")
            created = server.seen("POST", "/seat/v1/sessions")
            # the token lives 30 s: renewed at 60 % of its life (18 s)
            if not until(lambda: len(server.seen("PUT", f"/seat/v1/sessions/{server.sid}/identity")) >= 1, 24):
                problems.append("flow: the identity token was never renewed (PUT .../identity)")
            else:
                put = server.seen("PUT", f"/seat/v1/sessions/{server.sid}/identity")[0]
                after = put[0] - created[0][0]
                print(f"  token renewed {after:.1f} s after the session was made")
                if not 15 <= after <= 22:
                    problems.append(f"flow: the token was renewed {after:.1f} s after the create, want about 18 s")
                if put[4]["identityToken"] == created[0][4]["identityToken"]:
                    problems.append("flow: the renewal sent the same token")
            # a restart: new bootId; the old presence is refused by the roster
            presences = len(server.seen("POST", "/seat/v1/presence"))
            puts = len(server.seen("PUT", f"/seat/v1/sessions/{server.sid}/identity"))
            restarted = time.time()
            server.bump(boot="boot-2")
            if not until(lambda: len(server.seen("PUT", f"/seat/v1/sessions/{server.sid}/identity")) > puts, 4):
                problems.append("flow: no fresh token right after the restart")
            if not until(lambda: len(server.seen("POST", "/seat/v1/presence")) > presences, 4):
                problems.append("flow: the presence was not signed in again after the restart")
            else:
                print(f"  presence signed in again {server.seen('POST', '/seat/v1/presence')[-1][0] - restarted:.2f} s after the restart")
            grant3 = str(uuid.uuid4())
            server.bump(grant=grant3)
            if not until(lambda: any(s.get("grant") == grant3 for s in child.seats()), 5):
                problems.append("flow: the lobby seat is not followed after the restart")
        finally:
            err = child.finish(60)
        got = child.values()
        if VERBOSE:
            print("\n".join(l for _, l in child.lines))
        want = {"cfg": "22", "started": "1", "first.live": "1", "first.token": KEY, "first.xuid": XUID, "first.gamertag": NAME,
                "route.intent": "200", "route.intent_bad": "400", "route.moved": "409", "route.moved_bad": "400",
                "route.friends": "404", "route.toasts": "404", "route.overlay": "404", "route.seat_get": "405",
                "route.state_bad": "400", "after.live": "1", "ended": "1", "seat_after_end": "409"}
        for k, v in want.items():
            if got.get(k) != v:
                problems.append(f"flow: {k}={got.get(k)!r}, want {v!r}")
        if '"action":"none"' not in got.get("route.intent.body", "") or '"seq":0' not in got.get("route.intent.body", ""):
            problems.append(f"flow: lobby intent answered {got.get('route.intent.body')!r}")
        for r in ("friends", "toasts", "overlay"):
            if int(got.get(f"route.{r}.ms", "9999")) > 200:
                problems.append(f"flow: /local/v1/{r} took {got.get(f'route.{r}.ms')} ms to answer 404")
        sessions = server.seen("POST", "/seat/v1/sessions")
        if len(sessions) != 1 or sessions[0][3].get("X-Fi-Game") != "fh2":
            problems.append(f"flow: {len(sessions)} session creates (want 1, X-Fi-Game fh2)")
        if not idp.seen("POST", "/identity/v1/presence") or not idp.seen("POST", "/identity/v1/tokens"):
            problems.append("flow: the IdP was not asked for a presence and a token")
        if server.seen("POST", "/identity/v1/"):
            problems.append("flow: the server was asked as the IdP although identity names another origin")
        if not any(c[4] == {"mode": "freeroam"} for c in server.seen("PUT", f"/seat/v1/sessions/{server.sid}/activity")):
            problems.append("flow: the game's mode was never reported (PUT .../activity freeroam)")
        if not server.seen("DELETE", f"/seat/v1/sessions/{server.sid}"):
            problems.append("flow: fi_online_end did not delete the session")
        if not server.seen("DELETE", "/seat/v1/presence"):
            problems.append("flow: fi_online_end did not end the presence")
        if not idp.seen("DELETE", "/identity/v1/presence"):
            problems.append("flow: fi_online_end did not end the Identity Provider's presence")
        heartbeats = server.seen("GET", f"/seat/v1/sessions/{server.sid}")
        if len(heartbeats) < 15:
            problems.append(f"flow: {len(heartbeats)} heartbeats in about 34 s at nextPollMs 1000")
        if any(c[3].get("Authorization") != "Bearer " + KEY for c in heartbeats):
            problems.append("flow: a heartbeat without the session key")
        secrets = [PIN, KEY, UDPKEY, *server.tokens, *server.idp_presences, *idp.idp_presences, *server.seat_presences]
        log = log_checks("flow", work, secrets, [server.url[7:], idp.url[7:]])
        for line in ("CFG: started by Infinity Launcher", "ONLINE: signed in at the Identity Provider", "ONLINE: seated.",
                     "ONLINE: the server restarted", "ONLINE: the online session ended"):
            if line not in log:
                problems.append(f"flow: log line missing: {line}")
        if any(s in err for s in secrets):
            problems.append("flow: a secret reached stderr")
        server.shutdown()
        idp.shutdown()
        server.server_close()
        idp.server_close()
        print("flow".ljust(24), "ok" if len(problems) == before else "FAIL", flush=True)

        # ------------------------------------------------------------------ 2. queued, then seated, then gone
        before = len(problems)
        server = Fake()
        server.audience = server.url
        server.queued_until = time.time() + 4.0
        child, work = start("queued-gone", server, "", "plain", 10)
        try:
            if not until(lambda: any(s.get("state") == "seated" for s in child.seats()), 12):
                problems.append(f"queued-gone: never seated: {child.seats()!r}")
            if not any(s.get("state") == "queued" and s.get("position") == "2" and s.get("status") == "200" for s in child.seats()):
                problems.append(f"queued-gone: no queued answer with position 2 first: {child.seats()[:4]!r}")
            until(lambda: "first.live" in child.values(), 12)
            time.sleep(1.0)
            gone_at = time.time()
            server.gone = True
            if not until(lambda: any(s.get("status") == "409" for s in child.seats()), 2.5):
                problems.append("queued-gone: the seat answer did not turn refused within 2.5 s of the 401")
            time.sleep(1.5)
            settled = len(server.calls)
            time.sleep(3.0)
            late = [c for c in server.calls[settled:]]
            if late:
                problems.append(f"queued-gone: the server was still asked after the session was gone: {[c[1:3] for c in late]!r}")
        finally:
            err = child.finish(60)
        got = child.values()
        if VERBOSE:
            print("\n".join(l for _, l in child.lines))
        if got.get("first.live") != "1":
            problems.append(f"queued-gone: launch.c did not go online after the queue: {got.get('first.live')!r}")
        if server.seen("POST", "/identity/v1/presence") == []:
            problems.append("queued-gone: identity \"\" did not use the server as the IdP")
        log = log_checks("queued-gone", work, [PIN, KEY, UDPKEY, *server.tokens, *server.idp_presences, *server.seat_presences],
                         [server.url[7:]])
        for line in ("ONLINE: server full (8/8 seats); you are 2nd in queue.", "ONLINE: seated.",
                     "ONLINE: the game session ended on the server", "ONLINE: refused for this session"):
            if line not in log:
                problems.append(f"queued-gone: log line missing: {line}")
        server.shutdown()
        server.server_close()
        print("queued-gone".ljust(24), "ok" if len(problems) == before else "FAIL", flush=True)

        # ------------------------------------------------------------------ 3. the IdP refuses the device key
        before = len(problems)
        server = Fake()
        server.audience = server.url
        server.pin_wrong = True
        child, work = start("pin-wrong", server, "", "plain", 2)
        err = child.finish(60)
        got = child.values()
        if VERBOSE:
            print("\n".join(l for _, l in child.lines))
        seats = child.seats()
        if not seats or seats[-1].get("status") != "409":
            problems.append(f"pin-wrong: the seat answer is not refused: {seats!r}")
        if got.get("first.live") != "0":
            problems.append(f"pin-wrong: launch.c went online: {got.get('first.live')!r}")
        if server.seen("POST", "/seat/v1/sessions"):
            problems.append("pin-wrong: a session was asked for without a sign-in")
        log = log_checks("pin-wrong", work, [PIN], [server.url[7:]])
        for line in ("ONLINE: the Identity Provider did not sign the player in (HTTP 401 PIN_WRONG)",
                     "ONLINE: refused for this session: Sign in again in Infinity Launcher"):
            if line not in log:
                problems.append(f"pin-wrong: log line missing: {line}")
        server.shutdown()
        server.server_close()
        print("pin-wrong".ljust(24), "ok" if len(problems) == before else "FAIL", flush=True)

        # ------------------------------------------------------------------ 4. a slow first sign-in, a renewal refused once
        before = len(problems)
        server, idp = Fake(), Fake(idp_only=True)
        server.audience = idp.audience = server.url
        idp.tokens = server.tokens
        idp.idp_delay = 6.0          # the old 5 s identity wait would have made this start offline
        idp.token_refused = {2}      # the renewal at ~18 s: 403 with no code (a proxy); the next, 30 s later, succeeds
        child, work = start("slow-renew", server, idp.url, "game", 52)
        err = child.finish(90)
        got = child.values()
        if VERBOSE:
            print("\n".join(l for _, l in child.lines))
        waited = int(got.get("account_wait_ms", "0"))
        print(f"  the game's identity request waited {waited} ms for the seat")
        if not 5500 <= waited <= 19000 or got.get("first.live") != "1":
            problems.append(f"slow-renew: account_wait_ms={waited} first.live={got.get('first.live')!r} (want online after ~6 s)")
        created = server.seen("POST", "/seat/v1/sessions")
        renewals = server.seen("PUT", f"/seat/v1/sessions/{server.sid}/identity")
        refused_at = next((c[0] for c in idp.seen("POST", "/identity/v1/tokens")[1:2]), None)
        if not created or refused_at is None or not renewals:
            problems.append(f"slow-renew: creates={len(created)} refused renewal={refused_at is not None} renewals={len(renewals)}")
        else:
            print(f"  renewal refused {refused_at - created[0][0]:.1f} s after the create, renewed {renewals[0][0] - created[0][0]:.1f} s after it")
            if not 45 <= renewals[0][0] - created[0][0] <= 52:
                problems.append(f"slow-renew: the renewal after the 403 came {renewals[0][0] - created[0][0]:.1f} s after the create (want ~48 s)")
            beats = [c for c in server.seen("GET", f"/seat/v1/sessions/{server.sid}") if c[0] > refused_at]
            if len(beats) < 20:
                problems.append(f"slow-renew: {len(beats)} heartbeats after the refused renewal (the seat must be kept)")
        if any(s.get("status") == "409" for s in child.seats()) or got.get("after.live") != "1":
            problems.append(f"slow-renew: the seat did not survive the refused renewal: {child.seats()!r}")
        log = log_checks("slow-renew", work, [PIN, KEY, UDPKEY, *server.tokens, *idp.idp_presences, *server.seat_presences],
                         [server.url[7:], idp.url[7:]])
        if "ONLINE: the Identity Provider gave no token for the server (HTTP 403)" not in log or "refused for this session" in log:
            problems.append("slow-renew: the refused renewal is not logged as retried (or was taken as a refusal)")
        for f in (server, idp):
            f.shutdown()
            f.server_close()
        print("slow-renew".ljust(24), "ok" if len(problems) == before else "FAIL", flush=True)

        # ------------------------------------------------------------------ 5. still queued when the game asks: offline
        before = len(problems)
        server = Fake()
        server.audience = server.url
        server.queued_until = time.time() + 3600
        child, work = start("queued-full", server, "", "game", 1)
        err = child.finish(60)
        got = child.values()
        if VERBOSE:
            print("\n".join(l for _, l in child.lines))
        waited = int(got.get("account_wait_ms", "0"))
        if not 19500 <= waited <= 26000 or got.get("first.live") != "0":
            problems.append(f"queued-full: account_wait_ms={waited} first.live={got.get('first.live')!r} (want offline after ~20 s)")
        log = log_checks("queued-full", work, [PIN, KEY, *server.tokens, *server.idp_presences], [server.url[7:]])
        if "4.0 REFUSED: the server is full: still in its queue when the game asked who plays" not in log:
            problems.append("queued-full: no log line saying the server was full")
        server.shutdown()
        server.server_close()
        print("queued-full".ljust(24), "ok" if len(problems) == before else "FAIL", flush=True)

        # ------------------------------------------------------------------ 6. redirects are never followed
        before = len(problems)
        target, redirecting = Fake(), Fake()
        redirecting.audience = target.audience = redirecting.url
        redirecting.redirect_to = target.url  # 307: a followed redirect would resend the {name, pin} body and any bearer
        child, work = start("redirect", redirecting, redirecting.url, "plain", 3)
        err = child.finish(60)
        if VERBOSE:
            print("\n".join(l for _, l in child.lines))
        if target.calls:
            problems.append(f"redirect: the redirect target was asked: {[c[1:3] for c in target.calls]!r}")
        if not redirecting.seen("POST", "/identity/v1/presence"):
            problems.append("redirect: the Identity Provider was never asked")
        if any(s.get("status") == "200" for s in child.seats()) or child.values().get("first.live") != "0":
            problems.append(f"redirect: a seat came of a redirect: {child.seats()!r}")
        log = log_checks("redirect", work, [PIN], [redirecting.url[7:], target.url[7:]])
        if "ONLINE: the Identity Provider did not sign the player in (HTTP 307)" not in log:
            problems.append("redirect: the 307 is not logged as a failure")
        for f in (target, redirecting):
            f.shutdown()
            f.server_close()
        print("redirect".ljust(24), "ok" if len(problems) == before else "FAIL", flush=True)

        # ------------------------------------------------------------------ 7. the server does not serve the game: refused
        before = len(problems)
        server = Fake()
        server.audience = server.url
        server.game_refused = True
        child, work = start("game-refused", server, "", "plain", 2)
        err = child.finish(60)
        if VERBOSE:
            print("\n".join(l for _, l in child.lines))
        seats = child.seats()
        if not seats or seats[-1].get("status") != "409" or seats[-1].get("state") != "refused":
            problems.append(f"game-refused: the seat answer is not 409 refused: {seats!r}")
        log = log_checks("game-refused", work, [PIN, *server.tokens, *server.idp_presences], [server.url[7:]])
        if "ONLINE: no game session (HTTP 400 GAME_NOT_SERVED)" not in log or "refused for this session" in log:
            problems.append("game-refused: the game's refusal is not logged as retried")
        server.shutdown()
        server.server_close()
        print("game-refused".ljust(24), "ok" if len(problems) == before else "FAIL", flush=True)

    if problems:
        print("\n".join(problems))
        print("online_flow_test: FAILED")
        sys.exit(1)
    print("online_flow_test: ok")


main()
