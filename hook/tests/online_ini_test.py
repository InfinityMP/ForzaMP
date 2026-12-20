"""Infinity Launcher's settings file for the mod, <Azimuth>\\data\\forzamp\\online.ini (docs/contracts/MOD_ONLINE.md 2).

Builds tests/online_ini_test.c (src/forzamp/online/online_ini.c with plain C stand-ins) and checks:
- parse: values with double quotes, single quotes or none, spaces around '=' and the value, CRLF or LF, a UTF-8 BOM, comments
  skipped, every key under a [section] ignored (only top-level keys count), unknown keys (beholder, infinity.store) ignored, a trailing '/' dropped from the URLs, identity
  empty or absent (the server itself), consent18 and pin_discord;
- refusals naming the key, never its value: no server, pin_name or pin; a server that is not https:// (plain http:// only for localhost, *.local and private or loopback addresses) or has userinfo,
  a query, a fragment or anything but an optional path after host[:port]; a gamertag that is
  not one; a pin that is not a device key (upper-case hex, a control character inside the quotes); a bad identity URL;
- load (as cfg.c calls it): INFINITY_LAUNCHER unset or not "1" is no Infinity start (no reason given); set with no file, a
  file over 8 KiB or a bad file gives the reason; a good file is handed to fi_online_begin once;
- the pin never appears in any reason text or in the program's output.
Synthetic gamertags and keys only. Usage: python tests/online_ini_test.py <zig>"""
import os, pathlib, subprocess, sys, tempfile

hook = pathlib.Path(__file__).resolve().parent.parent
zig = sys.argv[1]
PIN = "d.0123abcd." + "5a" * 16
SIX = "004217"

BAD_SERVER = "online.ini's server is not an https:// URL (plain http:// only for this PC or its local network)"
BAD_IDENTITY = "online.ini's identity is not an https:// URL (plain http:// only for this PC or its local network)"
GOOD = {"server": "https://seat.example.test:8140", "identity": "https://id.example.test", "name": "TestRider_1",
        "pin_set": "1", "pin_match": "1", "consent": "1", "discord": "1", "why": ""}

# name: (file bytes, expected pin, expected values (subset))
CASES = {
    "double-quotes-crlf": ((f'server="https://seat.example.test:8140/"\r\nidentity="https://id.example.test/"\r\n'
                            f'pin_name="TestRider_1"\r\npin="{PIN}"\r\nconsent18="1"\r\npin_discord="1"\r\n').encode(), PIN, GOOD),
    "single-quotes-lf": ((f"server='https://seat.example.test:8140'\nidentity='https://id.example.test'\npin_name='TestRider_1'\n"
                          f"pin='{PIN}'\nconsent18='1'\npin_discord='1'\n").encode(), PIN, GOOD),
    "bare-spaces-bom": (("\ufeff; written by Infinity Launcher\n  server =  https://seat.example.test:8140  \n"
                         f"identity = https://id.example.test\n# comment\npin_name= TestRider_1\npin ={PIN}\nconsent18 = 1\n"
                         "pin_discord = 1\nbeholder = https://beholder.example.test\ninfinity.store = 1\nother = x\n"
                         "[extra]\nserver = https://other.example.test\npin_name = Someone_Else\npin = 123456\n").encode(),
                        PIN, GOOD),
    "no-identity-six-digits": ((f"server=http://127.0.0.1:8140\npin_name=Rider-2\npin={SIX}\nconsent18=0\n").encode(), SIX,
                               {"why": "", "server": "http://127.0.0.1:8140", "identity": "", "name": "Rider-2", "pin_match": "1",
                                "consent": "0", "discord": "0"}),
    "empty-identity": ((f'server="http://127.0.0.1:8140"\nidentity=""\npin_name="Rider3"\npin="{PIN}"\nconsent18="1"\n').encode(),
                       PIN, {"why": "", "identity": "", "pin_match": "1", "consent": "1"}),
    "no-server": ((f"pin_name=Rider3\npin={PIN}\n").encode(), PIN, {"why": "online.ini has no server", "pin_set": "0"}),
    "ftp-server": ((f"server=ftp://seat.example.test\npin_name=Rider3\npin={PIN}\n").encode(), PIN,
                   {"why": BAD_SERVER, "pin_set": "0"}),
    "bad-identity": ((f"server=http://127.0.0.1:8140\nidentity=id.example.test\npin_name=Rider3\npin={PIN}\n").encode(), PIN,
                     {"why": BAD_IDENTITY, "pin_set": "0"}),
    "no-name": ((f"server=http://127.0.0.1:8140\npin={PIN}\n").encode(), PIN, {"why": "online.ini has no pin_name"}),
    "bad-name": ((f"server=http://127.0.0.1:8140\npin_name=a b\npin={PIN}\n").encode(), PIN,
                 {"why": "online.ini's pin_name is not a gamertag (3-16 letters, digits, '_' or '-')"}),
    "no-pin": (b"server=http://127.0.0.1:8140\npin_name=Rider3\n", PIN, {"why": "online.ini has no pin"}),
    "upper-hex-pin": ((f"server=http://127.0.0.1:8140\npin_name=Rider3\npin={PIN.upper()}\n").encode(), PIN,
                      {"why": "online.ini's pin is not a device key", "pin_set": "0"}),
    "control-in-pin": ((f'server=http://127.0.0.1:8140\npin_name=Rider3\npin="{PIN[:20]}\t{PIN[21:]}"\n').encode(), PIN,
                       {"why": "online.ini's pin is not a device key", "pin_set": "0"}),
}
# URLs (MOD_ONLINE.md 2): https anywhere; plain http only for this PC or its own network; host[:port][/path] and nothing else
for i, (url, ok) in enumerate((
        ("https://seat.example.test", True), ("https://seat.example.test:8140/api/", True), ("http://localhost:8140", True),
        ("http://LOCALHOST", True), ("http://127.0.0.1:8140", True), ("http://10.1.2.3", True), ("http://172.16.0.9:80", True),
        ("http://172.31.255.1", True), ("http://192.168.1.20:8140", True), ("http://169.254.3.4", True),
        ("http://game-pc.local:8140", True), ("http://[::1]:8140", True), ("http://[fd12:3456::1]", True),
        ("http://[fe80::1]", True), ("https://[2001:db8::1]:443", True),
        ("http://seat.example.test", False), ("http://8.8.8.8", False), ("http://172.32.0.1", False), ("http://192.169.0.1", False),
        ("http://[2001:db8::1]", False), ("http://local", False), ("http://10.1.2", False), ("http://10.1.2.300", False),
        ("https://user@seat.example.test", False), ("https://seat.example.test/a@b", False), ("https://seat.example.test?x=1", False),
        ("https://seat.example.test/#f", False), ("https://seat.example.test:0", False), ("https://seat.example.test:65536", False),
        ("https://seat.example.test:80x", False), ("https://", False), ("https://:8140", False), ("https://[]", False),
        ("https://seat_example.test", False))):
    for key, bad in (("server", BAD_SERVER), ("identity", BAD_IDENTITY)):
        other = "https://seat.example.test" if key == "identity" else None
        lines = (f"server={other}\n" if other else "") + f"{key}={url}\npin_name=Rider3\npin={PIN}\n"
        CASES[f"url-{key}-{i:02}"] = (lines.encode(), PIN, {"why": "" if ok else bad})


