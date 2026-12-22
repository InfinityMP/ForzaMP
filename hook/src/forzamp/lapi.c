/* ForzaMP hook, GPL-3.0-or-later (see LICENSE).

   The hook's local API seam. ForzaMP has no launcher of its own: Infinity Launcher writes <Azimuth>\data\forzamp\online.ini and
   starts the game, and the hook's own online session (online/, docs/contracts/MOD_ONLINE.md 4) answers the local routes
   (/local/v1/seat, /local/v1/lobby/intent, /local/v1/overlay/view, ...) in-process, with the same JSON the callers read.
   Nothing is sent over a socket. fi_lapi_send is also what the in-game overlay is given as its host's lapi_send
   (docs/contracts/MOD_OVERLAY.md 2). Without an online session there is nobody to ask: it answers 0. */
#include "forzamp.h"
#include "online/online.h"
#include "../core/logging.h"
#include "../core/support.h"

/* The overlay DLL's path (<Azimuth>\data\forzamp\forzamp-overlay.dll) into `path`: 1 when this start has an online session
   and the path fits. */
int fi_lapi_overlay(wchar_t *path, size_t path_cap) {
    static wchar_t folder[PATH_CAPACITY]; /* the loader's thread only; no stack probe in a build without the CRT */
    if (!fi_online_active()) return 0;
    const wchar_t *root = fi_online_root();
    return root[0] && path_cap >= PATH_CAPACITY && path_join(folder, root, L"data\\forzamp") &&
           path_join(path, folder, L"forzamp-overlay.dll");
}

unsigned fi_lapi_send(const wchar_t *method, const wchar_t *path, const char *body, size_t body_size, char *out, size_t cap,
                      size_t *size) {
    if (fi_online_active()) return fi_online_local(method, path, body, body_size, out, cap, size);
    *size = 0;
    if (cap) out[0] = 0;
    return 0;
}

unsigned fi_lapi_call(const wchar_t *method, const wchar_t *path, char *out, size_t cap, size_t *size) {
    return fi_lapi_send(method, path, 0, 0, out, cap, size);
}
