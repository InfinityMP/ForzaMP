/* ForzaMP hook, GPL-3.0-or-later (see LICENSE). */
/* What the network layer writes down (net_capture.h): every request in forzamp-network.jsonl, and in forzamp.log
   the first opens, the traced requests' steps, the forwards without an answer and the game-services xtsw answers.
   No URL, header or body in a log line but the open line's method and URL. */
#include "net_capture.h"
#include "../forzamp.h"
#include "../../core/logging.h"
#include "net_buffer.h"
#include "net_config.h"

#define NET_FAILURE_LINES 32
/* Diagnostics: the first NET_TRACE_REQUESTS requests and every ATGHTTP one, at most twice as many in
   all, get a line at Send, at the worker's start, around WinHTTP's send and receive, and at the result. */
#define NET_TRACE_REQUESTS 32

volatile LONG net_failures;      /* forwards that ended without an answer */
static volatile LONG net_traced_requests;
static SRWLOCK net_log_lock = SRWLOCK_INIT;
static volatile LONG net_seen_write_error, net_logged_opens;

/* The first 64 opens; matchmaking and the session directory have their own budget (net_observe.c),
   so their opens still pair with their answer lines late in a session. */
void net_log_open(NetRequest *request) {
    int family = fi_netobs_family(buffer_wide(&request->url), request->url.size / sizeof(wchar_t));
    if (family == FI_NETOBS_MOMATCH) fi_launch_v4_momatch(); /* A3: the game's own matchmaking is in flight */
    if (family ? !fi_netobs_open(family, request->id, buffer_wide(&request->method),
                                 request->method.size / sizeof(wchar_t), buffer_wide(&request->url),
                                 request->url.size / sizeof(wchar_t))
               : InterlockedIncrement(&net_logged_opens) > 64) {
        return;
    }
    Buffer line = {0};
    if (buffer_append_text(&line, "NETWORK: open #") &&
        buffer_append_number(&line, (ULONGLONG)request->id) && buffer_append_text(&line, " ") &&
        buffer_append_json_wide(&line, buffer_wide(&request->method),
                                request->method.size / sizeof(wchar_t)) &&
        buffer_append_text(&line, " ") &&
        buffer_append_json_wide(&line, buffer_wide(&request->url),
                                request->url.size / sizeof(wchar_t)) &&
        buffer_append_text(&line, "\r\n")) {
        log_append((const char *)line.data);
    }
    buffer_free(&line);
}

/* Whether `text` holds `needle` (ASCII letters, case ignored). */
static int net_wide_contains(const wchar_t *text, size_t length, const wchar_t *needle) {
    for (size_t i = 0; text && i < length; ++i) {
        if (wide_starts_ignore_case(text + i, length - i, needle)) return 1;
    }
    return 0;
}

/* At Send: the first NET_TRACE_REQUESTS requests and the ATGHTTP ones (the game's Live gate, one at a
   time), 2 * NET_TRACE_REQUESTS in all. */
int net_trace_wanted(NetRequest *request) {
    int wanted = (request->id > 0 && request->id <= NET_TRACE_REQUESTS) ||
                 net_wide_contains(buffer_wide(&request->request_headers),
                                   request->request_headers.size / sizeof(wchar_t), FI_WIRE_TRACE_HEADER_TOKEN);
    return wanted && InterlockedIncrement(&net_traced_requests) <= 2 * NET_TRACE_REQUESTS;
}

/* "NETWORK: #<id> <step>[ -> 0x<HRESULT>]": no URL, header or body. */
void net_trace(NetRequest *request, const char *step, int with_result, HRESULT result) {
    static const char hex[] = "0123456789ABCDEF";
    if (!request->traced) return;
    Buffer line = {0};
    int ok = buffer_append_text(&line, "NETWORK: #") && buffer_append_number(&line, (ULONGLONG)(ULONG)request->id) &&
             buffer_append_text(&line, " ") && buffer_append_text(&line, step);
    if (ok && with_result) {
        char text[11] = {'0', 'x'};
        for (unsigned i = 0; i < 8; ++i) text[2 + i] = hex[((unsigned)result >> (28 - 4 * i)) & 15];
        ok = buffer_append_text(&line, " -> ") && buffer_append(&line, text, 10);
    }
    if (ok && buffer_append_text(&line, "\r\n")) log_append((const char *)line.data);
    buffer_free(&line);
}