def run(exe, *args, env=None):
    done = subprocess.run([str(exe), *map(str, args)], capture_output=True, env=env)
    out = done.stdout.decode("utf-8", "replace").replace("\r\n", "\n")
    return done.returncode, out, dict(line.split("=", 1) for line in out.splitlines() if "=" in line)


def main():
    problems = []
    with tempfile.TemporaryDirectory() as tmp:
        tmp = pathlib.Path(tmp)
        exe = tmp / "online_ini_test.exe"
        subprocess.run([zig, "cc", "-target", "x86_64-windows-gnu", "-municode", "-O1", "-Wall", "-Wextra", "-Werror",
                        "-Wno-unused-function", str(hook / "tests" / "online_ini_test.c"), "-o", str(exe)], check=True)
        for name, (data, pin, want) in CASES.items():
            path = tmp / f"{name}.ini"
            path.write_bytes(data)
            code, out, got = run(exe, "parse", path, pin)
            bad = [f"{k}={got.get(k)!r} want {v!r}" for k, v in want.items() if got.get(k) != v] if not code else [f"exit {code}"]
            if PIN in out or (SIX in out and pin == SIX):
                bad.append("the pin is in the output")
            problems += [f"parse {name}: {b}" for b in bad]
            print(f"parse {name:24} {'FAIL' if bad else 'ok'}")

        # load, as cfg.c calls it
        base = {k: v for k, v in os.environ.items() if k not in ("INFINITY_LAUNCHER",)}
        root = tmp / "azimuth"
        (root / "data" / "forzamp").mkdir(parents=True)
        ini = root / "data" / "forzamp" / "online.ini"
        loads = [
            ("no-env", None, None, {"ok": "0", "why": "", "begin_calls": "0"}),
            ("env-0", "0", None, {"ok": "0", "why": "", "begin_calls": "0"}),
            ("no-file", "1", None, {"ok": "0", "why": "data\\forzamp\\online.ini cannot be read", "begin_calls": "0"}),
            ("too-big", "1", b"; " + b"x" * 9000 + b"\n", {"ok": "0", "why": "data\\forzamp\\online.ini is larger than 8 KiB"}),
            ("bad-pin", "1", f"server=http://127.0.0.1:8140\npin_name=Rider3\npin=1234567\n".encode(),
             {"ok": "0", "why": "online.ini's pin is not a device key", "begin_calls": "0"}),
            ("good", "1", CASES["double-quotes-crlf"][0], {"ok": "1", "why": "", "begin_calls": "1", **{k: v for k, v in GOOD.items()
                                                                                                   if k != "why"}}),
        ]
        for name, flag, data, want in loads:
            if ini.exists():
                ini.unlink()
            if data is not None:
                ini.write_bytes(data)
            env = dict(base)
            if flag is not None:
                env["INFINITY_LAUNCHER"] = flag
            code, out, got = run(exe, "load", root, PIN, env=env)
            bad = [f"{k}={got.get(k)!r} want {v!r}" for k, v in want.items() if got.get(k) != v] if not code else [f"exit {code}"]
            if PIN in out or "1234567" in got.get("why", ""):
                bad.append("a pin is in the output")
            problems += [f"load {name}: {b}" for b in bad]
            print(f"load {name:25} {'FAIL' if bad else 'ok'}")
    if problems:
        print("\n".join(problems))
        print("online_ini_test: FAILED")
        sys.exit(1)
    print("online_ini_test: ok")


main()
