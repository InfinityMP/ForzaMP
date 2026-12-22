"""Builds tests/cfg_test.c for Windows and checks src/forzamp/cfg.c on the ForzaMP.cfg files a
player can have: none, the launcher's (UTF-16LE with BOM), one edited as UTF-8 (with and without
a BOM), one that already has [hook], one with [hook] and [relay] twice (only the first of each is
read), one with invalid values; with and without the older hooks'
data\\bin\\FH2_ExtraOptions.ini (a LAN server, Mode=Off, a template placeholder, ExtraOptions'
own keys: [Network] Mode and Server are never brought over). Every byte of the result is compared, the bytes before
[hook] stay as they were, a second start changes nothing, and no ExtraOptions key is ever written; the old NetMode and
Server keys are read past (offline). Then starts in a row: an older installer's INI written after ForzaMP.cfg is never
taken; a hand-edited [hook] naming a server plays offline; only Infinity Launcher's start (INFINITY_LAUNCHER=1 and a good
online.ini) is online, an old FI_LAUNCH is not read; the older hooks' data\\bin\\FH2_ExtraOptions.log renamed.
Usage: python tests/cfg_test.py <zig>
On Linux, FH2_RUN is the command that runs the Windows test program (its words, then the .exe),
e.g. a Proton wine: FH2_RUN="/path/to/Proton/files/bin/wine"."""
import os, pathlib, shlex, subprocess, sys, tempfile

hook = pathlib.Path(__file__).resolve().parent.parent
zig = sys.argv[1]

HEADER = [
    "[hook]",
    "; ForzaMP hook settings. Every key is optional; a missing key uses its default:",
    "; AutoUpdate=1, FreeRoam=1, FreeRoamWorld= (host:port), CarState=auto (or off),",
    "; Language=auto (or en, pt-BR), Log=1. Online only through Infinity Launcher.",
]


def block(lines, legacy):
    text = HEADER + ([
        "; Written once by the hook from data\\bin\\FH2_ExtraOptions.ini ([Network], [FreeRoam]);",
        "; that file is not read any more."] if legacy else [
        "; Written once by the hook (there were no older settings to bring over)."]) + lines
    return "".join(line + "\r\n" for line in text)


def utf16(text, bom=True):
    return (b"\xff\xfe" if bom else b"") + text.encode("utf-16-le")


LAUNCHER = ("; ForzaMP.cfg - settings of the ForzaMP Launcher, the ForzaMP hook and your hosted world.\r\n"
            "[launcher]\r\nLanguage=auto\r\nChannel=stable\r\n\r\n[relay]\r\n; Seu mundo de free roam hospedado.\r\n"
            "Name=Mundo do João\r\nMessage=Bem-vindos\r\nVisibility=unlisted\r\nPassword=segredo\r\nMaxPlayers=6\r\n"
            "Port=5102\r\nRaces=0\r\n")
EO_KEYS = ("[Global]\r\nEnabled=1\r\n\r\n[Content]\r\nUnlockDLC=1\r\nOfflineVIP=1\r\n\r\n[Frontend]\r\nSkipIntro=1\r\n"
           "\r\n[Livery]\r\nIntermediateMSAA=4 ; mine\r\n\r\n[Compatibility]\r\nDisableAzimuthSaveChecksums=1\r\n")
LAN = EO_KEYS + "\r\n[Network]\r\nMode=Proxy\r\nServer=http://192.168.10.1:8081\r\n\r\n[FreeRoam]\r\nEnabled=1\r\nDirect=0\r\n"
OFF = EO_KEYS + "[Network]\r\nMode=Off ; testing\r\nServer=__SERVER__\r\nAutoUpdate=0\r\n[FreeRoam]\r\nEnabled=0\r\nDirect=1\r\nWorld=10.0.0.5:5101\r\n"
TEMPLATE = EO_KEYS + "[Network]\r\nMode=Proxy\r\nServer=https://server.example.test\r\n[FreeRoam]\r\nEnabled=1\r\nDirect=0\r\n"
LAN2 = LAN.replace("http://192.168.10.1:8081", "http://10.0.0.7:8081")
DEFAULTS = {"NetMode": "0", "AutoUpdate": "1", "FreeRoam": "1", "FreeRoamWorld": "", "CarState": "0", "Language": "0",
            "Log": "1", "Launch": "0", "LaunchDev": "0"}
NO_LONGER_READ = "CFG: [hook] NetMode and Server are no longer read"

