/* ForzaMP hook, GPL-3.0-or-later (see LICENSE).

   FM5's profile row (data only; src/games/registry.h). What FM5 does beyond its row is fm5_ops.c's. */
#ifndef FI_GAMES_FM5_PROFILE_H
#define FI_GAMES_FM5_PROFILE_H

/* OD-239 8: as FH2's row (games/fh2/profile.h), at FM5's site. */
static const FiGamePatch fi_fm5_azimuth_save[] = {
    /* 0x1401a06f9: mov rax,[r14]; mov rcx,r14; call [rax+40h]; mov r8,rax */
    {0x1a06f9u, 12, {0x49, 0x8b, 0x06, 0x49, 0x8b, 0xce, 0xff, 0x50, 0x40, 0x4c, 0x8b, 0xc0},
     {0x49, 0xb8, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x09, 0x00, 0x90, 0x90},
     "Azimuth save: the profile's container is User_9000000000000"},
};

/* FM5 1.0.0.20 (the 1.0.0.20 build).
   Azimuth's store answers every privilege check with Restricted, and FM5's MULTIPLAYER path stops silently on it:
   the completion now does what NoIssue does (mov rax,[rcx]; mov dword [rax+3Ch],3; ret).
   DIAGNOSTIC until the real Party fix (lobby spec 11): the hopper screen ignores Party state 6, by no jump to the
   failure branch and always the "party ready" branch. */
static const FiGamePatch fi_fm5_patches[] = {
    {0x7d58d0u, 11, {0x40, 0x53, 0x48, 0x83, 0xec, 0x20, 0x4c, 0x8b, 0xca, 0x48, 0x8b},
     {0x48, 0x8b, 0x01, 0xc7, 0x40, 0x3c, 0x03, 0x00, 0x00, 0x00, 0xc3}, "privilege answer forced to NoIssue"},
    {0x32ef84u, 2, {0x74, 0x9f}, {0x90, 0x90}, "hopper screen ignores Party state 6 (diagnostic)"},
    {0x32ef93u, 1, {0x75}, {0xeb}, "hopper screen takes the party ready branch (diagnostic)"},
    /* W7b (OD-206, lobby spec 11.4 Option A, 11.7 attempt 1): ValidatePartyGameSessionRequest's roster check (0x140be50f0)
       fails an invited session unless the Party roster holds another member of it, and Azimuth's roster never does. Its
       "no member" branch at 0x140be51a5 (mov dword [rdi+0Ch],19h) stores 0x18 instead, the value of the found branch at
       0x140be5196, which then calls +0x10 on the lookup result (a release, INFERRED; nothing to release here). Only byte
       0x140be51a8 changes; all seven are checked. VERIFIED bytes (coordinator, against the binary). */
    {0xbe51a5u, 7, {0xc7, 0x47, 0x0c, 0x19, 0x00, 0x00, 0x00}, {0xc7, 0x47, 0x0c, 0x18, 0x00, 0x00, 0x00},
     "invited session passes the Party roster check (W7b, lobby spec 11.4)"},
};

