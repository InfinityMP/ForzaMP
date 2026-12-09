"""Builds tests/fh3_profile_test.c for Windows and runs it (the FH3 list W1): the
4.0 hook's FH3 row (detection by PE identity on a synthetic image, the two provider-factory rows and their guards, all or
nothing, the decision to write them, the game's UDP ports). No game files.
Usage: python tests/fh3_profile_test.py <zig>
On Linux, FH2_RUN is the command that runs the Windows test program (its words, then the .exe)."""
import os, pathlib, shlex, subprocess, sys, tempfile

hook = pathlib.Path(__file__).resolve().parent.parent
zig = sys.argv[1]
run = shlex.split(os.environ.get("FH2_RUN", ""))
failed = 0
with tempfile.TemporaryDirectory() as tmp:
    for name, flags in (("v4", []),):
        exe = pathlib.Path(tmp) / f"fh3_profile_test_{name}.exe"
        subprocess.run([zig, "cc", "-target", "x86_64-windows-gnu", "-O1", "-Wall", "-Wextra", "-Werror",
                        "-Wno-unused-function", *flags, str(hook / "tests" / "fh3_profile_test.c"), "-o", str(exe)],
                       check=True)
        failed |= subprocess.run(run + [str(exe)]).returncode
sys.exit(1 if failed else 0)