# name: (ForzaMP.cfg before or None, data\bin\FH2_ExtraOptions.ini or None, expected ForzaMP.cfg
#        after, expected values, a line the log must have)
CASES = {
    "nothing": (None, None, utf16(block([], False)), {"Encoding": "1", "HasHook": "1"},
                "CFG: ForzaMP.cfg created (UTF-16LE) with [hook] (no older settings"),
    # [Network] Mode and Server are not brought over: there is no standalone network mode
    "lan-server-no-cfg": (None, LAN.encode(), utf16(block([], True)), {"Encoding": "1"},
                          "had every key at its default"),
    "template-no-cfg": (None, TEMPLATE.encode(), utf16(block([], True)), {"Encoding": "1"},
                        "had every key at its default"),
    "mode-off": (None, OFF.encode(), utf16(block(["AutoUpdate=0", "FreeRoam=0", "FreeRoamWorld=10.0.0.5:5101"], True)),
                 {"AutoUpdate": "0", "FreeRoam": "0", "FreeRoamWorld": "10.0.0.5:5101"},
                 "AutoUpdate, FreeRoam, FreeRoamWorld"),
    "launcher-utf16-no-hook": (utf16(LAUNCHER), LAN.encode(), utf16(LAUNCHER) + utf16(block([], True), bom=False),
                               {"Encoding": "1"}, "CFG: [hook] added to ForzaMP.cfg"),
    "utf8-no-hook-no-newline": (LAUNCHER.rstrip("\r\n").encode(), None,
                                LAUNCHER.rstrip("\r\n").encode() + b"\r\n" + block([], False).encode(),
                                {"Encoding": "2"},
                                "CFG: [hook] added to ForzaMP.cfg"),
    "utf8-bom-with-hook": (b"\xef\xbb\xbf[hook]\r\nNetMode=Capture\r\nLanguage=pt-BR\r\n", LAN.encode(), None,
                           {"Language": "2", "Encoding": "3"},
                           "CFG: ForzaMP.cfg is UTF-8 with a byte order mark; read anyway"),
    # an old [hook] naming a server: read past (offline), the value never logged
    "hook-present": (utf16("[launcher]\r\nLanguage=auto\r\n[HOOK]\r\n  server = \"https://example.test:8443\" \r\n"
                           "CarState=off\r\nLog=0\r\nFreeRoam=1\r\nServer=http://second.test\r\n"),
                     LAN.encode(), None,
                     {"CarState": "1", "Log": "0", "HasHook": "1"},
                     NO_LONGER_READ),
    "sections-twice": (("[hook]\r\nNetMode=Off\r\n[relay]\r\nName=First\r\n[Hook]\r\nServer=http://second.test:1\r\n"
                        "CarState=off\r\n[relay]\r\nName=Second\r\nPassword=second\r\n").encode(), LAN.encode(), None,
                       {"HasHook": "1", "Encoding": "2"},
                       "CFG: ForzaMP.cfg has [hook] more than once; only the first is read."),
    "invalid-values": (("[hook]\r\nNetMode=Online\r\nAutoUpdate=yes\r\nServer=http://bad host\r\nCarState=on\r\n"
                       "Language=fr\r\n[relay]\r\nMaxPlayers=13\r\nPort=80\r\nVisibility=secret\r\n").encode(), None, None,
                      {"Encoding": "2"},
                      "CFG: [hook] CarState=on is not valid; using auto."),
    # voice chat is gone (owner, 2026-12-04: use Discord): an old file's VoiceUi key is an unknown key, read past;
    # the file still loads and the other keys still apply
    "voice-ui-ignored": (b"[hook]\r\nVoiceUi=0\r\nLog=0\r\n", None, None, {"Log": "0", "HasHook": "1", "Encoding": "2"},
                         "CFG: ForzaMP.cfg read ("),
}


def one_start(run, exe, root, bin_dir, env):
    done = subprocess.run(run + [str(exe), str(root), str(bin_dir)], capture_output=True, env=env)
    out = done.stdout.decode("utf-8", "replace").replace("\r\n", "\n")
    got = dict(l.split("=", 1) for l in out.split("--- log")[0].splitlines() if "=" in l)
    return done.returncode, got, (out.split("--- log", 1)[1] if "--- log" in out else "")


def newer(path, than):
    """`path` written after `than` (its modification time one minute later)."""
    t = than.stat().st_mtime + 60
    os.utime(path, (t, t))


