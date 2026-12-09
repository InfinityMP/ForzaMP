"""Builds tests/proxy_loopback_test.c (-DFI_V4=1) for Windows and runs it: src/forzamp/proxy.c on the seat route towards a
world on loopback (127.0.0.1:<port> and [::1]:<port>, PLAYER_HOSTED.md 1.3), with a fake engine doing the world's side of FIUP:
proxied, proven (game and hook kinds), forwarded both ways, no self-loop; the OD-253 own-engine path outside the seat route
unchanged. No game, no traffic beyond loopback.
Usage: python tests/proxy_loopback_test.py <zig>
On Linux, FH2_RUN is the command that runs the Windows test program (its words, then the .exe)."""
import os, pathlib, shlex, subprocess, sys, tempfile

hook = pathlib.Path(__file__).resolve().parent.parent
zig = sys.argv[1]
with tempfile.TemporaryDirectory() as tmp:
    exe = pathlib.Path(tmp) / "proxy_loopback_test.exe"
    subprocess.run([zig, "cc", "-target", "x86_64-windows-gnu", "-O1", "-Wall", "-Wextra", "-Werror", "-Wno-unused-function",
                    "-Wno-cast-function-type", "-DFI_V4=1", str(hook / "tests" / "proxy_loopback_test.c"), "-lws2_32",
                    "-o", str(exe)], check=True)
    run = shlex.split(os.environ.get("FH2_RUN", ""))
    sys.exit(subprocess.run(run + [str(exe)], timeout=120).returncode)
