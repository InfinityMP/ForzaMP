/* ForzaMP hook, GPL-3.0-or-later (see LICENSE).

   4.0 (the ForzaMP launcher's docs/HOOK.md 4.2 A3): POST /local/v1/game/state, hook -> launcher, its body and its schedule.
   Header only and pure: launch.c gathers what every game shares (FiStateEnv) and sends (launch_v4_state_thread); the state
   itself is the running game's (FiGameOps report_state, its rules in games/<game>/state.h; a game without one reports
   nothing). tests/v4_state_test.c checks every rule here without a game.

   The body (exact field names, the launcher's contract; `mode` is left out when it is not known, never guessed):
     {"game":"<the game's id>","loaded":b,"screen":<raw id, -1 unknown>,"racing":b,"activity":"<raw name or empty>","inEvent":b,
      "canAcceptInvite":b,"lobbyKind":"open"|"private"|"","matchmaking":b[,"mode":"<mode>"]} */
#ifndef FI_GAME_STATE_H
#define FI_GAME_STATE_H

#define FI_STATE_BODY_MAX 384u
#define FI_STATE_MIN_MS 500u     /* the launcher's route bucket is 20 burst, 2/s: never two posts closer than this */
#define FI_STATE_EVERY_MS 10000u /* at least this often when nothing changed (stale after 30 s on the launcher) */
#define FI_STATE_GONE_MS 60000u  /* a 404 (an older launcher without the route): nothing until this has passed */

/* What launch.c keeps for every game: the screen and lobby kind its watch rows last reported (Event 9 and 10, game_profile.h
   FI_WATCH_EVENT_SCREEN / FI_WATCH_EVENT_LOBBY_KIND; -1 and 0 when none or unknown), whether its own momatch request opened
   within the last 8 s (net.c), and the launcher's lobbySeat "kind" ("open", "private"; "" none). */
typedef struct {
    int watch_screen;
    unsigned watch_lobby;
    int matchmaking;
    const char *seat_kind;
} FiStateEnv;

/* A game's inputs to its state (games/<game>/state.h). */
typedef struct {
    int screen;             /* the raw id, -1 unknown */
    unsigned lobby;         /* the game's lobby, 0 none (what the number means is the game's) */
    int matchmaking;        /* 0 / 1 */
    const char *seat_kind;  /* "open", "private", "" or 0: reported only while the game is in a lobby */
} FiStateInput;

typedef struct {
    const char *game;
    int loaded, screen, racing, in_event, can_accept_invite, matchmaking;
    const char *activity, *lobby_kind;
    const char *mode; /* 0: not known, left out of the body */
} FiState;

static inline int fi_state_same(const char *a, const char *b) {
    size_t i = 0;
    if (!a || !b) return 0;
    while (a[i] && a[i] == b[i]) ++i;
    return a[i] == b[i];
}

/* The seat's kind as the body may carry it: "open" or "private", else "". */
static inline const char *fi_state_seat(const FiStateInput *in) {
    return in->seat_kind && (fi_state_same(in->seat_kind, "open") || fi_state_same(in->seat_kind, "private")) ? in->seat_kind
                                                                                                                : "";
}

typedef struct {
    char *out;
    size_t cap, n;
    int ok;
} FiStateWriter;

static inline void fi_state_put(FiStateWriter *w, const char *text) {
    for (size_t i = 0; text[i]; ++i) {
        if (w->n + 1 >= w->cap) {
            w->ok = 0;
            return;
        }
        w->out[w->n++] = text[i];
    }
}

/* A JSON string: '"' and '\\' escaped, control characters as \u00XX. */
static inline void fi_state_put_string(FiStateWriter *w, const char *text) {
    static const char hex[] = "0123456789abcdef";
    char one[7];
    fi_state_put(w, "\"");
    for (size_t i = 0; text && text[i]; ++i) {
        unsigned char c = (unsigned char)text[i];
        if (c == '"' || c == '\\') {
            one[0] = '\\', one[1] = (char)c, one[2] = 0;
        } else if (c < 0x20) {
            one[0] = '\\', one[1] = 'u', one[2] = '0', one[3] = '0', one[4] = hex[c >> 4], one[5] = hex[c & 15], one[6] = 0;
        } else {
            one[0] = (char)c, one[1] = 0;
        }
        fi_state_put(w, one);
    }
    fi_state_put(w, "\"");
}

static inline void fi_state_put_int(FiStateWriter *w, int value) {
    char digits[16], text[16];
    size_t n = 0, k = 0;
    unsigned v = value < 0 ? 0u - (unsigned)value : (unsigned)value;
    do {
        digits[n++] = (char)('0' + v % 10u);
        v /= 10u;
    } while (v);
    if (value < 0) text[k++] = '-';
    while (n) text[k++] = digits[--n];
    text[k] = 0;
    fi_state_put(w, text);
}

