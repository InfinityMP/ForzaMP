/* ForzaMP hook, GPL-3.0-or-later (see LICENSE).

   Host test for src/forzamp/ticket_guard.c (T34, OD-182), built for Windows by
   tests/ticket_guard_test.py and run there or under wine. The launcher's seat (fi_launch_seat) and
   its ask (fi_launch_seat_ask) are this test's. Checked: only a GET of a FreeRoam_qos, CarMeet_qos or
   RoadTrip_qos ticket is a ticket answer (never its POST, another hopper, a look-alike host or a
   sub-path); only the top-level ticketStatus "found" counts (any case, never a nested one, never
   past the body: it ends at a guard page); a found ticket without a seat asks the launcher again and
   answers "searching" with every other byte as it was, then "expired" after FI_TICKET_ASKS asks (a new
   search starts them again) or at once with online closed; seated after the ask, "searching" once and
   the next found untouched; after a CancelMatchmaking "canceled" without asking; a seat passes the
   answer untouched and asks nothing, with one pass line per ticket id and its reason (seat held, no
   launcher session, never asked), the first 32 then powers of two; no live launcher
   session passes it untouched; free roam's seated answer is untouched; the rewrite never overflows;
   a PUT of members.me null on the passed target within 30 s and before an association is one loud
   line, never for another session, a GET, after an association, or twice. */
#include <windows.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "../src/forzamp/ticket_guard.c"

static char test_log[1 << 15];
void log_append(const char *message) { strncat(test_log, message, sizeof(test_log) - strlen(test_log) - 1); }

static int seats[3] = {-1, -1, -1}, ask_result = 1, asks_made, test_live = 1;
int fi_launch_protocol(void) { return test_live; }
int fi_launch_live(void) { return test_live; }
int fi_launch_seat(unsigned kind) { return kind < 3 ? seats[kind] : -1; }
int fi_launch_seat_ask(unsigned kind, volatile LONG *aborted) {
    (void)aborted;
    ++asks_made;
    if (kind < 3) seats[kind] = ask_result == 0;
    return ask_result;
}

static int failures;
static void check(int ok, const char *what) {
    printf("  %-78s %s\n", what, ok ? "ok" : "FAIL");
    failures += !ok;
}

static unsigned char *guard_page;
static size_t page_size;
static const unsigned char *at_guard(const char *body, size_t size) {
    memcpy(guard_page + page_size - size, body, size);
    return guard_page + page_size - size;
}

#define CARMEET L"https://momatch.xboxlive.com/serviceconfigs/00000000-0000-0000-0000-000000000001/hoppers/CarMeet_qos/tickets/7f3a"
#define FREEROAM L"https://momatch.xboxlive.com/serviceconfigs/x/hoppers/FreeRoam_qos/tickets/abc"
#define TARGET_URL L"https://sessiondirectory.xboxlive.com/serviceconfigs/x/sessionTemplates/defaultTemplate/sessions/fh2inf-meet-0011aa"

static const char found_body[] =
    "{\"ticketStatus\":\"found\",\"waitTime\":0,\"preserveSession\":\"never\","
    "\"ticketSessionRef\":{\"scid\":\"x\",\"templateName\":\"CarMeet_qos\",\"name\":\"qos-1\"},"
    "\"targetSessionRef\":{\"scid\":\"x\",\"templateName\":\"defaultTemplate\",\"name\":\"fh2inf-meet-0011aa\"},"
    "\"ticketAttributes\":{\"a\":1}}";

/* the guard as net.c runs it: the status to answer and, when changed, the new body in `out` */
static unsigned char out[4096];
static size_t out_size;
static const wchar_t *test_url = CARMEET;
static const char *guard(unsigned kind, const char *body) {
    size_t size = strlen(body), at = 0;
    const unsigned char *b = at_guard(body, size);
    out_size = 0;
    if (!fi_ticket_found(b, size, &at)) return "not found";
    const char *status = fi_ticket_guard_check(kind, test_url, b, size, 0);
    if (status) out_size = fi_ticket_rewrite(b, size, at, status, out, sizeof(out));
    return status;
}

