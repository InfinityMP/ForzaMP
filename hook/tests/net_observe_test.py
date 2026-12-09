"""Builds tests/net_observe_test.c for Windows and runs it: src/forzamp/net/net_observe.c, the bounded
"NETWORK: answer" lines of matchmaking (momatch.*) and session directory (sessiondirectory.*)
requests (host family, the few safe fields of ticket and session documents, no identity, bounded
scans of malformed, cut and huge bodies, each family's own line budget and its power-of-two counts).
Usage: python tests/net_observe_test.py <zig>
On Linux, FH2_RUN is the command that runs the Windows test program (its words, then the .exe),
e.g. a Proton wine: FH2_RUN="/path/to/Proton/files/bin/wine"."""
import os, pathlib, shlex, subprocess, sys, tempfile

hook = pathlib.Path(__file__).resolve().parent.parent
zig = sys.argv[1]
with tempfile.TemporaryDirectory() as tmp:
    exe = pathlib.Path(tmp) / "net_observe_test.exe"
    subprocess.run([zig, "cc", "-target", "x86_64-windows-gnu", "-O1", "-Wall", "-Wextra", "-Werror",
                    "-Wno-unused-function", str(hook / "tests" / "net_observe_test.c"), "-o", str(exe)], check=True)
    run = shlex.split(os.environ.get("FH2_RUN", ""))
    sys.exit(subprocess.run(run + [str(exe)]).returncode)
