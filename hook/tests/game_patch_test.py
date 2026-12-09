"""Builds the test hook (forzamp-test.dll) and tests/game_patch_test.c for Windows and runs it
on the player's real azimuth.exe 1.0.4 (OD-143; never an older build) and game executable (read only): every write the hook
makes at start is checked against the bytes it expects, against tests/fi-sites.tsv (declared)
and against tests/eo098-sites.tsv (ExtraOptions 0.2.98's sites, never touched).
Usage: python tests/game_patch_test.py <zig> <azimuth.exe> <Mount folder or game exe> [dump file]
On Linux, FH2_RUN is the command that runs the Windows test program (its words, then the .exe),
e.g. a Proton wine: FH2_RUN="/path/to/Proton/files/bin/wine"."""
import os, pathlib, shlex, subprocess, sys, tempfile

hook = pathlib.Path(__file__).resolve().parent.parent
zig, azimuth, game = sys.argv[1], pathlib.Path(sys.argv[2]), pathlib.Path(sys.argv[3])
if game.is_dir():
    game = game / "forza_durango_release_final.exe"
dump = sys.argv[4] if len(sys.argv) > 4 else None
with tempfile.TemporaryDirectory() as tmp:
    tmp = pathlib.Path(tmp)
    dll = tmp / "forzamp-test.dll"
    subprocess.run([sys.executable, str(hook / "tests" / "test_build.py"), zig, "--build-dir", str(tmp / "obj"),
                    "--output", str(dll)], check=True, stdout=subprocess.DEVNULL)
    exe = tmp / "game_patch_test.exe"
    subprocess.run([zig, "cc", "-target", "x86_64-windows-gnu", "-O1", "-Wall", "-Wextra", "-Werror",
                    str(hook / "tests" / "game_patch_test.c"), "-o", str(exe)], check=True)
    run = shlex.split(os.environ.get("FH2_RUN", ""))
    arguments = [str(dll), str(azimuth), str(game), str(hook / "tests" / "eo098-sites.tsv"),
                 str(hook / "tests" / "fi-sites.tsv")] + ([dump] if dump else [])
    sys.exit(subprocess.run(run + [str(exe)] + arguments).returncode)
