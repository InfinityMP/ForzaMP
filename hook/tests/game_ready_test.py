"""Synthetic main-update/readiness regression, no game files, install or live process."""
import pathlib, subprocess, sys, tempfile
hook = pathlib.Path(__file__).resolve().parent.parent
with tempfile.TemporaryDirectory() as tmp:
    exe = pathlib.Path(tmp) / 'game_ready_test.exe'
    subprocess.run([sys.argv[1], 'cc', '-target', 'x86_64-windows-gnu', '-O1', '-Wall', '-Wextra',
                    '-Werror', '-Wno-unused-function', str(hook/'tests/game_ready_test.c'), '-o', str(exe)], check=True)
    sys.exit(subprocess.run([str(exe)]).returncode)
