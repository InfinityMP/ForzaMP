"""Every game request reaches the server, on the wire: builds the test hook and
tests/net_tier_test.c for Windows, runs a test server on 127.0.0.1 and sends game requests through
the hook's network layer as several launcher-ticket profiles (W12: there is no Beta account start any more). The tier
changes nothing (OD-140; there are no profile modes, owner 2026-12-04), and the
ticket's save line routes nothing either (OD-239 9, CR-S111: it only says whether the profile has a
cloud save, so the hook keeps no copy of it): the universe (leaderboards and times, rivals, ghosts,
clubs, designs and the storefront, drivatars, gifts, the auction house), the profile syncs
(OnlineProfile.UpdateAll/UpdateAllTables: they feed the drivatars, OD-239 10), the online minimum, the inbox poll, every livery call (shared, owner), the free roam
services, presence, the friends list and the rest of Xbox Live all
go to the server.
They run in a launcher-ticket session (fi_launch_protocol, the ticket's server and session token, no save
line: line=false only means "no cloud save", OD-239 9/10): live, everything above goes to the server with X-Fi-Session (and
never an X-Fh2-Token), the livery calls are noted in forzamp.log with the server's answer, other players' reads go to
the server and a write naming another player's XUID is answered here, 503 (net_answer_foreign, GAME_PLATFORM section 3a).
With the session not live (its token expired, or the handshake ended offline) nothing is sent.
FH3 (the FH3 list W1; T-1109-FH3EO): its web services (gameservices.fh3.forzamotorsport.net/Services.FH3Release/
o.xtsw) take the same redirect as FH2's: its User.Logon, the first call that must work, reaches the server at /<host + path>
with X-Fh2-Original-Url; its CELL telemetry (fh3.rtep.msgamestudios.com, the server answers 200 {}) and inventory.xboxlive.com
(a server stub) are forwarded like every other host, never answered here.
Usage: python tests/net_tier_test.py <zig>
On Linux, FH2_RUN is the command that runs the Windows test program (its words, then the .exe),
e.g. a Proton wine: FH2_RUN="/path/to/Proton/files/bin/wine"."""
import http.server, os, pathlib, shlex, subprocess, sys, tempfile, threading

hook = pathlib.Path(__file__).resolve().parent.parent
zig = sys.argv[1]
FORZA = "https://gameservices.fh2.forzamotorsport.net/Services.FH2Release/o.xtsw"
FH3 = "https://gameservices.fh3.forzamotorsport.net/Services.FH3Release/o.xtsw"


def forza(cls, method, xls=False):
    assembly = "Xls.WebServices" if xls else "Forza.WebServices"
    return f"X-ClassName: {assembly}.{cls}, {assembly}|X-Method: {method}|Content-Type: bin/xtsw"


# The profiles: name -> (tier, session). Every tier sends the same. session: a launcher-ticket start whose
# session is live, expired (ONLINE, the token past its deadline) or offline (the handshake ended offline); the ticket's
# XUID is OWN and its session token TOKEN (net_tier_test.c).
LAUNCHER = {"launcher-vip": ("vip", "live"), "launcher-free": ("free", "live")}
NOT_LIVE = {"launcher-expired": ("vip", "expired"), "launcher-offline": ("free", "offline")}
OWN, OTHER, TOKEN = "2533274790395904", "2533274790395905", "fi-test-session-token"
FROM_SERVER = "7b2266726f6d223a2274686520746573"  # {"from":"the tes (the test server's body)
ANOTHER_PLAYER = b"another player".hex()  # net_answer_foreign's local 503
NO_ACCOUNT = b"no FH2Online account"[:16].hex()  # net_answer_without_profile's local 503
UNIVERSE = (("Scoreboard", "GetRowsAnthem", False), ("Scoreboard", "SubmitScore", False),
            ("Scoreboard", "GetRival", False), ("Scoreboard", "DownloadFile", False),
            ("Scoreboard", "UploadFile", False), ("Storefront", "GetFeaturedPhotos", False),
            ("Storefront", "SearchLiveryFiles", False), ("StorefrontLivery", "Create", False),
            ("CarClub", "GetRecommendedClubs", False), ("Club", "GetClubMembers", True),
            ("Drivatar", "GetDrivatarsForCache", False),
            ("LiveServices", "GetMyFriends", False), ("User", "SetFriends", True),
            ("User", "GetCompareStatsForRelatedUsers", False), ("Gifting", "GetGiftsForUser", False),
            ("Auction", "GetAuctions", False),
            ("OnlineProfile", "UpdateAll", False), ("OnlineProfile", "UpdateAllTables", False),
            ("User", "Logon", False), ("User", "GetPermissionsTable", False),
            ("User", "GetEconomySettings", False), ("User", "GetUserData", True),
            ("Notifications", "RetrieveForUser", True), ("OnlineProfile", "UpdateLivery", False),
            ("ContentVersioning", "CreateVersionedLivery", False),
            ("ContentVersioning", "RetrieveVersionedLiveryById", False),
            ("ContentVersioning", "RemoveReferenceToVersionedLivery", False),
            ("Storefront", "GetLiveriesForDrivatar", False),
            ("Storefront", "GetFeaturedLiveriesForRandomCars", False))
