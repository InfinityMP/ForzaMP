"""4.0 (the ForzaMP launcher's docs/HOOK.md, step 1): the hook's start with the ForzaMP launcher (the test hook).

Builds the test hook and tests/v4_launch_test.c, serves a fake launcher local API
(POST /local/v1/seat, the bearer token of the session file) and a fake gameBase on 127.0.0.1, writes
<work>/data/forzamp/forzamp.toml as the launcher's AzimuthTarget does, and runs one child per case. No game, launcher
or server. Checked:
- no FI_LAUNCH + the session file is a launcher start (cfg 22: PROTOCOL, seat kind 4.0), network proxy, and the map rows
  (FH3's cleartext web services, the FH3 list W1) go in although no server is known yet; without the
  session file the start is offline (network off, no map rows), whatever an old [hook] NetMode or Server says;
- "seated" goes online with the answer's identity (xuid, name: the getters' identity) and gameBase; game requests
  carry X-Fi-Session, X-Fi-Hook and X-Fi-Game;
- a forwarded game request reaches {gameBase}/{original host}/{path} with X-Fi-Session, X-Fi-Game, X-Fi-Hook,
  X-Fh2-Original-Url and X-Fh2-Request-Id, and its answer is the game's;
- serverTime is the FIUP clock; a lobbySeat that appears later (the proxy waiting for it) is fetched within ~1 s and
  becomes the FIUP context and the proxy's endpoint;
- the gameBase's 401 SESSION_NOT_FOUND ends online (no headers after it);
- W1: W-10's "a lobby is pending" follows the seat answer (held 1, none 0, offline 1); a car meet ticket's answer (through
  the net worker) makes the seat asked at once and every second for ~15 s, then every 20 s again, and the seat that
  moved meanwhile becomes the FIUP context; the watch's start and end are logged once each;
- OD-239 8: every session writes the game's Azimuth save row (User_9000000000000) before going online, FH2's and FH3's; a row over unexpected bytes ends the game (0x46490006);
- queued, then seated: online; refused (409), a wrong token (401), no launcher, no session file: offline;
- forzamp.log never holds the session key, the launcher token or the udpKey.

Usage: python tests/v4_launch_test.py <zig>   (V4_LAUNCH_TEST_VERBOSE=1 prints each child's output and log lines)"""
import base64, datetime, http.server, json, os, pathlib, re, subprocess, sys, tempfile, threading, time, uuid

hook = pathlib.Path(__file__).resolve().parent.parent
zig = sys.argv[1]
VERSION = re.search(r'#define MOD_VERSION "([^"]+)"',
                    (hook / "src/core/forzamp_base.h").read_text()).group(1)

KEY = "cd" * 32  # synthetic session key
TOKEN = "ef" * 32  # synthetic launcher token
UDP_KEY = bytes([0xfb, 0xfe, 0xfd] * 10 + [1, 2])  # base64 with "+" and "/"
GRANT = uuid.UUID("11111111-2222-4333-8444-555555555555")
LOBBY = uuid.UUID("0192f0c4-0000-7000-8000-0000000000bb")
GRANT2 = uuid.UUID("66666666-7777-4888-8999-aaaaaaaaaaaa")  # W1: the seat the server gives after a ticket
LOBBY2 = uuid.UUID("0192f0c4-0000-7000-8000-0000000000cc")
XUID, HOST = "2535400000000001", "2535400000000099"
SKEW = -30  # the fake server's clock is 30 s behind this PC
# OD-239 8: FH2's Azimuth save row as written (mov r8, 0x9000000000000; nop x3), on every session whatever its mode
AZIMUTH_SAVE = "49b80000000000000900909090"
AZIMUTH_SAVE_ORIGINAL = "498b0424498bccff50404c8bc0"


def server_time():
    now = datetime.datetime.now(datetime.timezone.utc) + datetime.timedelta(seconds=SKEW)
    return now.strftime("%Y-%m-%dT%H:%M:%S.%fZ")


class Fake(http.server.ThreadingHTTPServer):
    daemon_threads = True

    def handle_error(self, request, client_address):
        pass  # the hook closing its connection at exit

    def __init__(self, handler):
        super().__init__(("127.0.0.1", 0), handler)
        self.seen = []
        self.script = []  # the answers to POST /local/v1/seat, one per call; the last repeats
        self.calls = 0
        self.seat_times = []  # W1: when POST /local/v1/seat came (time.monotonic)
        self.ticket_at = None  # W1: when the gameBase got the game's matchmaking ticket
        threading.Thread(target=self.serve_forever, daemon=True).start()


