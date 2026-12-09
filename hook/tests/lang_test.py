"""Synthetic string-table manager and forced-language regression; no game or network.
Built twice: the hook alone and ExtraOptions.ForzaMP (FI_EO_BUILD), whose ExtraOptions texts differ."""
import os, pathlib, shlex, subprocess, sys, tempfile
hook = pathlib.Path(__file__).resolve().parent.parent
failed = 0
with tempfile.TemporaryDirectory() as tmp:
    for name, defines in (('hook', []), ('extraoptions-forzamp', ['-DFI_EO_BUILD=1'])):
        exe = pathlib.Path(tmp) / f'lang_test_{name}.exe'
        subprocess.run([sys.argv[1], 'cc', '-target', 'x86_64-windows-gnu', '-O2', '-Wall', '-Wextra',
                        '-Werror', *defines, str(hook/'tests/lang_test.c'), '-o', str(exe)], check=True)
        print(f'--- {name} build', flush=True)
        failed |= subprocess.run(shlex.split(os.environ.get('FH2_RUN', '')) + [str(exe)]).returncode
sys.exit(1 if failed else 0)
