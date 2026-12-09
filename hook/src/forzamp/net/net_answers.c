/* ForzaMP hook, GPL-3.0-or-later (see LICENSE). */
/* The game's requests answered here, before or instead of a forward (net_answers.h): without a profile, about
   another player, the livery note, a held profile sync, a call in its NOT_SERVED backoff; and the ticket guard on a
   forwarded answer. */
#include "net_answers.h"
#include "../forzamp.h"
#include "../../core/logging.h"
#include "../../core/support.h"
#include "net_buffer.h"

/* Whether the request goes to the game's Forza services (gameservices.FH2.forzamotorsport.net
   and the like). */
static int net_is_forza_service(const wchar_t *url) {
    static const wchar_t host[] = FI_WIRE_SERVICES_HOST;
    for (const wchar_t *s = url; s[0] && s[1] && s[2]; ++s) {
        if (s[0] == L':' && s[1] == L'/' && s[2] == L'/') {
            url = s + 3;
            break;
        }
    }
    for (const wchar_t *p = url; *p && *p != L'/'; ++p) {
        size_t i = 0;
        while (host[i] && (p[i] | 32) == host[i]) {
            ++i;
        }
        if (!host[i]) {
            return 1;
        }
    }
    return 0;
}

/* No ForzaMP profile in this session (no launcher, or its session not live): the game's Forza services are answered here
   as the server would answer them (503, the game plays offline), and nothing goes to the
   server. Only the hook's own routes (create a profile, sign in, the server's info) reach it. */
int net_answer_without_profile(NetRequest *request) {
    static volatile LONG logged;
    static const char body[] = FI_WIRE_NO_ACCOUNT_BODY;
    if (!net_is_forza_service(buffer_wide(&request->url)) || azimuth_account_token_wait()) {
        return 0;
    }
    request->status = 503;
    buffer_free(&request->status_text);
    buffer_free(&request->response_body);
    if (!buffer_append_wide(&request->status_text, L"Service Unavailable") ||
        !buffer_append(&request->response_body, body, sizeof(body) - 1)) {
        return 0;
    }
    if (!InterlockedExchange(&logged, 1)) {
        log_append("NETWORK: no ForzaMP profile: the game's online services stay off here (nothing is sent to "
                   "the server).\r\n");
    }
    return 1;
}

/* Foreign XUIDs in a launcher session (tier.c fi_tier_foreign_route): another player's reads go to
   the server, with or without a save line (OD-239 9); a write about them is answered here. The first
   is logged, without the XUIDs. */
int net_answer_foreign(NetRequest *request) {
    static volatile LONG logged;
    unsigned long long own = azimuth_account_xuid_value();
    if (!fi_launch_protocol() || !own ||
        fi_tier_foreign_route(buffer_wide(&request->method), buffer_wide(&request->url), own) == FI_ROUTE_PASS) {
        return 0;
    }
    request->status = 503;
    buffer_free(&request->status_text);
    buffer_free(&request->response_headers);
    buffer_free(&request->response_body);
    int ok = buffer_append_wide(&request->status_text, L"Service Unavailable") &&
             buffer_append_text(&request->response_body, "another player");
    net_log_once(&logged, "NETWORK: a write about another player answered here, unavailable "
                          "(not sent: only this profile writes to the server).\r\n");
    return ok;
}

/* The game's livery calls in a launcher session (livery_world.c, CR-S59): logged, never answered
   here; they go on to the server, which keeps every ticket's liveries. */
int net_answer_livery(NetRequest *request) {
    const FiGameOps *game = fi_game_ops();
    if (fi_launch_protocol() && game->livery_request) {
        game->livery_request(buffer_wide(&request->request_headers), request->request_body.data, request->request_body.size);
    }
    return 0;
}

/* A profile sync beyond what play earns (azimuth_progress.c): not sent, and answered as the
   server answers UpdateAll (200, bin/xtsw: status 0, code 0, no message, no results). */
