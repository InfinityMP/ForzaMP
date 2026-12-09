"""Run every hook/tests/*_test.py, one result line each, then "TOTAL n/m passed" (and how many were skipped).

Usage (from anywhere): python -I hook/tests/run_all.py <out.txt>
FI_ZIG names zig 0.15.2 (default: zig on PATH) and FI_GAMES the folder that holds Azimuth and the games. The tests only read Azimuth and the
games' executables (never write or launch either); a test that needs one of them is SKIPPED when it is not installed. No
__pycache__ lands in the tree (PYTHONDONTWRITEBYTECODE=1).
"""
import os, pathlib, subprocess, sys, time

os.environ['PYTHONDONTWRITEBYTECODE'] = '1'

ZIG = os.environ.get("FI_ZIG", "zig")
GAMES = pathlib.Path(os.environ.get("FI_GAMES", "games"))
AZIMUTH = str(GAMES / "Azimuth" / "azimuth.exe")  # the official Azimuth (1.0.4), read only: never written or launched
MOUNT = str(GAMES / "Forza" / "ForzaHorizon2" / "Mount")
# the games' executables, read only (profile_exe_test: each profile row's patch bytes)
EXES = [str(GAMES / "Forza" / game / "Mount" / "forza_durango_release_final.exe")
        for game in ("ForzaHorizon2", "ForzaMotorsport5", "ForzaHorizon3")]

tests = pathlib.Path(__file__).resolve().parent
hook = tests.parent
out = pathlib.Path(sys.argv[1])
ARGS = {
    "eo_sites_test.py": [],
    "fh3_sites_test.py": [],
    "eo_route_gates_test.py": [MOUNT],
    "game_patch_test.py": [ZIG, AZIMUTH, MOUNT],
    "host_patch_test.py": [ZIG, AZIMUTH, "1.0.4"],
    "profile_exe_test.py": [ZIG, *EXES],
}
# the installed files a test reads; it is skipped when one is missing
NEEDS = {
    "eo_route_gates_test.py": [MOUNT],
    "game_patch_test.py": [AZIMUTH, MOUNT],
    "host_patch_test.py": [AZIMUTH],
    "profile_exe_test.py": EXES,
}
lines = []
for test in sorted(tests.glob("*_test.py")):
    args = ARGS.get(test.name, [ZIG])
    missing = [path for path in NEEDS.get(test.name, []) if not os.path.exists(path)]
    started = time.time()
    if missing:
        status, tail = "SKIP", [f"not installed: {missing[0]}"]
    else:
        try:
            result = subprocess.run([sys.executable, str(test), *args], cwd=hook, capture_output=True, text=True,
                                    errors="replace", timeout=420)
            status = "PASS" if result.returncode == 0 else f"FAIL({result.returncode})"
            tail = (result.stderr or result.stdout).strip().splitlines()[-1:] if result.returncode else []
        except subprocess.TimeoutExpired:
            status, tail = "TIMEOUT", []
    lines.append(f"{status:10} {time.time() - started:6.1f}s {test.name} {' | '.join(tail)[:220]}")
    out.write_text("\n".join(lines) + "\n", encoding="utf-8")
passed = sum(line.startswith("PASS") for line in lines)
skipped = sum(line.startswith("SKIP") for line in lines)
lines.append(f"TOTAL {passed}/{len(lines) - skipped} passed, {skipped} skipped")
out.write_text("\n".join(lines) + "\n", encoding="utf-8")
print(lines[-1])