static void reset(void) {
    seats[0] = seats[1] = seats[2] = -1;
    ask_result = 1;
    asks_made = 0;
    test_log[0] = 0;
    for (unsigned k = 0; k < 3; ++k) fi_ticket_guard_search(k); /* a new search, as the hopper's POST */
    tg_target[0] = 0;
    tg_associated = tg_left_logged = 0;
    memset(tg_ids, 0, sizeof(tg_ids));
    tg_id_next = 0;
    tg_passes = 0;
    test_live = 1;
    test_url = CARMEET;
}

static void put(const wchar_t *url, const char *body) {
    fi_ticket_guard_request(L"PUT", url, at_guard(body, strlen(body)), strlen(body));
}

static unsigned count(const char *needle) {
    unsigned n = 0;
    for (const char *at = test_log; (at = strstr(at, needle)) != 0; at += strlen(needle)) ++n;
    return n;
}

int main(void) {
    SYSTEM_INFO info;
    GetSystemInfo(&info);
    page_size = info.dwPageSize;
    guard_page = VirtualAlloc(0, page_size * 2, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE);
    DWORD old;
    VirtualProtect(guard_page + page_size, page_size, PAGE_NOACCESS, &old);

    printf("ticket answers\n");
    check(fi_ticket_hopper(L"GET", CARMEET) == 2, "a CarMeet_qos ticket GET is a car meet ticket");
    check(fi_ticket_hopper(L"GET", FREEROAM) == 1, "a FreeRoam_qos ticket GET is a free roam ticket");
    check(fi_ticket_hopper(L"get", L"HTTPS://MOMATCH.xboxlive.com:443/s/x/HOPPERS/roadtrip_QOS/tickets/z?x=1") == 3,
          "a RoadTrip_qos ticket GET, any case, port and query");
    check(!fi_ticket_hopper(L"POST", CARMEET), "never the ticket's POST");
    check(!fi_ticket_hopper(L"GET", L"https://momatch.xboxlive.com/s/x/hoppers/CarMeet_qos"), "never the hopper itself");
    check(!fi_ticket_hopper(L"GET", L"https://momatch.xboxlive.com/s/x/hoppers/CarMeet_qos/tickets/"), "never an empty id");
    check(!fi_ticket_hopper(L"GET", L"https://momatch.xboxlive.com/s/x/hoppers/CarMeet_qos/tickets/a/b"), "never a sub-path");
    check(!fi_ticket_hopper(L"GET", L"https://momatch.xboxlive.com/s/x/hoppers/Race_qos/tickets/a"), "never another hopper");
    check(!fi_ticket_hopper(L"GET", L"https://sessiondirectory.xboxlive.com/s/x/hoppers/CarMeet_qos/tickets/a"),
          "never another host");
    check(!fi_ticket_hopper(L"GET", L"https://evil.test@momatch.x/s/hoppers/CarMeet_qos/tickets/a"), "never user info");
    check(!fi_ticket_hopper(0, CARMEET) && !fi_ticket_hopper(L"GET", 0), "no method or URL");

    printf("found\n");
    size_t at = 0;
    const char *b = found_body;
    check(fi_ticket_found(at_guard(b, strlen(b)), strlen(b), &at) && at == 16, "a top-level found, its value at 16");
    static const char *const not_found[] = {
        "{\"ticketStatus\":\"searching\"}",
        "{\"ticketStatus\":\"expired\",\"x\":\"found\"}",
        "{\"other\":{\"ticketStatus\":\"found\"}}",
        "{\"ticketStatus\":\"foundx\"}",
        "{\"ticketStatus\":\"fou",
        "[\"ticketStatus\",\"found\"]",
        "{\"ticketStatus\":found}",
        "",
    };
    int none = 1;
    for (unsigned i = 0; i < sizeof(not_found) / sizeof(not_found[0]); ++i) {
        size_t n = strlen(not_found[i]);
        none &= !fi_ticket_found(n ? at_guard(not_found[i], n) : 0, n, &at);
    }
    check(none, "never searching, a nested or partial found, an array or a cut body");
    const char *spaced = "\xef\xbb\xbf { \"a\" : [1,{\"b\":\"}\"}] ,\r\n \"ticketStatus\" : \"FOUND\" }";
    check(fi_ticket_found(at_guard(spaced, strlen(spaced)), strlen(spaced), &at), "a byte order mark, spaces, any case");
    char deep[400];
    size_t d = 0;
    d += (size_t)sprintf(deep, "{\"x\":");
    for (int i = 0; i < 80; ++i) deep[d++] = '[';
    d += (size_t)sprintf(deep + d, "],\"ticketStatus\":\"found\"}");
    check(!fi_ticket_found(at_guard(deep, d), d, &at), "a value nested deeper than 64 levels: no answer");
    char name[64];
    check(fi_ticket_target(at_guard(b, strlen(b)), strlen(b), name, sizeof(name)) == 18 &&
              !strcmp(name, "fh2inf-meet-0011aa"),
          "the target's name");
    const char *odd = "{\"targetSessionRef\":{\"name\":\"a/b\"}}";
    check(!fi_ticket_target(at_guard(odd, strlen(odd)), strlen(odd), name, sizeof(name)) && !name[0], "never an odd name");

    printf("the guard\n");
    reset();
    seats[1] = 0;
    const char *status = guard(1, found_body);
    char want[1024];
    snprintf(want, sizeof(want), "%.*s\"searching\"%s", 16, found_body, found_body + 23);
    check(status && !strcmp(status, "searching") && asks_made == 1, "found, no seat: the launcher asked, \"searching\"");
    check(out_size == strlen(want) && !memcmp(out, want, out_size), "only the status changed");
    check(count("TICKET: a car meet ticket was found but the launcher has no seat (ask 1 of 3, result 1) (the server said \"found\"): answered \"searching\"") == 1,
          "one line for the changed answer");
    status = guard(1, found_body);
    status = guard(1, found_body);
    check(status && !strcmp(status, "searching") && asks_made == 3, "asks 2 and 3: \"searching\"");
    status = guard(1, found_body);
    snprintf(want, sizeof(want), "%.*s\"expired\"%s", 16, found_body, found_body + 23);
    check(status && !strcmp(status, "expired") && asks_made == 3 && out_size == strlen(want) && !memcmp(out, want, out_size),
          "after 3 asks: \"expired\", no fourth ask");
    check(count("answered \"expired\" (the game ends this search)") == 1, "its line");

    reset();
    seats[1] = 1;
    status = guard(1, found_body);
    check(!status && !asks_made && count("TICKET: car meet ticket 7f3a found -> passed (seat held).") == 1 &&
              count("TICKET:") == 1,
          "found with a seat: untouched, nothing asked, one pass line");
    guard(1, found_body);
    check(count("TICKET:") == 1, "the same ticket polled again: no second line");
    test_url = L"https://momatch.xboxlive.com/s/x/hoppers/CarMeet_qos/tickets/ABCDEFGHIJKL%20x";
    guard(1, found_body);
    check(count("TICKET: car meet ticket ABCDEFGH found -> passed (seat held).") == 1, "another ticket: its line, id cut to 8");
    test_url = L"https://momatch.xboxlive.com/s/x/hoppers/CarMeet_qos/tickets/a%b";
    guard(1, found_body);
    check(count("TICKET: car meet ticket a?b found -> passed") == 1, "only plain characters of the id");
    reset();
    seats[1] = 1;
    char url[128];
    wchar_t wide[128];
    for (unsigned i = 0; i < 70; ++i) {
        snprintf(url, sizeof(url), "https://momatch.xboxlive.com/s/x/hoppers/CarMeet_qos/tickets/t%u", i);
        MultiByteToWideChar(CP_UTF8, 0, url, -1, wide, 128);
        test_url = wide;
        guard(1, found_body);
    }
    check(count("found -> passed") == 33 && count("; 64 tickets passed.") == 1 && count("; 33 tickets") == 0,
          "70 tickets: the first 32 lines, then 64 (powers of two)");
    fi_ticket_guard_search(1);
    seats[1] = 0;
    asks_made = 0;
    status = guard(1, found_body);
    check(status && !strcmp(status, "searching") && asks_made == 1, "a new search (the POST) starts the asks again");
    reset();
    seats[1] = 0;
    ask_result = 0;
    status = guard(1, found_body);
    check(status && !strcmp(status, "searching") && asks_made == 1 &&
              count("seated after asking again (ask 1 of 3, result 0) (the server said \"found\"): answered \"searching\" once") == 1,
          "seated after the ask: \"searching\" once (the target predates the seat)");
    status = guard(1, found_body);
    check(!status && asks_made == 1, "the next found (the seat's world): untouched, nothing asked");
    check(!tg_asks[1], "a passed answer starts the asks again");
    reset();
    seats[1] = 0;
    ask_result = 2;
    status = guard(1, found_body);
    check(status && !strcmp(status, "expired") && asks_made == 1 && count("online is closed") == 1,
          "online closed (result 2): \"expired\" at once");
    reset();
    seats[1] = FI_SEAT_CANCELLED;
    status = guard(1, found_body);
    snprintf(want, sizeof(want), "%.*s\"canceled\"%s", 16, found_body, found_body + 23);
    check(status && !strcmp(status, "canceled") && !asks_made && out_size == strlen(want) && !memcmp(out, want, out_size),
          "after a CancelMatchmaking: \"canceled\", no FreeRoamNeed");
    status = guard(1, found_body);
    check(status && !strcmp(status, "canceled") && !asks_made, "still \"canceled\" until the next search's handshake");
    seats[1] = 1; /* the next POST's handshake answered ready */
    check(!guard(1, found_body) && !asks_made, "then a seated found: untouched");
    reset();
    status = guard(1, found_body);
    check(!status && !asks_made && count("TICKET: car meet ticket 7f3a found -> passed (this kind never asked, or its ask unanswered).") == 1,
          "never asked in a live session: untouched, its reason");
    reset();
    test_live = 0;
    status = guard(1, found_body);
    check(!status && !asks_made && count("TICKET: car meet ticket 7f3a found -> passed (no launcher session).") == 1,
          "no launcher session: untouched, its reason");
    reset();
    seats[0] = 1;
    status = guard(0, found_body);
    check(!status && !asks_made, "free roam's seated answer: untouched");
    check(!fi_ticket_guard_check(3, CARMEET, (const unsigned char *)found_body, strlen(found_body), 0), "an unknown kind: untouched");
    size_t fit = fi_ticket_rewrite(at_guard(b, strlen(b)), strlen(b), 16, "searching", out, strlen(b) + 3);
    check(!fit, "a rewrite that does not fit is refused");

    printf("the target left\n");
    reset();
    seats[1] = 1;
    guard(1, found_body);
    test_log[0] = 0;
    put(L"https://sessiondirectory.xboxlive.com/serviceconfigs/x/sessionTemplates/CarMeet_qos/sessions/qos-1",
        "{\"members\":{\"me\":null}}");
    check(!test_log[0], "leaving its own ticket session: no line");
    fi_ticket_guard_request(L"GET", TARGET_URL, 0, 0);
    put(TARGET_URL, "{\"members\":{\"me\":{\"constants\":{}}}}");
    check(!test_log[0], "a GET or a join of the target: no line");
    put(TARGET_URL, "{\"members\":{\"me\":null}}");
    check(count("TICKET: WARNING: the game left its matched target fh2inf-m ") == 1, "a leave of the target: one loud line");
    check(!strstr(test_log, "0011aa"), "the name cut to 8 characters");
    put(TARGET_URL, "{\"members\":{\"me\":null}}");
    check(count("TICKET: WARNING") == 1, "once per found answer");
    reset();
    seats[1] = 1;
    guard(1, found_body);
    test_log[0] = 0;
    fi_ticket_guard_associated();
    put(TARGET_URL, "{\"members\":{\"me\":null}}");
    check(!test_log[0], "after an association: no line");
    reset();
    seats[1] = 1;
    guard(1, found_body);
    test_log[0] = 0;
    tg_found_at -= 31000;
    put(TARGET_URL, "{\"members\":{\"me\":null}}");
    check(!test_log[0], "more than 30 s later: no line");
    reset();
    seats[1] = 1;
    guard(1, found_body);
    test_log[0] = 0;
    put(TARGET_URL L"x", "{\"members\":{\"me\":null}}");
    check(!test_log[0], "another session (a longer name): no line");

    printf(failures ? "FAILED: %d\n" : "all passed\n", failures);
    return failures != 0;
}