# the livery calls livery_world.c notes with the server's answer in a launcher session (CR-S59; the Storefront lists are
# asked in a loop, so not logged)
LOGGED_LIVERIES = ("OnlineProfile.UpdateLivery", "ContentVersioning.CreateVersionedLivery",
                   "ContentVersioning.RemoveReferenceToVersionedLivery", "ContentVersioning.RetrieveVersionedLiveryById")
# Xbox Live: the friends list and presence (OD-193), the rest of social, other players' reads, free roam:
# (method, url, expected body prefix)
XBOX = [
    ("GET", f"https://social.xboxlive.com/users/xuid({OWN})/people", None),
    ("GET", "https://profile.xboxlive.com/users/me/profile/settings/people/People?settings=Gamertag", None),
    ("GET", f"https://userpresence.xboxlive.com/users/xuid({OWN})/groups/People", None),
    ("GET", f"https://social.xboxlive.com/users/xuid({OWN})/summary", FROM_SERVER),
    ("GET", "https://profile.xboxlive.com/users/me/profile/settings/people/Other", FROM_SERVER),
    ("POST", f"https://userpresence.xboxlive.com/users/xuid({OWN})/devices/current/titles/current", None),
    ("GET", f"https://userpresence.xboxlive.com/users/xuid({OTHER})", None),
    ("POST", "https://profile.xboxlive.com/users/batch/profile/settings", None),
    ("GET", "https://sessiondirectory.xboxlive.com/serviceconfigs/788f0100-a4bc-46c3-b19b-d1001a96545b/"
            "sessiontemplates/defaultTemplate_qos/sessions?private=true", None),
    ("POST", "https://gameserverds.xboxlive.com/titles/1368890819/variants", None),
    ("POST", "https://momatch.xboxlive.com/serviceconfigs/x/hoppers/y", None),
    ("GET", f"https://achievements.xboxlive.com/users/xuid({OWN})/achievements", FROM_SERVER),
    # FH3: its CELL telemetry and the inventory, forwarded (the server answers both)
    ("POST", "https://fh3.rtep.msgamestudios.com/rtep/v1/events", FROM_SERVER),
    ("GET", "https://inventory.xboxlive.com/users/me/inventory", FROM_SERVER),
]
# other players' reads (sent in every session) and writes naming another player (in a launcher session answered here)
OTHER_READS = [
    ("GET", f"https://social.xboxlive.com/users/xuid({OTHER})/summary", FROM_SERVER),
    ("GET", f"https://achievements.xboxlive.com/users/xuid({OTHER})/achievements", FROM_SERVER),
    ("GET", f"https://profile.xboxlive.com/users/batch/profile/settings?xuid={OTHER}", FROM_SERVER),
]
OTHER_WRITES = [
    ("POST", f"https://userpresence.xboxlive.com/users/xuid({OTHER})/devices/current/titles/current"),
    ("PUT", f"https://social.xboxlive.com/users/xuid({OTHER})/people/xuid({OWN})"),
    ("DELETE", f"https://social.xboxlive.com/users/xuid({OTHER})/people/xuid({OWN})"),
    ("POST", f"https://profile.xboxlive.com/users/batch/profile/settings?xuid={OTHER}"),
]

