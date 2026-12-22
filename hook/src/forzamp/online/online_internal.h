/* ForzaMP hook, GPL-3.0-or-later (see LICENSE).

   What the online modules share (docs/contracts/MOD_ONLINE.md, MOD_OVERLAY.md): online_session.c owns the session, the
   presences and the roster thread; online_lobby.c the lobby the roster shows, the PIN join, the leave and the lobby intents;
   online_invites.c the friends list, the invites inbox and the invites sent; online_overlay.c the overlay's view and toasts
   (GET /local/v1/overlay/view, /local/v1/toasts and their actions); online_texts.c the words, en and pt-BR.
   Locks: every module has its own; none is held across a call into another module or out of the hook, except the session's
   own on_lock, which is never held while another module's lock is taken. */
#ifndef FI_ONLINE_INTERNAL_H
#define FI_ONLINE_INTERNAL_H
#include "online.h"
#include "../json_read.h"
#include "../../core/support.h"

#define FI_ON_BEARER_MAX 1024u
#define FI_ON_TAG_MAX 20u /* a gamertag (3-16) and its NUL */
#define FI_ON_ID_MAX 65u /* an id the server makes (1-64, LOBBY_API.md 8.1) and its NUL */

/* -------------------------------------------------------------------------------------------- failures (SeatApi.Failure) */
enum { ON_OK, ON_GONE, ON_REFUSED, ON_TRANSIENT, ON_BUSY, ON_SIGNED_OUT, ON_LIMITED, ON_GAME, ON_LAPSED, ON_QUEUED };

typedef struct {
    int kind;
    unsigned seconds;
    char code[48];
    const char *message; /* static ASCII text without quotes */
} OnFailure;

static inline int fi_on_code_is(const OnFailure *f, const char *code) {
    size_t n = text_length(code);
    return n == text_length(f->code) && memory_equal(f->code, code, n);
}

/* -------------------------------------------------------------------------------------------- JSON out */
typedef struct {
    char *p;
    size_t cap, n;
    int over;
} FiJw;

static inline void jw_init(FiJw *o, char *p, size_t cap) {
    o->p = p;
    o->cap = cap;
    o->n = 0;
    o->over = cap == 0;
    if (cap) p[0] = 0;
}
static inline void jw_n(FiJw *o, const char *text, size_t n) {
    if (o->over || o->n + n >= o->cap) {
        o->over = 1;
        return;
    }
    memory_copy(o->p + o->n, text, n);
    o->n += n;
    o->p[o->n] = 0;
}
static inline void jw_s(FiJw *o, const char *text) {
    jw_n(o, text, text_length(text));
}
static inline void jw_u64(FiJw *o, unsigned long long v) {
    char digits[24];
    size_t n = sizeof(digits);
    do {
        digits[--n] = (char)('0' + v % 10u);
        v /= 10u;
    } while (v && n);
    jw_n(o, digits + n, sizeof(digits) - n);
}
/* `text` (`n` bytes, UTF-8) as the inside of a JSON string: quotes, backslashes and control characters escaped. */
static inline void jw_esc(FiJw *o, const char *text, size_t n) {
    static const char hex[] = "0123456789abcdef";
    for (size_t i = 0; i < n; ++i) {
        unsigned char c = (unsigned char)text[i];
        if (c == '"' || c == '\\') {
            char two[2] = {'\\', (char)c};
            jw_n(o, two, 2);
        } else if (c < 0x20) {
            char six[6] = {'\\', 'u', '0', '0', hex[c >> 4], hex[c & 15]};
            jw_n(o, six, 6);
        } else {
            jw_n(o, (const char *)&text[i], 1);
        }
    }
}
/* A JSON string of plain text. */
static inline void jw_str(FiJw *o, const char *text) {
    jw_n(o, "\"", 1);
    jw_esc(o, text, text_length(text));
    jw_n(o, "\"", 1);
}
/* `,"key":` (no comma when `first`). */
static inline void jw_key(FiJw *o, const char *key, int first) {
    if (!first) jw_n(o, ",", 1);
    jw_n(o, "\"", 1);
    jw_s(o, key);
    jw_n(o, "\":", 2);
}
static inline void jw_kstr(FiJw *o, const char *key, const char *value, int first) {
    jw_key(o, key, first);
    jw_str(o, value);
}
/* A text of online_texts.c (already the inside of a JSON string: its non-ASCII letters are \u escapes) with `{name}` and
   `{n}`/`{total}` filled: name escaped, the numbers as digits. */
