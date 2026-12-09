/* ForzaMP hook, GPL-3.0-or-later (see LICENSE). */
/* The game's request forwarded to the configured server (net_forward.h), as http(s)://SERVER/<original host + path>
   with the original headers minus WinHTTP's own, within WinHTTP's bounds and the hook's own deadline. */
#include "net_forward.h"
#include "../forzamp.h"
#include "../../core/logging.h"
#include "net_buffer.h"
#include "net_config.h"
#include "net_http.h"
#include "net_capture.h"
#include "net_answers.h"

/* T32: every forwarded request ends within a bound. WinHTTP's own timeouts per step (connect,
   send, each receive), the game's XHR timeout (SetProperty) taking the receive's place and capped
   at NET_FORWARD_RECEIVE_MAX_MS; the forward's deadline (a body trickling in) is connect + send +
   two receives, checked between reads, so one read started before it may still run its own
   receive timeout. Bounded, not tight: with the game's timeout at the cap and the waits before the
   forward (the car database, the free-roam lobby) about four minutes in the worst case. A timeout
   or a transport error reaches the game as OnError, never a hang.
   The wait for the response's headers (and Wine's TLS handshake) runs under
   WINHTTP_OPTION_RECEIVE_RESPONSE_TIMEOUT, which WinHttpSetTimeouts leaves alone (unbounded on some
   Wine builds): it is set on every request handle too. Behind WinHTTP's own bounds the hook keeps its
   own: the forward runs on a thread of its own and the worker waits at most the car database's wait
   + connect + send + two receives + NET_FORWARD_SLACK_MS; then it closes the request handle (which
   ends a pending call on Windows), and if the forward has still not come back NET_FORWARD_GRACE_MS
   later (Wine keeps a synchronous call going past the close), the worker leaves it behind and the
   game gets OnError anyway. The forward thread holds its own reference to the request. */
#define NET_FORWARD_CONNECT_MS 5000u
#define NET_FORWARD_SEND_MS 30000u
#define NET_FORWARD_RECEIVE_MS 30000u
#define NET_FORWARD_RECEIVE_MAX_MS 60000u
#define NET_FORWARD_PREPARE_MS 15000u /* azimuth_world_car_db_wait before the first WinHTTP call */
#define NET_FORWARD_SLACK_MS 5000u
#define NET_FORWARD_GRACE_MS 2000u

DWORD net_forward_deadline_test_ms; /* tests only: the hook's forward deadline, 0 computed */

/* Headers WinHTTP manages itself are logged but not forwarded. */
static int net_header_is_forwarded(const wchar_t *line, size_t length) {
    static const wchar_t *const skipped[] = {L"host:", L"content-length:", L"connection:",
                                             L"transfer-encoding:", L"accept-encoding:"};
    for (size_t i = 0; i < ARRAY_COUNT(skipped); ++i) {
        if (wide_starts_ignore_case(line, length, skipped[i])) {
            return 0;
        }
    }
    return 1;
}

static int net_query_text(HINTERNET request, DWORD query, Buffer *out) {
    DWORD size = 0;
    http_query_headers(request, query, WINHTTP_HEADER_NAME_BY_INDEX, WINHTTP_NO_OUTPUT_BUFFER,
                       &size, WINHTTP_NO_HEADER_INDEX);
    if (GetLastError() != ERROR_INSUFFICIENT_BUFFER || !size || !buffer_reserve(out, size)) {
        return 0;
    }
    if (!http_query_headers(request, query, WINHTTP_HEADER_NAME_BY_INDEX, out->data, &size,
                            WINHTTP_NO_HEADER_INDEX)) {
        return 0;
    }
    out->size = size;
    out->data[out->size] = out->data[out->size + 1] = 0;
    return 1;
}

/* T32: each step's WinHTTP bound; the game's XHR timeout, when it set one, bounds the receive. */
static void net_forward_bounds(const NetRequest *request, DWORD *connect_ms, DWORD *send_ms, DWORD *receive_ms) {
    DWORD receive = request->timeout_ms ? request->timeout_ms : NET_FORWARD_RECEIVE_MS;
    if (receive > NET_FORWARD_RECEIVE_MAX_MS) receive = NET_FORWARD_RECEIVE_MAX_MS;
    *receive_ms = receive;
    *connect_ms = receive < NET_FORWARD_CONNECT_MS ? receive : NET_FORWARD_CONNECT_MS;
    *send_ms = receive < NET_FORWARD_SEND_MS ? receive : NET_FORWARD_SEND_MS;
}

