/* ForzaMP hook, GPL-3.0-or-later (see LICENSE).

   The hook's own online session for an Infinity Launcher start (docs/contracts/MOD_ONLINE.md), against the test hook, with
   no game: tests/online_flow_test.py writes <work>\data\forzamp\online.ini, sets INFINITY_LAUNCHER=1 and serves a fake
   Identity Provider and a fake ForzaMP server on 127.0.0.1.

   online_flow_test.exe <dll> <work> <mode> <seconds>
   loads the hook, runs the start as runtime.c does (fi_cfg_load of <work>), then:
   - a watcher thread asks POST /local/v1/seat (in-process) every 100 ms from the start and prints each change of its answer:
     "seat t=<unix ms> status=<s> state=<state> grant=<grantId> position=<n>" (never the key);
   - the launch thread starts (launch.c's handshake on the same in-process answer); "first.*" is the session after it;
   - "game": the game's first identity request (account.c's wait) right after the start: "account_wait_ms";
   - "flow": the other local API routes once (lobby intent, moved, friends, toasts, a wrong method), each "route.<name>=<status>"
     with "ms" for the toasts' 404; the game state {"game":"fh2","mode":"freeroam"} posted every 200 ms;
   - every mode then runs for <seconds>; "after.*" is the session then; "flow" ends the online session (fi_online_end). */
#include <windows.h>
#include <stdio.h>
#include <string.h>

typedef int (*LoadFn)(const wchar_t *);
typedef void (*LogToFn)(const wchar_t *);
typedef int (*StartFn)(const wchar_t *);
typedef int (*WaitFn)(unsigned);
typedef void (*StateFn)(char *, unsigned);
typedef unsigned (*SendFn)(const wchar_t *, const wchar_t *, const char *, char *, unsigned);
typedef void (*VoidFn)(void);

static SendFn send_fn;
static volatile LONG stop_watch;
static CRITICAL_SECTION print_lock;

static FARPROC need(HMODULE dll, const char *name) {
    FARPROC f = GetProcAddress(dll, name);
    if (!f) {
        printf("missing=%s\n", name);
        fflush(stdout);
        ExitProcess(3);
    }
    return f;
}

static unsigned long long unix_ms(void) {
    FILETIME now;
    GetSystemTimeAsFileTime(&now);
    return (((unsigned long long)now.dwHighDateTime << 32 | now.dwLowDateTime) / 10000ull) - 11644473600000ull;
}

/* The string value of "key" in `json` into `out` ("" when absent or null). */
static void field(const char *json, const char *key, char *out, size_t cap) {
    char needle[64];
    out[0] = 0;
    snprintf(needle, sizeof(needle), "\"%s\":", key);
    const char *at = strstr(json, needle);
    if (!at) return;
    at += strlen(needle);
    size_t n = 0;
    if (*at == '"') {
        ++at;
        while (at[n] && at[n] != '"' && n + 1 < cap) ++n;
    } else {
        while (at[n] && at[n] != ',' && at[n] != '}' && n + 1 < cap) ++n;
    }
    memcpy(out, at, n);
    out[n] = 0;
}

static void say(const char *line) {
    EnterCriticalSection(&print_lock);
    fputs(line, stdout);
    fflush(stdout);
    LeaveCriticalSection(&print_lock);
}

static DWORD WINAPI watch(void *unused) {
    (void)unused;
    static char answer[16384], last[256];
    char line[512], state[32], grant[64], position[16], key[160];
    while (!stop_watch) {
        unsigned status = send_fn(L"POST", L"/local/v1/seat", 0, answer, sizeof(answer));
        field(answer, "state", state, sizeof(state));
        field(answer, "grantId", grant, sizeof(grant));
        field(answer, "position", position, sizeof(position));
        field(answer, "sessionKey", key, sizeof(key));
        char now[256];
        snprintf(now, sizeof(now), "%u %s %s %s %d", status, state, grant, position, key[0] != 0);
        if (strcmp(now, last)) {
            strcpy(last, now);
            snprintf(line, sizeof(line), "seat t=%llu status=%u state=%s grant=%s position=%s key=%d\n", unix_ms(), status, state,
                     grant, position, key[0] != 0);
            say(line);
        }
        Sleep(100);
    }
    return 0;
}

static void state(StateFn fn, const char *label) {
    static char text[4096];
    char line[512];
    fn(text, sizeof(text));
    for (char *at = text, *end; *at; at = end + 1) {
        end = strchr(at, '\n');
        if (!end) break;
        *end = 0;
        if (!strncmp(at, "token=", 6)) { /* the session key: only whether it is the expected one (the test compares) */
            snprintf(line, sizeof(line), "%s.token_len=%u\n", label, (unsigned)strlen(at + 6));
            say(line);
            snprintf(line, sizeof(line), "%s.token=%s\n", label, at + 6);
        } else {
            snprintf(line, sizeof(line), "%s.%s\n", label, at);
        }
        say(line);
    }
}

