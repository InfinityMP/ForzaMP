/* src/forzamp/game_state.h (FI_V4; the ForzaMP launcher's docs/HOOK.md 4.2 A3): POST /local/v1/game/state's body, its mode
   (the owner's rule, FH2 and FM5) and its schedule (on change, at least every 10 s, never within 500 ms, a 404 holds 60 s, other
   failures keep the 10 s cadence and log once per kind). Pure: no game, no launcher. Built by tests/v4_state_test.py. */
#include <stdio.h>
#include <string.h>
#include "../src/forzamp/game_state.h"
#include "../src/games/fh2/state.h"
#include "../src/games/fm5/state.h"

/* W8: each game's rules are its own (games/<game>/state.h); the cases below name the game first, as before. */
enum { FI_STATE_FH2 = 1, FI_STATE_FM5 = 2 };
typedef struct {
    unsigned game;
    int screen;
    unsigned lobby;
    int matchmaking;
    const char *seat_kind;
} TestStateInput;
static FiStateInput test_input(const TestStateInput *in) {
    FiStateInput out = {in->screen, in->lobby, in->matchmaking, in->seat_kind};
    return out;
}
static void test_state_of(const TestStateInput *in, FiState *out) {
    FiStateInput game = test_input(in);
    if (in->game == FI_STATE_FH2) {
        fi_fh2_state_of(&game, out);
    } else if (in->game == FI_STATE_FM5) {
        fi_fm5_state_of(&game, out);
    } else { /* a game without a state report (it posts nothing): nothing known */
        FiState none = {"", 0, in->screen < 0 ? -1 : in->screen, 0, 0, 0, in->matchmaking != 0, "", in->lobby ? fi_state_seat(&game) : "", 0};
        *out = none;
    }
}
static const char *test_state_mode(const TestStateInput *in) {
    FiStateInput game = test_input(in);
    return in->game == FI_STATE_FH2 ? fi_fh2_state_mode(&game) : in->game == FI_STATE_FM5 ? fi_fm5_state_mode(&game) : 0;
}
#define FiStateInput TestStateInput
#define fi_state_of test_state_of
#define fi_state_mode test_state_mode
#define fi_state_fh2_name fi_fh2_state_name

