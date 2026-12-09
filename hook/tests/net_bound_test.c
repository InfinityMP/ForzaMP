/* ForzaMP hook, GPL-3.0-or-later (see LICENSE).

   T32: every forwarded game request ends, with a definite answer, within its bound. Drives the
   --test hook's XHR object as the game does (Fh2TestXhrStart: CoCreateInstance, Open, the XHR
   timeout, Send; Abort and Release while in flight) against tests/net_bound_test.py's raw server
   on 127.0.0.1, whose path picks what it does: ok answers, hang accepts and never answers, drop
   sends a part of the declared body and closes, reset closes without a reply, trickle sends one
   byte at a time slower than the whole bound. Built for Windows.
   Usage: net_bound_test.exe <forzamp-test.dll> <server>
   Output: one "ok"/"FAIL" line per check, then "net_bound_test: all passed" or the failures. */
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

static StartFn start;
static WaitFn wait_for;
static FinalsFn finals;
static FreeFn release_test;
static CountFn live, failures_logged;
static int failures;

static void check(int ok, const char *what) {
    printf("  %-82s %s\n", what, ok ? "ok" : "FAIL");
    fflush(stdout);
    failures += !ok;
}

#define BASE L"https://sessiondirectory.xboxlive.com/serviceconfigs/x/sessionTemplates/t/sessions/"
#define HANG_TIMEOUT 1500u
/* net.c: connect + send + two receives, each the XHR timeout when it is below their defaults */
#define HANG_BOUND (4u * HANG_TIMEOUT)
#define SLACK 2500u

typedef struct {
    int outcome;
    unsigned status, error, elapsed;
} Result;

static Result run(const wchar_t *path, unsigned timeout, int abort, int release, unsigned wait_ms) {
    wchar_t url[256];
    Result r = {0, 0, 0, 0};
    swprintf(url, 256, L"%ls%ls", BASE, path);
    ULONGLONG t0 = GetTickCount64();
    void *x = start(L"GET", url, timeout, abort, release);
    if (!x) {
        r.outcome = -1;
        return r;
    }
    r.outcome = wait_for(x, wait_ms, &r.status, &r.error);
    r.elapsed = (unsigned)(GetTickCount64() - t0);
    int released = 0;
    Sleep(50); /* the worker releases the callback right after the final call */
    int n = finals(x, &released);
    if (n > 1) r.outcome = -2; /* two final callbacks */
    if (r.outcome > 0 && !released) r.outcome = -3;
    if (r.outcome) release_test(x); /* one still in flight keeps its callback (the process ends first) */
    return r;
}