/* The hook's own bound on a whole forward (net_forward_bounded), past every WinHTTP one. */
static DWORD net_forward_deadline_ms(const NetRequest *request) {
    DWORD connect_ms, send_ms, receive_ms;
    if (net_forward_deadline_test_ms) return net_forward_deadline_test_ms;
    net_forward_bounds(request, &connect_ms, &send_ms, &receive_ms);
    return NET_FORWARD_PREPARE_MS + connect_ms + send_ms + 2u * receive_ms + NET_FORWARD_SLACK_MS;
}

/* Closes the forward's request handle, once (the forward's own cleanup or the worker's deadline). */
static void net_forward_close(NetRequest *request) {
    HINTERNET http = InterlockedExchangePointer(&request->http_handle, NULL);
    if (http) http_close(http);
}

/* The worker gave up on this forward (its deadline or an Abort): its handle may be closed already. */
static int net_forward_stopped(const NetRequest *request) {
    return request->timed_out || request->aborted;
}

/* Forward to the test server as http://SERVER/<original host + path>. */
static int net_forward(NetRequest *request, HRESULT *error) {
    if (net_mode != NET_MODE_PROXY || fi_cfg()->launch == FI_LAUNCH_OFFLINE) {
        return 0; /* OD-118: never on Play offline */
    }
    HINTERNET session = 0, connection = 0, http = 0;
    Buffer path = {0}, headers = {0}, raw = {0};
    int answered = 0;
    DWORD failure = 0; /* the WinHTTP error that ended the forward (logged), 0 for none */
    ULONGLONG started = 0, deadline = 0;
    *error = NET_OFFLINE_ERROR;
    const wchar_t *url = buffer_wide(&request->url), *rest = url;
    for (const wchar_t *p = url; p[0] && p[1] && p[2]; ++p) {
        if (p[0] == L':' && p[1] == L'/' && p[2] == L'/') {
            rest = p + 3;
            break;
        }
    }
    /* a launcher start forwards only within the launcher's session (offline otherwise) */
    if ((fi_launch_protocol() && !fi_launch_live()) || !net_server_host[0]) {
        goto done;
    }
    if (!net_load_winhttp() || !buffer_append_wide(&path, L"/") ||
        !buffer_append_wide(&path, rest)) {
        goto done;
    }
    /* Original headers minus the ones WinHTTP owns, plus where it was going. */
    for (const wchar_t *line = buffer_wide(&request->request_headers); *line;) {
        size_t length = 0;
        while (line[length] && line[length] != L'\n') {
            ++length;
        }
        size_t taken = line[length] ? length + 1 : length;
        if (net_header_is_forwarded(line, length) &&
            !buffer_append(&headers, line, taken * sizeof(wchar_t))) {
            goto done;
        }
        line += taken;
    }
    char id_text[24];
    unsigned count = 0;
    for (ULONG value = (ULONG)request->id; count == 0 || value; value /= 10) {
        id_text[sizeof(id_text) - 1 - count++] = (char)('0' + value % 10);
    }
    wchar_t id_wide[24];
    for (unsigned i = 0; i < count; ++i) {
        id_wide[i] = (wchar_t)id_text[sizeof(id_text) - count + i];
    }
    id_wide[count] = 0;
    if (!buffer_append_wide(&headers, FI_WIRE_HEADER_PREFIX L"Original-Url: ") ||
        !buffer_append_wide(&headers, url) ||
        !buffer_append_wide(&headers, L"\r\n" FI_WIRE_HEADER_PREFIX L"Request-Id: ") ||
        !buffer_append_wide(&headers, id_wide) || !buffer_append_wide(&headers, L"\r\n")) {
        goto done;
    }
    /* The launcher session's X-Fi-Session and X-Fi-Hook: only ever sent to the server it came from. */
    if (azimuth_account_token()) {
        wchar_t *auth = net_alloc(1200 * sizeof(wchar_t));
        int added = auth && azimuth_account_auth_header(auth, 1200) && buffer_append_wide(&headers, auth) &&
                    buffer_append_wide(&headers, L"\r\n");
        net_free(auth);
        if (!added && fi_launch_protocol()) {
            goto done; /* the session ended in between: offline */
        }
    }
    /* the car database's SHA-256: the server only lets the game's own cars play online, and free
       roam worlds only join the same cars (azimuth_world.c) */
    azimuth_world_car_db_wait(15000);
    const wchar_t *car_db = azimuth_world_car_db_header();
    if (car_db && (!buffer_append_wide(&headers, car_db) || !buffer_append_wide(&headers, L"\r\n"))) {
        goto done;
    }
    /* OD-121: what the player is doing, on the game's 30 s RetrieveForUser (activity.c) */
    wchar_t activity[96];
    if (fi_launch_protocol() &&
        fi_game_ops()->activity_header &&
        fi_game_ops()->activity_header(buffer_wide(&request->request_headers), activity, ARRAY_COUNT(activity)) &&
        (!buffer_append_wide(&headers, activity) || !buffer_append_wide(&headers, L"\r\n"))) {
        goto done;
    }
    /* T32: each step bounded; the game's XHR timeout, when it set one, bounds the receive */
    DWORD connect_ms, send_ms, receive_ms;
    net_forward_bounds(request, &connect_ms, &send_ms, &receive_ms);
    started = GetTickCount64();
    deadline = started + connect_ms + send_ms + 2ull * receive_ms;
    session = http_open(FI_WIRE_USER_AGENT, WINHTTP_ACCESS_TYPE_NO_PROXY, WINHTTP_NO_PROXY_NAME,
                        WINHTTP_NO_PROXY_BYPASS, 0);
    if (!session) {
        failure = GetLastError();
        goto done;
    }
    http_set_timeouts(session, (int)connect_ms, (int)connect_ms, (int)send_ms, (int)receive_ms);
    connection = http_connect(session, net_server_host, net_server_port, 0);
    http = connection ? http_open_request(connection, buffer_wide(&request->method),
                                          buffer_wide(&path), NULL, WINHTTP_NO_REFERER,
                                          WINHTTP_DEFAULT_ACCEPT_TYPES,
                                          net_server_secure ? WINHTTP_FLAG_SECURE : 0)
                      : 0;
    if (!http) {
        failure = GetLastError();
        goto done;
    }
    net_bound_handle(http, connect_ms, send_ms, receive_ms, 1);
    InterlockedExchangePointer(&request->http_handle, http); /* the worker's deadline may close it from now on */
    /* One header per call: a single odd line must not sink the whole request. */
    for (const wchar_t *line = buffer_wide(&headers); *line;) {
        size_t length = 0;
        while (line[length] && line[length] != L'\n') {
            ++length;
        }
        size_t taken = line[length] ? length + 1 : length;
        size_t trimmed = length;
        while (trimmed && (line[trimmed - 1] == L'\r' || line[trimmed - 1] == L' ')) {
            --trimmed;
        }
        if (trimmed && !http_add_headers(http, line, (DWORD)trimmed,
                                         WINHTTP_ADDREQ_FLAG_ADD | WINHTTP_ADDREQ_FLAG_REPLACE)) {
            log_append("NETWORK: WinHTTP rejected one forwarded request header.\r\n");
        }
        line += taken;
    }
    DWORD body_size = (DWORD)request->request_body.size;
    if (fi_launch_protocol() && !fi_launch_live()) goto done;
    if (net_forward_stopped(request)) goto done;
    /* a send or receive that fails: the game gets NET_OFFLINE_ERROR, as without a server */
    net_trace(request, "http_send", 0, 0);
    BOOL step = http_send(http, WINHTTP_NO_ADDITIONAL_HEADERS, 0,
                          body_size ? request->request_body.data : WINHTTP_NO_REQUEST_DATA, body_size, body_size, 0);
    failure = step ? 0 : GetLastError();
    net_trace(request, "http_send done", 1, HRESULT_FROM_WIN32(failure));
    if (!step || net_forward_stopped(request)) goto done;
    net_trace(request, "http_receive", 0, 0);
    step = http_receive(http, NULL);
    failure = step ? 0 : GetLastError();
    net_trace(request, "http_receive done", 1, HRESULT_FROM_WIN32(failure));
    if (!step || net_forward_stopped(request)) goto done;
    if (fi_launch_protocol() && !fi_launch_live()) goto done;
    DWORD status = 0, status_size = sizeof(status);
    if (!http_query_headers(http, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                            WINHTTP_HEADER_NAME_BY_INDEX, &status, &status_size,
                            WINHTTP_NO_HEADER_INDEX)) {
        failure = GetLastError();
        goto done;
    }
    request->status = status;
    net_query_text(http, WINHTTP_QUERY_STATUS_TEXT, &request->status_text);
    /* Raw CRLF headers start with the status line; the game expects only fields. */
    if (net_query_text(http, WINHTTP_QUERY_RAW_HEADERS_CRLF, &raw)) {
        const wchar_t *fields = buffer_wide(&raw);
        while (*fields && *fields != L'\n') {
            ++fields;
        }
        if (*fields) {
            ++fields;
        }
        size_t length = wide_length(fields);
        while (length >= 2 && fields[length - 1] == L'\n' && fields[length - 2] == L'\r' &&
               length >= 4 && fields[length - 3] == L'\n') {
            length -= 2; /* drop the blank line that ends the header block */
        }
        buffer_append(&request->response_headers, fields, length * sizeof(wchar_t));
        if (fi_launch_protocol() && fi_game_ops()->activity_answer) {
            fi_game_ops()->activity_answer(buffer_wide(&request->response_headers));
        }
    }
    for (;;) {
        if (fi_launch_protocol() && !fi_launch_live()) goto done;
        if (request->aborted) goto done; /* the worker answers E_ABORT */
        if (GetTickCount64() >= deadline || request->timed_out) {
            failure = ERROR_WINHTTP_TIMEOUT; /* a body trickling in past the whole bound */
            *error = HRESULT_FROM_WIN32(failure);
            goto done;
        }
        DWORD available = 0, read = 0;
        if (!http_query_available(http, &available)) {
            failure = GetLastError();
            *error = HRESULT_FROM_WIN32(failure);
            goto done;
        }
        if (!available) {
            break;
        }
        if (request->response_body.size + available > NET_MAX_BODY ||
            !buffer_reserve(&request->response_body, available)) {
            *error = E_OUTOFMEMORY;
            goto done;
        }
        if (!http_read(http, request->response_body.data + request->response_body.size, available,
                       &read)) {
            failure = GetLastError();
            *error = HRESULT_FROM_WIN32(failure);
            goto done;
        }
        request->response_body.size += read;
        request->response_body.data[request->response_body.size] = 0;
    }
    /* a connection closed before its Content-Length arrived is an error, never a short body */
    DWORD declared = 0, declared_size = sizeof(declared);
    if (status >= 200 && status != 204 && status != 304 &&
        !wide_starts_ignore_case(buffer_wide(&request->method), request->method.size / sizeof(wchar_t), L"head") &&
        http_query_headers(http, WINHTTP_QUERY_CONTENT_LENGTH | WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_HEADER_NAME_BY_INDEX,
                           &declared, &declared_size, WINHTTP_NO_HEADER_INDEX) &&
        request->response_body.size < declared) {
        failure = ERROR_WINHTTP_CONNECTION_ERROR;
        *error = HRESULT_FROM_WIN32(failure);
        goto done;
    }
    if (
        /* M1 DEV: the server's seat refusal (401 SESSION_NOT_FOUND ends online, 409 refuses this request) */
        fi_launch_dev_refused(status, request->response_body.data, request->response_body.size) ||
        fi_launch_refused(status)) {
        /* CR-S4: the game falls back to offline play as it does without a profile */
        static const char offline[] = "no launcher session";
        request->status = 503;
        buffer_free(&request->status_text);
        buffer_free(&request->response_headers);
        buffer_free(&request->response_body);
        if (!buffer_append_wide(&request->status_text, L"Service Unavailable") ||
            !buffer_append(&request->response_body, offline, sizeof(offline) - 1)) {
            goto done;
        }
    }
    answered = !net_forward_stopped(request); /* the deadline may have closed the handle mid-way */
done:
    net_forward_close(request); /* `http`, unless the worker's deadline closed it already */
    if (connection) {
        http_close(connection);
    }
    if (session) {
        http_close(session);
    }
    buffer_free(&path);
    buffer_free(&headers);
    buffer_free(&raw);
    if (!answered && request->timed_out && !request->aborted) {
        failure = ERROR_WINHTTP_TIMEOUT; /* the hook's deadline closed the handle (a cancelled call) */
    }
    if (!answered && failure && !request->aborted) {
        ULONGLONG now = GetTickCount64();
        net_log_failure(request, request->timed_out ? "deadline" : net_failure_why(failure), failure,
                        started && now > started ? now - started : 0, *error);
    }
    return answered;
}

