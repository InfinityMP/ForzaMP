"""ExtraOptions.ForzaMP patch 0005 (online Free Roam event markers, 2026-11-10 incident): the patch series applies to
the pinned ExtraOptions (0.6.1+dae2380), and every offline_events hook it declares matches the real game executable (read only).

ExtraOptions (0.6.0 onwards) renames every route activation's native FeatureToggle gate (online_route_activations /
online_island_route_activations) to a private EO_*Route_Activation_<id> and mirrors only the offline feature state's
two calls (0x899335/0x899378, always 0). The online feature state enables the native names through another sender, so
online the markers stayed hidden. Patch 0005 keeps the native name in an online session and records the other senders.
ExtraOptions refuses all of its patches when one site holds unexpected bytes, so this test checks, on the real image:
- each callback thunk is int3 padding (15 bytes at 0x810ce1, else 12), each call site is E8 to its original function,
  each indirect site ff 90 80 00 00 00;
- each mirrored call site loads "online_route_activations" or "online_island_route_activations" just before it;
- the sites 0005 adds overlap no hook range (tests/fi-sites.tsv), no other offline_events site and no patches.json site;
- the table, the array, the header and patch_engine.c's list agree;
- route_feature passes the native name through when in_online_session(), supplemental routes excepted.
Usage: python -I tests/eo_route_gates_test.py <Mount folder or game exe>   (needs git; never writes the game folder)"""
import io
import os
import pathlib
import re
import shutil
import struct
import subprocess
import sys
import tarfile
import tempfile

HOOK = pathlib.Path(__file__).resolve().parent.parent
EXTRAOPTIONS = HOOK / "extraoptions"
PATCHES = HOOK / "extraoptions-forzamp" / "patches"
GATES = {b"online_route_activations", b"online_island_route_activations"}
GIT = shutil.which("git") or "git"  # build.py does the same: a git.cmd shim on PATH still runs
HOOK_ENTRY = re.compile(r'\{(0x[0-9a-f]+), (0x[0-9a-f]+|0), (0x[0-9a-f]+|0), (\(uintptr_t\)(\w+)|0), "(\w+)"\}')

failures = []


def fail(message):
    failures.append(message)
    print("FAIL", message)


class Image:
    def __init__(self, path):
        self.data = path.read_bytes()
        pe = struct.unpack_from("<I", self.data, 0x3C)[0]
        count = struct.unpack_from("<H", self.data, pe + 6)[0]
        optional = struct.unpack_from("<H", self.data, pe + 20)[0]
        self.sections = []
        for i in range(count):
            at = pe + 24 + optional + i * 40
            vsize, rva, rsize, raw = struct.unpack_from("<IIII", self.data, at + 8)
            self.sections.append((rva, max(vsize, rsize), raw, rsize))

    def read(self, rva, size):
        for start, vsize, raw, rsize in self.sections:
            if start <= rva and rva + size <= start + min(vsize, rsize):
                return self.data[raw + rva - start: raw + rva - start + size]
        return None

    def c_string(self, rva):
        text = self.read(rva, 64) or b""
        return text.split(b"\0", 1)[0]


def git(*arguments, cwd, **kwargs):
    return subprocess.run([GIT, "-c", "core.autocrlf=false", *arguments], cwd=cwd, check=True,
                          capture_output=True, **kwargs)


def patched_tree(directory, upto=None):
    """hook/extraoptions at HEAD (upstream bytes), with the series applied as build.py applies it."""
    archive = git("archive", "--format=tar", "HEAD", cwd=EXTRAOPTIONS).stdout
    with tarfile.open(fileobj=io.BytesIO(archive)) as tar:
        tar.extractall(directory, filter="data")
    environment = dict(os.environ, GIT_CEILING_DIRECTORIES=str(directory.parent))
    for patch in sorted(PATCHES.glob("*.patch")):
        if upto and patch.name >= upto:
            break
        result = subprocess.run([GIT, "apply", "-p1", "--whitespace=nowarn", str(patch)], cwd=directory,
                                env=environment, capture_output=True, text=True)
        if result.returncode:
            fail(f"{patch.name} does not apply: {result.stderr.strip()}")
    return directory


def hooks_of(tree):
    source = (tree / "fh2" / "offline_events.c").read_text(encoding="utf-8")
    table = source[source.index("} hooks[] = {"):]
    table = table[:table.index("};")]
    entries = []
    for m in HOOK_ENTRY.finditer(table):
        entries.append({"site": int(m.group(1), 16), "original": int(m.group(2), 16),
                        "destination": int(m.group(3), 16), "callback": m.group(5), "name": m.group(6)})
    return source, entries


def size_of(entry):
    if entry["callback"]:
        return 15 if entry["site"] == 0x810CE1 else 12
    return 5 if entry["original"] else 6