/* The states the hopper screen decides on (response spec 9). */
static const FiGameWatch fi_fm5_watches[] = {
    {"FM5 WATCH party state +48", 0x261d198u, 0x48u, 4, FI_WATCH_VALUE, 0, {0}, 0},
    {"FM5 WATCH party requested +4c", 0x261d198u, 0x4cu, 4, FI_WATCH_VALUE, 0, {0}, 0},
    {"FM5 WATCH party flag +290", 0x261d198u, 0x290u, 1, FI_WATCH_VALUE, 0, {0}, 0},
    {"FM5 WATCH cloud config +11510", 0x261d1a0u, 0x11510u, 4, FI_WATCH_VALUE, 0, {0}, 0},
    {"FM5 WATCH sessions +38", 0x261d1a0u, 0x38u, 4, FI_WATCH_VALUE, 0, {0}, 0},
    {"FM5 WATCH ticket +114f8", 0x261d1a0u, 0x114f8u, 4, FI_WATCH_VALUE, 0, {0}, 0},
    {"FM5 WATCH match requester +b0", 0x261d188u, 0xb0u, 4, FI_WATCH_VALUE, 0, {0}, 0},
    /* R8 (lobby spec 12): the game-ready predicate's terms, to verify it on the first boot. F+0x5c, the frame
       timestamp, changes every frame and is not logged here. */
    {"FM5 WATCH ready S+10", 0x261d1a0u, 0x10u, 4, FI_WATCH_VALUE, 0, {0}, 0},
    {"FM5 WATCH ready L+40 (1 race)", 0x25e6e40u, 0x40u, 4, FI_WATCH_VALUE, 0, {0}, 0},
    {"FM5 WATCH ready L+38", 0x25e6e40u, 0x38u, 4, FI_WATCH_VALUE, 0, {0}, 0},
    {"FM5 WATCH ready F+48 (set in a race)", 0x25d0398u, 0x48u, 8, FI_WATCH_NONNULL, 0, {0}, 0},
    /* the predicate's main risk: the frame timestamp stopping on some screen */
    {"FM5 WATCH ready heartbeat F+5c", 0x25d0398u, 0x5cu, 4, FI_WATCH_HEARTBEAT, 0, {0}, 0},
    {"FM5 WATCH ready F", 0x25d0398u, 0, 0, FI_WATCH_POINTER_ONCE, 0, {0}, 0},
    /* W16 (lobby spec 12 "Screen id, for diagnosis"): the UserInterface U=*(0x25f88a0); the top screen id is
       **(*(*(*(U+0x58)+0x20)+8)+0x10) (0x1408e6580; 0 when *(s+0x28)==0, not checked here). VERIFIED statically, id 0x6e is a
       race start. Read it to tell when the lobby screen is on top. The GameOptions chain itself (screen+0x360 -> CLobby, CLobby+0x130 ->
       go, go+0x38 owned at -2, go+0x40 granted alongside) has no stable root yet: add its two rows below as
       {label, 0x25f88a0u, 0, 4, FI_WATCH_CHAIN, n, {...}} once the lobby screen has a known global or chain from U (docs/launcher/batch-1107/ITEM5.md). */
    /* W16: the CLobby singleton, TBasicSingleton<CLobby>: its ctor writes the global at 0x25e6e40 and its dtors zero it. Chain only,
       any null link stops the walk. GameOptions go = *(CLobby+0x130) resets when the lobby is left. Expected: before a grant go+38 is not
       -2; after engine msg 11 go+38 and go+40 read -2; after msg 12 go+38 is no longer -2. */
    {"FM5 WATCH go+38 (-2 = local options owner)", 0x25e6e40u, 0, 4, FI_WATCH_CHAIN, 2, {0x130u, 0x38u}, 0},
    {"FM5 WATCH go+40 (-2 too after the grant)", 0x25e6e40u, 0, 4, FI_WATCH_CHAIN, 2, {0x130u, 0x40u}, 0},
    {"FM5 WATCH lobby session +148 (non-zero)", 0x25e6e40u, 0, 8, FI_WATCH_CHAIN, 1, {0x148u}, 0},
    /* OD-224 (T-1108-L): also Event 10: 5 a private match (lobby spec 13.4), 7 Waiting-to-Start, 0 none; it stays 5 through
       that match's race and results and drops to 0 when the player leaves it (16:06:56, screen 110 -> 67) */
    {"FM5 WATCH lobby kind +38 (5/6/7)", 0x25e6e40u, 0, 4, FI_WATCH_CHAIN, 1, {0x38u}, FI_WATCH_EVENT_LOBBY_KIND},
    {"FM5 WATCH lobby race +40 (1 from race load to end)", 0x25e6e40u, 0, 4, FI_WATCH_CHAIN, 1, {0x40u}, 0},
    /* OD-223 (T-1108-M): also Event 9, so the launcher takes FM5 invites on its MULTIPLAYER hoppers screen only (GameDefinition
       InviteAcceptScreens; the live map: 101 main menu, 67 hoppers, 34 joining, 110 lobby, 98/68 race load/race, 155/154/211
       results), and only once fi_fm5_screen_terms hold */
    {"FM5 WATCH top screen id", 0x25f88a0u, 0, 4, FI_WATCH_CHAIN, 5, {0x58u, 0x20u, 0x8u, 0x10u, 0}, FI_WATCH_EVENT_SCREEN},
};

/* the R8 (lobby spec 12, static, verified by T1's first values): S=*0x14261d1a0, L=*0x1425e6e40,
   F=*0x1425d0398 (the heartbeat writer's own object, set for the whole run). */
