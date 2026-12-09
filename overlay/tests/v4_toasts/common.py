"""Shared by the 4.0 toasts tests (private, AGENTS.md rule 1): build the overlay and the stand-in host, a fixture
launcher (GET /local/v1/toasts with the launcher's own answer as a fixture, POST .../action recorded), a session file.

The repository root is given as an argument; nothing is written into it. Synthetic values only."""
import http.server, json, os, pathlib, subprocess, threading, urllib.parse

HERE = pathlib.Path(__file__).resolve().parent
MONO = HERE.parents[2]


def vcvars():
    vswhere = pathlib.Path(os.environ["ProgramFiles(x86)"]) / "Microsoft Visual Studio/Installer/vswhere.exe"
    vs = subprocess.run([str(vswhere), "-latest", "-products", "*", "-requires", "Microsoft.VisualStudio.Component.VC.Tools.x86.x64",
                         "-property", "installationPath"], capture_output=True, text=True).stdout.strip()
    if not vs:
        raise SystemExit("MSVC (Visual Studio with the C++ tools) was not found")
    return pathlib.Path(vs) / "VC/Auxiliary/Build/vcvars64.bat"


def build_overlay(fork, out):
    """overlay/build.ps1 into `out`: out/forzamp-overlay.dll."""
    out.mkdir(parents=True, exist_ok=True)
    r = subprocess.run(["powershell", "-NoProfile", "-File", str(fork / "overlay/build.ps1"), "-OutputDirectory", str(out)],
                       capture_output=True, text=True)
    if r.returncode or not (out / "forzamp-overlay.dll").exists():
        raise SystemExit("the overlay did not build:\n" + (r.stdout + r.stderr)[-3000:])
    return out / "forzamp-overlay.dll"


def build_host(fork, out, name="toasthost_v4.exe"):
    out.mkdir(parents=True, exist_ok=True)
    (out / "obj").mkdir(exist_ok=True)
    exe = out / name
    script = out / "build_host.cmd"
    script.write_text(f'@call "{vcvars()}" >nul\r\ncl /nologo /std:c++20 /utf-8 /EHsc /MT /W4 /O2 /DUNICODE /D_UNICODE /DWIN32_LEAN_AND_MEAN /DNOMINMAX '
                      f'/I"{fork / "overlay/include"}" /I"{fork / "overlay/src/v4"}" "{HERE / "toasthost_v4.cpp"}" '
                      f'/Fo"{out / "obj"}\\\\" /Fe"{exe}" /link user32.lib\r\n', encoding="ascii")
    r = subprocess.run(["cmd", "/c", str(script)], capture_output=True, text=True)
    if r.returncode or not exe.exists():
        raise SystemExit("the host did not build:\n" + (r.stdout + r.stderr)[-3000:])
    return exe


def write_session(path, port, token):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(f'# synthetic\nlauncher = "127.0.0.1:{port}"\nlauncher_token = "{token}"\ngame = "fh2"\n', encoding="utf-8")


class FixtureLauncher(http.server.ThreadingHTTPServer):
    """GET /local/v1/toasts: the fixture (the launcher's own --toasts-json answer), seq as the fixture says; a long poll
    with the same seq waits (at most `wait`) for set(). POST /local/v1/toasts/{id}/action: recorded, 200."""
    daemon_threads = True

    def __init__(self, token, answer):
        super().__init__(("127.0.0.1", 0), FixtureHandler)
        self.token = token
        self.answer = answer
        self.actions = []
        self.gets = []
        self.changed = threading.Condition()
        threading.Thread(target=self.serve_forever, daemon=True).start()

    def handle_error(self, request, client_address):
        pass

    def set(self, answer):
        with self.changed:
            self.answer = answer
            self.changed.notify_all()


class FixtureHandler(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, *args):
        pass

    def reply(self, status, body):
        data = json.dumps(body).encode() if not isinstance(body, (bytes, str)) else (body.encode() if isinstance(body, str) else body)
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def authorized(self):
        return self.headers.get("Authorization") == f"Bearer {self.server.token}"

    def do_GET(self):
        url = urllib.parse.urlparse(self.path)
        if url.path != "/local/v1/toasts":
            return self.reply(404, {"state": "nope"})
        if not self.authorized():
            return self.reply(401, {"state": "unauthorized"})
        q = urllib.parse.parse_qs(url.query)
        self.server.gets.append(self.path)
        with self.server.changed:
            answer = self.server.answer
            if "wait" in q and "seq" in q and int(q["seq"][0]) == json.loads(answer)["seq"]:
                self.server.changed.wait(min(int(q["wait"][0]), 25))
                answer = self.server.answer
        self.reply(200, answer)

    def do_POST(self):
        body = self.rfile.read(int(self.headers.get("Content-Length") or 0))
        parts = self.path.split("/")
        if len(parts) == 6 and parts[1:4] == ["local", "v1", "toasts"] and parts[5] == "action" and self.authorized():
            self.server.actions.append((urllib.parse.unquote(parts[4]), json.loads(body)))
            return self.reply(200, {"ok": True})
        self.reply(404, {"state": "nope"})


class PassThrough(http.server.ThreadingHTTPServer):
    """In front of M1FakeSeatServer: the launcher's HttpClient sends JSON bodies chunked, which the fake's HttpListener
    handler does not read; this hands them on with a Content-Length (as the H1 end-to-end did). Records each route."""
    daemon_threads = True

    def __init__(self, target_port):
        super().__init__(("127.0.0.1", 0), PassHandler)
        self.target_port = target_port
        self.seen = []
        threading.Thread(target=self.serve_forever, daemon=True).start()

    def handle_error(self, request, client_address):
        pass


class PassHandler(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, *args):
        pass

    def body(self):
        if self.headers.get("Transfer-Encoding", "").lower() == "chunked":
            data = b""
            while True:
                size = int(self.rfile.readline().strip().split(b";")[0], 16)
                if size == 0:
                    self.rfile.readline()
                    return data
                data += self.rfile.read(size)
                self.rfile.readline()
        n = int(self.headers.get("Content-Length") or 0)
        return self.rfile.read(n) if n else None

    def go(self):
        import urllib.error, urllib.request
        data = self.body()
        if data and self.path == "/seat/v1/presence":  # the launcher sends the name folded to lower case; the fake compares it exactly
            data = data.replace(b'"name":"devrider1"', b'"name":"DevRider1"')
        req = urllib.request.Request(f"http://127.0.0.1:{self.server.target_port}{self.path}", data=data, method=self.command)
        for k, v in self.headers.items():
            if k.lower() not in ("host", "content-length", "transfer-encoding", "connection"):
                req.add_header(k, v)
        try:
            with urllib.request.urlopen(req, timeout=30) as r:
                code, answer = r.status, r.read()
        except urllib.error.HTTPError as e:
            code, answer = e.code, e.read()
        self.server.seen.append((self.command, self.path.split("?")[0], code))
        self.send_response(code)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(answer)))
        self.end_headers()
        self.wfile.write(answer)

    do_GET = do_POST = do_PUT = do_DELETE = go


def run_host(host, dll, session, out_png, state, *extra, timeout=60):
    r = subprocess.run([str(host), str(dll), "--session", str(session), "--out", str(out_png), "--state", str(state), *map(str, extra)],
                       capture_output=True, text=True, timeout=timeout)
    return r.returncode, r.stdout + r.stderr
