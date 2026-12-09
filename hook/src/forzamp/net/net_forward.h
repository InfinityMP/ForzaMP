/* ForzaMP hook, GPL-3.0-or-later (see LICENSE). */
/* net_forward.c: the forward of a game request to the configured server. Both forwards: 1 answered (status,
   headers and body set), else 0 and *error is what the game gets. */
#ifndef FI_NET_FORWARD_H
#define FI_NET_FORWARD_H
#include "net_request.h"

/* tests only (net_deadline_test.c): the hook's forward deadline in ms, 0 computed */
extern DWORD net_forward_deadline_test_ms;

/* The forward, then the backoff's note of its answer (on the calling thread, bounded by WinHTTP only). */
int net_forward_noted(NetRequest *request, HRESULT *error);
/* net_forward_noted on a thread of its own, within the hook's deadline (the worker's). */
int net_forward_bounded(NetRequest *request, HRESULT *error);
#endif
