/* ForzaMP hook, GPL-3.0-or-later (see LICENSE).

   FH2's profile row (data only; src/games/registry.h lists it first, so it is the default game: the one an unknown image and
   the standalone forzamp.dll run as). What FH2 does beyond its row is fh2_ops.c's. */
#ifndef FI_GAMES_FH2_PROFILE_H
#define FI_GAMES_FH2_PROFILE_H

/* The supported build, as Azimuth maps it (PE header TimeDateStamp and SizeOfImage); FH2's own modules check it too. */
#define FI_FH2_TIMESTAMP 0x565501edu
#define FI_FH2_IMAGE_SIZE 0x3a18000u

/* OD-239 8 (T-1111-AZIMUTH; the static RE, deprecated/beta/notes/local-docs/re/azimuth-104-save-path.md in the monorepo):
   the game names its profile's ConnectedStorage container swprintf(buf, L"User_%I64X", player->vt[+0x40]()), the XUID cached
   from IUser slot 15, and Azimuth uses that name as the folder under saves\player-1. The row replaces that virtual call, a pure
   read of the cached XUID, by mov r8, 0x9000000000000 (Azimuth's own offline XUID, the launcher's AzimuthSaves.OfflineXuid), the
   formatter's third argument: the folder is User_9000000000000. The game's XUID, its sessions and its server calls keep the
   profile's. rax is dead after the run (the formatter, a varargs wrapper of a vsnwprintf-style call, never reads it and its
   result overwrites it), the dropped mov rcx is overwritten by the next lea, r12/r14 are untouched, and no branch lands inside
   either range (objdump). Next instruction in both: lea rdx, L"User_%I64X" (FH2 0x141e136e0, FM5 0x141c70148).
   Written on every session, online and offline, whatever the profile's mode (owner, 2026-12-04: online always plays the
   player's main Azimuth save; game_patches.c fi_game_azimuth_save). */
static const FiGamePatch fi_fh2_azimuth_save[] = {
    /* 0x1402e3a96: mov rax,[r12]; mov rcx,r12; call [rax+40h]; mov r8,rax */
    {0x2e3a96u, 13, {0x49, 0x8b, 0x04, 0x24, 0x49, 0x8b, 0xcc, 0xff, 0x50, 0x40, 0x4c, 0x8b, 0xc0},
     {0x49, 0xb8, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x09, 0x00, 0x90, 0x90, 0x90},
     "Azimuth save: the profile's container is User_9000000000000"},
};

#define FI_FH2_PROFILE                                                                                                      \
    {.id = FI_GAME_FH2, .name = "FH2", .timestamp = FI_FH2_TIMESTAMP, .image_size = FI_FH2_IMAGE_SIZE, \
     .title_section = L"title-1a96545b", .car_db = L"media\\stripped\\gamedbRC.slt", .private_hopper = 2,                      \
     .azimuth_save_patches = fi_fh2_azimuth_save,                                                                             \
     .azimuth_save_patch_count = sizeof(fi_fh2_azimuth_save) / sizeof(fi_fh2_azimuth_save[0]), .udp_ports = {5100, 0}, .launcher_folder = 1,                                \
     .launcher_captures = 1u << FI_CAPTURE_FREE_ROAM | 1u << FI_CAPTURE_WATCH | 1u << FI_CAPTURE_PARTS |                       \
                          1u << FI_CAPTURE_WATCH_PER_CAR | 1u << FI_CAPTURE_FOLLOW_MOVE,                            \
     .hoppers = {L"freeroam_qos", L"carmeet_qos", L"roadtrip_qos"},                                                     \
     .eo_log_name = L"FH2_ExtraOptions.log", .display_name = "Forza Horizon 2",                                          \
     .invite_lobbies = FI_LOBBY_OPEN | FI_LOBBY_PRIVATE}
#endif
