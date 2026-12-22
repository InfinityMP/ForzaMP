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
   - "hold": "game", then every notice toast once as it first shows: "toast t=<unix ms> id=<id> kind=<kind> title=<title>";
   - "flow": the other local API routes once (lobby intent, moved, friends, toasts, a wrong method), each "route.<name>=<status>"
     with "ms" (the toasts and the page answer at once when no seq is the current one);
   - "overlay": the overlay's routes in a script (docs/contracts/MOD_OVERLAY.md): the page and the toasts, a PIN join and its move
     intent, invites sent (one carried by the Identity Provider, one whose carry fails), an invite accepted, the leave, a long poll
     woken by a change, eight threads at once; each answer also in <work>\<name>.json; the game state {"game":"fh2","mode":"freeroam"} posted every 200 ms;
   - every mode then runs for <seconds>; "after.*" is the session then; "flow" ends the online session (fi_online_end). */
#include <windows.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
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

static const wchar_t *work_dir;

/* One local API request: "route.<name>=<status>", ".ms", ".body" (cut) printed, and the whole answer written to
   <work>\<name>.json for the test to read. Any thread. */
static unsigned route(const char *name, const wchar_t *method, const wchar_t *path, const char *body) {
    char *answer = (char *)HeapAlloc(GetProcessHeap(), HEAP_ZERO_MEMORY, 262144);
    char line[600];
    if (!answer) return 0;
    unsigned long long at = GetTickCount64();
    unsigned status = send_fn(method, path, body, answer, 262144);
    snprintf(line, sizeof(line), "route.%s=%u\nroute.%s.ms=%llu\nroute.%s.body=%.300s\n", name, status, name,
             GetTickCount64() - at, name, answer);
    say(line);
    wchar_t file[MAX_PATH];
    swprintf(file, MAX_PATH, L"%ls\\%hs.json", work_dir, name);
    HANDLE f = CreateFileW(file, GENERIC_WRITE, FILE_SHARE_READ, 0, CREATE_ALWAYS, 0, 0);
    if (f != INVALID_HANDLE_VALUE) {
        DWORD wrote = 0;
        WriteFile(f, answer, (DWORD)strlen(answer), &wrote, 0);
        CloseHandle(f);
    }
    HeapFree(GetProcessHeap(), 0, answer);
    return status;
}

/* The number after "seq": in <work>\<name>.json (0 none). */
static unsigned long long seq_of(const char *name) {
    wchar_t file[MAX_PATH];
    char text[512] = {0};
    swprintf(file, MAX_PATH, L"%ls\\%hs.json", work_dir, name);
    HANDLE f = CreateFileW(file, GENERIC_READ, FILE_SHARE_READ, 0, OPEN_EXISTING, 0, 0);
    if (f == INVALID_HANDLE_VALUE) return 0;
    DWORD got = 0;
    ReadFile(f, text, sizeof(text) - 1, &got, 0);
    CloseHandle(f);
    const char *at = strstr(text, "\"seq\":");
    return at ? strtoull(at + 6, 0, 10) : 0;
}

/* "overlay": many threads asking the page and the toasts at once (fi_online_local is shared by the overlay's threads). */
static volatile LONG stress_bad, stress_done;
static DWORD WINAPI stress(void *which) {
    char *answer = (char *)HeapAlloc(GetProcessHeap(), 0, 262144);
    for (int i = 0; answer && i < 40; ++i) {
        unsigned status = send_fn(L"GET", which ? L"/local/v1/toasts" : L"/local/v1/overlay/view", 0, answer, 262144);
        if (status != 200 || !strstr(answer, "\"seq\":")) InterlockedIncrement(&stress_bad);
    }
    if (answer) HeapFree(GetProcessHeap(), 0, answer);
    InterlockedIncrement(&stress_done);
    return 0;
}

/* "overlay": a toasts long poll on the current seq, timed (the dismiss of a notice must wake it). */
static unsigned long long poll_seq;
static DWORD WINAPI toasts_poll(void *unused) {
    (void)unused;
    wchar_t path[96];
    swprintf(path, 96, L"/local/v1/toasts?wait=8&seq=%llu", poll_seq);
    route("toasts_wake", L"GET", path, 0);
    return 0;
}

