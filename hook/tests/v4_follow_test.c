/* ForzaMP hook, GPL-3.0-or-later (see LICENSE).

   Host test for 4.0's lobby intents in src/games/fh2/follow.c (FI_V4, H8), built by tests/v4_follow_test.py. A synthetic image
   stands in for FH2: the matchmaking module's Update and OnStartMatchmaking, the queued send and the operator delete (as
   follow_test.c), the JoinSession handler (game+0x813e60) and the script method NetworkSessionRequestDisconnect (game+0x815340,
   its jump target game+0x8163e0) at their RVAs with their real first bytes. Checked: the handlers are taken only on those bytes;
   a move starts the game's own matchmaking {lobby, public, -1, -1} on the game thread and answers started; the session the
   search then finds (a new HUD with a join action, +0x150 zero, the search alive) is joined once, never a HUD that was there at
   the move, never twice, never after 60 s; a move or a leave in an event (connected Road Trip / car meet) or on a race screen
   answers in_event and touches nothing; a leave while connected in free roam sends the game's session disconnect once (started),
   in no session answers already, while searching cancels the search; cancel sends the disconnect; damaged bytes: a move still
   starts (the player confirms) and a leave answers failed; an intent never taken is withdrawn; nothing patched: failed. */
#include <windows.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "../src/games/fh2/follow.c"

static char test_log[131072];
void log_append(const char *message) { strncat(test_log, message, sizeof(test_log) - strlen(test_log) - 1); }
void memory_copy(void *destination, const void *source, size_t size) { memmove(destination, source, size); }
int memory_equal(const void *left, const void *right, size_t size) { return !memcmp(left, right, size); }
int memory_read(const void *address, void *output, size_t size) {
    if (!address) return 0;
    memcpy(output, address, size);
    return 1;
}
int memory_read_pointer(const void *address, void **value) { return memory_read(address, value, sizeof(*value)) && *value; }
static int test_live = 1, test_suspended, test_racing;
int fi_launch_live(void) { return test_live; }
int fi_launch_suspended(void) { return test_suspended; }
int fi_activity_racing(void) { return test_racing; }
void azimuth_freeroam_pending_log(const char *why) { (void)why; }

static int failures;
static void check(int ok, const char *what) {
    printf("  %-90s %s\n", what, ok ? "ok" : "FAIL");
    failures += !ok;
}

static int test_starts, test_sends, test_deletes, test_joins, test_solos;
static FhStartArgument test_start_argument;
static const void *test_send_event;
static void *test_join_module;
static void test_start(void *module, const FhStartArgument *argument) {
    ++test_starts;
    test_start_argument = *argument;
    void *entity = (unsigned char *)module + 0x40; /* the search starts at once: an entity */
    memcpy((unsigned char *)module + FH_ENTITY_OFFSET, &entity, sizeof(entity));
}
static void test_update(void *module, float dt) { (void)module, (void)dt; }
static void test_send(void *module, const void *event) {
    (void)module;
    ++test_sends;
    test_send_event = event;
}
static void test_delete(void *block) { (void)block, ++test_deletes; }
static void test_join(void *module) {
    ++test_joins;
    test_join_module = module;
}
static void test_solo(void) { ++test_solos; }

static unsigned char *test_image(int damage) {
    unsigned char *image = VirtualAlloc(0, FH_PARTY_RVA + 0x100, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE);
    memcpy(image + FH_UPDATE_RVA, fh_update_bytes, sizeof(fh_update_bytes));
    memcpy(image + FH_START_RVA, fh_start_bytes, sizeof(fh_start_bytes));
    memcpy(image + FH_SEND_RVA, fh_send_bytes, sizeof(fh_send_bytes));
    memcpy(image + FH_DELETE_RVA, fh_delete_bytes, sizeof(fh_delete_bytes));
    memcpy(image + FH_JOIN_RVA, fh_join_bytes, sizeof(fh_join_bytes));
    memcpy(image + FH_SOLO_RVA, fh_solo_bytes, sizeof(fh_solo_bytes));
    memcpy(image + FH_SOLO_TARGET_RVA, fh_solo_target_bytes, sizeof(fh_solo_target_bytes));
    *(void **)(image + FH_MODULE_VTABLE_RVA + FH_UPDATE_SLOT * sizeof(void *)) = image + FH_UPDATE_RVA;
    if (damage == 1) image[FH_JOIN_RVA + 20] ^= 0xff;
    if (damage == 2) image[FH_SOLO_RVA + 3] ^= 0xff;
    if (damage == 3) image[FH_SOLO_TARGET_RVA + 12] ^= 0xff;
    return image;
}

static void jump_to(unsigned char *image, unsigned rva, void *target) {
    unsigned char jump[14] = {0xff, 0x25, 0, 0, 0, 0};
    memcpy(jump + 6, &target, sizeof(target));
    memcpy(image + rva, jump, sizeof(jump));
}