int net_hold_progress(NetRequest *request) {
    static const unsigned char empty_reply[12] = {0};
    const FiGameOps *game = fi_game_ops();
    if (!game->profile_sync_held) {
        return 0; /* OD-206: the game's own UpdateAll layout and limits */
    }
    if (!game->profile_sync_held(buffer_wide(&request->request_headers), request->request_body.data,
                                 request->request_body.size)) {
        return 0;
    }
    request->status = 200;
    buffer_free(&request->status_text);
    buffer_free(&request->response_headers);
    buffer_free(&request->response_body);
    return buffer_append_wide(&request->status_text, L"OK") &&
           buffer_append_wide(&request->response_headers, L"Content-Type: bin/xtsw\r\n") &&
           buffer_append(&request->response_body, empty_reply, sizeof(empty_reply));
}

/* A call the server does not serve (404 GAME.NOT_SERVED) is often retried by the game at once and
   without end (Scoreboard.GetRival, 2026-10-30: about 18 a second until the game gave up). For
   NET_BACKOFF_MS after such an answer, the same call (X-ClassName + X-Method) gets that answer from
   here, after NET_BACKOFF_DELAY_MS, instead of going to the server again. Bounded: a few calls, a
   short body, the oldest entry replaced. Nothing else changes (only this exact answer is replayed). */
#define NET_BACKOFF_SLOTS 16
#define NET_BACKOFF_BODY 512
#define NET_BACKOFF_MS 30000u
#define NET_BACKOFF_DELAY_MS 1000u
typedef struct {
    unsigned key;
    ULONGLONG until;
    unsigned size;
    char body[NET_BACKOFF_BODY];
} NetBackoff;
static NetBackoff net_backoffs[NET_BACKOFF_SLOTS];
static SRWLOCK net_backoff_lock = SRWLOCK_INIT;

/* FNV-1a of one header's value (case kept), folded into `hash`; 0 when the header is absent. */
static unsigned net_header_hash(const wchar_t *headers, const wchar_t *name, unsigned hash) {
    size_t name_length = wide_length(name);
    for (const wchar_t *line = headers; line && *line;) {
        size_t length = 0;
        while (line[length] && line[length] != L'\n') ++length;
        if (length > name_length && line[name_length] == L':' && wide_starts_ignore_case(line, length, name)) {
            const wchar_t *value = line + name_length + 1;
            size_t value_length = length - name_length - 1;
            while (value_length && *value == L' ') ++value, --value_length;
            while (value_length && (value[value_length - 1] == L'\r' || value[value_length - 1] == L' ')) --value_length;
            for (size_t i = 0; i < value_length; ++i) hash = (hash ^ (unsigned)value[i]) * 16777619u;
            return hash ^ 0x5bd1e995u;
        }
        line += line[length] ? length + 1 : length;
    }
    return 0;
}

static unsigned net_call_key(NetRequest *request) {
    if (!net_is_forza_service(buffer_wide(&request->url))) return 0;
    const wchar_t *headers = buffer_wide(&request->request_headers);
    unsigned cls = net_header_hash(headers, FI_WIRE_CALL_CLASS_HEADER, 2166136261u);
    return cls ? net_header_hash(headers, FI_WIRE_CALL_METHOD_HEADER, cls) : 0;
}

static int net_body_has(const Buffer *body, const char *text) {
    size_t n = 0;
    while (text[n]) ++n;
    const char *data = (const char *)body->data;
    for (size_t i = 0; data && i + n <= body->size; ++i) {
        size_t k = 0;
        while (k < n && data[i + k] == text[k]) ++k;
        if (k == n) return 1;
    }
    return 0;
}

/* After a forwarded answer: a NOT_SERVED one starts (or renews) its call's backoff. */
void net_backoff_note(NetRequest *request) {
    unsigned key;
    if (request->status != 404 || request->response_body.size > NET_BACKOFF_BODY ||
        !net_body_has(&request->response_body, "\"" FI_WIRE_NOT_SERVED "\"") || !(key = net_call_key(request))) {
        return;
    }
    ULONGLONG now = GetTickCount64();
    int fresh = 1;
    AcquireSRWLockExclusive(&net_backoff_lock);
    NetBackoff *slot = &net_backoffs[0];
    for (unsigned i = 0; i < NET_BACKOFF_SLOTS; ++i) {
        if (net_backoffs[i].key == key) { slot = &net_backoffs[i]; fresh = net_backoffs[i].until <= now; break; }
        if (net_backoffs[i].until < slot->until) slot = &net_backoffs[i];
    }
    slot->key = key;
    slot->until = now + NET_BACKOFF_MS;
    slot->size = (unsigned)request->response_body.size;
    memory_copy(slot->body, request->response_body.data, slot->size);
    ReleaseSRWLockExclusive(&net_backoff_lock);
    if (fresh) log_append("NETWORK: a call the server does not serve: its repeats are answered here for 30 s, "
                          "one a second at most (not sent).\r\n");
}

