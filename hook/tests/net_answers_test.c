/* ForzaMP hook, GPL-3.0-or-later (see LICENSE).

   Host test for src/forzamp/net/net_answers.c (W10), built for Windows by tests/net_answers_test.py and run there
   or under wine. Synthetic requests only. Checked: the backoff's call key (X-ClassName then X-Method, header names
   in any case, values trimmed and case kept; 0 without either header or off the game's services); a NOT_SERVED 404
   starts a backoff that answers the same call with the server's last body (one line per fresh backoff, none for a
   renewal), and nothing else does (another status, another code, a body past 512 bytes); a 17th call replaces the
   slot that ends first; the ticket guard's rewrite of a found answer gives a Content-Length that says the new size,
   drops Transfer-Encoding, keeps every other header in order, and leaves an answer it does not rewrite as it was. */
#include <windows.h>
#include <stdio.h>
#include <string.h>
#include <wchar.h>

#include "../src/forzamp/net/net_buffer.c"
#include "../src/forzamp/net/net_answers.c"

static char test_log[8192];
static unsigned test_lines;
void log_append(const char *message) {
    ++test_lines;
    strncat(test_log, message, sizeof(test_log) - strlen(test_log) - 1);
}
void memory_copy(void *destination, const void *source, size_t size) { memcpy(destination, source, size); }
size_t text_length(const char *text) { return strlen(text); }
const wchar_t *azimuth_account_token_wait(void) { return L"synthetic"; }
unsigned long long azimuth_account_xuid_value(void) { return 0; }
int fi_launch_protocol(void) { return 0; }
int fi_tier_foreign_route(const wchar_t *method, const wchar_t *url, unsigned long long own) {
    (void)method; (void)url; (void)own;
    return FI_ROUTE_PASS;
}
static FiGameOps test_ops;
const FiGameOps *fi_game_ops(void) { return &test_ops; }

/* the ticket guard's collaborators (ticket_guard.c), reduced to what net_ticket_guard does with them */
static const char *test_status = "searching";
int fi_ticket_hopper(const wchar_t *method, const wchar_t *url) {
    (void)method;
    return wcsstr(url, L"/tickets/") ? 1 : 0;
}
int fi_ticket_found(const unsigned char *body, size_t size, size_t *value_at) {
    const char *at = body ? strstr((const char *)body, "\"found\"") : 0;
    if (!at || (size_t)(at - (const char *)body) + 7 > size) return 0;
    *value_at = (size_t)(at - (const char *)body);
    return 1;
}
const char *fi_ticket_guard_check(unsigned kind, const wchar_t *url, const unsigned char *body, size_t size,
                                  volatile LONG *aborted) {
    (void)kind; (void)url; (void)body; (void)size; (void)aborted;
    return test_status;
}
size_t fi_ticket_rewrite(const unsigned char *body, size_t size, size_t value_at, const char *status, unsigned char *out,
                         size_t capacity) {
    size_t length = strlen(status);
    if (value_at + 7 > size || size - 7 + length + 2 > capacity) return 0;
    size_t n = 0;
    memcpy(out, body, value_at);
    n = value_at;
    out[n++] = '"';
    memcpy(out + n, status, length);
    n += length;
    out[n++] = '"';
    memcpy(out + n, body + value_at + 7, size - value_at - 7);
    return n + size - value_at - 7;
}

static int failures;
static void check(int ok, const char *what) {
    printf("  %-82s %s\n", what, ok ? "ok" : "FAIL");
    failures += !ok;
}

#define SERVICE L"https://gameservices.fh2.forzamotorsport.net/Scoreboard.svc/GetRival"

static NetRequest *request_new(const wchar_t *url, const wchar_t *headers) {
    NetRequest *request = net_alloc(sizeof(*request));
    buffer_append_wide(&request->method, L"POST");
    buffer_append_wide(&request->url, url);
    buffer_append_wide(&request->request_headers, headers);
    request->aborted = 1; /* the backoff's pause ends at once */
    return request;
}
static void request_free(NetRequest *request) {
    buffer_free(&request->method);
    buffer_free(&request->url);
    buffer_free(&request->request_headers);
    buffer_free(&request->request_body);
    buffer_free(&request->status_text);
    buffer_free(&request->response_headers);
    buffer_free(&request->response_body);
    net_free(request);
}
static unsigned key_of(const wchar_t *url, const wchar_t *headers) {
    NetRequest *request = request_new(url, headers);
    unsigned key = net_call_key(request);
    request_free(request);
    return key;
}
/* The server's answer to `request`, then the backoff's note of it. */
static void answered(NetRequest *request, DWORD status, const char *body) {
    request->status = status;
    buffer_free(&request->response_body);
    buffer_append_text(&request->response_body, body);
    net_backoff_note(request);
}
static wchar_t call_headers[96];
static const wchar_t *call(unsigned n) {
    static const wchar_t head[] = L"X-ClassName: Scoreboard\r\nX-Method: Call";
    size_t at = wcslen(head);
    wmemcpy(call_headers, head, at);
    call_headers[at++] = (wchar_t)(L'0' + n / 100 % 10);
    call_headers[at++] = (wchar_t)(L'0' + n / 10 % 10);
    call_headers[at++] = (wchar_t)(L'0' + n % 10);
    wmemcpy(call_headers + at, L"\r\n", 3);
    return call_headers;
}