static const FiReadyTerm fi_fm5_ready[] = {
    {0x261d1a0u, 0x10u, 8, FI_READY_NE, 0},     /* S+0x10 set */
    {0x261d1a0u, 0x38u, 4, FI_READY_GE, 2},     /* S+0x38 >= 2 */
    {0x261d1a0u, 0x38u, 4, FI_READY_NE, 3},     /* ... and not 3 */
    {0x261d1a0u, 0x114f8u, 4, FI_READY_EQ, 1},  /* S+0x114f8 == 1 */
    {0x25e6e40u, 0x40u, 4, FI_READY_NE, 1},     /* L+0x40 != 1: no race loading or running */
    {0x25d0398u, 0x48u, 8, FI_READY_EQ, 0},     /* F+0x48 null in menus */
};

/* OD-223 (T-1108-M): an invite may be taken only once the hoppers screen's cloud config is loaded: the u32 at
   *(0x14261d1a0)+0x11510 (watch row "cloud config": 1 pending, 3 ok, 4 failed; 1 for about 0.6 s on entry, 30 s on the stuck path).
   Until then the screen row reports FI_WATCH_SCREEN_UNKNOWN. The failing accept (games-10, 15:55:26) came on screen 101 with it 0;
   the good one (16:01:40) on 67 with it 3. */
#define FI_FM5_CLOUD_CONFIG_OK 3u
static const FiReadyTerm fi_fm5_screen_terms[] = {
    {0x261d1a0u, 0x11510u, 4, FI_READY_EQ, FI_FM5_CLOUD_CONFIG_OK},
};

/* FM5's heartbeat window: the game clamps a frame's delta at 4000 ms (0x14013f841, cmp 0FA0h), so a gap of a few seconds is a
   normal hitch, and T2's stall of just over 1 s dropped GAME READY for one poll. A race start is still seen at once:
   L+0x40 is 1 for the whole load and race. */
#define FI_FM5_HEARTBEAT_WINDOW_MS 3000u

/* W7b: the game takes an invite by Party GameSessionReady (party_session_ready); its own WindowsCreateString and
   WindowsDeleteString IAT slots make the hook's session reference (freeroam.c).
   W11 hoppers: an FH2 copy. FM5's SmartMatch hopper names are not in this repository (its Hopper.GetList is the server's
   own, one "Private race" hopper mapped to defaultTemplate, server/services/node/src/game/fm5.rs; FM5 has no car meet), so
   the row keeps FH2's, as the hook matched them for every game before rows held them. */
#define FI_FM5_PROFILE                                                                                                         \
    {.id = FI_GAME_FM5, .name = "FM5", .timestamp = 0x53d8d1f2u, .image_size = 0x279d000u,                      \
     .title_section = L"title-7b35d917", .car_db = L"media\\db\\gamedb.slt", .private_hopper = -1, .patches = fi_fm5_patches,  \
     .patch_count = sizeof(fi_fm5_patches) / sizeof(fi_fm5_patches[0]), .watches = fi_fm5_watches,                            \
     .watch_count = sizeof(fi_fm5_watches) / sizeof(fi_fm5_watches[0]), .ready_terms = fi_fm5_ready,                          \
     .ready_term_count = sizeof(fi_fm5_ready) / sizeof(fi_fm5_ready[0]), .heartbeat_global = 0x25d0398u,                      \
     .heartbeat_offset = 0x5cu, .ready_identity = {0x25d0398u, 0x261d1a0u}, .heartbeat_window_ms = FI_FM5_HEARTBEAT_WINDOW_MS, \
     .party_session_ready = 1, .hstring_create_rva = 0x101bca0u, .hstring_delete_iat_rva = 0x101bcf8u,                        \
     .screen_terms = fi_fm5_screen_terms, .screen_term_count = sizeof(fi_fm5_screen_terms) / sizeof(fi_fm5_screen_terms[0]),  \
     .azimuth_save_patches = fi_fm5_azimuth_save,                                                                             \
     .azimuth_save_patch_count = sizeof(fi_fm5_azimuth_save) / sizeof(fi_fm5_azimuth_save[0]),                               \
     .launcher_captures = 1u << FI_CAPTURE_SESSION_READY,                                                                    \
     .hoppers = {L"freeroam_qos", L"carmeet_qos", L"roadtrip_qos"} /* FH2 copy */,                                     \
     .eo_log_name = L"FM5_ExtraOptions.log", .display_name = "Forza Motorsport 5",            \
     .invite_lobbies = FI_LOBBY_PRIVATE}
#endif
