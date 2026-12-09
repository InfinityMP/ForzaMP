"""4.0 (H8, CR-S174): FM5's lobby intents, intent -> GameSessionReady -> POST /local/v1/lobby/moved, for success and failure.

Builds the test hook and tests/fm5_intent_test.c and runs it (no game, no launcher: adapters/games/fm5/session_join.c answers
GameSessionReady as each case says, adapters/forzamp/launch.c keeps the moved answer), then checks forzamp.log holds one line
per step: the intent received, GameSessionReady fired, its result, the moved answer sent.

Usage: python tests/fm5_intent_test.py <zig>
On Linux, FH2_RUN is the command that runs the Windows test programs (its words, then the .exe)."""
import os, pathlib, shlex, subprocess, sys, tempfile

hook = pathlib.Path(__file__).resolve().parent.parent
zig = sys.argv[1]
run = shlex.split(os.environ.get("FH2_RUN", ""))
problems = []
with tempfile.TemporaryDirectory() as tmp:
    tmp = pathlib.Path(tmp)
    dll = tmp / "forzamp-test.dll"
    subprocess.run([sys.executable, str(hook / "tests" / "test_build.py"), zig, "--build-dir", str(tmp / "obj"),
                    "--output", str(dll)], check=True, stdout=subprocess.DEVNULL)
    exe = tmp / "fm5_intent_test.exe"
    subprocess.run([zig, "cc", "-target", "x86_64-windows-gnu", "-O1", "-Wall", "-Wextra", "-Werror",
                    str(hook / "tests" / "fm5_intent_test.c"), "-o", str(exe)], check=True)
    work = tmp / "work"
    work.mkdir()
    done = subprocess.run(run + [str(exe), str(dll), str(work)], capture_output=True, text=True, timeout=120, cwd=tmp)
    print(done.stdout, end="")
    if done.returncode:
        problems.append(f"fm5_intent_test.exe exit {done.returncode}: {done.stderr[-500:]}")
    log = (work / "forzamp.log").read_text(errors="replace") if (work / "forzamp.log").exists() else ""
    want = {
        "4.0: FM5 lobby intent received: a move into a private lobby made in the game (its gameSession named).": 5,
        "4.0: FM5: firing the game's GameSessionReady for the lobby's game session (W7b).": 5,
        "4.0: FM5: GameSessionReady invoked, the game answered S_OK: its Join popup is the player's (started).": 1,
        "4.0: FM5: GameSessionReady invoked, the game refused it (failed).": 1,
        "4.0: FM5: GameSessionReady not invoked: the game added no handler yet (not_ready).": 2,
        "4.0: FM5: GameSessionReady not invoked: no session reference could be made (failed).": 1,
        "4.0: FM5 lobby intent received: a move with no game session to join": 4,
        "4.0: FM5 lobby intent received: a leave": 1,
        "4.0: FM5 lobby intent received: a cancel": 1,
        "4.0: a lobby intent for a game this hook does not move": 1,
        "4.0: lobby intent answered: started": 1,
        "4.0: lobby intent answered: failed": 2,
        "4.0: lobby intent answered: not_ready": 2,
        "4.0: lobby intent answered: manual": 7,
    }
    for line, count in want.items():
        if log.count(line) != count:
            problems.append(f"log: {log.count(line)} x {line!r}, want {count}")
    # the order of one move's steps: received, fired, result, answered
    steps = [log.find(s) for s in ("FM5 lobby intent received: a move into", "firing the game's GameSessionReady",
                                   "GameSessionReady invoked, the game answered S_OK", "lobby intent answered: started")]
    if -1 in steps or steps != sorted(steps):
        problems.append(f"log: one move's steps out of order {steps}")
if problems:
    print("\n".join(problems))
    print("fm5_intent_test: FAILED")
    sys.exit(1)
print("fm5_intent_test: ok")