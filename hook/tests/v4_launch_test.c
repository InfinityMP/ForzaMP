/* 4.0 (the ForzaMP launcher's docs/HOOK.md, step 1): the hook's start with the ForzaMP launcher, against the
   --test --v4 hook, with no game and no launcher (tests/v4_launch_test.py serves a fake local API and a fake gameBase).

   v4_launch_test.exe <dll> <work> <mode>   loads the hook, runs the start as runtime.c does (fi_cfg_load of <work>, which
                                           reads <work>\data\forzamp\forzamp.toml; net_read_settings), starts the launch
                                           thread and prints "key=value" lines:
   - every mode: cfg (launch * 10 + seat kind), net, started, wait, the session state and the game-request headers; FH2's
     Azimuth save row over a synthetic image (save_image, then save_bytes once the start decided; OD-239 8);
   - "fh3": the FH3 row selected instead (its own save row); "save-corrupt": FH2's row over unexpected bytes;
   - "seat": the lobby seat's endpoint (asked as the proxy asks, every 100 ms for up to 8 s), the FIUP context, the
     identity the getters answer, one game request forwarded to the gameBase (its status), a second one the gameBase
     refuses with 401 SESSION_NOT_FOUND, and the state after it;
   - "pending" (W1): whether a lobby is pending (W-10, Party(15946429).6) a moment after the start;
   - "watch" (W1): the same, then a car meet ticket through the net worker, 19 s, the FIUP context and pending again;
   - "plain": only the common lines. */
#include <windows.h>
#include <stdio.h>
#include <string.h>
#include <time.h>

typedef int (*LoadFn)(const wchar_t *);
typedef int (*IntFn)(void);
typedef void (*LogToFn)(const wchar_t *);
typedef int (*StartFn)(const wchar_t *);
typedef int (*WaitFn)(unsigned);
typedef void (*StateFn)(char *, unsigned);
typedef unsigned (*HeadersFn)(wchar_t *, unsigned);
typedef unsigned (*EndpointFn)(char *, unsigned);
typedef int (*ContextFn)(unsigned char *);
typedef unsigned long long (*U64Fn)(void);
typedef unsigned (*RequestFn)(const wchar_t *, const wchar_t *, const wchar_t *, unsigned char *, unsigned, unsigned *);

static FARPROC need(HMODULE dll, const char *name) {
    FARPROC f = GetProcAddress(dll, name);
    if (!f) {
        printf("missing=%s\n", name);
        fflush(stdout);
        ExitProcess(3);
    }
    return f;
}

static void hex(const char *label, const unsigned char *p, size_t n) {
    printf("%s=", label);
    for (size_t i = 0; i < n; ++i) printf("%02x", p[i]);
    printf("\n");
}

static unsigned long long be64(const unsigned char *p) {
    unsigned long long v = 0;
    for (int i = 0; i < 8; ++i) v = v << 8 | p[i];
    return v;
}

static void state(StateFn fn, const char *label) {
    static char text[4096];
    fn(text, sizeof(text));
    for (char *line = text, *end; *line; line = end + 1) {
        end = strchr(line, '\n');
        if (!end) break;
        *end = 0;
        printf("%s.%s\n", label, line);
    }
}

static void headers(HeadersFn fn, const char *label) {
    wchar_t wide[2048];
    unsigned n = fn(wide, 2048);
    printf("%s.headers_len=%u\n", label, n);
    for (unsigned i = 0, start = 0; i <= n; ++i) {
        if (i == n || wide[i] == L'\r') {
            if (i > start) {
                printf("%s.header=", label);
                for (unsigned k = start; k < i; ++k) putchar((char)wide[k]);
                printf("\n");
            }
            start = i + 2;
            ++i;
        }
    }
}

