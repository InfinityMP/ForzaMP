"""4.0 in-game overlay page (the ForzaMP launcher's docs/contracts/LAUNCHER_API.md "In-game overlay"): the overlay draws
the launcher's overlay page in the game's own frames, through its real Present hook into a D3D12 back buffer that is read back.

1. Builds the repository's forzamp-overlay.dll and tests/v4_overlay/overlayhost_v4.exe (a scripted stand-in game); runs the
   host's --selftest (the view's parser: the palette, the texts and their defaults, entries, busy, the panes, bad answers).
2. Design: the launcher's harness (forzamp.exe --demo --shot --overlay --overlay-page <entry> --state <state>, its overlay page as
   WPF renders it, with a synthetic picture as the game's frame) writes for each scene its screenshot and --overlay-view-json: the
   exact GET /local/v1/overlay/view answer its GameOverlay gives in that state. A fixture launcher serves that answer; the stand-in
   shows the same picture as its frame, opens the page with LB + RB held (its pad, read through the game's hooked read), moves to
   the same entry and is read back. Side by side and a difference image per scene in <out>/design; the mean difference over the
   whole frame is printed (and must stay under 8 of 255: what is left is glyph rasterisation, the focus ring's turn, the live picture's
   filtering and a pixel or two of baseline).
   Scenes: Lobby as the leader of a private lobby, as a member of one, out of a lobby; Friends (with join requests and requests).
   The header carries the top bar's right side (the view's status): the clock, the network (Wi-Fi 2 and 3 bars, wired, offline) and
   the battery (76 %, 40 % charging, 12 % low, 100 % on the charger), one state per scene; no LIVE badge beside the small picture.
   The live picture is opaque: a frame as FH2 writes it (the 3D scene with alpha 0, a HUD with real alpha), in R10G10B10A2 and
   R8G8B8A8 back buffers, shows its scene and HUD in the Game pane's picture and the Lobby pane's small picture, not the card.
3. The pad (input.cpp's gate, through the game's own read): LB + RB held 1 s opens; while open the game reads an idle pad; B closes
   (the B that closed it is kept from the game until every button is up); then the game reads the pad again.
4. Actions reach the launcher (POST /local/v1/overlay/action), driven by the keyboard (posted to the game's window: arrows, Enter, Esc,
   typed characters, F and X) and the pad: show (the pane), out of a lobby only its note (lobbies are made and found in the game:
   no create, no open list), a leader's kick (asked first), leaveLobby (asked first: Cancel first, then Leave), acceptFriend,
   joinFriend (X) and invite (F = Y) only on a friend the launcher offers them for, addFriend (typed, Enter) and its refusal on the
   note line, the pinned invites (Accept only on the game played's: acceptInvite), quitGame (asked first).
5. The long poll: a new answer (seq + 1) reaches the page without a new start (wait=10&seq=N asked).
6. A launcher that refuses the token (401): the shortcut does not open anything; the log never holds a token.
7. The mouse; 8. the keyboard: while the page is open the game's GetAsyncKeyState / GetKeyState read every key as up (a real key,
   F24, through SendInput), a key down when the page closes stays up for the game until released, then it is the game's again.
9. The columns (owner, 2026-11-24): Invite friend and a gamercard, half the screen wide over the dimmed game, sliding up to the top
   edge. By the hook's entry (fi_overlay_v4_open: the game's Invite friends, PLAYER DETAILS by a lobby player's or a friend's XUID,
   CR-S176; an unknown XUID, your own XUID and your own card answer 0) alone over the game, the game reading an idle pad; from the page (the Lobby pane's Invite Friends, a friend's row). Invite: the
   friends online only, the search filters as typed, X (key and pad) and a tap invite only a friend that can be invited, B and a tap
   beside it close it. Gamercard: Add Friend, Report (the reason, then Send Report asked first), Join, Remove Friend (asked
   first), Remove from Lobby; B back. Screenshots light / dark, en / pt-BR from the launcher's own views, and the launcher's invite
   mode side by side with the Invite column (a different layout: no threshold).
Every process started here is stopped (and checked gone by command line).

Usage: python -I v4_overlay_test.py <repository root> <ForzaMP launcher root (built: src/ForzaMP.App/bin/Debug)> <out dir>"""
import copy, json, pathlib, shutil, subprocess, sys, time

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import overlay_common as oc

fork, launcher, out = (pathlib.Path(a).resolve() for a in sys.argv[1:4])
out.mkdir(parents=True, exist_ok=True)
failures = []
TOKEN = "synthetic-token-overlay"


def check(ok, what):
    print(("ok   " if ok else "FAIL ") + what, flush=True)
    if not ok:
        failures.append(what)


dll = oc.build_overlay(fork, out / "overlay")
host = oc.build_host(fork, out / "host")
r = subprocess.run([str(host), "--selftest"], capture_output=True, text=True)
check(r.returncode == 0, "the host's selftest (the view's parser): " + (r.stdout.strip().splitlines() or ["?"])[-1])

# ---------------------------------------------------------------- 2. design
exe = launcher / "src/ForzaMP.App/bin/Debug/net10.0-windows/forzamp.exe"
if not exe.exists():
    raise SystemExit("build the launcher first: dotnet build " + str(launcher / "src/ForzaMP.App"))
design = out / "design"
design.mkdir(exist_ok=True)
picture = design / "picture.png"
subprocess.run([str(host), "--make-picture", str(picture)], check=True)
# each scene with its header status (the top bar's network and battery: --network, --battery): every icon state once
SCENES = [("lobby-leader", "lobby", "private-lobby", 1, "wifi2", "76"), ("lobby-member", "lobby", "private-guest", 1, "wired", "40c"),
          ("lobby-none", "lobby", "no-lobby", 1, "offline", "12"), ("friends", "friends", "private-lobby", 2, "wifi3", "100p")]
