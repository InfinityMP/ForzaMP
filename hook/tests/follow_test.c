/* ForzaMP hook, GPL-3.0-or-later (see LICENSE).

   Host test for src/games/fh2/follow.c, built for Windows by tests/follow_test.py and run there or
   under wine. A synthetic image stands in for the game: the matchmaking module's Update and
   OnStartMatchmaking prologues at their RVAs, the queued send's and operator delete's prologues, and
   its vftable's slot 4 pointing to Update. Checked: the slot is swapped only on the expected bytes
   and pointer; the detour calls the start handler once per FollowHost with {1|2, public, -1, -1} on
   the module, never when the game is already in that lobby type (the lobby type of its last
   OpenConnection through the proxy, else its matchmaking entity and last start) or has queued it; a
   queued start of another lobby type is freed through the game's delete; never when the request is
   stale or online is closed; CancelMatchmaking frees a queued start and sends the game's disconnect
   once, only on verified bytes and only while a matchmaking entity exists (+0xc0); a queued start parked over 5 s is logged once; the OpenConnection
   parse is bounded; the game's own Update always runs with its dt; damaged bytes or a foreign slot:
   nothing changes. */
#include <windows.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "../src/games/fh2/follow.c"

static char test_log[65536];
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
static int test_live = 1, test_suspended;
int fi_launch_live(void) { return test_live; }
int fi_launch_suspended(void) { return test_suspended; }
int fi_activity_racing(void) { return 0; } /* 4.0 (lobby intents): never in a race here */
/* W-10 Q4: freeroam.c's list of the Party calls still pending, at and after a release */
static int test_pending_logs;
static char test_pending_why[64];
void azimuth_freeroam_pending_log(const char *why) {
    ++test_pending_logs;
    snprintf(test_pending_why, sizeof(test_pending_why), "%s", why);
}

static int failures;
static void check(int ok, const char *what) {
    printf("  %-78s %s\n", what, ok ? "ok" : "FAIL");
    failures += !ok;
}

static int test_starts, test_updates, test_sends, test_deletes;
static void *test_start_module, *test_send_module, *test_deleted;
static const void *test_send_event;
static FhStartArgument test_start_argument;
static float test_dt;
/* T-1108-J: like the game's OnStartMatchmaking with a live matchmaking entity, the start is only queued (module+0x150) */
static int test_start_queues;
static FhStartArgument test_start_parked;
/* T-1108-J diagnostics: like the game's OnStartMatchmaking with no entity, the start sets one at once (+0xc0, +0x120 its lobby type) */
static int test_start_enters;
static void test_start(void *module, const FhStartArgument *argument) {
    ++test_starts;
    test_start_module = module;
    test_start_argument = *argument;
    if (test_start_queues) {
        void *parked = &test_start_parked;
        test_start_parked = *argument;
        memcpy((unsigned char *)module + FH_QUEUED_OFFSET, &parked, sizeof(parked));
    }
    if (test_start_enters) {
        void *entered = (unsigned char *)module + 0x40;
        memcpy((unsigned char *)module + FH_ENTITY_OFFSET, &entered, sizeof(entered));
        ((unsigned char *)module)[FH_LOBBY_OFFSET] = argument->lobby;
    }
}
static void test_update(void *module, float dt) {
    (void)module;
    ++test_updates;
    test_dt = dt;
}
static void test_send(void *module, const void *event) {
    ++test_sends;
    test_send_module = module;
    test_send_event = event;
}
static void test_delete(void *block) {
    ++test_deletes;
    test_deleted = block;
}

static void **slot_of(unsigned char *image) {
    return (void **)(image + FH_MODULE_VTABLE_RVA + FH_UPDATE_SLOT * sizeof(void *));
}

/* damage: 0 none, 1 Update's bytes, 2 the handler's bytes, 3 the slot points elsewhere, 4 the send's
   bytes, 5 the delete's bytes */
static unsigned char *test_image(int damage) {
    /* up to the Party manager pointer (FH_PARTY_RVA, past the vftable), null unless a test sets it */
    unsigned char *image = VirtualAlloc(0, FH_PARTY_RVA + 0x100, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE);
    memcpy(image + FH_UPDATE_RVA, fh_update_bytes, sizeof(fh_update_bytes));
    memcpy(image + FH_START_RVA, fh_start_bytes, sizeof(fh_start_bytes));
    memcpy(image + FH_SEND_RVA, fh_send_bytes, sizeof(fh_send_bytes));
    memcpy(image + FH_DELETE_RVA, fh_delete_bytes, sizeof(fh_delete_bytes));
    *slot_of(image) = image + FH_UPDATE_RVA + (damage == 3 ? 0x10 : 0);
    if (damage == 1) image[FH_UPDATE_RVA + 15] ^= 0xff;
    if (damage == 2) image[FH_START_RVA + 4] ^= 0xff;
    if (damage == 4) image[FH_SEND_RVA + 9] ^= 0xff;
    if (damage == 5) image[FH_DELETE_RVA + 14] ^= 0xff;
    return image;
}

