/* ForzaMP hook, GPL-3.0-or-later (see LICENSE).

   The hook's side of FiOverlayHost (native/overlay/include/fi_overlay.h): what launch.c hands
   fi_overlay_start. Fields are only added at the end with `size` raised; the overlay accepts an
   older size and reads no further. ABI 2 dropped voice chat's voice_send and xuid (abi 1: 64 bytes). */
#ifndef FI_OVERLAY_HOST_H
#define FI_OVERLAY_HOST_H
#include <stddef.h>
#include <stdint.h>

#define LAUNCH_OVERLAY_ABI 2u /* FI_OVERLAY_ABI */
typedef struct {
    unsigned abi, size;
    const wchar_t *ui_pipe;
    void *(*capture)(unsigned what);
    void (*log)(const char *line);
    unsigned flags;
    int (*livery_sync)(unsigned timeout_ms); /* livery.c: retired by CR-S59, always unavailable */
} LaunchOverlayHost;

_Static_assert(offsetof(LaunchOverlayHost, livery_sync) == 40, "FiOverlayHost.livery_sync is at 40");
_Static_assert(sizeof(LaunchOverlayHost) == 48, "FiOverlayHost is 48 bytes");

/* 4.0 (native/overlay/include/fi_overlay_v4.h, FiOverlayHostV4): the same host with the launcher's local API at the end
   (base.size 64, base.flags FI_OVERLAY_V4, base.ui_pipe L""). The overlay copies the token before fi_overlay_start returns. */
#define LAUNCH_OVERLAY_V4 0x4u
typedef struct {
    LaunchOverlayHost base;
    uint32_t lapi_port;
    uint32_t reserved;
    const char *lapi_token;
} LaunchOverlayHostV4;

_Static_assert(offsetof(LaunchOverlayHostV4, lapi_port) == 48, "FiOverlayHostV4.lapi_port is at 48");
_Static_assert(offsetof(LaunchOverlayHostV4, lapi_token) == 56, "FiOverlayHostV4.lapi_token is at 56");
_Static_assert(sizeof(LaunchOverlayHostV4) == 64, "FiOverlayHostV4 is 64 bytes");
#endif
