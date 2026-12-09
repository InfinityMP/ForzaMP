/* ForzaMP hook, GPL-3.0-or-later (see LICENSE).

   Host test for src/games/fh2/race_conn.c (T38b), built for Windows by tests/race_conn_test.py and
   run there or under wine, on a synthetic image (no game): the install refuses an image whose
   NetworkIsOnlineRace load or getter bytes differ, or whose load names another address; with the
   expected bytes every change of the lobby's +0x38 is one line with its names (Undefined, Online, a
   number otherwise), an unchanged value is no line, 70 changes are the first 32 lines then the
   64th; a missing or unreadable lobby (a no-access page) is one note and no crash, and the watch
   resumes when it reads again; the association teardown line carries the value or "unreadable". */
#include <windows.h>
#include <stdio.h>
#include <string.h>

#include "../src/games/fh2/race_conn.c"

int memory_equal(const void *a, const void *b, size_t size) { return memcmp(a, b, size) == 0; }
int memory_read(const void *at, void *out, size_t size) {
    SIZE_T got = 0;
    return at && ReadProcessMemory(GetCurrentProcess(), at, out, size, &got) && got == size;
}
int memory_read_pointer(const void *at, void **out) { return memory_read(at, out, sizeof(*out)) && *out; }

static char test_log[1 << 16];
void log_append(const char *message) { strncat(test_log, message, sizeof(test_log) - strlen(test_log) - 1); }

static int failures;
static void check(int ok, const char *what) {
    printf("  %-74s %s\n", what, ok ? "ok" : "FAIL");
    failures += !ok;
}
static unsigned count(const char *needle) {
    unsigned n = 0;
    for (const char *at = test_log; (at = strstr(at, needle)) != 0; at += strlen(needle)) ++n;
    return n;
}

static unsigned char *image;
static void build_image(void) {
    static const unsigned char load[3] = {0x48, 0x8b, 0x0d};
    static const unsigned char getter[8] = {0x83, 0x79, 0x38, 0x01, 0x0f, 0x94, 0xc0, 0xc3};
    memcpy(image + RC_LOAD_RVA, load, 3);
    int disp = (int)(RC_LOBBY_RVA - (RC_LOAD_RVA + 7));
    memcpy(image + RC_LOAD_RVA + 3, &disp, 4);
    memcpy(image + RC_GETTER_RVA, getter, 8);
}

int main(void) {
    image = VirtualAlloc(0, RC_LOBBY_RVA + 0x1000, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE);
    unsigned char *lobby = VirtualAlloc(0, 0x2000, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE);
    DWORD old;
    VirtualProtect(lobby + 0x1000, 0x1000, PAGE_NOACCESS, &old);
    if (!image || !lobby) return 2;

    printf("install\n");
    build_image();
    check(fi_race_conn_check(image), "the expected bytes: watched");
    image[RC_GETTER_RVA + 3] = 2;
    check(!fi_race_conn_check(image), "another getter: refused");
    build_image();
    int wrong = (int)(RC_LOBBY_RVA + 8 - (RC_LOAD_RVA + 7));
    memcpy(image + RC_LOAD_RVA + 3, &wrong, 4);
    check(!fi_race_conn_check(image), "a load of another address: refused");
    build_image();
    image[RC_LOAD_RVA] = 0x90;
    check(!fi_race_conn_check(image), "another load instruction: refused");
    check(!fi_race_conn_check(0), "no image: refused");
    fi_race_conn_tick();
    fi_race_conn_teardown();
    check(!test_log[0], "before the install: nothing read, no line");
    fi_race_conn_apply(image);
    check(count("RACE: the race connectivity code is not as expected; not watched.") == 1 && !rc_image,
          "an image that differs: one line, not watched");
    rc_installed = 0;
    build_image();
    test_log[0] = 0;
    fi_race_conn_apply(image);
    check(count("RACE: race connectivity watched (read only).") == 1 && rc_image == image, "installed");

    printf("changes\n");
    test_log[0] = 0;
    fi_race_conn_tick();
    check(count("RACE: the race connectivity is not readable now") == 1, "no lobby yet: one note");
    fi_race_conn_tick();
    check(count("not readable") == 1, "and only one");
    void *at = lobby;
    memcpy(image + RC_LOBBY_RVA, &at, 8);
    int value = 1;
    memcpy(lobby + 0x38, &value, 4);
    test_log[0] = 0;
    fi_race_conn_tick();
    check(count("RACE: connectivity - -> Online.") == 1, "the first read: - -> Online");
    fi_race_conn_tick();
    check(count("RACE:") == 1, "unchanged: no line");
    value = 0;
    memcpy(lobby + 0x38, &value, 4);
    fi_race_conn_tick();
    check(count("RACE: connectivity Online -> Undefined.") == 1, "Online -> Undefined");
    value = 2;
    memcpy(lobby + 0x38, &value, 4);
    fi_race_conn_tick();
    check(count("RACE: connectivity Undefined -> 2.") == 1, "another value: its number");
    test_log[0] = 0;
    fi_race_conn_teardown();
    check(count("RACE: connectivity at association teardown = 2.") == 1, "the teardown line");

    printf("unreadable\n");
    at = lobby + 0x1000 - 0x20; /* +0x38 is on the no-access page */
    memcpy(image + RC_LOBBY_RVA, &at, 8);
    test_log[0] = 0;
    fi_race_conn_tick();
    fi_race_conn_teardown();
    check(!count("RACE: connectivity ") || count("teardown = unreadable.") == 1, "an unreadable lobby: no crash");
    check(count("teardown = unreadable.") == 1 && count("not readable now") == 0, "the teardown says so; the note was once");
    at = lobby;
    memcpy(image + RC_LOBBY_RVA, &at, 8);
    value = 1;
    memcpy(lobby + 0x38, &value, 4);
    fi_race_conn_tick();
    check(count("RACE: connectivity 2 -> Online.") == 1, "readable again: watched again");

    printf("bounded\n");
    test_log[0] = 0;
    for (int i = 0; i < 70; ++i) {
        value = i & 1 ? 1 : 0;
        memcpy(lobby + 0x38, &value, 4);
        fi_race_conn_tick();
    }
    /* 4 changes so far; 70 more: lines for changes 5..32 and 64 */
    check(count("RACE: connectivity ") == 29 && count(" (64 changes).") == 1, "the first 32 changes, then 64");

    printf(failures ? "FAILED: %d\n" : "all passed\n", failures);
    return failures != 0;
}
