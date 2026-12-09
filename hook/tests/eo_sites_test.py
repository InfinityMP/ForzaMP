"""Static check that the hook never writes where ExtraOptions 0.2.98 (or 0.2.88) patches or checks.

tests/eo098-sites.tsv lists every byte range of ExtraOptions 0.2.98 (140 game sites from its
patches.json and its writes outside the patch engine, its host sites from its sources and
azimuth.exe's imports: image host is Azimuth 0.9.10, host-0.9.x an older build where that
ExtraOptions never runs); tests/eo088-sites.tsv the same for 0.2.88 (132 game sites), which the
launcher accepts with a warning; tests/fi-sites.tsv every range the hook writes or checks
(tests/game_patch_test proves on the real images that the hook writes exactly those). This test
fails when, for either version:
- a written range of ours (start-*, runtime-*) overlaps an ExtraOptions range of the same image
  (host-0.9.x ranges are inert: ExtraOptions refuses any Azimuth but 0.9.10, so sharing one there
  is listed, not a failure);
- a checked range of ours overlaps one without saying it accepts ExtraOptions' bytes there
  (checked-accepts-eo);
- an address constant in src/ (0x and 5 to 8 hex digits) lies in, or within 16 bytes of, an
  ExtraOptions game or 0.9.10 host range (a site we might write by accident).
Usage: python3 -I tests/eo_sites_test.py   (no Windows, no game files needed)
The upstream derivation of the two lists, the reverse scan (ExtraOptions' constants against our
ranges) and the release-file checks are in the private hook-eo098/tools/collision_check.py."""
import pathlib
import re
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
MARGIN = 16


def sites(path):
    out = []
    for line in path.read_text().splitlines():
        if not line.strip() or line.startswith("#"):
            continue
        image, rva, size, kind, name = line.split("\t")[:5]
        out.append((image, int(rva, 16), int(size, 16), kind, name))
    return out


def code_lines(path):
    """The file's lines with C comments blanked (comments may name ExtraOptions' sites)."""
    text = path.read_text(encoding="utf-8")
    text = re.sub(r"/\*.*?\*/", lambda m: re.sub(r"[^\n]", " ", m.group(0)), text, flags=re.S)
    text = re.sub(r"//[^\n]*", "", text)
    return text.splitlines()


def overlap(a, b, margin=0):
    return a[0] == b[0] and a[1] < b[1] + b[2] + margin and b[1] < a[1] + a[2] + margin


INERT = ("host-0.9.6", "host-0.9.7", "host-0.9.8", "host-0.9.9")


def check_version(name, eo, ours, game_count):
    failures = 0
    game = sum(s[0] == "game" for s in eo)
    host = sum(s[0] == "host" for s in eo)
    print(f"ExtraOptions {name}: {game} game and {host} host ranges (+{sum(s[0] in INERT for s in eo)} inert); "
          f"ours: {len(ours)}")
    if game != game_count or host < 7:
        print(f"FAIL: the ExtraOptions {name} list is not the full list")
        failures += 1
    for o in ours:
        for e in eo:
            if not overlap(o, e):
                continue
            if e[0] in INERT:
                print(f"  inert {o[0]} {o[4]} is ExtraOptions {name}'s {e[4]} too (it never runs on that Azimuth)")
                continue
            if o[3] == "checked-accepts-eo":
                print(f"  ok   {o[4]} reads {e[4]} and accepts ExtraOptions' bytes there")
                continue
            print(f"  FAIL {o[0]} {o[4]} {o[1]:#x}+{o[2]:#x} ({o[3]}) overlaps ExtraOptions {name} {e[4]} "
                  f"{e[1]:#x}+{e[2]:#x}")
            failures += 1
    constants = 0
    live = [e for e in eo if e[0] not in INERT]
    for path in sorted((ROOT / "src").rglob("*.[ch]")):
        for number, line in enumerate(code_lines(path), 1):
            if "static const unsigned char" in line or line.lstrip().startswith(("0x", "{0x")):
                continue  # byte patterns and hashes
            for m in re.finditer(r"0x([0-9a-fA-F]{5,8})u?\b", line):
                value = int(m.group(1), 16)
                constants += 1
                for e in live:
                    if e[1] - MARGIN <= value < e[1] + e[2] + MARGIN:
                        print(f"  FAIL {path.relative_to(ROOT.parent)}:{number}: {value:#x} is in or next to ExtraOptions "
                              f"{name} {e[0]} {e[4]} {e[1]:#x}+{e[2]:#x}")
                        failures += 1
    print(f"{constants} address constants in src/ checked against {name}")
    return failures


def main():
    ours = sites(ROOT / "tests" / "fi-sites.tsv")
    failures = check_version("0.2.98", sites(ROOT / "tests" / "eo098-sites.tsv"), ours, 140)
    failures += check_version("0.2.88", sites(ROOT / "tests" / "eo088-sites.tsv"), ours, 132)
    print("eo_sites_test: 0 hits, ok" if not failures else f"eo_sites_test: {failures} hit(s)")
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
