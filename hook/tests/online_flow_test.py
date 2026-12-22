"""Infinity Launcher's start (docs/contracts/MOD_ONLINE.md): the hook signs in, takes and keeps the seat, follows the lobby seat.

Builds the test hook and tests/online_flow_test.c, writes <work>\\data\\forzamp\\online.ini as Infinity Launcher does, sets
INFINITY_LAUNCHER=1 and serves on 127.0.0.1 a fake Identity Provider (POST /identity/v1/presence, /tokens: tokens that live
30 s) and a fake ForzaMP server (/seat/v1/presence, /sessions with heartbeat, identity, activity and end, the /lobby long poll).
No game is mapped. Cases:
- flow (identity on its own origin): presence -> token (aud = the server) -> session (X-Fi-Game fh2) -> launch.c goes online
  on the in-process seat answer (its sessionKey, its xuid); the answer carries the roster's lobbySeat; a seat the server moves
  reaches the in-process answer within 1.5 s; the token is renewed before it ends (PUT .../identity with a new token); a
  restart (new bootId) signs the presence in again and sends a fresh token at once; the game state's mode is reported
  (PUT .../activity freeroam); lobby intent answers none, moved is stale, friends 404, the toasts and the overlay's page 200 at
  once (no seq of theirs asked), a wrong method 405; fi_online_end deletes the session and the presence, and the seat answer
  is refused after;
- overlay (docs/contracts/MOD_OVERLAY.md): the overlay's in-process routes against a server with lobbies, friends and invites:
  the page out of a lobby (Join with a PIN, no Friends entry, no quit), the Invite column's friends and pills, the invite toast
  (hold Y / X: suppress y f6 x f7) and the info toasts of an invitation into another game and on another server (none for the
  Identity Provider's copy of this server's own); a bad PIN 400, an unknown one 202 then a warning notice, a good one 202: the seat in
  the seat answer at once and a move intent (via pin, the lobby, private, a deadline) answered once (204, then 409); the page
  in the private lobby (the PIN shown, the leader, Invite Friends enabled, the pills); a long poll held 3 s with nothing new; an
  invite to a friend away from the server carried by the Identity Provider (the hex data names the invite), one whose carry
  fails taken back (decline) and refused, a stranger 404, createLobby 400; the invite toasts hidden while the page is open; a
  toasts long poll woken by a dismiss; the invite accepted (a move via invite), the leave (a leave intent); eight threads at
  once all answered; joinPin, leaveLobby and invite answer 202 at once and run on a worker: a show is answered while a 4 s
  invite send is in flight (the friend's pill sending, a second invite to them 409); an accept answered 503 keeps the invite
  (and tells it), a decline answered 503 keeps it (409) and a second one declines it; an accept refused LOBBY_NOT_FOUND tells
  that code's words and forgets the invite; a 65-character toast id 404; no PIN, token or key in the log;
- queued-gone (identity "": the server is the IdP): the session waits in the queue (answer queued, position 2) then is seated;
  a heartbeat answered 401 ends it for good: the answer turns refused within 2.5 s and nothing more is asked of the server;
- pin-wrong: the IdP refuses the device key: the answer is refused (409) and launch.c plays offline;
- slow-renew: the IdP's sign-in answers after 6 s and the game asks who plays at once: the identity wait of an Infinity
  start (20 s) still goes online; the renewal at ~18 s answered 403 with no code is retried in 30 s, the seat and its
  heartbeats kept, never refused;
- queued-full: still queued when the 20 s wait ends: offline for the whole run (never closed), with a log line saying the
  server was full; the place is held in the background: a toast with the place; a heartbeat answered 429 Retry-After 4 is
  asked again only after 4 s; the place moving twice within 30 s is told once, the last one, 30 s after the first toast; the
  seat granted: a toast to start the game again (this run stays offline, the seat answer refused); no presence or activity;
- queued-lost: the held place's session answered 401: a toast saying the place is gone, and nothing more is asked;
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
LOBBY2 = str(uuid.UUID("0192f0c4-0000-7000-8000-0000000000e2"))  # the private lobby the PIN joins
LOBBY3 = str(uuid.UUID("0192f0c4-0000-7000-8000-0000000000e3"))  # the lobby the invite is into
LOBBY_PIN = "048291"
FRIENDS = [{"name": "FriendIn", "state": "playing", "xuid": "2535400000000011", "playing": {"game": "fh2", "mode": "freeroam"}},
           {"name": "FriendAway", "state": "online", "xuid": "2535400000000012"},
           {"name": "FriendFail", "state": "online"},
           {"name": "FriendOff", "state": "offline"},
           {"name": "FriendSlow", "state": "online"}]  # the server takes 4 s to answer an invite to them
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
        self.queued_until = 0.0    # the session is queued (at `position`) until then
        self.position = 2
        self.limit_next = 0        # the next heartbeat is answered 429 RATE_LIMITED with this Retry-After (seconds)
        self.limited_at = None     # when it was
        self.gone = False
        self.sid = str(uuid.uuid4())
        self.idp_delay = 0.0       # the IdP's presence answers after this many seconds
        self.token_refused = set() # the /tokens calls (1-based) answered 403 with no code, as a proxy might
        self.tokens_asked = 0
        self.redirect_to = None    # every request answered 307 to this origin
        self.game_refused = False  # the create answers GAME_NOT_SERVED
        self.overlay = False       # "overlay": the lobby the roster shows follows the PIN join, the accept and the leave
        self.lobby = None          # None: no lobby; else {"lobbyId", "kind", "pin", "players", "grant"}
        # inv-flaky: the accept answers 503, the first decline 503 too; inv-closed: the accept answers LOBBY_NOT_FOUND
        self.invites = [{"inviteId": i, "from": f, "to": NAME, "lobbyId": LOBBY3, "lobbyKind": "open", "kind": "invite",
                         "activity": "freeroam"} for i, f in (("inv-flaky", "InviterTwo"), ("inv-closed", "InviterThree"),
                                                             ("inv-1", "InviterOne"))]
        self.flaky_declines = 0
        self.sent = []
        self.invite_cursor = 1
        self.idp_invites = []      # what GET /identity/v1/invites answers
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
        if path == "/identity/v1/invites" and s.overlay:
            if self.bearer() not in s.idp_presences:
                return self.error(401, "PRESENCE_NOT_FOUND")
            if method == "GET":
                return self.answer(200, {"invites": s.idp_invites})
            if (body or {}).get("to") == ["FriendFail"]:
                return self.answer(500)  # the carry fails: the invite must be taken back
            return self.answer(202, {"delivered": 1})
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
            if what == "" and method == "GET" and s.limit_next:
                data = json.dumps({"error": {"code": "RATE_LIMITED", "message": "synthetic"}}).encode()
                self.send_response(429)
                self.send_header("Retry-After", str(s.limit_next))
                self.send_header("Content-Type", "application/json")
                self.send_header("Content-Length", str(len(data)))
                self.end_headers()
                self.wfile.write(data)
                s.limit_next, s.limited_at = 0, time.time()
                return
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
                if s.overlay:
                    l = s.lobby
                    if not l:
                        return self.answer(200, {"cursor": s.cursor, "inLobby": False, "serverTime": rfc3339()})
                    roster = {"cursor": s.cursor, "inLobby": True, "lobbyId": l["lobbyId"], "kind": l["kind"],
                              "activity": "freeroam", "capacity": 8, "leader": NAME if l["kind"] == "private" else None,
                              "players": [{"gamertag": p, "xuid": XUID if p == NAME else "2535400000000011", "isYou": p == NAME,
                                           "friendState": "friend"} for p in l["players"]],
                              "seat": self.seat(l["lobbyId"], l["kind"], l["grant"]), "serverTime": rfc3339()}
                    if l.get("pin"):
                        roster["pin"] = l["pin"]
                    return self.answer(200, roster)
                seat = {"lobbyId": LOBBY, "game": "fh2", "kind": "open", "activity": "freeroam", "state": "seated",
                        "grantId": s.grant, "udpKey": UDPKEY, "udpEndpoint": "127.0.0.1:9", "hostXuid": HOST,
                        "expiresAt": None, "udpCandidates": ["127.0.0.1:10", "", "127.0.0.1:11"]}
                return self.answer(200, {"cursor": s.cursor, "inLobby": True, "lobbyId": LOBBY, "kind": "open",
                                         "activity": "freeroam", "players": [], "seat": seat, "serverTime": rfc3339()})
        if s.overlay and path.startswith("/seat/v1/"):
            return self.overlay_routes(method, path, url, game, body)
        self.answer(404)

    def seat(self, lobby, kind, grant):
        return {"lobbyId": lobby, "game": "fh2", "kind": kind, "activity": "freeroam", "state": "reserved", "grantId": grant,
                "udpKey": UDPKEY, "udpEndpoint": "127.0.0.1:9", "hostXuid": HOST, "expiresAt": int(time.time()) + 120,
                "gameSession": None}

    def overlay_routes(self, method, path, url, game, body):
        """The lobby, friends and invites routes the overlay's answers use (LOBBY_API.md, SEAT_API.md), all on the presence."""
        s = self.server
        if s.seat_presences.get(self.bearer()) != s.boot:
            return self.error(401, "PRESENCE_NOT_FOUND")
        since = dict(urllib.parse.parse_qsl(url.query)).get("since")
        if path == "/seat/v1/friends" and method == "GET":
            if game != "fh2":
                return self.error(400, "GAME_REQUIRED")
            if since is not None:
                time.sleep(25)  # nothing changes: the long poll is held
            return self.answer(200, {"cursor": 7, "friends": FRIENDS})
        if path == "/seat/v1/invites" and method == "GET":
            if game != "fh2":  # another game's inbox (the info toasts)
                incoming = [{"inviteId": "inv-fm5", "from": "OtherGamer", "to": NAME, "lobbyId": LOBBY3, "lobbyKind": "private",
                             "kind": "invite", "activity": "private", "expiresAt": int(time.time()) + 100,
                             "generatedAt": int(time.time())}] if game == "fm5" else []
                return self.answer(200, {"cursor": 1, "incoming": incoming, "sent": [], "requests": [],
                                         "generatedAt": int(time.time())})
            with s.lock:
                if since is not None and int(since) == s.invite_cursor:
                    s.lock.wait(timeout=25)
                now = int(time.time())
                incoming = [dict(i, expiresAt=now + 100, generatedAt=now) for i in s.invites]
                sent = [{"inviteId": f"sent-{n}", "from": NAME, "to": n, "lobbyId": LOBBY2, "lobbyKind": "private",
                         "kind": "invite", "activity": "freeroam", "expiresAt": now + 100, "generatedAt": now} for n in s.sent]
                return self.answer(200, {"cursor": s.invite_cursor, "incoming": incoming, "sent": sent, "requests": [],
                                         "generatedAt": now})
        if path == "/seat/v1/lobby/pin" and method == "POST":
            if (body or {}).get("pin") != "123456":
                return self.error(404, "PIN_UNKNOWN")
            grant = str(uuid.uuid4())
            s.pin_grant = grant
            s.bump(lobby={"lobbyId": LOBBY2, "kind": "private", "pin": LOBBY_PIN, "players": [NAME, "FriendIn"], "grant": grant})
            return self.answer(200, {"seat": self.seat(LOBBY2, "private", grant)})
        if path == "/seat/v1/lobby" and method == "DELETE":
            s.bump(lobby=None)
            return self.answer(204)
        if path == "/seat/v1/invites" and method == "POST":
            name = (body or {}).get("name")
            if name not in [f["name"] for f in FRIENDS]:
                return self.error(404, "NOT_FRIEND")
            if name == "FriendSlow":
                time.sleep(4)
            with s.lock:
                s.sent.append(name)
                s.invite_cursor += 1
                s.lock.notify_all()
            return self.answer(201, {"invite": {"inviteId": f"sent-{name}", "from": NAME, "to": name, "lobbyId": LOBBY2,
                                                "lobbyKind": "private", "kind": "invite", "activity": "freeroam",
                                                "expiresAt": int(time.time()) + 300, "generatedAt": int(time.time()),
                                                "away": name in ("FriendAway", "FriendFail")}})
        if path.startswith("/seat/v1/invites/") and method == "POST":
            invite, _, verb = path[len("/seat/v1/invites/"):].partition("/")
            if invite == "inv-flaky" and (verb == "accept" or s.flaky_declines == 0):
                s.flaky_declines += verb == "decline"
                return self.error(503, "SERVICE_UNAVAILABLE")  # a blip: the invite is still there
            with s.lock:
                s.invites = [i for i in s.invites if i["inviteId"] != invite]
                s.sent = [n for n in s.sent if f"sent-{n}" != invite]
                s.invite_cursor += 1
                s.lock.notify_all()
            if verb == "decline":
                return self.answer(204)
            if verb == "accept" and invite == "inv-1":
                grant = str(uuid.uuid4())
                s.bump(lobby={"lobbyId": LOBBY3, "kind": "open", "players": [NAME, "InviterOne"], "grant": grant})
                return self.answer(200, {"seat": self.seat(LOBBY3, "open", grant)})
            if verb == "accept" and invite == "inv-closed":
                return self.error(404, "LOBBY_NOT_FOUND")
            return self.error(404, "INVITE_NOT_FOUND")
        return self.answer(404)

    def session(self, key):
        s = self.server
        queued = time.time() < s.queued_until
        v = {"bootId": s.boot, "sessionId": s.sid, "name": NAME, "game": "fh2", "state": "queued" if queued else "seated",
             "position": s.position if queued else None, "seatsTotal": 8, "seatsFree": 0 if queued else 3, "queued": 2 if queued else 0,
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
        return dict(l.split("=", 1) for _, l in self.lines if "=" in l and not l.startswith(("seat ", "toast ")))

    def toasts(self):
        """The "hold" mode's notice toasts, as they first showed: {"t", "id", "kind", "title"}."""
        out = []
        for _, l in list(self.lines):
            if l.startswith("toast "):
                head, _, title = l.partition(" title=")
                fields = dict(p.split("=", 1) for p in head.split()[1:])
                fields["t"] = int(fields["t"]) / 1000.0
                fields["title"] = title
                out.append(fields)
        return out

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
                "route.friends": "404", "route.toasts": "200", "route.overlay": "200", "route.seat_get": "405",
                "route.state_bad": "400", "after.live": "1", "ended": "1", "seat_after_end": "409"}
        for k, v in want.items():
            if got.get(k) != v:
                problems.append(f"flow: {k}={got.get(k)!r}, want {v!r}")
        if '"action":"none"' not in got.get("route.intent.body", "") or '"seq":0' not in got.get("route.intent.body", ""):
            problems.append(f"flow: lobby intent answered {got.get('route.intent.body')!r}")
        for r in ("friends", "toasts", "overlay"):  # no seq that is the current one: at once
            if int(got.get(f"route.{r}.ms", "9999")) > 200:
                problems.append(f"flow: /local/v1/{r} took {got.get(f'route.{r}.ms')} ms to answer")
        if '"entries":[{"key":"game"' not in got.get("route.overlay.body", ""):
            problems.append(f"flow: the overlay's page is not the hook's view: {got.get('route.overlay.body')!r}")
        if '"toasts":[' not in got.get("route.toasts.body", ""):
            problems.append(f"flow: the toasts answer is not one: {got.get('route.toasts.body')!r}")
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

        # ------------------------------------------------------------------ 5. still queued when the game asks: offline, the
        #    place held in the background (MOD_ONLINE.md 3.9)
        before = len(problems)
        server = Fake()
        server.audience = server.url
        server.queued_until = time.time() + 3600
        server.position = 3
        child, work = start("queued-full", server, "", "hold", 50)
        try:
            place = lambda n: [t for t in child.toasts() if t["kind"] == "info" and f"number {n} in the queue" in t["title"]]
            if not until(lambda: place(3), 45):
                problems.append(f"queued-full: no toast with the place (3) after the game went offline: {child.toasts()!r}")
            else:
                first = place(3)[0]["t"]
                # Retry-After: the heartbeat answered 429 is asked again only once its 4 s are over
                server.limit_next = 4
                if not until(lambda: server.limited_at, 5):
                    problems.append("queued-full: the held place's heartbeat stopped (no 429 answered)")
                else:
                    until(lambda: [c for c in server.seen("GET", "/seat/v1/sessions/") if c[0] > server.limited_at], 10)
                    after = [c[0] for c in server.seen("GET", "/seat/v1/sessions/") if c[0] > server.limited_at]
                    if not after or after[0] - server.limited_at < 3.8:
                        problems.append(f"queued-full: Retry-After 4 not honoured: next heartbeat "
                                        f"{(after[0] - server.limited_at) if after else None!r} s after the 429")
                # the place moves twice: told once, the last one, not before the 30 s gap since the first toast
                server.position = 2
                time.sleep(2)
                server.position = 1
                if not until(lambda: place(1), 40):
                    problems.append(f"queued-full: the new place (1) was never told: {child.toasts()!r}")
                else:
                    gap = place(1)[0]["t"] - first
                    if gap < 29.5:
                        problems.append(f"queued-full: the new place was told {gap:.1f} s after the first (want >= 30 s)")
                if place(2):
                    problems.append("queued-full: a place that changed again within the gap was told (spam)")
                # the seat granted: the toast says to start the game again; this run stays offline
                server.queued_until = 0
                restart = lambda: [t for t in child.toasts() if t["kind"] == "success" and "start it again from Infinity Launcher"
                                   in t["title"] and "(held for 3 min)" in t["title"]]
                if not until(restart, 6):
                    problems.append(f"queued-full: no toast to start the game again once seated: {child.toasts()!r}")
                if not until(lambda: child.seats() and child.seats()[-1].get("status") == "409", 3):
                    problems.append(f"queued-full: the seat answer was not refused for this run once seated: {child.seats()[-3:]!r}")
                held = [c for c in server.calls if c[1] in ("POST", "PUT") and c[2] in ("/seat/v1/presence",) or "/activity" in c[2]]
                if held:
                    problems.append(f"queued-full: presence or activity asked while the place was held: {[c[1:3] for c in held]!r}")
        finally:
            err = child.finish(70)
        got = child.values()
        if VERBOSE:
            print("\n".join(l for _, l in child.lines))
        waited = int(got.get("account_wait_ms", "0"))
        if not 19500 <= waited <= 26000 or got.get("first.live") != "0" or got.get("after.live") != "0":
            problems.append(f"queued-full: account_wait_ms={waited} first.live={got.get('first.live')!r} "
                            f"after.live={got.get('after.live')!r} (want offline after ~20 s, for the whole run)")
        if child.proc.returncode != 0:
            problems.append(f"queued-full: the test program exited 0x{child.proc.returncode & 0xffffffff:08x}")
        log = log_checks("queued-full", work, [PIN, KEY, *server.tokens, *server.idp_presences], [server.url[7:]])
        for line in ("4.0 REFUSED: the server is full: still in its queue when the game asked who plays (offline this run; "
                     "the hook keeps the place in the queue)",
                     "the hook keeps its place in the server's queue",
                     "a seat is free for the held queue place"):
            if line not in log:
                problems.append(f"queued-full: log line missing: {line}")
        server.shutdown()
        server.server_close()
        print("queued-full".ljust(24), "ok" if len(problems) == before else "FAIL", flush=True)

        # ------------------------------------------------------------------ 5b. the held place is gone: told, nothing more
        before = len(problems)
        server = Fake()
        server.audience = server.url
        server.queued_until = time.time() + 3600
        child, work = start("queued-lost", server, "", "hold", 12)
        try:
            if not until(lambda: [t for t in child.toasts() if "number 2 in the queue" in t["title"]], 45):
                problems.append(f"queued-lost: no toast with the place: {child.toasts()!r}")
            gone_at = time.time()
            server.gone = True
            lost = lambda: [t for t in child.toasts() if t["kind"] == "warning" and "no longer in the server's queue" in t["title"]]
            if not until(lost, 4):
                problems.append(f"queued-lost: no toast saying the place is gone: {child.toasts()!r}")
            time.sleep(4)
            late = [c for c in server.calls if c[0] > gone_at + 2.5 and c[2].startswith("/seat/")]
            if late:
                problems.append(f"queued-lost: the server was still asked after the place was gone: {[c[1:3] for c in late]!r}")
        finally:
            child.finish(40)
        if child.proc.returncode != 0:
            problems.append(f"queued-lost: the test program exited 0x{child.proc.returncode & 0xffffffff:08x}")
        log_checks("queued-lost", work, [PIN, KEY, *server.tokens, *server.idp_presences], [server.url[7:]])
        server.shutdown()
        server.server_close()
        print("queued-lost".ljust(24), "ok" if len(problems) == before else "FAIL", flush=True)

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

        # ------------------------------------------------------------------ 8. the overlay's routes, in-process
        before = len(problems)
        server = Fake()
        server.audience = server.url
        server.overlay = True
        server.pin_grant = None
        other = "http://127.0.0.1:1/"
        server.idp_invites = [
            {"from": "IdpFriend", "at": int(time.time()), "data": json.dumps({"server": other, "game": "fh3", "inviteId": "x-1",
                                                                              "lobbyKind": "open", "activity": "freeroam"}).encode().hex()},
            {"from": "InviterOne", "at": int(time.time()), "data": json.dumps({"server": server.url, "game": "fh2", "inviteId": "inv-1",
                                                                               "lobbyKind": "open", "activity": "freeroam"}).encode().hex()}]
        child, work = start("overlay", server, "", "overlay", 1)
        err = child.finish(150)
        got = child.values()
        if VERBOSE:
            print("\n".join(l for _, l in child.lines))

        def doc(name):
            p = work / f"{name}.json"
            try:
                return json.loads(p.read_text(encoding="utf-8")) if p.exists() and p.stat().st_size else None
            except ValueError:
                problems.append(f"overlay: {name} is not JSON: {p.read_text(errors='replace')[:200]!r}")
                return None

        def check(cond, what):
            if not cond:
                problems.append(f"overlay: {what}")

        if got.get("first.live") != "1":
            problems.append(f"overlay: launch.c did not go online: {got.get('first.live')!r}")
        v0 = doc("view0") or {}
        check([e["key"] for e in v0.get("entries", [])] == ["game", "lobby"], f"view0 entries {v0.get('entries')!r}")
        check("quit" not in v0.get("game", {}) and v0.get("game", {}).get("name") == "Forza Horizon 2", f"view0 game {v0.get('game')!r}")
        l0 = v0.get("lobby", {})
        check(l0.get("seated") is True and l0.get("inLobby") is False and l0.get("note") and "joinPin" in l0 and "pin" not in l0
              and "invite" not in l0 and "leave" not in l0, f"view0 lobby {l0!r}")
        v1 = doc("view1") or {}
        rows = {r["name"]: r for s in v1.get("friends", {}).get("sections", []) for r in s.get("rows", [])}
        check(set(rows) == {"FriendIn", "FriendAway", "FriendFail", "FriendOff", "FriendSlow"}, f"view1 friends {sorted(rows)!r}")
        check(all(r["pill"]["state"] == "noLobby" and not r["canInvite"] for r in rows.values()), "view1: out of a lobby, every pill is noLobby")
        check(rows.get("FriendIn", {}).get("state") == "Forza Horizon 2" and rows.get("FriendIn", {}).get("xuid") == "2535400000000011"
              and rows.get("FriendIn", {}).get("initials") == "FI" and rows.get("FriendIn", {}).get("disc", "").startswith("#FF"),
              f"view1 FriendIn row {rows.get('FriendIn')!r}")
        t1 = doc("toasts1") or {}
        invites = [t for t in t1.get("toasts", []) if t.get("kind") == "invite"]
        infos = [t for t in t1.get("toasts", []) if t.get("kind") == "info"]
        check(len(invites) == 3 and [t["id"] for t in invites] == ["inv-flaky", "inv-closed", "inv-1"] and invites[0]["invite"]["top"]
              and invites[0]["invite"]["takesY"] and not invites[1]["invite"]["top"] and "InviterTwo" in invites[0]["title"]
              and invites[0]["body"] == "Free Roam" and 0 < invites[0]["expiresInMs"] <= 100000, f"toasts1 invites {invites!r}")
        check(t1.get("suppress") == ["y", "f6", "x", "f7"] and t1.get("text", {}).get("toDecline"), f"toasts1 suppress/text {t1.get('suppress')!r}")
        titles = [t["title"] for t in infos]
        check(any("OtherGamer" in t for t in titles) and any(t.get("body") == "Forza Motorsport 5" for t in infos),
              f"toasts1: no info toast for the other game's invitation: {infos!r}")
        check(any("IdpFriend" in t and "another server" in t for t in titles), f"toasts1: no info toast for another server's invitation: {titles!r}")
        check(not any("InviterOne" in t for t in titles), "toasts1: this server's own invitation, carried by the IdP too, was told again")
        i0 = doc("intent0") or {}
        check(i0.get("seq") == 0 and i0.get("action") == "none", f"intent0 {i0!r}")
        check(got.get("route.pin_bad") == "400" and got.get("route.pin_unknown") == "202" and got.get("route.pin_ok") == "202",
              f"joinPin answers {got.get('route.pin_bad')}/{got.get('route.pin_unknown')}/{got.get('route.pin_ok')}")
        check(any("No lobby has that PIN" in t["title"] and t["kind"] == "warning" for t in (doc("toasts_pin") or {}).get("toasts", [])),
              f"the unknown PIN's refusal was not told: {doc('toasts_pin')!r}")
        i1 = doc("intent1") or {}
        check(i1.get("seq") == 1 and i1.get("action") == "move" and i1.get("via") == "pin" and i1.get("lobbyId") == LOBBY2
              and i1.get("kind") == "private" and i1.get("hostXuid") == HOST and i1.get("game") == "fh2" and i1.get("deadline")
              and i1.get("gameSession") is None, f"intent1 {i1!r}")
        check(server.pin_grant and any(s.get("grant") == server.pin_grant for s in child.seats()),
              "the PIN's seat never reached the seat answer")
        v2 = doc("view2") or {}
        l2 = v2.get("lobby", {})
        check(l2.get("inLobby") and l2.get("kind") == "private" and l2.get("leader") is True and (l2.get("pin") or {}).get("text") == "048 291"
              and (l2.get("invite") or {}).get("enabled") is True and "joinPin" not in l2 and "leave" in l2
              and [p["name"] for p in l2.get("players", [])] == [NAME, "FriendIn"], f"view2 lobby {l2!r}")
        rows2 = {r["name"]: r for s in v2.get("friends", {}).get("sections", []) for r in s.get("rows", [])}
        check(rows2.get("FriendIn", {}).get("pill", {}).get("state") == "inLobby" and rows2.get("FriendAway", {}).get("canInvite") is True
              and rows2.get("FriendOff", {}).get("canInvite") is False, f"view2 pills {[(n, r['pill']['state'], r['canInvite']) for n, r in rows2.items()]!r}")
        waited = int(got.get("route.view_wait.ms", "0"))
        check(2700 <= waited <= 4500 and got.get("route.view_wait") == "200" and (doc("view_wait") or {}).get("seq") == v2.get("seq"),
              f"the page's long poll with nothing new answered after {waited} ms")
        slow, show = int(got.get("route.invite_slow.ms", "9999")), int(got.get("route.show_during.ms", "9999"))
        check(got.get("route.invite_slow") == "202" and slow < 1000 and got.get("route.invite_slow_again") == "409"
              and got.get("route.show_during") == "200" and show < 500 and got.get("route.hide_during") == "200",
              f"a slow invite send: invite {got.get('route.invite_slow')} in {slow} ms, again {got.get('route.invite_slow_again')}, "
              f"show {got.get('route.show_during')} in {show} ms")
        vd = doc("view_during") or {}
        check("invite:FriendSlow" in vd.get("busy", []) and any(r["name"] == "FriendSlow" and r["pill"]["state"] == "sending"
                                                                for s in vd.get("friends", {}).get("sections", []) for r in s["rows"]),
              f"the slow invite is not shown as being sent: {vd.get('busy')!r}")
        check(got.get("route.invite_away") == "202", f"invite_away {got.get('route.invite_away')}")
        carries = [c for c in server.seen("POST", "/identity/v1/invites") if c[4] and c[4].get("to") == ["FriendAway"]]
        if not carries:
            problems.append("overlay: the invite to a friend away from the server was not carried by the Identity Provider")
        else:
            data = json.loads(bytes.fromhex(carries[0][4]["data"]))
            check(carries[0][4].get("game") == "forzamp" and data.get("inviteId") == "sent-FriendAway" and data.get("game") == "fh2"
                  and data.get("lobbyKind") == "private" and data.get("server", "").rstrip("/") == server.url, f"the carry's data {data!r}")
        check(got.get("route.invite_fail") == "202" and server.seen("POST", "/seat/v1/invites/sent-FriendFail/decline"),
              "the invite whose carry failed was not taken back")
        check(got.get("route.invite_stranger") == "404" and got.get("route.create") == "400", "a stranger's invite or createLobby")
        check(not [t for t in (doc("toasts_open") or {}).get("toasts", []) if t.get("kind") == "invite"]
              and (doc("toasts_open") or {}).get("suppress") == [], "the invite toast showed while the page was open")
        t2 = doc("toasts2") or {}
        check(any("Invite sent to FriendAway" in t["title"] for t in t2.get("toasts", [])), f"toasts2: no 'Invite sent' notice: {t2!r}")
        check(any("Couldn't send the invite" in t["title"] and t["kind"] == "warning" for t in t2.get("toasts", [])),
              f"toasts2: the failed carry's refusal was not told: {[t['title'] for t in t2.get('toasts', [])]!r}")
        tf = doc("toasts_flaky") or {}
        check(got.get("route.accept_flaky") == "200" and [t["id"] for t in tf.get("toasts", []) if t["kind"] == "invite"][:1] == ["inv-flaky"]
              and any("Couldn't join the lobby" in t["title"] for t in tf.get("toasts", [])),
              f"an accept that failed for a while lost the invite or told nothing: {[t['id'] + ':' + t['title'] for t in tf.get('toasts', [])]!r}")
        check(got.get("route.decline_flaky1") == "409" and got.get("route.decline_flaky2") == "200",
              f"decline after a blip: {got.get('route.decline_flaky1')} then {got.get('route.decline_flaky2')}")
        tc = doc("toasts_closed") or {}
        check(got.get("route.accept_closed") == "200" and any("That lobby closed" in t["title"] for t in tc.get("toasts", []))
              and "inv-closed" not in [t["id"] for t in tc.get("toasts", [])],
              f"a refused accept: not its code's words, or the invite stayed: {[t['id'] + ':' + t['title'] for t in tc.get('toasts', [])]!r}")
        check(got.get("route.toast_long") == "404", f"an over-long toast id: {got.get('route.toast_long')}")
        wake = int(got.get("route.toasts_wake.ms", "0"))
        check(got.get("route.dismiss") == "200" and 200 <= wake <= 1500, f"the toasts long poll woke after {wake} ms (dismiss {got.get('route.dismiss')})")
        check(got.get("route.toast_gone") == "404" and got.get("route.toast_bad") == "400" and got.get("route.accept") == "200",
              f"toast actions {got.get('route.toast_gone')}/{got.get('route.toast_bad')}/{got.get('route.accept')}")
        check(server.seen("POST", "/seat/v1/invites/inv-1/accept"), "the accept never reached the server")
        i2 = doc("intent2") or {}
        check(i2.get("seq") == 2 and i2.get("action") == "move" and i2.get("via") == "invite" and i2.get("lobbyId") == LOBBY3, f"intent2 {i2!r}")
        i3 = doc("intent3") or {}
        check(got.get("route.leave") == "202" and server.seen("DELETE", "/seat/v1/lobby") and i3.get("seq") == 3
              and i3.get("action") == "leave", f"leave {got.get('route.leave')} intent3 {i3!r}")
        check(got.get("stress.done") == "8" and got.get("stress.bad") == "0", f"threads at once: done {got.get('stress.done')} bad {got.get('stress.bad')}")
        log = log_checks("overlay", work, [PIN, KEY, UDPKEY, LOBBY_PIN, *server.tokens, *server.idp_presences, *server.seat_presences],
                         [server.url[7:]])
        # the child's own launch.c answers intents too (its intents thread, as in a game): the seq 1 intent is answered once,
        # by this script or by launch.c, whichever comes first; the second answer is stale
        check(got.get("route.moved1_again") == "409" and (got.get("route.moved1") == "204" or
              (got.get("route.moved1") == "409" and "4.0: lobby intent answered: " in log)),
              f"the move intent was not answered exactly once: {got.get('route.moved1')} {got.get('route.moved1.body')!r}, "
              f"then {got.get('route.moved1_again')} {got.get('route.moved1_again.body')!r}")
        for line in ("ONLINE: the overlay asks for its page (in-process).", "ONLINE: joined a private lobby with a PIN",
                     "ONLINE: invite sent to FriendAway (through the Identity Provider).", "ONLINE: invite accepted"):
            if line not in log:
                problems.append(f"overlay: log line missing: {line}")
        if any(s in err for s in (PIN, KEY, UDPKEY)):
            problems.append("overlay: a secret reached stderr")
        server.shutdown()
        server.server_close()
        print("overlay".ljust(24), "ok" if len(problems) == before else "FAIL", flush=True)

    if problems:
        print("\n".join(problems))
        print("online_flow_test: FAILED")
        sys.exit(1)
    print("online_flow_test: ok")


main()
