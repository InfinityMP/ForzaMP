/* ForzaMP hook, GPL-3.0-or-later (see LICENSE).

   The mod's own online session (docs/contracts/MOD_ONLINE.md 3 and 4), for a start by Infinity Launcher: what the ForzaMP
   launcher's SeatSession, Launcher.Session/Lobby/Activity and IdentityApi did, in the hook.
   - The session thread: the Identity Provider's presence and identity tokens, the game session (create, heartbeat at the
     server's nextPollMs, a fresh identity before the token ends, restarts by bootId, lapses, the queue), the server presence
     the roster needs, the game's activity mode, the idle release, and the queue place held while the game plays offline
     (fi_online_queue_hold: its toasts, the seat kept for the next start).
   - The roster thread: GET /seat/v1/lobby as a long poll while the session is seated, so the player's lobby seat (the server's
     placement, a Road Trip or car meet move) is in the next seat answer within a second.
   - fi_online_local: the local API routes launch.c asks, answered in-process with the C# launcher's JSON (lapi.c).
   Every HTTP call is off the game's threads. No hook lock is held across a call out of the hook. Nothing logged holds a
   secret, a token, a key or an address; the server's codes are logged as bare upper-case codes only. */
#include "online.h"
#include "online_internal.h"
#include "../forzamp.h"
#include "../json_read.h"
#include "../../core/logging.h"
#include "../../core/support.h"

#define ON_TIMEOUT_MS 10000u
#define ON_POLL_TIMEOUT_MS 40000u /* the roster long poll: the server holds it up to 25 s */
#define ON_END_TIMEOUT_MS 2000u
#define ON_BODY_MAX 65536u
#define ON_TOKEN_MAX 4096u  /* an identity token */
#define ON_BEARER_MAX 1024u /* a presence token, a session key */
#define ON_TEXT 160u
#define ON_SEAT_MAX 4096u
#define ON_IDLE_MS 90000ull       /* SeatSession.IdleRelease */
#define ON_FIRST_ASK_MS 180000ull /* before the game's first ask, the session is kept this long */
#define ON_STATE_FRESH_MS 30000ull /* GameStates.Stale */
#define ON_ACTIVITY_GAP_MS 2000ull /* SeatSession.ActivityMinGap */
/* The queue place held while the game plays offline (fi_online_queue_hold, MOD_ONLINE.md 3.9). The polls are the heartbeat's
   own (the server's nextPollMs, Retry-After honoured); these only pace what the player is told and how long a granted seat
   waits for the next start of the game. */
#define ON_QUEUE_TOAST_GAP_MS 30000ull   /* a new place is told at most this often (the last change once the gap is over) */
#define ON_QUEUE_TOAST_STAY_MS 8000u     /* how long a place toast shows */
#define ON_QUEUE_SEAT_HOLD_MS 180000ull  /* a seat granted to the held place waits this long for the next start, then goes */
#define ON_QUEUE_SEAT_TOAST_MS 60000ull  /* the "start the game again" toast again this often while the seat waits */
#define ON_QUEUE_SEAT_STAY_MS 15000u     /* how long that toast shows */

/* the failure kinds and OnFailure: online_internal.h */

/* -------------------------------------------------------------------------------------------- state */
static SRWLOCK on_lock = SRWLOCK_INIT;
static volatile LONG on_started, on_stopped;
static FiOnlineIni on_ini;               /* written once before the threads start */
static FiOnlineOrigin on_server, on_idp; /* the same */
static unsigned long long on_begun_at;

/* Under on_lock (the session thread writes, the answers and the roster thread read). */
static struct {
    int have, seated, has_position;
    unsigned long long position, seats_total, seats_free;
    char sid[128], key[ON_BEARER_MAX], boot[96];
    char name[40], game[20], game_base[264], udp[264], xuid[24], profile[264];
} on_s;
static char on_refused[ON_TEXT], on_busy[ON_TEXT];
static int on_busy_refused;
static int on_has_clock;
static long long on_clock_us;                /* the server's clock minus this PC's */
static char on_seat[ON_SEAT_MAX];            /* the answer's lobbySeat object, "" none */
static char on_presence[ON_BEARER_MAX];      /* the server presence (the roster's bearer), "" none */
static char on_state_game[20], on_state_mode[16];
static unsigned long long on_state_at;
static int on_asked;
static unsigned long long on_asked_at;
static int on_hold; /* fi_online_queue_hold: the game plays offline, the session keeps the queue place */

/* The session thread's own. */
static char on_game[20]; /* X-Fi-Game */
static char on_idp_presence[ON_BEARER_MAX];
static char on_id_token[ON_TOKEN_MAX];
static unsigned long long on_id_at, on_id_renew_ms, on_id_due, on_next_poll, on_presence_next, on_presence_last;
static char on_body[ON_BODY_MAX], on_request[ON_TOKEN_MAX + 256];
static char on_sent_mode[16], on_refused_mode[16];
static unsigned long long on_activity_at;
static int on_activity_unserved, on_unstable;
static int on_hold_told;                                  /* a place toast was shown */
static unsigned long long on_hold_told_place, on_hold_told_at, on_hold_seat_at, on_hold_seat_told_at;

/* -------------------------------------------------------------------------------------------- text */
typedef struct {
    char *p;
    size_t cap, n;
    int over;
} OnOut;

static void out_n(OnOut *o, const char *text, size_t n) {
    if (o->over || o->n + n >= o->cap) {
        o->over = 1;
        return;
    }
    memory_copy(o->p + o->n, text, n);
    o->n += n;
    o->p[o->n] = 0;
}
static void out_s(OnOut *o, const char *text) {
    out_n(o, text, text_length(text));
}
/* A JSON string of plain text (the values here hold no quote, backslash or control character: json_text and the settings'
   rules saw to it). */
static void out_q(OnOut *o, const char *text, size_t n) {
    out_n(o, "\"", 1);
    out_n(o, text, n);
    out_n(o, "\"", 1);
}
/* "key":"value", or "key":null when empty. */
static void out_member(OnOut *o, const char *key, const char *value, int comma) {
    if (comma) out_n(o, ",", 1);
    out_q(o, key, text_length(key));
    out_n(o, ":", 1);
    if (value[0]) {
        out_q(o, value, text_length(value));
    } else {
        out_s(o, "null");
    }
}
static void out_u64(OnOut *o, unsigned long long v) {
    char digits[24];
    size_t n = sizeof(digits);
    do {
        digits[--n] = (char)('0' + v % 10u);
        v /= 10u;
    } while (v && n);
    out_n(o, digits + n, sizeof(digits) - n);
}

static void on_copy(char *out, size_t cap, const char *text, size_t n) {
    if (n >= cap) n = cap - 1;
    memory_copy(out, text, n);
    out[n] = 0;
}

static int on_same(const char *a, const char *b) {
    size_t n = text_length(a);
    return n == text_length(b) && memory_equal(a, b, n);
}

static void on_log(const char *a, const char *b, const char *c) {
    static char line[512];
    static SRWLOCK log_lock = SRWLOCK_INIT;
    OnOut o;
    AcquireSRWLockExclusive(&log_lock);
    o.p = line;
    o.cap = sizeof(line);
    o.n = 0;
    o.over = 0;
    line[0] = 0;
    out_s(&o, "ONLINE: ");
    out_s(&o, a);
    out_s(&o, b);
    out_s(&o, c);
    o.over = 0;
    if (o.n + 2 >= o.cap) o.n = o.cap - 3;
    line[o.n] = 0;
    out_s(&o, "\r\n");
    log_append(line);
    ReleaseSRWLockExclusive(&log_lock);
}

/* A token or key that may travel as a bearer or a JSON value: printable ASCII without a space, quote or backslash. */
static int on_token_ok(const char *t, size_t n, size_t cap) {
    if (!n || n >= cap) return 0;
    for (size_t i = 0; i < n; ++i) {
        if (t[i] <= 0x20 || t[i] >= 0x7f || t[i] == '"' || t[i] == '\\') return 0;
    }
    return 1;
}

/* A string member of 1..cap-1 bytes into `out` (json_text's rules): 1 when there. */
static int on_text(const char *json, size_t n, const char *key, char *out, size_t cap) {
    const char *t = 0;
    size_t size = 0;
    out[0] = 0;
    if (!json_text(json, n, key, &t, &size) || !size || size >= cap) return 0;
    on_copy(out, cap, t, size);
    return 1;
}

/* A member that is a JSON integer (digits, an optional '-') into `out` as text: its length, 0 when not that. */
static size_t on_integer(const char *json, size_t n, const char *key, char *out, size_t cap) {
    const char *v = 0, *e = 0;
    out[0] = 0;
    if (!json_member(json, n, key, &v, &e) || v == e || (size_t)(e - v) >= cap) return 0;
    for (const char *p = v; p < e; ++p) {
        if (!((*p >= '0' && *p <= '9') || (p == v && *p == '-' && e - v > 1))) return 0;
    }
    on_copy(out, cap, v, (size_t)(e - v));
    return (size_t)(e - v);
}

static int on_true(const char *json, size_t n, const char *key) {
    const char *v = 0, *e = 0;
    return json_member(json, n, key, &v, &e) && e - v == 4 && memory_equal(v, "true", 4);
}

/* -------------------------------------------------------------------------------------------- time */
static unsigned long long on_unix_us(void) {
    FILETIME now;
    GetSystemTimeAsFileTime(&now);
    unsigned long long ticks = (unsigned long long)now.dwHighDateTime << 32 | now.dwLowDateTime;
    return ticks / 10u - 11644473600ull * 1000000ull;
}

static long long on_days_from_civil(long long y, unsigned m, unsigned d) {
    y -= m <= 2;
    long long era = (y >= 0 ? y : y - 399) / 400;
    unsigned yoe = (unsigned)(y - era * 400);
    unsigned doy = (153u * (m > 2 ? m - 3 : m + 9) + 2u) / 5u + d - 1u;
    unsigned doe = yoe * 365u + yoe / 4u - yoe / 100u + doy;
    return era * 146097 + (long long)doe - 719468;
}

static int on_digits(const char *t, unsigned n, unsigned *out) {
    unsigned v = 0;
    for (unsigned i = 0; i < n; ++i) {
        if (t[i] < '0' || t[i] > '9') return 0;
        v = v * 10u + (unsigned)(t[i] - '0');
    }
    *out = v;
    return 1;
}

