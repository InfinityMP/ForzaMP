"""Builds tests/cfg_test.c for Windows and checks src/forzamp/cfg.c on the ForzaMP.cfg files a
player can have: none, the launcher's (UTF-16LE with BOM), one edited as UTF-8 (with and without
a BOM), one that already has [hook], one with [hook] and [relay] twice (only the first of each is
read), one with invalid values; with and without the older hooks'
data\\bin\\FH2_ExtraOptions.ini (a LAN server, Mode=Off, a template placeholder, ExtraOptions'
own keys). Every byte of the result is compared, the bytes before [hook] stay as they were, a
second start changes nothing, and no ExtraOptions key is ever written. Then starts in a row: an
older installer's server (data\\bin\\FH2_ExtraOptions.ini written after ForzaMP.cfg) taken
again while [hook] is as the hook wrote it, never over a hand edit; FI_LAUNCH
(the launcher): v1;pipe=<nonce> keeps the nonce (never logged), every other value is offline; the
older hooks' data\\bin\\FH2_ExtraOptions.log renamed.
Usage: python tests/cfg_test.py <zig>
On Linux, FH2_RUN is the command that runs the Windows test program (its words, then the .exe),
e.g. a Proton wine: FH2_RUN="/path/to/Proton/files/bin/wine"."""
import os, pathlib, shlex, subprocess, sys, tempfile

hook = pathlib.Path(__file__).resolve().parent.parent
zig = sys.argv[1]

HEADER = [
    "[hook]",
    "; ForzaMP hook settings. Every key is optional; a missing key uses its default:",
    "; NetMode=Proxy (or Capture, Off), Server=https://api.infinity-horizon.com, AutoUpdate=1,",
    "; FreeRoam=1, FreeRoamWorld= (host:port), CarState=auto (or off),",
    "; Language=auto (or en, pt-BR), Log=1.",
]


def keys_hash(lines):
    """FNV-1a of the key lines (each, then "\\n"), as the hook's "; hook-written" line has it."""
    value = 2166136261
    for line in lines:
        for c in line + "\n":
            value = ((value ^ ord(c)) * 16777619) & 0xFFFFFFFF
    return f"{value:08x}"


def block(lines, legacy):
    text = HEADER + ([
        "; Written once by the hook from data\\bin\\FH2_ExtraOptions.ini ([Network], [FreeRoam]);",
        "; that file is not read any more."] if legacy else [
        "; Written once by the hook (there were no older settings to bring over)."]) + [
        f"; hook-written {keys_hash(lines)} (keys as the hook wrote them: data\\bin\\FH2_ExtraOptions.ini [Network] "
        "from an older installer still applies)"] + lines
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
TEMPLATE = EO_KEYS + "[Network]\r\nMode=Proxy\r\nServer=https://api.infinity-horizon.com\r\n[FreeRoam]\r\nEnabled=1\r\nDirect=0\r\n"
DEFAULTS = {"NetMode": "2", "Server": "https://api.infinity-horizon.com", "AutoUpdate": "1", "FreeRoam": "1",
            "FreeRoamWorld": "", "CarState": "0", "Language": "0", "Log": "1"}

