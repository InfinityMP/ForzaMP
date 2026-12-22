#include "../test_declarations.h"
#include <winhttp.h>
/* The real lapi.c answers in-process through the online session (Infinity Launcher's online.ini). The tests that drive launch.c
   without that session (v4_launch_test, v4_intent_test, v4_state_test, v4_overlay_load_test) serve the same local API from a
   fake over loopback HTTP instead: this adapter is that test double's client, read from <root>\data\forzamp\forzamp.toml
   (launcher = "127.0.0.1:<port>", launcher_token = "<token>"), and is never part of the hook. With an online session
   (fi_online_active) every call goes to the real functions. */
#define fi_lapi_call real_lapi_call
#define fi_lapi_send real_lapi_send
#define fi_lapi_overlay real_lapi_overlay
#include "../../../src/forzamp/lapi.c"
#undef fi_lapi_call
#undef fi_lapi_send
#undef fi_lapi_overlay
#include "../../../src/forzamp/online/online.h"

#define LAPI_FILE_MAX 8192u
#define LAPI_TOKEN_MAX 128u

typedef HINTERNET(WINAPI *LapiOpenFn)(LPCWSTR, DWORD, LPCWSTR, LPCWSTR, DWORD);
typedef HINTERNET(WINAPI *LapiConnectFn)(HINTERNET, LPCWSTR, INTERNET_PORT, DWORD);
typedef HINTERNET(WINAPI *LapiOpenRequestFn)(HINTERNET, LPCWSTR, LPCWSTR, LPCWSTR, LPCWSTR, LPCWSTR *, DWORD);
typedef BOOL(WINAPI *LapiSendFn)(HINTERNET, LPCWSTR, DWORD, LPVOID, DWORD, DWORD, DWORD_PTR);
typedef BOOL(WINAPI *LapiReceiveFn)(HINTERNET, LPVOID);
typedef BOOL(WINAPI *LapiQueryHeadersFn)(HINTERNET, DWORD, LPCWSTR, LPVOID, LPDWORD, LPDWORD);
typedef BOOL(WINAPI *LapiQueryAvailableFn)(HINTERNET, LPDWORD);
typedef BOOL(WINAPI *LapiReadFn)(HINTERNET, LPVOID, DWORD, LPDWORD);
typedef BOOL(WINAPI *LapiCloseFn)(HINTERNET);
typedef BOOL(WINAPI *LapiTimeoutsFn)(HINTERNET, int, int, int, int);

static struct {
    LapiOpenFn open;
    LapiConnectFn connect;
    LapiOpenRequestFn open_request;
    LapiSendFn send;
    LapiReceiveFn receive;
    LapiQueryHeadersFn query_headers;
    LapiQueryAvailableFn query_available;
    LapiReadFn read;
    LapiCloseFn close;
    LapiTimeoutsFn timeouts;
} lapi_http;
static volatile LONG lapi_http_state; /* 0 not loaded, 1 loaded, -1 unavailable */

static unsigned short lapi_port;
static wchar_t lapi_auth[32 + LAPI_TOKEN_MAX]; /* "Authorization: Bearer <token>" */
static wchar_t lapi_root[PATH_CAPACITY];

static int lapi_load_winhttp(void) {
    if (lapi_http_state) return lapi_http_state > 0;
    HMODULE http = LoadLibraryExW(L"winhttp.dll", 0, LOAD_LIBRARY_SEARCH_SYSTEM32);
    static const char *const names[10] = {"WinHttpOpen", "WinHttpConnect", "WinHttpOpenRequest", "WinHttpSendRequest",
                                          "WinHttpReceiveResponse", "WinHttpQueryHeaders", "WinHttpQueryDataAvailable",
                                          "WinHttpReadData", "WinHttpCloseHandle", "WinHttpSetTimeouts"};
    void *found[10];
    int all = http != 0;
    for (unsigned i = 0; i < 10; ++i) {
        found[i] = http ? (void *)(uintptr_t)GetProcAddress(http, names[i]) : 0;
        all &= found[i] != 0;
    }
    lapi_http.open = (LapiOpenFn)(uintptr_t)found[0];
    lapi_http.connect = (LapiConnectFn)(uintptr_t)found[1];
    lapi_http.open_request = (LapiOpenRequestFn)(uintptr_t)found[2];
    lapi_http.send = (LapiSendFn)(uintptr_t)found[3];
    lapi_http.receive = (LapiReceiveFn)(uintptr_t)found[4];
    lapi_http.query_headers = (LapiQueryHeadersFn)(uintptr_t)found[5];
    lapi_http.query_available = (LapiQueryAvailableFn)(uintptr_t)found[6];
    lapi_http.read = (LapiReadFn)(uintptr_t)found[7];
    lapi_http.close = (LapiCloseFn)(uintptr_t)found[8];
    lapi_http.timeouts = (LapiTimeoutsFn)(uintptr_t)found[9];
    InterlockedExchange(&lapi_http_state, all ? 1 : -1);
    return all;
}

