"""T19 (OD-138): the livery share's preview and game_stream.c on synthetic images and streams (livery_share_test.c), then
the overlap check of its sites: every livery_share/game_stream range of tests/fi-sites.tsv matches the source's pinned
sizes and overlaps no other hook site written at start, no ExtraOptions 0.2.98/0.2.88 game site and no
patch of the ExtraOptions build in the client (hook/extraoptions/fh2/patches.json since 0.6.0, by RVA). No game files.
Usage: python tests/livery_share_test.py <zig>"""
import json, pathlib, re, subprocess, sys, tempfile

hook = pathlib.Path(__file__).resolve().parent.parent
failures = 0


def sites(path):
    out = []
    for line in path.read_text().splitlines():
        if not line.strip() or line.startswith('#'):
            continue
        image, rva, size, kind, name = line.split('\t')[:5]
        out.append((image, int(rva, 16), int(size, 16), kind, name))
    return out


def overlap(a, b):
    return a[1] < b[1] + b[2] and b[1] < a[1] + a[2]


ours = sites(hook / 'tests/fi-sites.tsv')
mine = [s for s in ours if s[4].startswith(('livery_share_', 'game_stream_'))]
source = (hook / 'src/games/fh2/livery_share.c').read_text(encoding='utf-8') + (hook / 'src/games/fh2/game_stream.c').read_text(encoding='utf-8')
expected = {
    'livery_share_preview_prologue': (int(re.search(r'LS_COMPLETE_RVA (0x[0-9a-f]+)u', source).group(1), 16),
                                      int(re.search(r'ls_complete_bytes\[(\d+)\]', source).group(1))),
    'livery_share_create_prologue': (int(re.search(r'LS_CREATE_RVA (0x[0-9a-f]+)u', source).group(1), 16),
                                     int(re.search(r'ls_create_bytes\[(\d+)\]', source).group(1))),
    'livery_share_create_call': (int(re.search(r'LS_CREATE_CALL_RVA (0x[0-9a-f]+)u', source).group(1), 16),
                                 int(re.search(r'ls_create_call_bytes\[(\d+)\]', source).group(1))),
    'game_stream_build': (int(re.search(r'GS_BUILD_RVA (0x[0-9a-f]+)u', source).group(1), 16),
                                  int(re.search(r'gs_build_bytes\[(\d+)\]', source).group(1))),
}
for name, (rva, size) in expected.items():
    found = [s for s in mine if s[4] == name]
    if not found or (found[0][1], found[0][2]) != (rva, size):
        print(f'FAIL: {name} is not declared as {rva:#x}+{size:#x} in fi-sites.tsv')
        failures += 1
for s in mine:
    if s[3].startswith('start-detour14') and s[2] != 14:
        print(f'FAIL: {s[4]} is not a 14-byte jump')
        failures += 1
    for o in ours:
        if o in mine or o[0] != s[0] or o[3] == 'checked':
            continue
        if overlap(s, o):
            print(f'FAIL: {s[4]} overlaps the hook site {o[4]}')
            failures += 1
    for eo_file in ('eo098-sites.tsv', 'eo088-sites.tsv'):
        for e in sites(hook / 'tests' / eo_file):
            if e[0] == 'game' and overlap(s, e):
                print(f'FAIL: {s[4]} overlaps ExtraOptions {eo_file} {e[4]}')
                failures += 1
patches = json.loads((hook / 'extraoptions/fh2/patches.json').read_text(encoding='utf-8'))['patches']
for p in patches:
    size = max(len(p.get('original', '')), len(p.get('patched', ''))) // 2
    e = ('game', int(p['rva']) if not isinstance(p['rva'], str) else int(p['rva'], 16), size)
    for s in mine:
        if overlap(s, e):
            print(f'FAIL: {s[4]} overlaps the ExtraOptions build patch {p["id"]}')
            failures += 1
print(f'overlap: {len(mine)} livery_share sites against {len(ours)} hook sites and {len(patches)} ExtraOptions patches')

with tempfile.TemporaryDirectory() as tmp:
    exe = pathlib.Path(tmp) / 'livery_share_test.exe'
    subprocess.run([sys.argv[1], 'cc', '-target', 'x86_64-windows-gnu', '-O1', '-Wall', '-Wextra',
                    '-Werror', '-Wno-unused-function', str(hook / 'tests/livery_share_test.c'), '-o', str(exe)], check=True)
    failures += subprocess.run([str(exe)]).returncode != 0
print('livery_share_test: ok' if not failures else f'livery_share_test: {failures} failure(s)')
sys.exit(1 if failures else 0)
