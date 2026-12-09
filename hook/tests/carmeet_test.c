/* ForzaMP hook, GPL-3.0-or-later (see LICENSE).

   Host test for src/games/fh2/carmeet.c, built for Windows by tests/carmeet_test.py and run there
   or under wine. A synthetic image stands in for the game: at the RVAs the hook uses it has
   SetSession's prologue, the CarMeetSynced getter, the online car meet test and the synced
   invitation's holder. Checked: both changes are made only on the expected bytes; a car meet
   joiner's lobby type follows the invitation (free roam 1 -> 2, Road Trip 2 -> 1); any other
   lobby type, or no invitation, is left alone; the game's own SetSession always runs; an offer of
   the current session is followed (its jnz becomes jmp, nothing else changes). */
#include <windows.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "../src/games/fh2/carmeet.c"
#include "../src/forzamp/carmeet_ticket.c"
#include "../src/core/detour.c"

static char test_log[4096];
void log_append(const char *message) {
    strncat(test_log, message, sizeof(test_log) - strlen(test_log) - 1);
}
void memory_copy(void *destination, const void *source, size_t size) {
    memmove(destination, source, size);
}
int memory_equal(const void *left, const void *right, size_t size) {
    return !memcmp(left, right, size);
}
int memory_read(const void *address, void *output, size_t size) {
    if (!address) return 0;
    memcpy(output, address, size);
    return 1;
}
int memory_read_pointer(const void *address, void **value) {
    return memory_read(address, value, sizeof(*value)) && *value;
}
size_t text_length(const char *text) {
    return strlen(text);
}
const char *text_find(const char *text, size_t length, const char *needle) {
    size_t n = strlen(needle);
    for (size_t i = 0; n <= length && i <= length - n; ++i) {
        if (!memcmp(text + i, needle, n)) return text + i;
    }
    return NULL;
}

static int failures;
static void check(int ok, const char *what) {
    printf("  %-66s %s\n", what, ok ? "ok" : "FAIL");
    failures += !ok;
}

static unsigned char test_invite;
static unsigned char test_get_invite(void *synced) {
    (void)synced;
    return test_invite;
}
static int test_original_calls;
static void test_original(void *requester, void **session) {
    (void)requester;
    (void)session;
    ++test_original_calls;
}

typedef struct { void **vtable; } TestSynced;
static void *test_vtable[CM_INVITE_TYPE_SLOT + 1];
static TestSynced test_synced = {test_vtable};
static unsigned char test_holder[0x28];

static unsigned char *test_image(int damaged) {
    unsigned char *image = VirtualAlloc(0, CM_SYNCED_HOLDER_RVA + 0x100, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE);
    memcpy(image + CM_SET_SESSION_RVA, cm_set_session_bytes, sizeof(cm_set_session_bytes));
    memcpy(image + CM_SYNCED_GET_RVA, cm_synced_get_bytes, sizeof(cm_synced_get_bytes));
    memcpy(image + CM_ONLINE_TEST_RVA, cm_online_test_bytes, sizeof(cm_online_test_bytes));
    memcpy(image + CM_SAME_SESSION_RVA, cm_same_session_bytes, sizeof(cm_same_session_bytes));
    if (damaged) {
        image[CM_SET_SESSION_RVA + 3] ^= 0xff;
        image[CM_ONLINE_TEST_RVA + 1] ^= 0xff;
        image[CM_SAME_SESSION_RVA + 5] ^= 0xff;
    }
    void *holder = test_holder, *synced = &test_synced;
    memcpy(image + CM_SYNCED_HOLDER_RVA, &holder, sizeof(holder));
    memcpy(test_holder + 0x20, &synced, sizeof(synced));
    test_vtable[CM_INVITE_TYPE_SLOT] = (void *)(uintptr_t)test_get_invite;
    return image;
}

static int lobby_after(int lobby, unsigned char invite) {
    unsigned char requester[CM_LOBBY_TYPE_OFFSET + 4] = {0};
    void *session = 0;
    memcpy(requester + CM_LOBBY_TYPE_OFFSET, &lobby, sizeof(lobby));
    test_invite = invite;
    int calls = test_original_calls;
    cm_set_session(requester, &session);
    check(test_original_calls == calls + 1, "the game's own SetSession ran");
    memcpy(&lobby, requester + CM_LOBBY_TYPE_OFFSET, sizeof(lobby));
    return lobby;
}

