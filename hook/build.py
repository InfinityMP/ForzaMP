"""Build the ForzaMP hook with Zig 0.15.2, including cross-compilation on Linux.

Derived from the build script of Forza Horizon 2 Extra Options by Arthur (RokkuDayo)
(https://github.com/RokkuDayo/ForzaHorizon2_ExtraOptions, 0.2.74 and the version-resource
writer of 0.2.98), GPL-3.0-or-later. See LICENSE and NOTICE.md.

The 4.0 hook. It ships inside ExtraOptions.ForzaMP's winmm.dll (extraoptions-forzamp/build.py,
which takes compiler_arguments, sources, mod_version and line_ending_errors from here). On its own,

Usage: python build.py /path/to/zig [--diagnostic] [--build-dir DIR] [--output PATH]

builds the hook alone (with src/core/entry.c), the DLL the tests load (tests/test_build.py): one
freestanding Windows DLL (Kernel32 imports only, no CRT, warnings are errors) with Azimuth's
static-TLS helper interface, a 336-byte zero TLS template and no TLS callbacks.
"""

import argparse
from pathlib import Path
import re
import struct
import subprocess
import tempfile

SOURCE = Path(__file__).resolve().parent
SOURCES = [
    # src/core: derived from ExtraOptions' infrastructure (NOTICE.md)
    "src/core/entry.c",
    "src/core/azimuth_tls.c",
    "src/core/support.c",
    "src/core/detour.c",
    "src/core/logging.c",
    "src/core/sha256.c",
    "src/core/azimuth_host.c",
    # src/forzamp: ForzaMP's own modules
    "src/forzamp/runtime.c",
    "src/games/fh2/gamer_card.c",
    "src/games/fh2/player_actions.c",
    "src/games/fh2/activity.c",
    "src/forzamp/cfg.c",
    "src/forzamp/eo_detect.c",
    "src/forzamp/tier.c",
    "src/games/fh2/livery.c",
    "src/forzamp/livery_world.c",
    "src/games/fh2/livery_receiver.c",
    "src/games/fh2/game_stream.c",
    "src/games/fh2/livery_share.c",
    "src/forzamp/game_ready.c",
    "src/games/fh2/main_update.c",
    "src/games/fh2/race_conn.c",
    "src/forzamp/offsets.c",
    "src/forzamp/net/net.c",
    "src/forzamp/net/net_buffer.c",
    "src/forzamp/net/net_config.c",
    "src/forzamp/net/net_http.c",
    "src/forzamp/net/game_patches.c",
    "src/forzamp/net/net_capture.c",
    "src/forzamp/net/net_answers.c",
    "src/forzamp/net/net_forward.c",
    "src/forzamp/net/net_xhr.c",
    "src/forzamp/net/net_worker.c",
    "src/forzamp/winrt/winrt_writer.c",
    "src/forzamp/winrt/winrt_reader.c",
    "src/forzamp/winrt/winrt_connectivity.c",
    "src/forzamp/winrt/winrt_xbl_token.c",
    "src/forzamp/winrt/winrt_activation.c",
    "src/games/fh2/economy_clips.c",
    "src/forzamp/net/net_observe.c",
    "src/forzamp/ticket_guard.c",
    "src/forzamp/freeroam/freeroam.c",
    "src/forzamp/freeroam/freeroam_line.c",
    "src/forzamp/freeroam/freeroam_com.c",
    "src/forzamp/freeroam/freeroam_sockets.c",
    "src/forzamp/freeroam/freeroam_world.c",
    "src/forzamp/freeroam/freeroam_qos.c",
    "src/forzamp/freeroam/freeroam_observe.c",
    "src/forzamp/freeroam/freeroam_ready.c",
    "src/games/fh2/free_roam_waits.c",
    "src/forzamp/cardb.c",
    "src/forzamp/proxy.c",
    "src/forzamp/udp_proof.c",
    "src/games/fh2/carstate.c",
    "src/games/fh2/carstate_hook.c",
    "src/games/fh2/carlights.c",
    "src/games/fh2/carmeet.c",
    "src/forzamp/carmeet_ticket.c",
    "src/forzamp/watchdog.c",
    "src/games/fh2/follow.c",
    "src/games/fh2/lobby_intent.c",
    "src/games/fh2/watch.c",
    "src/games/fh2/events.c",
    "src/games/fh2/progress.c",
    "src/forzamp/account.c",
    "src/forzamp/offline_identity.c",
    "src/forzamp/launch.c",
    "src/forzamp/lang.c",
    "src/games/fh2/expansions.c",
    # the local API seam: the online session answers the hook's own routes in-process (no socket)
    "src/forzamp/lapi.c",
    # Infinity Launcher's start: the hook's own online session (docs/contracts/MOD_ONLINE.md)
    "src/forzamp/online/online_ini.c",
    "src/forzamp/online/online_http.c",
    "src/forzamp/online/online_session.c",
    "src/forzamp/online/online_lobby.c",
    "src/forzamp/online/online_invites.c",
    "src/forzamp/online/online_overlay.c",
    "src/forzamp/online/online_texts.c",
    "src/forzamp/rta.c",  # W7 (FH3): the fake RTA websocket
    "src/forzamp/qos_echo.c",  # W7 (FH3): the QoS echo on 127.0.0.1:3075
    # src/games: each game's ops (games/game_ops.h), paired with its profile row by the registry
    "src/games/registry.c",
    "src/games/fh2/fh2_ops.c",
    "src/games/fm5/fm5_ops.c",
    "src/games/fm5/session_join.c",
    "src/games/fh3/fh3_ops.c",
]
FILE_NAME = "forzamp.dll"