fixtures = {}
for name, page, state, downs, network, battery in SCENES:
    shot, view = design / f"{name}-launcher.png", design / f"{name}.json"
    p = subprocess.run([str(exe), "--demo", "--shot", str(shot), "--overlay", "--overlay-page", page, "--state", state,
                        "--overlay-frame", str(picture), "--overlay-view-json", str(view), "--network", network, "--battery", battery], timeout=60)
    check(p.returncode == 0 and shot.exists() and view.exists(), f"the launcher's harness: {name} (its overlay page and its view)")
    fixtures[name] = view.read_text(encoding="utf-8")
    status = json.loads(fixtures[name]).get("status") or {}
    power = status.get("battery") or {}
    check(status.get("network") == network.rstrip("0123") and status.get("wifiBars") == (int(network[4:]) if network.startswith("wifi") else 0)
          and power.get("percent") == int(battery.rstrip("cp")) and (power.get("charging"), power.get("pluggedIn")) == (battery.endswith("c"), battery.endswith("p")),
          f"{name}: the view's header status is the top bar's ({status})")
    server = oc.FixtureLauncher(TOKEN, fixtures[name])
    session = design / f"{name}.toml"
    oc.write_session(session, server.server_address[1], TOKEN)
    ingame = design / f"{name}-overlay.png"
    script = ";".join(["pad:none:300", 'until:"available":true:10000', "pad:LB+RB:1300", "pad:none:300", 'until:"open":true:3000',
                       "nav:Left"] + ["nav:Down"] * downs + ["wait:900", f"shot:{ingame}"])
    code, log = oc.run_host(host, dll, session, script, "--picture", picture)
    states = oc.states(log)
    check(code == 0 and ingame.exists(), f"the overlay draws {name} in the game's frame (exit {code})")
    if ingame.exists() and shot.exists():
        r = subprocess.run([str(host), "--compare", str(shot), str(ingame), "0", "0", "1920", "1080", str(design / f"{name}-side.png"),
                            str(design / f"{name}-diff.png")], capture_output=True, text=True)
        line = r.stdout.strip()
        mean = float(line.split("mean ")[1].split(",")[0]) if "mean " in line else 99
        print(f"     {name}: {line}")
        check(mean < 8, f"{name}: the overlay's page against the launcher's ({mean:.2f} of 255)")
        # the header's right side alone (the clock, the network, the battery): a misplaced icon is lost in the whole frame's mean
        r = subprocess.run([str(host), "--compare", str(shot), str(ingame), "1300", "30", "560", "80", str(design / f"{name}-header-side.png"),
                            str(design / f"{name}-header-diff.png")], capture_output=True, text=True)
        line = r.stdout.strip()
        mean = float(line.split("mean ")[1].split(",")[0]) if "mean " in line else 99
        print(f"     {name} header: {line}")
        check(mean < 8, f"{name}: the header's clock, network and battery against the launcher's ({mean:.2f} of 255)")
    check(states and states[-1].get("entry") == page and states[-1].get("focus") == f"list:{page}",
          f"{name}: the page is on {page}, the list's entry focused, as the launcher's shot ({states[-1] if states else None})")
    check(server.actions_named("show") and server.actions_named("show")[-1]["args"]["pane"] == page, f"{name}: the launcher is told the pane shown")
    server.shutdown()

# ---------------------------------------------------------------- 2b. the live picture is opaque (FH2: the scene's alpha is 0)
# FH2 writes its 3D scene with alpha 0 and only its HUD with real alpha (Azimuth 1.0.4, R10G10B10A2_UNORM back buffer): the copy
# drawn with its own alpha showed the HUD alone on the card. The host's --hud 1 frame is that (the scene alpha 0, a light HUD box
# opaque), in R10G10B10A2 and R8G8B8A8; the Game pane's picture (960 x 540 at 655.5, 156) and the Lobby pane's small picture
# (288 x 162 at 1500, 156) must show the scene and the HUD as the picture has them. Points: (screen, picture), flat areas.
OPEN = ["pad:none:300", 'until:"available":true:10000', "pad:LB+RB:1300", "pad:none:300", 'until:"open":true:3000']
HUD = (235, 235, 240)
LIVE_POINTS = [("game: sky", (855, 256), (399, 200)), ("game: sky by the sun", (1100, 300), (889, 288)),
               ("game: road", (800, 600), (289, 888)), ("game: HUD", (1430, 621), (1549, 930)),
               ("thumbnail: sky", (1540, 190), (267, 227)), ("thumbnail: road", (1560, 290), (400, 893)),
               ("thumbnail: HUD", (1732, 295), (1547, 927))]


def probe(png, points):
    r = subprocess.run([str(host), "--probe", str(png)] + [f"{x},{y}" for x, y in points], capture_output=True, text=True)
    return [tuple(int(v) for v in l.split()[2:5]) for l in r.stdout.splitlines() if l.startswith("probe ")]


want = probe(picture, [p for _, _, p in LIVE_POINTS])
for fmt in ("r10g10b10a2", "r8g8b8a8"):
    server = oc.FixtureLauncher(TOKEN, fixtures["lobby-leader"])
    session = design / f"live-{fmt}.toml"
    oc.write_session(session, server.server_address[1], TOKEN)
    game_shot, lobby_shot = design / f"live-{fmt}-game.png", design / f"live-{fmt}-lobby.png"
    code, log = oc.run_host(host, dll, session, ";".join(OPEN + ["wait:900", f"shot:{game_shot}", "nav:Left", "nav:Down", "wait:900",
                                                                      f"shot:{lobby_shot}"]), "--picture", picture, "--format", fmt, "--hud", "1")
    server.shutdown()
    check(code == 0 and game_shot.exists() and lobby_shot.exists(), f"{fmt}: the page drawn over a frame whose scene has alpha 0 (exit {code})")
    if not (game_shot.exists() and lobby_shot.exists()):
        continue
    got = probe(game_shot, [s for n, s, _ in LIVE_POINTS if n.startswith("game")]) + probe(lobby_shot, [s for n, s, _ in LIVE_POINTS if n.startswith("thumb")])
    for (name, _, _), expected, seen in zip(LIVE_POINTS, want, got):
        expected = HUD if name.endswith("HUD") else expected
        check(max(abs(a - b) for a, b in zip(expected, seen)) <= 12, f"{fmt}: {name} shows the picture's {expected}, not the card (drawn {seen})")

# ---------------------------------------------------------------- 3 and 4: the pad, the keyboard, the actions (fixtures)
def run(fixture, script, extra=(), answers=None):
    server = oc.FixtureLauncher(TOKEN, fixture)
    if answers:
        server.answers.update(answers)
    session = out / "fixture.toml"
    oc.write_session(session, server.server_address[1], TOKEN)
    code, log = oc.run_host(host, dll, session, script, *extra)
    server.shutdown()
    return code, log, server


# 3. the idle-pad gate: off before, on while open, held until released after B closed it, off again
code, log, srv = run(fixtures["lobby-none"], ";".join([
    "pad:none:300", 'until:"available":true:10000', "gate:A:pass", "gate:Y+LEFT:pass",
    "pad:LB+RB:1300", 'until:"open":true:3000', "gate:MENU:idle", "gate:VIEW:idle", "pad:none:200",
    "pad:B:150", 'until:"open":false:2000', "gate:B:idle", "gate:A+B:idle", "pad:none:300", "gate:A:pass", "gate:X:pass"]))
