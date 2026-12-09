/* ForzaMP hook, GPL-3.0-or-later (see LICENSE).

   Runs game requests through the --test hook's network layer (forzamp-test.dll:
   Fh2TestNetSetup, Fh2TestNetLaunchSetup, Fh2TestAccountSession, Fh2TestNetRequest) against the
   test server tests/net_tier_test.py runs on 127.0.0.1, and prints what the game would get. Built for
   Windows. Usage: net_tier_test.exe <forzamp-test.dll> <server> <cases file>
   Each line of the cases file: the profile "tier,session" (tier free|vip, display only per OD-140;
   session live, expired or offline: a launcher-ticket start (fi_launch_protocol) whose
   session is live, ONLINE with its token past its deadline, or ended offline at the handshake; the ticket's XUID is
   2533274790395904 and its session token fi-test-session-token), method,
   URL, and the headers joined by '|', tab-separated. Output: one line per case,
   "<status> <body size> <first body bytes in hex>". */
#include <windows.h>
#include <stdio.h>
#include <string.h>

typedef int (*SetupFn)(const wchar_t *);
typedef void (*SessionFn)(int);
typedef unsigned (*RequestFn)(const wchar_t *, const wchar_t *, const wchar_t *, unsigned char *, unsigned,
                              unsigned *);
typedef int (*LaunchSetupFn)(const char *, const char *, const char *, int);
typedef void (*LogHereFn)(void);
typedef int (*LaunchSetupFn)(const char *, const char *, const char *, int);
typedef void (*LogHereFn)(void);

static void widen(const char *in, wchar_t *out, int cap) {
    int n = MultiByteToWideChar(CP_UTF8, 0, in, -1, out, cap);
    out[n > 0 ? n - 1 : 0] = 0;
}

int main(int argc, char **argv) {
    if (argc != 4) {
        return 2;
    }
    HMODULE dll = LoadLibraryA(argv[1]);
    SetupFn setup = dll ? (SetupFn)(uintptr_t)GetProcAddress(dll, "Fh2TestNetSetup") : 0;
    SessionFn session = dll ? (SessionFn)(uintptr_t)GetProcAddress(dll, "Fh2TestAccountSession") : 0;
    RequestFn request = dll ? (RequestFn)(uintptr_t)GetProcAddress(dll, "Fh2TestNetRequest") : 0;
    LaunchSetupFn launch = dll ? (LaunchSetupFn)(uintptr_t)GetProcAddress(dll, "Fh2TestNetLaunchSetup") : 0;
    LogHereFn log_here = dll ? (LogHereFn)(uintptr_t)GetProcAddress(dll, "Fh2TestLogHere") : 0;
    if (!setup || !session || !request || !launch || !log_here) {
        printf("the test DLL has no network test entry points\n");
        return 1;
    }
    static wchar_t server[256], method[16], url[1024], headers[2048];
    widen(argv[2], server, 256);
    log_here(); /* forzamp.log in the working folder: the launcher session's livery lines */
    if (!setup(server)) {
        printf("NetMode is not Proxy\n");
        return 1;
    }
    char current[8] = "";
    FILE *cases = fopen(argv[3], "rb");
    static char line[4096];
    while (cases && fgets(line, sizeof(line), cases)) {
        line[strcspn(line, "\r\n")] = 0;
        char *fields[4] = {line, 0, 0, 0};
        for (int i = 1; i < 4; ++i) {
            char *tab = fields[i - 1] ? strchr(fields[i - 1], '\t') : 0;
            if (tab) {
                *tab = 0;
                fields[i] = tab + 1;
            }
        }
        if (!fields[2]) {
            continue;
        }
        char tier[8] = {0}, mode[8] = {0};
        if (sscanf(fields[0], "%7[a-z],%7[a-z]", tier, mode) != 2) {
            printf("a case's profile does not parse: %s\n", fields[0]);
            return 1;
        }
        if (strcmp(mode, current)) {
            int state = !strcmp(mode, "live") ? 1 : !strcmp(mode, "expired") ? 2 : !strcmp(mode, "offline") ? 0 : -1;
            int ok = state >= 0 && launch(argv[2], "fi-test-session-token", "2533274790395904", state);
            if (!ok) {
                printf("the %s session could not be set up\n", mode);
                return 1;
            }
            memcpy(current, mode, sizeof(current));
        }
        session(!strcmp(tier, "free") ? 1 : 0);
        widen(fields[1], method, 16);
        widen(fields[2], url, 1024);
        widen(fields[3] ? fields[3] : "", headers, 2048);
        unsigned char body[16];
        unsigned size = 0, status;
        status = request(method, url, headers, body, sizeof(body), &size);
        printf("%u %u ", status, size);
        for (unsigned i = 0; i < size && i < sizeof(body); ++i) {
            printf("%02x", body[i]);
        }
        printf("\n");
        fflush(stdout);
    }
    return 0;
}
