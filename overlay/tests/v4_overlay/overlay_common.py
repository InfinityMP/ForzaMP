"""Shared by the 4.0 in-game overlay page tests (private, AGENTS.md rule 1): the overlay and its scripted stand-in host,
a fixture launcher (GET /local/v1/overlay/view with the launcher's own answer as a fixture and a long poll on seq, POST
/local/v1/overlay/action recorded; GET /local/v1/toasts empty), the processes' clean-up check. Synthetic values only."""
import http.server, json, os, pathlib, subprocess, sys, threading, time, urllib.parse

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "v4_toasts"))
import common  # noqa: E402  (the toasts' helpers: vcvars, build_overlay, write_session, PassThrough)

build_overlay = common.build_overlay
write_session = common.write_session
MONO = common.MONO


def build_host(fork, out, name="overlayhost_v4.exe"):
    out.mkdir(parents=True, exist_ok=True)
    (out / "obj").mkdir(exist_ok=True)
    exe = out / name
    script = out / "build_host.cmd"
    script.write_text(f'@call "{common.vcvars()}" >nul\r\ncl /nologo /std:c++20 /utf-8 /EHsc /MT /W4 /O2 /DUNICODE /D_UNICODE /DWIN32_LEAN_AND_MEAN /DNOMINMAX '
                      f'/I"{fork / "overlay/include"}" /I"{fork / "overlay/src/v4"}" "{HERE / "overlayhost_v4.cpp"}" '
                      f'/Fo"{out / "obj"}\\\\" /Fe"{exe}" /link user32.lib\r\n', encoding="ascii")
    r = subprocess.run(["cmd", "/c", str(script)], capture_output=True, text=True)
    if r.returncode or not exe.exists():
        raise SystemExit("the host did not build:\n" + (r.stdout + r.stderr)[-3000:])
    return exe


class FixtureLauncher(http.server.ThreadingHTTPServer):
    """GET /local/v1/overlay/view: the fixture (the launcher's own --overlay-view-json answer); a long poll on the current seq waits
    (at most `wait`) for set(). POST /local/v1/overlay/action: recorded, answered as `answers` says (default 200 {"ok":true}).
    GET /local/v1/toasts: no toast."""
    daemon_threads = True

    def __init__(self, token, view):
        super().__init__(("127.0.0.1", 0), FixtureHandler)
        self.token = token
        self.view = view if isinstance(view, str) else json.dumps(view)
        self.actions = []
        self.gets = []
        self.answers = {}
        self.changed = threading.Condition()
        threading.Thread(target=self.serve_forever, daemon=True).start()

    def handle_error(self, request, client_address):
        pass

    def set(self, view):
        with self.changed:
            self.view = view if isinstance(view, str) else json.dumps(view)
            self.changed.notify_all()

    def actions_named(self, name):
        return [a for a in self.actions if a.get("action") == name]


class FixtureHandler(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, *args):
        pass

    def reply(self, status, body):
        data = body.encode() if isinstance(body, str) else json.dumps(body).encode()
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def authorized(self):
        return self.headers.get("Authorization") == f"Bearer {self.server.token}"

    def do_GET(self):
        url = urllib.parse.urlparse(self.path)
        if not self.authorized():
            return self.reply(401, {"state": "unauthorized"})
        if url.path == "/local/v1/toasts":
            q = urllib.parse.parse_qs(url.query)
            if "wait" in q:
                time.sleep(min(int(q["wait"][0]), 5))
            return self.reply(200, {"seq": 1, "toasts": [], "suppress": [], "text": {}, "palette": {}})
        if url.path != "/local/v1/overlay/view":
            return self.reply(404, {"state": "nope"})
        q = urllib.parse.parse_qs(url.query)
        self.server.gets.append(self.path)
        with self.server.changed:
            view = self.server.view
            if "wait" in q and "seq" in q and int(q["seq"][0]) == json.loads(view)["seq"]:
                self.server.changed.wait(min(int(q["wait"][0]), 25))
                view = self.server.view
        self.reply(200, view)

    def do_POST(self):
        body = self.rfile.read(int(self.headers.get("Content-Length") or 0))
        if self.path != "/local/v1/overlay/action" or not self.authorized():
            return self.reply(404, {"state": "nope"})
        action = json.loads(body)
        self.server.actions.append(action)
        status, answer = self.server.answers.get(action.get("action"), (200, {"ok": True}))
        self.reply(status, answer)


def run_host(host, dll, session, script, *extra, timeout=180):
    r = subprocess.run([str(host), str(dll), "--session", str(session), "--script", script, *map(str, extra)],
                       capture_output=True, text=True, timeout=timeout)
    return r.returncode, r.stdout + r.stderr


def states(output):
    """Every page state the host printed after a step."""
    out = []
    for line in output.splitlines():
        if line.startswith("host: state ") or line.startswith("host: final "):
            try:
                out.append(json.loads(line.split(" ", 2)[2]))
            except ValueError:
                pass
    return out


def leftovers(out_dir, extra_patterns=()):
    """Processes whose command line names `out_dir` (or a pattern): none may be left by a test."""
    pats = [str(out_dir)] + list(extra_patterns)
    cond = " -or ".join(f"$_.CommandLine -like '*{p}*'" for p in pats)
    probe = subprocess.run(["powershell", "-NoProfile", "-Command",
                            f"Get-CimInstance Win32_Process | ? {{ $_.ProcessId -ne $PID -and $_.ProcessId -ne {os.getpid()} -and $_.ProcessId -ne {os.getppid()} -and $_.ParentProcessId -ne {os.getpid()} "
                            f"-and $_.CommandLine -and ({cond}) }} | % {{ $_.ProcessId.ToString() + ':' + $_.Name }}"], capture_output=True, text=True)
    return [l for l in probe.stdout.split() if l.strip()]
