"""Builds tests/eo_detect_test.c and stand-ins for ExtraOptions' winmm.dll (tests/fake_winmm.c,
with or without Fh2TweaksStatus, version resource the supported one / another / none) for Windows,
twice (the hook alone, supported 0.2.98; ExtraOptions.ForzaMP, FI_EO_BUILD, supported 0.6.1+dae2380), and
checks src/forzamp/eo_detect.c in each case, with the player's summary and its pt-BR text in
lang.c: absent, present on disk but not loaded (Wine without
the override), the supported build active (sync on; off with CarState=off), refused, another version,
no version, a winmm.dll that is not ExtraOptions, ExtraOptions' proxy and System32's winmm.dll
both in the process in either order (as with ExtraOptions they always are: the lookup by base name
may return either, so the module is looked up by its full path), and ExtraOptions still
"Waiting" (not active). The loaded file is renamed before the check, so
the result can only come from the mapped module.
Usage: python tests/eo_detect_test.py <zig>
On Linux, FH2_RUN is the command that runs the Windows test program (its words, then the .exe),
e.g. a Proton wine: FH2_RUN="/path/to/Proton/files/bin/wine"."""
import os, pathlib, shlex, shutil, subprocess, sys, tempfile

hook = pathlib.Path(__file__).resolve().parent.parent
sys.path.insert(0, str(hook))
import build  # noqa: E402  (its version_resource writer)

zig = sys.argv[1]
OK = "OK: requested tweaks applied in memory."
REFUSED = "REFUSED: unexpected loaded bytes at local_car_vehicle_controls_update. No patches applied."
# ExtraOptions' status while it waits for Azimuth: 0.2.98's, and 0.6.x's (shared/adapters/azimuth.c);
# the hook waits on the "Waiting " prefix of either
WAITING_0298 = "Waiting for Azimuth to load its original TLS helper."
WAITING_060 = "Waiting for Azimuth to prepare the loaded game."
# The two builds: the hook alone supports the player's ExtraOptions 0.2.98; ExtraOptions.ForzaMP
# (FI_EO_BUILD) its own 0.6.1+dae2380, and another ExtraOptions (0.2.98 there) is another version. The gate is
# numeric (FILEVERSION 0.6.1.0); the label (MOD_VERSION + the pinned upstream commit) is only shown.
# (name, defines, supported label, its numeric FILEVERSION (without the last .0), another version, the line's name,
#  the player's name, its "Waiting" status)
BUILDS = (
    ("hook", [], "0.2.98", "0.2.98", "0.2.88", "ExtraOptions 0.2.98", "ExtraOptions v0.2.98", WAITING_0298),
    ("extraoptions-forzamp", ["-DFI_EO_BUILD=1"], "0.6.1+dae2380", "0.6.1", "0.2.98",
     "ExtraOptions.ForzaMP (ExtraOptions 0.6.1+dae2380)", "ExtraOptions.ForzaMP (ExtraOptions v0.6.1+dae2380)", WAITING_060),
)


# name: (winmm.dll: None, or (status or None for no export, version or None), how it is loaded,
#        CarState, expected state, version, sync, a text the line has, a text the summary has)
def cases(supported, numeric, other, line_name, shown, waiting):
    v = numeric + ".0"
    return {
        "absent": (None, "none", "auto", 1, "", 0, "EO: not present", "not installed"),
        "on-disk-not-loaded": ((OK, v), "system", "auto", 1, "", 0, "WINEDLLOVERRIDES", "did not load"),
        "supported-ok": ((OK, v), "load", "auto", 2, supported, 1, f"EO: {line_name} present and active",
                         f"{shown} found: headlight and roof sync on."),
        "supported-ok-carstate-off": ((OK, v), "load", "off", 2, supported, 0, "CarState=off",
                                      f"{shown} found; headlight and roof sync is off"),
        "supported-refused": ((REFUSED, v), "load", "auto", 3, supported, 0,
                              f"EO: {line_name} present but not active (REFUSED", f"{shown} is installed but not active"),
        "other-version": ((OK, other + ".0"), "load", "auto", 4, other, 0,
                          f"ExtraOptions {other} present; not the supported {supported};",
                          f"ExtraOptions found, not v{supported} (headlight and roof sync needs v{supported}): "),
        "no-version": ((OK, None), "load", "auto", 4, "(no version)", 0, f"not the supported {supported}",
                       f"not v{supported}"),
        "foreign": ((None, v), "load", "auto", 5, "", 0, "not ExtraOptions", "is not ExtraOptions"),
        # Wine without WINEDLLOVERRIDES="winmm.dll=n,b": its own winmm, reported at the file's path
        "wine-builtin-at-path": ((OK, v), "load-builtin", "auto", 1, "", 0, "WINEDLLOVERRIDES", "did not load"),
        # ExtraOptions' proxy and the System32 winmm it forwards to, both in the process (always so
        # with ExtraOptions, from its first forwarded call), in both orders: found by its full path
        "two-winmm-proxy-first": ((OK, v), "load+system", "auto", 2, supported, 1, "headlight and roof sync on",
                                  f"{shown} found"),
        "two-winmm-system-first": ((OK, v), "system+load", "auto", 2, supported, 1, "headlight and roof sync on",
                                   f"{shown} found"),
        # still between arming its loader and patching (only a caller off the game's threads sees
        # it): the state is not OK
        "supported-waiting": ((waiting, v), "load", "auto", 3, supported, 0, "present but not active (Waiting",
                              f"{shown} is installed but not active"),
    }


