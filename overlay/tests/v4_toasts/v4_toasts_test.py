"""4.0 in-game toasts (the ForzaMP launcher's docs/contracts/LAUNCHER_API.md "In-game toasts"): the overlay against
the launcher's own answers, drawn through the overlay's real Present hook into a D3D12 back buffer and read back.

1. Builds the repository's forzamp-overlay.dll and tests/v4_toasts/toasthost_v4.exe; runs the host's --selftest (the
   answer's parser: escapes, colours, missing and bad fields; the hold: 1.2 s, the let-go first, the drain, a hitch).
2. The launcher's harness (forzamp.exe --demo --shot, its ToastHost as rendered by WPF) writes, for each scene, its screenshot
   and --toasts-json: the exact GET /local/v1/toasts answer its bridge gives for those toasts. A fixture launcher serves that
   answer; the host draws it; both pictures are cropped to the toasts and compared (side by side and a difference image,
   kept in <out>); the mean difference over the pixels the overlay drew must stay under 10 of 255 (what is left is glyph rasterisation:
   ImGui's grayscale coverage against WPF's text renderer, a pixel or two of baseline; the toast kinds against the invites score 21.6,
   the dark theme against the light 164).
3. Hold Y in the game (the DLL's dev hold, as input.cpp's Y): one POST .../demo-invite-1/action {"action":"accept"} after 1.2 s.
4. suppress ["y","f6"] makes the overlay keep Y from the game (takesY); without it, it does not.
5. The long poll: a change of the launcher's answer (seq + 1) reaches the drawn list without a new start (wait=10&seq=N asked).
6. A launcher that refuses the token (401): nothing is drawn, the log says why and never holds a token.

Usage: python -I v4_toasts_test.py <repository root> <ForzaMP launcher root (built: src/ForzaMP.App/bin/Debug)> <out dir>"""
import json, pathlib, subprocess, sys, threading, time

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import common

fork, launcher, out = (pathlib.Path(a).resolve() for a in sys.argv[1:4])
out.mkdir(parents=True, exist_ok=True)
failures = []


def check(ok, what):
    print(("ok   " if ok else "FAIL ") + what)
    if not ok:
        failures.append(what)


dll = common.build_overlay(fork, out / "overlay")
host = common.build_host(fork, out / "host")
r = subprocess.run([str(host), "--selftest"], capture_output=True, text=True)
check(r.returncode == 0, "the host's selftest (parser, hold): " + r.stdout.strip().splitlines()[-1])

exe = launcher / "src/ForzaMP.App/bin/Debug/net10.0-windows/forzamp.exe"
if not exe.exists():
    raise SystemExit(f"build the launcher first: {exe}")

SCENES = {
    # name: (the harness's arguments, the page's background under the toasts)
    "kinds-dark": (["--toast-kinds", "--theme", "dark"], "2A2A2D"),
    "kinds-light": (["--toast-kinds", "--theme", "light"], "EBEBEB"),
    "invites-dark": (["--state", "invites", "--toast", "--theme", "dark"], "2A2A2D"),
}
CROP = (1200, 0, 720, 880)  # the toasts' column at 1920 x 1080 (640 wide, 48 from the right, from 40 down)
fixtures = {}
for name, (args, background) in SCENES.items():
    shot, fixture = out / f"launcher-{name}.png", out / f"fixture-{name}.json"
    run = subprocess.run([str(exe), "--demo", "--shot", str(shot), "--toasts-json", str(fixture), *args], timeout=60)
    check(run.returncode == 0 and shot.exists() and fixture.exists(), f"{name}: the launcher's shot and its answer")
    fixtures[name] = fixture.read_text(encoding="utf-8")
    token = "ab" * 32
    server = common.FixtureLauncher(token, fixtures[name])
    session = out / f"session-{name}.toml"
    common.write_session(session, server.server_address[1], token)
    drawn = out / f"overlay-{name}.png"
    code, log = common.run_host(host, dll, session, drawn, out / f"state-{name}.json", "--wait-toast", 8, "--settle", 700, "--background", background)
    state = json.loads((out / f"state-{name}.json").read_text())
    want = [t["id"] for t in json.loads(fixtures[name])["toasts"]]
    check(code == 0 and [t["id"] for t in state["shown"]] == want, f"{name}: the overlay draws the launcher's list in its order ({len(want)})")
    r = subprocess.run([str(host), "--compare", str(shot), str(drawn), *map(str, CROP), str(out / f"compare-{name}.png"), str(out / f"diff-{name}.png"), background],
                       capture_output=True, text=True)
    mean = float(r.stdout.split("mean ")[1].split(",")[0]) if "mean " in r.stdout else 999
    print("     " + r.stdout.strip())
    check(r.returncode == 0 and mean < 10.0, f"{name}: the overlay's toasts look like the launcher's (mean difference {mean:.2f} < 10 over the drawn pixels: glyph edges)")
    server.shutdown()