def seated(game_base, lobby=True, moved=False):
    seat = {"lobbyId": str(LOBBY2 if moved else LOBBY), "game": "fh2", "kind": "open", "activity": "freeroam", "state": "seated",
            "grantId": str(GRANT2 if moved else GRANT), "udpKey": base64.b64encode(UDP_KEY).decode(), "udpEndpoint": "127.0.0.1:8140",
            "hostXuid": HOST, "expiresAt": None}
    return 200, {"state": "seated", "name": "7Dev_Rider-12345", "game": "fh2", "sessionKey": KEY, "gameBase": game_base,
                 "udpEndpoint": "127.0.0.1:8140", "xuid": XUID, "profileId": "synthetic-profile",
                 "serverTime": server_time(), "lobbySeat": seat if lobby else None}


class Handler(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, *args):
        pass

    def answer(self, status, body):
        data = json.dumps(body, ensure_ascii=True).encode() if body is not None else b""
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def do_POST(self):
        self.rfile.read(int(self.headers.get("Content-Length") or 0))
        server = self.server
        server.seen.append(("POST", self.path, dict(self.headers)))
        if "/momatch.xboxlive.com/" in self.path:  # the gameBase: the game's matchmaking ticket (W1)
            server.ticket_at = time.monotonic()
            return self.answer(200, {"ticketStatus": "searching"})
        if self.path != "/local/v1/seat":
            return self.answer(404, None)
        server.seat_times.append(time.monotonic())
        if self.headers.get("Authorization") != "Bearer " + TOKEN:
            return self.answer(401, {"state": "unauthorized"})
        entry = server.script[min(server.calls, len(server.script) - 1)]
        server.calls += 1
        status, body = entry() if callable(entry) else entry
        self.answer(status, body)

    def do_GET(self):  # the gameBase
        server = self.server
        server.seen.append(("GET", self.path, dict(self.headers)))
        if self.path.endswith("/gone"):
            return self.answer(401, {"error": {"code": "SESSION_NOT_FOUND", "message": "gone"}})
        self.answer(200, {"ok": "from the fake gameBase"})