static int lapi_is(const char *text, size_t size, const char *want) {
    return size == text_length(want) && memory_equal(text, want, size);
}

static int lapi_line(const char *line, size_t size, const char **key, size_t *key_size, const char **value,
                     size_t *value_size) {
    size_t i = 0, k;
    while (i < size && (line[i] == ' ' || line[i] == '\t')) ++i;
    k = i;
    while (i < size && ((line[i] >= 'a' && line[i] <= 'z') || line[i] == '_' || (line[i] >= '0' && line[i] <= '9'))) ++i;
    if (i == k) return 0;
    *key = line + k;
    *key_size = i - k;
    while (i < size && (line[i] == ' ' || line[i] == '\t')) ++i;
    if (i >= size || line[i++] != '=') return 0;
    while (i < size && (line[i] == ' ' || line[i] == '\t')) ++i;
    if (i >= size || line[i++] != '"') return 0;
    size_t v = i;
    while (i < size && line[i] != '"') {
        if (line[i] == '\\' || (unsigned char)line[i] < 0x20) return 0;
        ++i;
    }
    if (i >= size) return 0;
    *value = line + v;
    *value_size = i - v;
    return 1;
}

static unsigned lapi_loopback_port(const char *text, size_t size) {
    static const char host[] = "127.0.0.1:";
    unsigned port = 0;
    size_t n = sizeof(host) - 1;
    if (size <= n || size > n + 5 || !memory_equal(text, host, n)) return 0;
    for (size_t i = n; i < size; ++i) {
        if (text[i] < '0' || text[i] > '9') return 0;
        port = port * 10u + (unsigned)(text[i] - '0');
    }
    return port <= 65535u ? port : 0;
}

/* The test double's session file: 1 when <root>\data\forzamp\forzamp.toml names a fake local API. */
int fi_test_lapi_load(const wchar_t *root) {
    static wchar_t folder[PATH_CAPACITY], path[PATH_CAPACITY];
    static char text[LAPI_FILE_MAX];
    size_t n = 0, port = 0, token_size = 0;
    const char *token = 0;
    DWORD got = 0;
    lapi_port = 0;
    lapi_auth[0] = 0;
    if (!path_join(folder, root, L"data\\forzamp") || !path_join(path, folder, L"forzamp.toml")) return 0;
    HANDLE f = CreateFileW(path, GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, 0, OPEN_EXISTING,
                           FILE_ATTRIBUTE_NORMAL, 0);
    if (f == INVALID_HANDLE_VALUE) return 0;
    while (n + 1 < sizeof(text) && ReadFile(f, text + n, (DWORD)(sizeof(text) - 1 - n), &got, 0) && got) n += got;
    CloseHandle(f);
    if (n + 1 >= sizeof(text)) n = 0;
    for (size_t at = 0; at < n;) {
        size_t end = at;
        while (end < n && text[end] != '\n') ++end;
        size_t size = end > at && text[end - 1] == '\r' ? end - at - 1 : end - at;
        const char *key = 0, *value = 0;
        size_t key_size = 0, value_size = 0;
        if (lapi_line(text + at, size, &key, &key_size, &value, &value_size)) {
            if (lapi_is(key, key_size, "launcher")) {
                port = lapi_loopback_port(value, value_size);
            } else if (lapi_is(key, key_size, "launcher_token")) {
                token = value;
                token_size = value_size;
                for (size_t i = 0; i < value_size; ++i) {
                    if (value[i] <= 0x20 || value[i] >= 0x7f) token_size = 0;
                }
            }
        }
        at = end + 1;
    }
    static const wchar_t prefix[] = L"Authorization: Bearer ";
    size_t p = ARRAY_COUNT(prefix) - 1;
    if (port && token && token_size && token_size <= LAPI_TOKEN_MAX) {
        memory_copy(lapi_auth, prefix, p * sizeof(wchar_t));
        for (size_t i = 0; i < token_size; ++i) lapi_auth[p + i] = (wchar_t)(unsigned char)token[i];
        lapi_auth[p + token_size] = 0;
        lapi_port = (unsigned short)port;
    }
    fi_udp_zero(text, sizeof(text));
    if (lapi_port) {
        size_t r = 0;
        while (root[r] && r + 1 < PATH_CAPACITY) {
            lapi_root[r] = root[r];
            ++r;
        }
        lapi_root[r] = 0;
    }
    return lapi_port != 0;
}

