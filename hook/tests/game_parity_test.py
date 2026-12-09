"""W8 (per-game modules): the hook's decisions per game stay what they were before its games became modules.

1. Builds tests/game_state_parity.c (pure, game_state.h and the games' state reports) and compares its output, every game's
   POST /local/v1/game/state body over a grid of inputs, with tests/fixtures/game-state-golden.txt.
2. Builds the test hook and tests/game_parity_test.c and compares its output (per game row and the default: the start's,
   the network's and the launcher link's decisions, the capability bits, the state body after the game's inputs moved, and
   the answer to every lobby intent kind for an intent game fh2, fm5, fh3 or none) with tests/fixtures/game-parity-golden.txt.
No game files, no launcher: the lobby intents' answers are kept in the test hook (adapters/forzamp/launch.c).

Usage: python tests/game_parity_test.py <zig> [--write]   (--write: replace the goldens with this build's output; only
when a decision changes on purpose, with the change reviewed in the diff)
On Linux, FH2_RUN is the command that runs the Windows test programs (its words, then the .exe)."""
import difflib, os, pathlib, shlex, subprocess, sys, tempfile

hook = pathlib.Path(__file__).resolve().parent.parent
zig = sys.argv[1]
write = "--write" in sys.argv[2:]
run = shlex.split(os.environ.get("FH2_RUN", ""))
fixtures = hook / "tests" / "fixtures"


def compare(name, output, golden):
    if write:
        golden.write_text(output, encoding="utf-8", newline="\n")
        print(f"{name}: golden written ({len(output.splitlines())} lines)")
        return True
    want = golden.read_text(encoding="utf-8")
    if output == want:
        print(f"{name}: {len(want.splitlines())} lines as before")
        return True
    diff = list(difflib.unified_diff(want.splitlines(), output.splitlines(), golden.name, "now", lineterm="", n=0))
    print(f"{name}: differs from {golden.name}:")
    print("\n".join(diff[:80]))
    return False


ok = True
with tempfile.TemporaryDirectory() as tmp:
    tmp = pathlib.Path(tmp)
    exe = tmp / "game_state_parity.exe"
    subprocess.run([zig, "cc", "-target", "x86_64-windows-gnu", "-O1", "-Wall", "-Wextra", "-Werror", "-Wno-unused-function",
                    "-I", str(hook), str(hook / "tests" / "game_state_parity.c"), "-o", str(exe)], check=True)
    done = subprocess.run(run + [str(exe)], capture_output=True, text=True, timeout=60)
    if done.returncode:
        print(done.stdout[-2000:], done.stderr[-2000:])
        sys.exit(1)
    ok &= compare("state grid", done.stdout.replace("\r\n", "\n"), fixtures / "game-state-golden.txt")

    dll = tmp / "forzamp-test.dll"
    subprocess.run([sys.executable, str(hook / "tests" / "test_build.py"), zig, "--build-dir", str(tmp / "obj"),
                    "--output", str(dll)], check=True, stdout=subprocess.DEVNULL)
    exe = tmp / "game_parity_test.exe"
    subprocess.run([zig, "cc", "-target", "x86_64-windows-gnu", "-O1", "-Wall", "-Wextra", "-Werror",
                    str(hook / "tests" / "game_parity_test.c"), "-o", str(exe)], check=True)
    work = tmp / "work"
    work.mkdir()
    done = subprocess.run(run + [str(exe), str(dll), str(work)], capture_output=True, text=True, timeout=300, cwd=tmp)
    if done.returncode:
        print(done.stdout[-2000:], done.stderr[-2000:])
        sys.exit(1)
    ok &= compare("decisions", done.stdout.replace("\r\n", "\n"), fixtures / "game-parity-golden.txt")
print("game_parity_test: ok" if ok else "game_parity_test: FAILED")
sys.exit(0 if ok else 1)
