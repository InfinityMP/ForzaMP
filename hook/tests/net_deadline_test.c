/* ForzaMP hook, GPL-3.0-or-later (see LICENSE).

   The hook's own forward deadline (net.c net_forward_bounded): a forward that never answers still ends
   in exactly one OnError for the game, within the deadline, whether closing the WinHTTP handle unblocks
   the pending call (Windows) or not (a transport that ignores the close, as a synchronous WinHTTP call
   can on Wine). Drives the --test hook's XHR object as the game does against tests/net_deadline_test.py's
   raw server on 127.0.0.1 (ok answers 200, hang accepts and never answers), with the deadline set short
   (Fh2TestNetForwardDeadline) and WinHTTP's own bounds far past it (a huge XHR timeout: 60 s).
   Built for Windows.
   Usage: net_deadline_test.exe <forzamp-test.dll> <server>
   Output: one "ok"/"FAIL" line per check, then "net_deadline_test: all passed" or the failures. */
#include <windows.h>
#include <stdio.h>
#include <string.h>

typedef int (*SetupFn)(const wchar_t *);
typedef void *(*StartFn)(const wchar_t *, const wchar_t *, unsigned, int, int);
typedef int (*WaitFn)(void *, unsigned, unsigned *, unsigned *);
typedef int (*FinalsFn)(void *, int *);
typedef void (*FreeFn)(void *);
typedef int (*CountFn)(void);
typedef void (*VoidFn)(void);
typedef void (*DeadlineFn)(unsigned);
typedef int (*ForeverFn)(int);
typedef int (*OptionsFn)(unsigned *);

static StartFn start;
static WaitFn wait_for;
static FinalsFn finals;
static FreeFn release_test;
static int failures;

static void check(int ok, const char *what) {
    printf("  %-90s %s\n", what, ok ? "ok" : "FAIL");
    fflush(stdout);
    failures += !ok;
}

#define BASE L"https://service.example.test/v1/"
#define DEADLINE 2000u
#define GRACE 2000u /* net.c NET_FORWARD_GRACE_MS */
#define SLACK 1500u
#define HUGE_TIMEOUT 0x7fffffffu /* capped at 60 s: WinHTTP's own bounds are far past the deadline */

typedef struct {
    int outcome, finals;
    unsigned status, error, elapsed;
    void *xhr;
} Result;

/* One request, waited for; the caller lets go of it (release_test) when it is done looking. */
static Result run(const wchar_t *path, unsigned timeout, int abort, unsigned wait_ms) {
    wchar_t url[256];
    Result r = {0, 0, 0, 0, 0, 0};
    swprintf(url, 256, L"%ls%ls", BASE, path);
    ULONGLONG t0 = GetTickCount64();
    r.xhr = start(L"GET", url, timeout, abort, 0);
    if (!r.xhr) {
        r.outcome = -1;
        return r;
    }
    r.outcome = wait_for(r.xhr, wait_ms, &r.status, &r.error);
    r.elapsed = (unsigned)(GetTickCount64() - t0);
    Sleep(50); /* the worker releases the callback right after the final call */
    int released = 0;
    r.finals = finals(r.xhr, &released);
    if (r.outcome > 0 && !released) r.outcome = -3;
    return r;
}