def sources():
    """The sources of this build, in link order. Each object is named by its file's stem, so no two may share one."""
    stems = [Path(name).stem for name in SOURCES]
    duplicates = sorted({stem for stem in stems if stems.count(stem) > 1})
    if duplicates:
        raise SystemExit("two hook sources share a stem (their objects would collide): " + ", ".join(duplicates))
    return SOURCES


def parse_arguments():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("zig", type=Path)
    parser.add_argument(
        "--diagnostic", action="store_true", help="Exit Azimuth after startup checks"
    )
    parser.add_argument("--output", type=Path)
    parser.add_argument("--build-dir", type=Path)
    arguments = parser.parse_args()
    return arguments


def mod_version():
    header = (SOURCE / "src/core/forzamp_base.h").read_text()
    return re.search(r'#define MOD_VERSION "([^"]+)"', header).group(1)


def version_resource(version):
    """A .res file with one VS_VERSIONINFO (for people and tools; the launcher and the old
    self-update read the ASCII "+fh2online.N" marker instead)."""
    # MAJOR.MINOR.PATCH+fh2online.N -> MAJOR.MINOR.PATCH.N (also takes a plain a.b.c[.d])
    match = re.match(r"(\d+)\.(\d+)\.(\d+)(?:\+fh2online\.(\d+)|\.(\d+))?", version)
    numbers = [int(match.group(i) or 0) for i in (1, 2, 3)] + [int(match.group(4) or match.group(5) or 0)]

    def padded(data):
        return data + bytes(-len(data) % 4)

    def wide(text):
        return (text + "\0").encode("utf-16le")

    def block(key, value=b"", children=b"", text=False):
        header = padded(struct.pack("<HHH", 0, len(value) // 2 if text else len(value), int(text)) + wide(key))
        data = header + value
        if children:
            data = padded(data) + children
        return struct.pack("<H", len(data)) + data[2:]

    file_version = ".".join(str(n) for n in numbers)
    strings = {
        "FileDescription": "ForzaMP hook (Azimuth TLS adapter)",
        "FileVersion": file_version,
        "InternalName": "forzamp",
        "OriginalFilename": FILE_NAME,
        "ProductName": "ForzaMP",
        "ProductVersion": version,
        "LegalCopyright": "GPL-3.0-or-later; derived from RokkuDayo's ExtraOptions (see NOTICE.md)",
    }
    entries = b"".join(padded(block(key, wide(value), text=True)) for key, value in strings.items())
    string_info = block("StringFileInfo", children=block("040904b0", children=entries))
    variable_info = block("VarFileInfo", children=block("Translation", struct.pack("<HH", 0x409, 1200)))
    high, low = numbers[0] << 16 | numbers[1], numbers[2] << 16 | numbers[3]
    fixed = struct.pack("<13I", 0xFEEF04BD, 0x10000, high, low, high, low, 0x3F, 0, 0x40004, 2, 0, 0, 0)
    data = block("VS_VERSION_INFO", fixed, padded(string_info) + variable_info)
    null_header = struct.pack("<IIHHHHIHHII", 0, 32, 0xFFFF, 0, 0xFFFF, 0, 0, 0, 0, 0, 0)
    header = struct.pack("<IIHHHHIHHII", len(data), 32, 0xFFFF, 16, 0xFFFF, 1, 0, 0x30, 0x409, 0, 0)
    return null_header + header + padded(data)


def compiler_arguments(compiler, options):
    arguments = [
        str(compiler),
        "clang",
        "-target",
        "x86_64-w64-windows-gnu",
        "-c",
        "-ffreestanding",
        "-fno-builtin",
        "-fno-stack-protector",
        "-funwind-tables",
        "-O2",
        "-Wall",
        "-Wextra",
        "-Werror",
        "-I",
        str(SOURCE),
        "-isystem",
        str(compiler.parent / "lib/include"),
        "-isystem",
        str(compiler.parent / "lib/libc/include/any-windows-any"),
        "-DFI_LOCK_WATCH=1",  # W-13: the hook's SRW locks are watched for the hang watchdog's dump
    ]
    if options.diagnostic:
        arguments.append("-DFI_AZIMUTH_DIAGNOSTIC=1")
    return arguments


def build(compiler, output, directory, options):
    directory.mkdir(parents=True, exist_ok=True)
    output.parent.mkdir(parents=True, exist_ok=True)
    objects = []
    arguments = compiler_arguments(compiler, options)
    for filename in sources():
        object_file = directory / (Path(filename).stem + ".obj")
        subprocess.run([*arguments, str(SOURCE / filename), "-o", str(object_file)], check=True)
        objects.append(str(object_file))
    import_library = directory / "kernel32.lib"
    subprocess.run(
        [
            str(compiler),
            "dlltool",
            "-m",
            "i386:x86-64",
            "-d",
            str(SOURCE / "kernel32.def"),
            "-l",
            str(import_library),
        ],
        check=True,
    )
    resource = directory / "version.res"
    resource.write_bytes(version_resource(mod_version()))
    link_arguments = [
        str(compiler),
        "lld-link",
        "/dll",
        "/entry:DllMain",
        "/machine:x64",
        "/nodefaultlib",
        "/dynamicbase",
        "/nxcompat",
        # reproducible: the same sources give the same bytes (the PE timestamp is a hash)
        "/Brepro",
        "/out:" + str(output),
        "/implib:" + str(directory / "forzamp.lib"),
        *objects,
        str(import_library),
        str(resource),
        "/include:_tls_used",
    ]
    subprocess.run(link_arguments, check=True)


def line_ending_errors():
    """C sources, headers and kernel32.def use CRLF line breaks (ExtraOptions' convention, kept):
    every one whose LF count differs from its CRLF count."""
    files = sorted([*SOURCE.glob("src/**/*.[ch]"), SOURCE / "kernel32.def"])
    wrong = []
    for path in files:
        data = path.read_bytes()
        if data.count(b"\n") != data.count(b"\r\n"):
            wrong.append(str(path.relative_to(SOURCE)))
    return wrong


def main():
    options = parse_arguments()
    wrong = line_ending_errors()
    if wrong:
        raise SystemExit("not CRLF throughout (the sources use CRLF line breaks): " + ", ".join(wrong))
    compiler = options.zig.resolve()
    filename = FILE_NAME
    output = (options.output or SOURCE / "build" / filename).resolve()
    if options.build_dir:
        build(compiler, output, options.build_dir.resolve(), options)
    else:
        with tempfile.TemporaryDirectory(prefix="forzamp-build-") as temporary:
            build(compiler, output, Path(temporary), options)
    print(output)


if __name__ == "__main__":
    main()