/* Before forwarding: a call in its backoff gets the server's last answer, after a pause. */
int net_answer_backoff(NetRequest *request) {
    unsigned key = net_call_key(request);
    if (!key) return 0;
    char body[NET_BACKOFF_BODY];
    unsigned size = 0;
    int hit = 0;
    ULONGLONG now = GetTickCount64();
    AcquireSRWLockShared(&net_backoff_lock);
    for (unsigned i = 0; i < NET_BACKOFF_SLOTS; ++i) {
        if (net_backoffs[i].key == key && net_backoffs[i].until > now) {
            size = net_backoffs[i].size;
            memory_copy(body, net_backoffs[i].body, size);
            hit = 1;
            break;
        }
    }
    ReleaseSRWLockShared(&net_backoff_lock);
    if (!hit) return 0;
    for (unsigned waited = 0; waited < NET_BACKOFF_DELAY_MS && !request->aborted; waited += 100) Sleep(100);
    request->status = 404;
    buffer_free(&request->status_text);
    buffer_free(&request->response_headers);
    buffer_free(&request->response_body);
    return buffer_append_wide(&request->status_text, L"Not Found") &&
           buffer_append_wide(&request->response_headers, L"Content-Type: application/json\r\n") &&
           buffer_append(&request->response_body, body, size);
}

/* T34 (ticket_guard.c): a 200 "found" ticket status answer while the launcher holds no seat for
   that lobby says "searching" or "expired" instead (only the status; the rest is as answered). */
void net_ticket_guard(NetRequest *request) {
    size_t at;
    int hopper = fi_ticket_hopper(buffer_wide(&request->method), buffer_wide(&request->url));
    if (!hopper || request->status != 200 ||
        !fi_ticket_found(request->response_body.data, request->response_body.size, &at)) {
        return;
    }
    const char *status = fi_ticket_guard_check((unsigned)hopper - 1, buffer_wide(&request->url), request->response_body.data,
                                               request->response_body.size, &request->aborted);
    if (!status) return;
    Buffer out = {0};
    size_t size = 0;
    if (buffer_reserve(&out, request->response_body.size + 16)) {
        size = fi_ticket_rewrite(request->response_body.data, request->response_body.size, at, status, out.data,
                                 out.capacity);
    }
    if (!size) {
        buffer_free(&out);
        log_append("TICKET: the found answer could not be rewritten; passed through.\r\n");
        return;
    }
    out.size = size;
    buffer_free(&request->response_body);
    request->response_body = out;
    /* the body's length changed: Content-Length says the new size, and a Transfer-Encoding (WinHTTP
       already decoded the chunks) no longer applies */
    Buffer headers = {0};
    const wchar_t *text = buffer_wide(&request->response_headers);
    size_t length = request->response_headers.size / sizeof(wchar_t), line = 0;
    int ok = 1, had_length = 0;
    while (ok && text && line < length) {
        size_t end = line;
        while (end < length && text[end] != L'\n') ++end;
        if (end < length) ++end;
        if (wide_starts_ignore_case(text + line, end - line, L"content-length:")) {
            had_length = 1;
        } else if (!wide_starts_ignore_case(text + line, end - line, L"transfer-encoding:")) {
            ok = buffer_append(&headers, text + line, (end - line) * sizeof(wchar_t));
        }
        line = end;
    }
    if (ok && had_length) {
        wchar_t digits[24];
        unsigned n = 0;
        size_t value = size;
        do {
            digits[n++] = (wchar_t)(L'0' + value % 10);
            value /= 10;
        } while (value);
        ok = buffer_append_wide(&headers, L"Content-Length: ");
        while (ok && n) ok = buffer_append(&headers, &digits[--n], sizeof(wchar_t));
        ok = ok && buffer_append_wide(&headers, L"\r\n");
    }
    if (ok && text) {
        buffer_free(&request->response_headers);
        request->response_headers = headers;
    } else {
        buffer_free(&headers);
    }
}