# name: (ForzaMP.cfg before or None, data\bin\FH2_ExtraOptions.ini or None, expected ForzaMP.cfg
#        after, expected values, a line the log must have)
CASES = {
    "nothing": (None, None, utf16(block([], False)), {"Encoding": "1", "HasHook": "1"},
                "CFG: ForzaMP.cfg created (UTF-16LE) with [hook] (no older settings"),
    "lan-server-no-cfg": (None, LAN.encode(), utf16(block(["Server=http://192.168.10.1:8081"], True)),
                          {"Server": "http://192.168.10.1:8081", "Encoding": "1"},
                          "from data\\bin\\FH2_ExtraOptions.ini: Server"),
    "template-no-cfg": (None, TEMPLATE.encode(), utf16(block([], True)), {"Encoding": "1"},
                        "had every key at its default"),
    "mode-off": (None, OFF.encode(), utf16(block(["NetMode=Off", "AutoUpdate=0", "FreeRoam=0",
                                                   "FreeRoamWorld=10.0.0.5:5101"], True)),
                 {"NetMode": "0", "AutoUpdate": "0", "FreeRoam": "0",
                  "FreeRoamWorld": "10.0.0.5:5101"},
                 "NetMode, AutoUpdate, FreeRoam, FreeRoamWorld"),
    "launcher-utf16-no-hook": (utf16(LAUNCHER), LAN.encode(),
                               utf16(LAUNCHER) + utf16(block(["Server=http://192.168.10.1:8081"], True), bom=False),
                               {"Server": "http://192.168.10.1:8081", "Encoding": "1"},
                               "CFG: [hook] added to ForzaMP.cfg"),
    "utf8-no-hook-no-newline": (LAUNCHER.rstrip("\r\n").encode(), None,
                                LAUNCHER.rstrip("\r\n").encode() + b"\r\n" + block([], False).encode(),
                                {"Encoding": "2"},
                                "CFG: [hook] added to ForzaMP.cfg"),
    "utf8-bom-with-hook": (b"\xef\xbb\xbf[hook]\r\nNetMode=Capture\r\nLanguage=pt-BR\r\n", LAN.encode(), None,
                           {"NetMode": "1", "Language": "2", "Encoding": "3"},
                           "CFG: ForzaMP.cfg is UTF-8 with a byte order mark; read anyway"),
    "hook-present": (utf16("[launcher]\r\nLanguage=auto\r\n[HOOK]\r\n  server = \"https://example.test:8443\" \r\n"
                           "CarState=off\r\nLog=0\r\nFreeRoam=1\r\nServer=http://second.test\r\n"),
                     LAN.encode(), None,
                     {"Server": "https://example.test:8443", "CarState": "1", "Log": "0",
                      "HasHook": "1"},
                     "CFG: ForzaMP.cfg read (UTF-16LE):"),
    "sections-twice": (("[hook]\r\nNetMode=Off\r\n[relay]\r\nName=First\r\n[Hook]\r\nServer=http://second.test:1\r\n"
                        "CarState=off\r\n[relay]\r\nName=Second\r\nPassword=second\r\n").encode(), LAN.encode(), None,
                       {"NetMode": "0", "HasHook": "1", "Encoding": "2"},
                       "CFG: ForzaMP.cfg has [hook] more than once; only the first is read."),
    "invalid-values": (("[hook]\r\nNetMode=Online\r\nAutoUpdate=yes\r\nServer=http://bad host\r\nCarState=on\r\n"
                       "Language=fr\r\n[relay]\r\nMaxPlayers=13\r\nPort=80\r\nVisibility=secret\r\n").encode(), None, None,
                      {"Encoding": "2"},
                      "CFG: [hook] NetMode=Online is not valid; using Proxy."),
    # voice chat is gone (owner, 2026-12-04: use Discord): an old file's VoiceUi key is an unknown key, read past;
    # the file still loads and the other keys still apply
    "voice-ui-ignored": (b"[hook]\r\nVoiceUi=0\r\nLog=0\r\n", None, None, {"Log": "0", "HasHook": "1", "Encoding": "2"},
                         "CFG: ForzaMP.cfg read ("),
}

# FI_LAUNCH=v1;pipe=<nonce>: this build's log line and NetMode for it
LAUNCH_PIPE_LINE = "this 4.0 build has no launcher pipe"
LAUNCH_PIPE_NET_MODE = "2"
LAN2 = LAN.replace("http://192.168.10.1:8081", "http://10.0.0.7:8081")


def one_start(run, exe, root, bin_dir, env=None):
    done = subprocess.run(run + [str(exe), str(root), str(bin_dir)], capture_output=True, env=env)
    out = done.stdout.decode("utf-8", "replace").replace("\r\n", "\n")
    got = dict(l.split("=", 1) for l in out.split("--- log")[0].splitlines() if "=" in l)
    return done.returncode, got, (out.split("--- log", 1)[1] if "--- log" in out else "")


def newer(path, than):
    """`path` written after `than` (its modification time one minute later)."""
    t = than.stat().st_mtime + 60
    os.utime(path, (t, t))


