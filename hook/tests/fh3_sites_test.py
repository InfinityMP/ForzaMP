"""T-1109-FH3EO: the hook's FH3 patch rows (src/games/fh3/profile.h fi_fh3_map_patches) against upstream ExtraOptions' FH3 sites
(the FH3 list W1; the pinned hook/extraoptions fh3/*.c, as livery_share_test does for FH2's patches.json). Fails when a row of ours
- overlaps a Site literal of upstream's ({0x<rva>, <size>, ...}: every game write fh3.c lists), or
- lies within 16 bytes of any address constant (0x and 6 or 7 hex digits) in upstream's fh3 sources (a site, call or thunk
  they write or read some other way: redirect_calls targets, hooks, data).
Also fails when the lists look empty (the parse no longer finds upstream's sites), and checks upstream's two privilege sites
(DisableParentalLocks, 0x1cb9e80 and 0x1cba0e0) are among them.
Usage: python3 -I tests/fh3_sites_test.py   (no Windows, no game files needed)"""
import pathlib
import re
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent

MARGIN = 16


def code(path):
    """The file's text with C comments blanked (comments may name addresses)."""
    text = path.read_text(encoding="utf-8", errors="replace")
    text = re.sub(r"/\*.*?\*/", lambda m: re.sub(r"[^\n]", " ", m.group(0)), text, flags=re.S)
    return re.sub(r"//[^\n]*", "", text)


profile = code(ROOT / "src/games/fh3/profile.h")
table = re.search(r"fi_fh3_map_patches\[\]\s*=\s*\{(.*?)\n\};", profile, re.S)
ours = [(int(rva, 16), int(size)) for rva, size in re.findall(r"\{\s*0x([0-9a-fA-F]+)u?\s*,\s*(\d+)\s*,", table.group(1))] if table else []

sources = sorted((ROOT / "extraoptions/fh3").glob("*.c")) + sorted((ROOT / "extraoptions/fh3").glob("*.h"))
literals, constants = [], set()
for path in sources:
    text = code(path)
    for rva, size in re.findall(r"\{\s*0x([0-9a-fA-F]{5,8})\s*,\s*(\d+)\s*,", text):
        literals.append((int(rva, 16), int(size), path.name))
    for value in re.findall(r"\b0x([0-9a-fA-F]{6,7})\b", text):
        constants.add(int(value, 16))

failures = 0
print(f"hook FH3 rows: {len(ours)}; upstream fh3: {len(sources)} sources, {len(literals)} Site literals, "
      f"{len(constants)} address constants")
if not ours or len(literals) < 10 or len(constants) < 50:
    print("FAIL: a list is empty or too short (the parse no longer matches the sources)")
    failures += 1
for site in (0x1cb9e80, 0x1cba0e0):
    if site not in constants:
        print(f"FAIL: upstream's privilege site {site:#x} not found (DisableParentalLocks moved?)")
        failures += 1
for rva, size in ours:
    for start, length, name in literals:
        if rva < start + length and start < rva + size:
            print(f"FAIL: hook row {rva:#x}+{size} overlaps upstream {name} site {start:#x}+{length}")
            failures += 1
    near = sorted(c for c in constants if rva - MARGIN <= c < rva + size + MARGIN)
    for c in near:
        print(f"FAIL: hook row {rva:#x}+{size} is within {MARGIN} bytes of upstream's address constant {c:#x}")
        failures += 1
    if not near:
        print(f"  ok {rva:#x}+{size}: no upstream FH3 site or address within {MARGIN} bytes")
print("fh3_sites_test: ok" if not failures else f"fh3_sites_test: {failures} failure(s)")
sys.exit(1 if failures else 0)