static inline void jw_text(FiJw *o, const char *text, const char *name, unsigned long long n, unsigned long long total) {
    for (const char *p = text; *p;) {
        /* each character is checked in turn, so nothing past the text's NUL is read */
        if (p[0] == '{' && p[1] == 'n' && p[2] == 'a' && p[3] == 'm' && p[4] == 'e' && p[5] == '}') {
            if (name) jw_esc(o, name, text_length(name));
            p += 6;
            continue;
        }
        if (p[0] == '{' && p[1] == 'n' && p[2] == '}') {
            jw_u64(o, n);
            p += 3;
            continue;
        }
        if (p[0] == '{' && p[1] == 't' && p[2] == 'o' && p[3] == 't' && p[4] == 'a' && p[5] == 'l' && p[6] == '}') {
            jw_u64(o, total);
            p += 7;
            continue;
        }
        jw_n(o, p, 1);
        ++p;
    }
}
static inline void jw_ktext(FiJw *o, const char *key, const char *text, const char *name, int first) {
    jw_key(o, key, first);
    jw_n(o, "\"", 1);
    jw_text(o, text, name, 0, 0);
    jw_n(o, "\"", 1);
}

/* -------------------------------------------------------------------------------------------- JSON in */
/* A string member of 1..cap-1 bytes (json_text's rules: no escapes) into `out`: 1 when there. */
static inline int jr_text(const char *json, size_t n, const char *key, char *out, size_t cap) {
    const char *t = 0;
    size_t size = 0;
    out[0] = 0;
    if (!json || !json_text(json, n, key, &t, &size) || !size || size >= cap) return 0;
    memory_copy(out, t, size);
    out[size] = 0;
    return 1;
}
/* A member that is a JSON integer (digits) or a string of digits into `out` as text: 1 when there. */
static inline int jr_digits(const char *json, size_t n, const char *key, char *out, size_t cap) {
    const char *v = 0, *e = 0;
    out[0] = 0;
    if (jr_text(json, n, key, out, cap)) {
        for (size_t i = 0; out[i]; ++i) {
            if (out[i] < '0' || out[i] > '9') {
                out[0] = 0;
                return 0;
            }
        }
        return 1;
    }
    if (!json || !json_member(json, n, key, &v, &e) || v == e || (size_t)(e - v) >= cap) return 0;
    for (const char *p = v; p < e; ++p) {
        if (*p < '0' || *p > '9') return 0;
    }
    memory_copy(out, v, (size_t)(e - v));
    out[e - v] = 0;
    return 1;
}
static inline int jr_true(const char *json, size_t n, const char *key) {
    const char *v = 0, *e = 0;
    return json && json_member(json, n, key, &v, &e) && e - v == 4 && memory_equal(v, "true", 4);
}
/* The array member `key`: `it` ready for jr_next. */
static inline int jr_array(const char *json, size_t n, const char *key, FiJson *it) {
    const char *v = 0, *e = 0;
    if (!json || !json_member(json, n, key, &v, &e) || e - v < 2 || *v != '[' || e[-1] != ']') return 0;
    it->at = v + 1;
    it->end = e - 1;
    return 1;
}
/* The array's next element: its extent, 1; 0 at its end (or malformed). */
static inline int jr_next(FiJson *it, const char **v, const char **e) {
    json_space(it);
    if (it->at < it->end && *it->at == ',') {
        ++it->at;
        json_space(it);
    }
    if (it->at >= it->end) return 0;
    const char *start = it->at;
    FiJson one = {it->at, it->end};
    if (!json_skip_value(&one)) return 0;
    it->at = one.at;
    *v = start;
    *e = one.at;
    return 1;
}

/* A query value of `name` as a decimal number: 1 found and valid, 0 absent, -1 not a number. */
static inline int fi_on_query_number(const char *query, const char *name, unsigned long long *value) {
    size_t n = text_length(name);
    for (const char *p = query; p && *p;) {
        const char *end = p;
        while (*end && *end != '&') ++end;
        if ((size_t)(end - p) > n && memory_equal(p, name, n) && p[n] == '=') {
            unsigned long long v = 0;
            const char *d = p + n + 1;
            if (d == end) return -1;
            for (; d < end; ++d) {
                if (*d < '0' || *d > '9' || v > 100000000000ull) return -1;
                v = v * 10u + (unsigned)(*d - '0');
            }
            *value = v;
            return 1;
        }
        p = *end ? end + 1 : end;
    }
    return 0;
}