/* the synthetic function at `rva` jumps to `target` */
static void jump_to(unsigned char *image, unsigned rva, void *target) {
    unsigned char jump[14] = {0xff, 0x25, 0, 0, 0, 0};
    memcpy(jump + 6, &target, sizeof(target));
    memcpy(image + rva, jump, sizeof(jump));
}

/* One game frame of the module; the handler's calls it made. */
static int frame(unsigned char *module) {
    int starts = test_starts, updates = test_updates;
    fh_update(module, 0.25f);
    check(test_updates == updates + 1 && test_dt == 0.25f, "the game's own Update ran with its dt");
    return test_starts - starts;
}

static int started(unsigned char *module, unsigned lobby, unsigned is_public) {
    return test_start_module == module && test_start_argument.lobby == lobby && test_start_argument.is_public == is_public &&
           test_start_argument.location == -1 && test_start_argument.parent_bucket == -1;
}

static void queue(unsigned char *module, void *queued) {
    memcpy(module + FH_QUEUED_OFFSET, &queued, sizeof(queued));
}
static void *queued_of(unsigned char *module) {
    void *queued;
    memcpy(&queued, module + FH_QUEUED_OFFSET, sizeof(queued));
    return queued;
}

/* how many times `text` is in the log */
static int log_count(const char *text) {
    int count = 0;
    for (const char *at = strstr(test_log, text); at; at = strstr(at + 1, text)) ++count;
    return count;
}

/* ---- an OpenConnection datagram, LSB-first bits after the 11-byte header ---- */
typedef struct {
    unsigned char bytes[256];
    size_t bits;
} Bits;
static void put(Bits *b, unsigned long long value, unsigned width) {
    for (unsigned i = 0; i < width; ++i, ++b->bits) {
        if ((value >> i) & 1u) b->bytes[b->bits >> 3] |= (unsigned char)(1u << (b->bits & 7u));
    }
}
static void put_string(Bits *b, const char *text, size_t length) {
    put(b, 0, 2); /* compact: 6 bits of count */
    put(b, length, 6);
    for (size_t i = 0; i < length; ++i) put(b, (unsigned char)text[i], 8);
}
/* truncate: bits left out at the end; id: the message id; count: the header's message count */
static size_t open_connection(unsigned char *out, unsigned lobby, unsigned truncate, unsigned id, unsigned count,
                              size_t version_length) {
    Bits b;
    memset(&b, 0, sizeof(b));
    put(&b, id, 7);
    put_string(&b, "6CC152FD6CC152FD6CC152FD6CC152FD6CC152FD", version_length);
    put_string(&b, "Flagship", 8);
    put(&b, 1, 2);
    put(&b, 0x0123456789abcdefull, 64);
    put(&b, lobby, 32);
    put(&b, 7, 32);
    put(&b, 1, 32);
    b.bits -= truncate;
    size_t body = (b.bits + 7) / 8;
    memset(out, 0, 11);
    out[0] = 1;
    out[2] = 0xfe;
    out[3] = 0xff;
    out[8] = (unsigned char)count;
    out[9] = (unsigned char)(11 + body);
    memcpy(out + 11, b.bytes, body);
    return 11 + body;
}

