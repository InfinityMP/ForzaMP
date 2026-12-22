"""Shared by the overlay's console tests (run_all.py): build the overlay and the toasts' stand-in host (its --selftest).

The repository root is given as an argument; nothing is written into it. Synthetic values only."""
import os, pathlib, subprocess

HERE = pathlib.Path(__file__).resolve().parent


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
