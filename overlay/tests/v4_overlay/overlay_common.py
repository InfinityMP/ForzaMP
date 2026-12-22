"""Shared by the overlay's console tests (run_all.py): build the overlay page's stand-in host (its --selftest)."""
import pathlib, subprocess, sys

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "v4_toasts"))
import common  # noqa: E402  (the toasts' helpers: vcvars, build_overlay)

build_overlay = common.build_overlay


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
