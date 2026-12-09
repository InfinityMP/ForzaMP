/* ForzaMP hook, GPL-3.0-or-later (see LICENSE). */
/* net_worker: one sent request, from the launcher's waits to the game's final callback (its thread's start). */
#ifndef FI_NET_WORKER_H
#define FI_NET_WORKER_H
#include "../../core/forzamp_base.h"

/* `parameter` is the NetRequest; the worker gives back the reference Send took for it. */
DWORD WINAPI net_worker(void *parameter);
#endif