# (profile, method, url, headers, expected status, whether the server sees it, expected body prefix)
CASES = []
for profile in LAUNCHER:
    # the universe, the profile syncs, the online minimum, the inbox poll (OD-121) and every livery call
    # (OD-239 9: shared): all sent, whatever the save line (the launcher's ticket here has none)
    CASES += [(profile, "POST", FORZA, forza(cls, method, xls), 200, True, FROM_SERVER) for cls, method, xls in UNIVERSE]
    CASES.append((profile, "POST", FH3, forza("User", "Logon"), 200, True, FROM_SERVER))
    CASES += [(profile, m, u, "", 200, True, prefix) for m, u, prefix in XBOX + OTHER_READS]
    # a write about another player: answered here, 503 (GAME_PLATFORM section 3a)
    CASES += [(profile, m, u, "", 503, False, ANOTHER_PLAYER) for m, u in OTHER_WRITES]

# A call the server does not serve: the first goes there (404 GAME.NOT_SERVED); its repeat within
# 30 s is answered by the hook with that same answer and never reaches the server.
NOT_SERVED_HEX = "7b22636f6465223a2247414d452e4e4f"  # {"code":"GAME.NO (the first 16 bytes the program prints)
CASES += [
    ("launcher-vip", "POST", FORZA, forza("Scoreboard", "NotServedProbe"), 404, True, NOT_SERVED_HEX),
    ("launcher-vip", "POST", FORZA, forza("Scoreboard", "NotServedProbe"), 404, False, NOT_SERVED_HEX),
]

# A launcher session that is not live: nothing is sent. The game's Forza services get the local "no account" 503
# (net_answer_without_profile), every other request no answer (the game plays offline),
# and a write about another player is still answered here.
for profile in NOT_LIVE:
    CASES += [(profile, "POST", FORZA, forza(cls, method, xls), 503, False, NO_ACCOUNT) for cls, method, xls in UNIVERSE]
    CASES.append((profile, "POST", FH3, forza("User", "Logon"), 503, False, NO_ACCOUNT))
    CASES += [(profile, m, u, "", 0, False, None) for m, u, _ in XBOX + OTHER_READS]
    CASES += [(profile, m, u, "", 503, False, ANOTHER_PLAYER) for m, u in OTHER_WRITES]
# and live again: sent again (a not-live stretch changes nothing after)
CASES += [("launcher-vip", "POST", FORZA, forza("OnlineProfile", "UpdateAll"), 200, True, FROM_SERVER)]
ALL_PROFILES = {**LAUNCHER, **NOT_LIVE}

seen = []
paths = {}  # X-Fh2-Original-Url -> the paths it arrived at
auth = []  # per request at the server, in order: (X-Fi-Session, X-Fi-Hook, X-Fh2-Token)