void net_capture(NetRequest *request, int answered, HRESULT error) {
    Buffer line = {0};
    int ok =
        buffer_append_text(&line, "{\"id\":") && buffer_append_number(&line, (ULONGLONG)request->id) &&
        buffer_append_text(&line, ",\"tick_ms\":") && buffer_append_number(&line, GetTickCount64()) &&
        buffer_append_text(&line, net_mode == NET_MODE_PROXY ? ",\"mode\":\"proxy\""
                                                             : ",\"mode\":\"capture\"") &&
        buffer_append_text(&line, ",\"method\":") &&
        buffer_append_json_wide(&line, buffer_wide(&request->method),
                                request->method.size / sizeof(wchar_t)) &&
        buffer_append_text(&line, ",\"url\":") &&
        buffer_append_json_wide(&line, buffer_wide(&request->url),
                                request->url.size / sizeof(wchar_t)) &&
        buffer_append_text(&line, ",\"request_headers\":") &&
        buffer_append_json_wide(&line, buffer_wide(&request->request_headers),
                                request->request_headers.size / sizeof(wchar_t)) &&
        buffer_append_text(&line, ",\"request_body_b64\":") &&
        buffer_append_base64(&line, request->request_body.data, request->request_body.size);
    if (ok && answered) {
        ok = buffer_append_text(&line, ",\"outcome\":\"response\",\"status\":") &&
             buffer_append_number(&line, request->status) &&
             buffer_append_text(&line, ",\"status_text\":") &&
             buffer_append_json_wide(&line, buffer_wide(&request->status_text),
                                     request->status_text.size / sizeof(wchar_t)) &&
             buffer_append_text(&line, ",\"response_headers\":") &&
             buffer_append_json_wide(&line, buffer_wide(&request->response_headers),
                                     request->response_headers.size / sizeof(wchar_t)) &&
             buffer_append_text(&line, ",\"response_body_b64\":") &&
             buffer_append_base64(&line, request->response_body.data, request->response_body.size);
    } else if (ok) {
        ok = buffer_append_text(&line, error == NET_OFFLINE_ERROR ? ",\"outcome\":\"offline\""
                                                                  : ",\"outcome\":\"error\"") &&
             buffer_append_text(&line, ",\"hresult\":") && buffer_append_hresult(&line, error);
    }
    if (ok) {
        ok = buffer_append_text(&line, "}\r\n");
    }
    if (ok && net_log_path[0]) {
        AcquireSRWLockExclusive(&net_log_lock);
        HANDLE file = CreateFileW(net_log_path, FILE_APPEND_DATA, FILE_SHARE_READ | FILE_SHARE_WRITE,
                                  NULL, OPEN_ALWAYS, FILE_ATTRIBUTE_NORMAL, NULL);
        if (file != INVALID_HANDLE_VALUE) {
            DWORD written;
            WriteFile(file, line.data, (DWORD)line.size, &written, NULL);
            CloseHandle(file);
        } else {
            net_log_once(&net_seen_write_error, "NETWORK: cannot open forzamp-network.jsonl for append.\r\n");
        }
        ReleaseSRWLockExclusive(&net_log_lock);
    }
    buffer_free(&line);
}

/* A forward that ended without an answer (T32): one line, "NETWORK: #<id> <method> no answer
   (<why>, Win32 <code>) after <ms> ms; the game gets error 0x<HRESULT>.", for the first
   NET_FAILURE_LINES, then a count at every power of two. No URL (its open line has it), no
   header or body. Never under a lock. */