static int failures, checks;
#define CHECK(condition)                                          \
    do {                                                          \
        ++checks;                                                 \
        if (!(condition)) {                                       \
            printf("FAILED line %d: %s\n", __LINE__, #condition); \
            ++failures;                                           \
        }                                                         \
    } while (0)

typedef struct {
    unsigned game;
    int screen;
    unsigned lobby;
    const char *mode; /* 0: omitted */
    int loaded, racing, in_event, can_accept;
    const char *what;
} Row;

#define H FI_STATE_FH2
#define M FI_STATE_FM5
static const Row rows[] = {
    /* FH2: no fresh rich presence */
    {H, -1, 0, 0, 0, 0, 0, 0, "fh2 screen unknown"},
    {H, -1, 2, 0, 0, 0, 0, 0, "fh2 screen unknown, connected free roam"},
    {H, -1, 1, 0, 0, 0, 1, 0, "fh2 screen unknown, connected Road Trip (H8's gate holds)"},
    /* menus / title */
    {H, 0, 0, "menus", 0, 0, 0, 0, "fh2 INVALID"},
    {H, 1, 0, "menus", 0, 0, 0, 0, "fh2 SPLASH"},
    {H, 1, 2, "menus", 0, 0, 0, 0, "fh2 SPLASH while a free roam connection is kept"},
    /* race screens 4-8 and 18 */
    {H, 4, 0, "race", 1, 1, 1, 0, "fh2 EVENT_CIRCUIT_OR_P2P"},
    {H, 5, 0, "race", 1, 1, 1, 0, "fh2 EVENT_STREET"},
    {H, 6, 0, "race", 1, 1, 1, 0, "fh2 EVENT_CROSSCOUNTRY"},
    {H, 7, 0, "race", 1, 1, 1, 0, "fh2 EVENT_SHOWCASE"},
    {H, 8, 0, "race", 1, 1, 1, 0, "fh2 EVENT_SHOWCASE_GENERIC"},
    {H, 18, 2, "race", 1, 1, 1, 0, "fh2 ONLINE_RACE in online free roam"},
    {H, 18, 1, "race", 1, 1, 1, 0, "fh2 ONLINE_RACE in a Road Trip"},
    /* online free roam (connected lobby type 2) */
    {H, 15, 2, "freeroam", 1, 0, 0, 1, "fh2 ONLINE_FREEROAM connected"},
    {H, 2, 2, "freeroam", 1, 0, 0, 1, "fh2 FREEROAM screen, connected free roam"},
    {H, 13, 2, "freeroam", 1, 0, 0, 1, "fh2 GARAGE in online free roam"},
    {H, 16, 2, "freeroam", 1, 0, 0, 1, "fh2 ONLINE_KING in online free roam"},
    {H, 15, 0, "freeroam", 1, 0, 0, 1, "fh2 ONLINE_FREEROAM before the OpenConnection"},
    /* solo free roam (no session) */
    {H, 2, 0, "solo", 1, 0, 0, 1, "fh2 FREEROAM offline (Horizon Solo)"},
    {H, 9, 0, "solo", 1, 0, 0, 1, "fh2 BUCKETLIST offline"},
    {H, 10, 0, "solo", 1, 0, 0, 1, "fh2 PHOTO offline"},
    {H, 11, 0, "solo", 1, 0, 0, 1, "fh2 AUTOSHOW offline"},
    {H, 12, 0, "solo", 1, 0, 0, 1, "fh2 PAINTSHOP offline"},
    {H, 13, 0, "solo", 1, 0, 0, 1, "fh2 GARAGE offline"},
    /* Road Trip */
    {H, 14, 1, "roadtrip", 1, 0, 1, 0, "fh2 ONLINE_ROADTRIP connected type 1"},
    {H, 2, 1, "roadtrip", 1, 0, 1, 0, "fh2 FREEROAM screen in a Road Trip lobby"},
    {H, 14, 0, "roadtrip", 1, 0, 0, 0, "fh2 ONLINE_ROADTRIP before the OpenConnection"},
    {H, 3, 0, "roadtrip", 1, 0, 0, 0, "fh2 EVENT_ROADTRIP"},
    /* car meet */
    {H, 21, 3, "carmeet", 1, 0, 1, 0, "fh2 CAR_MEET connected type 3"},
    {H, 21, 6, "carmeet", 1, 0, 1, 0, "fh2 CAR_MEET connected type 6"},
    {H, 2, 3, "carmeet", 1, 0, 1, 0, "fh2 FREEROAM screen in a car meet lobby"},
    {H, 21, 0, "carmeet", 1, 0, 0, 0, "fh2 CAR_MEET before the OpenConnection"},
    /* not confidently known: no mode */
    {H, 16, 0, 0, 1, 0, 0, 0, "fh2 ONLINE_KING with no session"},
    {H, 17, 0, 0, 1, 0, 0, 0, "fh2 ONLINE_INFECTED with no session"},
    {H, 19, 0, 0, 1, 0, 0, 0, "fh2 ONLINE_BUCKETLIST with no session"},
    {H, 20, 0, 0, 1, 0, 0, 0, "fh2 ONLINE_WAGER with no session"},
    {H, 15, 7, 0, 1, 0, 1, 0, "fh2 connected with an unknown lobby type (7)"},
    {H, 22, 0, 0, 1, 0, 0, 0, "fh2 ISLAND_* (22)"},
    {H, 37, 2, 0, 1, 0, 0, 0, "fh2 ISLAND_* (37) in online free roam"},
    {H, 200, 0, 0, 1, 0, 0, 0, "fh2 unmapped screen"},
    /* FM5 */
    {M, -1, 0, 0, 0, 0, 0, 0, "fm5 screen unknown (walk failed / hoppers not loaded)"},
    {M, -1, 5, 0, 0, 0, 1, 0, "fm5 screen unknown in a private match"},
    {M, 101, 0, "menus", 1, 0, 0, 0, "fm5 main menu"},
    {M, 67, 0, "menus", 1, 0, 0, 1, "fm5 hoppers"},
    {M, 34, 0, "menus", 1, 0, 0, 0, "fm5 joining"},
    {M, 98, 0, "race", 1, 1, 1, 0, "fm5 race load"},
    {M, 68, 0, "race", 1, 1, 1, 0, "fm5 race"},
    {M, 68, 5, "race", 1, 1, 1, 0, "fm5 race of a private match"},
    {M, 110, 5, "private", 1, 0, 1, 0, "fm5 private match lobby"},
    {M, 155, 5, "private", 1, 0, 1, 0, "fm5 private match results"},
    {M, 67, 5, "private", 1, 0, 1, 0, "fm5 hoppers with the private kind still 5 (leaving it)"},
    {M, 110, 7, 0, 1, 0, 1, 0, "fm5 public lobby (Waiting-to-Start)"},
    {M, 110, 0, 0, 1, 0, 0, 0, "fm5 lobby screen, no lobby object"},
    {M, 154, 0, 0, 1, 0, 0, 0, "fm5 results, no lobby"},
    {M, 211, 0, 0, 1, 0, 0, 0, "fm5 results 211"},
    {M, 7, 0, 0, 1, 0, 0, 0, "fm5 unmapped screen"},
    /* no game */
    {0, 2, 0, 0, 0, 0, 0, 0, "no game"},
};

static int same_mode(const char *a, const char *b) { return (!a && !b) || (a && b && !strcmp(a, b)); }

static void mapping(void) {
    int bad = 0;
    for (size_t i = 0; i < sizeof(rows) / sizeof(rows[0]); ++i) {
        const Row *r = &rows[i];
        FiStateInput in = {r->game, r->screen, r->lobby, 0, ""};
        FiState s;
        fi_state_of(&in, &s);
        int ok = same_mode(fi_state_mode(&in), r->mode) && same_mode(s.mode, r->mode) && s.loaded == r->loaded &&
                 s.racing == r->racing && s.in_event == r->in_event && s.can_accept_invite == r->can_accept &&
                 s.screen == (r->screen < 0 ? -1 : r->screen);
        ++checks;
        if (!ok) {
            ++failures, ++bad;
            printf("FAILED row %u (%s): mode %s (want %s) loaded %d racing %d inEvent %d canAccept %d\n", (unsigned)i, r->what,
                   s.mode ? s.mode : "<none>", r->mode ? r->mode : "<none>", s.loaded, s.racing, s.in_event,
                   s.can_accept_invite);
        }
    }
    printf("mapping: %u rows, %d failed\n", (unsigned)(sizeof(rows) / sizeof(rows[0])), bad);
}

static const char *body_of(const FiStateInput *in, char *out, size_t cap) {
    FiState s;
    fi_state_of(in, &s);
    return fi_state_json(&s, out, cap) ? out : "<none>";
}

static void json(void) {
    char out[FI_STATE_BODY_MAX];
    FiStateInput in = {FI_STATE_FH2, 15, 2, 1, "open"};
    CHECK(!strcmp(body_of(&in, out, sizeof(out)),
                  "{\"game\":\"fh2\",\"loaded\":true,\"screen\":15,\"racing\":false,\"activity\":\"ONLINE_FREEROAM\","
                  "\"inEvent\":false,\"canAcceptInvite\":true,\"lobbyKind\":\"open\",\"matchmaking\":true,\"mode\":\"freeroam\"}"));
    /* unknown: mode omitted, screen -1, activity empty */
    FiStateInput unknown = {FI_STATE_FH2, -1, 0, 0, "open"};
    CHECK(!strcmp(body_of(&unknown, out, sizeof(out)),
                  "{\"game\":\"fh2\",\"loaded\":false,\"screen\":-1,\"racing\":false,\"activity\":\"\",\"inEvent\":false,"
                  "\"canAcceptInvite\":false,\"lobbyKind\":\"\",\"matchmaking\":false}"));
    CHECK(!strstr(out, "mode"));
    FiStateInput island = {FI_STATE_FH2, 30, 2, 0, "private"};
    CHECK(!strcmp(body_of(&island, out, sizeof(out)),
                  "{\"game\":\"fh2\",\"loaded\":true,\"screen\":30,\"racing\":false,\"activity\":\"\",\"inEvent\":false,"
                  "\"canAcceptInvite\":false,\"lobbyKind\":\"private\",\"matchmaking\":false}"));
    /* FM5: a private match's race; lobbyKind from the game's own kind 5, whatever the seat says */
    FiStateInput race = {FI_STATE_FM5, 68, 5, 0, "open"};
    CHECK(!strcmp(body_of(&race, out, sizeof(out)),
                  "{\"game\":\"fm5\",\"loaded\":true,\"screen\":68,\"racing\":true,\"activity\":\"\",\"inEvent\":true,"
                  "\"canAcceptInvite\":false,\"lobbyKind\":\"private\",\"matchmaking\":false,\"mode\":\"race\"}"));
    FiStateInput hoppers = {FI_STATE_FM5, 67, 0, 1, "private"};
    CHECK(!strcmp(body_of(&hoppers, out, sizeof(out)),
                  "{\"game\":\"fm5\",\"loaded\":true,\"screen\":67,\"racing\":false,\"activity\":\"\",\"inEvent\":false,"
                  "\"canAcceptInvite\":true,\"lobbyKind\":\"\",\"matchmaking\":true,\"mode\":\"menus\"}"));
    /* lobbyKind: only "open"/"private" from the seat, only while in a lobby */
    FiStateInput odd = {FI_STATE_FH2, 15, 2, 0, "weird\"kind"};
    body_of(&odd, out, sizeof(out));
    CHECK(strstr(out, "\"lobbyKind\":\"\"") != 0);
    FiStateInput solo = {FI_STATE_FH2, 2, 0, 0, "private"};
    body_of(&solo, out, sizeof(out));
    CHECK(strstr(out, "\"lobbyKind\":\"\"") != 0 && strstr(out, "\"mode\":\"solo\"}") != 0);
    FiStateInput nul = {FI_STATE_FH2, 2, 0, 0, 0};
    CHECK(strcmp(body_of(&nul, out, sizeof(out)), "<none>") != 0);
    /* every rich-presence name 0..21 is in its "activity" */
    FiStateInput meet = {FI_STATE_FH2, 21, 3, 0, ""};
    body_of(&meet, out, sizeof(out));
    CHECK(strstr(out, "\"activity\":\"CAR_MEET\"") != 0 && strstr(out, "\"mode\":\"carmeet\"") != 0);
    CHECK(!strcmp(fi_state_fh2_name(0), "INVALID") && !strcmp(fi_state_fh2_name(18), "ONLINE_RACE") &&
          !strcmp(fi_state_fh2_name(22), "") && !strcmp(fi_state_fh2_name(-1), ""));
    /* escaping: quote, backslash, control characters; screen numbers of any sign */
    FiState s = {"fh2", 1, -12345, 0, 0, 0, 0, "a\"b\\c\n\x01" "d", "", "x\ty"};
    CHECK(fi_state_json(&s, out, sizeof(out)) != 0);
    CHECK(!strcmp(out, "{\"game\":\"fh2\",\"loaded\":true,\"screen\":-12345,\"racing\":false,\"activity\":\"a\\\"b\\\\c\\u000a\\u0001d\","
                       "\"inEvent\":false,\"canAcceptInvite\":false,\"lobbyKind\":\"\",\"matchmaking\":false,\"mode\":\"x\\u0009y\"}"));
    /* too small: 0 and an empty string, never a cut body */
    char small[40];
    size_t n = fi_state_json(&s, small, sizeof(small));
    CHECK(n == 0 && small[0] == 0);
    char exact[FI_STATE_BODY_MAX];
    size_t full = fi_state_json(&s, exact, sizeof(exact));
    CHECK(full && fi_state_json(&s, exact, full) == 0 && fi_state_json(&s, exact, full + 1) == full);
    /* the longest body fits FI_STATE_BODY_MAX */
    FiState l = {"fh2", 1, -2147483647 - 1, 1, 1, 1, 1, "EVENT_SHOWCASE_GENERIC", "private", "freeroam"};
    n = fi_state_json(&l, out, sizeof(out));
    CHECK(n > 0 && n < FI_STATE_BODY_MAX && strstr(out, "\"screen\":-2147483648,") != 0);
    printf("json: done\n");
}

static void schedule(void) {
    static FiStateSchedule s;
    const char *a = "{\"a\":1}", *b = "{\"a\":2}";
    size_t na = strlen(a), nb = strlen(b);
    unsigned long long t = 100000;
    memset(&s, 0, sizeof(s));
    /* the first body goes at once */
    CHECK(fi_state_due(&s, t, a, na));
    fi_state_sent(&s, t, a, na);
    CHECK(fi_state_result(&s, t, 204) == FI_STATE_RESULT_OK); /* the first ok is logged once */
    /* unchanged: nothing until 10 s */
    CHECK(!fi_state_due(&s, t + 499, a, na));
    CHECK(!fi_state_due(&s, t + 5000, a, na));
    CHECK(!fi_state_due(&s, t + 9999, a, na));
    CHECK(fi_state_due(&s, t + 10000, a, na));
    fi_state_sent(&s, t + 10000, a, na);
    CHECK(fi_state_result(&s, t + 10000, 204) == 0); /* the same kind: not logged again */
    t += 10000;
    /* a change: at once, but never within 500 ms of the last post (coalesced) */
    CHECK(!fi_state_due(&s, t + 100, b, nb));
    CHECK(!fi_state_due(&s, t + 499, b, nb));
    CHECK(fi_state_due(&s, t + 500, b, nb));
    fi_state_sent(&s, t + 500, b, nb);
    fi_state_result(&s, t + 500, 204);
    t += 500;
    /* a flapping state is at most one post per 500 ms */
    unsigned posts = 0;
    for (unsigned long long at = t + 1; at <= t + 5000; at += 50) {
        const char *now = (at / 50) % 2 ? a : b;
        if (fi_state_due(&s, at, now, strlen(now))) {
            fi_state_sent(&s, at, now, strlen(now));
            fi_state_result(&s, at, 204);
            ++posts;
        }
    }
    CHECK(posts >= 9 && posts <= 10);
    printf("schedule: %u posts in 5 s of a state changing every 50 ms\n", posts);
    /* the same body changed and back within the window: nothing to post */
    t = s.last_at;
    const char *last = s.last_size == na ? a : b;
    CHECK(!fi_state_due(&s, t + 600, last, strlen(last)));
    /* an empty or oversized body is never posted */
    char big[FI_STATE_BODY_MAX + 1];
    memset(big, 'x', sizeof(big));
    CHECK(!fi_state_due(&s, t + 20000, big, sizeof(big)));
    CHECK(!fi_state_due(&s, t + 20000, a, 0));

    /* 404: logged once, then nothing for 60 s (changes included), then one post asks again */
    memset(&s, 0, sizeof(s));
    t = 200000;
    CHECK(fi_state_due(&s, t, a, na));
    fi_state_sent(&s, t, a, na);
    CHECK(fi_state_result(&s, t, 404) == FI_STATE_RESULT_GONE);
    CHECK(!fi_state_due(&s, t + 10000, a, na));
    CHECK(!fi_state_due(&s, t + 30000, b, nb));
    CHECK(!fi_state_due(&s, t + 59999, b, nb));
    CHECK(fi_state_due(&s, t + 60000, b, nb));
    fi_state_sent(&s, t + 60000, b, nb);
    CHECK(fi_state_result(&s, t + 60000, 404) == 0); /* still 404: not logged again */
    CHECK(!fi_state_due(&s, t + 60000 + 59999, a, na));
    CHECK(fi_state_due(&s, t + 120000, a, na));
    fi_state_sent(&s, t + 120000, a, na);
    CHECK(fi_state_result(&s, t + 120000, 204) == FI_STATE_RESULT_OK); /* the launcher was updated: logged, normal again */
    CHECK(fi_state_due(&s, t + 120500, b, nb));

    /* 401: logged once, the 10 s cadence only (a change does not hurry it), back to normal after a 204 */
    memset(&s, 0, sizeof(s));
    t = 300000;
    fi_state_sent(&s, t, a, na);
    CHECK(fi_state_result(&s, t, 401) == FI_STATE_RESULT_REFUSED);
    CHECK(!fi_state_due(&s, t + 600, b, nb));
    CHECK(!fi_state_due(&s, t + 9999, b, nb));
    CHECK(fi_state_due(&s, t + 10000, b, nb));
    fi_state_sent(&s, t + 10000, b, nb);
    CHECK(fi_state_result(&s, t + 10000, 401) == 0);
    fi_state_sent(&s, t + 20000, b, nb);
    CHECK(fi_state_result(&s, t + 20000, 403) == 0); /* 403 is the same kind */
    /* another status, then no answer: each a new kind, logged once each */
    fi_state_sent(&s, t + 30000, b, nb);
    CHECK(fi_state_result(&s, t + 30000, 500) == FI_STATE_RESULT_STATUS);
    CHECK(!fi_state_due(&s, t + 30600, a, na));
    CHECK(fi_state_due(&s, t + 40000, a, na));
    fi_state_sent(&s, t + 40000, a, na);
    CHECK(fi_state_result(&s, t + 40000, 429) == 0);
    fi_state_sent(&s, t + 50000, a, na);
    CHECK(fi_state_result(&s, t + 50000, 0) == FI_STATE_RESULT_NO_ANSWER);
    CHECK(!fi_state_due(&s, t + 55000, b, nb));
    CHECK(fi_state_due(&s, t + 60000, b, nb));
    fi_state_sent(&s, t + 60000, b, nb);
    CHECK(fi_state_result(&s, t + 60000, 204) == FI_STATE_RESULT_OK);
    CHECK(fi_state_due(&s, t + 60500, a, na));

    /* over a simulated minute of a launcher answering 401: never more than one post per 10 s */
    memset(&s, 0, sizeof(s));
    posts = 0;
    for (unsigned long long at = 400000; at < 460000; at += 200) {
        const char *now = (at / 200) % 3 ? a : b;
        if (fi_state_due(&s, at, now, strlen(now))) {
            fi_state_sent(&s, at, now, strlen(now));
            fi_state_result(&s, at, 401);
            ++posts;
        }
    }
    CHECK(posts == 6);
    printf("schedule: %u posts in 60 s against a 401\n", posts);
}

int main(void) {
    mapping();
    json();
    schedule();
    printf("v4_state_test: %d checks, %d failed\n", checks, failures);
    return failures ? 1 : 0;
}
