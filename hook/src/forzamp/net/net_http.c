/* ForzaMP hook, GPL-3.0-or-later (see LICENSE). */
/* The network layer's HTTP (net_http.h): WinHTTP and OLE32's CoTaskMemAlloc, loaded on first use, and the bounds
   every request handle gets. (W12: the hook's own calls to the server, the Beta line's only, are gone.) */
#include "net_http.h"
#include "../forzamp.h"
#include "../../core/support.h"
#include "net_buffer.h"
#include "net_config.h"

static SRWLOCK net_api_lock = SRWLOCK_INIT;

/* ------------------------------------------------------- lazily loaded APIs */

typedef void *(WINAPI *CoTaskMemAllocFn)(SIZE_T);

static int net_ole_state, net_http_state; /* 0 untried, 1 ready, -1 unavailable */
static CoTaskMemAllocFn net_co_task_mem_alloc;
WinHttpOpenFn http_open;
WinHttpConnectFn http_connect;
WinHttpOpenRequestFn http_open_request;
WinHttpAddRequestHeadersFn http_add_headers;
WinHttpSendRequestFn http_send;
WinHttpReceiveResponseFn http_receive;
WinHttpQueryHeadersFn http_query_headers;
WinHttpQueryDataAvailableFn http_query_available;
WinHttpReadDataFn http_read;
WinHttpCloseHandleFn http_close;
WinHttpSetTimeoutsFn http_set_timeouts;
WinHttpSetOptionFn http_set_option;

/* The game frees response-header strings with OLE32's CoTaskMemFree, which
   Azimuth forwards to the real ole32.dll; allocate from the same place. */
/* W-13: no hook lock is held across a call out of the hook. The loader (LoadLibraryExW,
   GetProcAddress: the loader lock) runs before net_api_lock is taken; the lock only publishes the
   result, once (two first callers may both load: a module load is reference counted and the
   addresses are the same). */
void *net_task_alloc(size_t size) {
    AcquireSRWLockShared(&net_api_lock);
    int state = net_ole_state;
    ReleaseSRWLockShared(&net_api_lock);
    if (!state) {
        HMODULE ole = LoadLibraryExW(L"ole32.dll", 0, LOAD_LIBRARY_SEARCH_SYSTEM32);
        CoTaskMemAllocFn alloc = ole ? (CoTaskMemAllocFn)(uintptr_t)GetProcAddress(ole, "CoTaskMemAlloc") : 0;
        AcquireSRWLockExclusive(&net_api_lock);
        if (!net_ole_state) {
            net_co_task_mem_alloc = alloc;
            net_ole_state = alloc ? 1 : -1;
        }
        ReleaseSRWLockExclusive(&net_api_lock);
    }
    AcquireSRWLockShared(&net_api_lock);
    CoTaskMemAllocFn alloc = net_ole_state > 0 ? net_co_task_mem_alloc : 0;
    ReleaseSRWLockShared(&net_api_lock);
    return alloc ? alloc(size) : 0;
}

int net_load_winhttp(void) {
    AcquireSRWLockShared(&net_api_lock);
    int state = net_http_state;
    ReleaseSRWLockShared(&net_api_lock);
    if (state) return state > 0;
    HMODULE http = LoadLibraryExW(L"winhttp.dll", 0, LOAD_LIBRARY_SEARCH_SYSTEM32);
    void *found[12];
    for (unsigned i = 0; i < 12; ++i) found[i] = 0;
    static const char *const names[12] = {"WinHttpOpen", "WinHttpConnect", "WinHttpOpenRequest",
                                          "WinHttpAddRequestHeaders", "WinHttpSendRequest", "WinHttpReceiveResponse",
                                          "WinHttpQueryHeaders", "WinHttpQueryDataAvailable", "WinHttpReadData",
                                          "WinHttpCloseHandle", "WinHttpSetTimeouts", "WinHttpSetOption"};
    int all = http != 0;
    for (unsigned i = 0; i < 12 && http; ++i) {
        found[i] = (void *)(uintptr_t)GetProcAddress(http, names[i]);
        all &= found[i] != 0;
    }
    AcquireSRWLockExclusive(&net_api_lock);
    if (!net_http_state) {
        http_open = (WinHttpOpenFn)(uintptr_t)found[0];
        http_connect = (WinHttpConnectFn)(uintptr_t)found[1];
        http_open_request = (WinHttpOpenRequestFn)(uintptr_t)found[2];
        http_add_headers = (WinHttpAddRequestHeadersFn)(uintptr_t)found[3];
        http_send = (WinHttpSendRequestFn)(uintptr_t)found[4];
        http_receive = (WinHttpReceiveResponseFn)(uintptr_t)found[5];
        http_query_headers = (WinHttpQueryHeadersFn)(uintptr_t)found[6];
        http_query_available = (WinHttpQueryDataAvailableFn)(uintptr_t)found[7];
        http_read = (WinHttpReadDataFn)(uintptr_t)found[8];
        http_close = (WinHttpCloseHandleFn)(uintptr_t)found[9];
        http_set_timeouts = (WinHttpSetTimeoutsFn)(uintptr_t)found[10];
        http_set_option = (WinHttpSetOptionFn)(uintptr_t)found[11];
        net_http_state = all ? 1 : -1;
    }
    state = net_http_state;
    ReleaseSRWLockExclusive(&net_api_lock);
    return state > 0;
}

/* The timeouts on the request handle itself, the wait for the response's headers included (not covered by
   WinHttpSetTimeouts; unbounded on some Wine builds, where it also bounds the TLS handshake). A game forward
   also opens a connection of its own (no keep-alive): each forward has its own session anyway. */
void net_bound_handle(HINTERNET http, DWORD connect_ms, DWORD send_ms, DWORD receive_ms, int no_keep_alive) {
    static volatile LONG refused;
    DWORD value = receive_ms;
    http_set_timeouts(http, (int)connect_ms, (int)connect_ms, (int)send_ms, (int)receive_ms);
    int ok = http_set_option(http, WINHTTP_OPTION_RECEIVE_RESPONSE_TIMEOUT, &value, sizeof(value));
    if (no_keep_alive) {
        value = WINHTTP_DISABLE_KEEP_ALIVE;
        ok &= http_set_option(http, WINHTTP_OPTION_DISABLE_FEATURE, &value, sizeof(value));
    }
    if (!ok) net_log_once(&refused, "NETWORK: WinHTTP refused a request option (response timeout or keep-alive).\r\n");
}
