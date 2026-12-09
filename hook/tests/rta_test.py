"""Builds tests/rta_test.c for Windows and runs it (the FH3 list W7, the fake RTA websocket):
the 4.0 hook's rta.h (frame parse and reply, the Uri gate), the profile gate (FH3's row only) and rta.c's COM objects on fakes of
Azimuth's. No game files, no network.
Usage: python tests/rta_test.py <zig>
On Linux, FH2_RUN is the command that runs the Windows test program (its words, then the .exe)."""
import os, pathlib, shlex, subprocess, sys, tempfile

hook = pathlib.Path(__file__).resolve().parent.parent
zig = sys.argv[1]
run = shlex.split(os.environ.get("FH2_RUN", ""))
failed = 0
with tempfile.TemporaryDirectory() as tmp:
    for name, flags in (("v4", []),):
        exe = pathlib.Path(tmp) / f"rta_test_{name}.exe"
        subprocess.run([zig, "cc", "-target", "x86_64-windows-gnu", "-O1", "-Wall", "-Wextra", "-Werror",
                        "-Wno-unused-function", "-Wno-cast-function-type", *flags, str(hook / "tests" / "rta_test.c"), "-o", str(exe)],
                       check=True)
        failed |= subprocess.run(run + [str(exe)]).returncode
sys.exit(1 if failed else 0)