int fi_lapi_overlay(wchar_t *path, size_t path_cap) {
    static wchar_t folder[PATH_CAPACITY];
    if (fi_online_active()) return real_lapi_overlay(path, path_cap);
    return lapi_port && lapi_root[0] && path_cap >= PATH_CAPACITY && path_join(folder, lapi_root, L"data\\forzamp") &&
           path_join(path, folder, L"forzamp-overlay.dll");
}

unsigned fi_lapi_call(const wchar_t *method, const wchar_t *path, char *out, size_t cap, size_t *size) {
    return fi_lapi_send(method, path, 0, 0, out, cap, size);
}

unsigned fi_lapi_send(const wchar_t *method, const wchar_t *path, const char *body, size_t body_size, char *out, size_t cap,
                      size_t *size) {
    static const wchar_t json_header[] = L"\r\nContent-Type: application/json";
    wchar_t headers[ARRAY_COUNT(lapi_auth) + ARRAY_COUNT(json_header)];
    HINTERNET session = 0, connection = 0, request = 0;
    DWORD status = 0, status_size = sizeof(status);
    size_t used = 0;
    int whole = 1;
    if (fi_online_active()) return real_lapi_send(method, path, body, body_size, out, cap, size);
    *size = 0;
    if (cap) out[0] = 0;
    if (!lapi_port || !cap || body_size > 0xffffu || !lapi_load_winhttp()) return 0;
    size_t h = 0;
    while (lapi_auth[h]) {
        headers[h] = lapi_auth[h];
        ++h;
    }
    if (body) {
        for (size_t i = 0; json_header[i]; ++i) headers[h++] = json_header[i];
    }
    headers[h] = 0;
    session = lapi_http.open(L"ForzaMPHookTest/4", WINHTTP_ACCESS_TYPE_NO_PROXY, WINHTTP_NO_PROXY_NAME,
                             WINHTTP_NO_PROXY_BYPASS, 0);
    if (!session) goto done;
    lapi_http.timeouts(session, 2000, 2000, 5000, 20000);
    connection = lapi_http.connect(session, L"127.0.0.1", lapi_port, 0);
    request = connection ? lapi_http.open_request(connection, method, path, NULL, WINHTTP_NO_REFERER,
                                                  WINHTTP_DEFAULT_ACCEPT_TYPES, 0)
                         : 0;
    if (!request ||
        !lapi_http.send(request, headers, (DWORD)-1L, body ? (LPVOID)(uintptr_t)body : WINHTTP_NO_REQUEST_DATA,
                        (DWORD)body_size, (DWORD)body_size, 0) ||
        !lapi_http.receive(request, NULL) ||
        !lapi_http.query_headers(request, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                                 WINHTTP_HEADER_NAME_BY_INDEX, &status, &status_size, WINHTTP_NO_HEADER_INDEX)) {
        status = 0;
        goto done;
    }
    for (;;) {
        DWORD available = 0, read = 0;
        if (!lapi_http.query_available(request, &available) || !available) break;
        if (used + available >= cap) {
            whole = 0;
            char chunk[256];
            if (!lapi_http.read(request, chunk, available < sizeof(chunk) ? available : sizeof(chunk), &read) || !read) break;
            fi_udp_zero(chunk, sizeof(chunk));
            continue;
        }
        if (!lapi_http.read(request, out + used, available, &read) || !read) break;
        used += read;
    }
    if (!whole) {
        fi_udp_zero(out, cap);
        used = 0;
    }
    out[used] = 0;
    *size = used;
done:
    if (request) lapi_http.close(request);
    if (connection) lapi_http.close(connection);
    if (session) lapi_http.close(session);
    fi_udp_zero(headers, sizeof(headers));
    return status;
}

/* tests/online_flow_test.c: one local API request as launch.c sends it (fi_lapi_send: in-process for an Infinity Launcher
   start), its status and its answer (NUL-terminated) in `out`. */
__declspec(dllexport) unsigned Fh2TestLapiSend(const wchar_t *method, const wchar_t *path, const char *body, char *out, unsigned cap) {
    size_t size = 0;
    return fi_lapi_send(method, path, body, body ? text_length(body) : 0, out, cap, &size);
}

/* tests/online_flow_test.c: the end of the online session (fi_online_end), as the hook's exit paths call it. */
__declspec(dllexport) void Fh2TestOnlineEnd(void) {
    fi_online_end();
}
