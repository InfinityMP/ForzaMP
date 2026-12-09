/* ForzaMP hook, GPL-3.0-or-later (see LICENSE). */
/* net_xhr.c: the request object the CoCreateInstance detour (net.c) hands the game, and its response streams. */
#ifndef FI_NET_XHR_H
#define FI_NET_XHR_H
#include "net_request.h"

extern const NetRequestVtbl net_request_vtable;
HRESULT STDMETHODCALLTYPE net_request_query(NetRequest *self, REFIID iid, void **out);
/* The response body as an ISequentialStream of its own (a copy); 0 out of memory. */
SequentialStream *memory_stream_create(const Buffer *body);
/* All of `data` into the game's own response stream; 0 when it took less. */
int net_write_all(SequentialStream *stream, const unsigned char *data, size_t size);
#endif