int wmain(int argc, wchar_t **argv) {
    if (argc != 4) return 2;
    HMODULE dll = LoadLibraryW(argv[1]);
    if (!dll) {
        printf("load_error=%lu\n", GetLastError());
        return 3;
    }
    LogToFn log_to = (LogToFn)(void *)need(dll, "Fh2TestLogTo");
    log_to(argv[2]);
    FARPROC load = GetProcAddress(dll, "Fh2TestV4Load");
    if (!load) {
        /* a build without --v4: classify the start as DllMain does (no session file is read) */
        IntFn cfg = (IntFn)(void *)need(dll, "Fh2TestCfgLaunch");
        printf("cfg=%d\n", cfg() * 10);
        fflush(stdout);
        ExitProcess(0);
    }
    printf("cfg=%d\n", ((LoadFn)(void *)load)(argv[2]));
    printf("net=%d\n", ((IntFn)(void *)need(dll, "Fh2TestV4Net"))());
    /* FH3 (the FH3 list W1): the map-row decision right after the network settings, as runtime.c makes it */
    printf("map_rows=%d\n", ((IntFn)(void *)need(dll, "Fh2TestV4MapRows"))());
    /* OD-239 8 (owner, 2026-12-04): every session writes the game's Azimuth save rows. "fh3": FH3's row (call [rax+48h]); otherwise
       FH2's, over a synthetic image handed over as ExtraOptions' game-map callback does
       ("save-corrupt": its last byte off, so the rows are refused and the game ends, 0x46490006) */
    typedef int (*ImageFn)(int);
    typedef const char *(*SelectFn)(int);
    typedef unsigned (*BytesFn)(unsigned char *, unsigned);
    if (!wcscmp(argv[3], L"fh3")) {
        printf("game=%s\n", ((SelectFn)(void *)need(dll, "Fh2TestSelectGame"))(2));
    }
    printf("save_image=%d\n", ((ImageFn)(void *)need(dll, "Fh2TestAzimuthSaveImage"))(!wcscmp(argv[3], L"save-corrupt")));
    fflush(stdout);
    StartFn start = (StartFn)(void *)need(dll, "Fh2TestLaunchStart");
    WaitFn wait = (WaitFn)(void *)need(dll, "Fh2TestLaunchWait");
    StateFn state_fn = (StateFn)(void *)need(dll, "Fh2TestLaunchState");
    HeadersFn headers_fn = (HeadersFn)(void *)need(dll, "Fh2TestLaunchHeaders");
    printf("started=%d\n", start(argv[2]));
    printf("wait=%d\n", wait(5000));
    state(state_fn, "first");
    headers(headers_fn, "first");
    {
        unsigned char save[16];
        unsigned n = ((BytesFn)(void *)need(dll, "Fh2TestAzimuthSaveBytes"))(save, sizeof(save));
        hex("save_bytes", save, n);
    }
    fflush(stdout);
    if (!wcscmp(argv[3], L"seat")) {
        EndpointFn endpoint = (EndpointFn)(void *)need(dll, "Fh2TestDevEndpoint");
        ContextFn context_fn = (ContextFn)(void *)need(dll, "Fh2TestUdpContext");
        U64Fn server_unix = (U64Fn)(void *)need(dll, "Fh2TestServerUnix");
        U64Fn account_xuid = (U64Fn)(void *)need(dll, "Fh2TestAccountXuid");
        RequestFn request = (RequestFn)(void *)need(dll, "Fh2TestNetRequest");
        char text[128];
        unsigned char context[89];
        unsigned n = 0;
        ULONGLONG at = GetTickCount64();
        for (int i = 0; i < 80 && !(n = endpoint(text, sizeof(text))); ++i) Sleep(100); /* as proxy.c waits */
        printf("endpoint=%s\n", n ? text : "");
        printf("endpoint_ms=%llu\n", (unsigned long long)(GetTickCount64() - at));
        int ok = context_fn(context);
        printf("context=%d\n", ok);
        if (ok) {
            printf("context.version=%u\n", context[0]);
            hex("context.grant", context + 1, 16);
            hex("context.world", context + 17, 16);
            printf("context.host=%llu\n", be64(context + 33));
            printf("context.peer=%llu\n", be64(context + 41));
            printf("context.exp_in=%llu\n", be64(context + 49) - server_unix());
            hex("context.key", context + 57, 32);
        }
        printf("server_offset=%lld\n", (long long)server_unix() - (long long)time(NULL));
        printf("account_xuid=%llu\n", account_xuid());
        static unsigned char body[4096];
        unsigned size = 0;
        unsigned status = request(L"GET", L"https://sessiondirectory.xboxlive.com/serviceconfigs/synthetic/sessions?take=1",
                                  L"Accept: application/json", body, sizeof(body) - 1, &size);
        body[size < sizeof(body) - 1 ? size : sizeof(body) - 1] = 0;
        printf("forward.status=%u\n", status);
        printf("forward.body=%s\n", (char *)body);
        size = 0;
        status = request(L"GET", L"https://sessiondirectory.xboxlive.com/serviceconfigs/synthetic/gone", L"", body,
                         sizeof(body) - 1, &size);
        printf("gone.status=%u\n", status);
        state(state_fn, "after401");
        headers(headers_fn, "after401");
    } else if (!wcscmp(argv[3], L"watch") || !wcscmp(argv[3], L"pending")) {
        /* W1 (tests/v4_launch_test.py): "pending": W-10's "a lobby is pending" a moment after the start, from the seat answer.
           "watch": the same, then a car meet ticket through the game's own XHR path (the net worker) to the gameBase; for
           the 19 s after its answer the fake launcher counts the seat asks; then the FIUP context (the moved seat's) */
        IntFn pending = (IntFn)(void *)need(dll, "Fh2TestLaunchLobbyPending");
        Sleep(1500);
        printf("pending.before=%d\n", pending());
        if (!wcscmp(argv[3], L"watch")) {
            typedef void *(*XhrStartFn)(const wchar_t *, const wchar_t *, unsigned, int, int);
            typedef int (*XhrWaitFn)(void *, unsigned, unsigned *, unsigned *);
            typedef void (*XhrFreeFn)(void *);
            XhrStartFn xhr_start = (XhrStartFn)(void *)need(dll, "Fh2TestXhrStart");
            XhrWaitFn xhr_wait = (XhrWaitFn)(void *)need(dll, "Fh2TestXhrWait");
            XhrFreeFn xhr_free = (XhrFreeFn)(void *)need(dll, "Fh2TestXhrFree");
            ContextFn context_fn = (ContextFn)(void *)need(dll, "Fh2TestUdpContext");
            unsigned status = 0, error = 0;
            void *x = xhr_start(L"POST", L"https://momatch.xboxlive.com/serviceconfigs/synthetic/hoppers/CarMeet_qos", 0, 0, 0);
            printf("ticket.outcome=%d\n", x ? xhr_wait(x, 10000, &status, &error) : -1);
            printf("ticket.status=%u\n", status);
            fflush(stdout);
            if (x) xhr_free(x);
            Sleep(19000);
            unsigned char context[89];
            int ok = context_fn(context);
            printf("context=%d\n", ok);
            if (ok) {
                hex("context.grant", context + 1, 16);
                hex("context.world", context + 17, 16);
            }
            printf("pending.after=%d\n", pending());
        }
    } else if (!wcscmp(argv[3], L"intent")) {
        /* H8 (tests/v4_intent_test.py): online, the launch thread's lobby intents run against the fake launcher for a while */
        Sleep(9000);
        state(state_fn, "after");
    } else if (!wcscmp(argv[3], L"state")) {
        /* A3 (tests/v4_state_test.py): online, POST /local/v1/game/state runs against the fake launcher for 21 s; then the
           gameBase's 401 SESSION_NOT_FOUND ends online, and with it the reports */
        RequestFn request = (RequestFn)(void *)need(dll, "Fh2TestNetRequest");
        static unsigned char body[1024];
        unsigned size = 0;
        Sleep(21000);
        printf("ended.status=%u\n", request(L"GET", L"https://sessiondirectory.xboxlive.com/serviceconfigs/synthetic/gone", L"",
                                            body, sizeof(body) - 1, &size));
        fflush(stdout);
        Sleep(2000);
        state(state_fn, "after");
    } else if (!wcscmp(argv[3], L"invite")) {
        /* the in-game overlay's Invite column (tests/v4_overlay_load_test.py): once the overlay's loader thread started it (its
           fake writes overlay-host.txt, or none is there), the game's Invite friends as freeroam.c's slot 9 calls it */
        wchar_t record[MAX_PATH];
        swprintf(record, MAX_PATH, L"%ls\\data\\forzamp\\overlay-host.txt", argv[2]);
        for (int i = 0; i < 50 && GetFileAttributesW(record) == INVALID_FILE_ATTRIBUTES; ++i) Sleep(100);
        Sleep(400); /* fi_overlay_start returned: the module is the hook's now */
        IntFn invite = (IntFn)(void *)need(dll, "Fh2TestLaunchInviteFriends");
        printf("invite=%d\n", invite());
    }
    fflush(stdout);
    ExitProcess(0);
}
