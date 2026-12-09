"""Builds tests/qos_echo_test.c (-DFI_V4=1) for Windows and runs it (the FH3 list W7): src/forzamp/qos_echo.c's UDP echo on
127.0.0.1 with a real round trip of a 100-byte probe, its log lines, a taken port and the stop. No game, no traffic beyond loopback.
Usage: python tests/qos_echo_test.py <zig>
On Linux, FH2_RUN is the command that runs the Windows test program (its words, then the .exe)."""
import os, pathlib, shlex, subprocess, sys, tempfile

hook = pathlib.Path(__file__).resolve().parent.parent
zig = sys.argv[1]
with tempfile.TemporaryDirectory() as tmp:
    exe = pathlib.Path(tmp) / "qos_echo_test.exe"
    subprocess.run([zig, "cc", "-target", "x86_64-windows-gnu", "-O1", "-Wall", "-Wextra", "-Werror", "-Wno-unused-function",
                    "-Wno-cast-function-type", str(hook / "tests" / "qos_echo_test.c"), "-lws2_32", "-o", str(exe)], check=True)
    run = shlex.split(os.environ.get("FH2_RUN", ""))
    sys.exit(subprocess.run(run + [str(exe)], timeout=120).returncode)
