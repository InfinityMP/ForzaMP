"""Builds tests/profile_exe_test.c (the 4.0 hook's rows, -DFI_V4=1) for Windows and runs it on real game executables, read only
(T-1109-FH3EO, the FH3 list): each one's PE identity selects its src/core/game_profile.h row, and every
patch row of it finds its exact original bytes in the file; FH3's HSTRING IAT slots name WindowsCreateString/DeleteString.
Usage: python tests/profile_exe_test.py <zig> <forza_durango_release_final.exe>...   (FH2, FM5 1.0.0.20, FH3 1.0.125.0)
Each exe is only read: nothing is written to a game folder and nothing is launched.
On Linux, FH2_RUN is the command that runs the Windows test program (its words, then the .exe)."""
import os, pathlib, shlex, subprocess, sys, tempfile

hook = pathlib.Path(__file__).resolve().parent.parent
zig, exes = sys.argv[1], sys.argv[2:]
if not exes:
    sys.exit("usage: profile_exe_test.py <zig> <exe>...")
with tempfile.TemporaryDirectory() as tmp:
    exe = pathlib.Path(tmp) / "profile_exe_test.exe"
    subprocess.run([zig, "cc", "-target", "x86_64-windows-gnu", "-O1", "-Wall", "-Wextra", "-Werror",
                    "-Wno-unused-function", str(hook / "tests" / "profile_exe_test.c"), "-o", str(exe)], check=True)
    run = shlex.split(os.environ.get("FH2_RUN", ""))
    sys.exit(subprocess.run(run + [str(exe), *exes]).returncode)
