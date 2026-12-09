"""Run the overlay's console tests, one result line each, then "TOTAL n/m passed": the unit tests of the headers the overlay
compiles (ui_frames_test.cpp), the overlay build itself (build.ps1 -Release), and the stand-in hosts'
--selftest (the toast and overlay-page models' parsers; no DLL, no window, no network).

The end-to-end tests (v4_toasts/v4_toasts_test.py, v4_overlay/v4_overlay_test.py) are not run here: they need a D3D12 GPU, a
desktop, the built ForzaMP launcher and (v4_overlay) SendInput on the desktop; run them by hand.
Usage: python -I overlay/tests/run_all.py <out.txt> [<work dir>]   (MSVC as build.ps1 finds it)"""
import pathlib, subprocess, sys, tempfile, time

HERE = pathlib.Path(__file__).resolve().parent
OVERLAY = HERE.parent
sys.path.insert(0, str(HERE / "v4_toasts"))
sys.path.insert(0, str(HERE / "v4_overlay"))
import common  # noqa: E402
import overlay_common  # noqa: E402

out = pathlib.Path(sys.argv[1])
lines = []


def record(name, ok, started, tail=""):
    lines.append(f"{'PASS' if ok else 'FAIL':10} {time.time() - started:6.1f}s {name} {tail[:220]}")
    out.write_text("\n".join(lines) + "\n", encoding="utf-8")


def run(work):
    for test in ("ui_frames_test",):
        started = time.time()
        exe = work / f"{test}.exe"
        (work / "obj").mkdir(exist_ok=True)
        script = work / f"{test}.cmd"
        script.write_text(f'@call "{common.vcvars()}" >nul\r\ncl /nologo /std:c++20 /utf-8 /EHsc /MT /W4 /permissive- /O2 /DUNICODE '
                          f'/D_UNICODE /DWIN32_LEAN_AND_MEAN /DNOMINMAX "{HERE / (test + ".cpp")}" /Fo"{work / "obj"}\\\\" /Fe"{exe}"\r\n',
                          encoding="ascii")
        built = subprocess.run(["cmd", "/c", str(script)], capture_output=True, text=True)
        result = subprocess.run([str(exe)], capture_output=True, text=True, timeout=120) if exe.exists() else None
        ok = built.returncode == 0 and result is not None and result.returncode == 0
        tail = (result.stdout.strip().splitlines() or [""])[-1] if result else (built.stdout + built.stderr).strip()[-200:]
        record(test, ok, started, "" if ok else tail)
    started = time.time()
    try:
        common.build_overlay(OVERLAY.parent, work / "overlay")
        record("build.ps1", True, started)
    except SystemExit as error:
        record("build.ps1", False, started, str(error).splitlines()[-1])
    for folder, name, build_host in (("v4_toasts", "toasthost_v4.exe", common.build_host),
                                     ("v4_overlay", "overlayhost_v4.exe", overlay_common.build_host)):
        started = time.time()
        try:
            exe = build_host(OVERLAY.parent, work / folder, name)
            result = subprocess.run([str(exe), "--selftest"], capture_output=True, text=True, timeout=120)
            record(f"{folder}/{name} --selftest", result.returncode == 0, started, result.stdout.strip()[-200:])
        except SystemExit as error:
            record(f"{folder}/{name} --selftest", False, started, str(error).splitlines()[-1])


if len(sys.argv) > 2:
    work = pathlib.Path(sys.argv[2]).resolve()
    work.mkdir(parents=True, exist_ok=True)
    run(work)
else:
    with tempfile.TemporaryDirectory(prefix="overlay-tests-") as temporary:
        run(pathlib.Path(temporary))
passed = sum(line.startswith("PASS") for line in lines)
lines.append(f"TOTAL {passed}/{len(lines)} passed")
out.write_text("\n".join(lines) + "\n", encoding="utf-8")
print(lines[-1])