class Server(http.server.BaseHTTPRequestHandler):
    def answer(self):
        length = int(self.headers.get("Content-Length") or 0)
        if length:
            self.rfile.read(length)
        seen.append(self.headers.get("X-Fh2-Original-Url") or self.path)
        paths.setdefault(seen[-1], set()).add(self.path)
        auth.append((self.headers.get("X-Fi-Session"), self.headers.get("X-Fi-Hook"), self.headers.get("X-Fh2-Token")))
        not_served = self.headers.get("X-Method") == "NotServedProbe"
        body = b'{"code":"GAME.NOT_SERVED","message":"this deployment does not serve that request"}' if not_served \
            else b'{"from":"the test server"}'
        self.send_response(404 if not_served else 200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    do_GET = do_POST = do_PUT = do_DELETE = answer

    def log_message(self, *args):
        pass


server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Server)
threading.Thread(target=server.serve_forever, daemon=True).start()
with tempfile.TemporaryDirectory() as tmp:
    tmp = pathlib.Path(tmp)
    dll = tmp / "forzamp-test.dll"
    subprocess.run([sys.executable, str(hook / "tests" / "test_build.py"), zig, "--build-dir", str(tmp / "obj"),
                    "--output", str(dll)], check=True, stdout=subprocess.DEVNULL)
    exe = tmp / "net_tier_test.exe"
    subprocess.run([zig, "cc", "-target", "x86_64-windows-gnu", "-O1", "-Wall", "-Wextra", "-Werror",
                    str(hook / "tests" / "net_tier_test.c"), "-o", str(exe)], check=True)
    cases = tmp / "cases.tsv"
    cases.write_text("".join(f"{ALL_PROFILES[p][0]},{ALL_PROFILES[p][1]}\t{m}\t{u}\t{h}\n"
                             for p, m, u, h, *_ in CASES))
    run = shlex.split(os.environ.get("FH2_RUN", ""))
    done = subprocess.run(run + [str(exe), str(dll), f"http://127.0.0.1:{server.server_address[1]}", str(cases)],
                          capture_output=True, cwd=tmp)
    server.shutdown()
    lines = done.stdout.decode().replace("\r\n", "\n").splitlines()
    failures = 0
    if len(lines) != len(CASES):
        print("FAIL: the test program answered", len(lines), "of", len(CASES), done.stdout[-400:], done.stderr[-400:])
        sys.exit(1)
    for (profile, method, url, headers, status, reaches, prefix), line in zip(CASES, lines):
        got_status, _, body = line.split(" ", 2)
        if url in (FORZA, FH3):
            what = headers.split("|")[0].split(".")[-1].split(",")[0] + "." + headers.split("|")[1].split(": ")[1]
        else:
            what = url.split("?")[0][:70]
        problems = []
        if int(got_status) != status:
            problems.append(f"status {got_status}, expected {status}")
        if prefix and not body.split(" ")[-1].startswith(prefix):
            problems.append(f"body {body!r}, expected {prefix}...")
        print(f"{profile:16} {method:5} {what:<60} {got_status} {'ok' if not problems else 'FAIL ' + '; '.join(problems)}")
        failures += bool(problems)
    # what reached the test server: each URL as many times as the cases that should send it
    for url in sorted({c[2] for c in CASES}):
        expected = sum(1 for c in CASES if c[2] == url and c[5])
        got = seen.count(url)
        if got != expected:
            print(f"FAIL {url[:80]}: at the server {got} time(s), expected {expected}")
            failures += 1
    # the redirect: the original host and path under the server (FH2's and FH3's web services, FH3's telemetry and inventory)
    for url in (FORZA, FH3, "https://fh3.rtep.msgamestudios.com/rtep/v1/events",
                "https://inventory.xboxlive.com/users/me/inventory"):
        want = {"/" + url.split("://", 1)[1]}
        if paths.get(url) != want:
            print(f"FAIL {url}: arrived at {sorted(paths.get(url, []))}, expected {sorted(want)}")
            failures += 1
    print(f"FH3 User.Logon: {seen.count(FH3)} at the server as {sorted(paths.get(FH3, []))}")
    # the session each request carried: a launcher session's token and hook version, never an X-Fh2-Token (the cases run
    # one at a time, so the server saw them in case order)
    reaching = [c for c in CASES if c[5]]
    for case, (session, hook_version, beta) in zip(reaching, auth):
        wrong = session != TOKEN or not hook_version or beta
        if wrong:
            print(f"FAIL {case[0]} {case[2][:60]}: at the server with X-Fi-Session {session!r}, X-Fi-Hook "
                  f"{hook_version!r}, X-Fh2-Token {'set' if beta else 'none'}")
            failures += 1
    # the livery calls of a live launcher session, noted with the server's answer
    log = (tmp / "forzamp.log").read_text(errors="replace") if (tmp / "forzamp.log").exists() else ""
    for what in LOGGED_LIVERIES:
        got = log.count(f"LIVERY: {what} answered HTTP 200")
        if got != len(LAUNCHER):
            print(f"FAIL forzamp.log: {got} 'LIVERY: {what} answered HTTP 200' line(s), expected {len(LAUNCHER)}")
            failures += 1
    print(f"requests at the test server: {len(seen)}, expected {sum(1 for c in CASES if c[5])} "
          f"(every game request, with or without a save line; "
          f"the tier changes nothing; in a launcher session a write about another player is answered here "
          f"and nothing is sent while the session is not live)")
    print("net_tier_test: ok" if not failures else f"net_tier_test: {failures} failure(s)")
    sys.exit(1 if failures else 0)
