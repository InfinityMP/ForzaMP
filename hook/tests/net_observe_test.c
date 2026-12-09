/* ForzaMP hook, GPL-3.0-or-later (see LICENSE).

   Host test for src/forzamp/net/net_observe.c, built for Windows by tests/net_observe_test.py and run
   there or under wine. Checked: the host family comes from the URL's host only (momatch.* and
   sessiondirectory.*, any case, past user info, before the port; never a look-alike host or the
   path); each field from synthetic ticket and session documents; names cut to 8, values to 40 and
   to [A-Za-z0-9_.-]; no XUID, gamertag, token or other body text in a line; non-JSON, cut, deep,
   escaped and huge bodies stay bounded and never read past the body (it ends at a guard page);
   each family's 64 GET and 64 non-GET open and answer lines, then counts at powers of two; the error
   lines; repeats (T29): 100 identical polls collapse into counts and a later PUT join still has its
   open and answer lines, a changed answer is a line again, interleaved URLs are tracked apart, the
   table is 16 fixed slots of hashes, the counts saturate. */
#include <windows.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "../src/forzamp/net/net_observe.c"

static char test_log[1 << 16];
static unsigned test_lines;
void log_append(const char *message) {
    ++test_lines;
    strncat(test_log, message, sizeof(test_log) - strlen(test_log) - 1);
}

static int failures;
static void check(int ok, const char *what) {
    printf("  %-74s %s\n", what, ok ? "ok" : "FAIL");
    failures += !ok;
}

static unsigned char *guard_page; /* a page whose next page faults */
static size_t page_size;

/* `body` copied so it ends exactly at a no-access page: a read past it faults the test. */
static const unsigned char *at_guard(const char *body, size_t size) {
    if (size > page_size) return 0;
    memcpy(guard_page + page_size - size, body, size);
    return guard_page + page_size - size;
}

static char line[512];
static const char *answer(const char *body, size_t size) {
    const unsigned char *at = at_guard(body, size);
    fi_netobs_answer_text(line, sizeof(line), 7, 200, at, size);
    return line;
}
static const char *answer_text(const char *body) { return answer(body, strlen(body)); }

static int family(const wchar_t *url) { return fi_netobs_family(url, wcslen(url)); }

static void reset(void) {
    memset((void *)no_opens, 0, sizeof(no_opens));
    memset((void *)no_answers, 0, sizeof(no_answers));
    memset((void *)no_sessions, 0, sizeof(no_sessions));
    memset(no_slots, 0, sizeof(no_slots));
    no_tick = 0;
    test_log[0] = 0;
    test_lines = 0;
}

static wchar_t url_buffer[160];
static size_t url_length;
static const wchar_t *url_of(const wchar_t *prefix, long n) {
    swprintf(url_buffer, 160, L"%ls%ld", prefix, n);
    url_length = wcslen(url_buffer);
    return url_buffer;
}
static void get_answer(int family, long id, long n, const char *body) {
    url_of(L"https://host.x/n/", n);
    fi_netobs_answer(family, id, L"GET", 3, url_buffer, url_length, 1, 200, S_OK, (const unsigned char *)body,
                     body ? strlen(body) : 0);
}
static int get_open(int family, long id, long n) {
    url_of(L"https://host.x/n/", n);
    return fi_netobs_open(family, id, L"GET", 3, url_buffer, url_length);
}
static unsigned count_of(const char *text, const char *needle) {
    unsigned n = 0;
    for (const char *at = strstr(text, needle); at; at = strstr(at + 1, needle)) ++n;
    return n;
}

static int has_none_of(const char *text, const char *const *words) {
    for (; *words; ++words) {
        if (strstr(text, *words)) return 0;
    }
    return 1;
}