def sequences(run, exe, tmp, clean):
    """Starts in a row: an older installer's INI written after ForzaMP.cfg is never taken; a [hook] naming a server
    plays offline; only Infinity Launcher's start is online (an old FI_LAUNCH is not read); the older hooks' log renamed."""
    problems = []

    def expect(what, ok):
        if not ok:
            problems.append(what)

    # 1. migrated once; then an older installer (Install.cmd of v0.4.5, or ForzaMP-Update) sets a server in
    #    data\bin\FH2_ExtraOptions.ini: never taken, ForzaMP.cfg never written again
    root = tmp / "seq-installer"
    bin_dir = root / "data" / "bin"
    bin_dir.mkdir(parents=True)
    cfg, old = root / "ForzaMP.cfg", bin_dir / "FH2_ExtraOptions.ini"
    old.write_bytes(LAN.encode())
    code, got, log = one_start(run, exe, root, bin_dir, clean)
    expect("1: migrated", code == 0 and cfg.read_bytes() == utf16(block([], True)) and got.get("NetMode") == "0")
    old.write_bytes(LAN2.encode())
    newer(old, cfg)
    code, got, log = one_start(run, exe, root, bin_dir, clean)
    expect("1: the installer's server not taken", code == 0 and got.get("NetMode") == "0" and "10.0.0.7" not in log)
    expect("1: ForzaMP.cfg not written again", cfg.read_bytes() == utf16(block([], True)) and "written" not in log)

    # 2. a [hook] edited by hand with the old standalone keys: offline, the file as it was
    root = tmp / "seq-launcher"
    bin_dir = root / "data" / "bin"
    bin_dir.mkdir(parents=True)
    cfg = root / "ForzaMP.cfg"
    edited = utf16("[launcher]\r\nLanguage=auto\r\n[hook]\r\nNetMode=Proxy\r\nServer=http://10.9.9.9:8081\r\n"
                   "CarState=off\r\n[relay]\r\nName=Depois\r\n")
    cfg.write_bytes(edited)
    code, got, log = one_start(run, exe, root, bin_dir, clean)
    expect(f"2: offline: NetMode={got.get('NetMode')!r} Launch={got.get('Launch')!r}",
           code == 0 and got.get("NetMode") == "0" and got.get("Launch") == "0" and got.get("CarState") == "1")
    expect("2: the note, never the value", NO_LONGER_READ in log and "10.9.9.9" not in log)
    expect("2: the file as it was", cfg.read_bytes() == edited)

    # 3. only Infinity Launcher's start is online (MOD_ONLINE.md 1): a good online.ini is online through the hook's own seat;
    #    INFINITY_LAUNCHER=1 with a bad one plays offline (fail closed); none plays offline; an old FI_LAUNCH is not read
    root = tmp / "seq-launch"
    bin_dir = root / "data" / "bin"
    bin_dir.mkdir(parents=True)
    cfg = root / "ForzaMP.cfg"
    cfg.write_bytes(utf16("[hook]\r\nNetMode=Proxy\r\n"))
    nonce = "00112233445566778899aabbccddeeff"
    # online.ini (cfg_test.c's stub), FI_LAUNCH, Launch (FI_LAUNCH_*: 0 none, 2 Infinity, 3 bad online.ini), LaunchDev
    # (2: the 4.0 seat), NetMode (2 proxy), the log line
    for online, fi_launch, launch, dev, net_mode, line in (
            ("ok", None, "2", "2", "2", "started by Infinity Launcher"),
            ("bad", None, "3", "0", "0", "INFINITY_LAUNCHER=1, but online.ini has no pin: offline this session"),
            (None, None, "0", "0", "0", "not started by Infinity Launcher"),
            (None, "v1;pipe=" + nonce, "0", "0", "0", "not started by Infinity Launcher"),
            (None, "v1;offline", "0", "0", "0", "not started by Infinity Launcher"),
            ("ok", "v1;offline", "2", "2", "2", "started by Infinity Launcher")):
        env = dict(clean)
        if online:
            env["CFG_TEST_ONLINE"] = online
        if fi_launch:
            env["FI_LAUNCH"] = fi_launch
        code, got, log = one_start(run, exe, root, bin_dir, env)
        what = f"3: online.ini {online}, FI_LAUNCH {fi_launch}"
        expect(f"{what}: Launch={got.get('Launch')!r} LaunchDev={got.get('LaunchDev')!r} NetMode={got.get('NetMode')!r}",
               code == 0 and got.get("Launch") == launch and got.get("LaunchDev") == dev and got.get("NetMode") == net_mode)
        expect(f"{what}: log", line in log and "FI_LAUNCH" not in log and "00112233" not in log)
    expect("3: ForzaMP.cfg unchanged", cfg.read_bytes() == utf16("[hook]\r\nNetMode=Proxy\r\n"))

    # 4. the older hooks' data\bin\FH2_ExtraOptions.log: renamed, never ExtraOptions' (root)
    root = tmp / "seq-logs"
    bin_dir = root / "data" / "bin"
    bin_dir.mkdir(parents=True)
    (bin_dir / "FH2_ExtraOptions.log").write_bytes(b"0.2.74+fh2online.58 log")
    (bin_dir / "FH2_ExtraOptions.previous.log").write_bytes(b"older")
    (root / "FH2_ExtraOptions.log").write_bytes(b"ExtraOptions' own")
    code, got, log = one_start(run, exe, root, bin_dir, clean)
    expect("4: renamed", (bin_dir / "FH2_ExtraOptions.58.log").read_bytes() == b"0.2.74+fh2online.58 log" and
           (bin_dir / "FH2_ExtraOptions.58.previous.log").read_bytes() == b"older" and
           not (bin_dir / "FH2_ExtraOptions.log").exists() and "renamed FH2_ExtraOptions.58.log" in log)
    expect("4: ExtraOptions' log untouched", (root / "FH2_ExtraOptions.log").read_bytes() == b"ExtraOptions' own")
    for name in ("installer", "launcher", "launch", "logs"):
        print(f"seq-{name:22} {'FAIL' if any(p.startswith(str(1 + ['installer', 'launcher', 'launch', 'logs'].index(name)) + ':') for p in problems) else 'ok'}")
    for p in problems:
        print("   ", p)
    return len(problems)


