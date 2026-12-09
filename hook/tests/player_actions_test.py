"""OD-193 F-2: the game's PLAYER ACTIONS friend and report items (src/games/fh2/player_actions.c) on a synthetic game
image: guards, writes, labels, items per launcher state, selection, the REPORT reasons, answers and the friends refresh.
Usage: python tests/player_actions_test.py <zig> [<forza_durango_release_final.exe> (read only: every guard accepts it)]
On Linux, FH2_RUN is the command that runs the Windows test program (its words, then the .exe)."""
import os, pathlib, shlex, subprocess, sys, tempfile

hook = pathlib.Path(__file__).resolve().parent.parent
with tempfile.TemporaryDirectory() as tmp:
    exe = pathlib.Path(tmp) / "player_actions_test.exe"
    subprocess.run([sys.argv[1], "cc", "-target", "x86_64-windows-gnu", "-O1", "-Wall", "-Wextra", "-Werror",
                    "-Wno-unused-function", str(hook / "tests" / "player_actions_test.c"), "-o", str(exe)], check=True)
    run = shlex.split(os.environ.get("FH2_RUN", ""))
    sys.exit(subprocess.run(run + [str(exe)] + sys.argv[2:3]).returncode)