int net_forward_noted(NetRequest *request, HRESULT *error) {
    int answered = net_forward(request, error);
    if (answered) net_backoff_note(request);
    return answered;
}

/* One forward on its own thread (net_forward_bounded): two references, the worker's and the forward's. */
typedef struct {
    NetRequest *request;
    HANDLE done;
    volatile LONG references;
    int answered;
    HRESULT error;
} NetForwardJob;

static void net_job_release(NetForwardJob *job) {
    if (!InterlockedDecrement(&job->references)) {
        CloseHandle(job->done);
        net_free(job);
    }
}

static DWORD WINAPI net_forward_thread(void *parameter) {
    NetForwardJob *job = parameter;
    NetRequest *request = job->request;
    HRESULT error = NET_OFFLINE_ERROR;
    int answered = net_forward_noted(request, &error);
    job->error = error;
    job->answered = answered;
    SetEvent(job->done);
    net_job_release(job);
    net_request_release(request); /* the forward's reference: the request outlives a forward left behind */
    return 0;
}

/* net_forward_noted within the hook's own deadline (T32): past it, or at an Abort, the request handle is
   closed; a forward still not back NET_FORWARD_GRACE_MS later is left behind (it ends on its own, holding its
   reference) and the game gets NET_OFFLINE_ERROR now. Without a thread, the forward runs here, bounded by
   WinHTTP's timeouts only. */
