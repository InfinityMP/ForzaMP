/* src/forzamp/freeroam/session_ready.h (W7b, OD-206, CR-S99 4, lobby spec 11.3-11.4; 4.0 H8, CR-S174): one part of a lobby intent's
   gameSession {scid, templateName, name} as launch.c takes it for the game's GameSessionReady, and the results. */
#include "../src/core/forzamp_base.h"
#include "../src/forzamp/freeroam/session_ready.h"
#include <stdio.h>
#include <string.h>

static int failures;
#define CHECK(condition)                                        \
    do {                                                        \
        if (!(condition)) {                                     \
            printf("FAILED line %d: %s\n", __LINE__, #condition); \
            ++failures;                                         \
        }                                                       \
    } while (0)

static int part(const char *text, char *out) {
    return fi_session_ready_part(text, strlen(text), out);
}

int main(void) {
    char out[FI_SESSION_READY_PART + 1];

    /* FM5's real reference (CR-S99 2): the SCID, defaultTemplate_qos and a GUID name; the part is not NUL-terminated */
    CHECK(part("a72e0e3d-ce31-4ae0-89b8-741c625ab197", out) && !strcmp(out, "a72e0e3d-ce31-4ae0-89b8-741c625ab197"));
    CHECK(part("defaultTemplate_qos", out) && !strcmp(out, "defaultTemplate_qos"));
    CHECK(fi_session_ready_part("6A1B2C3D-0000-4000-8000-000000000001\",\"x", 36, out) &&
          !strcmp(out, "6A1B2C3D-0000-4000-8000-000000000001"));
    CHECK(part("a.b_c-D9", out) && !strcmp(out, "a.b_c-D9"));

    /* 128 characters is the most a part may have; 129 is refused */
    char longest[130];
    memset(longest, 'a', 129);
    longest[128] = 0;
    CHECK(part(longest, out) && strlen(out) == 128);
    longest[128] = 'a';
    longest[129] = 0;
    CHECK(!part(longest, out) && out[0] == 0);

    /* empty, none, or a character outside [A-Za-z0-9._-]: refused, and nothing of it is kept */
    CHECK(!part("", out) && out[0] == 0);
    CHECK(!fi_session_ready_part(0, 4, out) && out[0] == 0);
    CHECK(!part("t/x", out) && out[0] == 0);
    CHECK(!part("n x", out) && out[0] == 0);
    CHECK(!part("n\"", out) && out[0] == 0);
    CHECK(!part("n\\u0041", out) && out[0] == 0);
    CHECK(!part("caf\xc3\xa9", out) && out[0] == 0);

    CHECK(FI_SESSION_READY_INVOKED == 0 && FI_SESSION_READY_NO_DELEGATE == 1 && FI_SESSION_READY_NO_REFERENCE == 2 &&
          FI_SESSION_READY_FAILED == 3);

    printf(failures ? "session_ready_test: %d failed\n" : "session_ready_test: ok\n", failures);
    return failures != 0;
}