/* A wire instant (RFC 3339 UTC, exactly six fraction digits: 2026-12-20T10:00:00.000000Z) as Unix microseconds. */
static int on_instant(const char *t, size_t n, unsigned long long *us) {
    unsigned y, mo, d, h, mi, s, f;
    if (n != 27 || t[4] != '-' || t[7] != '-' || t[10] != 'T' || t[13] != ':' || t[16] != ':' || t[19] != '.' || t[26] != 'Z' ||
        !on_digits(t, 4, &y) || !on_digits(t + 5, 2, &mo) || !on_digits(t + 8, 2, &d) || !on_digits(t + 11, 2, &h) ||
        !on_digits(t + 14, 2, &mi) || !on_digits(t + 17, 2, &s) || !on_digits(t + 20, 6, &f) || y < 1970 || mo < 1 || mo > 12 ||
        d < 1 || d > 31 || h > 23 || mi > 59 || s > 60) {
        return 0;
    }
    long long days = on_days_from_civil(y, mo, d);
    *us = ((unsigned long long)days * 86400ull + h * 3600ull + mi * 60ull + s) * 1000000ull + f;
    return 1;
}

static void on_format_instant(unsigned long long us, char out[28]) {
    unsigned long long secs = us / 1000000ull, f = us % 1000000ull;
    long long z = (long long)(secs / 86400ull) + 719468;
    unsigned long long rest = secs % 86400ull;
    long long era = z / 146097;
    unsigned doe = (unsigned)(z - era * 146097);
    unsigned yoe = (doe - doe / 1460u + doe / 36524u - doe / 146096u) / 365u;
    long long y = (long long)yoe + era * 400;
    unsigned doy = doe - (365u * yoe + yoe / 4u - yoe / 100u);
    unsigned mp = (5u * doy + 2u) / 153u;
    unsigned d = doy - (153u * mp + 2u) / 5u + 1u;
    unsigned m = mp < 10 ? mp + 3 : mp - 9;
    y += m <= 2;
    unsigned parts[6] = {(unsigned)y, m, d, (unsigned)(rest / 3600u), (unsigned)(rest / 60u % 60u), (unsigned)(rest % 60u)};
    static const char seps[6] = {'-', '-', 'T', ':', ':', '.'};
    size_t at = 0;
    for (int i = 0; i < 6; ++i) {
        unsigned width = i == 0 ? 4 : 2, v = parts[i];
        for (unsigned k = width; k > 0; --k) {
            out[at + k - 1] = (char)('0' + v % 10u);
            v /= 10u;
        }
        at += width;
        out[at++] = seps[i];
    }
    for (int k = 5; k >= 0; --k) {
        out[at + (size_t)k] = (char)('0' + f % 10u);
        f /= 10u;
    }
    at += 6;
    out[at++] = 'Z';
    out[at] = 0;
}

/* The answer's serverTime: the server's clock minus this PC's, kept. */
static void on_note_clock(const char *json, size_t n) {
    const char *t = 0;
    size_t size = 0;
    unsigned long long at = 0;
    if (!json_text(json, n, "serverTime", &t, &size) || !on_instant(t, size, &at)) return;
    long long offset = (long long)at - (long long)on_unix_us();
    AcquireSRWLockExclusive(&on_lock);
    on_clock_us = offset;
    on_has_clock = 1;
    ReleaseSRWLockExclusive(&on_lock);
}

/* Sleeps `ms` in short steps; 0 once the session was ended. */
static int on_nap(unsigned ms) {
    while (ms && !on_stopped) {
        unsigned step = ms < 250u ? ms : 250u;
        Sleep(step);
        ms -= step;
    }
    return !on_stopped;
}

/* -------------------------------------------------------------------------------------------- failures */
static int on_code_is(const OnFailure *f, const char *code) {
    return on_same(f->code, code);
}

/* What an answer that is not a success means (SeatApi.Failure, IdentityApi.Failure): one table for every route. */
static void on_fail(unsigned status, const char *body, size_t n, unsigned retry_after, OnFailure *f) {
    const char *v = 0, *e = 0, *c = 0;
    size_t cs = 0;
    unsigned long long ra = 0;
    f->code[0] = 0;
    f->seconds = retry_after > 3600u ? 3600u : retry_after;
    if (status && n && json_member(body, n, "error", &v, &e)) {
        if (json_text(v, (size_t)(e - v), "code", &c, &cs) && cs && cs < sizeof(f->code)) {
            int bare = 1;
            for (size_t i = 0; i < cs; ++i) bare &= (c[i] >= 'A' && c[i] <= 'Z') || (c[i] >= '0' && c[i] <= '9') || c[i] == '_';
            if (bare) on_copy(f->code, sizeof(f->code), c, cs);
        }
        if (!f->seconds && json_u64(v, (size_t)(e - v), "retryAfter", &ra) && ra) f->seconds = ra > 3600u ? 3600u : (unsigned)ra;
    }
    unsigned wait = f->seconds;
    f->kind = ON_TRANSIENT;
    f->message = "The server answered with an error.";
    if (!status) {
        f->message = "Cannot reach the server.";
    } else if (on_code_is(f, "RATE_LIMITED") || status == 429) {
        f->kind = ON_LIMITED;
        f->seconds = wait ? wait : 60u;
        f->message = "Too many tries; waiting.";
    } else if (on_code_is(f, "PRESENCE_NOT_FOUND")) {
        f->kind = ON_SIGNED_OUT;
        f->message = "Signed out: signing in again.";
    } else if (on_code_is(f, "SESSION_NOT_FOUND")) {
        f->kind = ON_GONE;
        f->message = "The game session ended on the server (taken over elsewhere, or ended by its host). Start the game "
                     "again from Infinity Launcher.";
    } else if (on_code_is(f, "SESSION_LAPSED")) {
        f->kind = ON_LAPSED;
        f->message = "The seat lapsed while the game was quiet; taking it again.";
    } else if (on_code_is(f, "SESSION_QUEUED")) {
        f->kind = ON_QUEUED;
        f->message = "Waiting in the queue.";
    } else if (on_code_is(f, "TOKEN_INVALID")) {
        f->message = "Could not sign in.";
    } else if (on_code_is(f, "IDENTITY_UNAVAILABLE") || on_code_is(f, "SERVICE_UNAVAILABLE")) {
        f->seconds = wait ? wait : 5u;
        f->message = "The server is busy.";
    } else if (on_code_is(f, "SHUTTING_DOWN")) {
        f->seconds = wait ? wait : 5u;
        f->message = "The server is restarting.";
    } else if (on_code_is(f, "ADDRESS_UNKNOWN")) {
        f->kind = ON_REFUSED;
        f->message = "The server does not know its own address.";
    } else if (on_code_is(f, "AUDIENCE_NOT_ALLOWED")) {
        f->kind = ON_REFUSED;
        f->message = "This server is not part of the Infinity network.";
    } else if (on_code_is(f, "DISCORD_REQUIRED")) {
        f->kind = ON_REFUSED;
        f->message = "Link Discord to your gamertag in Infinity Launcher first.";
    } else if (on_code_is(f, "PRIVACY_REQUIRED")) {
        f->kind = ON_REFUSED;
        f->message = "Accept the privacy policy in Infinity Launcher first.";
    } else if (on_code_is(f, "BANNED")) {
        f->kind = ON_REFUSED;
        f->message = "This gamertag is banned on this server.";
    } else if (on_code_is(f, "PIN_WRONG") || on_code_is(f, "PROFILE_NOT_FOUND")) {
        f->kind = ON_REFUSED;
        f->message = "Sign in again in Infinity Launcher (this device was signed out, or the gamertag is gone).";
    } else if (on_code_is(f, "NAME_TAKEN")) {
        f->kind = ON_BUSY;
        f->message = "This gamertag is playing elsewhere.";
    } else if (on_code_is(f, "QUEUE_FULL")) {
        f->kind = ON_BUSY;
        f->seconds = wait ? wait : 30u;
        f->message = "The server's queue is full.";
    } else if (on_code_is(f, "GAME_REQUIRED") || on_code_is(f, "GAME_INVALID") || on_code_is(f, "GAME_NOT_SERVED") ||
               on_code_is(f, "GAME_MISMATCH")) {
        f->kind = ON_GAME;
        f->message = "The server does not serve this game.";
    } else if (on_code_is(f, "SESSION_REQUIRED")) {
        f->kind = ON_REFUSED;
        f->message = "Load the game before using lobbies.";
    } else if (status >= 400 && status < 500) {
        f->kind = ON_REFUSED;
        f->message = "The server refused.";
    }
}

static void on_log_failure(const char *what, unsigned status, const OnFailure *f) {
    char tail[96];
    OnOut o = {tail, sizeof(tail), 0, 0};
    tail[0] = 0;
    out_s(&o, " (HTTP ");
    out_u64(&o, status);
    if (f->code[0]) {
        out_s(&o, " ");
        out_s(&o, f->code);
    }
    out_s(&o, ")");
    on_log(what, tail, "");
}

/* A refusal only the player can settle: the seat answer is refused for the rest of the process. */
static void on_refuse(const char *message) {
    AcquireSRWLockExclusive(&on_lock);
    int first = !on_refused[0];
    if (first) on_copy(on_refused, sizeof(on_refused), message, text_length(message));
    on_s.have = 0;
    on_s.seated = 0;
    fi_udp_zero(on_s.key, sizeof(on_s.key));
    fi_udp_zero(on_seat, sizeof(on_seat)); /* its udpKey */
    ReleaseSRWLockExclusive(&on_lock);
    if (first) on_log("refused for this session: ", message, "");
}

/* A retried failure the seat answer shows: 503 unavailable, or 409 refused for the game's refusals (SeatSession: a Game
   failure answers refused, yet is asked again in 30 s). */
static void on_set_busy(const char *message, int refused) {
    AcquireSRWLockExclusive(&on_lock);
    on_copy(on_busy, sizeof(on_busy), message, text_length(message));
    on_busy_refused = refused;
    ReleaseSRWLockExclusive(&on_lock);
}