LOADS = ("load", "load+system", "system+load")

def check_case(tmp, exe, run, name, winmm, how, carstate, state, version, sync, text, summary):
    folder = tmp / name
    folder.mkdir(parents=True)
    shutil.copy(exe, folder / exe.name)
    if winmm:
        status, file_version = winmm
        obj, res = folder / "fake_winmm.obj", folder / "version.res"
        flags = ["-DWITH_STATUS", f"-DFAKE_STATUS=\"{status}\""] if status else []
        subprocess.run([zig, "cc", "-target", "x86_64-windows-gnu", "-c", "-O1", *flags,
                        str(hook / "tests" / "fake_winmm.c"), "-o", str(obj)], check=True)
        link = [zig, "lld-link", "/dll", "/noentry", "/machine:x64", "/out:" + str(folder / "winmm.dll"), str(obj)]
        if file_version:
            res.write_bytes(build.version_resource(file_version))
            link.append(str(res))
        subprocess.run(link, check=True, capture_output=True)
    if how == "load-builtin" and not run:
        print(f"{name:26} skipped (Windows has no builtin winmm)")
        return 0
    env = dict(os.environ)
    if how in LOADS:
        env["WINEDLLOVERRIDES"] = "winmm.dll=n,b"  # as the launcher starts the game with EO (Wine)
    else:
        env.pop("WINEDLLOVERRIDES", None)
    arguments = ["load" if how == "load-builtin" else how, carstate] + (["rename"] if how in LOADS else [])
    done = subprocess.run(run + [str(folder / exe.name)] + arguments, capture_output=True, env=env)
    out = done.stdout.decode("utf-8", "replace").replace("\r\n", "\n")
    got = dict(line.split("=", 1) for line in out.splitlines() if "=" in line and not line.startswith("not_yet"))
    problems = []
    if "not_yet=1 sync_before=0" not in out:
        problems.append("something was known before the first game callback")
    if got.get("before") != "0":
        problems.append("a winmm.dll was in the process before the case")
    if how in LOADS and run and got.get("renamed") != "1":
        problems.append("the loaded file could not be renamed")
    if how in ("load+system", "system+load") and got.get("two") != "1":
        problems.append("the two winmm modules were not both loaded")
    for key, want in (("state", str(state)), ("version", version), ("sync", str(sync)),
                      ("follows", "1" if state == 4 else "0")):
        if got.get(key) != want:
            problems.append(f"{key}={got.get(key)!r}, expected {want!r}")
    if text not in got.get("line", "") or text not in got.get("log", ""):
        problems.append(f"line/log without {text!r}: {got.get('line')!r}")
    if summary not in got.get("summary", ""):
        problems.append(f"summary without {summary!r}: {got.get('summary')!r}")
    if got.get("translated") != "1":
        problems.append(f"no pt-BR text in lang.c for the summary {got.get('summary')!r}")
    if state == 2 and got.get("status") != (winmm[0] if winmm else ""):
        problems.append(f"status {got.get('status')!r}")
    extra = f"  (by base name: {got.get('by_name')})" if "by_name" in got else ""
    print(f"{name:26} {'ok' if not problems and not done.returncode else 'FAIL'}  {got.get('line', '')}{extra}")
    for p in problems:
        print("   ", p)
    return int(bool(problems) or bool(done.returncode))


with tempfile.TemporaryDirectory() as tmp:
    tmp = pathlib.Path(tmp)
    run = shlex.split(os.environ.get("FH2_RUN", ""))
    failures = 0
    for build_name, defines, supported, numeric, other, line_name, shown, waiting in BUILDS:
        print(f"--- {build_name} build (supported {supported})", flush=True)
        exe = tmp / f"eo_detect_test_{build_name}.exe"
        subprocess.run([zig, "cc", "-target", "x86_64-windows-gnu", "-O1", "-Wall", "-Wextra", "-Werror",
                        "-Wno-unused-function", *defines, str(hook / "tests" / "eo_detect_test.c"), "-o", str(exe)],
                       check=True)
        for name, case in cases(supported, numeric, other, line_name, shown, waiting).items():
            failures += check_case(tmp / build_name, exe, run, name, *case)
    print("eo_detect_test: ok" if not failures else f"eo_detect_test: {failures} failure(s)")
    sys.exit(1 if failures else 0)