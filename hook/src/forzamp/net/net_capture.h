/* ForzaMP hook, GPL-3.0-or-later (see LICENSE). */
/* net_capture.c: the capture file and the network layer's log lines. */
#ifndef FI_NET_CAPTURE_H
#define FI_NET_CAPTURE_H
#include "net_request.h"

/* Forwards that ended without an answer (net_log_failure counts them). */
extern volatile LONG net_failures;

/* Open: "NETWORK: open #<id> <method> <url>" for the first 64 (net_observe.c's families have their own budget). */
void net_log_open(NetRequest *request);
/* Send: whether this request's steps get trace lines (then net_trace writes them). */
int net_trace_wanted(NetRequest *request);
void net_trace(NetRequest *request, const char *step, int with_result, HRESULT result);
/* The request and its outcome, one line of forzamp-network.jsonl. */
void net_capture(NetRequest *request, int answered, HRESULT error);
/* A forward that ended without an answer, once per request (the worker's or the late forward's). */
void net_log_failure(NetRequest *request, const char *why, DWORD win32, ULONGLONG elapsed, HRESULT error);
const char *net_failure_why(DWORD win32);
/* The worker, after the capture: an xtsw answer's line. */
void net_log_xtsw(NetRequest *request, int answered, HRESULT error);
#endif
