// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-only; see LICENSE and NOTICE.
/* forzamp-overlay.dll for the ForzaMP launcher 4.0: the same host ABI 2
 * (fi_overlay.h), with the fields the 4.0 hook adds at the end. The 4.0 overlay draws the launcher's toasts and its overlay page
 * in the game's frame; it reaches the launcher's local API itself (GET /local/v1/toasts and /local/v1/overlay/view, the launcher's
 * docs/contracts/LAUNCHER_API.md "In-game toasts" and "In-game overlay") with the port and the token the hook read from the session file.
 *
 * - The 4.0 hook passes size = sizeof(FiOverlayHostV4) (72; an older hook 64), flags with FI_OVERLAY_V4, an empty ui_pipe (L"").
 * - lapi_send (size 72): the hook's own answer to a local API request, in-process. On Infinity Launcher's start the hook has no
 *   launcher to point at (lapi_port 0, lapi_token ""): the overlay then asks every route through lapi_send, the same JSON.
 * - A 3.x overlay given this host refuses it (FI_OVERLAY_E_PIPE: no UI pipe); the 4.0 overlay refuses a 3.x host
 *   (FI_OVERLAY_E_SIZE: no local API). Neither starts with the other's hook. */
#ifndef FI_OVERLAY_V4_H
#define FI_OVERLAY_V4_H

#include "fi_overlay.h"

#include <stddef.h>

#ifdef __cplusplus
extern "C" {
#endif

#define FI_OVERLAY_V4 0x4u /* flags bit 2: the 4.0 host below (the launcher's local API, no UI pipe) */

typedef struct FiOverlayHostV4 {
    FiOverlayHost base;     /* base.size = sizeof(FiOverlayHostV4); base.ui_pipe = L"" */
    uint32_t lapi_port;     /* the launcher's local API on 127.0.0.1 (the session file's launcher = "127.0.0.1:<port>") */
    uint32_t reserved;      /* 0 */
    const char *lapi_token; /* its bearer token (launcher_token), NUL-terminated ASCII; copied, never logged */
    /* size 72: one request answered by the hook (its fi_lapi_send): the HTTP status (0 none), the body NUL-terminated in out,
       its length in *size (0 when it did not fit). Any thread; a long poll may hold it up to 25 s. 0: none (an older hook). */
    uint32_t (*lapi_send)(const wchar_t *method, const wchar_t *path, const char *body, size_t body_size, char *out, size_t cap,
                          size_t *size);
} FiOverlayHostV4;

#ifdef __cplusplus
static_assert(sizeof(FiOverlayHost) == 48, "FiOverlayHost is 48 bytes");
static_assert(offsetof(FiOverlayHostV4, lapi_port) == 48, "FiOverlayHostV4.lapi_port is at 48");
static_assert(offsetof(FiOverlayHostV4, lapi_token) == 56, "FiOverlayHostV4.lapi_token is at 56");
static_assert(offsetof(FiOverlayHostV4, lapi_send) == 64, "FiOverlayHostV4.lapi_send is at 64");
static_assert(sizeof(FiOverlayHostV4) == 72, "FiOverlayHostV4 is 72 bytes");
#define FI_OVERLAY_V4_HOST_OLD 64u /* the size before lapi_send */
#endif

/* Optional exports of the 4.0 overlay (resolve with GetProcAddress):
 * fi_overlay_toasts_state(out, cap): what it draws now, as JSON {"seq","polls","status","drawing","shown":[{"id","kind","title"}]}
 * (for the hook's log and the tests); the number of bytes written (0: none). Any thread. */
__declspec(dllexport) uint32_t fi_overlay_toasts_state(char *out, uint32_t cap);
/* fi_overlay_v4_state(out, cap): the overlay page's state as JSON {"available","open","typing","viewSeq","viewPolls","viewStatus",
 * "entry","focus","column","closing","card","search","columnTop","modal","editing","input","hover","cursor","scroll","stops",
 * "results":[{"action","status","message"}]}; the bytes written. Any thread.
 * The development host only (FI_OVERLAY_DEV, the tests): fi_overlay_v4_dev_nav(nav, keyboard) gives a navigation as input.cpp does
 * (1 Up ... 11 TabRight; 100 the shortcut); fi_overlay_v4_dev_pad(buttons) reads a pad of those GamepadButtons through the game's
 * hooked read (the chord, the idle-pad gate) and answers what the game reads back. */
__declspec(dllexport) uint32_t fi_overlay_v4_state(char *out, uint32_t cap);
/* fi_overlay_v4_open(kind, xuid, gamertag): the game's own Invite friends (FI_OVERLAY_V4_INVITE; xuid and gamertag NULL) or PLAYER
 * DETAILS (FI_OVERLAY_V4_GAMERCARD: the player by gamertag, else by XUID in decimal, NUL-terminated ASCII) opens the overlay's Invite or
 * gamercard column: alone over the game when the overlay was closed (B closes it), over the page when it was open. 1: it opens (the
 * hook completes the game's call); 0: not now (no launcher answering the overlay page, no game frame yet, a XUID the launcher's view
 * does not know, the player's own card): the hook does what it did without it. A XUID is looked up among the view's lobby players,
 * then its friends (their XUIDs for the game being played, CR-S176). Returns at once; any thread. */
#define FI_OVERLAY_V4_INVITE 1u
#define FI_OVERLAY_V4_GAMERCARD 2u
__declspec(dllexport) int32_t fi_overlay_v4_open(uint32_t kind, const char *xuid, const char *gamertag);

#ifdef __cplusplus
}
#endif

#endif /* FI_OVERLAY_V4_H */