static void route(const char *name, const wchar_t *method, const wchar_t *path, const char *body) {
    static char answer[4096];
    char line[600];
    unsigned long long at = GetTickCount64();
    unsigned status = send_fn(method, path, body, answer, sizeof(answer));
    snprintf(line, sizeof(line), "route.%s=%u\nroute.%s.ms=%llu\nroute.%s.body=%s\n", name, status, name, GetTickCount64() - at,
             name, answer);
    say(line);
}

int wmain(int argc, wchar_t **argv) {
    if (argc != 5) return 2;
    InitializeCriticalSection(&print_lock);
    HMODULE dll = LoadLibraryW(argv[1]);
    if (!dll) {
        printf("load_error=%lu\n", GetLastError());
        return 3;
    }
    ((LogToFn)(void *)need(dll, "Fh2TestLogTo"))(argv[2]);
    char line[256];
    snprintf(line, sizeof(line), "cfg=%d\n", ((LoadFn)(void *)need(dll, "Fh2TestV4Load"))(argv[2]));
    say(line);
    /* every session writes the game's Azimuth save row before it goes online (OD-239 8): a synthetic FH2 image, as in
       tests/v4_launch_test.c */
    snprintf(line, sizeof(line), "save_image=%d\n", ((int (*)(int))(void *)need(dll, "Fh2TestAzimuthSaveImage"))(0));
    say(line);
    send_fn = (SendFn)(void *)need(dll, "Fh2TestLapiSend");
    StateFn state_fn = (StateFn)(void *)need(dll, "Fh2TestLaunchState");
    HANDLE watcher = CreateThread(0, 0, watch, 0, 0, 0);
    /* "game": the game's first identity request right after the start, as the LocalUser getters make it (account.c) */
    int game = !wcscmp(argv[3], L"game");
    if (game) ((VoidFn)(void *)need(dll, "Fh2TestAccountArm"))();
    snprintf(line, sizeof(line), "started=%d\n", ((StartFn)(void *)need(dll, "Fh2TestLaunchStart"))(argv[2]));
    say(line);
    if (game) {
        snprintf(line, sizeof(line), "account_wait_ms=%u\n", ((unsigned (*)(void))(void *)need(dll, "Fh2TestAccountWait"))());
        say(line);
    }
    snprintf(line, sizeof(line), "wait=%d\n", ((WaitFn)(void *)need(dll, "Fh2TestLaunchWait"))(12000));
    say(line);
    state(state_fn, "first");
    int flow = !wcscmp(argv[3], L"flow");
    if (flow) {
        route("intent", L"GET", L"/local/v1/lobby/intent?wait=0&seq=0", 0);
        route("intent_bad", L"GET", L"/local/v1/lobby/intent?wait=x&seq=0", 0);
        route("moved", L"POST", L"/local/v1/lobby/moved", "{\"seq\":1,\"ok\":true,\"reason\":\"started\"}");
        route("moved_bad", L"POST", L"/local/v1/lobby/moved", "{\"seq\":1}");
        route("friends", L"GET", L"/local/v1/friends", 0);
        route("toasts", L"GET", L"/local/v1/toasts?wait=10&seq=0", 0);
        route("overlay", L"GET", L"/local/v1/overlay/view?wait=10", 0);
        route("seat_get", L"GET", L"/local/v1/seat", 0);
        route("state_bad", L"POST", L"/local/v1/game/state", "{\"mode\":\"freeroam\"}");
    }
    unsigned seconds = (unsigned)_wtoi(argv[4]);
    unsigned long long until = GetTickCount64() + seconds * 1000ull;
    while (GetTickCount64() < until) {
        if (flow) {
            static char answer[256];
            send_fn(L"POST", L"/local/v1/game/state", "{\"game\":\"fh2\",\"loaded\":true,\"mode\":\"freeroam\"}", answer, sizeof(answer));
        }
        Sleep(200);
    }
    state(state_fn, "after");
    InterlockedExchange(&stop_watch, 1);
    WaitForSingleObject(watcher, 2000);
    if (flow) {
        ((VoidFn)(void *)need(dll, "Fh2TestOnlineEnd"))();
        say("ended=1\n");
        static char answer[1024];
        snprintf(line, sizeof(line), "seat_after_end=%u\n", send_fn(L"POST", L"/local/v1/seat", 0, answer, sizeof(answer)));
        say(line);
    }
    fflush(stdout);
    ExitProcess(0);
}
