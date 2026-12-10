"""Synthetic tests of build.py, manifest.py and extract_schema.py's registration scan:
python3 -I tools/gamedata/test_gamedata_tools.py"""

import hashlib
import json
import os
import sqlite3
import struct
import subprocess
import sys
import tempfile
import unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import build  # noqa: E402
import extract_drivatars  # noqa: E402
import extract_fh2  # noqa: E402
import extract_schema  # noqa: E402

HERE = os.path.dirname(os.path.abspath(__file__))


def manifest(*args):
    return subprocess.run([sys.executable, "-I", os.path.join(HERE, "manifest.py"), *args],
                          capture_output=True, text=True)


class ManifestTest(unittest.TestCase):
    def test_write_lists_every_file_and_check_sees_a_change(self):
        with tempfile.TemporaryDirectory() as d:
            os.makedirs(os.path.join(d, "fh2"))
            with open(os.path.join(d, "fh2", "a.json"), "wb") as f:
                f.write(b"{}")
            self.assertEqual(manifest("write", d).returncode, 0)
            with open(os.path.join(d, "manifest.json")) as f:
                m = json.load(f)
            self.assertEqual(m, {"format": "fi-gamedata/1",
                                 "files": {"fh2/a.json": hashlib.sha256(b"{}").hexdigest()}})
            self.assertEqual(manifest("check", d).returncode, 0)
            with open(os.path.join(d, "fh2", "a.json"), "wb") as f:
                f.write(b"{ }")
            self.assertEqual(manifest("check", d).returncode, 1)


class LiveryShapesTest(unittest.TestCase):
    def test_the_union_of_vinyl_and_decal_ids_sorted_once(self):
        db = sqlite3.connect(":memory:")
        db.execute("CREATE TABLE Livery_VinylsDecals (ID INTEGER, Path TEXT)")
        db.execute("CREATE TABLE Livery_Decals (ID INTEGER, MakeID INTEGER)")
        db.executemany("INSERT INTO Livery_VinylsDecals VALUES (?, 'synthetic')", [(9,), (3,), (5,)])
        db.executemany("INSERT INTO Livery_Decals VALUES (?, 1)", [(5,), (2,)])
        out = extract_fh2.livery_shapes(db, {"file": "gamedbRC.slt", "sha256": "00"})
        self.assertEqual(json.loads(out), {"ids": [2, 3, 5, 9], "source": {"file": "gamedbRC.slt", "sha256": "00"}})
        self.assertNotIn("synthetic", out)


class BuildTest(unittest.TestCase):
    def test_the_plan_follows_the_options(self):
        plan = build.steps({"out": "/o", "fh2": "/g", "packs": "/p", "fm5_exe": "/f.exe"})
        self.assertEqual([p[0] for p in plan], build.BUILT[:5] + ["fm5/xtsw-schema.json"])
        catalog = [p for p in plan if p[0] == "fh2/catalog.json"][0]
        self.assertEqual(catalog[2][0], os.path.join("/g", "media", "stripped", "gamedbRC.slt"))
        self.assertEqual(build.steps({"out": "/o"}), [])

    def test_every_file_the_server_reads_is_listed_once(self):
        files = build.BUILT + build.MANUAL
        self.assertEqual(len(files), len(set(files)))
        self.assertEqual(len(files), 16)

    def test_missing_files_stop_the_build(self):
        with tempfile.TemporaryDirectory() as d:
            self.assertEqual(build.main(["build.py", "--out", d]), 1)
            # Without --packs an empty pack list is written; the rest stays missing.
            self.assertTrue(os.path.isfile(os.path.join(d, "fh2", "packs.json")))
            self.assertNotIn("fh2/packs.json", build.missing(d))
            self.assertIn("fh2/catalog.json", build.missing(d))
            self.assertFalse(os.path.exists(os.path.join(d, "manifest.json")))

    def test_the_published_tables_are_copied(self):
        with tempfile.TemporaryDirectory() as tables, tempfile.TemporaryDirectory() as out:
            for name in build.MANUAL:
                os.makedirs(os.path.join(tables, os.path.dirname(name)), exist_ok=True)
                with open(os.path.join(tables, name), "w") as f:
                    f.write(name)
            self.assertEqual(build.copy_tables(out, tables), build.MANUAL)
            with open(os.path.join(out, "fh2", "economy.json")) as f:
                self.assertEqual(f.read(), "fh2/economy.json")
            self.assertEqual(sorted(build.missing(out)), sorted(build.BUILT))
            # Without FM5 its schema is not required.
            self.assertEqual(sorted(build.missing(out, fm5=False)),
                             sorted(f for f in build.BUILT if f not in build.FM5))

    def test_a_server_without_fm5_gets_a_complete_directory(self):
        with tempfile.TemporaryDirectory() as out:
            for name in build.BUILT:
                if name in build.FM5:
                    continue
                os.makedirs(os.path.join(out, os.path.dirname(name)), exist_ok=True)
                with open(os.path.join(out, name), "w") as f:
                    f.write("{}")
            # The published tables come from this tree's gamedata/ (the copy step).
            if os.path.isdir(build.TABLES) and all(
                    os.path.isfile(os.path.join(build.TABLES, m)) for m in build.MANUAL):
                self.assertEqual(build.main(["build.py", "--out", out]), 0)
                with open(os.path.join(out, "manifest.json")) as f:
                    listed = json.load(f)["files"]
                self.assertNotIn("fm5/xtsw-schema.json", listed)
                self.assertIn("fh2/catalog.json", listed)


