/* ForzaMP hook, GPL-3.0-or-later (see LICENSE). */
/* winrt_activation.c: Azimuth's WinRT activation, as the hook's own objects use it. */
#ifndef FI_WINRT_ACTIVATION_H
#define FI_WINRT_ACTIVATION_H
#include "../../core/forzamp_base.h"
#include "../net/net_buffer.h"

/* Azimuth's providers asked in order (net_offsets) for `name`'s factory as `iid`; `*provider_out` (may be 0) the one
   that answered. */
HRESULT net_activate_raw(const wchar_t *name, const void *iid, void **out, unsigned *provider_out);
/* The activation trace's budget (the first NET_TRACE_MAX_LINES lines, the token's too): `line` plus a line break
   in forzamp.log, then freed. net_trace_lock guards the trace's tables and its HSTRING copy. */
extern SRWLOCK net_trace_lock;
void net_trace_line(Buffer *line);
/* An HSTRING made by Azimuth's WindowsCreateString. */
HRESULT net_make_hstring(const wchar_t *text, void **out);
/* A 14-byte absolute jump to `target` at `at`, once the SHA-256 of its first `hashed` bytes (at most 32) is `hash`:
   1 written, 2 already there, 0 other bytes, -1 the write failed. */
int net_write_jump(unsigned char *at, const void *target, const unsigned char *hash, unsigned hashed);
/* The activation detour, then the fake token (xbl_token_install), each with its line. */
void net_install_trace(void);
#endif
