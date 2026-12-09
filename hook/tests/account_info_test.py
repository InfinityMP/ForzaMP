"""Builds tests/account_info_test.c for Windows and runs it: src/forzamp/account.c without the launcher sets no identity
of the hook's and logs once that online is only through the ForzaMP launcher (W12). Also the offline
identity (OD-239 8): it asks for the Azimuth save rows, and a refusal ends the game (one kind of profile, no modes).
Usage: python tests/account_info_test.py <zig>
On Linux, FH2_RUN is the command that runs the Windows test program (its words, then the .exe),
e.g. a Proton wine: FH2_RUN="/path/to/Proton/files/bin/wine"."""
import os, pathlib, shlex, subprocess, sys, tempfile

hook = pathlib.Path(__file__).resolve().parent.parent
zig = sys.argv[1]
with tempfile.TemporaryDirectory() as tmp:
    exe = pathlib.Path(tmp) / "account_info_test.exe"
    subprocess.run([zig, "cc", "-target", "x86_64-windows-gnu", "-O1", "-Wall", "-Wextra", "-Werror",
                    "-Wno-unused-function", "-Wno-cast-function-type", "-I", str(hook),
                    str(hook / "tests" / "account_info_test.c"), "-lws2_32", "-o", str(exe)], check=True)
    run = shlex.split(os.environ.get("FH2_RUN", ""))
    # OD-239 8: an offline start whose save rows are refused ends before it reads a save (ACCOUNT_EXIT_AZIMUTH_SAVE) (the
    # online start's fallback, and Play offline's account_apply_offline); a game with no rows goes on (here to the stub
    # host's identity refusal, ACCOUNT_EXIT_IDENTITY)
    for arg, want in (("azimuth-refused", 0x46490006), ("offline-refused", 0x46490006),
                      ("offline-no-rows", 0x46490005)):
        got = subprocess.run(run + [str(exe), arg]).returncode & 0xFFFFFFFF
        if got != want:
            print(f"account_info_test: {arg} exited 0x{got:08x}, expected 0x{want:08x}")
            sys.exit(1)
    sys.exit(subprocess.run(run + [str(exe)]).returncode)