# 3 + 4: the hold in the game accepts the top invite once; suppress decides whether Y is kept from the game
token = "cd" * 32
server = common.FixtureLauncher(token, fixtures["invites-dark"])
session = out / "session-hold.toml"
common.write_session(session, server.server_address[1], token)
code, log = common.run_host(host, dll, session, out / "overlay-hold.png", out / "state-hold.json", "--wait-toast", 8, "--settle", 500, "--hold", 1600,
                            "--frames-after", 10)
check("takesY\":true" in log, "suppress [y, f6]: the overlay keeps Y and F6 from the game while the accept toast is up")
check(server.actions == [("demo-invite-1", {"action": "accept"})], f"a 1.6 s hold of Y in the game accepts the top invite once: {server.actions}")
check("demo-invite-1" not in (out / "state-hold.json").read_text(), "the accepted invite slides out at once (it does not wait for the launcher)")
server.shutdown()
plain = json.loads(fixtures["invites-dark"])
plain["suppress"] = []
server = common.FixtureLauncher(token, json.dumps(plain))
common.write_session(session, server.server_address[1], token)
code, log = common.run_host(host, dll, session, out / "overlay-nosuppress.png", out / "state-nosuppress.json", "--wait-toast", 8, "--settle", 300)
check("takesY\":false" in (out / "state-nosuppress.json").read_text(), "without suppress the overlay leaves Y to the game")
server.shutdown()

# 5: the long poll
first = json.loads(fixtures["kinds-dark"])
first["toasts"] = first["toasts"][:1]
server = common.FixtureLauncher(token, json.dumps(first))
common.write_session(session, server.server_address[1], token)
second = json.loads(fixtures["kinds-dark"])
second["seq"] = first["seq"] + 1
second["toasts"] = second["toasts"][:2]
threading.Timer(2.0, lambda: server.set(json.dumps(second))).start()
code, log = common.run_host(host, dll, session, out / "overlay-longpoll.png", out / "state-longpoll.json", "--wait-toast", 8, "--settle", 3500)
state = json.loads((out / "state-longpoll.json").read_text())
check([t["id"] for t in state["shown"]] == ["t1", "t2"] and state["seq"] == second["seq"], "a new answer (seq + 1) reaches the drawn list through the long poll")
check(any(f"wait=10&seq={first['seq']}" in g for g in server.gets) and len(server.gets) <= 4, f"the overlay long-polls on seq: {server.gets}")
server.shutdown()

# 6: a launcher that refuses the token
server = common.FixtureLauncher(token, "{}")
common.write_session(session, server.server_address[1], "wrong")
code, log = common.run_host(host, dll, session, out / "overlay-401.png", out / "state-401.json", "--wait-toast", 4)
check(code == 2 and "refused the session file's token" in log, "a wrong token: nothing is drawn, the log says why (never the token)")
check("ab" * 32 not in log and "cd" * 32 not in log, "no token in the overlay's log")
server.shutdown()

print(f"{'FAILED: ' + str(len(failures)) if failures else 'all passed'}; pictures in {out}")
sys.exit(1 if failures else 0)