/* {"state":"<state>","message":"<message>"} (LocalApi.State), `message` a text of online_texts.c or plain ASCII. */
static inline unsigned fi_on_state_answer(unsigned status, const char *state, const char *message, char *out, size_t cap,
                                          size_t *size) {
    FiJw o;
    jw_init(&o, out, cap);
    jw_s(&o, "{\"state\":\"");
    jw_s(&o, state);
    jw_s(&o, "\",\"message\":\"");
    jw_text(&o, message ? message : "", 0, 0, 0);
    jw_s(&o, "\"}");
    *size = o.over ? 0 : o.n;
    if (o.over && cap) out[0] = 0;
    return status;
}

static inline int fi_on_same(const char *a, const char *b) {
    size_t n = text_length(a);
    return n == text_length(b) && memory_equal(a, b, n);
}
/* Gamertags compare without case. */
static inline int fi_on_same_tag(const char *a, const char *b) {
    size_t i = 0;
    for (; a[i] && b[i]; ++i) {
        char x = a[i] >= 'A' && a[i] <= 'Z' ? (char)(a[i] + 32) : a[i];
        char y = b[i] >= 'A' && b[i] <= 'Z' ? (char)(b[i] + 32) : b[i];
        if (x != y) return 0;
    }
    return a[i] == b[i];
}
/* A gamertag as the server writes it (3-16 of A-Z a-z 0-9 _ -, and space for older names): 1 when `t` is one. */
static inline int fi_on_tag_ok(const char *t) {
    size_t n = text_length(t);
    if (n < 1 || n > 16) return 0;
    for (size_t i = 0; i < n; ++i) {
        char c = t[i];
        if (!((c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') || (c >= '0' && c <= '9') || c == '_' || c == '-' || c == ' ')) return 0;
    }
    return 1;
}
/* An id the server makes (an invite's, a lobby's): 1-64 of [A-Za-z0-9:._-] (LOBBY_API.md 8.1). */
static inline int fi_on_id_ok(const char *t) {
    size_t n = text_length(t);
    if (n < 1 || n > FI_ON_ID_MAX - 1) return 0;
    for (size_t i = 0; i < n; ++i) {
        char c = t[i];
        if (!((c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') || (c >= '0' && c <= '9') || c == ':' || c == '.' || c == '_' ||
              c == '-')) {
            return 0;
        }
    }
    return 1;
}
/* The game id (X-Fi-Game, lower case) of a profile row: its name in lower case. */
static inline void fi_on_profile_id(const FiGameProfile *row, char out[8]) {
    unsigned i = 0;
    for (; i < sizeof(row->name) && row->name[i] && i < 7; ++i) {
        char c = row->name[i];
        out[i] = c >= 'A' && c <= 'Z' ? (char)(c + 32) : c;
    }
    out[i] = 0;
}
/* The profile row of a game id, 0 for one the hook does not know. */
static inline const FiGameProfile *fi_on_profile_of(const char *id) {
    for (unsigned i = 0; id && i < sizeof(fi_game_profiles) / sizeof(*fi_game_profiles); ++i) {
        char own[8];
        fi_on_profile_id(&fi_game_profiles[i], own);
        size_t n = text_length(own);
        if (n && n == text_length(id) && memory_equal(own, id, n)) return &fi_game_profiles[i];
    }
    return 0;
}

static inline void fi_on_copy(char *out, size_t cap, const char *text) {
    size_t n = text_length(text);
    if (n >= cap) n = cap - 1;
    memory_copy(out, text, n);
    out[n] = 0;
}

/* -------------------------------------------------------------------------------------------- online_session.c */
/* The server presence (the bearer of the roster, lobby, invite and friends routes) into `out`, 1 while the game session is
   seated and signed in on the server; else "" and 0. The caller zeroes its copy. */
int fi_on_presence(char *out, size_t cap);
/* A call answered PRESENCE_NOT_FOUND with that token: the session thread signs in again. */
void fi_on_presence_lost(const char *token);
/* One call to the server: `game` the X-Fi-Game (0: the session's own, "" none). */
unsigned fi_on_server_call(const wchar_t *method, const char *path, const char *bearer, const char *game, const char *body,
                           unsigned timeout_ms, char *out, size_t cap, FiOnlineReply *reply);
/* One call to the Identity Provider with its presence as the bearer (0 when there is none yet). */
unsigned fi_on_idp_call(const wchar_t *method, const char *path, const char *body, unsigned timeout_ms, char *out, size_t cap,
                        FiOnlineReply *reply);
void fi_on_fail(unsigned status, const char *body, size_t n, unsigned retry_after, OnFailure *f);
/* An action's own buffer (so that no lock is held across a call to a server): zeroed, 0 when there is no memory; freed
   zeroed again (it holds tokens and answers). */
void *fi_on_work_new(size_t n);
void fi_on_work_free(void *p, size_t n);
void fi_on_log(const char *a, const char *b, const char *c);
int fi_on_nap(unsigned ms);
int fi_on_stopped(void);
int fi_on_seated(void);
/* The session's game id (X-Fi-Game; "" before the first create), the player's gamertag, the server's base URL (no trailing
   '/') and its host name. */
void fi_on_game(char *out, size_t cap);
void fi_on_name(char *out, size_t cap);
void fi_on_server_url(char *out, size_t cap);
void fi_on_server_host(char *out, size_t cap);
/* The server's clock now, Unix microseconds (this PC's when the server's is not known yet), and an instant as RFC 3339 UTC
   with six fraction digits. */
unsigned long long fi_on_server_us(void);
void fi_on_format_instant(unsigned long long us, char out[28]);
/* A LobbySeat object (`seat`, `n` bytes) from a join or an accept answer becomes the seat answer's lobbySeat at once (the
   roster confirms it); 0 clears it. 1 when it was a seat. */
int fi_on_take_seat(const char *seat, size_t n);

/* -------------------------------------------------------------------------------------------- online_lobby.c */
#define FI_ON_PLAYERS_MAX 32u
typedef struct {
    int in_lobby;
    char lobby_id[FI_ON_ID_MAX], name[72], kind[8], activity[24], leader[FI_ON_TAG_MAX], pin[8];
    unsigned long long capacity;
    unsigned count;
    struct {
        char tag[FI_ON_TAG_MAX], xuid[24];
        int you;
    } players[FI_ON_PLAYERS_MAX];
} FiOnLobby;

/* Each roster answer (GET /seat/v1/lobby, the roster thread), or 0 when there is no seated session. */
void fi_on_lobby_roster(const char *body, size_t n);
/* The lobby as the roster showed it last (the PIN included: never logged). */
void fi_on_lobby_get(FiOnLobby *out);
/* The lobby intents (LAUNCHER_API.md "Lobby move-in"): a move into `seat` (a LobbySeat object), or a leave. */
void fi_on_intent_move(const char *via, const char *seat, size_t n);
void fi_on_intent_leave(void);
unsigned fi_on_intent_answer(const char *query, char *out, size_t cap, size_t *size);
unsigned fi_on_moved_answer(const char *body, size_t n, char *out, size_t cap, size_t *size);
/* The overlay's lobby actions: the status of the action's answer (200 done, 409 refused, 404 gone, 400 invalid), the
   refusal's text in `message` (a text of online_texts.c, or 0). */
unsigned fi_on_lobby_join_pin(const char *pin, const char **message);
unsigned fi_on_lobby_leave(const char **message);

/* -------------------------------------------------------------------------------------------- online_invites.c */
#define FI_ON_FRIENDS_MAX 100u
enum { FI_ON_OFFLINE, FI_ON_ONLINE, FI_ON_PLAYING };
typedef struct {
    char tag[FI_ON_TAG_MAX], xuid[24], game[16], mode[16];
    int state; /* FI_ON_* */
    int sending, sent;
} FiOnFriend;
#define FI_ON_INCOMING_MAX 8u
typedef struct {
    char id[FI_ON_ID_MAX], from[FI_ON_TAG_MAX], activity[24], lobby_kind[8];
    unsigned long long expires_at, stay_ms, seen_at; /* GetTickCount64 */
} FiOnInvite;

/* The overlay asked for its view (the friends list is read from then on) or its toasts (the inbox is read from then on). */
void fi_on_invites_want_friends(void);
void fi_on_invites_want_inbox(void);
/* Copies of the lists (the friends: the order the server gives; the incoming invites: oldest first). Their counts. */
unsigned fi_on_friends_get(FiOnFriend *out, unsigned cap, int *loaded);
unsigned fi_on_incoming_get(FiOnInvite *out, unsigned cap);
/* The overlay's invite actions, as fi_on_lobby_join_pin (they call the server: never on a thread that must answer at once).
   fi_on_invite_check is the send's checks that need no server. An accept or decline that failed for a while (no answer,
   429, a re-sign-in) keeps the invite; one the server settled forgets it. */
unsigned fi_on_invite_check(const char *name, const char **message);
unsigned fi_on_invite_send(const char *name, const char **message);
unsigned fi_on_invite_accept(const char *id, const char **message);
unsigned fi_on_invite_decline(const char *id, const char **message);
void fi_on_invite_dismiss(const char *id);

/* -------------------------------------------------------------------------------------------- online_overlay.c */
/* Something the view or the toasts show changed: their waiting polls look again. */
void fi_on_bump(void);
/* A notice toast of the hook's own (kind: info, success, warning, error), its title a text of online_texts.c with {name}. */
void fi_on_notice(const char *kind, const char *text, const char *name);
/* The same with a body line of plain text (a game's name), 0 none. */
void fi_on_notice_body(const char *kind, const char *text, const char *name, const char *body);
/* The same with {n} and {total} filled, shown `stay_ms` (0: the kind's own time). */
void fi_on_notice_count(const char *kind, const char *text, unsigned long long n, unsigned long long total, unsigned stay_ms);
/* The overlay's routes (fi_online_local): 0 when `route` is not one of them, else the answer's status. */
int fi_on_overlay_route(const char *verb, const char *route, const char *query, const char *body, size_t n, char *out, size_t cap,
                        size_t *size, unsigned *status);
/* The page shows a pane (the overlay's "show"): "" closed. */
int fi_on_page_open(void);

/* -------------------------------------------------------------------------------------------- online_texts.c */
typedef enum {
    T_TITLE, T_GAME, T_LOBBY, T_BACK_TO_GAME, T_OK, T_BACK, T_CANCEL, T_SELECT, T_INVITE, T_TYPE_HINT, T_PLAYING_ON,
    T_PLAYING_OFFLINE, T_COUNT, T_COUNT_OPEN, T_PRIVATE, T_OPEN, T_YOU, T_INVITE_FRIENDS, T_NONE, T_NOT_IN, T_PIN, T_PIN_CAPTION,
    T_JOIN_PIN, T_JOIN_PIN_TITLE, T_JOIN_PIN_BODY, T_JOIN_PIN_YES, T_ERASE, T_LEAVE, T_LEAVE_TITLE, T_LEAVE_BODY,
    T_LEAVE_BODY_PRIVATE, T_LEAVE_BODY_LEADER, T_LEAVE_YES, T_LOAD_GAME, T_WHY_NO_LOBBY, T_WHY_NOT_LEADER, T_INV_TITLE,
    T_INV_SUBTITLE, T_INV_EMPTY, T_INV_SEARCH, T_INV_NO_MATCH, T_PILL_INVITE, T_PILL_INVITED, T_PILL_SENDING, T_PILL_IN_LOBBY,
    T_PILL_NO_LOBBY, T_ONLINE, T_TOAST_TITLE, T_SECONDS, T_HOLD, T_TO_ACCEPT, T_TO_DECLINE, T_NEXT, T_ACT_FREEROAM,
    T_ACT_CARMEET, T_ACT_ROADTRIP, T_ACT_RACE, T_ACT_PRIVATE, T_ELSEWHERE, T_ELSEWHERE_SERVER, T_INVITE_SENT, T_INVITE_FULL,
    T_INVITE_PENDING_LIMIT, T_INVITE_NOT_FRIEND, T_INVITE_FAILED, T_INVITE_BARRED, T_INVITE_EXPIRED, T_INVITE_LOBBY_FULL,
    T_INVITE_CLOSED, T_INVITE_JOIN_FAILED, T_PIN_UNKNOWN, T_PIN_DIGITS, T_PIN_FULL, T_PIN_BARRED, T_PIN_GAME, T_PIN_NOT_SERVED,
    T_PIN_IN_PRIVATE, T_PIN_FAILED, T_TOO_MANY, T_MOVE_STARTED, T_MOVE_INVITE, T_MOVE_MANUAL, T_MOVE_IN_EVENT, T_MOVE_NOT_READY,
    T_MOVE_FAILED, T_LEFT, T_LEFT_SOLO, T_LEFT_MANUAL, T_LEAVE_FAILED, T_NOT_SEATED, T_DECLINE_FAILED,
    T_QUEUE_PLACE, T_QUEUE_SEAT, T_QUEUE_LOST, T_QUEUE_RELEASED, T_TEXT_COUNT
} FiOnText;
/* The text in the game's language (lang.c: en or pt-BR), as the inside of a JSON string. */
const char *fi_on_text(FiOnText id);
/* An activity's words ("freeroam" -> Free Roam), "" for one not known. */
const char *fi_on_activity_text(const char *activity);
#endif
