/* ForzaMP hook, GPL-3.0-or-later (see LICENSE). */
/* net_http.c: WinHTTP, loaded on first use (net_load_winhttp; the pointers are set once, under net_api_lock, before
   it returns 1), OLE32's allocator for strings handed to the game, and the bounds on a request handle. */
#ifndef FI_NET_HTTP_H
#define FI_NET_HTTP_H
#include "../../core/forzamp_base.h"
#include <winhttp.h>

typedef HINTERNET(WINAPI *WinHttpOpenFn)(LPCWSTR, DWORD, LPCWSTR, LPCWSTR, DWORD);
typedef HINTERNET(WINAPI *WinHttpConnectFn)(HINTERNET, LPCWSTR, INTERNET_PORT, DWORD);
typedef HINTERNET(WINAPI *WinHttpOpenRequestFn)(HINTERNET, LPCWSTR, LPCWSTR, LPCWSTR, LPCWSTR,
                                                LPCWSTR *, DWORD);
typedef BOOL(WINAPI *WinHttpAddRequestHeadersFn)(HINTERNET, LPCWSTR, DWORD, DWORD);
typedef BOOL(WINAPI *WinHttpSendRequestFn)(HINTERNET, LPCWSTR, DWORD, LPVOID, DWORD, DWORD,
                                           DWORD_PTR);
typedef BOOL(WINAPI *WinHttpReceiveResponseFn)(HINTERNET, LPVOID);
typedef BOOL(WINAPI *WinHttpQueryHeadersFn)(HINTERNET, DWORD, LPCWSTR, LPVOID, LPDWORD, LPDWORD);
typedef BOOL(WINAPI *WinHttpQueryDataAvailableFn)(HINTERNET, LPDWORD);
typedef BOOL(WINAPI *WinHttpReadDataFn)(HINTERNET, LPVOID, DWORD, LPDWORD);
typedef BOOL(WINAPI *WinHttpCloseHandleFn)(HINTERNET);
typedef BOOL(WINAPI *WinHttpSetTimeoutsFn)(HINTERNET, int, int, int, int);
typedef BOOL(WINAPI *WinHttpSetOptionFn)(HINTERNET, DWORD, LPVOID, DWORD);

extern WinHttpOpenFn http_open;
extern WinHttpConnectFn http_connect;
extern WinHttpOpenRequestFn http_open_request;
extern WinHttpAddRequestHeadersFn http_add_headers;
extern WinHttpSendRequestFn http_send;
extern WinHttpReceiveResponseFn http_receive;
extern WinHttpQueryHeadersFn http_query_headers;
extern WinHttpQueryDataAvailableFn http_query_available;
extern WinHttpReadDataFn http_read;
extern WinHttpCloseHandleFn http_close;
extern WinHttpSetTimeoutsFn http_set_timeouts;
extern WinHttpSetOptionFn http_set_option;

/* CoTaskMemAlloc (the game frees what it gets with CoTaskMemFree); 0 without OLE32. */
void *net_task_alloc(size_t size);
/* 1 when WinHTTP and every pointer above are there. */
int net_load_winhttp(void);
/* WinHttpSetTimeouts plus the response-header timeout on `http`; `no_keep_alive`: a connection of its own. */
void net_bound_handle(HINTERNET http, DWORD connect_ms, DWORD send_ms, DWORD receive_ms, int no_keep_alive);
#endif