/* The id of the first notice toast ("n<k>") in <work>\<name>.json into `out` ("" none). */
static void notice_of(const char *name, char *out, size_t cap) {
    wchar_t file[MAX_PATH];
    static char text[65536];
    out[0] = 0;
    swprintf(file, MAX_PATH, L"%ls\\%hs.json", work_dir, name);
    HANDLE f = CreateFileW(file, GENERIC_READ, FILE_SHARE_READ, 0, OPEN_EXISTING, 0, 0);
    if (f == INVALID_HANDLE_VALUE) return;
    DWORD got = 0;
    memset(text, 0, sizeof(text));
    ReadFile(f, text, sizeof(text) - 1, &got, 0);
    CloseHandle(f);
    const char *at = strstr(text, "\"id\":\"n");
    if (!at) return;
    at += 6;
    size_t n = 0;
    while (at[n] && at[n] != '"' && n + 1 < cap) ++n;
    memcpy(out, at, n);
    out[n] = 0;
}

/* Until the view's busy list is empty (the overlay's workers done), at most 12 s. */
static void wait_idle(void) {
    char *answer = (char *)HeapAlloc(GetProcessHeap(), 0, 262144);
    for (int i = 0; answer && i < 120; ++i) {
        if (send_fn(L"GET", L"/local/v1/overlay/view", 0, answer, 262144) == 200 && strstr(answer, "\"busy\":[]")) break;
        Sleep(100);
    }
    if (answer) HeapFree(GetProcessHeap(), 0, answer);
}

/* "hold": each notice toast the first time it shows, "toast t=<unix ms> id=<id> kind=<kind> title=<title>". */
static void print_new_toasts(void) {
    static char answer[65536], seen[64][16];
    static unsigned seen_count;
    char line[700], id[16], kind[16], title[400];
    if (send_fn(L"GET", L"/local/v1/toasts", 0, answer, sizeof(answer)) != 200) return;
    for (const char *at = strstr(answer, "{\"id\":\"n"); at; at = strstr(at + 1, "{\"id\":\"n")) {
        field(at, "id", id, sizeof(id));
        unsigned i = 0;
        while (i < seen_count && strcmp(seen[i], id)) ++i;
        if (i < seen_count || seen_count == 64) continue;
        strcpy(seen[seen_count++], id);
        field(at, "kind", kind, sizeof(kind));
        field(at, "title", title, sizeof(title));
        snprintf(line, sizeof(line), "toast t=%llu id=%s kind=%s title=%s\n", unix_ms(), id, kind, title);
        say(line);
    }
}