def synthetic_cache(records, tail=True):
    """A DefaultCache.bin of `records` (skill, wristband, segments, curves, nan): names and XUIDs
    are filled with values a reader must never pass on."""
    out = struct.pack("<II", 4, len(records))
    for i, (skill, wristband, segments, curves, nan) in enumerate(records):
        b = bytearray(9816)
        name = ("SECRETTAG%d" % i).encode("utf-16-le")
        b[0:len(name)] = name
        struct.pack_into("<Q", b, 40, 0x0123456789ABCDEF + i)
        struct.pack_into("<I", b, 76, len(segments))
        for j, (local, track) in enumerate(segments):
            struct.pack_into("<f", b, 80 + j * 44, 1.25)
            struct.pack_into("<ii", b, 80 + j * 44 + 36, local, track)
        struct.pack_into("<I", b, 8880, len(curves))
        for j, c in enumerate(curves):
            struct.pack_into("<f", b, 8884 + j * 40 + 8, 3.0)
            struct.pack_into("<i", b, 8884 + j * 40 + 36, c)
        struct.pack_into("<f", b, 9684, 0.1 * (i + 1))
        struct.pack_into("<f", b, 9684 + 36, float("nan") if nan else 0.0)
        struct.pack_into("<i", b, 9800, skill)
        struct.pack_into("<I", b, 9804, wristband)
        out += bytes(b)
    return out if tail or not records else out[:-8]


class DrivatarsTest(unittest.TestCase):
    RECORDS = [(1, 5, [(7, 31), (8, 31)], [4], False), (2, 9, [], [], False), (3, 1, [], [], True)]

    def test_models_only_and_a_malformed_record_is_left_out(self):
        text, written, skipped = extract_drivatars.table(synthetic_cache(self.RECORDS, tail=False))
        self.assertEqual((written, skipped), (2, 1))
        self.assertTrue(text.endswith("}\n") and "\n" not in text[:-1] and " " not in text)
        self.assertNotIn("SECRET", text)
        t = json.loads(text)
        self.assertEqual([d["skill"] for d in t["drivatars"]], [1, 2])
        self.assertEqual(t["drivatars"][0]["segmentInformation"][1]["trackId"], 31)
        self.assertEqual(t["drivatars"][0]["curveTypes"][0]["curveTypeId"], 4)
        self.assertEqual(t["drivatars"][1]["wristbandLevel"], 9)
        self.assertEqual(t["drivatars"][0]["info"]["base"]["timeRatioMean"], struct.unpack("<f", struct.pack("<f", 0.1))[0])

    def test_a_bad_header_or_size_is_refused(self):
        good = synthetic_cache(self.RECORDS)
        for bad in (b"", good[:7], struct.pack("<II", 3, 0), struct.pack("<II", 4, 1025), good[:-8 - 1]):
            with self.assertRaises(ValueError):
                extract_drivatars.table(bad)
        self.assertEqual(extract_drivatars.table(struct.pack("<II", 4, 0))[1:], (0, 0))
        # Over-capacity counts leave the record out, never read past it.
        r = bytearray(synthetic_cache([(1, 1, [], [], False)]))
        struct.pack_into("<I", r, 8 + 76, 201)
        self.assertEqual(extract_drivatars.table(bytes(r))[1:], (0, 1))

    def test_build_writes_the_table_and_removes_a_stale_one(self):
        with tempfile.TemporaryDirectory() as d:
            fh2, out = os.path.join(d, "g"), os.path.join(d, "o")
            src = os.path.join(fh2, *extract_drivatars.SOURCE.split("/"))
            os.makedirs(os.path.dirname(src))
            with open(src, "wb") as f:
                f.write(synthetic_cache(self.RECORDS))
            self.assertTrue(build.drivatars(out, fh2))
            dst = os.path.join(out, "fh2", "drivatars-builtin.json")
            self.assertTrue(os.path.isfile(dst))
            self.assertNotIn("fh2/drivatars-builtin.json", build.BUILT + build.MANUAL)
            os.remove(src)
            self.assertFalse(build.drivatars(out, fh2))
            self.assertFalse(os.path.exists(dst))


