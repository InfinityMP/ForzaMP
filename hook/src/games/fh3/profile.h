/* ForzaMP hook, GPL-3.0-or-later (see LICENSE).

   FH3's profile row (data only; src/games/registry.h). What FH3 does beyond its row is fh3_ops.c's. */
#ifndef FI_GAMES_FH3_PROFILE_H
#define FI_GAMES_FH3_PROFILE_H

/* FH3 1.0.125.0 (title 4CE1DFAB; forza_durango_release_final.exe SHA-256 e6a362a2...a661; the FH3 list W1,
   T-1109-FH3EO). Its web services wrap every o.xtsw body in an Xls whitebox envelope (AES/RSA, keys only as tables) that our
   server cannot open or forge; the release exe still has the cleartext provider. Each provider factory tests its useEncryption
   argument (test r9b,r9b) and jumps on zero to Xls::CleartextMessageEncryptionProvider, whose Encrypt and Decrypt pass the body
   through: the jz becomes a jmp, so the provider it builds is always the cleartext one. Two factories (RE):
   - 0x1427aecf0 builds User.Logon's provider (test at 0x1427aed11, jz at 0x1427aed14);
   - 0x1417b2230 builds the Lsp provider of every other service (test at 0x1417b2251, jz at 0x1417b2254), never patched
     before: why nothing after Logon went out.
   Each row checks the test and the jz (5 bytes), so a build that only shares the jz's bytes is refused; both or neither
   (fi_game_patches_apply). VERIFIED against the installed exe (read only, 2026-11-25): the identity, both 5-byte sites, and the
   HSTRING IAT slots below (their thunks name combase's WindowsCreateString and WindowsDeleteString).
   Not done: redirecting the Lsp provider's Encrypt (0x1417babe0 -> 0x1417bb030) and Decrypt (0x1417ba960 -> 0x1417baf90)
   vtable slots. Those slots are in .data (three vtables each, 0x4624308/0x4624348/0x4624e08 and 0x4624310/0x4624350/
   0x4624e10) and hold absolute, relocated pointers, which this table's fixed original bytes cannot check at whatever base
   Azimuth maps the image; with both factories building the cleartext provider no Lsp object is made to use them. At map time:
   a provider made before the first request would stay encrypted. The privilege and parental checks are upstream ExtraOptions'
   (fh3 DisableParentalLocks, always on in ExtraOptions.ForzaMP), not the hook's. */
static const FiGamePatch fi_fh3_map_patches[] = {
    {0x27aed11u, 5, {0x45, 0x84, 0xc9, 0x74, 0x74}, {0x45, 0x84, 0xc9, 0xeb, 0x74},
     "web services: the Logon provider factory (0x1427aecf0) builds the cleartext provider"},
    {0x17b2251u, 5, {0x45, 0x84, 0xc9, 0x74, 0x6f}, {0x45, 0x84, 0xc9, 0xeb, 0x6f},
     "web services: the Lsp provider factory (0x1417b2230, every other service) builds the cleartext provider"},
};
/* OD-239 8 (owner, 2026-12-04: online always plays the player's main Azimuth save): FH2's row in FH3 (static RE).
   0x140325df4 is the same 13 bytes as FH2's except the getter's vtable slot (+0x48, FH2/FM5 +0x40): mov rax,[r12];
   mov rcx,r12; call [rax+48h] (the cached XUID); mov r8,rax -> mov r8, 0x9000000000000, the formatter's third argument, so
   the container is User_9000000000000. Next instruction: lea rdx, L"User_%I64X" (0x140325e01; string 0x142d3c600, its only
   xref); the formatter (0x140304420) is the same varargs wrapper, never reads rax. The only branch into the range lands on its
   first byte (jne at 0x140325cfb), r12 (the function's 2nd argument) is untouched. Not proven statically: that slot +0x48 is a
   side-effect-free read; the live check (as FH2's, 2026-12-04) covers it: the log line, saves only in User_9000000000000,
   online traffic on the session's XUID. */
static const FiGamePatch fi_fh3_azimuth_save[] = {
    {0x325df4u, 13, {0x49, 0x8b, 0x04, 0x24, 0x49, 0x8b, 0xcc, 0xff, 0x50, 0x48, 0x4c, 0x8b, 0xc0},
     {0x49, 0xb8, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x09, 0x00, 0x90, 0x90, 0x90},
     "Azimuth save: the profile's container is User_9000000000000"},
};
#define FI_FH3_TIMESTAMP 0x5b16eccau
#define FI_FH3_IMAGE_SIZE 0x5495000u

/* FH3, basic (4.0): the network, the account and the launcher's seat only, as FM5 began: no feature, no first-request row,
   no watch, no polled readiness, no Party GameSessionReady; its Azimuth save row above (OD-239 8). The HSTRING IAT slots are its own
   (0x142cf0ae0 WindowsCreateString, 0x142cf0af0 WindowsDeleteString), for freeroam.c's session reference. W7: the fake RTA
   websocket and the QoS echo on 127.0.0.1:3075 are this row's (fake_rta, qos_echo).
   W11 hoppers: an FH2 copy. FH3's SmartMatch hopper names are not known (server/services/lobby/src/freeroam/doc.rs
   FH3_SESSION: Hopper.GetList is not served, any_hopper until live capture C1 shows them), so the row keeps FH2's, as the
   hook matched them for every game before rows held them. */
#define FI_FH3_PROFILE                                                                                                       \
    {.id = FI_GAME_FH3, .name = "FH3", .timestamp = FI_FH3_TIMESTAMP, .image_size = FI_FH3_IMAGE_SIZE,         \
     .title_section = L"title-4ce1dfab", .car_db = L"media\\stripped\\gamedbRC.slt", .private_hopper = -1,                  \
     .hstring_create_rva = 0x2cf0ae0u, .hstring_delete_iat_rva = 0x2cf0af0u, .map_patches = fi_fh3_map_patches,             \
     .map_patch_count = sizeof(fi_fh3_map_patches) / sizeof(fi_fh3_map_patches[0]),                                         \
     .azimuth_save_patches = fi_fh3_azimuth_save,                                                                             \
     .azimuth_save_patch_count = sizeof(fi_fh3_azimuth_save) / sizeof(fi_fh3_azimuth_save[0]), .udp_ports = {5001, 5000}, .fake_rta = 1, \
     .qos_echo = 1, .hoppers = {L"freeroam_qos", L"carmeet_qos", L"roadtrip_qos"} /* FH2 copy */,                     \
     .eo_log_name = L"FH3_ExtraOptions.log", .display_name = "Forza Horizon 3", .invite_lobbies = FI_LOBBY_OPEN}
#endif