int main(void) {
    unsigned char *image = test_image(0);
    fi_follow_apply(image);
    check(*slot_of(image) == (void *)(uintptr_t)fh_update, "slot 4 of the module's vftable is the detour");
    check(fh_update_original == (FhUpdateFn)(uintptr_t)(image + FH_UPDATE_RVA), "the original Update is kept");
    check(!memcmp(image + FH_UPDATE_RVA, fh_update_bytes, 16) && !memcmp(image + FH_START_RVA, fh_start_bytes, 16) &&
              !memcmp(image + FH_SEND_RVA, fh_send_bytes, 16) && !memcmp(image + FH_DELETE_RVA, fh_delete_bytes, 16),
          "no code byte changed");
    check(strstr(test_log, "FOLLOW: a host's change of activity starts the game's own matchmaking") != 0, "logged");
    check(fh_cancel_ready && fh_delete_ready &&
              strstr(test_log, "FOLLOW: the launcher can cancel the game's matchmaking when it gives up on a seat.") != 0,
          "the send's and the delete's bytes as expected: the cancel is ready");
    /* the synthetic functions jump to the test's; the original Update is test_update */
    jump_to(image, FH_START_RVA, (void *)(uintptr_t)test_start);
    jump_to(image, FH_SEND_RVA, (void *)(uintptr_t)test_send);
    jump_to(image, FH_DELETE_RVA, (void *)(uintptr_t)test_delete);
    fh_update_original = test_update;
    unsigned char module[0x180] = {0};
    check(frame(module) == 0, "nothing asked: no matchmaking");

    fi_follow_host(1, 1, 0);
    check(frame(module) == 1 && started(module, 1, 1), "the host is in Road Trip: started once with {1, 1, -1, -1}");
    check(strstr(test_log, "FOLLOW: the host is in Online Road Trip: matchmaking started (the player confirms).") != 0,
          "and logged");
    check(frame(module) == 0, "the next frame does not start it again");

    /* the game is in online free roam: its matchmaking entity and last lobby type 2 (the second guard) */
    void *entity = module;
    memcpy(module + FH_ENTITY_OFFSET, &entity, sizeof(entity));
    module[FH_LOBBY_OFFSET] = 2;
    memset(test_log, 0, sizeof(test_log));
    fi_follow_host(2, 1, 0);
    check(frame(module) == 0 && strstr(test_log, "the host is in Online Free Roam; the game is already there") != 0,
          "already in free roam: not started");
    fi_follow_host(1, 0, 0);
    check(frame(module) == 1 && started(module, 1, 0), "in free roam, the host in Road Trip: started {1, 0, -1, -1}");
    /* the last lobby type is stale without an entity (solo): started */
    memset(module + FH_ENTITY_OFFSET, 0, sizeof(entity));
    fi_follow_host(2, 1, 0);
    check(frame(module) == 1 && started(module, 2, 1), "no matchmaking entity (solo): free roam started");

    /* a queued start of the same lobby type: nothing (and kept); of another: freed the game's way, then started */
    FhStartArgument queued = {1, 1, {0, 0}, -1, -1};
    queue(module, &queued);
    memset(test_log, 0, sizeof(test_log));
    fi_follow_host(1, 1, 0);
    check(frame(module) == 0 && test_deletes == 0 && queued_of(module) == &queued &&
              strstr(test_log, "FOLLOW: already queued (lobby type 1).") != 0,
          "Road Trip already queued: not started again, kept, logged");
    fi_follow_host(2, 1, 0);
    check(frame(module) == 1 && started(module, 2, 1), "Road Trip queued, the host in free roam: started");
    check(test_deletes == 1 && test_deleted == &queued && queued_of(module) == 0 &&
              strstr(test_log, "FOLLOW: a stale queued start (lobby type 1) was dropped.") != 0,
          "and the stale Road Trip start was freed through the game's delete and zeroed");

    /* live, test.11: the game connected its world in Road Trip (its OpenConnection through the proxy); the
       matchmaking entity is gone once the session is up, yet a Road Trip follow must not start */
    unsigned char datagram[160];
    size_t size = open_connection(datagram, 1, 0, 0, 1, 8);
    memset(test_log, 0, sizeof(test_log));
    fi_follow_datagram(datagram, size);
    check(fh_connected == 1 && strstr(test_log, "FOLLOW: the game connects its world with lobby type 1.") != 0,
          "an OpenConnection with lobby type 1: the game is in Road Trip");
    fi_follow_host(1, 1, 0);
    check(frame(module) == 0 && strstr(test_log, "the host is in Online Road Trip; the game is already there") != 0,
          "already connected in Road Trip (no entity): not started");
    /* and a stale free roam start queued meanwhile is dropped even though nothing starts */
    FhStartArgument stale = {2, 1, {0, 0}, -1, -1};
    queue(module, &stale);
    fi_follow_host(1, 1, 0);
    check(frame(module) == 0 && test_deletes == 2 && test_deleted == &stale && queued_of(module) == 0 &&
              strstr(test_log, "FOLLOW: a stale queued start (lobby type 2) was dropped.") != 0,
          "connected in Road Trip, a free roam start queued: freed, nothing started");
    fi_follow_host(2, 1, 0);
    check(frame(module) == 1 && started(module, 2, 1), "connected in Road Trip, the host in free roam: started");
    /* live, test.9-11: the game opens the new lobby's connection, then destroys the old association */
    memset(test_log, 0, sizeof(test_log));
    fi_follow_datagram(datagram, size);
    fi_follow_left();
    check(fh_connected == 1 && strstr(test_log, "FOLLOW: an old connection closed after the game connected with lobby type 1; kept.") != 0,
          "an OpenConnection, then the old association destroyed: the new lobby type stays");
    fi_follow_host(1, 1, 0);
    check(frame(module) == 0, "and a Road Trip follow still does not start");
    /* the association destroyed with no OpenConnection for 3 s: the game left its session */
    fh_connected_at -= FH_LEFT_MS;
    fi_follow_left();
    check(fh_connected == 0, "a destroy 3 s after the last OpenConnection: the session left, no lobby type");
    fi_follow_host(1, 1, 0);
    check(frame(module) == 1 && started(module, 1, 1), "after the leave, a Road Trip follow starts again");
    /* the OpenConnection parse: bounded, exact */
    {
        unsigned char other[160];
        check(fh_open_lobby(other, open_connection(other, 2, 0, 0, 1, 8)) == 2, "OpenConnection lobby type 2 read");
        check(fh_open_lobby(other, open_connection(other, 3, 0, 0, 1, 38)) == 3, "a 38-byte version string is read");
        check(fh_open_lobby(other, open_connection(other, 2, 0, 0, 1, 39)) == 0, "a 39-byte version string: nothing");
        check(fh_open_lobby(other, open_connection(other, 2, 8, 0, 1, 8)) == 0, "a truncated OpenConnection: nothing");
        check(fh_open_lobby(other, open_connection(other, 2, 0, 3, 1, 8)) == 0, "another message id: nothing");
        check(fh_open_lobby(other, open_connection(other, 2, 0, 0, 0, 8)) == 0, "a header with no message: nothing");
        check(fh_open_lobby(other, 10) == 0 && fh_open_lobby(0, 40) == 0, "shorter than a header: nothing");
        unsigned char stun[20] = {0x00, 0x01, 0x00, 0x00, 0x21, 0x12, 0xa4, 0x42, 1};
        check(fh_open_lobby(stun, sizeof(stun)) == 0, "a STUN binding request: nothing");
        fi_follow_left();
    }

    /* T-L5: an accepted invite's move (FollowHost's move flag). The invitee already in online free roam: fh_already skips the
       OD-151 follow, the move starts anyway; connected in nothing: starts; connected in a Road Trip or a car meet: never */
    {
        unsigned char moving[0x180] = {0};
        unsigned char free_roam[160], road_trip[160], car_meet[160];
        size_t free_size = open_connection(free_roam, 2, 0, 0, 1, 8), trip_size = open_connection(road_trip, 1, 0, 0, 1, 8),
               meet_size = open_connection(car_meet, 3, 0, 0, 1, 8);
        fi_follow_datagram(free_roam, free_size);
        check(fh_connected == 2, "the invitee's game is connected in online free roam");
        fi_follow_host(2, 1, 0);
        check(frame(moving) == 0, "an OD-151 follow to free roam: skipped (fh_already)");
        memset(test_log, 0, sizeof(test_log));
        fi_follow_host(2, 1, 1);
        check(frame(moving) == 1 && started(moving, 2, 1), "a move to free roam from public free roam: started {2, 1, -1, -1}");
        check(strstr(test_log, "FOLLOW: an invite's move: matchmaking started for lobby type 2") != 0, "and logged as the invite's move");
        check(frame(moving) == 0, "once");
        /* its matchmaking entity and last start say free roam too: still started */
        void *busy = moving;
        memcpy(moving + FH_ENTITY_OFFSET, &busy, sizeof(busy));
        moving[FH_LOBBY_OFFSET] = 2;
        fi_follow_host(2, 1, 1);
        check(frame(moving) == 1 && started(moving, 2, 1), "a move with the entity's last lobby type 2: started");
        /* a private Road Trip's move from public free roam: started (free roam is no event) */
        fi_follow_host(1, 1, 1);
        check(frame(moving) == 1 && started(moving, 1, 1), "a move to a Road Trip from free roam: started {1, 1, -1, -1}");
        /* T-1108-J (live, games-6): the game's own search keeps its entity, so the game only queues the move's start; the
           game's disconnect ends that search once (the queued start kept, never freed), and the game's Update runs it */
        int sends_before = test_sends, deletes_before = test_deletes;
        test_start_queues = 1;
        memset(test_log, 0, sizeof(test_log));
        fi_follow_host(2, 1, 1);
        check(frame(moving) == 1 && started(moving, 2, 1) && queued_of(moving) == &test_start_parked && test_start_parked.lobby == 2,
              "T-1108-J: a move whose start the busy game only queues");
        check(test_sends == sends_before + 1 && test_send_module == moving && test_send_event == image + FH_DISCONNECT_RVA &&
                  test_deletes == deletes_before,
              "T-1108-J: the game's own search gets its disconnect once; the queued start is kept");
        check(strstr(test_log, "FOLLOW: an invite's move waits behind the game's own matchmaking: that search is disconnected; "
                               "the queued start (lobby type 2) runs once it ends.") != 0,
              "T-1108-J: logged");
        check(frame(moving) == 0 && test_sends == sends_before + 1, "T-1108-J: once (later frames send nothing)");
        test_start_queues = 0;
        /* a start of the same type queued: kept, not doubled, and the search it waits behind is disconnected */
        FhStartArgument same = {2, 1, {0, 0}, -1, -1};
        queue(moving, &same);
        memset(test_log, 0, sizeof(test_log));
        fi_follow_host(2, 1, 1);
        check(frame(moving) == 0 && queued_of(moving) == &same && strstr(test_log, "FOLLOW: an invite's move: already queued (lobby type 2).") != 0,
              "a move with free roam already queued: not started again, kept");
        check(test_sends == sends_before + 2 && test_deletes == deletes_before, "T-1108-J: and the search it waits behind is disconnected");
        /* queued with no entity: the game's Update runs it by itself, nothing is disconnected */
        memset(moving + FH_ENTITY_OFFSET, 0, sizeof(void *));
        fi_follow_host(2, 1, 1);
        check(frame(moving) == 0 && queued_of(moving) == &same && test_sends == sends_before + 2,
              "T-1108-J: queued with no matchmaking entity: no disconnect");
        memcpy(moving + FH_ENTITY_OFFSET, &busy, sizeof(busy));
        /* a plain follow (no move flag) never disconnects */
        fi_follow_host(2, 1, 0);
        check(frame(moving) == 0 && test_sends == sends_before + 2, "T-1108-J: a plain follow never disconnects");
        int deletes = test_deletes;
        FhStartArgument other = {1, 1, {0, 0}, -1, -1};
        queue(moving, &other);
        fi_follow_host(2, 1, 1);
        check(frame(moving) == 1 && started(moving, 2, 1) && test_deletes == deletes + 1 && test_deleted == &other && queued_of(moving) == 0,
              "a move with a stale Road Trip start queued: freed, then started");
        /* the game in a Road Trip or a car meet: an event, never pulled out (to free roam or to a Road Trip) */
        fi_follow_datagram(road_trip, trip_size);
        memset(test_log, 0, sizeof(test_log));
        fi_follow_host(2, 1, 1);
        check(frame(moving) == 0 &&
                  strstr(test_log, "FOLLOW: an invite's move is refused: the game is connected with lobby type 1 (an event)") != 0,
              "in a Road Trip: a move to free roam is refused and logged");
        fi_follow_host(1, 1, 1);
        check(frame(moving) == 0, "in a Road Trip: a move to a Road Trip is refused too");
        fi_follow_datagram(car_meet, meet_size);
        memset(test_log, 0, sizeof(test_log));
        fi_follow_host(2, 1, 1);
        check(frame(moving) == 0 && strstr(test_log, "connected with lobby type 3 (an event)") != 0, "in a car meet (3): refused");
        /* the event left (its association destroyed 3 s after the last OpenConnection): in no lobby, a move starts */
        fh_connected_at -= FH_LEFT_MS;
        fi_follow_left();
        memset(moving + FH_ENTITY_OFFSET, 0, sizeof(void *));
        fi_follow_host(2, 1, 1);
        check(frame(moving) == 1 && started(moving, 2, 1), "in no lobby (solo): a move starts");
        /* late or closed: dropped like a follow */
        fi_follow_host(2, 1, 1);
        fh_pending_at -= FH_PENDING_MS + 1;
        memset(test_log, 0, sizeof(test_log));
        check(frame(moving) == 0 && strstr(test_log, "FOLLOW: an invite's move came too late or online is closed; dropped.") != 0,
              "a move older than 30 s: dropped");
        test_live = 0;
        fi_follow_host(2, 1, 1);
        check(frame(moving) == 0, "a move with the session not live: dropped");
        test_live = 1;
    }

    /* T-1108-J diagnostics (read only): the game's own search started and ended, with its source (the field the entity was copied
       from: +0xe0 a session join, +0xd0 a restart, else a start for +0x120's lobby type) and the Party manager's gates, change-only
       and at most once a second; the whole state at FollowHost, at the move's unpark disconnect and 1 s after it */
    {
        unsigned char watched[0x180] = {0};
        unsigned char party[0x300] = {0};
        unsigned char *party_pointer = party;
        void *session = party;
        unsigned gate = 3;
        memcpy(image + FH_PARTY_RVA, &party_pointer, sizeof(party_pointer));
        party[0x2e8] = 1;
        memcpy(party + 0x30, &session, sizeof(session));
        memcpy(party + 0x48, &gate, sizeof(gate));
        fh_watch_entity = fh_watch_queued = 0;
        fh_watch_at = 0;
        memset(test_log, 0, sizeof(test_log));
        frame(watched);
        check(strstr(test_log, "FOLLOW: the game's matchmaking") == 0, "diagnostics: no search, nothing logged");
        /* the game joins the Party's game session by itself (FUN_1408183f0: +0xc0 from +0xe0, +0x120 = 7) */
        void *join = watched + 0x10;
        memcpy(watched + FH_JOIN_OFFSET, &join, sizeof(join));
        memcpy(watched + FH_ENTITY_OFFSET, &join, sizeof(join));
        watched[FH_LOBBY_OFFSET] = 7;
        watched[0x15c] = 1;
        frame(watched);
        check(strstr(test_log, "FOLLOW: the game's matchmaking search started (a session join: an invite, the Party's game session or "
                               "a rejoin; not the hook's): entity=1 (a session join: an invite, the Party's game session or a rejoin) "
                               "+120=7 queued=0 +15c=1 +15d=0 +170=0 +134=0 +130=0 +124=0 +140=0 party +2e8=1 +30=1 +48=3 +50=0.") != 0,
              "diagnostics: the game's own session join is logged with its source and the Party gates");
        frame(watched);
        check(log_count("search started") == 1, "diagnostics: change-only (the next frame logs nothing)");
        /* it ends within a second: folded into the next line once the second is over */
        memset(watched + FH_ENTITY_OFFSET, 0, sizeof(void *));
        frame(watched);
        check(strstr(test_log, "search ended") == 0, "diagnostics: rate-limited (at most one line a second)");
        fh_watch_at -= FH_WATCH_MS;
        frame(watched);
        check(strstr(test_log, "FOLLOW: the game's matchmaking search ended: entity=0 +120=7 queued=0") != 0 && log_count("search ended") == 1,
              "diagnostics: the end is logged once the second is over");
        /* a search of its own (a start for lobby type 2), then an invite's FollowHost the busy game only queues */
        void *own = watched + 0x20;
        memcpy(watched + FH_ENTITY_OFFSET, &own, sizeof(own));
        watched[FH_LOBBY_OFFSET] = 2;
        fh_watch_at = 0;
        frame(watched);
        check(strstr(test_log, "FOLLOW: the game's matchmaking search started (a start for lobby type 2; not the hook's): entity=1 "
                               "(a start for lobby type 2) +120=2 queued=0") != 0,
              "diagnostics: a start's search is told from a session join");
        int sends_before = test_sends;
        test_start_queues = 1;
        fh_watch_at = 0;
        memset(test_log, 0, sizeof(test_log));
        fi_follow_host(2, 1, 1);
        check(frame(watched) == 1 && test_sends == sends_before + 1, "diagnostics: the move starts, the busy game queues it, it is unparked");
        check(strstr(test_log, "FOLLOW: the game's matchmaking at an invite's FollowHost: entity=1 (a start for lobby type 2) +120=2 "
                               "queued=0 +15c=1") != 0,
              "diagnostics: the state when FollowHost arrives");
        check(strstr(test_log, "FOLLOW: the game's matchmaking at the unpark disconnect: entity=1 (a start for lobby type 2) +120=2 "
                               "queued=1 (lobby type 2)") != 0,
              "diagnostics: the state when the unpark disconnect fires");
        check(strstr(test_log, "FOLLOW: the game's queued matchmaking start changed: entity=1") != 0, "diagnostics: the queued start seen");
        frame(watched);
        check(strstr(test_log, "1 s after the unpark disconnect") == 0, "diagnostics: nothing more before 1 s");
        fh_unpark_at -= FH_UNPARK_CHECK_MS;
        frame(watched);
        frame(watched);
        check(strstr(test_log, "FOLLOW: the game's matchmaking 1 s after the unpark disconnect: entity=1 (a start for lobby type 2) "
                               "+120=2 queued=1 (lobby type 2)") != 0 &&
                  log_count("1 s after the unpark disconnect") == 1,
              "diagnostics: the state 1 s after the unpark disconnect, once");
        test_start_queues = 0;
        /* the module's restart (Update's +0x170 branch: +0xc0 from +0xd0) */
        void *restart = watched + 0x30;
        queue(watched, 0);
        memcpy(watched + FH_RESTART_OFFSET, &restart, sizeof(restart));
        memcpy(watched + FH_ENTITY_OFFSET, &restart, sizeof(restart));
        fh_watch_at = 0;
        frame(watched);
        check(strstr(test_log, "FOLLOW: the game's matchmaking search started (the module's restart (+170); not the hook's)") != 0,
              "diagnostics: a restart's search");
        /* a plain FollowHost the idle game runs at once: the search is the hook's */
        memset(watched + FH_ENTITY_OFFSET, 0, sizeof(void *));
        fh_watch_at = 0;
        frame(watched);
        fh_watch_at = 0;
        test_start_enters = 1;
        memset(test_log, 0, sizeof(test_log));
        fi_follow_host(2, 1, 0);
        check(frame(watched) == 1 && strstr(test_log, "FOLLOW: the game's matchmaking at FollowHost: entity=0 +120=2 queued=0") != 0 &&
                  strstr(test_log, "FOLLOW: the game's matchmaking search started (a start for lobby type 2; by the hook's FollowHost "
                                   "start)") != 0,
              "diagnostics: a search the hook's start made is told as such");
        test_start_enters = 0;
        /* the 5 s stall line names the search, its source and the Party gates */
        FhStartArgument waiting = {2, 1, {0, 0}, -1, -1};
        queue(watched, &waiting);
        memset(test_log, 0, sizeof(test_log));
        frame(watched);
        fh_queued_since -= FH_QUEUED_LOG_MS + 1;
        frame(watched);
        check(strstr(test_log, "FOLLOW: a queued start waits over 5 s: queued=1 entity=1 +15c=1 +15d=0 +170=0 +134=0 +130=0 +124=0 | "
                               "the game's search: a start for lobby type 2 +120=2 queued lobby type 2 +140=0 party +2e8=1 +30=1 "
                               "+48=3 +50=0") != 0,
              "diagnostics: the 5 s stall line with the search's source and the Party gates");
        queue(watched, 0);
        memset(image + FH_PARTY_RVA, 0, sizeof(void *));
        fh_watch_entity = fh_watch_queued = 0;
        fh_watch_at = 0;
    }

    /* the latest change wins; one start */
    fi_follow_host(1, 1, 0);
    fi_follow_host(2, 1, 0);
    check(frame(module) == 1 && started(module, 2, 1) && frame(module) == 0, "two changes before a frame: the latest, once");
    /* closed or late: dropped, never replayed */
    test_live = 0;
    fi_follow_host(1, 1, 0);
    check(frame(module) == 0, "the launcher session is not live: dropped");
    test_live = 1;
    check(frame(module) == 0, "and not replayed later");
    test_suspended = 1;
    fi_follow_host(1, 1, 0);
    check(frame(module) == 0, "online suspended: dropped");
    test_suspended = 0;
    fi_follow_host(1, 1, 0);
    fh_pending_at -= FH_PENDING_MS + 1;
    check(frame(module) == 0 && strstr(test_log, "came too late") != 0, "a request older than 30 s: dropped");
    fi_follow_host(3, 1, 0);
    fi_follow_host(0, 1, 0);
    check(frame(module) == 0, "a lobby type other than 1 and 2: ignored");

    /* diagnostics: a queued start parked over 5 s is logged once, read only */
    FhStartArgument parked = {2, 1, {0, 0}, -1, -1};
    queue(module, &parked);
    module[0x15c] = 1;
    module[0x15d] = 0;
    module[0x170] = 1;
    unsigned dword = 7;
    memcpy(module + 0x134, &dword, 4);
    memset(test_log, 0, sizeof(test_log));
    frame(module);
    check(strstr(test_log, "queued start waits") == 0, "a queued start just seen: not logged");
    fh_queued_since -= FH_QUEUED_LOG_MS + 1;
    frame(module);
    check(strstr(test_log, "FOLLOW: a queued start waits over 5 s: queued=1 entity=0 +15c=1 +15d=0 +170=1 +134=7 +130=0 "
                           "+124=0") != 0,
          "parked over 5 s: logged with what parks it");
    char *first = strstr(test_log, "queued start waits");
    frame(module);
    check(first && strstr(first + 1, "queued start waits") == 0 && queued_of(module) == &parked, "once, and nothing changed");

    /* CancelMatchmaking with no matchmaking entity (+0xc0 null): the parked start is still freed, but no
       disconnect is queued (the game's own senders check the entity first) */
    int sends = test_sends, deletes = test_deletes;
    memset(test_log, 0, sizeof(test_log));
    memset(module + FH_ENTITY_OFFSET, 0, sizeof(void *));
    fi_follow_cancel();
    frame(module);
    check(test_sends == sends && test_deletes == deletes + 1 && test_deleted == &parked && queued_of(module) == 0,
          "no entity: the queued start freed, no disconnect sent");
    check(strstr(test_log, "FOLLOW: the launcher gave up, but the game has no matchmaking to cancel; no disconnect sent.") != 0 &&
              strstr(test_log, "matchmaking cancelled") == 0,
          "no entity: logged as such");
    frame(module);
    check(test_sends == sends, "no entity: never replayed");
    queue(module, &parked);
    void *cancel_entity = module;
    memcpy(module + FH_ENTITY_OFFSET, &cancel_entity, sizeof(cancel_entity));

    /* CancelMatchmaking: the parked start is freed the game's way, then the game's own disconnect, once */
    deletes = test_deletes;
    memset(test_log, 0, sizeof(test_log));
    fi_follow_cancel();
    frame(module);
    check(test_sends == sends + 1 && test_send_module == module && test_send_event == image + FH_DISCONNECT_RVA,
          "the disconnect sent once through the game's queued send");
    check(test_deletes == deletes + 1 && test_deleted == &parked && queued_of(module) == 0,
          "the queued start freed through the game's delete and zeroed");
    check(strstr(test_log, "FOLLOW: matchmaking cancelled (the launcher gave up).") != 0, "logged");
    check(fh_queued_seen == 0 && !fh_queued_logged, "the parked-start diagnostics start over");
    frame(module);
    check(test_sends == sends + 1, "once per request");
    /* W-10 Q4: the release lists what is pending, and the game thread says it still runs 3 s and 10 s later */
    check(test_pending_logs >= 1, "the release lists the pending Party calls (W-10)");
    {
        int logs = test_pending_logs;
        memset(test_log, 0, sizeof(test_log));
        check(fh_released_at != 0, "the release time is kept on the game thread");
        frame(module);
        check(strstr(test_log, "3 s after") == 0, "nothing before 3 s");
        fh_released_at -= 3000;
        frame(module);
        check(strstr(test_log, "FOLLOW: the game thread still runs 3 s after the matchmaking release.") != 0 &&
                  test_pending_logs == logs + 1 && strcmp(test_pending_why, "3 s after the release") == 0,
              "3 s after the release: the game thread runs, the pending calls listed again");
        frame(module);
        check(test_pending_logs == logs + 1, "said once");
        fh_released_at -= 7000;
        frame(module);
        check(strstr(test_log, "FOLLOW: the game thread still runs 10 s after the matchmaking release.") != 0 &&
                  fh_released_at == 0,
              "10 s after the release: said once, then the check ends");
    }
    /* nothing queued: only the disconnect */
    fi_follow_cancel();
    frame(module);
    check(test_sends == sends + 2 && test_deletes == deletes + 1, "nothing queued: the disconnect only");
    /* late or closed: dropped */
    fi_follow_cancel();
    fh_cancel_at -= FH_PENDING_MS + 1;
    frame(module);
    check(test_sends == sends + 2 && strstr(test_log, "a matchmaking cancel came too late or online is closed; dropped") != 0,
          "a cancel older than 30 s: dropped");
    test_live = 0;
    fi_follow_cancel();
    frame(module);
    test_live = 1;
    frame(module);
    check(test_sends == sends + 2, "the session not live: dropped and never replayed");

    for (int damage = 1; damage <= 3; ++damage) {
        static const char *what[] = {"", "Update's bytes differ", "the handler's bytes differ", "the slot points elsewhere"};
        unsigned char *damaged = test_image(damage);
        void *before = *slot_of(damaged);
        fh_tried = 0;
        fh_update_original = 0;
        memset(test_log, 0, sizeof(test_log));
        fi_follow_apply(damaged);
        char line[128];
        snprintf(line, sizeof(line), "%s: the slot is left as is", what[damage]);
        check(*slot_of(damaged) == before && !fh_update_original && !fh_cancel_ready &&
                  strstr(test_log, "FOLLOW: the matchmaking module is not as expected; left as is") != 0,
              line);
        fi_follow_host(1, 1, 0);
        check(strstr(test_log, "not patched here; ignored") != 0 && fh_pending == 0, "and a FollowHost is only logged");
        fi_follow_cancel();
        check(strstr(test_log, "the game's matchmaking cancel is not available here; ignored") != 0 && fh_cancel == 0,
              "and a CancelMatchmaking is only logged");
    }
    for (int damage = 4; damage <= 5; ++damage) {
        unsigned char *damaged = test_image(damage);
        fh_tried = 0;
        fh_update_original = 0;
        memset(test_log, 0, sizeof(test_log));
        fi_follow_apply(damaged);
        check(*slot_of(damaged) == (void *)(uintptr_t)fh_update && !fh_cancel_ready &&
                  strstr(test_log, "FOLLOW: the game's matchmaking cancel is not as expected; a give-up only releases the seat.") != 0,
              damage == 4 ? "the send's bytes differ: follow on, the cancel off" : "the delete's bytes differ: follow on, the cancel off");
        fi_follow_cancel();
        check(strstr(test_log, "not available here; ignored") != 0 && fh_cancel == 0, "and a CancelMatchmaking is only logged");
        if (damage == 5) {
            /* without the game's delete a stale queued start is never freed by hand */
            unsigned char other[0x180] = {0};
            FhStartArgument old = {1, 1, {0, 0}, -1, -1};
            int deletes_before = test_deletes;
            jump_to(damaged, FH_START_RVA, (void *)(uintptr_t)test_start);
            fh_update_original = test_update;
            fi_follow_host(2, 1, 0);
            queue(other, &old);
            check(frame(other) == 1 && test_deletes == deletes_before && queued_of(other) == &old &&
                      strstr(test_log, "FOLLOW: a stale queued start (lobby type 1) stays") != 0,
                  "the delete's bytes differ: a stale start stays, the start replaces it");
        }
    }
    printf(failures ? "%d failed\n" : "all passed\n", failures);
    return failures != 0;
}