int net_forward_bounded(NetRequest *request, HRESULT *error) {
    static volatile LONG inline_logged;
    *error = NET_OFFLINE_ERROR;
    if (net_mode != NET_MODE_PROXY || fi_cfg()->launch == FI_LAUNCH_OFFLINE) {
        return 0; /* OD-118: never on Play offline (net_forward says the same) */
    }
    NetForwardJob *job = net_alloc(sizeof(*job));
    HANDLE done = job ? CreateEventW(NULL, TRUE, FALSE, NULL) : 0;
    HANDLE thread = 0;
    if (done) {
        job->request = request;
        job->done = done;
        job->references = 2;
        job->error = NET_OFFLINE_ERROR;
        InterlockedIncrement(&request->references);
        thread = CreateThread(NULL, 0, net_forward_thread, job, 0, NULL);
        if (!thread) InterlockedDecrement(&request->references); /* the worker still holds its own */
    }
    if (!thread) {
        if (done) CloseHandle(done);
        net_free(job);
        net_log_once(&inline_logged, "NETWORK: no thread for a forward: it runs on its worker, bounded by WinHTTP only.\r\n");
        return net_forward_noted(request, error);
    }
    CloseHandle(thread);
    ULONGLONG started = GetTickCount64(), deadline = started + net_forward_deadline_ms(request), closed_at = 0;
    for (;;) {
        ULONGLONG now = GetTickCount64(), until = closed_at ? closed_at + NET_FORWARD_GRACE_MS : deadline;
        DWORD slice = now >= until ? 0 : until - now > 100 ? 100 : (DWORD)(until - now);
        if (WaitForSingleObject(done, slice) == WAIT_OBJECT_0) break;
        now = GetTickCount64();
        if (!closed_at && (request->aborted || now >= deadline)) {
            if (!request->aborted) {
                InterlockedExchange(&request->timed_out, 1);
                net_trace(request, "deadline: the forward's handle is closed", 0, 0);
            }
            net_forward_close(request);
            closed_at = now;
        } else if (closed_at && now >= closed_at + NET_FORWARD_GRACE_MS) {
            if (!request->aborted) {
                net_log_failure(request, "deadline, WinHTTP still blocked after the close", ERROR_WINHTTP_TIMEOUT,
                                now - started, NET_OFFLINE_ERROR);
            }
            net_job_release(job);
            return 0;
        }
    }
    int answered = job->answered;
    *error = job->error;
    net_job_release(job);
    return answered;
}
