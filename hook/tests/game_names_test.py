"""W8: the hook's shared code names no game (tools/check_game_names.py), with tests/game-names-baseline.txt the offences
still tolerated: the list only shrinks (an offence fixed must leave it; a new one fails). No Windows, no game files.
Usage: python -I tests/game_names_test.py [zig]   (the zig argument of run_all.py is not used)"""
import pathlib, subprocess, sys

hook = pathlib.Path(__file__).resolve().parent.parent
baseline = hook / "tests" / "game-names-baseline.txt"
arguments = ["--baseline", str(baseline)] if baseline.exists() else []
sys.exit(subprocess.run([sys.executable, "-I", str(hook / "tools" / "check_game_names.py"), *arguments]).returncode)
