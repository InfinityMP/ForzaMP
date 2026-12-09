r"""4.0 step H2 (the ForzaMP launcher's docs/HOOK.md 3.1 and 7): the hook carries none of what 4.0 removed.

Builds the hook alone (build.py) and, when hook/extraoptions is initialised, winmm.dll (extraoptions-forzamp/build.py --fh3).
Checked, as a byte search for ASCII and UTF-16LE (what `strings` and `strings -el` see):
- the build compiles neither sign.c, update.c nor world_host.c (no object of theirs in its build dir; the files are gone) and
  compiles lapi.c;
- the DLLs hold none of the removed parts' marks: the launcher pipe's name (\\.\pipe\ForzaMP-, kept by the
  compiler as UTF-16 "\\pipe\\" pieces), the launch ticket's domain separation (fi-launch-ticket), the pipe and
  Toolhelp32 function names looked up at run time, the STUN servers, the relay wire (FIR1), the ticket and PASETO
  refusals, and the production-host allowlist's hosts;
- the hook alone imports from KERNEL32.dll only.
No game, launcher or network. Usage: python -I tests/v4_strip_test.py <zig>"""
import pathlib
import struct
import subprocess
import sys
import tempfile

HOOK = pathlib.Path(__file__).resolve().parent.parent
zig = sys.argv[1]

# what each needle stands for (all absent from the 4.0 hook; the 3.x builds held each of them)
GONE = {
    "\\pipe\\": "the launcher pipe's name (\\\\.\\pipe\\ForzaMP-<nonce>)",
    "fi-launch-ticket": "the launch ticket v1's signed prefix",
    "WaitNamedPipeW": "the pipe client (looked up with GetProcAddress)",
    "GetNamedPipeServerProcessId": "the pipe server's pid check",
    "CreateToolhelp32Snapshot": "the parent pid check",
    "stun.l.google.com": "STUN",
    "stun.cloudflare.com": "STUN",
    "RELAY: ": "the relay leg (FIR1)",
    "LocalTicket": "the launch ticket v2 (PASETO)",
    "CustomTrust": "CustomTrust",
    "https://saves.infinity-horizon.com": "the production-host allowlist",
    "https://play.infinity-horizon.com": "the owner server's exception (custom servers)",
}

problems = []

def holds(data, text):
    return text.encode() in data or text.encode("utf-16-le") in data


def imports(data):
    """{dll: {function}} of a PE32+ image's import directory (by name; ordinals as #n)."""
    pe = struct.unpack_from("<I", data, 0x3C)[0]
    count = struct.unpack_from("<H", data, pe + 6)[0]
    optional = struct.unpack_from("<H", data, pe + 20)[0]
    sections = []
    for i in range(count):
        at = pe + 24 + optional + 40 * i
        size, rva, raw_size, raw = struct.unpack_from("<IIII", data, at + 8)
        sections.append((rva, max(size, raw_size), raw))

    def offset(rva):
        for start, size, raw in sections:
            if start <= rva < start + size:
                return raw + rva - start
        raise ValueError(hex(rva))

    def text(rva):
        at = offset(rva)
        return data[at:data.index(b"\0", at)].decode()

    directory = struct.unpack_from("<I", data, pe + 24 + 120)[0]  # PE32+: DataDirectory[1] (imports)
    result = {}
    at = offset(directory)
    while True:
        lookup, _, _, name, thunks = struct.unpack_from("<IIIII", data, at)
        if not name:
            break
        functions = set()
        entry = offset(lookup or thunks)
        while True:
            value = struct.unpack_from("<Q", data, entry)[0]
            if not value:
                break
            functions.add(f"#{value & 0xffff}" if value >> 63 else text((value & 0x7fffffff) + 2))
            entry += 8
        result[text(name).upper()] = functions
        at += 20
    return result


def check(kind, path):
    data = path.read_bytes()
    for needle, what in GONE.items():
        if holds(data, needle):
            problems.append(f"{kind}: the build still holds {needle!r} ({what})")
    found = imports(data)
    if kind == "forzamp.dll" and set(found) != {"KERNEL32.DLL"}:
        problems.append(f"{kind}: the build imports from {sorted(found)}, want KERNEL32.dll only")
    print(f"{kind}: {len(data)} bytes; imports from {sorted(found)}")


def main():
    with tempfile.TemporaryDirectory() as tmp:
        tmp = pathlib.Path(tmp)
        dll = tmp / "out" / "forzamp.dll"
        subprocess.run([sys.executable, "-I", str(HOOK / "build.py"), zig, "--build-dir", str(tmp / "obj"), "--output",
                        str(dll)], check=True, stdout=subprocess.DEVNULL)
        objects = {path.name for path in (tmp / "obj").glob("*.obj")}
        for stem in ("sign", "update", "world_host"):
            if f"{stem}.obj" in objects or (HOOK / "src" / "forzamp" / f"{stem}.c").exists():
                problems.append(f"forzamp.dll: {stem}.c is still there or compiled")
        if "lapi.obj" not in objects:
            problems.append("forzamp.dll: the build did not compile lapi.c")
        check("forzamp.dll", dll)
        if (HOOK / "extraoptions" / "build.py").is_file():
            winmm = tmp / "out" / "winmm.dll"
            subprocess.run([sys.executable, "-I", str(HOOK / "extraoptions-forzamp" / "build.py"), zig, "--fh3",
                            "--build-dir", str(tmp / "eo"), "--output", str(winmm)], check=True, stdout=subprocess.DEVNULL)
            check("winmm.dll", winmm)
        else:
            print("winmm.dll: skipped (hook/extraoptions is not initialised)")
    if problems:
        print("\n".join(problems))
        print("v4_strip_test: FAILED")
        sys.exit(1)
    print("v4_strip_test: ok")


main()