/* -------------------------------------------------------------------------------------------- HTTP */
static unsigned on_call(const FiOnlineOrigin *origin, const wchar_t *method, const char *path, const char *bearer, int scoped,
                        const char *body, unsigned timeout_ms, char *out, size_t cap, FiOnlineReply *reply) {
    return fi_online_http(origin, method, path, bearer, scoped ? on_game : 0, body, body ? text_length(body) : 0, timeout_ms, out,
                          cap, reply);
}

static int on_success(unsigned status) {
    return status >= 200 && status < 300;
}

/* {"<key>":"<value>"} into on_request (`value` holds no quote or backslash: on_token_ok or the settings' rules). */
static const char *on_object1(const char *key, const char *value) {
    OnOut o = {on_request, sizeof(on_request), 0, 0};
    on_request[0] = 0;
    out_s(&o, "{");
    out_member(&o, key, value, 0);
    out_s(&o, "}");
    return o.over ? 0 : on_request;
}

/* -------------------------------------------------------------------------------------------- identity */
static int on_b64url(char c) {
    return c >= 'A' && c <= 'Z' ? c - 'A' : c >= 'a' && c <= 'z' ? c - 'a' + 26 : c >= '0' && c <= '9' ? c - '0' + 52
         : c == '-' || c == '+' ? 62 : c == '_' || c == '/' ? 63 : -1;
}

/* How long a token lives, by its own exp and iat (this PC's clock may be wrong): 30 s..24 h, else 10 minutes. */
static unsigned long long on_token_life_ms(const char *token) {
    static char payload[1024];
    const char *a = token;
    while (*a && *a != '.') ++a;
    if (!*a) return 600000ull;
    const char *b = ++a;
    while (*b && *b != '.') ++b;
    unsigned value = 0, bits = 0;
    size_t n = 0;
    for (const char *p = a; p < b && *p != '='; ++p) {
        int v = on_b64url(*p);
        if (v < 0) {
            fi_udp_zero(payload, sizeof(payload));
            return 600000ull;
        }
        value = (value << 6 | (unsigned)v) & 0xffffffu;
        bits += 6;
        if (bits >= 8) {
            bits -= 8;
            if (n + 1 >= sizeof(payload)) {
                fi_udp_zero(payload, sizeof(payload));
                return 600000ull;
            }
            payload[n++] = (char)(value >> bits);
        }
    }
    payload[n] = 0;
    unsigned long long exp = 0, iat = 0, life = 600000ull;
    if (json_u64(payload, n, "exp", &exp) && json_u64(payload, n, "iat", &iat) && exp > iat && exp - iat >= 30 &&
        exp - iat <= 86400) {
        life = (exp - iat) * 1000ull;
    }
    fi_udp_zero(payload, sizeof(payload)); /* the token's claims */
    return life;
}

/* The IdP presence (on_idp_presence): written by the session thread only, under on_lock so fi_online_end can read it. */
static void on_set_idp_presence(const char *token, size_t n) {
    AcquireSRWLockExclusive(&on_lock);
    fi_udp_zero(on_idp_presence, sizeof(on_idp_presence));
    if (n) on_copy(on_idp_presence, sizeof(on_idp_presence), token, n);
    ReleaseSRWLockExclusive(&on_lock);
}

/* POST {identity}/identity/v1/presence {name, pin}: the IdP presence in on_idp_presence. */
static int on_idp_sign_in(OnFailure *f) {
    static char body[160];
    FiOnlineReply r;
    OnOut o = {body, sizeof(body), 0, 0};
    body[0] = 0;
    out_s(&o, "{");
    out_member(&o, "name", on_ini.name, 0);
    out_member(&o, "pin", on_ini.pin, 1);
    out_s(&o, "}");
    unsigned status = on_call(&on_idp, L"POST", "/identity/v1/presence", 0, 0, o.over ? 0 : body, ON_TIMEOUT_MS, on_body,
                              sizeof(on_body), &r);
    fi_udp_zero(body, sizeof(body));
    const char *t = 0;
    size_t size = 0;
    if (on_success(status) && json_text(on_body, r.size, "token", &t, &size) &&
        on_token_ok(t, size, sizeof(on_idp_presence))) {
        on_set_idp_presence(t, size);
        fi_udp_zero(on_body, sizeof(on_body));
        on_log("signed in at the Identity Provider.", "", "");
        return 1;
    }
    on_fail(status, on_body, r.size, r.retry_after, f);
    if (on_success(status)) {
        f->kind = ON_TRANSIENT;
        f->message = "The Identity Provider's answer is not a sign-in.";
    }
    fi_udp_zero(on_body, sizeof(on_body));
    on_log_failure("the Identity Provider did not sign the player in", status, f);
    return 0; /* the caller decides: only a refusal at the session's create sticks (on_create) */
}

/* A token that lets the player in on the server (on_id_token): the one in hand while young, or a new one. */
static int on_identity(int fresh, OnFailure *f) {
    if (!fresh && on_id_token[0] && GetTickCount64() - on_id_at < on_id_renew_ms) return 1;
    for (int again = 0;; again = 1) {
        if (!on_idp_presence[0] && !on_idp_sign_in(f)) return 0;
        FiOnlineReply r;
        unsigned long long at = GetTickCount64();
        unsigned status = on_call(&on_idp, L"POST", "/identity/v1/tokens", on_idp_presence, 0, on_object1("aud", on_ini.server),
                                  ON_TIMEOUT_MS, on_body, sizeof(on_body), &r);
        const char *t = 0;
        size_t size = 0;
        if (on_success(status) && json_text(on_body, r.size, "token", &t, &size) && on_token_ok(t, size, sizeof(on_id_token))) {
            on_copy(on_id_token, sizeof(on_id_token), t, size);
            fi_udp_zero(on_body, sizeof(on_body));
            on_id_at = at;
            on_id_renew_ms = on_token_life_ms(on_id_token) * 6u / 10u; /* IdentityApi.TokenAsync: 60 % of its life */
            return 1;
        }
        on_fail(status, on_body, r.size, r.retry_after, f);
        if (on_success(status)) {
            f->kind = ON_TRANSIENT;
            f->message = "The Identity Provider's answer is not a token.";
        }
        fi_udp_zero(on_body, sizeof(on_body));
        if (f->kind == ON_SIGNED_OUT && !again) {
            on_set_idp_presence(0, 0);
            continue;
        }
        on_log_failure("the Identity Provider gave no token for the server", status, f);
        return 0; /* the caller decides: only a refusal at the session's create sticks (on_create) */
    }
}

/* -------------------------------------------------------------------------------------------- the game session */
static struct {
    int seated, has_position;
    unsigned long long position, seats_total, seats_free, next_poll_ms;
    char sid[128], key[ON_BEARER_MAX], boot[96];
    char name[40], game[20], game_base[264], udp[264], xuid[24], profile[264];
} on_parsed; /* the session thread's */