static void redirect(unsigned char *image) {
    jump_to(image, FH_START_RVA, (void *)(uintptr_t)test_start);
    jump_to(image, FH_SEND_RVA, (void *)(uintptr_t)test_send);
    jump_to(image, FH_DELETE_RVA, (void *)(uintptr_t)test_delete);
    jump_to(image, FH_JOIN_RVA, (void *)(uintptr_t)test_join);
    jump_to(image, FH_SOLO_RVA, (void *)(uintptr_t)test_solo);
    fh_update_original = test_update;
}

static void frame(unsigned char *module) { fh_update(module, 0.25f); }

/* the game's search found its session: a new HUD whose join action is bound (hud+0xa8), +0x150 as given */
static unsigned char test_huds[4][0x200];
static void found(unsigned char *module, int which, unsigned char busy) {
    unsigned char *hud = test_huds[which];
    void *action = hud + 0x90;
    memset(hud, 0, sizeof(test_huds[which]));
    memcpy(hud + FH_HUD_ACTION, &action, sizeof(action));
    hud[FH_HUD_BUSY] = busy;
    memcpy(module + FH_HUD_OFFSET, &hud, sizeof(hud));
}
static void clear(unsigned char *module, size_t size) { memset(module, 0, size); }

int main(void) {
    unsigned char module[0x200];
    long seq = 0;

    /* not patched: an intent answers failed at once */
    fi_follow_v4_move(++seq, 2);
    check(fi_follow_v4_result(seq) == FI_MOVE_FAILED, "no patched module: a move answers failed at once");

    unsigned char *image = test_image(0);
    fi_follow_apply(image);
    check(fh_join_ready && fh_solo_ready, "the JoinSession handler's and the session disconnect's bytes are as expected");
    check(strstr(test_log, "FOLLOW: 4.0: a lobby move joins the session the game finds at once (no (X)).") &&
              strstr(test_log, "FOLLOW: 4.0: leaving the lobby takes the game to Horizon Solo (its session disconnect)."),
          "both logged");
    redirect(image);
    clear(module, sizeof(module));

    /* a move from solo: started on the game thread; the found session is joined once */
    fi_follow_v4_move(++seq, 2);
    check(fi_follow_v4_result(seq) == FI_MOVE_PENDING, "a move waits for the game thread");
    frame(module);
    check(fi_follow_v4_result(seq) == FI_MOVE_STARTED && test_starts == 1 && test_start_argument.lobby == 2 &&
              test_start_argument.is_public == 1 && test_start_argument.location == -1 && test_start_argument.parent_bucket == -1,
          "the game thread started {2, 1, -1, -1} and answered started");
    frame(module);
    check(test_joins == 0, "no session found yet: nothing joined");
    found(module, 0, 1);
    frame(module);
    check(test_joins == 0, "a found prompt with +0x150 set: not joined");
    found(module, 0, 0);
    frame(module);
    check(test_joins == 1 && test_join_module == module, "the found session is joined once through the game's JoinSession handler");
    check(strstr(test_log, "FOLLOW: 4.0: the game found the session: joined at once") != 0, "and logged");
    found(module, 1, 0);
    frame(module);
    check(test_joins == 1, "never a second time");

    /* a prompt already there at the move is not the move's: not joined; a new one is */
    clear(module, sizeof(module));
    found(module, 2, 0);
    fi_follow_v4_move(++seq, 1);
    frame(module);
    check(fi_follow_v4_result(seq) == FI_MOVE_STARTED && test_starts == 2 && test_start_argument.lobby == 1,
          "a Road Trip move started {1, 1, -1, -1}");
    frame(module);
    check(test_joins == 1, "the HUD that was there at the move is not joined");
    found(module, 3, 0);
    frame(module);
    check(test_joins == 2, "the new found session is");

    /* no search alive: not joined */
    clear(module, sizeof(module));
    fi_follow_v4_move(++seq, 2);
    frame(module);
    memset(module + FH_ENTITY_OFFSET, 0, sizeof(void *));
    found(module, 0, 0);
    frame(module);
    check(test_joins == 2, "a prompt while no search runs (+0xc0 null) is not joined");
    /* after 60 s: not joined */
    fh_auto_until = GetTickCount64() - 1;
    memcpy(module + FH_ENTITY_OFFSET, &(void *){module + 0x40}, sizeof(void *));
    found(module, 1, 0);
    frame(module);
    check(test_joins == 2 && fh_auto_until == 0 && strstr(test_log, "found no session within 60 s") != 0,
          "past 60 s the move's automatic join ends, logged, nothing joined");

    /* in an event: a move and a leave answer in_event and touch nothing */
    clear(module, sizeof(module));
    fh_connected = 1;
    int starts = test_starts, sends = test_sends;
    fi_follow_v4_move(++seq, 2);
    frame(module);
    check(fi_follow_v4_result(seq) == FI_MOVE_IN_EVENT && test_starts == starts, "connected in a Road Trip: a move answers in_event, no start");
    fi_follow_v4_leave(++seq);
    frame(module);
    check(fi_follow_v4_result(seq) == FI_MOVE_IN_EVENT && test_solos == 0 && test_sends == sends,
          "connected in a Road Trip: a leave answers in_event, no disconnect");
    fh_connected = 3;
    fi_follow_v4_leave(++seq);
    frame(module);
    check(fi_follow_v4_result(seq) == FI_MOVE_IN_EVENT && test_solos == 0, "in a car meet: in_event too");
    fh_connected = 2;
    test_racing = 1;
    fi_follow_v4_move(++seq, 2);
    frame(module);
    check(fi_follow_v4_result(seq) == FI_MOVE_IN_EVENT && test_starts == starts, "on a race screen in free roam: a move answers in_event");
    fi_follow_v4_leave(++seq);
    frame(module);
    check(fi_follow_v4_result(seq) == FI_MOVE_IN_EVENT && test_solos == 0, "and a leave too");
    test_racing = 0;

    /* Horizon Solo: connected in free roam */
    fi_follow_v4_leave(++seq);
    frame(module);
    check(fi_follow_v4_result(seq) == FI_MOVE_STARTED && test_solos == 1, "connected in free roam: a leave sends the session disconnect once");
    check(strstr(test_log, "FOLLOW: 4.0: left the lobby: the game's NetworkSessionRequestDisconnect is sent") != 0, "logged");
    frame(module);
    check(test_solos == 1, "only once");
    /* in no session */
    fh_connected = 0;
    clear(module, sizeof(module));
    fi_follow_v4_leave(++seq);
    frame(module);
    check(fi_follow_v4_result(seq) == FI_MOVE_ALREADY && test_solos == 1 && test_sends == sends, "in no session: already, nothing sent");
    /* searching: the search is cancelled */
    memcpy(module + FH_ENTITY_OFFSET, &(void *){module + 0x40}, sizeof(void *));
    fi_follow_v4_leave(++seq);
    frame(module);
    check(fi_follow_v4_result(seq) == FI_MOVE_STARTED && test_sends == sends + 1 && test_send_event == image + FH_DISCONNECT_RVA &&
              test_solos == 1,
          "a leave while the game searches cancels its search (the game's disconnect)");
    /* cancel */
    fi_follow_v4_cancel(++seq);
    frame(module);
    check(fi_follow_v4_result(seq) == FI_MOVE_STARTED && test_sends == sends + 2, "cancel sends the game's matchmaking disconnect");

    /* online closed: not_ready */
    clear(module, sizeof(module));
    test_live = 0;
    fi_follow_v4_move(++seq, 2);
    frame(module);
    check(fi_follow_v4_result(seq) == FI_MOVE_NOT_READY && test_starts == starts, "online closed: not_ready, no start");
    test_live = 1;

    /* an intent the game thread never took is withdrawn */
    fi_follow_v4_move(++seq, 2);
    check(fi_follow_v4_withdraw(seq) == 1, "an intent never taken is withdrawn");
    frame(module);
    check(fi_follow_v4_result(seq) == FI_MOVE_PENDING && test_starts == starts, "and never runs later");
    check(fi_follow_v4_withdraw(seq) == 0, "withdrawing again: nothing");
    fi_follow_v4_move(++seq, 3);
    check(fi_follow_v4_result(seq) == FI_MOVE_FAILED, "a lobby type the game has no matchmaking for: failed");

    /* damaged bytes: a move waits for the player's (X), a leave answers failed */
    for (int damage = 1; damage <= 3; ++damage) {
        fh_tried = 0;
        fh_update_original = 0;
        unsigned char *damaged = test_image(damage);
        fi_follow_apply(damaged);
        check(damage == 1 ? !fh_join_ready && fh_solo_ready : fh_join_ready && !fh_solo_ready,
              damage == 1 ? "a damaged JoinSession handler: no automatic join" : "a damaged session disconnect: no Horizon Solo");
        redirect(damaged);
        clear(module, sizeof(module));
        int joins = test_joins, solos = test_solos;
        fi_follow_v4_move(++seq, 2);
        frame(module);
        found(module, 0, 0);
        frame(module);
        check(fi_follow_v4_result(seq) == FI_MOVE_STARTED &&
                  (damage == 1 ? test_joins == joins : test_joins == joins + 1),
              damage == 1 ? "  the move still starts; the player confirms" : "  the move still joins");
        fh_connected = 2;
        fi_follow_v4_leave(++seq);
        frame(module);
        check(damage == 1 ? fi_follow_v4_result(seq) == FI_MOVE_STARTED && test_solos == solos + 1
                          : fi_follow_v4_result(seq) == FI_MOVE_FAILED && test_solos == solos,
              damage == 1 ? "  Horizon Solo still works" : "  a leave answers failed, nothing called");
        fh_connected = 0;
    }

    printf(failures ? "v4_follow_test: %d FAILED\n" : "v4_follow_test: all passed\n", failures);
    return failures != 0;
}