static inline void fi_state_put_bool(FiStateWriter *w, const char *key, int value) {
    fi_state_put(w, key);
    fi_state_put(w, value ? "true" : "false");
}

/* The body into `out` (NUL-terminated): its length, 0 when it does not fit. Pure. */
static inline size_t fi_state_json(const FiState *s, char *out, size_t cap) {
    FiStateWriter w = {out, cap, 0, cap != 0};
    fi_state_put(&w, "{\"game\":");
    fi_state_put_string(&w, s->game);
    fi_state_put_bool(&w, ",\"loaded\":", s->loaded);
    fi_state_put(&w, ",\"screen\":");
    fi_state_put_int(&w, s->screen);
    fi_state_put_bool(&w, ",\"racing\":", s->racing);
    fi_state_put(&w, ",\"activity\":");
    fi_state_put_string(&w, s->activity);
    fi_state_put_bool(&w, ",\"inEvent\":", s->in_event);
    fi_state_put_bool(&w, ",\"canAcceptInvite\":", s->can_accept_invite);
    fi_state_put(&w, ",\"lobbyKind\":");
    fi_state_put_string(&w, s->lobby_kind);
    fi_state_put_bool(&w, ",\"matchmaking\":", s->matchmaking);
    if (s->mode) {
        fi_state_put(&w, ",\"mode\":");
        fi_state_put_string(&w, s->mode);
    }
    fi_state_put(&w, "}");
    if (!w.ok) {
        if (cap) out[0] = 0;
        return 0;
    }
    out[w.n] = 0;
    return w.n;
}

/* ------------------------------------------------------------ the schedule
   A post goes out when the body changed since the last post, or FI_STATE_EVERY_MS after it when it did not; never within
   FI_STATE_MIN_MS of the last one (changes in between are coalesced: the body then current goes). A 404 holds everything for
   FI_STATE_GONE_MS (then one post asks again); after a 401 or any other failure only the FI_STATE_EVERY_MS cadence posts (a
   change does not hurry it) until a post succeeds again. fi_state_result says when its
   result is a new kind (ok, 404, refused, another status, no answer), the only time the caller logs. */
enum { FI_STATE_RESULT_NONE = 0, FI_STATE_RESULT_OK, FI_STATE_RESULT_GONE, FI_STATE_RESULT_REFUSED, FI_STATE_RESULT_STATUS,
       FI_STATE_RESULT_NO_ANSWER };

typedef struct {
    unsigned long long last_at;    /* the last post's tick */
    unsigned long long hold_until; /* a 404's hold */
    int posted;                    /* a post went out */
    int result;                    /* FI_STATE_RESULT_* of the last post */
    size_t last_size;
    char last[FI_STATE_BODY_MAX];  /* the last posted body */
} FiStateSchedule;

/* 1 when `body` (`size` bytes) is to be posted at `now`; the caller then posts it and calls fi_state_sent. Pure. */
static inline int fi_state_due(const FiStateSchedule *s, unsigned long long now, const char *body, size_t size) {
    if (!size || size >= FI_STATE_BODY_MAX) return 0;
    if (!s->posted) return 1;
    if (now < s->hold_until) return 0;
    if (now - s->last_at < FI_STATE_MIN_MS) return 0;
    if (now - s->last_at >= FI_STATE_EVERY_MS) return 1;
    if (s->result != FI_STATE_RESULT_OK) return 0; /* a failing launcher: only the cadence, a change does not hurry it */
    int same = size == s->last_size;
    for (size_t i = 0; same && i < size; ++i) same = body[i] == s->last[i];
    return !same;
}

/* A post of `body` at `now`. */
static inline void fi_state_sent(FiStateSchedule *s, unsigned long long now, const char *body, size_t size) {
    s->posted = 1;
    s->last_at = now;
    s->last_size = size < FI_STATE_BODY_MAX ? size : 0;
    for (size_t i = 0; i < s->last_size; ++i) s->last[i] = body[i];
}

/* Its HTTP status (0: no answer): the result kind when it differs from the last post's (the caller logs it), 0 when the same. */
static inline int fi_state_result(FiStateSchedule *s, unsigned long long now, unsigned status) {
    int result = status >= 200 && status < 300 ? FI_STATE_RESULT_OK
                 : status == 404               ? FI_STATE_RESULT_GONE
                 : status == 401 || status == 403 ? FI_STATE_RESULT_REFUSED
                 : status                      ? FI_STATE_RESULT_STATUS
                                               : FI_STATE_RESULT_NO_ANSWER;
    s->hold_until = result == FI_STATE_RESULT_GONE ? now + FI_STATE_GONE_MS : 0;
    if (result == s->result) return 0;
    s->result = result;
    return result;
}
#endif
