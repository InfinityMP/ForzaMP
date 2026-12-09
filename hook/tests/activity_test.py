"""Synthetic OD-121 activity report (CR-L37): slot guards, thunks, odometer, header, state; no game files."""
import pathlib, subprocess, sys, tempfile
hook = pathlib.Path(__file__).resolve().parent.parent
with tempfile.TemporaryDirectory() as tmp:
    exe = pathlib.Path(tmp) / 'activity_test.exe'
    subprocess.run([sys.argv[1], 'cc', '-target', 'x86_64-windows-gnu', '-O2', '-Wall', '-Wextra',
                    '-Werror', '-Wno-unused-function', str(hook/'tests/activity_test.c'), '-o', str(exe)], check=True)
    sys.exit(subprocess.run([str(exe)]).returncode)