int main(void) {
    unsigned char *image = test_image(0);
    fi_carmeet_apply(image);
    check(image[CM_SET_SESSION_RVA] == 0xff && image[CM_SET_SESSION_RVA + 1] == 0x25, "SetSession jumps to the detour");
    check(image[CM_ONLINE_TEST_RVA + 2] == 0x90 && image[CM_ONLINE_TEST_RVA + 3] == 0x90 &&
              image[CM_ONLINE_TEST_RVA + 4] == 0x40, "the online test's je is two nops, nothing else changed");
    {
        unsigned char expected[sizeof(cm_same_session_bytes)];
        memcpy(expected, cm_same_session_bytes, sizeof(expected));
        expected[2] = 0xeb;
        check(!memcmp(image + CM_SAME_SESSION_RVA, expected, sizeof(expected)), "an equal session's offer: jnz is jmp, nothing else changed");
    }
    check(cm_set_session_original != 0 && !memcmp((void *)(uintptr_t)cm_set_session_original, cm_set_session_bytes, 15),
          "the trampoline starts with SetSession's own prologue");
    cm_set_session_original = test_original;
    check(lobby_after(3, 1) == 2, "a car meet joiner of a free roam invitation: lobby type 2");
    check(lobby_after(3, 2) == 1, "a car meet joiner of a Road Trip invitation: lobby type 1");
    check(lobby_after(6, 1) == 2, "the island's car meet (6) as well");
    check(lobby_after(2, 1) == 2 && lobby_after(1, 1) == 1, "a free roam or Road Trip join is left alone");
    check(lobby_after(3, 0) == 3 && lobby_after(3, 3) == 3, "no invitation, or an unknown kind: left alone");

    memset(test_log, 0, sizeof(test_log));
    unsigned char *damaged = test_image(1);
    /* a second image whose bytes are not the expected ones */
    cm_game = 0;
    unsigned char before[sizeof(cm_online_test_bytes)];
    memcpy(before, damaged + CM_ONLINE_TEST_RVA, sizeof(before));
    {
        unsigned char *code = VirtualAlloc(0, 64, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE);
        check(!memory_detour14(damaged + CM_SET_SESSION_RVA, cm_set_session_bytes, 15, (const void *)(uintptr_t)cm_set_session, code),
              "unexpected SetSession bytes: no detour");
        cm_game = damaged;
        check(!cm_patch_online_test() && !memcmp(before, damaged + CM_ONLINE_TEST_RVA, sizeof(before)),
              "unexpected online test bytes: left as is");
        unsigned char same[sizeof(cm_same_session_bytes)];
        memcpy(same, damaged + CM_SAME_SESSION_RVA, sizeof(same));
        check(!cm_patch_same_session() && !memcmp(same, damaged + CM_SAME_SESSION_RVA, sizeof(same)),
              "unexpected found-session check bytes: left as is");
    }
    /* the CarMeet_qos ticket in the log: scalar attributes, never an identifying key or a long text */
    {
        static const char body[] =
            "{\"ticketAttributes\":{\"hopperId\":3,\"Location\":6,\"ParentBucket\":-1,\"NewPlayer\":true,"
            "\"Xuid\":\"2533274900000001\",\"GamertagOwner\":\"Synthetic Tester\",\"SessionName\":\"abc\",\"PlayerId\":\"7\","
            "\"Region\":\"west-eu\",\"Notes\":\"a long text with spaces in it\",\"Tags\":[1,2],\"Nested\":{\"a\":\"b\"}},"
            "\"giveUpDuration\":60,\"ticketSessionRef\":{\"name\":\"S1\"}}";
        memset(test_log, 0, sizeof(test_log));
        fi_carmeet_ticket_log((const unsigned char *)body, sizeof(body) - 1);
        check(!strcmp(test_log, "CARMEET: ticket hopperId=3 Location=6 ParentBucket=-1 NewPlayer=true Region=\"west-eu\" "
                                "Notes=<text> Tags=[..] Nested={..} giveUpDuration=60\r\n"),
              "the ticket's attributes logged without identity");
        memset(test_log, 0, sizeof(test_log));
        fi_carmeet_ticket_log((const unsigned char *)"{\"x\":1}", 7);
        check(!strcmp(test_log, "CARMEET: ticket without ticketAttributes\r\n"), "no ticketAttributes: said so");
        memset(test_log, 0, sizeof(test_log));
        fi_carmeet_ticket_log((const unsigned char *)"{\"ticketAttributes\":{\"a\":1,\"b\":\"unterminated", 40);
        check(strstr(test_log, "CARMEET: ticket a=1") == test_log && strlen(test_log) < 480, "a cut body: bounded");
        memset(test_log, 0, sizeof(test_log));
        fi_carmeet_ticket_log(0, 0);
        check(!strcmp(test_log, "CARMEET: ticket without ticketAttributes\r\n"), "no body: said so");
        char big[4096];
        size_t n = 0;
        n += (size_t)sprintf(big + n, "{\"ticketAttributes\":{");
        for (int i = 0; i < 60; ++i) n += (size_t)sprintf(big + n, "%s\"Attribute%02d\":%d", i ? "," : "", i, 123456 + i);
        n += (size_t)sprintf(big + n, "}}");
        memset(test_log, 0, sizeof(test_log));
        fi_carmeet_ticket_log((const unsigned char *)big, n);
        check(strlen(test_log) < 480 && strstr(test_log, "Attribute32=") == 0, "many attributes: at most 32, one bounded line");
    }    printf(failures ? "%d failed\n" : "all passed\n", failures);
    return failures != 0;
}