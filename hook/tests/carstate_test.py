"""Builds tests/carstate_test.c for Windows and runs it: src/games/fh2/carstate_hook.c and carstate.c
on a synthetic image (headlights and roof read and shown only with the supported ExtraOptions
active: the player's 0.2.98, or ExtraOptions.ForzaMP's 0.6.1+dae2380). Built twice: the hook alone and
the ExtraOptions.ForzaMP build (FI_EO_BUILD), whose start line names that build.
Usage: python tests/carstate_test.py <zig>
On Linux, FH2_RUN is the command that runs the Windows test program (its words, then the .exe),
e.g. a Proton wine: FH2_RUN="/path/to/Proton/files/bin/wine"."""
import os, pathlib, shlex, subprocess, sys, tempfile

hook = pathlib.Path(__file__).resolve().parent.parent
zig = sys.argv[1]
failed = 0
with tempfile.TemporaryDirectory() as tmp:
    run = shlex.split(os.environ.get("FH2_RUN", ""))
    for name, defines in (("hook", []), ("extraoptions-forzamp", ["-DFI_EO_BUILD=1"])):
        exe = pathlib.Path(tmp) / f"carstate_test_{name}.exe"
        subprocess.run([zig, "cc", "-target", "x86_64-windows-gnu", "-O1", "-Wall", "-Wextra", "-Werror",
                        "-Wno-unused-function", "-Wno-cast-function-type", *defines,
                        str(hook / "tests" / "carstate_test.c"), "-o", str(exe)], check=True)
        print(f"--- {name} build", flush=True)
        result = subprocess.run(run + [str(exe)]).returncode
        failed |= result
sys.exit(1 if failed else 0)
