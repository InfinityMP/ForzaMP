#!/usr/bin/env python3
"""FH2's built-in drivatars: the models of the game's own offline AI, from
`media/drivatarglobalcache/DefaultCache.bin`, as `fh2/drivatars-builtin.json`.

    python3 -I tools/gamedata/extract_drivatars.py <DefaultCache.bin> <out.json>

The port of crates/fi-gamedata-build/src/drivatars.rs (same bytes, same limits): only the model
and its two levels are read (Segments, Curves, UserInfo, UserSkillLevel, wristbandLevel); the
records' gamertags, XUIDs and ids are never read, so none of them reaches the table. The file is
a u32 version (4), a u32 count (at most 1024), then `count` native DrivatarRacingInfo records of
9808 bytes, each followed by 8 bytes (the last may lack them). A record whose segment or curve
count is beyond its capacity or whose number is not finite is left out. The table is game data:
it stays in the operator's folder and is never published.
"""

import json
import math
import os
import struct
import sys

TABLE = "fh2/drivatars-builtin.json"
SOURCE = "media/drivatarglobalcache/DefaultCache.bin"
VERSION = 4
MAX_FILE = 16 << 20
MAX_RECORDS = 1024
RECORD = 9808
STRIDE = 9816
SEGMENTS = 80
SEGMENT_COUNT = 76
MAX_SEGMENTS = 200
SEGMENT = 44
CURVES = 8884
CURVE_COUNT = 8880
MAX_CURVES = 20
CURVE = 40
USER_INFO = 9684
SKILL = 9800
WRISTBAND = 9804

BASE_FIELDS = [
    "timeRatioMean", "timeRatioVariance", "timeRatioTime", "cornerCuttingMean", "cornerCuttingTime",
    "goingWideMean", "goingWideTime", "goingOffMean", "goingOffTime",
]
INFO_FIELDS = [
    "blockingMean", "blockingTime", "sideswipeMean", "sideswipeTime", "temperamentMean",
    "temperamentTime", "lastUpdateTime", "lineSelectorRelativeSpeed", "lineSelectorTimeToCollision",
    "lineSelectorDistanceToCollision", "lineSelectorDistanceToGrass", "lineSelectorOutOfBounds",
    "lineSelectorOffTrack", "lineSelectorCar", "lineSelectorOffLine", "lineSelectorOutsidePass",
    "lineSelectorChangePassSides", "racingLineOffsetMean", "racingLineOffsetVariance",
    "racingLineOffsetTime",
]


def _u32(b, at):
    return struct.unpack_from("<I", b, at)[0]


def _i32(b, at):
    return struct.unpack_from("<i", b, at)[0]


def _numbers(b, at, fields):
    """{field: f32 as float} in order, or None when one is not finite."""
    out = {}
    for i, k in enumerate(fields):
        x = struct.unpack_from("<f", b, at + 4 * i)[0]
        if not math.isfinite(x):
            return None
        out[k] = x
    return out


def _model(r):
    """One record's model, or None (a count beyond capacity or a number not finite)."""
    segments, curves = _u32(r, SEGMENT_COUNT), _u32(r, CURVE_COUNT)
    if segments > MAX_SEGMENTS or curves > MAX_CURVES:
        return None
    base = _numbers(r, USER_INFO, BASE_FIELDS)
    rest = _numbers(r, USER_INFO + 36, INFO_FIELDS)
    if base is None or rest is None:
        return None
    info = {"base": base, **rest}
    curve_list = []
    for i in range(curves):
        at = CURVES + i * CURVE
        b = _numbers(r, at, BASE_FIELDS)
        if b is None:
            return None
        curve_list.append({"base": b, "curveTypeId": _i32(r, at + 36)})
    segment_list = []
    for i in range(segments):
        at = SEGMENTS + i * SEGMENT
        b = _numbers(r, at, BASE_FIELDS)
        if b is None:
            return None
        segment_list.append({"base": b, "localSegmentId": _i32(r, at + 36), "trackId": _i32(r, at + 40)})
    return {
        "skill": _i32(r, SKILL),
        "wristbandLevel": _u32(r, WRISTBAND),
        "info": info,
        "curveTypes": curve_list,
        "segmentInformation": segment_list,
    }


def table(cache):
    """(json text, written, skipped) of a DefaultCache.bin's bytes; ValueError when it is not a
    version-4 cache of whole records."""
    if len(cache) < 8:
        raise ValueError("is shorter than its header")
    version = _u32(cache, 0)
    if version != VERSION:
        raise ValueError(f"is version {version}, not {VERSION}")
    count = _u32(cache, 4)
    if count > MAX_RECORDS:
        raise ValueError(f"lists more than {MAX_RECORDS} drivatars")
    need = 8 if count == 0 else 8 + (count - 1) * STRIDE + RECORD
    if len(cache) < need:
        raise ValueError(f"holds fewer bytes than its {count} drivatars")
    drivatars = []
    for i in range(count):
        at = 8 + i * STRIDE
        m = _model(cache[at:at + RECORD])
        if m is not None:
            drivatars.append(m)
    text = json.dumps({"version": version, "drivatars": drivatars}, separators=(",", ":")) + "\n"
    return text, len(drivatars), count - len(drivatars)


def read_bounded(path):
    """The file's bytes; OSError when it is not a file or is larger than MAX_FILE."""
    with open(path, "rb") as f:
        if os.fstat(f.fileno()).st_size > MAX_FILE:
            raise OSError(f"{path} is larger than {MAX_FILE} bytes")
        data = f.read(MAX_FILE + 1)
    if len(data) > MAX_FILE:
        raise OSError(f"{path} is larger than {MAX_FILE} bytes")
    return data


def main(argv):
    if len(argv) != 3:
        print(__doc__.strip(), file=sys.stderr)
        return 2
    try:
        text, _, skipped = table(read_bounded(argv[1]))
    except (OSError, ValueError) as e:
        print(f"{argv[1]}: {e}; no built-in drivatars", file=sys.stderr)
        return 1
    if skipped:
        print(f"{argv[1]}: {skipped} built-in drivatars left out (malformed)", file=sys.stderr)
    os.makedirs(os.path.dirname(os.path.abspath(argv[2])), exist_ok=True)
    with open(argv[2], "w", encoding="utf-8", newline="\n") as f:
        f.write(text)
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
