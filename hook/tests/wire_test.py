"""W11: src/core/fi_wire.h holds the wire's bytes exactly as the hook sent and matched them before they were named
(X-Fh2-*, FH2Online/1, GAME.NOT_SERVED, the 503 body, X-ClassName/X-Method, forzamotorsport.net, fh2inf:, fh2inf-,
fh2online-signature/token, port 5101, the older hooks' FH2_ExtraOptions files, ...). Builds tests/wire_test.c, which prints each constant's bytes, and compares
them with the bytes below, then with the server's own copies where the repository has them (fi-protocol headers.rs and
error.rs, lobby freeroam/doc.rs; read only, skipped when absent). No game files, no network.
Usage: python tests/wire_test.py <zig>
On Linux, FH2_RUN is the command that runs the Windows test programs (its words, then the .exe)."""
import os, pathlib, re, shlex, subprocess, sys, tempfile

hook = pathlib.Path(__file__).resolve().parent.parent
repository = hook.parent
zig = sys.argv[1]
run = shlex.split(os.environ.get("FH2_RUN", ""))


def wide(text):
    return text.encode("utf-16-le").hex()


def ascii(text):
    return text.encode("ascii").hex()


# The bytes as the code spelled them at e2cbcc1 (net_answers.c, net_forward.c, net_http.c, cardb.c, net_capture.c,
# winrt_xbl_token.c, freeroam.c, freeroam_world.c, freeroam_qos.c, qos_echo.c, launch.c, eo_detect.c, cfg.c and\n# forzamp_base.h).
WANT = {
    "header_prefix": wide("X-Fh2-"),
    "original_url": wide("X-Fh2-Original-Url: "),
    "request_id": wide("\r\nX-Fh2-Request-Id: "),
    "car_db": wide("X-Fh2-CarDb: "),
    "car_db_changed": wide("X-Fh2-CarDb: changed"),
    "user_agent": wide("FH2Online/1"),
    "not_served": ascii('"GAME.NOT_SERVED"'),
    "no_account_body": ascii("no FH2Online account"),
    "services_host": wide("forzamotorsport.net"),
    "call_class_header": wide("X-ClassName"),
    "call_method_header": wide("X-Method"),
    "rpc_suffix": wide("o.xtsw"),
    "trace_header_token": wide("atghttp"),
    "xbl_signature": wide("fh2online-signature"),
    "xbl_token": wide("XBL3.0 x=1;fh2online-token"),
    "qos_latency_ms": "20",
    "qos_echo_port": "3075",
    "fr_address_prefix": ascii("fh2inf:"),
    "fr_local_address": ascii("fh2inf:local"),
    "fr_session_prefix": ascii("fh2inf-"),
    "fr_world_port": "5101",
    "eo_status_export": ascii("Fh2TweaksStatus"),
    "legacy_ini": ascii("FH2_ExtraOptions.ini"),
    "legacy_ini_wide": wide("FH2_ExtraOptions.ini"),
    "legacy_log": wide("FH2_ExtraOptions.log"),
    "legacy_version": ascii("0.2.74+fh2online.58"),
}

failures = 0


def check(ok, what):
    global failures
    print(("ok   " if ok else "FAIL ") + what)
    failures += not ok


with tempfile.TemporaryDirectory() as tmp:
    exe = pathlib.Path(tmp) / "wire_test.exe"
    subprocess.run([zig, "cc", "-target", "x86_64-windows-gnu", "-O1", "-Wall", "-Wextra", "-Werror",
                    str(hook / "tests" / "wire_test.c"), "-o", str(exe)], check=True)
    done = subprocess.run(run + [str(exe)], capture_output=True, text=True, timeout=60)
    if done.returncode:
        print(done.stdout[-2000:], done.stderr[-2000:])
        sys.exit(1)
got = dict(line.split("=", 1) for line in done.stdout.replace("\r\n", "\n").splitlines() if "=" in line)
check(sorted(got) == sorted(WANT), "every constant printed, none more")
for name, value in WANT.items():
    check(got.get(name) == value, f"{name} is the wire's bytes")


def text(hex_value, encoding):
    return bytes.fromhex(hex_value).decode(encoding)


# the server's copies (read only)
headers = repository / "server" / "crates" / "fi-protocol" / "src" / "headers.rs"
if headers.exists():
    source = headers.read_text(encoding="utf-8")
    prefix = text(got["header_prefix"], "utf-16-le").lower()
    for constant, rest in [("FH2_ORIGINAL_URL", "original-url"), ("FH2_REQUEST_ID", "request-id"),
                           ("FH2_CAR_DB", "cardb")]:
        found = re.search(r'pub const ' + constant + r': &str = "([^"]+)";', source)
        check(bool(found) and found.group(1) == prefix + rest, f"the server's {constant} is the hook's header")
error = repository / "server" / "crates" / "fi-protocol" / "src" / "error.rs"
if error.exists():
    check('("' + text(got["not_served"], "ascii").strip('"') + '", 404)' in error.read_text(encoding="utf-8"),
          "the server's GameNotServed code is the hook's")
doc = repository / "server" / "services" / "lobby" / "src" / "freeroam" / "doc.rs"
if doc.exists():
    source = doc.read_text(encoding="utf-8")
    check(f'pub const ADDRESS_PREFIX: &str = "{text(got["fr_address_prefix"], "ascii")}";' in source,
          "the lobby's ADDRESS_PREFIX is the hook's")
    check(f'pub const TARGET_PREFIX: &str = "{text(got["fr_session_prefix"], "ascii")}";' in source,
          "the lobby's TARGET_PREFIX is the hook's")
print("wire_test: FAILED" if failures else "wire_test: ok")
sys.exit(1 if failures else 0)