gates = [l for l in log.splitlines() if l.startswith("gate:")]
check(code == 0 and len(gates) == 8 and all(l.endswith(": ok") for l in gates),
      "the gate: the game reads the pad before, an idle pad while open and until the B that closed it is let go, the pad again after: "
      + " | ".join(gates))

# 4a. out of a lobby: its note, and Join with a PIN where the launcher offers it (4e); without it nothing to press
view = json.loads(fixtures["lobby-none"])
check((view["lobby"].get("joinPin") or {}).get("label") == "Join with a PIN" and view["lobby"].get("pin") is None, "the launcher's view out of a lobby offers Join with a PIN")
view["lobby"]["joinPin"] = None
check("finder" not in view["lobby"] and view["lobby"]["note"].startswith("You're not in a lobby"),
      f"the launcher's view out of a lobby: no finder, its note ({view['lobby'].get('note')!r})")
code, log, srv = run(json.dumps(view), ";".join(OPEN + [
    "key:LEFT", "key:DOWN", "key:RIGHT", "wait:400", f"shot:{out / 'actions-lobby-none.png'}", "key:RETURN", "key:DOWN", "key:RETURN", "wait:400"]))
lobby_states = [s for s in oc.states(log) if s.get("entry") == "lobby"]
check(code == 0 and lobby_states and all(not str(s.get("focus", "")).startswith("lobby.") for s in lobby_states),
      f"out of a lobby the pane has nothing to press ({[s.get('focus') for s in lobby_states][-3:]})")
check(not srv.actions_named("createLobby") and not srv.actions_named("joinLobby") and not srv.actions_named("refreshLobbies"),
      "no createLobby, joinLobby or refreshLobbies is ever sent")
check(srv.actions_named("show") and srv.actions_named("show")[0]["args"]["pane"] == "game", "the page opens on Game (show game first)")

# 4b. the leader: a player's actions (A on a card), Remove from Lobby asked first; Leave Lobby: Cancel first, then Leave
code, log, srv = run(fixtures["lobby-leader"], ";".join(OPEN + [
    "key:LEFT", "key:DOWN", "key:RIGHT", "key:DOWN", "key:RIGHT", 'until:"focus":"lobby.card:Luna":2000', "key:RETURN",
    'until:"card":"Luna":2000', 'until:"columnTop":0:2000', "wait:300", f"shot:{out / 'actions-player.png'}"] + ["nav:Down"] * 9 + [
    'until:"focus":"col.card.kick":2000', "nav:Accept", 'until:"modal":"Remove Luna?":2000', f"shot:{out / 'actions-kick-modal.png'}",
    "nav:Up", "nav:Accept", 'until:"modal":"":2000', "wait:400",
    "key:DOWN", "key:DOWN", "key:DOWN", "key:DOWN", "key:DOWN", "key:DOWN", 'until:"focus":"lobby.leave":3000', "key:RETURN", 'until:"modal":"Leave the lobby?":2000', "key:RETURN", 'until:"modal":"":2000',
    "key:RETURN", 'until:"modal":"Leave the lobby?":2000', "key:UP", "key:RETURN", 'until:"modal":"":2000', "wait:300"]))
check(srv.actions_named("kick") == [{"action": "kick", "args": {"name": "Luna"}}], f"the leader removes a player from their gamercard, asked first: {srv.actions_named('kick')}")
check(any(s.get("column") == "" and s.get("focus") == "lobby.card:Luna" for s in oc.states(log)), "after the kick the gamercard slides away: the page's focus is back on the card")
check(len(srv.actions_named("leaveLobby")) == 1, f"Leave Lobby asked first: Cancel (the first focus) leaves nothing, Leave leaves once ({srv.actions_named('leaveLobby')})")

# 4c. friends: accept a request, X joins a friend, F (Y) invites, a typed gamertag is added (Enter), its refusal on the note line;
# a friend the launcher offers neither (another game's lobby: no join; canInvite false) takes no X and no F
view = json.loads(fixtures["friends"])
friends = next(s for s in view["friends"]["sections"] if s["key"] == "friends")
luna = next(r for r in friends["rows"] if r["name"] == "Luna")
bea = next(r for r in friends["rows"] if r["name"] == "Bea")
check(luna.get("join") and luna["join"]["action"] == "join" and luna["state"] == "FH2 · Free Roam" and bea.get("join") is None and bea["state"] == "FM5 · Race",
      f"the launcher's view: Luna (FH2 free roam) can be joined, Bea (FM5's race lobby) cannot ({luna.get('join')}, {bea.get('join')})")
bea = dict(bea, canInvite=False, showPill=False)
friends["rows"] = [luna, bea]
code, log, srv = run(json.dumps(view), ";".join(OPEN + [
    "key:LEFT", "key:DOWN", "key:DOWN", "key:RIGHT", 'until:"focus":"friends.field":2000', "key:RETURN", "type:Bad Name!", "key:RETURN",
    "wait:200", "key:RETURN", "type:Nova_7", "key:RETURN", "wait:600", f"shot:{out / 'actions-friends-note.png'}",
    "key:DOWN", "key:DOWN", "key:DOWN", "key:DOWN", "wait:300", "state:" + str(out / "friends-focus.json"),
    "key:RETURN", "wait:300", "key:DOWN", 'until:"focus":"friend:Luna":3000', "key:X", "key:F", "wait:600",
    "key:DOWN", 'until:"focus":"friend:Bea":3000', "key:X", "key:F", "wait:600", "key:UP", 'until:"focus":"friend:Luna":3000', "key:RETURN", "wait:500",
    f"shot:{out / 'actions-friend-card.png'}", "key:ESCAPE", "wait:300"]),
    answers={"addFriend": (409, {"state": "refused", "message": "Gamertags are 3 to 15 letters, digits, _ and -."})})
adds = srv.actions_named("addFriend")
check(adds and adds[0]["args"] == {"name": "BadName"} and any(a["args"] == {"name": "Nova_7"} for a in adds),
      f"keyboard typing into Add a friend: only a gamertag's characters are typed; Enter adds ({adds})")
check(srv.actions_named("acceptFriend") or srv.actions_named("allowJoin"), f"A on a request's first button: {srv.actions_named('allowJoin') + srv.actions_named('acceptFriend')}")
check(srv.actions_named("joinFriend") == [{"action": "joinFriend", "args": {"name": "Luna"}}]
      and srv.actions_named("invite") == [{"action": "invite", "args": {"name": "Luna"}}],
      f"X joins and F (Y) invites Luna; on Bea (nothing offered) neither is sent: {srv.actions_named('joinFriend')} {srv.actions_named('invite')}")
