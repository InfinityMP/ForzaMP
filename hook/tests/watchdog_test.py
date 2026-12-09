"""Builds tests/watchdog_test.c for Windows and runs it: src/forzamp/watchdog.c (W-13), the hang
watchdog on a synthetic stall (a thread holding a watched lock across a wait, another waiting for
it, the heartbeat stopped): one dump with every thread's stack and the lock's holder and waiter.
Usage: python tests/watchdog_test.py <zig>
On Linux, FH2_RUN is the command that runs the Windows test program (its words, then the .exe),
e.g. a Proton wine: FH2_RUN="/path/to/Proton/files/bin/wine"."""
import os, pathlib, shlex, subprocess, sys, tempfile

hook = pathlib.Path(__file__).resolve().parent.parent
zig = sys.argv[1]
with tempfile.TemporaryDirectory() as tmp:
    exe = pathlib.Path(tmp) / "watchdog_test.exe"
    subprocess.run([zig, "cc", "-target", "x86_64-windows-gnu", "-O1", "-g", "-Wall", "-Wextra", "-Werror",
                    "-Wno-unused-function", "-Wno-cast-function-type", "-funwind-tables",
                    str(hook / "tests" / "watchdog_test.c"), "-o", str(exe)], check=True)
    run = shlex.split(os.environ.get("FH2_RUN", ""))
    sys.exit(subprocess.run(run + [str(exe)], timeout=120).returncode)