static void overlay_script(void) {
    char line[256];
    Sleep(1500); /* the roster's first answer */
    route("view0", L"GET", L"/local/v1/overlay/view", 0);
    route("toasts0", L"GET", L"/local/v1/toasts", 0);
    Sleep(2500); /* the friends list, the inbox and the invitations from elsewhere */
    route("view1", L"GET", L"/local/v1/overlay/view", 0);
    route("toasts1", L"GET", L"/local/v1/toasts", 0);
    route("intent0", L"GET", L"/local/v1/lobby/intent?wait=0&seq=0", 0);
    route("pin_bad", L"POST", L"/local/v1/overlay/action", "{\"action\":\"joinPin\",\"args\":{\"pin\":\"12345\"}}");
    route("pin_unknown", L"POST", L"/local/v1/overlay/action", "{\"action\":\"joinPin\",\"args\":{\"pin\":\"000000\"}}");
    wait_idle();
    route("toasts_pin", L"GET", L"/local/v1/toasts", 0); /* the refusal: a warning notice */
    route("pin_ok", L"POST", L"/local/v1/overlay/action", "{\"action\":\"joinPin\",\"args\":{\"pin\":\"123456\"}}");
    route("intent1", L"GET", L"/local/v1/lobby/intent?wait=2&seq=0", 0);
    route("moved1", L"POST", L"/local/v1/lobby/moved", "{\"seq\":1,\"ok\":true,\"reason\":\"started\"}");
    route("moved1_again", L"POST", L"/local/v1/lobby/moved", "{\"seq\":1,\"ok\":true,\"reason\":\"started\"}");
    Sleep(1500); /* the roster shows the private lobby */
    route("view2", L"GET", L"/local/v1/overlay/view", 0);
    {
        wchar_t path[96];
        swprintf(path, 96, L"/local/v1/overlay/view?wait=3&seq=%llu", seq_of("view2"));
        route("view_wait", L"GET", path, 0);
    }
    /* a slow invite send (4 s on the server) does not hold back a show, nor a toast's action */
    route("invite_slow", L"POST", L"/local/v1/overlay/action", "{\"action\":\"invite\",\"args\":{\"name\":\"FriendSlow\"}}");
    route("invite_slow_again", L"POST", L"/local/v1/overlay/action", "{\"action\":\"invite\",\"args\":{\"name\":\"FriendSlow\"}}");
    route("show_during", L"POST", L"/local/v1/overlay/action", "{\"action\":\"show\",\"args\":{\"pane\":\"lobby\"}}");
    route("hide_during", L"POST", L"/local/v1/overlay/action", "{\"action\":\"show\",\"args\":{\"pane\":\"\"}}");
    route("view_during", L"GET", L"/local/v1/overlay/view", 0);
    wait_idle();
    route("invite_away", L"POST", L"/local/v1/overlay/action", "{\"action\":\"invite\",\"args\":{\"name\":\"FriendAway\"}}");
    wait_idle();
    route("invite_fail", L"POST", L"/local/v1/overlay/action", "{\"action\":\"invite\",\"args\":{\"name\":\"FriendFail\"}}");
    wait_idle();
    route("invite_stranger", L"POST", L"/local/v1/overlay/action", "{\"action\":\"invite\",\"args\":{\"name\":\"Stranger9\"}}");
    route("create", L"POST", L"/local/v1/overlay/action", "{\"action\":\"createLobby\",\"args\":{}}");
    route("show", L"POST", L"/local/v1/overlay/action", "{\"action\":\"show\",\"args\":{\"pane\":\"lobby\"}}");
    route("toasts_open", L"GET", L"/local/v1/toasts", 0); /* the invite toasts hide while the page is open */
    route("hide", L"POST", L"/local/v1/overlay/action", "{\"action\":\"show\",\"args\":{\"pane\":\"\"}}");
    route("toasts2", L"GET", L"/local/v1/toasts", 0);
    /* a long poll wakes when what is shown changes: a notice dismissed */
    {
        char id[16];
        wchar_t path[96];
        notice_of("toasts2", id, sizeof(id));
        poll_seq = seq_of("toasts2");
        HANDLE poller = CreateThread(0, 0, toasts_poll, 0, 0, 0);
        Sleep(400);
        swprintf(path, 96, L"/local/v1/toasts/%hs/action", id);
        route("dismiss", L"POST", path, "{\"action\":\"dismiss\"}");
        WaitForSingleObject(poller, 10000);
        CloseHandle(poller);
    }
    /* an accept the server could not take for a while: the invite stays; a decline that failed once, then went */
    route("accept_flaky", L"POST", L"/local/v1/toasts/inv-flaky/action", "{\"action\":\"accept\"}");
    route("toasts_flaky", L"GET", L"/local/v1/toasts", 0);
    route("decline_flaky1", L"POST", L"/local/v1/toasts/inv-flaky/action", "{\"action\":\"decline\"}");
    route("decline_flaky2", L"POST", L"/local/v1/toasts/inv-flaky/action", "{\"action\":\"decline\"}");
    /* an accept the server refused for good: its code's words, the invite gone */
    route("accept_closed", L"POST", L"/local/v1/toasts/inv-closed/action", "{\"action\":\"accept\"}");
    route("toasts_closed", L"GET", L"/local/v1/toasts", 0);
    route("toast_long", L"POST",
          L"/local/v1/toasts/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa/action", "{\"action\":\"decline\"}");
    route("toast_gone", L"POST", L"/local/v1/toasts/no-such-invite/action", "{\"action\":\"decline\"}");
    route("toast_bad", L"POST", L"/local/v1/toasts/inv-1/action", "{\"action\":\"maybe\"}");
    route("accept", L"POST", L"/local/v1/toasts/inv-1/action", "{\"action\":\"accept\"}");
    route("intent2", L"GET", L"/local/v1/lobby/intent?wait=2&seq=1", 0);
    route("leave", L"POST", L"/local/v1/overlay/action", "{\"action\":\"leaveLobby\"}");
    route("intent3", L"GET", L"/local/v1/lobby/intent?wait=4&seq=2", 0);
    wait_idle();
    /* several threads at once */
    HANDLE threads[8];
    for (int i = 0; i < 8; ++i) threads[i] = CreateThread(0, 0, stress, (void *)(intptr_t)(i & 1), 0, 0);
    WaitForMultipleObjects(8, threads, TRUE, 60000);
    for (int i = 0; i < 8; ++i) CloseHandle(threads[i]);
    snprintf(line, sizeof(line), "stress.done=%ld\nstress.bad=%ld\n", stress_done, stress_bad);
    say(line);
}

int wmain(int argc, wchar_t **argv) {
    if (argc != 5) return 2;
    InitializeCriticalSection(&print_lock);
    work_dir = argv[2];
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
    int hold = !wcscmp(argv[3], L"hold"); /* "game", then the notice toasts while the queue place is held */
    int game = !wcscmp(argv[3], L"game") || hold;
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
    if (!wcscmp(argv[3], L"overlay")) overlay_script();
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
        if (hold) print_new_toasts();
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