check(any(s.get("column") == "card" and s.get("card") == "Luna" for s in oc.states(log)), "A on a friend: their gamercard column")
check(any("Gamertags are 3 to 15" in json.dumps(s) for s in oc.states(log)) or "refused" in log, "a refused add: the launcher's message")

# 4c'. the invites pinned at the top: Accept on the game played's (acceptInvite), only the message on another game's
view = json.loads(fixtures["friends"])
view["friends"]["sections"] = [{"key": "invites", "title": "INVITES · 2", "rows": [
    {"kind": "invite", "id": "inv-here", "name": "Luna", "initials": "L", "disc": "#FF4E8F2D", "note": "invites you to play · Free Roam", "accept": "Accept"},
    {"kind": "invite", "id": "inv-there", "name": "Sofia", "initials": "S", "disc": "#FF8F4E2D",
     "note": "is inviting you to play Forza Motorsport 5 · Private lobby", "accept": ""}]}] + view["friends"]["sections"]
code, log, srv = run(json.dumps(view), ";".join(OPEN + [
    "key:LEFT", "key:DOWN", "key:DOWN", "key:RIGHT", 'until:"focus":"friends.field":2000', "key:DOWN",
    'until:"focus":"req.accept:invite:inv-here":3000', "wait:300", f"shot:{out / 'actions-invites.png'}", "key:RETURN", "wait:500"]))
check(code == 0 and srv.actions_named("acceptInvite") == [{"action": "acceptInvite", "args": {"id": "inv-here"}}],
      f"A on the pinned invite of the game played accepts it: {srv.actions_named('acceptInvite')}")
check(not any("inv-there" in str(s.get("focus", "")) for s in oc.states(log)), "another game's invite has nothing to press (only its message)")

# 4e. Join with a PIN: the number pad, by the pad, the keyboard and the mouse; a private lobby shows its PIN and offers no join
private = json.loads(fixtures["lobby-leader"])["lobby"]
check((private.get("pin") or {}).get("text") == "048 291" and private.get("joinPin") is None, f"a private lobby's view has its PIN and no join ({private.get('pin')})")
PAD = OPEN + ["nav:Left", "nav:Down", "nav:Right", 'until:"focus":"lobby.joinPin":2000', "nav:Accept", 'until:"modal":"Join a private lobby":2000']
code, log, srv = run(fixtures["lobby-none"], ";".join(PAD + [
    # the controller: 1 2 3, X erases the 3, 5, then 6 9 8 on their own keys; the last digit takes the focus to Join
    'until:"focus":"pad.key:1":1000', "nav:Accept", "nav:Right", "nav:Accept", "nav:Right", "nav:Accept", 'until:"padDigits":"3":1000', "nav:X", 'until:"padDigits":"2":1000',
    "nav:Down", "nav:Left", 'until:"focus":"pad.key:5":1000', "nav:Accept", "nav:Right", "nav:Accept", "wait:300", f"shot:{out / 'actions-pin-pad.png'}",
    "nav:Down", "nav:Accept", "nav:Left", "nav:Accept", 'until:"focus":"pad.join":1000', 'until:"padDigits":"6":1000', f"shot:{out / 'actions-pin-full.png'}",
    "nav:Accept", 'until:"modal":"":2000', "wait:400"]))
check(code == 0 and srv.actions_named("joinPin") == [{"action": "joinPin", "args": {"pin": "125698"}}], f"the controller types a PIN and joins: exit {code}, {srv.actions_named('joinPin')}")
check("125698" not in log, "the PIN is in no log")
code, log, srv = run(fixtures["lobby-none"], ";".join(PAD + [
    # the keyboard: letters are no digits, Enter before the sixth digit does nothing, Backspace erases, a seventh digit is not taken
    "type:0a48", 'until:"padDigits":"3":1000', "key:RETURN", "wait:200", 'until:"padDigits":"3":1000', "key:BACK", 'until:"padDigits":"2":1000', "type:82917", 'until:"padDigits":"6":1000',
    "key:RETURN", 'until:"modal":"":2000', "wait:400",
    # the mouse: two keys and Esc: nothing is sent
    "mouse:move:@lobby.joinPin", "mouse:click:@lobby.joinPin", 'until:"padDigits":"0":2000', "mouse:move:@pad.key:7", "mouse:click:@pad.key:7", "mouse:click:@pad.key:0",
    'until:"padDigits":"2":1000', "key:ESCAPE", 'until:"modal":"":2000', 'until:"focus":"lobby.joinPin":1000', "wait:300"]))
check(code == 0 and srv.actions_named("joinPin") == [{"action": "joinPin", "args": {"pin": "048291"}}], f"the keyboard types a PIN; Esc sends nothing: exit {code}, {srv.actions_named('joinPin')}")

# 4d. Quit Game, asked first (the launcher ends the game its own way)
code, log, srv = run(fixtures["lobby-leader"], ";".join(OPEN + [
    "key:RIGHT", 'until:"focus":"game.quit":2000', "key:RETURN", 'until:"modal":"Quit the game?":2000',
    f"shot:{out / 'actions-quit-modal.png'}", "key:UP", "key:RETURN", "wait:500", "key:ESCAPE", 'until:"open":false:2000']))
check(srv.actions_named("quitGame") == [{"action": "quitGame", "args": {}}], f"Quit Game asked first, then quitGame: {srv.actions_named('quitGame')}")
check('"open":false' in log.splitlines()[-1] or any(s.get("open") is False for s in oc.states(log)[-2:]), "Esc on the Game pane closes the page")