static const char not_served[] = "{\"code\":\"GAME.NOT_SERVED\",\"message\":\"not served\"}";

static void test_keys(void) {
    unsigned key = key_of(SERVICE, L"X-ClassName: Scoreboard\r\nX-Method: GetRival\r\n");
    check(key != 0, "a call key from X-ClassName and X-Method");
    check(key_of(SERVICE, L"x-classname:   Scoreboard \r\nX-METHOD: GetRival  \r\n") == key,
          "header names in any case, values trimmed: the same key");
    check(key_of(SERVICE, L"Accept: */*\r\nX-Method: GetRival\r\nX-ClassName: Scoreboard\r\n") == key,
          "header order and other headers do not change the key");
    check(key_of(SERVICE, L"X-ClassName: Scoreboard\r\nX-Method: getrival\r\n") != key, "a value's case is kept");
    check(key_of(SERVICE, L"X-ClassName: Scoreboard\r\nX-Method: GetFriends\r\n") != key, "another method, another key");
    check(key_of(SERVICE, L"X-ClassName: Leaderboard\r\nX-Method: GetRival\r\n") != key, "another class, another key");
    check(!key_of(SERVICE, L"X-ClassName: Scoreboard\r\n"), "no X-Method: no key");
    check(!key_of(SERVICE, L"X-Method: GetRival\r\n"), "no X-ClassName: no key");
    check(!key_of(L"https://sessiondirectory.xboxlive.com/x", L"X-ClassName: Scoreboard\r\nX-Method: GetRival\r\n"),
          "off the game's services: no key");
}

static void test_backoff(void) {
    NetRequest *request = request_new(SERVICE, call(1));
    check(!net_answer_backoff(request), "no backoff before an answer");
    answered(request, 404, "{\"code\":\"GAME.OTHER\"}");
    answered(request, 200, not_served);
    check(!net_answer_backoff(request), "a 404 of another code or a 200 starts none");
    char big[600];
    memset(big, ' ', sizeof(big) - 1);
    big[sizeof(big) - 1] = 0;
    memcpy(big, not_served, sizeof(not_served) - 1);
    answered(request, 404, big);
    check(!net_answer_backoff(request), "a NOT_SERVED body past 512 bytes starts none");
    test_lines = 0;
    answered(request, 404, not_served);
    check(test_lines == 1 && strstr(test_log, "a call the server does not serve"), "a NOT_SERVED 404: one line");
    answered(request, 404, not_served);
    check(test_lines == 1, "its renewal: no second line");
    request_free(request);

    request = request_new(SERVICE, call(1));
    int hit = net_answer_backoff(request);
    check(hit && request->status == 404 && request->response_body.size == sizeof(not_served) - 1 &&
              !memcmp(request->response_body.data, not_served, sizeof(not_served) - 1),
          "the same call is answered with the server's last body");
    check(!wcscmp(buffer_wide(&request->status_text), L"Not Found") &&
              !wcscmp(buffer_wide(&request->response_headers), L"Content-Type: application/json\r\n"),
          "as 404 Not Found, application/json");
    request_free(request);
    request = request_new(SERVICE, call(2));
    check(!net_answer_backoff(request), "another call is not answered");
    request_free(request);
}