int main(int argc, char **argv) {
    if (argc != 3) return 2;
    HMODULE dll = LoadLibraryA(argv[1]);
#define FIND(type, name) (dll ? (type)(uintptr_t)GetProcAddress(dll, name) : 0)
    SetupFn setup = FIND(SetupFn, "Fh2TestNetSetup");
    VoidFn log_here = FIND(VoidFn, "Fh2TestLogHere");
    CountFn live = FIND(CountFn, "Fh2TestNetLive");
    DeadlineFn deadline = FIND(DeadlineFn, "Fh2TestNetForwardDeadline");
    ForeverFn forever = FIND(ForeverFn, "Fh2TestNetReceiveForever");
    OptionsFn options = FIND(OptionsFn, "Fh2TestNetOptions");
    start = FIND(StartFn, "Fh2TestXhrStart");
    wait_for = FIND(WaitFn, "Fh2TestXhrWait");
    finals = FIND(FinalsFn, "Fh2TestXhrFinals");
    release_test = FIND(FreeFn, "Fh2TestXhrFree");
    if (!setup || !log_here || !live || !deadline || !forever || !options || !start || !wait_for || !finals ||
        !release_test) {
        printf("the test DLL has no deadline test entry points\n");
        return 1;
    }
    wchar_t server[256];
    MultiByteToWideChar(CP_UTF8, 0, argv[2], -1, server, 256);
    log_here();
    if (!setup(server)) {
        printf("NetMode is not Proxy\n");
        return 1;
    }
    unsigned receive_ms = 0;
    options(&receive_ms); /* the spy in place, nothing seen yet */
    int base = live();
    char what[200];

    printf("the request handle's own bounds\n");
    Result r = run(L"ok", 0, 0, 10000);
    check(r.outcome == 1 && r.status == 200 && r.finals == 1, "a server that answers: OnResponseReceived, 200");
    release_test(r.xhr);
    int seen = options(&receive_ms);
    snprintf(what, sizeof(what), "response-header timeout set (%u ms, the 30 s receive) and keep-alive off (bits %d)",
             receive_ms, seen);
    check(seen == 3 && receive_ms == 30000u, what);

    printf("a hung upstream past a %u ms hook deadline (WinHTTP's bounds: 60 s)\n", DEADLINE);
    deadline(DEADLINE);
    r = run(L"hang", HUGE_TIMEOUT, 0, DEADLINE + GRACE + SLACK);
    snprintf(what, sizeof(what), "accepts, never answers: one OnError 0x%08X after %u ms (deadline %u)", r.error,
             r.elapsed, DEADLINE);
    check(r.outcome == 2 && r.finals == 1 && r.error == 0x800C0005u && r.elapsed + 200 >= DEADLINE &&
              r.elapsed <= DEADLINE + GRACE + SLACK,
          what);
    release_test(r.xhr);
    seen = options(&receive_ms);
    snprintf(what, sizeof(what), "the huge XHR timeout: the response-header timeout capped (%u ms)", receive_ms);
    check((seen & 1) && receive_ms == 60000u, what);

    printf("a transport that never answers and ignores the close\n");
    forever(1);
    r = run(L"ok", HUGE_TIMEOUT, 0, DEADLINE + GRACE + SLACK);
    snprintf(what, sizeof(what), "left behind: one OnError 0x%08X after %u ms (deadline %u + grace %u)", r.error,
             r.elapsed, DEADLINE, GRACE);
    check(r.outcome == 2 && r.finals == 1 && r.error == 0x800C0005u && r.elapsed + 300 >= DEADLINE + GRACE &&
              r.elapsed <= DEADLINE + GRACE + SLACK,
          what);
    void *left_behind = r.xhr;
    r = run(L"ok", HUGE_TIMEOUT, 301, 300 + GRACE + SLACK);
    snprintf(what, sizeof(what), "Abort 300 ms in: one OnError 0x%08X (E_ABORT) after %u ms", r.error, r.elapsed);
    check(r.outcome == 2 && r.finals == 1 && r.error == 0x80004004u && r.elapsed <= 300 + GRACE + SLACK, what);
    void *aborted = r.xhr;
    int blocked = forever(1);
    snprintf(what, sizeof(what), "both forwards still blocked in the transport (%d)", blocked);
    check(blocked == 2, what);
    release_test(left_behind); /* the game lets go while the forward still runs: its reference keeps the request */
    release_test(aborted);
    Sleep(200);
    snprintf(what, sizeof(what), "the requests outlive the game's references while blocked (%d alive, %d before)",
             live(), base);
    check(live() == base + 2, what);
    blocked = forever(0); /* the blocked calls return now, long after the game got its answer */
    for (int i = 0; i < 50 && (forever(0) || live() != base); ++i) Sleep(100);
    snprintf(what, sizeof(what), "late forwards come back: none blocked (%d), every request released (%d alive)",
             forever(0), live());
    check(forever(0) == 0 && live() == base, what);

    printf("after the deadline\n");
    deadline(0);
    r = run(L"ok", 0, 0, 10000);
    check(r.outcome == 1 && r.status == 200 && r.finals == 1, "the computed deadline again: a server that answers, 200");
    release_test(r.xhr);
    Sleep(200);
    snprintf(what, sizeof(what), "no request left alive (%d, %d before)", live(), base);
    check(live() == base, what);

    printf(failures ? "net_deadline_test: %d failed\n" : "net_deadline_test: all passed\n", failures);
    fflush(stdout);
    ExitProcess(failures != 0);
}
