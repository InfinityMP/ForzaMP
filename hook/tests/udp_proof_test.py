"""Compile exact production FIUP C codec against independently generated synthetic protocol vectors."""
import json, pathlib, subprocess, sys, tempfile, os, shlex
tests=pathlib.Path(__file__).resolve().parent
fixture=json.loads((tests/'fixtures/udp-proof-v1.json').read_text())
with tempfile.TemporaryDirectory() as tmp:
    work=pathlib.Path(tmp)
    frames=[bytes.fromhex(v['frameHex']) for v in fixture['vectors']]
    (work/'udp_proof_vectors.h').write_text('static const unsigned char vectors[8][147]={'+','.join('{'+','.join(str(b) for b in f)+'}' for f in frames)+'};\nstatic const size_t vector_lengths[8]={'+','.join(str(len(f)) for f in frames)+'};\n')
    exe=work/'udp_proof_test.exe'
    subprocess.run([sys.argv[1],'cc','-target','x86_64-windows-gnu','-O1','-Wall','-Wextra','-Werror','-Wno-unused-function','-Wno-cast-function-type','-I',str(work),str(tests/'udp_proof_test.c'),'-o',str(exe)],check=True)
    sys.exit(subprocess.run(shlex.split(os.environ.get('FH2_RUN',''))+[str(exe)]).returncode)