int main(int argc, char **argv) {
    if (argc != 3) return 2;
    HMODULE dll = LoadLibraryA(argv[1]);
    SetupFn setup = dll ? (SetupFn)(uintptr_t)GetProcAddress(dll, "Fh2TestNetSetup") : 0;
    VoidFn log_here = dll ? (VoidFn)(uintptr_t)GetProcAddress(dll, "Fh2TestLogHere") : 0;
    start = dll ? (StartFn)(uintptr_t)GetProcAddress(dll, "Fh2TestXhrStart") : 0;
    wait_for = dll ? (WaitFn)(uintptr_t)GetProcAddress(dll, "Fh2TestXhrWait") : 0;
    finals = dll ? (FinalsFn)(uintptr_t)GetProcAddress(dll, "Fh2TestXhrFinals") : 0;
    release_test = dll ? (FreeFn)(uintptr_t)GetProcAddress(dll, "Fh2TestXhrFree") : 0;
    live = dll ? (CountFn)(uintptr_t)GetProcAddress(dll, "Fh2TestNetLive") : 0;
    failures_logged = dll ? (CountFn)(uintptr_t)GetProcAddress(dll, "Fh2TestNetFailures") : 0;
    if (!setup || !log_here || !start || !wait_for || !finals || !release_test || !live || !failures_logged) {
        printf("the test DLL has no XHR test entry points\n");
        return 1;
    }
    wchar_t server[256];
    MultiByteToWideChar(CP_UTF8, 0, argv[2], -1, server, 256);
    log_here();
    if (!setup(server)) {
        printf("NetMode is not Proxy\n");
        return 1;
    }
    int base = live();
    char what[160];

    printf("answers\n");
    Result r = run(L"ok", 0, 0, 0, 10000);
    check(r.outcome == 1 && r.status == 200, "a server that answers: OnResponseReceived, 200");

    printf("a hung upstream (accepts, never answers)\n");
    r = run(L"hang", HANG_TIMEOUT, 0, 0, HANG_BOUND + SLACK);
    snprintf(what, sizeof(what), "XHR timeout %u ms: OnError 0x%08X after %u ms (bound %u)", HANG_TIMEOUT, r.error,
             r.elapsed, HANG_BOUND);
    check(r.outcome == 2 && r.error == 0x800C0005u && r.elapsed >= HANG_TIMEOUT - 200 && r.elapsed <= HANG_BOUND + SLACK,
          what);
    r = run(L"hang", 0x7fffffffu, 0, 0, 1000);
    check(r.outcome == 0, "a huge XHR timeout: still in flight after 1 s (capped at 60 s, not waited here)");

    printf("a dropped connection\n");
    r = run(L"drop", 3000, 0, 0, 3000 * 4 + SLACK);
    snprintf(what, sizeof(what), "a part of the declared body, then closed: OnError 0x%08X after %u ms", r.error,
             r.elapsed);
    check(r.outcome == 2 && r.error != 0, what);
    r = run(L"reset", 3000, 0, 0, 3000 * 4 + SLACK);
    snprintf(what, sizeof(what), "closed before any reply: OnError 0x%08X after %u ms", r.error, r.elapsed);
    check(r.outcome == 2 && r.error != 0, what);
    r = run(L"trickle", HANG_TIMEOUT, 0, 0, HANG_BOUND + SLACK);
    snprintf(what, sizeof(what), "a body trickling in past the whole bound: OnError 0x%08X after %u ms", r.error,
             r.elapsed);
    check(r.outcome == 2 && r.error == 0x80072EE2u && r.elapsed <= HANG_BOUND + SLACK, what);

    printf("Abort and Release while in flight\n");
    r = run(L"hang", HANG_TIMEOUT, 1, 0, HANG_BOUND + SLACK);
    snprintf(what, sizeof(what), "Abort right after Send: OnError 0x%08X (E_ABORT) after %u ms", r.error, r.elapsed);
    check(r.outcome == 2 && r.error == 0x80004004u, what);
    r = run(L"hang", HANG_TIMEOUT, 501, 0, HANG_BOUND + SLACK);
    snprintf(what, sizeof(what), "Abort 500 ms into the wait: OnError 0x%08X (E_ABORT) after %u ms", r.error, r.elapsed);
    check(r.outcome == 2 && r.error == 0x80004004u && r.elapsed <= HANG_BOUND + SLACK, what);
    r = run(L"hang", HANG_TIMEOUT, 501, 1, HANG_BOUND + SLACK);
    check(r.outcome == 2 && r.error == 0x80004004u, "Abort, then the game's Release: still one OnError(E_ABORT)");
    r = run(L"hang", HANG_TIMEOUT, 0, 1, HANG_BOUND + SLACK);
    check(r.outcome == 2, "Release only: the worker's reference keeps it; one OnError at the timeout");
    r = run(L"ok", 0, 0, 1, 10000);
    check(r.outcome == 1 && r.status == 200, "Release right after Send of an answered request: its answer");
    Sleep(300);
    snprintf(what, sizeof(what), "no request left alive (%d, %d before)", live(), base);
    check(live() == base + 1, what); /* the huge-timeout one is still in flight */

    printf("many in flight during a teardown\n");
    {
        enum { N = 24 };
        void *x[N];
        static const wchar_t *const paths[4] = {L"ok", L"hang", L"drop", L"hang"};
        ULONGLONG t0 = GetTickCount64();
        int sent = 0;
        for (int i = 0; i < N; ++i) {
            wchar_t url[256];
            swprintf(url, 256, L"%ls%ls?n=%d", BASE, paths[i % 4], i);
            x[i] = start(L"GET", url, HANG_TIMEOUT, i % 4 == 3, 0);
            sent += x[i] != 0;
        }
        /* the teardown: the game lets go of every request at once, half of them aborted */
        int done = 0, doubled = 0, kept = 0;
        for (int i = 0; i < N; ++i) {
            if (!x[i]) continue;
            unsigned status, error;
            ULONGLONG left = GetTickCount64() - t0;
            unsigned budget = HANG_BOUND + SLACK > left ? (unsigned)(HANG_BOUND + SLACK - left) : 0;
            int outcome = wait_for(x[i], budget, &status, &error);
            done += outcome > 0;
        }
        Sleep(100);
        for (int i = 0; i < N; ++i) {
            if (!x[i]) continue;
            int released = 0;
            doubled += finals(x[i], &released) > 1;
            kept += !released;
            release_test(x[i]);
        }
        unsigned elapsed = (unsigned)(GetTickCount64() - t0);
        snprintf(what, sizeof(what), "%d of %d sent, %d ended in %u ms (bound %u); double finals %d, callbacks kept %d",
                 sent, N, done, elapsed, HANG_BOUND + SLACK, doubled, kept);
        check(sent == N && done == N && !doubled && !kept, what);
        Sleep(300);
        snprintf(what, sizeof(what), "every one released (%d alive, %d before)", live(), base + 1);
        check(live() == base + 1, what);
    }
    printf("the log\n");
    snprintf(what, sizeof(what), "forwards without an answer counted: %d", failures_logged());
    check(failures_logged() >= 4, what);
    printf(failures ? "net_bound_test: %d failed\n" : "net_bound_test: all passed\n", failures);
    fflush(stdout);
    ExitProcess(failures != 0); /* the huge-timeout request is still in flight: do not wait for it */
}