void net_log_failure(NetRequest *request, const char *why, DWORD win32, ULONGLONG elapsed, HRESULT error) {
    if (InterlockedExchange(&request->failure_logged, 1)) return; /* the worker's or the late forward's, not both */
    LONG count = InterlockedIncrement(&net_failures);
    Buffer line = {0};
    int ok;
    if (count > NET_FAILURE_LINES) {
        if (count & (count - 1)) return;
        ok = buffer_append_text(&line, "NETWORK: forwards without an answer: ") &&
             buffer_append_number(&line, (ULONGLONG)count) && buffer_append_text(&line, " (last #") &&
             buffer_append_number(&line, (ULONGLONG)(ULONG)request->id) && buffer_append_text(&line, " ") &&
             buffer_append_text(&line, why) &&
             buffer_append_text(&line, "; lines past the first 32 are counted only).\r\n");
    } else {
        size_t method_length = request->method.size / sizeof(wchar_t);
        ok = buffer_append_text(&line, "NETWORK: #") && buffer_append_number(&line, (ULONGLONG)(ULONG)request->id) &&
             buffer_append_text(&line, " ") &&
             buffer_append_json_wide(&line, buffer_wide(&request->method), method_length < 16 ? method_length : 16) &&
             buffer_append_text(&line, " no answer (") && buffer_append_text(&line, why) &&
             buffer_append_text(&line, ", Win32 ") && buffer_append_number(&line, win32) &&
             buffer_append_text(&line, ") after ") && buffer_append_number(&line, elapsed) &&
             buffer_append_text(&line, " ms; the game gets error ") && buffer_append_hresult(&line, error) &&
             buffer_append_text(&line, ".\r\n");
    }
    if (ok) log_append((const char *)line.data);
    buffer_free(&line);
}

const char *net_failure_why(DWORD win32) {
    switch (win32) {
    case ERROR_WINHTTP_TIMEOUT: return "timeout";
    case ERROR_WINHTTP_CONNECTION_ERROR: return "connection reset";
    case ERROR_WINHTTP_CANNOT_CONNECT: return "cannot connect";
    case ERROR_WINHTTP_NAME_NOT_RESOLVED: return "name not resolved";
    case ERROR_WINHTTP_INVALID_SERVER_RESPONSE: return "invalid response";
    default: return "transport error";
    }
}

/* 4.0 debug (live debug, 2026-11-24): every game-services xtsw answer as one line, "NETWORK: xtsw #<id>
   <status> <first 8 bytes as hex> len=<n>" (the xtsw status and code), never more of the body. */
void net_log_xtsw(NetRequest *request, int answered, HRESULT error) {
    const wchar_t *u = buffer_wide(&request->url);
    size_t ul = request->url.size / sizeof(wchar_t);
    static const wchar_t tail[] = FI_WIRE_RPC_SUFFIX;
    size_t tl = sizeof(tail) / sizeof(tail[0]) - 1;
    int xtsw = u && ul >= tl;
    for (size_t i = 0; xtsw && i < tl; ++i) {
        wchar_t c = u[ul - tl + i];
        if (c >= L'A' && c <= L'Z') c = (wchar_t)(c - L'A' + L'a');
        xtsw = c == tail[i];
    }
    if (xtsw) {
        static const char hex[] = "0123456789abcdef";
        char line[160];
        size_t n = 0;
        const char *head = "NETWORK: xtsw #";
        while (*head && n < sizeof(line) - 1) line[n++] = *head++;
        char digits[24];
        size_t d = 0;
        unsigned long long v = (unsigned long long)(unsigned long)request->id;
        do { digits[d++] = (char)('0' + v % 10); v /= 10; } while (v && d < sizeof(digits));
        while (d && n < sizeof(line) - 1) line[n++] = digits[--d];
        line[n++] = ' ';
        if (answered) {
            v = (unsigned)request->status;
            d = 0;
            do { digits[d++] = (char)('0' + v % 10); v /= 10; } while (v && d < sizeof(digits));
            while (d && n < sizeof(line) - 1) line[n++] = digits[--d];
            line[n++] = ' ';
            size_t body = request->response_body.size;
            for (size_t i = 0; i < 8 && i < body && n + 3 < sizeof(line); ++i) {
                unsigned char b = request->response_body.data[i];
                line[n++] = hex[b >> 4];
                line[n++] = hex[b & 15];
            }
            const char *len = " len=";
            while (*len && n < sizeof(line) - 1) line[n++] = *len++;
            v = (unsigned long long)body;
            d = 0;
            do { digits[d++] = (char)('0' + v % 10); v /= 10; } while (v && d < sizeof(digits));
            while (d && n < sizeof(line) - 1) line[n++] = digits[--d];
        } else {
            const char *no = "no answer 0x";
            while (*no && n < sizeof(line) - 1) line[n++] = *no++;
            for (int s = 28; s >= 0 && n < sizeof(line) - 1; s -= 4) line[n++] = hex[((unsigned)error >> s) & 15];
        }
        if (n < sizeof(line) - 2) {
            line[n++] = '\r';
            line[n++] = '\n';
        }
        line[n] = 0;
        log_append(line);
    }
}