def sequences(run, exe, tmp):
    """Starts in a row: an older installer's server after the migration; a [hook] edited by hand;
    the launcher's FI_LAUNCH; the older hooks' log renamed."""
    problems = []

    def expect(what, ok):
        if not ok:
            problems.append(what)

    # 1. migrated from the LAN server; then an older installer (Install.cmd of v0.4.5, or
    #    ForzaMP-Update) sets another server in data\bin\FH2_ExtraOptions.ini
    root = tmp / "seq-installer"
    bin_dir = root / "data" / "bin"
    bin_dir.mkdir(parents=True)
    cfg, old = root / "ForzaMP.cfg", bin_dir / "FH2_ExtraOptions.ini"
    old.write_bytes(LAN.encode())
    code, got, log = one_start(run, exe, root, bin_dir)
    expect("1: migrated", code == 0 and got.get("Server") == "http://192.168.10.1:8081")
    old.write_bytes(LAN2.encode())
    newer(old, cfg)
    code, got, log = one_start(run, exe, root, bin_dir)
    expect(f"1: the installer's server taken: {got.get('Server')!r}", got.get("Server") == "http://10.0.0.7:8081")
    expect("1: logged", "written again from it" in log)
    expect("1: [hook] written again, nothing else",
           cfg.read_bytes() == utf16(block(["Server=http://10.0.0.7:8081"], True)))
    code, got, log = one_start(run, exe, root, bin_dir)
    expect("1: a third start writes nothing", "written again" not in log and got.get("Server") == "http://10.0.0.7:8081")

    # 2. the launcher's file with [hook] appended by the hook and [relay] after it, then the
    #    installer: only [hook]'s bytes change; then [hook] edited by hand: never overwritten
    root = tmp / "seq-launcher"
    bin_dir = root / "data" / "bin"
    bin_dir.mkdir(parents=True)
    cfg, old = root / "ForzaMP.cfg", bin_dir / "FH2_ExtraOptions.ini"
    hooked = block(["Server=http://192.168.10.1:8081", "CarState=off"], True)
    relay = "[relay]\r\nName=Depois\r\n"
    cfg.write_bytes(utf16("[launcher]\r\nLanguage=auto\r\n" + hooked + relay))
    old.write_bytes(LAN2.encode())
    newer(old, cfg)
    code, got, log = one_start(run, exe, root, bin_dir)
    expect(f"2: taken: {got.get('Server')!r}", got.get("Server") == "http://10.0.0.7:8081" and got.get("CarState") == "1")
    expect("2: [launcher] and [relay] as they were",
           cfg.read_bytes() == utf16("[launcher]\r\nLanguage=auto\r\n" +
                                     block(["Server=http://10.0.0.7:8081", "CarState=off"], True) + relay))
    edited = cfg.read_bytes().replace("Server=http://10.0.0.7:8081".encode("utf-16-le"),
                                      "Server=http://10.9.9.9:8081".encode("utf-16-le"))
    cfg.write_bytes(edited)
    old.write_bytes(LAN.encode())
    newer(old, cfg)
    code, got, log = one_start(run, exe, root, bin_dir)
    expect(f"2: a hand edit wins: {got.get('Server')!r}", got.get("Server") == "http://10.9.9.9:8081")
    expect("2: and is not overwritten", cfg.read_bytes() == edited and "not as the hook wrote it" in log)

    # 3. FI_LAUNCH (the launcher): offline whatever NetMode says; nothing written for it
    root = tmp / "seq-launch"
    bin_dir = root / "data" / "bin"
    bin_dir.mkdir(parents=True)
    cfg = root / "ForzaMP.cfg"
    cfg.write_bytes(utf16("[hook]\r\nNetMode=Proxy\r\n"))
    zero = "0" * 32
    nonce = "00112233445566778899aabbccddeeff"
    # value, line in the log, Launch (FI_LAUNCH_*: 1 offline, 2 pipe, 3 malformed, 4 file), nonce kept
    for value, line, kind, kept in (
            ("v1;offline", "Play offline (FI_LAUNCH=v1;offline)", "1", zero),
            ("v1;pipe=" + nonce, LAUNCH_PIPE_LINE, "3", zero),  # 4.0: no pipe client, so offline
            ("v1;pipe=" + nonce.upper(), LAUNCH_PIPE_LINE, "3", zero),
            ("v1;file=" + nonce, "does not take the launcher's file link yet", "4", zero),
            ("v1;pipe=" + nonce[:30], "not a launch link this hook knows", "3", zero),
            ("v1;pipe=" + nonce + "0", "not a launch link this hook knows", "3", zero),
            ("v1;pipe=" + nonce[:31] + "g", "not a launch link this hook knows", "3", zero),
            ("v1;pipe=", "not a launch link this hook knows", "3", zero),
            ("v1;socket=" + nonce, "not a launch link this hook knows", "3", zero),
            ("v2;something", "not a launch link this hook knows", "3", zero)):
        env = dict(os.environ, FI_LAUNCH=value)
        code, got, log = one_start(run, exe, root, bin_dir, env)
        mode = LAUNCH_PIPE_NET_MODE if kind == "2" else "0"
        expect(f"3: {value}: NetMode {got.get('NetMode')!r}, expected {mode}",
               code == 0 and got.get("NetMode") == mode and line in log)
        expect(f"3: {value}: Launch={got.get('Launch')!r} LaunchNonce={got.get('LaunchNonce')!r}",
               got.get("Launch") == kind and got.get("LaunchNonce") == kept)
        expect(f"3: {value}: the nonce is not logged", "00112233" not in log and "aabbcc" not in log.lower())
    env = {k: v for k, v in os.environ.items() if k != "FI_LAUNCH"}
    code, got, log = one_start(run, exe, root, bin_dir, env)
    expect("3: without FI_LAUNCH: NetMode as [hook] says",
           got.get("NetMode") == "2" and got.get("Launch") == "0" and "FI_LAUNCH" not in log)
    expect("3: ForzaMP.cfg unchanged", cfg.read_bytes() == utf16("[hook]\r\nNetMode=Proxy\r\n"))
    # Infinity Launcher (MOD_ONLINE.md 1): a good online.ini is online through the hook's own seat; INFINITY_LAUNCHER=1 with a
    # bad one plays offline (fail closed), whatever [hook] Server says
    for online, launch, net_mode, line, absent in (
            ("ok", "2", None, "started by Infinity Launcher", "forzamp.toml"),
            ("bad", "3", "0", "INFINITY_LAUNCHER=1, but online.ini has no pin: offline this session", "forzamp.toml")):
        env = dict(os.environ, CFG_TEST_ONLINE=online)
        env.pop("FI_LAUNCH", None)
        code, got, log = one_start(run, exe, root, bin_dir, env)
        expect(f"3: online.ini {online}: Launch={got.get('Launch')!r} NetMode={got.get('NetMode')!r}",
               code == 0 and got.get("Launch") == launch and (net_mode is None or got.get("NetMode") == net_mode))
        expect(f"3: online.ini {online}: log", line in log and absent not in log)
    env = dict(os.environ)
    env.pop("FI_LAUNCH", None)
    env.pop("CFG_TEST_ONLINE", None)
    code, got, log = one_start(run, exe, root, bin_dir, env)
    expect("3: no Infinity start and no FI_LAUNCH: not a launcher start (no local API over TCP is looked for any more)",
           got.get("Launch") == "0" and "forzamp.toml" not in log and "ForzaMP launcher" not in log)

    # 4. the older hooks' data\bin\FH2_ExtraOptions.log: renamed, never ExtraOptions' (root)
    root = tmp / "seq-logs"
    bin_dir = root / "data" / "bin"
    bin_dir.mkdir(parents=True)
    (bin_dir / "FH2_ExtraOptions.log").write_bytes(b"0.2.74+fh2online.58 log")
    (bin_dir / "FH2_ExtraOptions.previous.log").write_bytes(b"older")
    (root / "FH2_ExtraOptions.log").write_bytes(b"ExtraOptions' own")
    code, got, log = one_start(run, exe, root, bin_dir)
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
            done = subprocess.run(run + [str(exe), str(root), str(bin_dir)], capture_output=True)
            out = done.stdout.decode("utf-8", "replace").replace("\r\n", "\n")
            got = dict(l.split("=", 1) for l in out.split("--- log")[0].splitlines() if "=" in l)
            log = out.split("--- log", 1)[1] if "--- log" in out else ""
            if done.returncode:
                problems.append(f"exit {done.returncode}")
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
            for key, want in {**DEFAULTS, **values}.items():
                if got.get(key) != want:
                    problems.append(f"start {start}: {key}={got.get(key)!r}, expected {want!r}")
            if start == 1 and line not in log:
                problems.append(f"log has no {line!r}: {log!r}")
            if start == 2 and ("added" in log or "created" in log):
                problems.append("the second start wrote again")
        print(f"{name:26} {'ok' if not problems else 'FAIL'}")
        for p in problems:
            print("   ", p)
        failures += bool(problems)
    failures += sequences(run, exe, tmp)
    print("cfg_test: ok" if not failures else f"cfg_test: {failures} failure(s)")
    sys.exit(1 if failures else 0)