int main(void) {
    SYSTEM_INFO info;
    GetSystemInfo(&info);
    page_size = info.dwPageSize;
    guard_page = VirtualAlloc(0, page_size * 2, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE);
    DWORD old;
    VirtualProtect(guard_page + page_size, page_size, PAGE_NOACCESS, &old);

    printf("host family\n");
    check(family(L"https://momatch.xboxlive.com/serviceconfigs/x/hoppers/CarMeet_qos") == FI_NETOBS_MOMATCH,
          "momatch.xboxlive.com");
    check(family(L"https://sessiondirectory.xboxlive.com/serviceconfigs/x/sessiontemplates/t/sessions/s") ==
              FI_NETOBS_SESSIONDIRECTORY, "sessiondirectory.xboxlive.com");
    check(family(L"HTTPS://MoMatch.XboxLive.com/x") == FI_NETOBS_MOMATCH &&
              family(L"https://SESSIONDIRECTORY.xboxlive.com") == FI_NETOBS_SESSIONDIRECTORY, "any case, no path");
    check(family(L"https://momatch.xboxlive.com:443/x") == FI_NETOBS_MOMATCH &&
              family(L"https://user@sessiondirectory.x/") == FI_NETOBS_SESSIONDIRECTORY, "a port, user info");
    check(!family(L"https://evilmomatch.xboxlive.com/x") && !family(L"https://xsessiondirectory.xboxlive.com/x"),
          "a look-alike host: none");
    check(!family(L"https://gameserverds.xboxlive.com/momatch.xboxlive.com/x") &&
              !family(L"https://social.xboxlive.com/x?h=sessiondirectory.x") &&
              !family(L"https://social.xboxlive.com/x#momatch.x") &&
              !family(L"https://momatch.evil@social.xboxlive.com/x"),
          "only in the path, query, fragment or user info: none");
    check(!family(L"momatch.xboxlive.com/x") && !family(L"") && !fi_netobs_family(0, 5) &&
              !family(L"https://momatch.") && !family(L"https://momatch"), "no scheme, empty, bare prefix: none");
    {
        static const wchar_t cut[] = L"https://momatch.xboxlive.com";
        check(!fi_netobs_family(cut, 12) && fi_netobs_family(cut, 17) == FI_NETOBS_MOMATCH,
              "the given length is the URL's end");
    }

    printf("fields\n");
    static const char ticket[] =
        "{\"ticketStatus\":\"found\",\"waitTime\":12,\"ticketId\":\"9f1e2d3c-0000-4000-8000-123456789abc\","
        "\"targetSessionRef\":{\"scid\":\"788f0100-a4bc-46c3-b19b-d1001a96545b\",\"templateName\":\"CarMeet_qos\","
        "\"name\":\"ABCDEF0123456789ABCDEF0123456789\"},\"xuid\":\"2533274900000001\","
        "\"gamertag\":\"Synthetic Tester\",\"token\":\"XBL3.0 x=1;eyJhbGciOiJSUzI1NiJ9\"}";
    check(!strcmp(answer_text(ticket), "NETWORK: answer #7 200 ticketStatus=found target=CarMeet_qos/ABCDEF01"),
          "a ticket: ticketStatus and target, the name cut to 8");
    printf("    %s\n", line);
    static const char session[] =
        "{\"contractVersion\":107,\"correlationId\":\"c0ffee00-0000-4000-8000-000000000001\","
        "\"constants\":{\"system\":{\"maxMembersCount\":8,\"visibility\":\"open\"},\"custom\":{}},"
        "\"properties\":{\"system\":{\"status\":\"not-this-one\",\"joinRestriction\":\"none\"},\"custom\":{}},"
        "\"servers\":{\"matchmaking\":{\"properties\":{\"system\":{\"status\":\"found\","
        "\"targetSessionRef\":{\"scid\":\"788f0100-a4bc-46c3-b19b-d1001a96545b\","
        "\"templateName\":\"CarMeet_qos\",\"name\":\"0123abcd-ffff-4000-8000-0000feedbeef\"}}}},"
        "\"ignored\":{\"properties\":{\"system\":{\"status\":\"wrong\"}}}},"
        "\"members\":{\"0\":{\"constants\":{\"system\":{\"xuid\":\"2533274900000001\",\"initialize\":true}},"
        "\"gamertag\":\"Synthetic Tester\",\"properties\":{\"system\":{\"active\":true,"
        "\"secureDeviceAddress\":\"AQAAAAAAAAAAAAAAAAAAAAA=\"}}},"
        "\"1\":{\"constants\":{\"system\":{\"xuid\":\"2533274900000002\"}},\"gamertag\":\"Other Synthetic\"},"
        "\"2\":{\"constants\":{\"system\":{\"xuid\":\"2533274900000003\",\"nested\":[{\"members\":{\"9\":1}}]}}}},"
        "\"membersInfo\":{\"first\":0,\"next\":3,\"count\":3,\"accepted\":3}}";
    check(!strcmp(answer_text(session), "NETWORK: answer #7 200 mm=found mmtarget=CarMeet_qos/0123abcd members=3"),
          "a session: mm, mmtarget (cut to 8) and members (only the top object's keys)");
    printf("    %s\n", line);
    static const char *const secrets[] = {"2533274900000001", "2533274900000002", "253327", "Synthetic", "Tester",
                                          "XBL3", "eyJ", "AQAAAA", "secureDevice", "xuid", "gamertag", "9f1e2d3c",
                                          "788f0100", "c0ffee", "token", 0};
    check(has_none_of(answer_text(ticket), secrets) && has_none_of(answer_text(session), secrets),
          "no XUID, gamertag, token, address or other body text");
    check(!strcmp(answer_text("{\"members\":{}}"), "NETWORK: answer #7 200 members=0"), "an empty members object");
    check(!strcmp(answer_text("{\"members\":null,\"ticketStatus\":\"expired\"}"), "NETWORK: answer #7 200 ticketStatus=expired"),
          "members not an object: no count");
    check(!strcmp(answer_text("{\"targetSessionRef\":{\"templateName\":\"T\"}}"), "NETWORK: answer #7 200 target=T/"),
          "a target without a name");
    check(!strcmp(answer_text("{\"servers\":{\"matchmaking\":{\"properties\":{\"system\":{\"status\":\"searching\"}}}}}"),
                  "NETWORK: answer #7 200 mm=searching"), "a matchmaking status without a target");
    check(!strcmp(answer_text("{\"ticketStatus\":\"a b<c>\\\"d\\u00e9\\\\e\"}"), "NETWORK: answer #7 200 ticketStatus=a?b?c??d??e"),
          "unsafe characters and escapes become '?'");
    check(!strcmp(answer_text("{\"ticketStatus\":\"0123456789012345678901234567890123456789XYZ\"}"),
                  "NETWORK: answer #7 200 ticketStatus=0123456789012345678901234567890123456789"), "a value cut to 40");
    check(!strcmp(answer_text("{\"ticketStatus\":3,\"targetSessionRef\":{\"name\":true}}"),
                  "NETWORK: answer #7 200 ticketStatus=3 target=/true"), "scalar literals");
    check(!strcmp(answer_text("{\"ticketStatus\":\"first\",\"ticketStatus\":\"second\"}"), "NETWORK: answer #7 200 ticketStatus=first"),
          "a repeated key: the first");
    check(!strcmp(answer_text("{\"ticket\\u0053tatus\":\"x\",\"a\":{\"ticketStatus\":\"nested\"},\"l\":[\"ticketStatus\",\"x\"]}"),
                  "NETWORK: answer #7 200"), "an escaped key, a nested or array look-alike: nothing");
    check(!strcmp(answer_text("  {\r\n \"ticketStatus\" :\t\"found\" , \"members\" : { \"0\" : {} , } }"),
                  "NETWORK: answer #7 200 ticketStatus=found members=1"), "whitespace and a trailing comma");

    printf("malformed, cut, deep and huge bodies\n");
    check(!strcmp(answer_text(""), "NETWORK: answer #7 200") && (fi_netobs_answer_text(line, sizeof(line), 7, 200, 0, 9), !strcmp(line, "NETWORK: answer #7 200")),
          "no body");
    check(!strcmp(answer_text("<html>ticketStatus found</html>"), "NETWORK: answer #7 200") &&
              !strcmp(answer_text("[{\"ticketStatus\":\"found\"}]"), "NETWORK: answer #7 200") &&
              !strcmp(answer_text("\"ticketStatus\""), "NETWORK: answer #7 200"), "not a JSON object: no field");
    {
        int bounded = 1;
        size_t n = strlen(session);
        for (size_t cut = 0; cut <= n; ++cut) {
            const char *text = answer(session, cut);
            bounded &= strncmp(text, "NETWORK: answer #7 200", 22) == 0 && strlen(text) < 200 &&
                       has_none_of(text, secrets);
        }
        check(bounded, "the session cut at every length: bounded, nothing private, never past the end");
        check(strstr(answer(session, strstr(session, "\"1\":") - session + 6), "members=2+") != 0,
              "members cut inside the object: the count so far, marked +");
        n = strlen(ticket);
        bounded = 1;
        for (size_t cut = 0; cut <= n; ++cut) bounded &= strlen(answer(ticket, cut)) < 120;
        check(bounded, "the ticket cut at every length: bounded");
        check(!strcmp(answer("{\"ticketStatus\":\"fou", 20), "NETWORK: answer #7 200") &&
                  !strcmp(answer("{\"ticketStatus\":\"a\\", 19), "NETWORK: answer #7 200") &&
                  !strcmp(answer("{\"ticketStatus\":12", 18), "NETWORK: answer #7 200"),
              "a value cut inside its string, its escape or its literal: not shown");
    }
    {
        static char deep[8192];
        size_t n = 0;
        n += (size_t)sprintf(deep + n, "{\"ticketStatus\":\"found\",\"x\":");
        for (int i = 0; i < 2000; ++i) deep[n++] = '[';
        deep[n] = 0;
        check(!strcmp(answer(deep, n), "NETWORK: answer #7 200 ticketStatus=found"), "2000 levels deep: stops, keeps what it had");
        static const char junk[] = "{\"a\":}}}]]]::,,\"\\\"\\";
        check(!strcmp(answer(junk, sizeof(junk) - 1), "NETWORK: answer #7 200"), "junk punctuation");
        static const char nul[] = "{\"ticketStatus\":\"a\0b\",\"members\":{\"0\":1}}";
        check(!strcmp(answer(nul, sizeof(nul) - 1), "NETWORK: answer #7 200 ticketStatus=a?b members=1"), "a NUL byte inside a string");
    }
    {
        size_t big = (size_t)3 << 20; /* past the 1 MiB scan bound */
        char *huge = malloc(big);
        size_t n = (size_t)sprintf(huge, "{\"ticketStatus\":\"found\",\"members\":{");
        while (n + 16 < big) n += (size_t)sprintf(huge + n, "\"%07u\":0,", (unsigned)(n % 9999999));
        huge[n++] = '}';
        huge[n++] = '}';
        fi_netobs_answer_text(line, sizeof(line), 7, 200, (const unsigned char *)huge, n);
        check(strstr(line, "ticketStatus=found members=") && strchr(line, '+') && strlen(line) < 100,
              "a 3 MiB body: the first 1 MiB scanned, members marked +");
        printf("    %s\n", line);
        memset(huge, '{', big);
        fi_netobs_answer_text(line, sizeof(line), 7, 200, (const unsigned char *)huge, big);
        check(!strcmp(line, "NETWORK: answer #7 200"), "3 MiB of '{': bounded");
        memset(huge, '"', big);
        huge[0] = '{';
        fi_netobs_answer_text(line, sizeof(line), 7, 200, (const unsigned char *)huge, big);
        check(!strcmp(line, "NETWORK: answer #7 200"), "3 MiB of quotes");
        free(huge);
        char small[8];
        fi_netobs_answer_text(small, sizeof(small), 7, 200, (const unsigned char *)ticket, strlen(ticket));
        check(!strcmp(small, "NETWORK"), "a small output buffer: cut, terminated");
    }

    printf("lines\n");
    reset();
    fi_netobs_answer(FI_NETOBS_MOMATCH, 41, L"POST", 4, url_of(L"https://momatch.x/t/", 1), url_length, 1, 201, S_OK,
                     (const unsigned char *)ticket, strlen(ticket));
    check(!strcmp(test_log, "NETWORK: answer #41 201 ticketStatus=found target=CarMeet_qos/ABCDEF01\r\n"), "an answered line");
    printf("    %s", test_log);
    test_log[0] = 0;
    fi_netobs_answer(FI_NETOBS_MOMATCH, 42, L"GET", 3, url_of(L"https://momatch.x/t/", 2), url_length, 0, 0,
                     (HRESULT)0x800C0005L, 0, 0);
    check(!strcmp(test_log, "NETWORK: answer #42 offline 0x800C0005\r\n"), "an offline line");
    printf("    %s", test_log);
    test_log[0] = 0;
    fi_netobs_answer(FI_NETOBS_SESSIONDIRECTORY, 43, L"GET", 3, url_of(L"https://sessiondirectory.x/t/", 3), url_length,
                     0, 0, E_ABORT, (const unsigned char *)ticket, strlen(ticket));
    check(!strcmp(test_log, "NETWORK: answer #43 error 0x80004004\r\n"), "an error line, the body unread");
    printf("    %s", test_log);
    test_log[0] = 0;
    test_lines = 0;
    fi_netobs_answer(FI_NETOBS_NONE, 1, L"GET", 3, L"u", 1, 1, 200, S_OK, 0, 0);
    fi_netobs_answer(FI_NETOBS_FAMILIES, 1, L"GET", 3, L"u", 1, 1, 200, S_OK, 0, 0);
    check(!test_lines && !fi_netobs_open(FI_NETOBS_NONE, 1, L"GET", 3, L"u", 1) &&
              !fi_netobs_open(-1, 1, L"GET", 3, L"u", 1) && !fi_netobs_open(9, 1, L"GET", 3, L"u", 1),
          "no family: nothing");

    printf("budgets (each request its own URL: no repeats)\n");
    reset();
    for (long i = 1; i <= 64; ++i) get_answer(FI_NETOBS_MOMATCH, 100 + i, i, 0);
    check(test_lines == 64, "momatch GET answers 1..64: one line each");
    test_lines = 0;
    test_log[0] = 0;
    for (long i = 65; i <= 1100; ++i) get_answer(FI_NETOBS_MOMATCH, 100 + i, i, 0);
    check(test_lines == 4 && strstr(test_log, "NETWORK: momatch GET answers: 128 (last #228 200;") &&
              strstr(test_log, "GET answers: 1024 (last #1124 200;") && !strstr(test_log, "answer #"),
          "momatch GET answers 65..1100: counts at 128, 256, 512 and 1024 only");
    printf("    %.*s", (int)(strchr(test_log, '\n') - test_log + 1), test_log);
    test_lines = 0;
    get_answer(FI_NETOBS_SESSIONDIRECTORY, 5, 5, 0);
    check(test_lines == 1, "sessiondirectory's own answer budget");

    test_lines = 0;
    int logged = 0;
    for (long i = 1; i <= 64; ++i) logged += get_open(FI_NETOBS_SESSIONDIRECTORY, i, 1000 + i);
    check(logged == 64 && !test_lines, "sessiondirectory GET opens 1..64: logged by net.c");
    test_log[0] = 0;
    for (long i = 65; i <= 300; ++i) logged += get_open(FI_NETOBS_SESSIONDIRECTORY, i, 1000 + i);
    check(logged == 64 && test_lines == 2 && strstr(test_log, "NETWORK: sessiondirectory GET opens: 128 (last #128;") &&
              strstr(test_log, "GET opens: 256 (last #256;"), "GET opens 65..300: counts at 128 and 256 only");
    printf("    %.*s", (int)(strchr(test_log, '\n') - test_log + 1), test_log);
    check(get_open(FI_NETOBS_MOMATCH, 1, 1) == 1, "momatch's own open budget");

    printf("the non-GET budget is independent\n");
    /* sessiondirectory's GET opens are past their budget; momatch's GET answers too */
    test_lines = 0;
    test_log[0] = 0;
    check(fi_netobs_open(FI_NETOBS_SESSIONDIRECTORY, 501, L"PUT", 3, url_of(L"https://sessiondirectory.x/s/", 501),
                         url_length) == 1 && !test_lines, "a PUT open after 300 GET opens: logged");
    fi_netobs_answer(FI_NETOBS_MOMATCH, 502, L"POST", 4, url_of(L"https://momatch.x/p/", 502), url_length, 1, 200, S_OK,
                     (const unsigned char *)ticket, strlen(ticket));
    check(test_lines == 1 && strstr(test_log, "NETWORK: answer #502 200 ticketStatus=found"),
          "a POST answer after 1100 GET answers: logged");
    logged = 0;
    test_lines = 0;
    test_log[0] = 0;
    static const wchar_t *const methods[] = {L"PUT", L"POST", L"DELETE", L"put"};
    for (long i = 2; i <= 200; ++i) {
        const wchar_t *m = methods[i % 4];
        logged += fi_netobs_open(FI_NETOBS_SESSIONDIRECTORY, 600 + i, m, wcslen(m),
                                 url_of(L"https://sessiondirectory.x/s/", 600 + i), url_length);
    }
    check(logged == 63 && test_lines == 1 &&strstr(test_log, "NETWORK: sessiondirectory non-GET opens: 128 (last #728;"),
          "non-GET opens 2..200 (PUT, POST, DELETE, put): 64 lines, then counts");
    printf("    %.*s", (int)(strchr(test_log, '\n') - test_log + 1), test_log);
    check(get_open(FI_NETOBS_SESSIONDIRECTORY, 301, 301) == 0 && no_opens[FI_NETOBS_SESSIONDIRECTORY][NO_CLASS_GET] == 301,
          "the GET opens' count goes on alone");
    reset();
    for (long i = 1; i <= 64; ++i) logged += fi_netobs_open(FI_NETOBS_MOMATCH, i, L"get", 3,
                                                            url_of(L"https://momatch.x/g/", i), url_length);
    check(fi_netobs_open(FI_NETOBS_MOMATCH, 65, L"get", 3, url_of(L"https://momatch.x/g/", 65), url_length) == 0 &&
              fi_netobs_open(FI_NETOBS_MOMATCH, 66, 0, 0, url_of(L"https://momatch.x/g/", 66), url_length) == 0 &&
              fi_netobs_open(FI_NETOBS_MOMATCH, 67, L"GETX", 4, url_of(L"https://momatch.x/g/", 67), url_length) == 1,
          "'get' and no method are GET; GETX is not");

    printf("polling repeats (T29)\n");
    reset();
    static const char meet1[] = "{\"members\":{\"0\":{\"constants\":{\"system\":{\"xuid\":\"2533274900000001\"}}}}}";
    static const char meet2[] =
        "{\"members\":{\"0\":{\"constants\":{}},\"1\":{\"constants\":{\"system\":{\"xuid\":\"2533274900000002\"}}}}}";
    static const wchar_t poll[] =
        L"https://sessiondirectory.xboxlive.com/serviceconfigs/788f0100/sessionTemplates/defaultTemplate/sessions/"
        L"fh2inf-meet-0123abcd";
    static const wchar_t join[] =
        L"https://sessiondirectory.xboxlive.com/serviceconfigs/788f0100/sessionTemplates/CarMeet_qos/sessions/"
        L"0123abcd-ffff-4000-8000-0000feedbeef";
    logged = 0;
    for (long i = 1; i <= 100; ++i) {
        logged += fi_netobs_open(FI_NETOBS_SESSIONDIRECTORY, i, L"GET", 3, poll, wcslen(poll));
        fi_netobs_answer(FI_NETOBS_SESSIONDIRECTORY, i, L"GET", 3, poll, wcslen(poll), 1, 200, S_OK,
                         (const unsigned char *)meet1, strlen(meet1));
    }
    check(logged == 2, "100 identical polls: the first two opens are lines");
    check(count_of(test_log, "NETWORK: answer #1 200 members=1\r\n") == 1 && count_of(test_log, "members=1\r\n") == 1,
          "the first answer is a line, no other plain answer");
    check(count_of(test_log, " repeated ") == 14 &&
              strstr(test_log, "NETWORK: answer #2 200 members=1 repeated 1 time (same as #1)\r\n") &&
              strstr(test_log, "NETWORK: answer #65 200 members=1 repeated 64 times (same as #1)\r\n") &&
              strstr(test_log, "NETWORK: open #3 repeated 1 time (same method and URL as #2)\r\n") &&
              strstr(test_log, "NETWORK: open #66 repeated 64 times (same method and URL as #2)\r\n"),
          "the repeats: counts at 1, 2, 4, ..., 64 (7 answer and 7 open lines)");
    printf("%s", test_log);
    check(test_lines == 16 && count_of(test_log, "NETWORK: session #") == 1 && no_answers[FI_NETOBS_SESSIONDIRECTORY][NO_CLASS_GET] == 1 &&
              no_opens[FI_NETOBS_SESSIONDIRECTORY][NO_CLASS_GET] == 2, "the repeats use no budget (and one session line: the polls never changed it)");
    test_log[0] = 0;
    test_lines = 0;
    check(fi_netobs_open(FI_NETOBS_SESSIONDIRECTORY, 101, L"PUT", 3, join, wcslen(join)) == 1, "then a PUT join: its open");
    fi_netobs_answer(FI_NETOBS_SESSIONDIRECTORY, 101, L"PUT", 3, join, wcslen(join), 1, 201, S_OK,
                     (const unsigned char *)meet2, strlen(meet2));
    check(!strncmp(test_log, "NETWORK: answer #101 201 members=2\r\nNETWORK: session #101 ", 57), "and its answer line, then its session line");
    printf("    %s", test_log);
    check(has_none_of(test_log, secrets) && !strstr(test_log, "fh2inf") && !strstr(test_log, "sessiondirectory.") &&
              !strstr(test_log, "feedbeef"), "repeat and answer lines carry no URL, XUID or member");

    printf("a changed answer\n");
    test_log[0] = 0;
    test_lines = 0;
    logged = fi_netobs_open(FI_NETOBS_SESSIONDIRECTORY, 102, L"GET", 3, poll, wcslen(poll));
    fi_netobs_answer(FI_NETOBS_SESSIONDIRECTORY, 102, L"GET", 3, poll, wcslen(poll), 1, 200, S_OK,
                     (const unsigned char *)meet2, strlen(meet2));
    check(!logged && !strncmp(test_log, "NETWORK: answer #102 200 members=2\r\nNETWORK: session #102 ", 57),
          "members=1 -> members=2 on the polled GET: a line again");
    logged = fi_netobs_open(FI_NETOBS_SESSIONDIRECTORY, 103, L"GET", 3, poll, wcslen(poll));
    check(logged == 1, "and its next open is a line again");
    fi_netobs_answer(FI_NETOBS_SESSIONDIRECTORY, 103, L"GET", 3, poll, wcslen(poll), 1, 200, S_OK,
                     (const unsigned char *)meet2, strlen(meet2));
    fi_netobs_answer(FI_NETOBS_SESSIONDIRECTORY, 104, L"GET", 3, poll, wcslen(poll), 1, 200, S_OK,
                     (const unsigned char *)meet1, strlen(meet1));
    check(strstr(test_log, "NETWORK: answer #103 200 members=2 repeated 1 time (same as #102)\r\n") &&
              strstr(test_log, "NETWORK: answer #104 200 members=1\r\n"), "back to members=1: a line");
    test_log[0] = 0;
    fi_netobs_answer(FI_NETOBS_SESSIONDIRECTORY, 105, L"GET", 3, poll, wcslen(poll), 1, 404, S_OK,
                     (const unsigned char *)meet1, strlen(meet1));
    fi_netobs_answer(FI_NETOBS_SESSIONDIRECTORY, 106, L"GET", 3, poll, wcslen(poll), 0, 0, (HRESULT)0x800C0005L, 0, 0);
    fi_netobs_answer(FI_NETOBS_SESSIONDIRECTORY, 107, L"GET", 3, poll, wcslen(poll), 0, 0, (HRESULT)0x800C0005L, 0, 0);
    check(strstr(test_log, "NETWORK: answer #105 404 members=1\r\n") && strstr(test_log, "NETWORK: answer #106 offline") &&
              strstr(test_log, "NETWORK: answer #107 offline 0x800C0005 repeated 1 time (same as #106)\r\n"),
          "another status or offline: a line; offline again: a repeat");
    test_log[0] = 0;
    fi_netobs_answer(FI_NETOBS_SESSIONDIRECTORY, 108, L"PUT", 3, poll, wcslen(poll), 1, 200, S_OK,
                     (const unsigned char *)meet1, strlen(meet1));
    check(!strcmp(test_log, "NETWORK: answer #108 200 members=1\r\n"), "the same answer to another method: a line");

    printf("interleaved URLs\n");
    reset();
    static const wchar_t url_a[] = L"https://sessiondirectory.x/sessions/a";
    static const wchar_t url_b[] = L"https://sessiondirectory.x/sessions/b";
    for (long i = 1; i <= 20; ++i) {
        const wchar_t *u = i % 2 ? url_a : url_b;
        fi_netobs_answer(FI_NETOBS_SESSIONDIRECTORY, i, L"GET", 3, u, wcslen(u), 1, 200, S_OK,
                         (const unsigned char *)meet1, strlen(meet1));
    }
    check(count_of(test_log, "members=1\r\n") == 2 && strstr(test_log, "NETWORK: answer #1 200 members=1\r\n") &&
              strstr(test_log, "NETWORK: answer #2 200 members=1\r\n") &&
              count_of(test_log, "(same as #1)") == 4 && count_of(test_log, "(same as #2)") == 4 &&
              strstr(test_log, "NETWORK: answer #17 200 members=1 repeated 8 times (same as #1)") &&
              strstr(test_log, "NETWORK: answer #18 200 members=1 repeated 8 times (same as #2)"),
          "A and B alternating, the same answer: each its own first line and counts");
    printf("    %.*s", (int)(strchr(test_log, '\n') - test_log + 1), test_log);

    printf("bounded table\n");
    reset();
    for (long i = 1; i <= NO_SLOTS + 1; ++i) get_answer(FI_NETOBS_MOMATCH, i, i, meet1);
    test_lines = 0;
    test_log[0] = 0;
    get_answer(FI_NETOBS_MOMATCH, 100, NO_SLOTS + 1, meet1); /* the newest: still known */
    check(strstr(test_log, " repeated 1 time (same as #17)") != 0, "the newest key: a repeat");
    test_log[0] = 0;
    get_answer(FI_NETOBS_MOMATCH, 101, 1, meet1); /* the oldest: its slot was reused */
    check(!strcmp(test_log, "NETWORK: answer #101 200 members=1\r\n"), "17 keys in 16 slots: the oldest forgotten, a line");
    {
        int used = 0;
        for (int i = 0; i < NO_SLOTS; ++i) used += no_slots[FI_NETOBS_MOMATCH][i].key != 0;
        check(used == NO_SLOTS && sizeof(no_slots) == sizeof(NoSlot) * FI_NETOBS_FAMILIES * NO_SLOTS,
              "fixed storage: 16 slots of hashes per family");
    }

    printf("saturation\n");
    no_answers[FI_NETOBS_MOMATCH][NO_CLASS_GET] = NO_CALLS_MAX - 1;
    test_lines = 0;
    get_answer(FI_NETOBS_MOMATCH, 9, 5000, 0);
    get_answer(FI_NETOBS_MOMATCH, 9, 5001, 0);
    check(no_answers[FI_NETOBS_MOMATCH][NO_CLASS_GET] == NO_CALLS_MAX && !test_lines, "the count saturates, never wraps");
    no_slots[FI_NETOBS_MOMATCH][0].answer_repeats = NO_CALLS_MAX - 1;
    {
        NoSlot *s = &no_slots[FI_NETOBS_MOMATCH][0];
        s->key = no_key(L"GET", 3, L"z", 1);
        s->has_answer = 1;
        s->answer = no_hash_bytes(0xcbf29ce484222325ull, (const unsigned char *)" 200", 4);
        s->used = ~0ull;
    }
    test_lines = 0;
    fi_netobs_answer(FI_NETOBS_MOMATCH, 1, L"GET", 3, L"z", 1, 1, 200, S_OK, 0, 0);
    fi_netobs_answer(FI_NETOBS_MOMATCH, 2, L"GET", 3, L"z", 1, 1, 200, S_OK, 0, 0);
    check(no_slots[FI_NETOBS_MOMATCH][0].answer_repeats == NO_CALLS_MAX && !test_lines, "a repeat count saturates too");

    printf("session members line\n");
    reset();
    {
        /* fh2inf:[2001:db8::1]:5100 in base64 starts ZmgyaW5m; the tokens are synthetic */
        static const char meet_a[] =
            "{\"properties\":{\"system\":{\"host\":\"0123456789abcdef0123456789abcdef\",\"joinRestriction\":\"none\"}},"
            "\"servers\":{\"gameServerPlatform\":{\"properties\":{\"system\":{},\"custom\":{\"status\":\"Active\","
            "\"secureDeviceAddress\":\"ZmgyaW5mOlsyMDAxOmRiODo6MV06NTEwMA==\"}}}},"
            "\"members\":{\"me\":{\"constants\":{\"system\":{\"xuid\":\"2533274900000001\",\"index\":0}},"
            "\"properties\":{\"system\":{\"active\":true,\"secureDeviceAddress\":\"ZmgyaW5mOlsyMDAxOmRiODo6MV06NTEwMA==\"}},"
            "\"gamertag\":\"Synthetic Tester\",\"deviceToken\":\"0123456789abcdef0123456789abcdef\",\"reserved\":false},"
            "\"1\":{\"constants\":{\"system\":{\"xuid\":\"2533274900000002\",\"index\":1}},"
            "\"properties\":{\"system\":{\"active\":false}},\"gamertag\":\"Other Synthetic\","
            "\"deviceToken\":\"fedcba9876543210fedcba9876543210\",\"reserved\":true}}}";
        char text[768];
        check(fi_netobs_session_text(text, sizeof(text), 9, (const unsigned char *)meet_a, strlen(meet_a)) == 1,
              "a meet session: a members line");
        printf("    %s\n", text);
        const char *host = strstr(text, "host=#"), *me = strstr(text, "me:a- addr=ZmgyaW5m tok=#");
        check(host && me && !strncmp(host + 5, me + 24, 8) && strstr(text, "gsp=Active") &&
                  strstr(text, "; 1:-r addr=- tok=#") && strstr(text, "/32") && !strstr(text, "+"),
              "host and member tokens as #hash/length (the host's matches me), gsp, a:active r:reserved, addr 8");
        static const char *const ids[] = {"2533274900000001", "2533274900000002", "253327", "Synthetic", "Tester",
                                          "0123456789abcdef", "fedcba98", "ZmgyaW5mOl", "xuid", "gamertag", 0};
        check(has_none_of(text, ids), "no XUID, gamertag, token or more of the address");
        check(!fi_netobs_session_text(text, sizeof(text), 9, (const unsigned char *)ticket, strlen(ticket)) &&
                  !text[0], "a ticket is not a session: no line");

        static const wchar_t meet_url[] = L"https://sessiondirectory.xboxlive.com/serviceconfigs/x/sessionTemplates/"
                                         L"defaultTemplate/sessions/fh2inf-meet-0123abcd";
        test_log[0] = 0;
        test_lines = 0;
        fi_netobs_answer(FI_NETOBS_SESSIONDIRECTORY, 20, L"GET", 3, meet_url, wcslen(meet_url), 1, 200, S_OK,
                         (const unsigned char *)meet_a, strlen(meet_a));
        fi_netobs_answer(FI_NETOBS_SESSIONDIRECTORY, 21, L"GET", 3, meet_url, wcslen(meet_url), 1, 200, S_OK,
                         (const unsigned char *)meet_a, strlen(meet_a));
        fi_netobs_answer(FI_NETOBS_SESSIONDIRECTORY, 22, L"PUT", 3, meet_url, wcslen(meet_url), 1, 200, S_OK,
                         (const unsigned char *)meet_a, strlen(meet_a));
        check(count_of(test_log, "NETWORK: session #") == 1 && strstr(test_log, "NETWORK: session #20 "),
              "the same members again (GET, then a PUT's answer): one session line");
        /* member 1 becomes active, the same answer line otherwise */
        static char meet_b[sizeof(meet_a) + 8];
        strcpy(meet_b, meet_a);
        char *flip = strstr(meet_b, "\"active\":false");
        memcpy(flip, "\"active\":true ", 14);
        fi_netobs_answer(FI_NETOBS_SESSIONDIRECTORY, 23, L"GET", 3, meet_url, wcslen(meet_url), 1, 200, S_OK,
                         (const unsigned char *)meet_b, strlen(meet_b));
        check(count_of(test_log, "NETWORK: session #") == 2 && strstr(test_log, "NETWORK: session #23 ") &&
                  strstr(test_log, "; 1:ar addr=-"),
              "a member turns active: its session line again (its answer line collapses)");
        fi_netobs_answer(FI_NETOBS_SESSIONDIRECTORY, 24, L"GET", 3, meet_url, wcslen(meet_url), 1, 200, S_OK,
                         (const unsigned char *)meet_b, strlen(meet_b));
        check(count_of(test_log, "NETWORK: session #") == 2, "the same again: collapsed");
        fi_netobs_answer(FI_NETOBS_MOMATCH, 25, L"GET", 3, meet_url, wcslen(meet_url), 1, 200, S_OK,
                         (const unsigned char *)meet_a, strlen(meet_a));
        fi_netobs_answer(FI_NETOBS_SESSIONDIRECTORY, 26, L"GET", 3, meet_url, wcslen(meet_url), 0, 0,
                         (HRESULT)0x800C0005L, (const unsigned char *)meet_a, strlen(meet_a));
        check(count_of(test_log, "NETWORK: session #") == 2, "matchmaking, or nothing answered: no session line");
        check(has_none_of(test_log, ids) && has_none_of(test_log, secrets), "no identity in the log");
        printf("%s", test_log);

        static char crowd[8192];
        size_t n = (size_t)sprintf(crowd, "{\"members\":{");
        for (int i = 0; i < 13; ++i) {
            n += (size_t)sprintf(crowd + n, "%s\"%d\":{\"properties\":{\"system\":{\"active\":true}},\"deviceToken\":\"t%d\"}",
                                 i ? "," : "", i, i);
        }
        n += (size_t)sprintf(crowd + n, "}}");
        check(fi_netobs_session_text(text, sizeof(text), 30, (const unsigned char *)crowd, n) &&
                  strstr(text, "; 11:a- addr=- tok=#") && !strstr(text, "; 12:") && strstr(text, "; +") &&
                  strlen(text) < 700,
              "13 members: 12 shown, then +");
        reset();
        logged = 0;
        for (int i = 0; i < 300; ++i) {
            static wchar_t url[96];
            swprintf(url, 96, L"https://sessiondirectory.x/sessions/s%d", i);
            fi_netobs_answer(FI_NETOBS_SESSIONDIRECTORY, 1000 + i, L"GET", 3, url, wcslen(url), 1, 200, S_OK,
                             (const unsigned char *)meet_a, strlen(meet_a));
        }
        check(count_of(test_log, "NETWORK: session #") == 64 &&
                  strstr(test_log, "NETWORK: sessiondirectory session lines: 128 (last #1127;") &&
                  strstr(test_log, "session lines: 256 (last #1255;"),
              "300 sessions: 64 lines, then counts at 128 and 256");
    }
    printf(failures ? "net_observe_test: %d failed\n" : "net_observe_test: all passed\n", failures);
    return failures != 0;
}