with tempfile.TemporaryDirectory() as tmp:
    tmp = pathlib.Path(tmp)
    exe = tmp / "cfg_test.exe"
    subprocess.run([zig, "cc", "-target", "x86_64-windows-gnu", "-municode", "-O1", "-Wall", "-Wextra", "-Werror",
                    "-Wno-unused-function", str(hook / "tests" / "cfg_test.c"), "-o", str(exe)], check=True)
    run = shlex.split(os.environ.get("FH2_RUN", ""))
    clean = {k: v for k, v in os.environ.items() if k not in ("FI_LAUNCH", "CFG_TEST_ONLINE")}
    failures = 0
    for name, (before, legacy, after, values, line) in CASES.items():
        root = tmp / name
        bin_dir = root / "data" / "bin"
        bin_dir.mkdir(parents=True)
        cfg, old = root / "ForzaMP.cfg", bin_dir / "FH2_ExtraOptions.ini"
        if before is not None:
            cfg.write_bytes(before)
        if legacy is not None:
            old.write_bytes(legacy)
        expected = after if after is not None else before
        problems = []
        for start in (1, 2):
            code, got, log = one_start(run, exe, root, bin_dir, clean)
            if code:
                problems.append(f"exit {code}")
                break
            if cfg.read_bytes() != expected:
                problems.append(f"start {start}: ForzaMP.cfg is {cfg.read_bytes()!r}")
            if legacy is not None and old.read_bytes() != legacy:
                problems.append("FH2_ExtraOptions.ini changed")
            if (root / "ForzaMP.cfg.hook-new").exists():
                problems.append("ForzaMP.cfg.hook-new left behind")
            text = cfg.read_bytes().decode("utf-16-le" if cfg.read_bytes()[:2] == b"\xff\xfe" else "utf-8", "replace")
            for key in ("Global", "Content", "Frontend", "Livery", "Compatibility", "UnlockDLC", "OfflineVIP",
                        "DisableAzimuthSaveChecksums", "IntermediateMSAA"):
                if key in text:
                    problems.append(f"ExtraOptions' {key} in ForzaMP.cfg")
            if after is not None and ("NetMode" in text or "Server" in text):
                problems.append("the hook wrote NetMode or Server")
            for key, want in {**DEFAULTS, **values}.items():
                if got.get(key) != want:
                    problems.append(f"start {start}: {key}={got.get(key)!r}, expected {want!r}")
            if start == 1 and line not in log:
                problems.append(f"log has no {line!r}: {log!r}")
            if start == 2 and ("added" in log or "created" in log):
                problems.append("the second start wrote again")
            for secret in ("example.test", "second.test", "192.168.10.1", "bad host"):
                if secret in log:
                    problems.append(f"a server value in the log: {secret}")
        print(f"{name:26} {'ok' if not problems else 'FAIL'}")
        for p in problems:
            print("   ", p)
        failures += bool(problems)
    failures += sequences(run, exe, tmp, clean)
    print("cfg_test: ok" if not failures else f"cfg_test: {failures} failure(s)")
    sys.exit(1 if failures else 0)