def main():
    problems = []
    with tempfile.TemporaryDirectory() as tmp:
        tmp = pathlib.Path(tmp)
        dlls = {}
        for build in ("v4",):
            dlls[build] = tmp / f"forzamp-{build}.dll"
            subprocess.run([sys.executable, str(hook / "tests" / "test_build.py"), zig, "--build-dir", str(tmp / f"obj-{build}"),
                            "--output", str(dlls[build])], check=True, stdout=subprocess.DEVNULL)
        exe = tmp / "v4_launch_test.exe"
        subprocess.run([zig, "cc", "-target", "x86_64-windows-gnu", "-municode", "-O1", "-Wall", "-Wextra", "-Werror",
                        str(hook / "tests" / "v4_launch_test.c"), "-o", str(exe)], check=True)
        api = Fake(Handler)
        base = Fake(Handler)
        game_base = f"http://127.0.0.1:{base.server_address[1]}"

        def child(name, script, mode="plain", build="v4", port=None, token=TOKEN, toml=True, cfg=None):
            work = tmp / name
            (work / "data" / "forzamp").mkdir(parents=True)
            if cfg:
                (work / "ForzaMP.cfg").write_text(cfg, newline="\r\n")
            if toml:
                # what SessionFiles.Text writes (server, name, launcher, launcher_token, game session lines)
                (work / "data" / "forzamp" / "forzamp.toml").write_text(
                    "# Generated by the ForzaMP launcher. Do not edit; edit client.toml.\n"
                    f'server = "{game_base}"\nname = "7Dev_Rider-12345"\n'
                    f'launcher = "127.0.0.1:{port or api.server_address[1]}"\nlauncher_token = "{token}"\n'
                    f'game = "fh2"\ngame_base = "{game_base}"\nudp_endpoint = "127.0.0.1:8140"\n'
                    f'xuid = "{XUID}"\nprofile_id = "synthetic-profile"\n', newline="\r\n")
            api.script, api.calls = script, 0
            api.seat_times, base.ticket_at = [], None
            base.seen.clear()
            env = {k: v for k, v in os.environ.items() if not k.startswith(("FI_LAUNCH", "FI_DEV_", "FI_OFFLINE"))}
            # cwd: the capture file (forzamp-network.jsonl, net_read_settings(".")) lands in the case's folder, never the tree
            done = subprocess.run([str(exe), str(dlls[build]), str(work), mode], env=env, capture_output=True, text=True,
                                  timeout=120, cwd=work)
            values = {"exit": "0x%08x" % (done.returncode & 0xFFFFFFFF)}
            for line in done.stdout.splitlines():
                key, _, value = line.partition("=")
                if key.endswith(".header"):
                    values.setdefault(key, []).append(value)
                else:
                    values[key] = value
            log = (work / "forzamp.log").read_text(errors="replace") if (work / "forzamp.log").exists() else ""
            if os.environ.get("V4_LAUNCH_TEST_VERBOSE"):
                print(f"--- {name} stdout\n{done.stdout}--- {name} forzamp.log (4.0 / LAUNCH / CFG / LAPI lines)")
                print("\n".join(l for l in log.splitlines() if any(k in l for k in ("4.0", "LAUNCH", "CFG", "LAPI"))))
            for secret in (KEY, TOKEN, base64.b64encode(UDP_KEY).decode(), UDP_KEY.hex()):
                if secret in log or secret in done.stderr:
                    problems.append(f"{name}: a secret reached the log")
            return values, log

        def expect(name, values, key, want):
            if values.get(key) != want:
                problems.append(f"{name}: {key} = {values.get(key)!r}, want {want!r}")

        # 1. seated; the lobby seat only from the second answer (the proxy's wait makes the hook ask again soon)
        name, before = "good", len(problems)
        v, log = child(name, [seated(game_base, lobby=False), lambda: seated(game_base)], mode="seat")
        for key, want in (("cfg", "22"), ("net", "1"), ("map_rows", "1"), ("started", "1"), ("wait", "2"), ("first.live", "1"),
                          ("first.xuid", XUID), ("first.gamertag", "7Dev_Rider-12345"), ("first.server", game_base),
                          ("first.token", KEY), ("endpoint", "127.0.0.1:8140"), ("context", "1"),
                          ("context.version", "1"), ("context.grant", GRANT.hex), ("context.world", LOBBY.hex),
                          ("context.host", HOST), ("context.peer", XUID), ("context.key", UDP_KEY.hex()),
                          ("account_xuid", XUID), ("forward.status", "200"), ("gone.status", "503"),
                          ("after401.live", "0"), ("after401.suspended", "1"), ("after401.headers_len", "0"),
                          ("save_image", "1"), ("save_bytes", AZIMUTH_SAVE)):
            expect(name, v, key, want)
        if "AZIMUTH SAVE: Azimuth save: the profile's container is User_9000000000000" not in log:
            problems.append(f"{name}: the Azimuth save rows were not logged as written")
        want_headers = [f"X-Fi-Session: {KEY}", f"X-Fi-Hook: {VERSION}", "X-Fi-Game: fh2"]
        if v.get("first.header") != want_headers:
            problems.append(f"{name}: headers {v.get('first.header')!r}, want {want_headers!r}")
        if int(v.get("endpoint_ms", "99999")) > 3000:
            problems.append(f"{name}: the lobby seat took {v.get('endpoint_ms')} ms (the hurried ask is every second)")
        if not (SKEW - 1 <= int(v.get("server_offset", "0")) <= SKEW + 1):
            problems.append(f"{name}: the FIUP clock is {v.get('server_offset')} s off this PC's, want serverTime's {SKEW}")
        if not (55 <= int(v.get("context.exp_in", "0")) <= 60):
            problems.append(f"{name}: context expiry in {v.get('context.exp_in')} s, want 55-60")
        if "from the fake gameBase" not in v.get("forward.body", ""):
            problems.append(f"{name}: the game did not get the gameBase's answer: {v.get('forward.body')!r}")
        forwarded = [s for s in base.seen if s[0] == "GET" and "sessions" in s[1]]
        if len(forwarded) != 1:
            problems.append(f"{name}: the gameBase saw {len(forwarded)} forwarded requests, want 1")
        else:
            _, path, h = forwarded[0]
            for key, want in (("X-Fi-Session", KEY), ("X-Fi-Game", "fh2"), ("X-Fi-Hook", VERSION),
                              ("X-Fh2-Original-Url",
                               "https://sessiondirectory.xboxlive.com/serviceconfigs/synthetic/sessions?take=1")):
                if h.get(key) != want:
                    problems.append(f"{name}: forwarded {key} = {h.get(key)!r}, want {want!r}")
            if path != "/sessiondirectory.xboxlive.com/serviceconfigs/synthetic/sessions?take=1":
                problems.append(f"{name}: forwarded to {path!r}, want /<original host>/<path>")
            if not (h.get("X-Fh2-Request-Id") or "").isdigit():
                problems.append(f"{name}: no X-Fh2-Request-Id")
            print(f"  forwarded: GET {game_base}{path}")
            for key in ("X-Fi-Session", "X-Fi-Game", "X-Fi-Hook", "X-Fh2-Original-Url", "X-Fh2-Request-Id"):
                shown = "<64 hex, the seat's sessionKey>" if key == "X-Fi-Session" and h.get(key) == KEY else h.get(key)
                print(f"    {key}: {shown}")
        seat_calls = [s for s in api.seen if s[1] == "/local/v1/seat"]
        if not seat_calls or any(s[2].get("Authorization") != "Bearer " + TOKEN for s in seat_calls[-2:]):
            problems.append(f"{name}: the seat was not asked with the session file's token")
        for line in ("CFG: started by Infinity Launcher", "4.0: online through the hook's seat",
                     "4.0: the FIUP clock is the server's", "4.0: no lobby seat in the launcher's seat answer",
                     "4.0: the launcher's seat answer names a lobby seat", "(401 SESSION_NOT_FOUND)"):
            if line not in log:
                problems.append(f"{name}: log line missing: {line}")
        print(name.ljust(24), "ok" if len(problems) == before else "FAIL", flush=True)

        # 1b. W1: W-10's "a lobby is pending" follows the seat answer: a seat held is 1, none is 0, an offline start 1
        for name, script, want in (("pending-held", [lambda: seated(game_base)], "1"),
                                   ("pending-none", [lambda: seated(game_base, lobby=False)], "0"),
                                   ("pending-offline", [(409, {"state": "refused", "message": "online is off"})], "1")):
            before = len(problems)
            v, log = child(name, script, mode="pending")
            expect(name, v, "pending.before", want)
            print(name.ljust(24), "ok" if len(problems) == before else "FAIL", flush=True)

        # 1c. W1: a car meet ticket's answer makes the seat asked every second for ~15 s, then every 20 s again; the seat the
        # server gives meanwhile (another lobby, another grant) becomes the FIUP context
        name, before = "seat-watch", len(problems)
        v, log = child(name, [lambda: seated(game_base, moved=base.ticket_at is not None)], mode="watch")
        expect(name, v, "pending.before", "1")
        expect(name, v, "ticket.outcome", "1")
        expect(name, v, "ticket.status", "200")
        expect(name, v, "context", "1")
        expect(name, v, "context.grant", GRANT2.hex)
        expect(name, v, "context.world", LOBBY2.hex)
        expect(name, v, "pending.after", "1")
        t0 = base.ticket_at
        if t0 is None:
            problems.append(f"{name}: the gameBase got no matchmaking ticket")
        else:
            during = [t - t0 for t in api.seat_times if t0 <= t <= t0 + 15.5]
            after = [t - t0 for t in api.seat_times if t > t0 + 16.5]
            gaps = [b - a for a, b in zip(during, during[1:])]
            if not during or during[0] > 1.2:
                problems.append(f"{name}: the first seat ask came {during[:1]} s after the ticket, want at once")
            if len(during) < 12 or max(gaps, default=99) > 1.8:
                problems.append(f"{name}: {len(during)} seat asks in the 15 s watch, gaps up to {max(gaps, default=0):.1f} s")
            if after:
                problems.append(f"{name}: seat asks {['%.1f' % a for a in after]} s after the ticket, want none (every 20 s)")
            before_ticket = [t for t in api.seat_times if t < t0]
            if len(before_ticket) > 2:
                problems.append(f"{name}: {len(before_ticket)} seat asks before the ticket, want the start's only")
            print(f"  seat asks after the ticket: {len(during)} in 15 s, none after {16.5} s")
        for line in ("4.0: a matchmaking ticket was answered: the launcher's seat is asked every second for 15 s",
                     "4.0: the seat watch ended: the launcher's seat is asked every 20 s again."):
            if line not in log:
                problems.append(f"{name}: log line missing: {line}")
        if log.count("the launcher's seat is asked every second") != 1:
            problems.append(f"{name}: the watch's start is not logged exactly once")
        print(name.ljust(24), "ok" if len(problems) == before else "FAIL", flush=True)

        # 2. queued twice, then seated
        name, before = "queued-then-seated", len(problems)
        queued = (200, {"state": "queued", "position": 1, "seatsTotal": 10})
        v, log = child(name, [queued, queued, lambda: seated(game_base)])
        expect(name, v, "wait", "2")
        expect(name, v, "first.live", "1")
        if "4.0: the launcher has no seat yet" not in log:
            problems.append(f"{name}: no waiting line")
        print(name.ljust(24), "ok" if len(problems) == before else "FAIL", flush=True)

        # 2b. OD-239 8 (owner, 2026-12-04): the save rows on every session. FH3 writes its own row (vtable slot +0x48) and
        # goes online on User_9000000000000; FH2's rows over unexpected bytes (a build mismatch) end the game before it reads a
        # save (ACCOUNT_EXIT_AZIMUTH_SAVE), never online on another container
        name, before = "save-fh3", len(problems)
        v, log = child(name, [lambda: seated(game_base)], mode="fh3")
        expect(name, v, "game", "FH3")
        expect(name, v, "save_image", "1")
        expect(name, v, "first.live", "1")
        expect(name, v, "save_bytes", AZIMUTH_SAVE)
        expect(name, v, "exit", "0x00000000")
        if log.count("AZIMUTH SAVE: Azimuth save: the profile's container is User_9000000000000") != 1:
            problems.append(f"{name}: FH3's save line is not logged exactly once")
        if "no Azimuth save rows" in log or "REFUSED: the session could not open Azimuth's main save" in log:
            problems.append(f"{name}: FH3 did not write its row")
        print(name.ljust(24), "ok" if len(problems) == before else "FAIL", flush=True)

        name, before = "save-refused", len(problems)
        v, log = child(name, [lambda: seated(game_base)], mode="save-corrupt")
        expect(name, v, "save_image", "1")
        expect(name, v, "exit", "0x46490006")
        if "first.live" in v:
            problems.append(f"{name}: the start went on after the save rows were refused")
        for line in ("AZIMUTH SAVE NOT APPLIED (unexpected bytes, nothing written)",
                     "ACCOUNT: REFUSED: the session could not open Azimuth's main save"):
            if line not in log:
                problems.append(f"{name}: log line missing: {line}")
        print(name.ljust(24), "ok" if len(problems) == before else "FAIL", flush=True)

        # 3. offline starts
        for name, kwargs, why in (
                ("refused", {"script": [(409, {"state": "refused", "message": "online is off in the launcher"})]},
                 "the launcher refused the seat"),
                ("wrong-token", {"script": [lambda: seated(game_base)], "token": "00" * 32}, "refused the session file's token"),
                ("no-launcher", {"script": [lambda: seated(game_base)], "port": 1}, "does not answer")):
            before = len(problems)
            v, log = child(name, **kwargs)
            expect(name, v, "cfg", "22")
            expect(name, v, "map_rows", "1")  # decided at map time, before the seat answer: nothing is forwarded offline
            expect(name, v, "wait", "3")
            expect(name, v, "first.live", "0")
            expect(name, v, "first.headers_len", "0")
            expect(name, v, "save_bytes", AZIMUTH_SAVE_ORIGINAL)  # no session went live: nothing written
            if "4.0 REFUSED: " not in log or why not in log:
                problems.append(f"{name}: no refusal naming {why!r}")
            if name == "refused" and "online is off in the launcher" not in log:
                problems.append(f"{name}: the launcher's message is not logged")
            print(name.ljust(24), "ok" if len(problems) == before else "FAIL", flush=True)

        # 4. no session file: not a launcher start, so offline: the network off and FH3's map rows never go in (the game
        #    keeps its encrypted web services)
        name, before = "no-session-file", len(problems)
        v, log = child(name, [lambda: seated(game_base)], toml=False)
        expect(name, v, "cfg", "0")
        expect(name, v, "net", "0")
        expect(name, v, "map_rows", "0")
        expect(name, v, "started", "0")
        print(name.ljust(24), "ok" if len(problems) == before else "FAIL", flush=True)

        # 4b. an old ForzaMP.cfg naming a server ([hook] NetMode=Proxy, Server), no session file: still offline (there is no
        #     standalone network mode)
        name, before = "old-hook-server", len(problems)
        v, log = child(name, [lambda: seated(game_base)], toml=False,
                       cfg=f"[hook]\nNetMode=Proxy\nServer=http://127.0.0.1:{base.server_address[1]}\n")
        expect(name, v, "cfg", "0")
        expect(name, v, "net", "0")
        expect(name, v, "map_rows", "0")
        print(name.ljust(24), "ok" if len(problems) == before else "FAIL", flush=True)

        api.shutdown()
        base.shutdown()

    if problems:
        print("\n".join(problems))
        print("v4_launch_test: FAILED")
        sys.exit(1)
    print("v4_launch_test: ok")


main()
