"""The hook's shared code names no game (W8): every game's code is in src/games/<game>/, behind FiGameOps
(src/games/game_ops.h) and its profile row; shared code asks the selected game's ops or reads its row, never "is this FH2".

Scans hook/src/**/*.[ch] except src/games/<game>/ (a game's own folder) and src/games/registry.* (the one list of the
games), with comments stripped, and fails on:
- FI_GAME_<game>, FI_STATE_<game>, FI_<game>_*, fi_<game>_* (a game's constants and functions);
- a game's id as a token in code (fh2, FM5, ...), or exactly as a string ("fh2");
- a game's id inside an identifier (FH2_AZIMUTH_H, fh2online_*: W11);
- a game's name in a string (FH2, FM5, FH3: build it from the profile's name), or a game's id anywhere inside one, any
  case (FH2Online, X-Fh2-, fh2inf:, FH2_ExtraOptions: W11): a value the wire fixes is src/core/fi_wire.h's, the one
  shared file this check exempts, and shared code spells it from there;
- FI_FEATURE_*, fi_game_has( (the old one-game capability flags);
- GAME_TIMESTAMP, GAME_IMAGE_SIZE (FH2's identity), fi_game_profiles[0], a profile's id compared;
and anywhere in src/: a game folder that includes another game's folder, shared code that includes a game's file (only
the registry does), and two .c files with the same stem (the object names are the stems).

Usage: python -I hook/tools/check_game_names.py [--baseline FILE] [--write-baseline FILE]
With --baseline, the offences listed there (one "path: pattern" per line, any order; a line starting with # is the
reason for the entries after it) are tolerated and every one of them must still occur: the list only shrinks (a ratchet). Exit 0 clean, 1 offences (printed)."""
import argparse
import pathlib
import re
import sys

HOOK = pathlib.Path(__file__).resolve().parent.parent
SRC = HOOK / "src"
GAME = r"(?:FH|FM)\d+"
game = r"(?:fh|fm)\d+"
CODE = [
    ("FI_GAME_<game>", re.compile(r"\bFI_GAME_" + GAME + r"\b")),
    ("FI_STATE_<game>", re.compile(r"\bFI_STATE_" + GAME + r"\b")),
    ("FI_<game>_*", re.compile(r"\bFI_" + GAME + r"_\w+")),
    ("fi_<game>_*", re.compile(r"\bfi_" + game + r"_\w+")),
    ("a game id token", re.compile(r"\b(?:" + game + "|" + GAME + r")\b")),
    ("FI_FEATURE_*", re.compile(r"\bFI_FEATURES?_\w+")),
    ("fi_game_has(", re.compile(r"\bfi_game_has\s*\(")),
    ("GAME_TIMESTAMP/GAME_IMAGE_SIZE", re.compile(r"\bGAME_(?:TIMESTAMP|IMAGE_SIZE)\b")),
    ("fi_game_profiles[0]", re.compile(r"\bfi_game_profiles\s*\[\s*0\s*\]")),
    ("a profile id compared", re.compile(r"\bfi_game_profile\s*\(\s*\)\s*->\s*id\b")),
    ("a game id inside an identifier", re.compile(r"\b\w*?(?:" + game + "|" + GAME + r")\w*", re.I)),
]
STRING = [
    ("a game id string", re.compile(r'^' + game + r'$', re.I)),
    ("a game name in a string", re.compile(r"\b" + GAME + r"\b")),
    ("a game id inside a string", re.compile(game, re.I)),
]
# W11: the wire's own bytes (X-Fh2-*, FH2Online/1, fh2inf:, ...), named for shared code; only a later batch renames the wire.
WIRE = "core/fi_wire.h"
TOKENS = re.compile(r'//[^\n]*|/\*.*?\*/|"(?:\\.|[^"\\\n])*"|\'(?:\\.|[^\'\\\n])*\'', re.S)


def shared(path):
    relative = path.relative_to(SRC).as_posix()
    if not relative.startswith("games/"):
        return True
    rest = relative[len("games/"):]
    return "/" not in rest and not rest.startswith("registry.")


def offences(path):
    """(line, pattern) for each offence in one shared file."""
    text = path.read_text(encoding="utf-8", errors="replace")
    found = []
    code = []
    last = 0
    for match in TOKENS.finditer(text):
        code.append((last, text[last:match.start()]))
        token = match.group(0)
        if token.startswith('"'):
            body = token[1:-1]
            line = text.count("\n", 0, match.start()) + 1
            for name, pattern in STRING:
                if pattern.search(body):
                    found.append((line, name))
            code.append((match.start(), '""'))
        elif token.startswith("'"):
            code.append((match.start(), "' '"))
        else:
            code.append((match.start(), "\n" * token.count("\n")))
        last = match.end()
    code.append((last, text[last:]))
    stripped = "".join(piece for _, piece in code)
    for name, pattern in CODE:
        for match in pattern.finditer(stripped):
            found.append((stripped.count("\n", 0, match.start()) + 1, name))
    return found


def check():
    problems = []  # (key, detail): key "path: pattern" is what a baseline lists
    for path in sorted(SRC.rglob("*.[ch]")):
        relative = path.relative_to(HOOK).as_posix()
        if shared(path) and path.relative_to(SRC).as_posix() != WIRE:
            for line, name in offences(path):
                problems.append((f"{relative}: {name}", f"{relative}:{line}: {name}"))
        registry = path.relative_to(SRC).as_posix().startswith("games/registry.")
        own = None if shared(path) or registry else path.relative_to(SRC / "games").parts[0]
        text = path.read_text(encoding="utf-8", errors="replace")
        for match in re.finditer(r'#\s*include\s*"([^"]+)"', text):
            target = (path.parent / match.group(1)).resolve()
            try:
                parts = target.relative_to((SRC / "games").resolve()).parts
            except ValueError:
                continue
            if len(parts) > 1 and parts[0] != own and not registry:
                line = text.count("\n", 0, match.start()) + 1
                what = "includes another game" if own else "includes a game's file"
                problems.append((f"{relative}: {what}", f"{relative}:{line}: includes {match.group(1)}"))
    stems = {}
    for path in sorted(SRC.rglob("*.c")):
        stems.setdefault(path.stem, []).append(path.relative_to(HOOK).as_posix())
    for stem, paths in stems.items():
        if len(paths) > 1:
            problems.append((f"{paths[0]}: duplicate stem", "duplicate object stem " + stem + ": " + ", ".join(paths)))
    return problems


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--baseline", type=pathlib.Path)
    parser.add_argument("--write-baseline", type=pathlib.Path)
    options = parser.parse_args()
    problems = check()
    keys = sorted({key for key, _ in problems})
    if options.write_baseline:
        options.write_baseline.write_text("".join(key + "\n" for key in keys), encoding="utf-8", newline="\n")
        print(f"{len(keys)} offences written to {options.write_baseline}")
        return 0
    allowed = set()
    if options.baseline:
        allowed = {line.strip() for line in options.baseline.read_text(encoding="utf-8").splitlines()
                   if line.strip() and not line.strip().startswith("#")}
    new = [detail for key, detail in problems if key not in allowed]
    gone = sorted(allowed - set(keys))
    for detail in new:
        print("game name in shared code: " + detail)
    for key in gone:
        print("fixed, take it out of the baseline: " + key)
    if new or gone:
        return 1
    print(f"check_game_names: ok ({len(keys)} baselined offences)" if keys else "check_game_names: ok")
    return 0


if __name__ == "__main__":
    sys.exit(main())