# ---------------------------------------------------------------- 5. the long poll
server = oc.FixtureLauncher(TOKEN, fixtures["lobby-none"])
session = out / "longpoll.toml"
oc.write_session(session, server.server_address[1], TOKEN)
proc = subprocess.Popen([str(host), str(dll), "--session", str(session), "--script",
                         ";".join(OPEN + ["key:LEFT", "key:DOWN", 'until:"viewSeq":999:15000', f"shot:{out / 'longpoll.png'}"])],
                        stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
time.sleep(9)
newer = json.loads(fixtures["lobby-none"])
newer["seq"] = 999
newer["lobby"]["subtitle"] = "A new answer"
server.set(json.dumps(newer))
logtext = proc.communicate(timeout=60)[0]
waits = [g for g in server.gets if "wait=10" in g]
check(proc.returncode == 0 and waits, f"a new answer (seq 999) reaches the open page through the long poll ({len(waits)} waiting polls)")
server.shutdown()

# ---------------------------------------------------------------- 6. a refused token
server = oc.FixtureLauncher("another-token", fixtures["lobby-none"])
session = out / "refused.toml"
oc.write_session(session, server.server_address[1], TOKEN)
code, log = oc.run_host(host, dll, session, ";".join(["pad:none:300", "wait:2500", "pad:LB+RB:1300", "pad:none:300", "wait:500"]))
final = oc.states(log)[-1] if oc.states(log) else {}
check(final.get("available") is False and final.get("open") is False and final.get("viewStatus") == 401,
      f"a launcher that refuses the token: the shortcut opens nothing ({final})")
check(TOKEN not in log and "another-token" not in log, "the token is never in the overlay's or the host's output")
server.shutdown()

# ---------------------------------------------------------------- 7. the mouse (as on the launcher's overlay page)
# Posted to the game's window as Windows sends it; the host's own window procedure (the game's, under the overlay's subclass)
# counts what reaches it. The game's cursor state goes through the user32 functions the overlay hooks (ClipCursor, SetCursorPos,
# GetCursorPos), from the host as the game: a clip (the virtual screen less a pixel each side) and a place it had, what it asks
# for while the page is open (recorded, not applied), what it has back at close.
try:
    view = json.loads(fixtures["lobby-leader"])
    code, log, srv = run(json.dumps(view), ";".join([
        "pad:none:300", 'until:"available":true:10000', "cursor:save", "clipis:none", "setcursor:arrow", "gamemouse:none",
        "pad:LB+RB:1300", "pad:none:300", 'until:"open":true:3000',
        # open: the cursor's shape is the page's; the game's SetCursorPos is recorded, not applied, and its GetCursorPos reads that
        "clipis:none", "cursorshape:none", "setcursor:none", "cursor:game:7,5", "cursoris:real:0,0", "cursoris:game:7,5",
        # the pad's page until the mouse moves: then the cursor, the hover, key caps
        'until:"cursor":false:1000', "mouse:move:@game.back", "mouse:move:@game.quit", 'until:"hover":"game.quit":2000',
        'until:"input":"mouse":1000', 'until:"cursor":true:1000', f"shot:{out / 'mouse-hover.png'}",
        # a tap on Quit Game: its question; a tap beside it dismisses it (no quitGame); again, and a tap on Quit
        "mouse:click:@game.quit", 'until:"modal":"Quit the game?":2000', "mouse:move:@modal.action:0", 'until:"hover":"modal.action:0":2000',
        f"shot:{out / 'mouse-modal.png'}", "mouse:click:100,540", 'until:"modal":"":2000', "wait:300", "log:no quit yet",
        "mouse:click:@game.quit", 'until:"modal":"Quit the game?":2000', "mouse:click:@modal.action:0", 'until:"modal":"":2000', "wait:500",
        # a list entry: selected and focused; the A hint goes into the pane; the back button back to the list
        "mouse:click:@list:lobby", 'until:"focus":"list:lobby":2000', "mouse:click:@hint:A", 'until:"focus":"lobby.:2000',
        "mouse:xback:0,0", 'until:"focus":"list:lobby":2000',
        # the pad again: no cursor, no hover
        "nav:Down", 'until:"input":"gamepad":1000', 'until:"cursor":false:1000',
        "gamemouse:none",
        # Back to Game by a tap: closed; the game's clip (none, its last ask), its place (its last SetCursorPos) and shape are back
        "mouse:click:@list:game", 'until:"focus":"list:game":2000', "mouse:click:@game.back", 'until:"open":false:2000',
        "clipis:none", "cursoris:real:7,5", "cursorshape:arrow",
        # closed: a click is the game's
        "mouse:click:300,300", "gamemouse:some",
        # a clip the game had: the page's cursor stays in the game's window (not less), and the clip is put back as it was; a clip
        # the game asks for while the page is open (none, here) is the one it has after
        "cursor:save", "clip:inset", "clipis:inset", "toggle", 'until:"open":true:3000', "clipis:window", "toggle", 'until:"open":false:2000',
        "clipis:inset", "cursoris:real:0,0", "toggle", 'until:"open":true:3000', "clip:none", "clipis:window", "toggle",
        'until:"open":false:2000', "clipis:none", "cursoris:real:0,0", "cursor:restore"]))
    (out / "mouse-cursor.log").write_text(log, encoding="utf-8")
    lines = log.splitlines()
    checks = [l for l in lines if l.split(":")[0] in ("clipis", "cursoris", "setcursor", "gamemouse")]
    check(code == 0 and checks and all(l.endswith(": ok") for l in checks),
          "the mouse is the page's while it is open and the game's state comes back at close (clip, place, shape; no message reaches "
          f"the game while open, a click does after): exit {code}: " + " | ".join(checks))
    states = oc.states(log)
    quits = srv.actions_named("quitGame")
    check(len(quits) == 1, f"a tap on Quit Game asks first; a tap beside the question dismisses it; a tap on Quit sends quitGame once ({quits})")
    check(any(s.get("hover") == "game.quit" and s.get("cursor") and s.get("input") == "mouse" for s in states),
          "the mouse moved: the cursor shows, the stop under it is hovered, the hints are key caps (input mouse)")
    check(any(s.get("entry") == "lobby" and s.get("focus") == "list:lobby" for s in states), "a tap on a list entry selects it (Lobby) and focuses it")
    check(any(s.get("input") == "gamepad" and not s.get("cursor") and s.get("hover") == "" for s in states if s.get("open")),
          "the pad again: the cursor and the hover go")
    check(srv.actions_named("show") and srv.actions_named("show")[-1]["args"]["pane"] == "", "Back to Game by a tap closes the page (show \"\")")

    # the wheel and a drag scroll the pane under the mouse; a tap on a row scrolled into view opens it; a drag never taps
    view = json.loads(fixtures["friends"])
    row = next(r for s in view["friends"]["sections"] if s["key"] == "friends" for r in s["rows"])
    view["friends"]["sections"] = [{"key": "friends", "title": "FRIENDS · 12 ONLINE", "rows": [dict(row, id=f"Rider{i}", name=f"Rider{i}") for i in range(12)]}]
    code, log, srv = run(json.dumps(view), ";".join(OPEN + [
        "mouse:move:1200,800", "mouse:click:@list:friends", 'until:"entry":"friends":2000', "wait:300", "state:" + str(out / "mouse-before-wheel.json"),
        "mouse:wheel/-360:1200,800", "wait:600", "state:" + str(out / "mouse-after-wheel.json"),
        "mouse:wheel/-6000:1200,800", "wait:600", f"shot:{out / 'mouse-wheel.png'}", "mouse:move:@friend:Rider11",
        'until:"hover":"friend:Rider11":2000', "mouse:click:@friend:Rider11", 'until:"card":"Rider11":2000', "key:ESCAPE", 'until:"column":"":2000',
        "wait:300", "state:" + str(out / "mouse-before-drag.json"),
        "mouse:down:1200,600", "mouse:move:1200,650", "mouse:move:1200,800", "mouse:move:1200,900", "mouse:up:1200,900", "wait:600",
        "state:" + str(out / "mouse-after-drag.json")]))
    (out / "mouse-scroll.log").write_text(log, encoding="utf-8")
    offset = lambda name: json.loads((out / name).read_text()).get("scroll", {}).get("friends", -1) if (out / name).exists() else -1
    before, after, held, dragged = (offset(n) for n in ("mouse-before-wheel.json", "mouse-after-wheel.json", "mouse-before-drag.json", "mouse-after-drag.json"))
    check(code == 0 and before == 0 and 200 <= after <= 260, f"the wheel scrolls the pane under the mouse (3 notches, 80 a notch: {before} -> {after})")
    cards = [s.get("card") for s in oc.states(log) if s.get("card")]
    check(cards and set(cards) == {"Rider11"} and not any(s.get("modal") for s in oc.states(log)),
          f"a tap on a row scrolled into view opens it (its gamercard); the drag after it taps nothing ({sorted(set(cards))})")
    check(held > after and 250 <= held - dragged <= 350, f"a drag of 300 moves the pane with the pointer ({held} -> {dragged})")
finally:
    import ctypes
    ctypes.windll.user32.ClipCursor(None)  # whatever happened above, the developer's cursor is free

# ---------------------------------------------------------------- 8. the keyboard: the game reads every key as up while the page is open
F24 = "87"  # a real key no program uses (SendInput): GetAsyncKeyState, which Azimuth polls, sees it as a keyboard's
try:
    code, log, srv = run(fixtures["lobby-leader"], ";".join([
        "pad:none:300", 'until:"available":true:10000',
        f"realkey:down:{F24}", f"keyis:{F24}:down", f"realkey:up:{F24}", f"keyis:{F24}:up",           # closed: the game's
        "pad:LB+RB:1300", "pad:none:300", 'until:"open":true:3000',
        f"realkey:down:{F24}", f"keyis:{F24}:up", "keyis:0D:up", "keyis:28:up", f"realkey:up:{F24}",  # open: every key up
        "key:LEFT", "key:DOWN", "key:DOWN", 'until:"focus":"list:friends":2000',                                     # the page's own keys still work
        f"realkey:down:{F24}", "pad:B:150", 'until:"open":false:2000', "pad:none:300", f"keyis:{F24}:up",  # down at close: kept
        f"realkey:up:{F24}", f"keyis:{F24}:up", f"realkey:down:{F24}", f"keyis:{F24}:down", f"realkey:up:{F24}", f"keyis:{F24}:up"]))
    (out / "keyboard.log").write_text(log, encoding="utf-8")
    keyis = [l for l in log.splitlines() if l.startswith("keyis:")]
    check(code == 0 and len(keyis) == 9 and all(l.endswith(": ok") for l in keyis),
          "the keyboard: the game reads a key before, every key as up while the page is open (the page still navigates), a key down at "
          f"close stays up until released, then the game's again: exit {code}: " + " | ".join(keyis))
finally:
    import ctypes
    ctypes.windll.user32.keybd_event(0x87, 0, 2, 0)  # F24 up, whatever happened above

# ---------------------------------------------------------------- 9. the columns (owner, 2026-11-24): Invite friend and a gamercard
# Half the screen wide, centred over the dimmed game, sliding up from below to the screen's top edge; opened by the hook's entry
# (fi_overlay_v4_open: the game's Invite friends, PLAYER DETAILS) alone over the game, or from the page (the Lobby pane's Invite
# Friends, a lobby card, a friend). The private-lobby view: Bea (FM5 race) can be invited, Kai is Invited, Luna In lobby, Sofia
# Inviting…, Rin Can't join; offline friends are not listed. Shellshock is a lobby player who is not a friend.
cols = out / "columns"
cols.mkdir(exist_ok=True)
view = json.loads(fixtures["friends"])
online = [r["name"] for s in view["friends"]["sections"] if s["key"] == "friends" for r in s["rows"] if r["presence"] != "offline"]
offline = [r["name"] for s in view["friends"]["sections"] if s["key"] == "friends" for r in s["rows"] if r["presence"] == "offline"]
check(view["friends"]["invite"].get("search") == "Search by gamertag" and view["friends"]["card"].get("add") == "Add Friend"
      and view["text"].get("select") == "Select" and view.get("report", {}).get("reasons"),
      f"the launcher's view carries the columns' texts and Report's reasons ({view['friends']['invite'].get('search')!r}, {view.get('report', {}).get('enabled')})")
reasons = view["report"]["reasons"]

# 9a. the game's Invite friends (the hook's entry): alone over the game; it slides up to the top; the game reads an idle pad (MENU
# and VIEW: buttons the column has no use for; A and X would act in it); the
# first friend that can be invited is focused with (X) Invite; X (the key and the pad) invites; on Kai (Invited) X does nothing;
# the search filters as it is typed; B closes the overlay with it
code, log, srv = run(json.dumps(view), ";".join([
    "pad:none:300", 'until:"available":true:10000', "open:invite=1", "state:" + str(cols / "invite-sliding.json"), 'until:"column":"invite":2000',
    'until:"columnTop":0:3000', "wait:200", f"shot:{cols / 'invite-hook.png'}", "gate:MENU:idle", "gate:VIEW:idle",
    'until:"focus":"col.inv:Bea":2000', "key:X", "nav:X", "wait:300", "nav:Down", 'until:"focus":"col.inv:Kai":2000', "key:X", "nav:X", "wait:300",
    "key:UP", "key:UP", 'until:"focus":"col.search":2000', "key:RETURN", 'until:"editing":"col.search":2000', "type:so", "wait:200",
    "state:" + str(cols / "invite-search.json"), f"shot:{cols / 'invite-search.png'}", "key:RETURN", "wait:200",
    "key:DOWN", 'until:"focus":"col.inv:Sofia":2000', "key:UP", "key:RETURN", "key:BACK", "key:BACK", "key:RETURN", "wait:200",
    "state:" + str(cols / "invite-cleared.json"), "nav:Back", 'until:"open":false:3000', "pad:none:300", "gate:A:pass"]))
(cols / "invite-hook.log").write_text(log, encoding="utf-8")
states = oc.states(log)
sliding = json.loads((cols / "invite-sliding.json").read_text()) if (cols / "invite-sliding.json").exists() else {}
check(code == 0 and sliding.get("column") == "invite" and sliding.get("columnTop", 0) > 0 and any(s.get("columnTop") == 0 for s in states),
      f"the game's Invite friends opens the Invite column alone over the game; it slides up from below and reaches the top "
      f"(top {sliding.get('columnTop')} px just after, then 0): exit {code}")
check(all(l.endswith(": ok") for l in log.splitlines() if l.startswith(("gate:", "open:"))) and "open: invite  -> 1: ok" in log,
      "fi_overlay_v4_open answers 1; the game reads an idle pad while the column is up, the pad again after B: "
      + " | ".join(l for l in log.splitlines() if l.startswith(("gate:", "open:"))))
check(srv.actions_named("invite") == [{"action": "invite", "args": {"name": "Bea"}}] * 2,
      f"X (the key, then the pad) invites the focused friend that can be invited (Bea, twice); on Kai (Invited) nothing: {srv.actions_named('invite')}")
cstops = lambda s: [x["id"] for x in s.get("stops", []) if x["id"].startswith("col.inv:")]
first = next((s for s in states if s.get("column") == "invite" and cstops(s)), {})
check(sorted(n[8:] for n in cstops(first)) == sorted(online) and not any(f"col.inv:{n}" in cstops(first) for n in offline),
      f"the list: the friends online ({sorted(online)}), the offline ones not listed ({offline}): {cstops(first)}")
searched = json.loads((cols / "invite-search.json").read_text()) if (cols / "invite-search.json").exists() else {}
cleared = json.loads((cols / "invite-cleared.json").read_text()) if (cols / "invite-cleared.json").exists() else {}
check(searched.get("search") == "so" and cstops(searched) == ["col.inv:Sofia"] and sorted(cstops(cleared)) == sorted(f"col.inv:{n}" for n in online),
      f"the search filters by gamertag as it is typed ('so': {cstops(searched)}); emptied, every friend again ({len(cstops(cleared))})")
check(any(s.get("open") is False for s in states[-3:]) and srv.actions_named("show")[-1]["args"]["pane"] == "",
      "B on the column opened over the game closes the overlay (show \"\")")

# 9b. from the page: the Lobby pane's Invite Friends opens the column over the page; B slides it away, back to the button
code, log, srv = run(fixtures["lobby-leader"], ";".join(OPEN + [
    "key:LEFT", "key:DOWN", "key:RIGHT", 'until:"focus":"lobby.invite":2000', "key:RETURN", 'until:"column":"invite":2000',
    'until:"columnTop":0:3000', "wait:200", f"shot:{cols / 'invite-page.png'}", "key:ESCAPE", 'until:"column":"":2000', "wait:200"]))
states = oc.states(log)
check(code == 0 and states and states[-1].get("open") and states[-1].get("focus") == "lobby.invite" and states[-1].get("entry") == "lobby",
      f"the Lobby pane's Invite Friends opens the Invite column; Esc slides it away and the page is back on the button ({states[-1] if states else None})")

# 9c. a gamercard by the hook's entry (PLAYER DETAILS, which names the player by XUID only): Shellshock (a lobby player, not a
# friend, by the roster's XUID): Add Friend (befriend), Report (the reason, then Send Report asked
# first); then Kai (a friend not in the lobby, by the friends list's XUID for the game, CR-S176) opens his. A XUID the view does not
# know, your own XUID and your own card do not open (the game shows its own card). The XUIDs are synthetic, added to the view.
last = len(reasons)
xview = copy.deepcopy(view)
XUIDS, FRIEND_XUIDS = {}, {}  # the lobby's players; the friend rows (a friend in the lobby too has the same XUID in both)
for i, p in enumerate(xview["lobby"]["players"]):
    p["xuid"] = XUIDS[p["name"]] = f"25350000000001{i:02d}"
for i, r in enumerate(r for s in xview["friends"]["sections"] for r in s["rows"] if r["kind"] == "friend"):
    r["xuid"] = FRIEND_XUIDS[r["name"]] = XUIDS.get(r["name"], f"25350000000002{i:02d}")
alex = next((p for p in xview["lobby"]["players"] if p.get("you")), {})
check(alex.get("name") == "Alex" and "Shellshock" in XUIDS and "Kai" in FRIEND_XUIDS and "Kai" not in XUIDS,
      f"the fixture: Alex (you) and Shellshock in the lobby, Kai a friend outside it ({sorted(XUIDS)}, {sorted(FRIEND_XUIDS)})")
code, log, srv = run(json.dumps(xview), ";".join([
    "pad:none:300", 'until:"available":true:10000', "open:xuid:2535000000000099=0", f"open:xuid:{XUIDS['Alex']}=0", "open:card:Alex=0",
    f"open:xuid:{XUIDS['Shellshock']}=1",
    'until:"card":"Shellshock":2000', 'until:"columnTop":0:3000', 'until:"focus":"col.card.friend":2000', "wait:200",
    f"shot:{cols / 'card-hook.png'}", "nav:Accept", "wait:300",
    "nav:Down", 'until:"focus":"col.card.report":2000', "nav:Accept", 'until:"modal":"' + view["report"]["what"] + '":2000',
    f"shot:{cols / 'card-report-reasons.png'}", "nav:Up", "nav:Accept", 'until:"modal":"' + view["report"]["title"] + '":2000',
    f"shot:{cols / 'card-report-confirm.png'}", "nav:Accept", 'until:"modal":"":2000', "nav:Accept",
    'until:"modal":"' + view["report"]["what"] + '":2000', "nav:Up", "nav:Accept", 'until:"modal":"' + view["report"]["title"] + '":2000',
    "nav:Up", "nav:Accept", 'until:"modal":"":2000', "wait:300", "nav:Back", 'until:"open":false:3000',
    f"open:xuid:{FRIEND_XUIDS['Kai']}=1", 'until:"card":"Kai":2000', 'until:"columnTop":0:3000', "wait:200",
    f"shot:{cols / 'card-hook-friend.png'}", "nav:Back", 'until:"open":false:3000', "open:xuid:2535000000000099=0"]))
(cols / "card-hook.log").write_text(log, encoding="utf-8")
opens = [l for l in log.splitlines() if l.startswith("open:")]
check(code == 0 and all(l.endswith(": ok") for l in opens) and len(opens) == 6
      and "open: xuid 2535000000000099 -> 0: ok" in log and f"open: xuid {XUIDS['Alex']} -> 0: ok" in log and "open: card Alex -> 0: ok" in log
      and f"open: xuid {XUIDS['Shellshock']} -> 1: ok" in log and f"open: xuid {FRIEND_XUIDS['Kai']} -> 1: ok" in log,
      "PLAYER DETAILS: an unknown XUID, your own XUID and your own card answer 0 (the game shows its card); a lobby player's XUID and a "
      "friend's XUID open (1): " + " | ".join(opens))
check(any(s.get("column") == "card" and s.get("card") == "Shellshock" for s in oc.states(log))
      and any(s.get("column") == "card" and s.get("card") == "Kai" for s in oc.states(log)),
      "the XUIDs open the right gamercards: Shellshock's (the roster's XUID), Kai's (the friends list's)")
check(srv.actions_named("befriend") == [{"action": "befriend", "args": {"name": "Shellshock"}}] and not srv.actions_named("mute"),
      f"Add Friend befriends; no voice row (no mute): {srv.actions_named('befriend')} {srv.actions_named('mute')}")
check(srv.actions_named("report") == [{"action": "report", "args": {"name": "Shellshock", "reason": reasons[-1]["code"]}}],
      f"Report: the reason picked, then Send Report asked first (Cancel first sends nothing; then Send): {srv.actions_named('report')} ({last} reasons)")

# 9d. a friend's gamercard from the page (Friends, A on Luna): Join, Remove Friend asked first (Cancel, then Remove); B back to the row
only_friends = copy.deepcopy(view)
only_friends["friends"]["sections"] = [s for s in only_friends["friends"]["sections"] if s["key"] == "friends"]
code, log, srv = run(json.dumps(only_friends), ";".join(OPEN + [
    "key:LEFT", "key:DOWN", "key:DOWN", "key:RIGHT", 'until:"focus":"friends.field":2000'] + ["key:DOWN"] * 3 + [
    'until:"focus":"friend:Luna":3000', "key:RETURN", 'until:"card":"Luna":2000', 'until:"columnTop":0:3000', "wait:200",
    f"shot:{cols / 'card-page.png'}", 'until:"focus":"col.card.join":2000', "nav:Accept", "wait:200"] + ["nav:Down"] * 9 + [
    "nav:Up", 'until:"focus":"col.card.remove":2000', "nav:Accept", 'until:"modal":"' + view["friends"]["card"]["removeTitle"] + '":2000',
    f"shot:{cols / 'card-remove.png'}", "nav:Accept", 'until:"modal":"":2000', "nav:Accept", 'until:"modal":"' + view["friends"]["card"]["removeTitle"] + '":2000',
    "nav:Up", "nav:Accept", 'until:"modal":"":2000', "wait:200", "nav:Back", 'until:"column":"":2000', "wait:200"]))
(cols / "card-page.log").write_text(log, encoding="utf-8")
states = oc.states(log)
check(srv.actions_named("joinFriend") == [{"action": "joinFriend", "args": {"name": "Luna"}}]
      and srv.actions_named("removeFriend") == [{"action": "removeFriend", "args": {"name": "Luna"}}],
      f"a friend's gamercard: Join; Remove Friend asked first (Cancel sends nothing): {srv.actions_named('joinFriend')} {srv.actions_named('removeFriend')}")
check(states and states[-1].get("focus") == "friend:Luna" and states[-1].get("open"), f"B: back on the friend's row ({states[-1].get('focus') if states else None})")

# 9e. the mouse: a tap on a friend that can be invited invites; the hover; a tap beside the column slides it away
code, log, srv = run(json.dumps(view), ";".join([
    "pad:none:300", 'until:"available":true:10000', "open:invite=1", 'until:"columnTop":0:3000', "mouse:move:@col.inv:Kai", "mouse:move:@col.inv:Bea",
    'until:"hover":"col.inv:Bea":2000', 'until:"cursor":true:1000', f"shot:{cols / 'invite-mouse.png'}", "mouse:click:@col.inv:Bea", "wait:300",
    "mouse:click:@col.inv:Kai", "wait:300", "mouse:click:100,540", 'until:"open":false:3000']))
check(srv.actions_named("invite") == [{"action": "invite", "args": {"name": "Bea"}}] and any(s.get("hover") == "col.inv:Bea" for s in oc.states(log)),
      f"the mouse: the row under it is hovered; a tap invites Bea (Kai, Invited: nothing); a tap beside the column closes it: {srv.actions_named('invite')}")

# 9f. the look: light and dark, English and Portuguese (the launcher's view in each), both columns; and the launcher's own invite mode
# (its overlay page's friends list in invite mode, the nearest it has) side by side with the Invite column
for theme in ("light", "dark"):
    for locale in ("en", "pt-BR"):
        tag = f"{theme}-{locale}"
        shot, vj = cols / f"launcher-invite-{tag}.png", cols / f"view-{tag}.json"
        p = subprocess.run([str(exe), "--demo", "--shot", str(shot), "--overlay", "--overlay-page", "friends", "--state", "private-lobby",
                            "--invite-mode", "--theme", theme, "--locale", locale, "--overlay-frame", str(picture), "--overlay-view-json", str(vj)], timeout=60)
        check(p.returncode == 0 and vj.exists(), f"{tag}: the launcher's harness (its invite mode and its view)")
        if not vj.exists():
            continue
        v = json.loads(vj.read_text(encoding="utf-8"))
        invite, card = cols / f"invite-{tag}.png", cols / f"card-{tag}.png"
        code, log, srv = run(json.dumps(v), ";".join([
            "pad:none:300", 'until:"available":true:10000', "open:invite=1", 'until:"columnTop":0:3000', "wait:300", f"shot:{invite}",
            "nav:Back", 'until:"open":false:3000', "open:card:Luna=1", 'until:"columnTop":0:3000', "wait:300", f"shot:{card}", "nav:Back",
            'until:"open":false:3000']), ("--picture", picture))
        check(code == 0 and invite.exists() and card.exists(), f"{tag}: the Invite column and Luna's gamercard drawn ({invite.name}, {card.name})")
        if locale == "pt-BR":
            check(v["friends"]["invite"]["search"] == "Buscar por gamertag" and v["text"]["select"] == "Selecionar", f"{tag}: the view's texts are Portuguese")
        if shot.exists() and invite.exists():
            r = subprocess.run([str(host), "--compare", str(shot), str(invite), "0", "0", "1920", "1080", str(cols / f"design-invite-{tag}-side.png"),
                                str(cols / f"design-invite-{tag}-diff.png")], capture_output=True, text=True)
            print(f"     {tag} invite against the launcher's invite mode (a different layout; side by side only): {r.stdout.strip()}")

left = oc.leftovers(out)
check(not left, f"no process of this test is left ({left})")
print(f"{'FAILED: ' + str(len(failures)) if failures else 'all passed'}; pictures and logs in {out}")
sys.exit(1 if failures else 0)