class FakeImage:
    """An image whose .text holds made-up initializers."""

    def __init__(self, text):
        self.img = b"\0" * 0x1000 + text
        self.secs = {".text": (0x1000, len(text))}


def initializer(at, desc, cell, n, target):
    """The four instructions at image offset `at` (all displacements relative to BASE)."""
    base = extract_schema.BASE
    code = b"\x48\x8d\x15" + struct.pack("<i", desc - (base + at + 7))
    code += b"\x48\x8d\x0d" + struct.pack("<i", cell - (base + at + 14))
    code += b"\x41\xb8" + struct.pack("<I", n)
    code += b"\xe9" + struct.pack("<i", target - (base + at + 25))
    return code


def initializer_vc14(at, desc, cell, n, target):
    """FH3's order of the four instructions: `mov r8d, n; lea rdx; lea rcx; jmp`."""
    base = extract_schema.BASE
    code = b"\x41\xb8" + struct.pack("<I", n)
    code += b"\x48\x8d\x15" + struct.pack("<i", desc - (base + at + 13))
    code += b"\x48\x8d\x0d" + struct.pack("<i", cell - (base + at + 20))
    code += b"\xe9" + struct.pack("<i", target - (base + at + 25))
    return code


class SchemaScanTest(unittest.TestCase):
    def test_the_registrar_is_the_shared_jump_target(self):
        base = extract_schema.BASE
        reg, other = base + 0x9000, base + 0x9900
        text = b"\x90"
        rows = [(0x5000, 0x6000, 3, reg), (0x5100, 0x6008, 1, reg), (0x5200, 0x6010, 2, other)]
        for desc, cell, n, target in rows:
            text += initializer(0x1000 + len(text), base + desc, base + cell, n, target) + b"\x90"
        regs, found = extract_schema.find_registrations(FakeImage(text))
        self.assertEqual(found, reg)
        self.assertEqual(regs, {base + 0x6000: (base + 0x5000, 3), base + 0x6008: (base + 0x5100, 1)})
        regs, found = extract_schema.find_registrations(FakeImage(text), other)
        self.assertEqual(regs, {base + 0x6010: (base + 0x5200, 2)})

    def test_both_initializer_orders_are_read(self):
        base = extract_schema.BASE
        reg = base + 0x9000
        rows = [(0x5000, 0x6000, 3), (0x5100, 0x6008, 1)]
        for make in (initializer, initializer_vc14):
            text = b"\x90"
            for desc, cell, n in rows:
                text += make(0x1000 + len(text), base + desc, base + cell, n, reg) + b"\x90"
            regs, found = extract_schema.find_registrations(FakeImage(text))
            self.assertEqual(found, reg)
            self.assertEqual(regs, {base + 0x6000: (base + 0x5000, 3), base + 0x6008: (base + 0x5100, 1)})

    def test_an_image_without_initializers_is_refused(self):
        with self.assertRaises(SystemExit):
            extract_schema.find_registrations(FakeImage(b"\x90" * 64))


class StubImage:
    """An image of call stubs: each function's references, by address, to strings or cells."""

    def __init__(self, funcs):
        self.funcs = funcs
        self.strings = {}
        self.leas = []
        for f, refs in enumerate(funcs):
            for i, r in enumerate(refs):
                target = 0x10000 + 0x100 * f + i
                self.strings[target] = r
                self.leas.append((0x1000 * (f + 1) + i, target))

    def rip_leas(self):
        return self.leas

    def func_of(self, a):
        return (a // 0x1000 * 0x1000, a // 0x1000 * 0x1000 + 0xFFF)

    def valid(self, t):
        return t in self.strings

    def cstr(self, t):
        return self.strings[t]


class StubBindingTest(unittest.TestCase):
    def test_a_verb_and_one_name_without_cells_is_a_method_without_types(self):
        cls = "Xls.WebServices.Club, Xls.WebServices"
        im = StubImage([
            [cls, "POST", "LeaveClub"],
            ["Forza.WebServices.LiveMatch, Forza.WebServices", "DELETE", "x", "DeleteMatchTicket"],
            [cls, "POST", "Quit", "Other"],
        ])
        services, unmatched = extract_schema.build_services(im, {})
        self.assertEqual(
            services["Xls.WebServices.Club"]["methods"]["LeaveClub"],
            {"source": "stub 0x1000", "params": None, "results": None},
        )
        # Several names beside the verb: still unmatched (no guess).
        self.assertEqual(len(unmatched), 2)
        self.assertNotIn("Quit", services["Xls.WebServices.Club"]["methods"])
        self.assertNotIn("Forza.WebServices.LiveMatch", services)


if __name__ == "__main__":
    unittest.main()