static void test_slots(void) {
    memset(net_backoffs, 0, sizeof(net_backoffs));
    for (unsigned n = 100; n < 100 + NET_BACKOFF_SLOTS; ++n) {
        NetRequest *request = request_new(SERVICE, call(n));
        answered(request, 404, not_served);
        request_free(request);
    }
    int all = 1;
    for (unsigned n = 100; n < 100 + NET_BACKOFF_SLOTS; ++n) all &= key_of(SERVICE, call(n)) != 0;
    unsigned seen = 0;
    for (unsigned i = 0; i < NET_BACKOFF_SLOTS; ++i) seen += net_backoffs[i].key != 0;
    check(all && seen == NET_BACKOFF_SLOTS, "16 calls fill the 16 slots");
    unsigned oldest = 5, old_key = net_backoffs[oldest].key;
    net_backoffs[oldest].until -= 1000; /* this one ends first */
    NetRequest *request = request_new(SERVICE, call(200));
    test_lines = 0;
    answered(request, 404, not_served);
    unsigned new_key = net_call_key(request);
    request_free(request);
    int kept = 1;
    for (unsigned i = 0; i < NET_BACKOFF_SLOTS; ++i) kept &= i == oldest || net_backoffs[i].key != new_key;
    check(net_backoffs[oldest].key == new_key && kept && test_lines == 1, "a 17th call takes the slot that ends first");
    request = request_new(SERVICE, call(200));
    check(net_answer_backoff(request), "and is answered from it");
    request_free(request);
    int gone = 1;
    for (unsigned i = 0; i < NET_BACKOFF_SLOTS; ++i) gone &= net_backoffs[i].key != old_key;
    check(gone, "the replaced call has no slot left");
    net_backoffs[2].until = 1; /* ended long ago */
    request = request_new(SERVICE, call(102));
    unsigned key = net_call_key(request);
    check(net_backoffs[2].key == key && !net_answer_backoff(request), "an ended backoff answers nothing");
    test_lines = 0;
    answered(request, 404, not_served);
    check(test_lines == 1 && net_backoffs[2].key == key && net_backoffs[2].until > 1,
          "a NOT_SERVED after it ended starts it again (a line again, the same slot)");
    request_free(request);
}

#define TICKET L"https://momatch.xboxlive.com/serviceconfigs/x/hoppers/CarMeet_qos/tickets/7f3a"
static const char found_body[] = "{\"ticketStatus\":\"found\",\"waitTime\":0}";

static NetRequest *ticket_answer(const wchar_t *headers) {
    NetRequest *request = request_new(TICKET, L"");
    request->status = 200;
    buffer_append_text(&request->response_body, found_body);
    buffer_append_wide(&request->response_headers, headers);
    return request;
}

static void test_ticket_guard(void) {
    NetRequest *request = ticket_answer(L"Content-Type: application/json\r\ncontent-length: 37\r\n"
                                        L"Transfer-Encoding: chunked\r\nX-Other: 1\r\n");
    net_ticket_guard(request);
    static const char rewritten[] = "{\"ticketStatus\":\"searching\",\"waitTime\":0}";
    check(request->response_body.size == sizeof(rewritten) - 1 &&
              !memcmp(request->response_body.data, rewritten, sizeof(rewritten) - 1),
          "a found answer without the seat says searching");
    check(!wcscmp(buffer_wide(&request->response_headers),
                  L"Content-Type: application/json\r\nX-Other: 1\r\nContent-Length: 41\r\n"),
          "Content-Length is the new size, Transfer-Encoding dropped, the rest kept in order");
    request_free(request);

    request = ticket_answer(L"Content-Type: application/json\r\nTransfer-Encoding: chunked\r\n");
    net_ticket_guard(request);
    check(!wcscmp(buffer_wide(&request->response_headers), L"Content-Type: application/json\r\n"),
          "without a Content-Length none is added (Transfer-Encoding still dropped)");
    request_free(request);

    test_status = "expired";
    request = ticket_answer(L"Content-Length: 37");
    net_ticket_guard(request);
    check(!wcscmp(buffer_wide(&request->response_headers), L"Content-Length: 39\r\n"),
          "a last header without a line break is replaced too");
    request_free(request);

    test_status = 0;
    request = ticket_answer(L"Content-Length: 37\r\n");
    net_ticket_guard(request);
    check(request->response_body.size == sizeof(found_body) - 1 &&
              !wcscmp(buffer_wide(&request->response_headers), L"Content-Length: 37\r\n"),
          "with the seat (no status to answer) the answer is as it was");
    request_free(request);

    test_status = "searching";
    request = ticket_answer(L"Content-Length: 37\r\n");
    request->status = 404;
    net_ticket_guard(request);
    check(request->response_body.size == sizeof(found_body) - 1, "a status other than 200 is not touched");
    request_free(request);
}

int main(void) {
    test_keys();
    test_backoff();
    test_slots();
    test_ticket_guard();
    printf(failures ? "net_answers_test: %d FAILED\n" : "net_answers_test: ok\n", failures);
    return failures != 0;
}