static int on_id_ok(const char *t) {
    for (size_t i = 0; t[i]; ++i) {
        char c = t[i];
        if (!((c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') || (c >= '0' && c <= '9') || c == '-' || c == '_' || c == '.')) return 0;
    }
    return t[0] != 0;
}

/* A GameSession (SEAT_API.md 10.2, SeatApi.ParseSession) into on_parsed: 1 when it is that shape. */
static int on_parse_session(const char *b, size_t n) {
    char state[12];
    const char *t = 0;
    size_t size = 0;
    on_parsed.boot[0] = 0;
    on_parsed.key[0] = 0;
    if (!json_text(b, n, "bootId", &t, &size) || size >= sizeof(on_parsed.boot)) return 0;
    on_copy(on_parsed.boot, sizeof(on_parsed.boot), t, size);
    if (!on_text(b, n, "sessionId", on_parsed.sid, sizeof(on_parsed.sid)) || !on_id_ok(on_parsed.sid) ||
        !json_text(b, n, "name", &t, &size) || !on_text(b, n, "state", state, sizeof(state)) ||
        !(on_same(state, "seated") || on_same(state, "queued")) || !json_u64(b, n, "seatsTotal", &on_parsed.seats_total) ||
        !json_u64(b, n, "seatsFree", &on_parsed.seats_free) || !json_u64(b, n, "nextPollMs", &on_parsed.next_poll_ms)) {
        return 0;
    }
    on_text(b, n, "name", on_parsed.name, sizeof(on_parsed.name));
    on_parsed.seated = on_same(state, "seated");
    on_parsed.has_position = json_u64(b, n, "position", &on_parsed.position);
    if (!on_text(b, n, "game", on_parsed.game, sizeof(on_parsed.game))) on_copy(on_parsed.game, sizeof(on_parsed.game), on_game, text_length(on_game));
    on_text(b, n, "sessionKey", on_parsed.key, sizeof(on_parsed.key));
    if (on_parsed.key[0] && !on_token_ok(on_parsed.key, text_length(on_parsed.key), sizeof(on_parsed.key))) return 0;
    on_text(b, n, "gameBase", on_parsed.game_base, sizeof(on_parsed.game_base));
    on_text(b, n, "udpEndpoint", on_parsed.udp, sizeof(on_parsed.udp));
    if (!on_text(b, n, "xuid", on_parsed.xuid, sizeof(on_parsed.xuid))) on_integer(b, n, "xuid", on_parsed.xuid, sizeof(on_parsed.xuid));
    on_text(b, n, "profileId", on_parsed.profile, sizeof(on_parsed.profile));
    return 1;
}

static unsigned long long on_poll_ms(unsigned long long said) {
    return said < 1000u ? 1000u : said > 30000u ? 30000u : said;
}

static void on_ordinal(OnOut *o, unsigned long long n) {
    out_u64(o, n);
    unsigned long long tens = n % 100u, ones = n % 10u;
    out_s(o, tens >= 11 && tens <= 13 ? "th" : ones == 1 ? "st" : ones == 2 ? "nd" : ones == 3 ? "rd" : "th");
}

/* on_parsed becomes the session as the answers read it (the key kept when the answer had none); the changes logged
   (SeatSession.Show). */
static void on_commit(void) {
    char line[160];
    AcquireSRWLockExclusive(&on_lock);
    int had = on_s.have, was_seated = on_s.seated, had_position = on_s.has_position;
    unsigned long long was_position = on_s.position;
    on_s.have = 1;
    on_s.seated = on_parsed.seated;
    on_s.has_position = on_parsed.has_position;
    on_s.position = on_parsed.position;
    on_s.seats_total = on_parsed.seats_total;
    on_s.seats_free = on_parsed.seats_free;
    on_copy(on_s.sid, sizeof(on_s.sid), on_parsed.sid, text_length(on_parsed.sid));
    if (on_parsed.key[0]) on_copy(on_s.key, sizeof(on_s.key), on_parsed.key, text_length(on_parsed.key));
    on_copy(on_s.boot, sizeof(on_s.boot), on_parsed.boot, text_length(on_parsed.boot));
    on_copy(on_s.name, sizeof(on_s.name), on_parsed.name, text_length(on_parsed.name));
    on_copy(on_s.game, sizeof(on_s.game), on_parsed.game, text_length(on_parsed.game));
    on_copy(on_s.game_base, sizeof(on_s.game_base), on_parsed.game_base, text_length(on_parsed.game_base));
    on_copy(on_s.udp, sizeof(on_s.udp), on_parsed.udp, text_length(on_parsed.udp));
    on_copy(on_s.xuid, sizeof(on_s.xuid), on_parsed.xuid, text_length(on_parsed.xuid));
    on_copy(on_s.profile, sizeof(on_s.profile), on_parsed.profile, text_length(on_parsed.profile));
    ReleaseSRWLockExclusive(&on_lock);
    fi_udp_zero(on_parsed.key, sizeof(on_parsed.key));
    if (!on_parsed.seated && (!had || was_seated || !had_position || was_position != on_parsed.position)) {
        OnOut o = {line, sizeof(line), 0, 0};
        line[0] = 0;
        out_s(&o, "server full (");
        out_u64(&o, on_parsed.seats_total - (on_parsed.seats_free < on_parsed.seats_total ? on_parsed.seats_free : on_parsed.seats_total));
        out_s(&o, "/");
        out_u64(&o, on_parsed.seats_total);
        out_s(&o, " seats); you are ");
        on_ordinal(&o, on_parsed.has_position ? on_parsed.position : 0);
        out_s(&o, " in queue.");
        on_log(line, "", "");
    }
    static int ever_seated;
    if (on_parsed.seated && !(had && was_seated)) on_log(ever_seated ? "seated again." : "seated.", "", "");
    if (on_parsed.seated) ever_seated = 1;
    if (!on_parsed.seated && had && was_seated) on_log("the seat was lost; queued.", "", "");
}

static void on_forget_mode(void) {
    on_sent_mode[0] = 0;
    on_refused_mode[0] = 0;
}

/* POST /seat/v1/sessions {identityToken}: a seat or a place in the queue (SeatSession.CreateAsync). */
static void on_create(void) {
    OnFailure f;
    FiOnlineReply r;
    unsigned status = 0;
    if (!on_game[0]) {
        const char *id = fi_game_ops()->id;
        size_t n = text_length(id);
        int ok = n > 0 && n < sizeof(on_game);
        for (size_t i = 0; i < n; ++i) ok &= (id[i] >= 'a' && id[i] <= 'z') || (id[i] >= '0' && id[i] <= '9');
        if (!ok) {
            on_refuse("This game has no id for the server.");
            return;
        }
        AcquireSRWLockExclusive(&on_lock); /* fi_on_game reads it from other threads */
        on_copy(on_game, sizeof(on_game), id, n);
        ReleaseSRWLockExclusive(&on_lock);
    }
    for (int fresh = 0; fresh < 2; ++fresh) {
        if (!on_identity(fresh, &f)) goto failed_no_status;
        status = on_call(&on_server, L"POST", "/seat/v1/sessions", 0, 1, on_object1("identityToken", on_id_token), ON_TIMEOUT_MS,
                         on_body, sizeof(on_body), &r);
        fi_udp_zero(on_request, sizeof(on_request));
        if (on_success(status)) break;
        on_fail(status, on_body, r.size, r.retry_after, &f);
        if (!on_code_is(&f, "TOKEN_INVALID")) goto failed;
    }
    if (!on_success(status)) goto failed;
    if (!on_parse_session(on_body, r.size) || !on_parsed.key[0]) {
        fi_udp_zero(on_body, sizeof(on_body));
        fi_udp_zero(on_parsed.key, sizeof(on_parsed.key));
        f.kind = ON_TRANSIENT;
        f.code[0] = 0;
        f.seconds = 0;
        f.message = "The server's answer is not a game session.";
        goto failed;
    }
    on_note_clock(on_body, r.size);
    fi_udp_zero(on_body, sizeof(on_body));
    if (on_stopped) {
        fi_udp_zero(on_parsed.key, sizeof(on_parsed.key));
        return;
    }
    {
        unsigned long long now = GetTickCount64();
        on_id_due = now + on_id_renew_ms;
        on_next_poll = now + on_poll_ms(on_parsed.next_poll_ms);
    }
    on_forget_mode(); /* a new session holds no mode */
    on_commit();
    AcquireSRWLockExclusive(&on_lock);
    on_busy[0] = 0;
    on_busy_refused = 0;
    ReleaseSRWLockExclusive(&on_lock);
    on_log("game session made for ", on_game, " (X-Fi-Game).");
    return;
failed:
    fi_udp_zero(on_body, sizeof(on_body));
    on_log_failure("no game session", status, &f);
failed_no_status:
    if (f.kind == ON_REFUSED) {
        on_refuse(f.message);
        return;
    }
    unsigned long long now = GetTickCount64();
    if (f.kind == ON_BUSY || f.kind == ON_GAME) {
        on_set_busy(f.message, f.kind == ON_GAME);
        on_next_poll = now + (f.kind == ON_GAME ? 30000ull : f.seconds ? (f.seconds < 300u ? f.seconds : 300u) * 1000ull : 5000ull);
    } else {
        on_next_poll = now + (f.kind == ON_LIMITED ? (unsigned long long)f.seconds * 1000ull : 5000ull);
    }
}

static void on_drop_session(void) {
    AcquireSRWLockExclusive(&on_lock);
    on_s.have = 0;
    on_s.seated = 0;
    fi_udp_zero(on_s.key, sizeof(on_s.key));
    on_s.sid[0] = 0;
    fi_udp_zero(on_seat, sizeof(on_seat)); /* its udpKey */
    ReleaseSRWLockExclusive(&on_lock);
}

/* GET /seat/v1/sessions/{id}: the session as it is now (SeatSession.HeartbeatAsync). */
static void on_heartbeat(void) {
    static char path[160], key[ON_BEARER_MAX];
    OnFailure f;
    FiOnlineReply r;
    OnOut o = {path, sizeof(path), 0, 0};
    path[0] = 0;
    AcquireSRWLockShared(&on_lock);
    out_s(&o, "/seat/v1/sessions/");
    out_s(&o, on_s.sid);
    on_copy(key, sizeof(key), on_s.key, text_length(on_s.key));
    char boot[96];
    on_copy(boot, sizeof(boot), on_s.boot, text_length(on_s.boot));
    ReleaseSRWLockShared(&on_lock);
    unsigned status = on_call(&on_server, L"GET", path, key, 1, 0, ON_TIMEOUT_MS, on_body, sizeof(on_body), &r);
    fi_udp_zero(key, sizeof(key));
    unsigned long long now = GetTickCount64();
    if (on_success(status) && on_parse_session(on_body, r.size)) {
        on_note_clock(on_body, r.size);
        fi_udp_zero(on_body, sizeof(on_body));
        if (!on_same(on_parsed.boot, boot)) {
            /* the key outlives a restart (SEAT_API.md 10.4): the session stays, the presence signs in again */
            on_log("the server restarted; the seat is kept, signing in again.", "", "");
            AcquireSRWLockExclusive(&on_lock);
            fi_udp_zero(on_presence, sizeof(on_presence));
            ReleaseSRWLockExclusive(&on_lock);
            on_presence_next = 0;
            on_presence_last = 0; /* the one sign-in a restart needs is not held back by the 5 s floor */
            on_forget_mode();
            on_id_due = now;
        }
        on_next_poll = now + on_poll_ms(on_parsed.next_poll_ms);
        on_commit();
        AcquireSRWLockExclusive(&on_lock);
        if (on_same(on_busy, "The seat lapsed while the game was quiet; taking it again.")) on_busy[0] = 0;
        ReleaseSRWLockExclusive(&on_lock);
        if (on_unstable) on_log("the server answers the heartbeat again.", "", "");
        on_unstable = 0;
        return;
    }
    on_fail(status, on_body, r.size, r.retry_after, &f);
    if (on_success(status)) {
        f.kind = ON_TRANSIENT;
        f.message = "The server's answer is not a game session.";
    }
    /* 401 or 404 without a code of its own: the key is gone for good, as SESSION_NOT_FOUND says */
    if ((status == 401 || status == 404) && (!f.code[0] || on_code_is(&f, "SESSION_NOT_FOUND"))) {
        f.kind = ON_GONE;
        f.message = "The game session ended on the server (taken over elsewhere, or ended by its host). Start the game again "
                    "from Infinity Launcher.";
    }
    fi_udp_zero(on_body, sizeof(on_body));
    AcquireSRWLockShared(&on_lock);
    int hold = on_hold;
    ReleaseSRWLockShared(&on_lock);
    if (hold && (f.kind == ON_GONE || f.kind == ON_REFUSED || f.kind == ON_GAME)) {
        /* the held place is gone (taken over, expired, or refused): nothing more is asked of the server this process */
        on_log_failure("the queue place held for the next start is gone", status, &f);
        on_drop_session();
        fi_on_notice("warning", fi_on_text(T_QUEUE_LOST), 0);
        on_refuse("The queue place is gone. Start the game again from Infinity Launcher to queue again.");
    } else if (f.kind == ON_GONE) {
        on_log_failure("the game session ended on the server (taken over elsewhere, or ended by its host)", status, &f);
        on_drop_session();
        on_refuse(f.message);
    } else if (f.kind == ON_LAPSED) {
        on_log_failure("the seat lapsed while the game was quiet; the key still works", status, &f);
        on_set_busy(f.message, 0);
        AcquireSRWLockExclusive(&on_lock);
        on_s.seated = 0;
        on_s.has_position = 0;
        ReleaseSRWLockExclusive(&on_lock);
        on_next_poll = now + 5000u;
    } else if (f.kind == ON_QUEUED) {
        AcquireSRWLockExclusive(&on_lock);
        on_s.seated = 0;
        ReleaseSRWLockExclusive(&on_lock);
        on_next_poll = now + 5000u;
    } else {
        unsigned wait = f.seconds ? (f.seconds < 60u ? f.seconds : 60u) : 5u;
        if (f.kind == ON_LIMITED) {
            char seconds[16];
            OnOut s = {seconds, sizeof(seconds), 0, 0};
            seconds[0] = 0;
            out_u64(&s, wait);
            on_log("the server limits the heartbeat: the next one in ", seconds, " s (Retry-After).");
        } else if (!on_unstable) {
            on_log_failure("the heartbeat did not reach the server; retrying", status, &f);
            on_unstable = 1;
        }
        on_next_poll = now + (unsigned long long)wait * 1000ull;
    }
}

/* PUT /seat/v1/sessions/{id}/identity: a newer token of the same player (SeatSession.RenewIdentityAsync). */
static void on_renew(void) {
    static char path[160], key[ON_BEARER_MAX];
    OnFailure f;
    FiOnlineReply r;
    unsigned long long now = GetTickCount64();
    if (now < on_id_due) return;
    on_id_due = now + 30000u;
    if (!on_identity(1, &f)) return;
    OnOut o = {path, sizeof(path), 0, 0};
    path[0] = 0;
    AcquireSRWLockShared(&on_lock);
    out_s(&o, "/seat/v1/sessions/");
    out_s(&o, on_s.sid);
    out_s(&o, "/identity");
    on_copy(key, sizeof(key), on_s.key, text_length(on_s.key));
    ReleaseSRWLockShared(&on_lock);
    unsigned status = on_call(&on_server, L"PUT", path, key, 1, on_object1("identityToken", on_id_token), ON_TIMEOUT_MS, on_body,
                              sizeof(on_body), &r);
    fi_udp_zero(key, sizeof(key));
    fi_udp_zero(on_request, sizeof(on_request));
    if (on_success(status)) {
        on_id_due = GetTickCount64() + on_id_renew_ms;
        on_log("the server has a fresh sign-in of the player.", "", "");
    } else {
        on_fail(status, on_body, r.size, r.retry_after, &f);
        on_log_failure("the server did not take a fresh sign-in of the player; retrying in 30 s", status, &f);
    }
    fi_udp_zero(on_body, sizeof(on_body));
}

/* POST /seat/v1/presence {identityToken}: the server presence the roster long poll carries (Launcher.ServerSignInAsync). */
static void on_presence_sign_in(void) {
    OnFailure f;
    FiOnlineReply r;
    unsigned status = 0;
    AcquireSRWLockShared(&on_lock);
    int have = on_presence[0] != 0;
    ReleaseSRWLockShared(&on_lock);
    unsigned long long now = GetTickCount64();
    /* at most one sign-in every 5 s, whatever asked for it (a restart, the roster's PRESENCE_NOT_FOUND) */
    if (have || now < on_presence_next || (on_presence_last && now - on_presence_last < 5000u)) return;
    on_presence_last = now;
    for (int fresh = 0; fresh < 2; ++fresh) {
        if (!on_identity(fresh, &f)) {
            on_presence_next = GetTickCount64() + (f.kind == ON_REFUSED ? 30000u : 5000u);
            return;
        }
        status = on_call(&on_server, L"POST", "/seat/v1/presence", 0, 0, on_object1("identityToken", on_id_token), ON_TIMEOUT_MS,
                         on_body, sizeof(on_body), &r);
        fi_udp_zero(on_request, sizeof(on_request));
        const char *t = 0;
        size_t size = 0;
        if (on_success(status) && json_text(on_body, r.size, "token", &t, &size) && on_token_ok(t, size, sizeof(on_presence))) {
            AcquireSRWLockExclusive(&on_lock);
            on_copy(on_presence, sizeof(on_presence), t, size);
            ReleaseSRWLockExclusive(&on_lock);
            fi_udp_zero(on_body, sizeof(on_body));
            on_log("signed in on the server (presence): the lobby seat is followed.", "", "");
            return;
        }
        on_fail(status, on_body, r.size, r.retry_after, &f);
        fi_udp_zero(on_body, sizeof(on_body));
        if (!on_code_is(&f, "TOKEN_INVALID")) break;
    }
    on_log_failure("the server did not sign the player's presence in; the lobby seat is not followed yet", status, &f);
    on_presence_next = GetTickCount64() + (f.kind == ON_REFUSED || f.kind == ON_GAME ? 60000ull
                                           : f.kind == ON_LIMITED ? (unsigned long long)f.seconds * 1000ull
                                                                   : 5000ull);
}

/* The modes the friends lists show (PlayingModes.All); 1 when `mode` is one. */
static int on_mode_known(const char *mode, size_t n) {
    static const char *const modes[7] = {"freeroam", "solo", "roadtrip", "carmeet", "race", "private", "menus"};
    for (unsigned i = 0; i < 7; ++i) {
        if (n == text_length(modes[i]) && memory_equal(mode, modes[i], n)) return 1;
    }
    return 0;
}

/* PUT /seat/v1/sessions/{id}/activity {mode}: the game's mode while seated, on a change (SeatSession.ReportModeAsync). */
static void on_report_mode(void) {
    static char path[160], key[ON_BEARER_MAX];
    char mode[16];
    OnFailure f;
    FiOnlineReply r;
    unsigned long long now = GetTickCount64();
    AcquireSRWLockShared(&on_lock);
    int fresh = on_state_at && now - on_state_at < ON_STATE_FRESH_MS && on_same(on_state_game, on_s.game);
    on_copy(mode, sizeof(mode), fresh ? on_state_mode : "", fresh ? text_length(on_state_mode) : 0);
    ReleaseSRWLockShared(&on_lock);
    if (on_activity_unserved || !mode[0] || on_same(mode, on_sent_mode) || on_same(mode, on_refused_mode) ||
        (on_activity_at && now < on_activity_at)) {
        return;
    }
    OnOut o = {path, sizeof(path), 0, 0};
    path[0] = 0;
    AcquireSRWLockShared(&on_lock);
    out_s(&o, "/seat/v1/sessions/");
    out_s(&o, on_s.sid);
    out_s(&o, "/activity");
    on_copy(key, sizeof(key), on_s.key, text_length(on_s.key));
    ReleaseSRWLockShared(&on_lock);
    unsigned status = on_call(&on_server, L"PUT", path, key, 1, on_object1("mode", mode), ON_TIMEOUT_MS, on_body, sizeof(on_body), &r);
    fi_udp_zero(key, sizeof(key));
    on_fail(status, on_body, r.size, r.retry_after, &f);
    fi_udp_zero(on_body, sizeof(on_body));
    now = GetTickCount64();
    if (on_success(status)) {
        on_copy(on_sent_mode, sizeof(on_sent_mode), mode, text_length(mode));
        on_activity_at = now + ON_ACTIVITY_GAP_MS;
        on_log("the game's activity is reported to the server: ", mode, ".");
    } else if (f.kind == ON_LIMITED) {
        on_activity_at = now + (unsigned long long)(f.seconds < 1u ? 1u : f.seconds > 60u ? 60u : f.seconds) * 1000ull;
    } else if (status == 404 && !f.code[0]) {
        on_activity_unserved = 1; /* a server before CR-S173 */
        on_log("the server does not take the game's activity (no PUT /seat/v1/sessions/{id}/activity): friends see no mode.",
               "", "");
    } else if (status == 400 || on_code_is(&f, "REQUEST_INVALID")) {
        on_copy(on_refused_mode, sizeof(on_refused_mode), mode, text_length(mode));
        on_log("the server refused the activity mode ", mode, ".");
    } else {
        on_activity_at = now + 5000u;
    }
}

/* DELETE /seat/v1/sessions/{id}: best effort (an unheard session gives its seat up by itself). The session is taken over
   under the lock, so the idle release and fi_online_end, which may overlap, end it once; each call has its own buffers. */
static void on_end_session(unsigned timeout_ms) {
    char path[160], key[ON_BEARER_MAX], answer[256];
    FiOnlineReply r;
    OnOut o = {path, sizeof(path), 0, 0};
    path[0] = 0;
    AcquireSRWLockExclusive(&on_lock);
    out_s(&o, "/seat/v1/sessions/");
    out_s(&o, on_s.sid);
    on_copy(key, sizeof(key), on_s.key, text_length(on_s.key));
    int have = on_s.sid[0] && key[0] && !o.over;
    on_s.have = 0;
    on_s.seated = 0;
    fi_udp_zero(on_s.key, sizeof(on_s.key));
    on_s.sid[0] = 0;
    fi_udp_zero(on_seat, sizeof(on_seat));
    ReleaseSRWLockExclusive(&on_lock);
    if (have) (void)on_call(&on_server, L"DELETE", path, key, 1, 0, timeout_ms, answer, sizeof(answer), &r);
    fi_udp_zero(key, sizeof(key));
}

/* DELETE /seat/v1/presence and DELETE {identity}/identity/v1/presence (SeatApi/IdentityApi.PresenceEndAsync): best effort.
   Each token is taken over under the lock (so it is ended once, whoever calls) and zeroed. */
static void on_end_presences(unsigned timeout_ms) {
    char token[ON_BEARER_MAX], answer[256];
    FiOnlineReply r;
    for (int idp = 0; idp < 2; ++idp) {
        char *held = idp ? on_idp_presence : on_presence;
        AcquireSRWLockExclusive(&on_lock);
        on_copy(token, sizeof(token), held, text_length(held));
        fi_udp_zero(held, ON_BEARER_MAX);
        ReleaseSRWLockExclusive(&on_lock);
        if (token[0]) {
            (void)fi_online_http(idp ? &on_idp : &on_server, L"DELETE", idp ? "/identity/v1/presence" : "/seat/v1/presence", token, 0,
                                 0, 0, timeout_ms, answer, sizeof(answer), &r);
        }
        fi_udp_zero(token, sizeof(token));
    }
}

/* The session thread ends (refused for the process, or fi_online_end): the presences are ended, its secrets zeroed. */
static DWORD on_session_exit(void) {
    on_end_presences(ON_END_TIMEOUT_MS);
    fi_udp_zero(on_id_token, sizeof(on_id_token));
    fi_udp_zero(on_ini.pin, sizeof(on_ini.pin));
    return 0;
}

static DWORD WINAPI on_roster_thread(void *unused);

/* The held queue place (on_hold), after each poll: the place told when it changes (at most every ON_QUEUE_TOAST_GAP_MS), and a
   seat granted to it told as "start the game again" (the identity a running game read cannot change: launch.c), kept
   ON_QUEUE_SEAT_HOLD_MS for that next start (whose create, for the same name, takes this session's seat over), then released
   to the next player. */
static void on_queue_tick(unsigned long long now) {
    AcquireSRWLockShared(&on_lock);
    int have = on_s.have, seated = on_s.seated, has_place = on_s.has_position;
    unsigned long long place = on_s.position;
    ReleaseSRWLockShared(&on_lock);
    if (!have) return;
    if (seated) {
        if (!on_hold_seat_at) {
            on_hold_seat_at = now;
            on_hold_seat_told_at = 0;
            on_log("a seat is free for the held queue place: it waits 3 minutes for the game to start again from Infinity "
                   "Launcher (this run plays offline).", "", "");
        }
        if (now - on_hold_seat_at >= ON_QUEUE_SEAT_HOLD_MS) {
            on_log("the game did not start again in time: the seat goes to the next player in the queue.", "", "");
            on_end_session(ON_TIMEOUT_MS);
            fi_on_notice("warning", fi_on_text(T_QUEUE_RELEASED), 0);
            on_refuse("The seat held for the next start was released. Start the game again from Infinity Launcher to queue again.");
            return;
        }
        if (!on_hold_seat_told_at || now - on_hold_seat_told_at >= ON_QUEUE_SEAT_TOAST_MS) {
            unsigned long long left = ON_QUEUE_SEAT_HOLD_MS - (now - on_hold_seat_at);
            fi_on_notice_count("success", fi_on_text(T_QUEUE_SEAT), (left + 59999ull) / 60000ull, 0, ON_QUEUE_SEAT_STAY_MS);
            on_hold_seat_told_at = now;
        }
        return;
    }
    if (on_hold_seat_at) on_log("the seat held for the next start was lost; back in the queue.", "", "");
    on_hold_seat_at = 0;
    if (!has_place || !place || (on_hold_told && place == on_hold_told_place)) return;
    if (on_hold_told && now - on_hold_told_at < ON_QUEUE_TOAST_GAP_MS) return; /* told once the gap is over, if still new */
    fi_on_notice_count("info", fi_on_text(T_QUEUE_PLACE), place, 0, ON_QUEUE_TOAST_STAY_MS);
    on_hold_told = 1;
    on_hold_told_place = place;
    on_hold_told_at = now;
}

static DWORD WINAPI on_session_thread(void *unused) {
    (void)unused;
    on_log("Infinity Launcher started the game: the hook signs in, takes the seat and follows the lobby seat itself.", "", "");
    if (!on_ini.consent) {
        on_refuse("Accept the privacy policy in Infinity Launcher first.");
        return on_session_exit();
    }
    HANDLE roster = CreateThread(0, 0, on_roster_thread, 0, 0, 0);
    if (roster) {
        CloseHandle(roster);
    } else {
        on_log("the lobby seat's thread did not start: the server's lobby moves do not reach the game.", "", "");
    }
    for (;;) {
        if (on_stopped) return on_session_exit();
        AcquireSRWLockShared(&on_lock);
        int refused = on_refused[0] != 0, have = on_s.have, seated = on_s.seated, asked = on_asked, hold = on_hold;
        unsigned long long asked_at = on_asked_at;
        ReleaseSRWLockShared(&on_lock);
        if (refused) return on_session_exit(); /* nothing more is asked this process */
        unsigned long long now = GetTickCount64();
        /* a held queue place is wanted whatever the game asks (it plays offline and asks no more) */
        int wanted = hold || (asked ? now - asked_at < ON_IDLE_MS : now - on_begun_at < ON_FIRST_ASK_MS);
        if (!wanted) {
            if (have) {
                on_log("the game stopped asking for its seat; the seat is released.", "", "");
                on_end_session(ON_TIMEOUT_MS);
                on_forget_mode();
            }
            on_nap(500);
            continue;
        }
        if (!have) {
            if (now >= on_next_poll) on_create();
        } else if (now >= on_next_poll) {
            on_heartbeat();
        }
        AcquireSRWLockShared(&on_lock);
        have = on_s.have;
        seated = on_s.seated;
        ReleaseSRWLockShared(&on_lock);
        if (have) on_renew();
        if (have && seated && !hold) {
            on_presence_sign_in();
            on_report_mode();
        } else {
            on_forget_mode(); /* a lapsed or queued seat: the server cleared the mode (held: this run plays offline) */
        }
        if (hold) {
            if (!have) {
                /* no session to hold any more (dropped): nothing more to ask */
                fi_on_notice("warning", fi_on_text(T_QUEUE_LOST), 0);
                on_refuse("The queue place is gone. Start the game again from Infinity Launcher to queue again.");
                continue;
            }
            on_queue_tick(GetTickCount64());
        }
        on_nap(250);
    }
}

/* -------------------------------------------------------------------------------------------- the lobby seat */
static char on_roster_body[ON_BODY_MAX], on_roster_seat[ON_SEAT_MAX];
/* on_seat_json's own buffers are static: the roster thread and fi_on_take_seat (the overlay's action threads) take turns */
static SRWLOCK on_seat_json_lock = SRWLOCK_INIT;
static char on_taken_seat[ON_SEAT_MAX];
static unsigned long long on_seat_taken_at; /* under on_lock */
#define ON_TAKEN_STANDS_MS 8000ull

/* A LobbySeat (SEAT_API.md 15.4, SeatApi.ParseSeat) as LocalApi.SeatAsync writes it into `out`: its length, 0 when it is not
   that shape (or does not fit). */
static size_t on_seat_json(const char *s, size_t n, char *out, size_t cap) {
    static char lobby[128], grant[128], key[128], endpoint[264], host[24], game[20], kind[8], activity[32], state[24], expires[24],
        candidates[600], scid[160], template_name[160], session_name[160];
    OnOut o = {out, cap, 0, 0};
    out[0] = 0;
    if (!on_text(s, n, "lobbyId", lobby, sizeof(lobby)) || !on_text(s, n, "grantId", grant, sizeof(grant)) ||
        !on_text(s, n, "udpKey", key, sizeof(key)) || !on_text(s, n, "udpEndpoint", endpoint, sizeof(endpoint)) ||
        (!on_text(s, n, "hostXuid", host, sizeof(host)) && !on_integer(s, n, "hostXuid", host, sizeof(host)))) {
        fi_udp_zero(key, sizeof(key));
        return 0;
    }
    on_text(s, n, "game", game, sizeof(game));
    if (!on_text(s, n, "kind", kind, sizeof(kind)) || !on_same(kind, "private")) on_copy(kind, sizeof(kind), "open", 4);
    on_text(s, n, "activity", activity, sizeof(activity));
    if (!on_text(s, n, "state", state, sizeof(state))) on_copy(state, sizeof(state), "reserved", 8);
    on_integer(s, n, "expiresAt", expires, sizeof(expires));
    /* udpCandidates: the first 8 entries, the non-empty strings among them joined by commas */
    candidates[0] = 0;
    {
        const char *v = 0, *e = 0;
        OnOut c = {candidates, sizeof(candidates), 0, 0};
        if (json_member(s, n, "udpCandidates", &v, &e) && v < e && *v == '[') {
            FiJson j = {v + 1, e};
            for (unsigned taken = 0; taken < 8; ++taken) {
                json_space(&j);
                if (j.at >= j.end || *j.at == ']') break;
                const char *start = j.at;
                if (*j.at == '"') {
                    if (!json_skip_string(&j)) break;
                    int plain = j.at - start > 2;
                    for (const char *p = start + 1; p < j.at - 1; ++p) plain &= *p != '\\' && (unsigned char)*p >= 0x20;
                    if (plain) {
                        if (c.n) out_n(&c, ",", 1);
                        out_n(&c, start + 1, (size_t)(j.at - start - 2));
                    }
                } else if (!json_skip_value(&j)) {
                    break;
                }
                json_space(&j);
                if (j.at < j.end && *j.at == ',') {
                    ++j.at;
                } else {
                    break;
                }
            }
        }
        if (c.over) candidates[0] = 0;
    }
    /* gameSession {scid, templateName, name} (CR-S174), or null */
    int session = 0;
    {
        const char *v = 0, *e = 0;
        if (json_member(s, n, "gameSession", &v, &e) && v < e && *v == '{') {
            session = on_text(v, (size_t)(e - v), "scid", scid, sizeof(scid)) &&
                      on_text(v, (size_t)(e - v), "templateName", template_name, sizeof(template_name)) &&
                      on_text(v, (size_t)(e - v), "name", session_name, sizeof(session_name));
        }
    }
    out_s(&o, "{");
    out_member(&o, "lobbyId", lobby, 0);
    out_s(&o, ",\"game\":");
    out_q(&o, game, text_length(game));
    out_member(&o, "kind", kind, 1);
    out_member(&o, "activity", activity, 1);
    out_member(&o, "state", state, 1);
    out_member(&o, "grantId", grant, 1);
    out_member(&o, "udpKey", key, 1);
    out_member(&o, "udpEndpoint", endpoint, 1);
    out_member(&o, "udpCandidates", candidates, 1);
    out_member(&o, "hostXuid", host, 1);
    out_s(&o, ",\"expiresAt\":");
    out_s(&o, expires[0] ? expires : "null");
    out_s(&o, ",\"gameSession\":");
    if (session) {
        out_s(&o, "{");
        out_member(&o, "scid", scid, 0);
        out_member(&o, "templateName", template_name, 1);
        out_member(&o, "name", session_name, 1);
        out_s(&o, "}");
    } else {
        out_s(&o, "null");
    }
    out_s(&o, "}");
    fi_udp_zero(key, sizeof(key));
    if (o.over) {
        fi_udp_zero(out, cap);
        return 0;
    }
    return o.n;
}

/* GET /seat/v1/lobby as a long poll while the session is seated (Launcher.LobbyLoopAsync): the player's lobby seat. */
static DWORD WINAPI on_roster_thread(void *unused) {
    (void)unused;
    static char token[ON_BEARER_MAX], path[64], ended[24];
    unsigned long long cursor = 0;
    int has_cursor = 0, last_seat = -1;
    while (!on_stopped) {
        AcquireSRWLockShared(&on_lock);
        int refused = on_refused[0] != 0, seated = on_s.have && on_s.seated && !on_hold; /* held: this run plays offline */
        on_copy(token, sizeof(token), on_presence, text_length(on_presence));
        ReleaseSRWLockShared(&on_lock);
        if (refused) break;
        if (!seated || !token[0]) {
            fi_udp_zero(token, sizeof(token));
            if (!seated) {
                has_cursor = 0;
                AcquireSRWLockExclusive(&on_lock);
                if (!(on_s.have && on_s.seated) && on_seat[0]) fi_udp_zero(on_seat, sizeof(on_seat)); /* no seated session, no lobby seat */
                ReleaseSRWLockExclusive(&on_lock);
                fi_on_lobby_roster(0, 0);
            }
            on_nap(200);
            continue;
        }
        OnOut o = {path, sizeof(path), 0, 0};
        path[0] = 0;
        out_s(&o, "/seat/v1/lobby");
        if (has_cursor) {
            out_s(&o, "?since=");
            out_u64(&o, cursor);
        }
        FiOnlineReply r;
        unsigned status = on_call(&on_server, L"GET", path, token, 1, 0, ON_POLL_TIMEOUT_MS, on_roster_body, sizeof(on_roster_body), &r);
        unsigned long long got = 0;
        if (on_success(status) && json_u64(on_roster_body, r.size, "cursor", &got)) {
            fi_udp_zero(token, sizeof(token));
            cursor = got;
            has_cursor = 1;
            on_note_clock(on_roster_body, r.size);
            size_t seat_size = 0;
            const char *v = 0, *e = 0;
            AcquireSRWLockExclusive(&on_seat_json_lock);
            if (on_true(on_roster_body, r.size, "inLobby") && json_member(on_roster_body, r.size, "seat", &v, &e) && v < e &&
                *v == '{') {
                seat_size = on_seat_json(v, (size_t)(e - v), on_roster_seat, sizeof(on_roster_seat));
            }
            ReleaseSRWLockExclusive(&on_seat_json_lock);
            fi_on_lobby_roster(on_roster_body, r.size); /* the overlay's lobby page (online_lobby.c) */
            {
                const char *ev = 0, *ee = 0;
                if (json_member(on_roster_body, r.size, "ended", &ev, &ee) && ev < ee && *ev == '{' &&
                    on_text(ev, (size_t)(ee - ev), "reason", ended, sizeof(ended))) {
                    int plain = 1;
                    for (size_t i = 0; ended[i]; ++i) plain &= (ended[i] >= 'a' && ended[i] <= 'z') || ended[i] == '_';
                    if (plain && !seat_size && last_seat == 1) on_log("the lobby seat ended (", ended, ").");
                }
            }
            fi_udp_zero(on_roster_body, sizeof(on_roster_body));
            AcquireSRWLockExclusive(&on_lock);
            /* a seat taken from a join or an accept answer stands a few seconds against a roster read before it */
            int taken = !seat_size && on_seat[0] && on_seat_taken_at && GetTickCount64() - on_seat_taken_at < ON_TAKEN_STANDS_MS;
            if (!taken) {
                fi_udp_zero(on_seat, sizeof(on_seat)); /* the last seat's udpKey with it */
                if (on_s.have && on_s.seated) memory_copy(on_seat, on_roster_seat, seat_size);
            }
            if (seat_size) on_seat_taken_at = 0;
            ReleaseSRWLockExclusive(&on_lock);
            fi_udp_zero(on_roster_seat, sizeof(on_roster_seat));
            if ((seat_size != 0) != (last_seat == 1)) {
                on_log(seat_size ? "the server gives the player a lobby seat: it is in the next seat answer."
                                 : "no lobby seat now.",
                       "", "");
            }
            last_seat = seat_size != 0;
            on_nap(300); /* never faster than the server's limit allows */
            continue;
        }
        OnFailure f;
        on_fail(status, on_roster_body, r.size, r.retry_after, &f);
        if (on_success(status)) {
            f.kind = ON_TRANSIENT;
            f.seconds = 0;
            f.message = "The server's answer is not a lobby roster.";
        }
        fi_udp_zero(on_roster_body, sizeof(on_roster_body));
        has_cursor = 0;
        if (f.kind == ON_SIGNED_OUT) {
            AcquireSRWLockExclusive(&on_lock);
            if (on_same(on_presence, token)) fi_udp_zero(on_presence, sizeof(on_presence)); /* the session thread signs in again */
            ReleaseSRWLockExclusive(&on_lock);
            fi_udp_zero(token, sizeof(token));
            on_nap(300); /* the session thread signs in again, at most once every 5 s (on_presence_sign_in) */
            continue;
        }
        fi_udp_zero(token, sizeof(token));
        on_log_failure("the lobby roster did not answer; asked again later", status, &f);
        unsigned wait = f.kind == ON_LIMITED                         ? (f.seconds < 900u ? f.seconds : 900u)
                        : f.kind == ON_REFUSED || f.kind == ON_GAME ? 60u
                                                                    : (f.seconds < 5u ? 5u : f.seconds > 60u ? 60u : f.seconds);
        on_nap(wait * 1000u);
    }
    return 0;
}

/* -------------------------------------------------------------------------------------------- for the other online modules */
int fi_on_presence(char *out, size_t cap) {
    out[0] = 0;
    AcquireSRWLockShared(&on_lock);
    int ok = on_s.have && on_s.seated && !on_hold && on_presence[0] && !on_refused[0];
    if (ok) on_copy(out, cap, on_presence, text_length(on_presence));
    ReleaseSRWLockShared(&on_lock);
    return ok && out[0];
}

void fi_on_presence_lost(const char *token) {
    AcquireSRWLockExclusive(&on_lock);
    if (token && token[0] && on_same(on_presence, token)) fi_udp_zero(on_presence, sizeof(on_presence));
    ReleaseSRWLockExclusive(&on_lock);
}

unsigned fi_on_server_call(const wchar_t *method, const char *path, const char *bearer, const char *game, const char *body,
                           unsigned timeout_ms, char *out, size_t cap, FiOnlineReply *reply) {
    char own[20];
    if (!game) {
        fi_on_game(own, sizeof(own));
        game = own;
    }
    return fi_online_http(&on_server, method, path, bearer, game[0] ? game : 0, body, body ? text_length(body) : 0, timeout_ms, out,
                          cap, reply);
}

unsigned fi_on_idp_call(const wchar_t *method, const char *path, const char *body, unsigned timeout_ms, char *out, size_t cap,
                        FiOnlineReply *reply) {
    /* the caller's own copy of the presence (taken under on_lock, no lock held across the call), zeroed after it */
    char *bearer = (char *)fi_on_work_new(ON_BEARER_MAX);
    unsigned status = 0;
    fi_udp_zero(reply, sizeof(*reply));
    if (!bearer) return 0;
    AcquireSRWLockShared(&on_lock);
    on_copy(bearer, ON_BEARER_MAX, on_idp_presence, text_length(on_idp_presence));
    ReleaseSRWLockShared(&on_lock);
    if (bearer[0]) {
        status = fi_online_http(&on_idp, method, path, bearer, 0, body, body ? text_length(body) : 0, timeout_ms, out, cap, reply);
    }
    fi_on_work_free(bearer, ON_BEARER_MAX);
    return status;
}

void *fi_on_work_new(size_t n) {
    return HeapAlloc(GetProcessHeap(), HEAP_ZERO_MEMORY, n);
}
void fi_on_work_free(void *p, size_t n) {
    if (!p) return;
    fi_udp_zero(p, n);
    HeapFree(GetProcessHeap(), 0, p);
}

void fi_on_fail(unsigned status, const char *body, size_t n, unsigned retry_after, OnFailure *f) {
    on_fail(status, body, n, retry_after, f);
}
void fi_on_log(const char *a, const char *b, const char *c) {
    on_log(a, b, c);
}
int fi_on_nap(unsigned ms) {
    return on_nap(ms);
}
int fi_on_stopped(void) {
    return on_stopped != 0;
}
int fi_on_seated(void) {
    AcquireSRWLockShared(&on_lock);
    int seated = on_s.have && on_s.seated && !on_hold && !on_refused[0];
    ReleaseSRWLockShared(&on_lock);
    return seated;
}
void fi_on_game(char *out, size_t cap) {
    /* on_game is written once, under on_lock, by the session thread before its first session; the session's answer holds it too */
    AcquireSRWLockShared(&on_lock);
    if (on_s.have && on_s.game[0]) {
        on_copy(out, cap, on_s.game, text_length(on_s.game));
    } else {
        on_copy(out, cap, on_game, text_length(on_game));
    }
    ReleaseSRWLockShared(&on_lock);
}
void fi_on_name(char *out, size_t cap) {
    AcquireSRWLockShared(&on_lock);
    on_copy(out, cap, on_s.have ? on_s.name : "", on_s.have ? text_length(on_s.name) : 0);
    ReleaseSRWLockShared(&on_lock);
}
void fi_on_server_url(char *out, size_t cap) {
    on_copy(out, cap, on_ini.server, text_length(on_ini.server));
    for (size_t n = text_length(out); n && out[n - 1] == '/'; --n) out[n - 1] = 0;
}
void fi_on_server_host(char *out, size_t cap) {
    const char *s = on_ini.server;
    for (const char *p = s; *p; ++p) {
        if (p[0] == ':' && p[1] == '/' && p[2] == '/') {
            s = p + 3;
            break;
        }
    }
    size_t n = 0;
    while (s[n] && s[n] != '/' && s[n] != ':' && s[n] != '?') ++n;
    on_copy(out, cap, s, n);
}
unsigned long long fi_on_server_us(void) {
    AcquireSRWLockShared(&on_lock);
    long long offset = on_has_clock ? on_clock_us : 0;
    ReleaseSRWLockShared(&on_lock);
    return (unsigned long long)((long long)on_unix_us() + offset);
}
void fi_on_format_instant(unsigned long long us, char out[28]) {
    on_format_instant(us, out);
}
int fi_on_take_seat(const char *seat, size_t n) {
    size_t size = 0;
    AcquireSRWLockExclusive(&on_seat_json_lock);
    if (seat && n && *seat == '{') size = on_seat_json(seat, n, on_taken_seat, sizeof(on_taken_seat));
    AcquireSRWLockExclusive(&on_lock);
    if (size && on_s.have && on_s.seated) {
        fi_udp_zero(on_seat, sizeof(on_seat));
        memory_copy(on_seat, on_taken_seat, size);
        on_seat_taken_at = GetTickCount64();
    } else if (!seat) {
        fi_udp_zero(on_seat, sizeof(on_seat));
        on_seat_taken_at = 0;
    }
    ReleaseSRWLockExclusive(&on_lock);
    fi_udp_zero(on_taken_seat, sizeof(on_taken_seat));
    ReleaseSRWLockExclusive(&on_seat_json_lock);
    return size != 0;
}

/* -------------------------------------------------------------------------------------------- the module */
void fi_online_begin(const FiOnlineIni *ini) {
    if (InterlockedExchange(&on_started, 1)) return;
    memory_copy(&on_ini, ini, sizeof(on_ini));
    if (!fi_online_origin(on_ini.server, &on_server) ||
        !fi_online_origin(on_ini.identity[0] ? on_ini.identity : on_ini.server, &on_idp)) {
        on_refuse("The server address in Infinity Launcher's settings cannot be used.");
        return;
    }
    on_begun_at = GetTickCount64();
    on_next_poll = on_begun_at;
    HANDLE thread = CreateThread(0, 0, on_session_thread, 0, 0, 0);
    if (thread) {
        CloseHandle(thread);
    } else {
        on_refuse("The online session's thread did not start.");
    }
}

int fi_online_active(void) {
    return on_started != 0;
}

int fi_online_queue_hold(void) {
    if (!on_started || on_stopped) return 0;
    AcquireSRWLockExclusive(&on_lock);
    int ok = !on_refused[0] && on_s.have;
    if (ok) on_hold = 1;
    ReleaseSRWLockExclusive(&on_lock);
    if (ok) {
        on_log("the game plays offline this run; the hook keeps its place in the server's queue (a seat then needs the game "
               "started again from Infinity Launcher).", "", "");
    }
    return ok;
}

void fi_online_end(void) {
    if (!on_started || InterlockedExchange(&on_stopped, 1)) return;
    AcquireSRWLockExclusive(&on_lock);
    if (!on_refused[0]) on_copy(on_refused, sizeof(on_refused), "The online session ended.", text_length("The online session ended."));
    ReleaseSRWLockExclusive(&on_lock);
    on_end_session(ON_END_TIMEOUT_MS);
    on_end_presences(ON_END_TIMEOUT_MS); /* the server's, then the Identity Provider's */
    on_log("the online session ended: the seat and the presences are given up.", "", "");
}

/* -------------------------------------------------------------------------------------------- the local API, in-process */
static unsigned on_answer(unsigned status, const char *json, char *out, size_t cap, size_t *size) {
    size_t n = text_length(json);
    if (n < cap) {
        memory_copy(out, json, n);
        out[n] = 0;
        *size = n;
    }
    return status;
}

/* {"state":"<state>","message":"<message>"} (LocalApi.State). */
static unsigned on_state_answer(unsigned status, const char *state, const char *message, char *out, size_t cap, size_t *size) {
    OnOut o = {out, cap, 0, 0};
    out_s(&o, "{");
    out_member(&o, "state", state, 0);
    out_member(&o, "message", message, 1);
    out_s(&o, "}");
    *size = o.over ? 0 : o.n;
    if (o.over) out[0] = 0;
    return status;
}

/* POST /local/v1/seat (LocalApi.SeatAsync with SeatSession.WantAsync). */
static unsigned on_seat_answer(char *out, size_t cap, size_t *size) {
    char message[ON_TEXT], now_text[28];
    OnOut o = {out, cap, 0, 0};
    unsigned status = 200;
    AcquireSRWLockExclusive(&on_lock);
    on_asked = 1;
    on_asked_at = GetTickCount64();
    if (on_refused[0]) {
        on_copy(message, sizeof(message), on_refused, text_length(on_refused));
        status = 409;
    } else if (on_hold && on_s.have && on_s.seated) {
        /* the seat granted to the held place is the next start's: this run plays offline */
        static const char held[] = "This run plays offline: start the game again from Infinity Launcher to take the seat.";
        on_copy(message, sizeof(message), held, sizeof(held) - 1);
        status = 409;
    } else if (!on_s.have || (!on_s.seated && on_busy[0])) {
        /* SeatSession.Answer: seated wins; queued only while nothing is being retried */
        const char *why = on_busy[0] ? on_busy : "Not connected yet.";
        on_copy(message, sizeof(message), why, text_length(why));
        status = on_busy[0] && on_busy_refused ? 409 : 503; /* the game's refusals answer refused, as in C# */
    } else if (on_s.seated) {
        now_text[0] = 0;
        if (on_has_clock) on_format_instant((unsigned long long)((long long)on_unix_us() + on_clock_us), now_text);
        out_s(&o, "{\"state\":\"seated\"");
        out_member(&o, "name", on_s.name, 1);
        out_member(&o, "game", on_s.game, 1);
        out_member(&o, "sessionKey", on_s.key, 1);
        out_member(&o, "gameBase", on_s.game_base, 1);
        out_member(&o, "udpEndpoint", on_s.udp, 1);
        out_member(&o, "xuid", on_s.xuid, 1);
        out_member(&o, "profileId", on_s.profile, 1);
        out_member(&o, "serverTime", now_text, 1);
        out_s(&o, ",\"lobbySeat\":");
        out_s(&o, on_seat[0] ? on_seat : "null");
        out_s(&o, "}");
    } else {
        out_s(&o, "{\"state\":\"queued\",\"position\":");
        out_u64(&o, on_s.has_position ? on_s.position : 0);
        out_s(&o, ",\"seatsTotal\":");
        out_u64(&o, on_s.seats_total);
        out_s(&o, "}");
    }
    ReleaseSRWLockExclusive(&on_lock);
    if (status == 409) return on_state_answer(409, "refused", message, out, cap, size);
    if (status == 503) return on_state_answer(503, "unavailable", message, out, cap, size);
    if (o.over) {
        fi_udp_zero(out, cap);
        *size = 0;
        return 200;
    }
    *size = o.n;
    return 200;
}

/* POST /local/v1/game/state (GameStates.Post): the mode is kept for the activity report. */
static unsigned on_game_state(const char *body, size_t n, char *out, size_t cap, size_t *size) {
    const char *game = 0, *mode = 0;
    size_t game_size = 0, mode_size = 0;
    int ok = body && json_text(body, n, "game", &game, &game_size) && game_size > 0 && game_size <= 16;
    for (size_t i = 0; ok && i < game_size; ++i) ok &= (game[i] >= 'a' && game[i] <= 'z') || (game[i] >= '0' && game[i] <= '9');
    if (!ok) {
        return on_state_answer(400, "invalid",
                               "a game state: {game, loaded, screen, racing, activity, inEvent, canAcceptInvite, lobbyKind, "
                               "matchmaking, mode?}",
                               out, cap, size);
    }
    if (!json_text(body, n, "mode", &mode, &mode_size) || !on_mode_known(mode, mode_size)) mode_size = 0;
    AcquireSRWLockExclusive(&on_lock);
    on_copy(on_state_game, sizeof(on_state_game), game, game_size);
    on_copy(on_state_mode, sizeof(on_state_mode), mode_size ? mode : "", mode_size);
    on_state_at = GetTickCount64();
    ReleaseSRWLockExclusive(&on_lock);
    return 204;
}

static int on_path_is(const char *path, const char *want) {
    return on_same(path, want);
}

unsigned fi_online_local(const wchar_t *method, const wchar_t *path, const char *body, size_t body_size, char *out, size_t cap,
                         size_t *size) {
    char route[256], verb[8];
    const char *query = "";
    size_t n = 0;
    *size = 0;
    if (cap) out[0] = 0;
    if (!cap || body_size > 0xffffu) return 0;
    for (; path[n] && n + 1 < sizeof(route); ++n) {
        if (path[n] < 0x20 || path[n] >= 0x7f) return on_answer(404, "", out, cap, size);
        route[n] = (char)path[n];
    }
    if (path[n]) return on_answer(404, "", out, cap, size);
    route[n] = 0;
    for (size_t i = 0; i < n; ++i) {
        if (route[i] == '?') {
            route[i] = 0;
            query = route + i + 1;
            break;
        }
    }
    size_t m = 0;
    for (; method[m] && m + 1 < sizeof(verb); ++m) verb[m] = (char)method[m];
    verb[m] = 0;
    static const struct {
        const char *path, *method;
    } routes[] = {{"/local/v1/seat", "POST"}, {"/local/v1/lobby/intent", "GET"}, {"/local/v1/lobby/moved", "POST"},
                  {"/local/v1/game/state", "POST"}};
    for (unsigned i = 0; i < ARRAY_COUNT(routes); ++i) {
        if (!on_path_is(route, routes[i].path)) continue;
        if (!on_same(verb, routes[i].method)) return on_answer(405, "", out, cap, size);
        switch (i) {
        case 0:
            return on_seat_answer(out, cap, size);
        case 1:
            return fi_on_intent_answer(query, out, cap, size); /* online_lobby.c */
        case 2:
            return fi_on_moved_answer(body, body ? body_size : 0, out, cap, size);
        default:
            return on_game_state(body, body ? body_size : 0, out, cap, size);
        }
    }
    /* the overlay's view and toasts and their actions (online_overlay.c) */
    unsigned status = 0;
    if (fi_on_overlay_route(verb, route, query, body, body ? body_size : 0, out, cap, size, &status)) return status;
    /* the friends and instance routes and anything else */
    return on_answer(404, "", out, cap, size);
}
