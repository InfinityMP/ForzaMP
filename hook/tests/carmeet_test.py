"""Builds tests/carmeet_test.c for Windows and runs it: src/games/fh2/carstate_hook.c and carstate.c
on a synthetic image (headlights and roof read and shown only with the supported ExtraOptions
active: the player's 0.2.98, or ExtraOptions.ForzaMP's 0.6.1+dae2380).
Usage: python tests/carmeet_test.py <zig>
On Linux, FH2_RUN is the command that runs the Windows test program (its words, then the .exe),
e.g. a Proton wine: FH2_RUN="/path/to/Proton/files/bin/wine"."""
import os, pathlib, shlex, subprocess, sys, tempfile

hook = pathlib.Path(__file__).resolve().parent.parent
zig = sys.argv[1]
with tempfile.TemporaryDirectory() as tmp:
    exe = pathlib.Path(tmp) / "carmeet_test.exe"
    subprocess.run([zig, "cc", "-target", "x86_64-windows-gnu", "-O1", "-Wall", "-Wextra", "-Werror",
                    "-Wno-unused-function", "-Wno-cast-function-type", str(hook / "tests" / "carmeet_test.c"),
                    "-o", str(exe)], check=True)
    run = shlex.split(os.environ.get("FH2_RUN", ""))
    sys.exit(subprocess.run(run + [str(exe)]).returncode)
