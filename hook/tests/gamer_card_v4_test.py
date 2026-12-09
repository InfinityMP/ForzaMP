"""4.0: the PLAYER DETAILS intercept built FI_V4: the card to the in-game overlay's gamercard column, else the game's own; no game files."""
import pathlib, subprocess, sys, tempfile
hook = pathlib.Path(__file__).resolve().parent.parent
with tempfile.TemporaryDirectory() as tmp:
    exe = pathlib.Path(tmp) / 'gamer_card_v4_test.exe'
    subprocess.run([sys.argv[1], 'cc', '-target', 'x86_64-windows-gnu', '-O1', '-Wall', '-Wextra',
                    '-Werror', '-Wno-unused-function', str(hook/'tests/gamer_card_v4_test.c'), '-o', str(exe)], check=True)
    sys.exit(subprocess.run([str(exe)]).returncode)
