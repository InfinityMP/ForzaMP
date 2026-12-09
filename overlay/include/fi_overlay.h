// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-only; see LICENSE and NOTICE.
/* forzamp-overlay.dll host ABI, version 2 (docs/launcher/ORCHESTRATOR.md §4.2). Stable: add
 * fields only at the end, raise `size`, keep `abi` while old fields keep their meaning. Version 2 (2026-12-04) dropped
 * voice chat's voice_send and xuid (owner: players use Discord), so the fields after livery_sync moved: an abi 1 host
 * or overlay is refused (FI_OVERLAY_E_ABI).
 *
 * The hook loads the DLL on a worker thread after the ticket (never in DllMain), resolves
 * `fi_overlay_start` and calls it once. The call returns at once; the overlay's work continues on
 * its own threads. The DLL is never unloaded (it pins itself). */
#ifndef FI_OVERLAY_H
#define FI_OVERLAY_H

#include <stdint.h>
#include <wchar.h>

#ifdef __cplusplus
extern "C" {
#endif

#define FI_OVERLAY_ABI 2u
#define FI_OVERLAY_DEV 0x1u /* flags bit 0: development host (the D3D12 test app) */
#define FI_OVERLAY_OFFLINE 0x2u /* flags bit 1 (OD-118): the launcher's Play offline; online-only tabs say "Offline mode" */

/* livery_sync results (OD-65 amendment: the current car's paint before a world). Retired by CR-S59
   (the server keeps the liveries from the game's own calls): this overlay never calls it, and a hook
   with CR-S59 answers FI_LIVERY_UNAVAILABLE at once. The slot stays for the ABI. */
#define FI_LIVERY_SYNCED 0          /* uploaded: world mates fetch it by its id */
#define FI_LIVERY_STOCK 1           /* the current car has no design: nothing to upload */
#define FI_LIVERY_TIMEOUT (-1)      /* not done within timeout_ms (the upload may still finish) */
#define FI_LIVERY_FAILED (-2)       /* the server or the game refused it */
#define FI_LIVERY_UNAVAILABLE (-3)  /* this hook cannot upload (yet) */

/* The size of the first host (no livery_sync): an overlay accepts it and reads no further. */
#define FI_OVERLAY_HOST_V1_SIZE 40u

/* fi_hook_capture `what` values. */
#define FI_CAPTURE_SWAPCHAIN 1u /* IDXGISwapChain3* (borrowed: the overlay never releases it) */
#define FI_CAPTURE_QUEUE 2u     /* ID3D12CommandQueue* (borrowed) */

typedef struct FiOverlayHost {
    uint32_t abi;                    /* FI_OVERLAY_ABI */
    uint32_t size;                   /* sizeof(FiOverlayHost): 48 on x64 (40 without livery_sync) */
    const wchar_t *ui_pipe;          /* L"\\\\.\\pipe\\ForzaMP-<32 hex>-ui", NUL-terminated; copied */
    void *(*capture)(uint32_t what); /* hook export fi_hook_capture, or NULL */
    void (*log)(const char *line);   /* hook's log_append (UTF-8, no newline), or NULL: then
                                        data\bin\forzamp-overlay.log next to the DLL */
    uint32_t flags;                  /* FI_OVERLAY_DEV */
    /* size >= 48 (hook 0.3.0+fh2online.65 and later): retired (CR-S59), never called by this
       overlay; it returned a FI_LIVERY_* code within timeout_ms, on an overlay thread. */
    int32_t (*livery_sync)(uint32_t timeout_ms);
} FiOverlayHost;

/* Return values. */
#define FI_OVERLAY_OK 0
#define FI_OVERLAY_E_NULL (-1)     /* host is NULL */
#define FI_OVERLAY_E_ABI (-2)      /* abi != FI_OVERLAY_ABI */
#define FI_OVERLAY_E_SIZE (-3)     /* size smaller than this DLL reads */
#define FI_OVERLAY_E_PIPE (-4)     /* ui_pipe missing or malformed */
#define FI_OVERLAY_E_AGAIN (-5)    /* already started in this process */
#define FI_OVERLAY_E_PANIC (-6)    /* failed while starting (caught) */
#define FI_OVERLAY_E_PLATFORM (-7) /* not a Windows build */

/* Returns at once: 0 started (work continues on the overlay's own threads), <0 refused. */
__declspec(dllexport) int32_t fi_overlay_start(const FiOverlayHost *host);

/* The 3.x overlay's player card (fi_overlay_player_card) is gone: the 4.0 hook opens the gamercard column through
 * fi_overlay_v4_open (fi_overlay_v4.h). */

/* The 3.x overlay's PNG fit (T19, OD-138; docs/launcher/PNG_FIT.md). The 4.0 overlay does not export fi_overlay_fit_png /
 * fi_overlay_png_fit_version (the hook's livery share then goes without them); the layout below stays as the hook's contract:
 * fit a picture into a byte budget as a PNG the game reads (the game decodes through WIC as 24/32bpp
 * BGR(A)/RGBA only, livery-share.md §4d). The input is any picture WIC decodes. Each step scales it
 * (Fant, aspect kept) to steps_permille[i]/1000 of its sides and writes an 8-bit, non-interlaced PNG
 * with only IHDR/IDAT/IEND (colour type 6 RGBA with keep_alpha, else 2 RGB), adaptive row filters,
 * zlib level 9; the first step at most max_bytes wins. Inputs over 4096x4096 pixels (16.8 Mpx) are
 * refused from their header, before any decode (part of version 1). Any thread: COM is initialised
 * for the call (an STA thread keeps its apartment). Nothing is allocated for the caller. */
#define FI_PNG_FIT_VERSION 1u     /* FiPngFit.version this overlay reads (fi_overlay_png_fit_version) */
#define FI_PNG_FIT_MAX_STEPS 16u
typedef struct FiPngFit {
    uint32_t version;        /* FI_PNG_FIT_VERSION; a newer version than the overlay's is refused */
    uint32_t size;           /* sizeof(FiPngFit): 92 for version 1 */
    uint32_t max_bytes;      /* the PNG answered is at most this many bytes */
    uint32_t hard_cap_bytes; /* and never more than this, whatever out_cap (0: out_cap only) */
    uint32_t keep_alpha;     /* 1: colour type 6 (RGBA); 0: colour type 2 (RGB, alpha dropped) */
    uint32_t min_width;      /* a step narrower than this ends the search (at least 1) */
    uint32_t step_count;     /* used entries of steps_permille (1..FI_PNG_FIT_MAX_STEPS) */
    uint32_t steps_permille[FI_PNG_FIT_MAX_STEPS]; /* 1..1000, tried in order (1000: original size) */
} FiPngFit;

#define FI_PNG_FIT_OK 0
#define FI_PNG_FIT_E_ARGS (-1)    /* a null pointer, empty or > 4 MiB input, a bad step list */
#define FI_PNG_FIT_E_VERSION (-2) /* fit->version newer than this overlay, or size too small */
#define FI_PNG_FIT_E_COM (-3)     /* COM or the WIC factory unavailable on this thread */
#define FI_PNG_FIT_E_DECODE (-4)  /* not a picture WIC decodes, a side over 16384, or over 4096x4096 pixels */
#define FI_PNG_FIT_E_ENCODE (-5)  /* scaling or writing failed */
#define FI_PNG_FIT_E_TOO_BIG (-6) /* no step came within max_bytes (and the caps) */

/* Optional exports (OD-193 F-2; resolve with GetProcAddress, absent before): the game's own PLAYER ACTIONS popup offers ADD /
 * REMOVE / ACCEPT / CANCEL FRIEND and REPORT PLAYER. The hook adds the items; the launcher holds the account's friend list and
 * makes the calls. 4.0 (src/v4/player_actions_v4.h): the player is looked up by XUID in the launcher's overlay view (its lobby
 * players, then its friends) and the action goes as the launcher's own overlay action (POST /local/v1/overlay/action: befriend,
 * addFriend, acceptFriend, removeFriend, cancelRequest, report), as the gamercard column sends it. Any thread, return at once,
 * never wait for the launcher.
 *
 * fi_overlay_player_state(xuid): the friend item to offer, FI_PLAYER_*; FI_PLAYER_UNKNOWN while no launcher answers or the
 * view does not know the XUID (then only REPORT PLAYER, which cannot go). The view is kept fresh by its long poll, so a popup
 * that keeps asking sees a change. */
#define FI_PLAYER_UNKNOWN 0u  /* not known yet (or no launcher) */
#define FI_PLAYER_NONE 1u     /* ADD FRIEND */
#define FI_PLAYER_FRIEND 2u   /* REMOVE FRIEND */
#define FI_PLAYER_INCOMING 3u /* ACCEPT FRIEND REQUEST */
#define FI_PLAYER_OUTGOING 4u /* CANCEL FRIEND REQUEST */
#define FI_PLAYER_OWN 5u      /* a profile of this account: no item at all */
__declspec(dllexport) uint32_t fi_overlay_player_state(uint64_t xuid);

/* fi_overlay_player_action(xuid, kind, reason): one user action (kind FI_PLAYER_ACT_*; reason FI_REPORT_* for a report, else 0).
 * Returns its id (non-zero), or 0 when it cannot go (bad arguments, no launcher, a player the view does not know, a report
 * reason the launcher does not offer). */
#define FI_PLAYER_ACT_ADD 1u
#define FI_PLAYER_ACT_REMOVE 2u
#define FI_PLAYER_ACT_ACCEPT 3u
#define FI_PLAYER_ACT_CANCEL 4u
#define FI_PLAYER_ACT_REPORT 5u
#define FI_REPORT_CHEATING 1u
#define FI_REPORT_ABUSE 2u
#define FI_REPORT_OTHER 3u
__declspec(dllexport) uint32_t fi_overlay_player_action(uint64_t xuid, uint32_t kind, uint32_t reason);

/* fi_overlay_player_result(id, &result, &state): 1 answered (FI_PLAYER_RESULT_* and the player's FI_PLAYER_* state now, or
 * FI_PLAYER_UNKNOWN: the 4.0 overlay leaves the state to fi_overlay_player_state; the id is forgotten), 0 still waiting, -1 an id
 * unknown here (never made, already read, or unanswered for 60 s). The 4.0 overlay answers NONE when the launcher took the action
 * (its notice toast says how it went), TRY_LATER / NOT_FOUND / FAILED / REPORT_FAILED when it refused it or never answered. */
#define FI_PLAYER_RESULT_NONE 0u              /* nothing for the game to show (the launcher's notice says it; one's own profile) */
#define FI_PLAYER_RESULT_REPORT_SUBMITTED 1u
#define FI_PLAYER_RESULT_REPORT_FAILED 2u
#define FI_PLAYER_RESULT_TRY_LATER 3u
#define FI_PLAYER_RESULT_REQUEST_SENT 4u
#define FI_PLAYER_RESULT_FRIENDS 5u
#define FI_PLAYER_RESULT_REMOVED 6u
#define FI_PLAYER_RESULT_CANCELLED 7u
#define FI_PLAYER_RESULT_NOT_FOUND 8u
#define FI_PLAYER_RESULT_LIMIT 9u
#define FI_PLAYER_RESULT_FAILED 10u
__declspec(dllexport) int32_t fi_overlay_player_result(uint32_t id, uint32_t *result, uint32_t *state);

#ifdef __cplusplus
}
#endif

#endif /* FI_OVERLAY_H */