def main():
    game = pathlib.Path(sys.argv[1])
    if game.is_dir():
        game = game / "forza_durango_release_final.exe"
    image = Image(game)
    with tempfile.TemporaryDirectory(prefix="eo-route-gates-") as temporary:
        temporary = pathlib.Path(temporary)
        tree = patched_tree(temporary / "patched")
        before = patched_tree(temporary / "before", upto="0005")
        source, entries = hooks_of(tree)
        _, old_entries = hooks_of(before)
        header = (tree / "fh2" / "offline_events.h").read_text(encoding="utf-8")
        engine = (tree / "fh2" / "patch_engine.c").read_text(encoding="utf-8")

    # the table, the array, the header and the engine's list
    declared = int(re.search(r"PatchDefinition offline_events_hook_patches\[(\d+)\];", source).group(1))
    extern = int(re.search(r"offline_events_hook_patches\[(\d+)\];", header).group(1))
    listed = sorted(int(n) for n in re.findall(r"&offline_events_hook_patches\[(\d+)\]", engine))
    if declared != len(entries) + 1 or extern != declared or listed != list(range(declared)):
        fail(f"counts: {len(entries)} hooks + 1, array {declared}, header {extern}, engine lists {len(listed)}")
    print(f"offline_events: {len(entries)} hooks (+1 HUD pointer), {len(entries) - len(old_entries)} added by 0005")

    # every site holds the bytes ExtraOptions accepts
    thunks = {e["site"]: e for e in entries if e["callback"]}
    for e in entries:
        site, size = e["site"], size_of(e)
        loaded = image.read(site, size)
        if e["callback"]:
            expected = b"\xcc" * size
        elif e["original"]:
            expected = b"\xe8" + struct.pack("<i", e["original"] - site - 5)
        else:
            expected = bytes([0xFF, 0x90, 0x80, 0, 0, 0])
        if loaded != expected:
            fail(f"{e['name']} {site:#x}: {loaded.hex() if loaded else None} != {expected.hex()}")
        if not e["callback"] and e["destination"] not in thunks:
            fail(f"{e['name']} jumps to {e['destination']:#x}, which is no thunk of the table")

    # the mirrored senders: each site sends one of the two route gates
    mirrors = {"set_event_feature": 0x899010, "online_route_feature": 0x8BA180, "event_route_feature": 0x864680,
               "island_route_feature": 0x8A3A80}
    for name, original in mirrors.items():
        body = re.search(r"static void " + name + r"\([^)]*\) \{(.*?)\n\}", source, re.S)
        if not body or f"image + {original:#x}" not in body.group(1):
            fail(f"{name} does not call the original sender {original:#x}")
        thunk = next((s for s, e in thunks.items() if e["callback"] == name), None)
        sites = [e for e in entries if not e["callback"] and e["destination"] == thunk]
        if len(sites) != 2:
            fail(f"{name}: {len(sites)} call sites, expected 2")
        for e in sites:
            window = image.read(e["site"] - 0x30, 0x30)
            names = set()
            for i in range(len(window) - 6):
                if window[i:i + 3] == b"\x48\x8d\x15":
                    target = e["site"] - 0x30 + i + 7 + struct.unpack_from("<i", window, i + 3)[0]
                    names.add(image.c_string(target))
            if not names & GATES:
                fail(f"{e['name']} {e['site']:#x} does not send a route gate (loads {sorted(names)})")
    if "record_route_feature(name, value)" not in source:
        fail("the online senders do not record the route gates")

    # the sites 0005 adds touch nothing else
    old_sites = {e["site"] for e in old_entries}
    added = [(e["site"], size_of(e), e["name"]) for e in entries if e["site"] not in old_sites]
    if len(added) != 9:
        fail(f"0005 adds {len(added)} sites, expected 9")
    others = [(e["site"], size_of(e), e["name"]) for e in old_entries]
    for line in (HOOK / "tests" / "fi-sites.tsv").read_text().splitlines():
        if line.strip() and not line.startswith("#"):
            kind, rva, size, _, name = line.split("\t")[:5]
            if kind == "game":
                others.append((int(rva, 16), int(size, 16), "hook " + name))
    import json
    def walk(node):
        if isinstance(node, dict):
            if isinstance(node.get("rva"), int):
                others.append((node["rva"], 16, "patches.json " + str(node.get("name", node["rva"]))))
            for value in node.values():
                walk(value)
        elif isinstance(node, list):
            for value in node:
                walk(value)
    walk(json.loads((EXTRAOPTIONS / "fh2" / "patches.json").read_text(encoding="utf-8")))
    for site, size, name in added:
        for other, other_size, other_name in others:
            if site < other + other_size + 16 and other < site + size + 16:
                fail(f"{name} {site:#x}+{size} is next to {other_name} {other:#x}+{other_size}")

    # route_feature: the native gate in an online session, supplemental routes excepted
    route = re.search(r"static void \*route_feature\(.*?\n\}", source, re.S).group(0)
    if ("int native = !gate || (!gate->supplemental && in_online_session());" not in route or
            "GameString name = native ? *original : borrowed_string(gate->feature);" not in route):
        fail("route_feature does not keep the native gate in an online session")
    online = re.search(r"static int in_online_session\(void\) \{(.*?)\n\}", source, re.S)
    if not online or not all(t in online.group(1) for t in ("0x34d6348", "0xd0", "0xa8")):
        fail("in_online_session is not the game's session test (+0xd0 set, +0xa8 clear)")
    if "in_network_session() || in_online_session()" not in source:
        fail("offline_events_tick does not treat an online session as networked")

    print("eo_route_gates_test: ok" if not failures else f"eo_route_gates_test: {len(failures)} failure(s)")
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
