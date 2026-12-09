/* ForzaMP hook, GPL-3.0-or-later (see LICENSE).

   Host test for src/forzamp/net/net_forward.c (W10), built for Windows by tests/net_forward_test.py and run there
   or under wine. No WinHTTP, no server. Checked: the header filter (WinHTTP's own headers are never forwarded, in
   any case; look-alikes and other headers are); each step's WinHTTP bound (the game's XHR timeout bounds the
   receive, capped at 60 s, and connect and send never wait longer than it); the hook's own deadline (the car
   database's wait + connect + send + two receives + the slack; the tests' override); the request handle closed
   once, whoever closes it; no forward at all with NetMode off or on Play offline. */
#include <windows.h>
#include <stdio.h>
#include <string.h>
#include <wchar.h>

#include "../src/forzamp/net/net_buffer.c"
#include "../src/forzamp/net/net_forward.c"

void log_append(const char *message) { (void)message; }
void memory_copy(void *destination, const void *source, size_t size) { memcpy(destination, source, size); }
size_t text_length(const char *text) { return strlen(text); }

/* what net_forward.c reaches past this test (never called: no forward gets that far) */
int net_mode = NET_MODE_PROXY;
wchar_t net_server_host[256];
INTERNET_PORT net_server_port = 8081;
int net_server_secure;
static FiConfig test_config;
const FiConfig *fi_cfg(void) { return &test_config; }
int fi_launch_protocol(void) { return 0; }
int fi_launch_live(void) { return 0; }
const wchar_t *azimuth_account_token(void) { return 0; }
size_t azimuth_account_auth_header(wchar_t *out, size_t cap) { (void)out; (void)cap; return 0; }
void azimuth_world_car_db_wait(unsigned ms) { (void)ms; }
const wchar_t *azimuth_world_car_db_header(void) { return 0; }
static FiGameOps test_ops;
const FiGameOps *fi_game_ops(void) { return &test_ops; }
int fi_launch_dev_refused(DWORD status, const unsigned char *body, size_t size) {
    (void)status; (void)body; (void)size;
    return 0;
}
int fi_launch_refused(DWORD status) { (void)status; return 0; }
int net_load_winhttp(void) { return 0; }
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
void net_bound_handle(HINTERNET http, DWORD connect_ms, DWORD send_ms, DWORD receive_ms, int no_keep_alive) {
    (void)http; (void)connect_ms; (void)send_ms; (void)receive_ms; (void)no_keep_alive;
}
void net_trace(NetRequest *request, const char *step, int with_result, HRESULT result) {
    (void)request; (void)step; (void)with_result; (void)result;
}
void net_log_failure(NetRequest *request, const char *why, DWORD win32, ULONGLONG elapsed, HRESULT error) {
    (void)request; (void)why; (void)win32; (void)elapsed; (void)error;
}
const char *net_failure_why(DWORD win32) { (void)win32; return "transport error"; }
ULONG STDMETHODCALLTYPE net_request_release(NetRequest *self) { (void)self; return 0; }
void net_backoff_note(NetRequest *request) { (void)request; }

static unsigned test_closes;
static BOOL WINAPI test_close(HINTERNET handle) {
    (void)handle;
    ++test_closes;
    return TRUE;
}

static int failures;
static void check(int ok, const char *what) {
    printf("  %-82s %s\n", what, ok ? "ok" : "FAIL");
    failures += !ok;
}

static int forwarded(const wchar_t *line) { return net_header_is_forwarded(line, wcslen(line)); }

static int bounds(DWORD timeout_ms, DWORD connect, DWORD send, DWORD receive) {
    NetRequest request = {0};
    DWORD c = 0, s = 0, r = 0;
    request.timeout_ms = timeout_ms;
    net_forward_bounds(&request, &c, &s, &r);
    return c == connect && s == send && r == receive;
}

static DWORD deadline(DWORD timeout_ms) {
    NetRequest request = {0};
    request.timeout_ms = timeout_ms;
    return net_forward_deadline_ms(&request);
}

int main(void) {
    check(!forwarded(L"Host: gameservices.fh2.forzamotorsport.net\r") && !forwarded(L"content-length: 12\r") &&
              !forwarded(L"CONNECTION: keep-alive\r") && !forwarded(L"Transfer-Encoding: chunked\r") &&
              !forwarded(L"Accept-Encoding: gzip\r"),
          "WinHTTP's own headers are not forwarded, in any case");
    check(forwarded(L"Content-Type: application/json\r") && forwarded(L"X-ClassName: Scoreboard\r") &&
              forwarded(L"Authorization: XBL3.0 x=1;t\r") && forwarded(L"Accept: */*\r"),
          "the game's other headers are");
    check(forwarded(L"Hostname: x\r") && forwarded(L"X-Host: x\r") && forwarded(L"Content-Length-Extra: 1\r"),
          "look-alike names are forwarded (only the exact name and its colon is WinHTTP's)");
    check(forwarded(L"Host") && forwarded(L""), "a line shorter than a name is forwarded");

    check(bounds(0, 5000, 30000, 30000), "no XHR timeout: connect 5 s, send 30 s, receive 30 s");
    check(bounds(1000, 1000, 1000, 1000), "a 1 s XHR timeout bounds every step");
    check(bounds(10000, 5000, 10000, 10000), "a 10 s XHR timeout: connect 5 s, send and receive 10 s");
    check(bounds(60000, 5000, 30000, 60000), "a 60 s XHR timeout: the receive's cap");
    check(bounds(120000, 5000, 30000, 60000), "a 120 s XHR timeout is capped at 60 s");

    check(deadline(0) == 15000u + 5000u + 30000u + 2u * 30000u + 5000u, "the deadline without an XHR timeout: 115 s");
    check(deadline(1000) == 15000u + 1000u + 1000u + 2u * 1000u + 5000u, "with a 1 s XHR timeout: 24 s");
    check(deadline(120000) == 15000u + 5000u + 30000u + 2u * 60000u + 5000u, "with a capped one: 175 s");
    net_forward_deadline_test_ms = 777;
    check(deadline(0) == 777 && deadline(120000) == 777, "the tests' deadline replaces the computed one");
    net_forward_deadline_test_ms = 0;

    NetRequest request = {0};
    http_close = test_close;
    request.http_handle = (void *)(uintptr_t)0x1234;
    net_forward_close(&request);
    net_forward_close(&request);
    check(test_closes == 1 && !request.http_handle, "the request handle is closed once");
    check(!net_forward_stopped(&request), "a forward the worker did not give up on is not stopped");
    request.timed_out = 1;
    check(net_forward_stopped(&request), "past the deadline it is");
    request.timed_out = 0;
    request.aborted = 1;
    check(net_forward_stopped(&request), "and after an Abort");

    HRESULT error = S_OK;
    net_mode = NET_MODE_CAPTURE;
    check(!net_forward_bounded(&request, &error) && error == NET_OFFLINE_ERROR, "NetMode Capture: nothing forwarded");
    net_mode = NET_MODE_PROXY;
    test_config.launch = FI_LAUNCH_OFFLINE;
    error = S_OK;
    check(!net_forward_bounded(&request, &error) && error == NET_OFFLINE_ERROR, "Play offline: nothing forwarded");

    printf(failures ? "net_forward_test: %d FAILED\n" : "net_forward_test: ok\n", failures);
    return failures != 0;
}
