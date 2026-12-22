/* Host test for src/forzamp/account.c, built for Windows by tests/account_info_test.py and run there or under wine: the
   offline identity's mode (OD-239), and W12: a start without the launcher sets no identity of the hook's and says once that
   online is only through the ForzaMP launcher. The launcher link is a fake. */
#include <windows.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "adapters/forzamp/account.c"
#include "../src/forzamp/offline_identity.c"
#include "../src/forzamp/tier.c"

static char test_log[4096];
void log_append(const char *message) {
    fputs(message, stderr);
    strncat(test_log, message, sizeof(test_log) - strlen(test_log) - 1);
}
size_t text_length(const char *text) {
    return strlen(text);
}
const char *text_find(const char *text, size_t length, const char *needle) {
    size_t n = strlen(needle);
    for (size_t i = 0; i + n <= length; ++i) {
        if (!memcmp(text + i, needle, n)) return text + i;
    }
    return 0;
}
void memory_copy(void *destination, const void *source, size_t size) {
    memmove(destination, source, size);
}
int memory_equal(const void *left, const void *right, size_t size) {
    return !memcmp(left, right, size);
}
int text_equal_ignore_case(const char *left, const char *right) {
    return !_stricmp(left, right);
}
int path_join(wchar_t output[PATH_CAPACITY], const wchar_t *directory, const wchar_t *name) {
    _snwprintf(output, PATH_CAPACITY, L"%ls\\%ls", directory, name);
    return 1;
}
const wchar_t *azimuth_tr(const wchar_t *english) {
    return english;
}
const char *azimuth_tr8(const char *english) {
    return english;
}
const AzimuthOffsets *azimuth_offsets(const unsigned char *base) {
    (void)base;
    return 0;
}
void azimuth_expansions_granted(void) {
}
/* not an Infinity Launcher start (online/online_session.c) */
int fi_online_active(void) {
    return 0;
}
void fi_game_callback_from(const char *where) {
    (void)where;
}
/* W8: the selected game's ops, as FH2's reach account.c (Storm Island) */
static const FiGameOps test_game_ops = {.id = "test", .expansions_granted = azimuth_expansions_granted};
const FiGameOps *fi_game_ops(void) {
    return &test_game_ops;
}
static FiConfig test_config;
/* launch.c: a start without the launcher, but for the cases that play Infinity Launcher's start whose seat did not come */
static int test_protocol;
int fi_launch_protocol(void) {
    return test_protocol;
}
int fi_launch_start(const wchar_t *bin) {
    (void)bin;
    return 0;
}
int fi_launch_late(void) {
    return 1;
}
int fi_launch_live(void) {
    return 0;
}
size_t fi_launch_headers(wchar_t *out, size_t cap) {
    (void)out;
    (void)cap;
    return 0;
}
void fi_launch_notice(unsigned level, const char *utf8) {
    (void)level;
    (void)utf8;
}
/* game_patches.h (OD-239 8): how often an offline identity asked for the Azimuth save rows; `azimuth_save_result` 1 written,
   0 a game with no rows yet (FH3), -1 refused */
static int azimuth_save_calls, azimuth_save_result = 1;
int fi_game_azimuth_save(void) {
    ++azimuth_save_calls;
    return azimuth_save_result;
}

const FiConfig *fi_cfg(void) {
    return &test_config;
}

static int fails;
#define CHECK(c)                                                                                   \
    do {                                                                                           \
        if (!(c)) {                                                                                \
            fprintf(stderr, "FAIL %s:%d: %s\n", __FILE__, __LINE__, #c);                           \
            ++fails;                                                                               \
        }                                                                                          \
    } while (0)

/* OD-239 8 (owner, 2026-12-04): the offline identity (an online start's fallback) asks for the Azimuth save
   rows before the game reads its identity. There is one kind of profile, the player's own Azimuth profile (no modes). */
static int fallback(void) {
    SetEnvironmentVariableW(L"FI_OFFLINE_XUID", L"2533274790395905"); /* 0x9000000000001, the local offline range */
    SetEnvironmentVariableW(L"FI_OFFLINE_GAMERTAG", L"Synthetic1");
    account_active = 0;
    azimuth_save_calls = 0;
    return account_fallback_identity();
}

int main(int argc, char **argv) {
    if (argc > 1 && !strcmp(argv[1], "azimuth-refused")) {
        /* the rows refused: the game ends before it reads a save (account_info_test.py expects 0x46490006) */
        azimuth_save_result = -1;
        fallback();
        return 3; /* not reached */
    }
    if (argc > 1 && !strcmp(argv[1], "infinity-no-identity")) {
        /* Infinity Launcher's start, no seat in time and no profile named, rows that would be refused: never closed, since
           Azimuth's own offline profile needs no rows (account_info_test.py expects exit 0) */
        test_protocol = 1;
        azimuth_save_result = -1;
        account_require_identity();
        return azimuth_save_calls == 0 && account_active == 0 ? 0 : 4;
    }
    /* Infinity Launcher's start whose seat did not come in time (the server full, the place still queued), no profile named:
       never closed; the game plays Azimuth's own offline profile as a start without the launcher does (no rows), says so once */
    test_protocol = 1;
    test_log[0] = 0;
    azimuth_save_calls = 0;
    account_active = 0;
    account_require_identity();
    account_require_identity();
    CHECK(account_active == 0 && azimuth_save_calls == 0 && strstr(test_log, "Azimuth's own offline profile") != 0);
    {
        const char *line = strstr(test_log, "Azimuth's own offline profile");
        CHECK(line && !strstr(line + 1, "Azimuth's own offline profile"));
    }
    test_protocol = 0;
    account_fallback_state = 0;
    /* the identity asks for the rows once */
    CHECK(fallback() == 1 && azimuth_save_calls == 1 && account_active == 1);
    /* a game with no rows: asked, and the identity is set all the same */
    azimuth_save_result = 0;
    CHECK(fallback() == 1 && azimuth_save_calls == 1 && account_active == 1);
    azimuth_save_result = 1;
    /* an identity that is not valid asks for nothing */
    SetEnvironmentVariableW(L"FI_OFFLINE_GAMERTAG", 0);
    account_active = 0;
    azimuth_save_calls = 0;
    CHECK(account_fallback_identity() == 0 && azimuth_save_calls == 0 && account_active == 0);
    SetEnvironmentVariableW(L"FI_OFFLINE_XUID", 0);
    SetEnvironmentVariableW(L"FI_OFFLINE_GAMERTAG", 0);
    account_active = 0;

    /* W12: a start without the launcher (no good online.ini, whatever ForzaMP.cfg says) sets no identity of
       the hook's, so the game plays Azimuth's own offline profile, and says so once */
    test_log[0] = 0;
    test_config.launch = FI_LAUNCH_NONE;
    azimuth_apply_account(L"C:\\synthetic\\data\\bin");
    CHECK(account_active == 0 && account_ready == 1 && !azimuth_account_token() && !azimuth_account_xuid_value());
    {
        const char *line = strstr(test_log, "online only through Infinity Launcher");
        CHECK(line && !strstr(line + 1, "online only through Infinity Launcher"));
        wchar_t header[64] = L"x";
        CHECK(azimuth_account_auth_header(header, 64) == 0 && header[0] == 0);
    }

    printf(fails ? "account_info_test: %d failure(s)\n" : "account_info_test: ok\n", fails);
    return fails != 0;
}
