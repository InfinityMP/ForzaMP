/* ForzaMP hook, GPL-3.0-or-later (see LICENSE).

   Runs src/forzamp/cfg.c as the hook does at start, on the folders given on the command line
   (the Azimuth folder and its data\bin), and prints what it read: the [hook] values, then
   [relay], then the CFG: lines the log would get. Built for Windows by tests/cfg_test.py, which
   sets the files up first and checks them after. */
#include <stdio.h>
#include <string.h>
#include <wchar.h>

#include "adapters/forzamp/cfg.c"
/* 4.0: lapi.c reads data\forzamp\forzamp.toml; these starts have none (no launcher session file) */
int fi_lapi_load(const wchar_t *root) {
    (void)root;
    return GetEnvironmentVariableW(L"CFG_TEST_TOML", 0, 0) != 0; /* tests/cfg_test.py: "a forzamp.toml is there" */
}
/* Infinity Launcher's start (online/online_ini.c, tests/online_ini_test.py): CFG_TEST_ONLINE=ok a good online.ini,
   =bad INFINITY_LAUNCHER=1 with a bad one, unset none */
int fi_online_load(const wchar_t *root, const char **why) {
    wchar_t mode[8];
    DWORD n = GetEnvironmentVariableW(L"CFG_TEST_ONLINE", mode, 8);
    (void)root;
    *why = n == 3 && !wcscmp(mode, L"bad") ? "online.ini has no pin" : "";
    return n == 2 && !wcscmp(mode, L"ok");
}

static char logged[8192];
void log_append(const char *message) {
    strncat(logged, message, sizeof(logged) - strlen(logged) - 1);
}
size_t text_length(const char *text) {
    return strlen(text);
}
void memory_copy(void *destination, const void *source, size_t size) {
    memmove(destination, source, size);
}
int memory_equal(const void *left, const void *right, size_t size) {
    return !memcmp(left, right, size);
}
int path_join(wchar_t output[PATH_CAPACITY], const wchar_t *directory, const wchar_t *name) {
    return swprintf(output, PATH_CAPACITY, L"%ls\\%ls", directory, name) > 0;
}

int wmain(int count, wchar_t **arguments) {
    if (count != 3) {
        return 2;
    }
    fi_cfg_load(arguments[1], arguments[2]);
    const FiConfig *c = fi_cfg();
    printf("NetMode=%d\nServer=%ls\nAutoUpdate=%d\nFreeRoam=%d\nFreeRoamWorld=%ls\n"
           "CarState=%d\nLanguage=%d\nLog=%d\nEncoding=%d\nHasHook=%d\n",
           c->net_mode, c->server, c->auto_update, c->freeroam, c->freeroam_world, c->carstate,
           c->language, c->log, c->encoding, c->has_hook_section);

    printf("Launch=%d\nLaunchNonce=", c->launch);
    for (int i = 0; i < 16; ++i) {
        printf("%02x", c->launch_nonce[i]);
    }
    printf("\n");
    fi_cfg_flush_log();
    fputs("--- log\n", stdout);
    fputs(logged, stdout);
    return 0;
}
