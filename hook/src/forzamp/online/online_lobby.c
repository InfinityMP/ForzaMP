/* ForzaMP hook, GPL-3.0-or-later (see LICENSE).

   The lobby the player is in, for the overlay's Lobby page (docs/contracts/MOD_OVERLAY.md 3.3): what the roster thread reads
   (GET /seat/v1/lobby), the PIN join (POST /seat/v1/lobby/pin) and the leave (DELETE /seat/v1/lobby), and the lobby intents
   launch.c follows (GET /local/v1/lobby/intent, POST /local/v1/lobby/moved; LAUNCHER_API.md "Lobby move-in"): a seat from a
   PIN or an accepted invite is a move, a leave is a leave. Lobbies are made and found in the game only: none is made or listed
   here. The PIN of a private lobby is shown to its members and never logged; the seat's udpKey never leaves online_session.c's
   seat answer (the intent holds no secret). */
#include "online_internal.h"
#include "../forzamp.h"

#define LB_BODY_MAX 16384u
#define LB_INTENT_WINDOW_US 60000000ull /* a move or a leave is done within a minute, or not at all */
#define LB_WAIT_MAX_S 25u

static SRWLOCK lb_lock = SRWLOCK_INIT; /* lb_now, lb_intent */
static FiOnLobby lb_now;

static struct {
    unsigned long long seq;
    int open; /* raised, not answered yet */
    char action[8], via[8], game[20], lobby_id[FI_ON_ID_MAX], activity[24], kind[8], host[24], deadline[28];
    char session[512]; /* the seat's gameSession object, "" null */
} lb_intent;

/* ------------------------------------------------------------------------------------------------ the roster */
static FiOnLobby lb_read; /* the roster thread's (fi_on_lobby_roster is only called from it) */

static int lb_same(const FiOnLobby *a, const FiOnLobby *b) {
    if (a->in_lobby != b->in_lobby || a->capacity != b->capacity || a->count != b->count || !fi_on_same(a->lobby_id, b->lobby_id) ||
        !fi_on_same(a->name, b->name) || !fi_on_same(a->kind, b->kind) || !fi_on_same(a->activity, b->activity) ||
        !fi_on_same(a->leader, b->leader) || !fi_on_same(a->pin, b->pin)) {
        return 0;
    }
    for (unsigned i = 0; i < a->count; ++i) {
        if (!fi_on_same(a->players[i].tag, b->players[i].tag) || !fi_on_same(a->players[i].xuid, b->players[i].xuid) ||
            a->players[i].you != b->players[i].you) {
            return 0;
        }
    }
    return 1;
}

void fi_on_lobby_roster(const char *body, size_t n) {
    FiOnLobby *r = &lb_read;
    fi_udp_zero(r, sizeof(*r));
    if (body && jr_true(body, n, "inLobby")) {
        r->in_lobby = 1;
        jr_text(body, n, "lobbyId", r->lobby_id, sizeof(r->lobby_id));
        jr_text(body, n, "name", r->name, sizeof(r->name));
        if (!jr_text(body, n, "kind", r->kind, sizeof(r->kind)) || !fi_on_same(r->kind, "private")) fi_on_copy(r->kind, sizeof(r->kind), "open");
        jr_text(body, n, "activity", r->activity, sizeof(r->activity));
        if (!jr_text(body, n, "leader", r->leader, sizeof(r->leader)) || !fi_on_tag_ok(r->leader)) r->leader[0] = 0;
        {
            char digits[24];
            r->capacity = 0;
            if (jr_digits(body, n, "capacity", digits, sizeof(digits))) {
                for (size_t i = 0; digits[i] && r->capacity < 1000u; ++i) r->capacity = r->capacity * 10u + (unsigned)(digits[i] - '0');
            }
        }
        /* a private lobby's PIN: 6 digits, shown to its members (as a string or a number) */
        if (!jr_digits(body, n, "pin", r->pin, sizeof(r->pin)) || text_length(r->pin) != 6) fi_udp_zero(r->pin, sizeof(r->pin));
        FiJson it;
        const char *v = 0, *e = 0;
        if (jr_array(body, n, "players", &it)) {
            while (r->count < FI_ON_PLAYERS_MAX && jr_next(&it, &v, &e)) {
                if (*v != '{') continue;
                size_t m = (size_t)(e - v);
                unsigned k = r->count;
                if (!jr_text(v, m, "gamertag", r->players[k].tag, sizeof(r->players[k].tag)) || !fi_on_tag_ok(r->players[k].tag)) continue;
                jr_digits(v, m, "xuid", r->players[k].xuid, sizeof(r->players[k].xuid));
                r->players[k].you = jr_true(v, m, "isYou");
                ++r->count;
            }
        }
    }
    AcquireSRWLockExclusive(&lb_lock);
    int changed = !lb_same(&lb_now, r);
    if (changed) {
        fi_udp_zero(&lb_now, sizeof(lb_now));
        memory_copy(&lb_now, r, sizeof(lb_now));
    }
    ReleaseSRWLockExclusive(&lb_lock);
    fi_udp_zero(r, sizeof(*r));
    if (changed) fi_on_bump();
}

void fi_on_lobby_get(FiOnLobby *out) {
    AcquireSRWLockShared(&lb_lock);
    memory_copy(out, &lb_now, sizeof(*out));
    ReleaseSRWLockShared(&lb_lock);
}

/* ------------------------------------------------------------------------------------------------ the intents */
static volatile LONG lb_intent_gen;

static void lb_raise(const char *action, const char *via, const char *seat, size_t n) {
    char deadline[28];
    fi_on_format_instant(fi_on_server_us() + LB_INTENT_WINDOW_US, deadline);
    AcquireSRWLockExclusive(&lb_lock);
    lb_intent.seq += 1;
    lb_intent.open = 1;
    fi_on_copy(lb_intent.action, sizeof(lb_intent.action), action);
    fi_on_copy(lb_intent.via, sizeof(lb_intent.via), via ? via : "");
    fi_on_copy(lb_intent.deadline, sizeof(lb_intent.deadline), deadline);
    lb_intent.game[0] = lb_intent.lobby_id[0] = lb_intent.activity[0] = lb_intent.kind[0] = lb_intent.host[0] = lb_intent.session[0] = 0;
    if (seat && n) {
        const char *v = 0, *e = 0;
        if (!jr_text(seat, n, "game", lb_intent.game, sizeof(lb_intent.game))) lb_intent.game[0] = 0;
        if (!jr_text(seat, n, "lobbyId", lb_intent.lobby_id, sizeof(lb_intent.lobby_id)) || !fi_on_id_ok(lb_intent.lobby_id)) {
            lb_intent.lobby_id[0] = 0;
        }
        jr_text(seat, n, "activity", lb_intent.activity, sizeof(lb_intent.activity));
        if (!jr_text(seat, n, "kind", lb_intent.kind, sizeof(lb_intent.kind)) || !fi_on_same(lb_intent.kind, "private")) {
            fi_on_copy(lb_intent.kind, sizeof(lb_intent.kind), "open");
        }
        jr_digits(seat, n, "hostXuid", lb_intent.host, sizeof(lb_intent.host));
        /* gameSession {scid, templateName, name}: passed on as it came (launch.c checks its characters), when it fits */
        if (json_member(seat, n, "gameSession", &v, &e) && v < e && *v == '{' && (size_t)(e - v) < sizeof(lb_intent.session)) {
            int plain = 1;
            for (const char *p = v; p < e; ++p) plain &= (unsigned char)*p >= 0x20 && (unsigned char)*p < 0x7f;
            if (plain) {
                memory_copy(lb_intent.session, v, (size_t)(e - v));
                lb_intent.session[e - v] = 0;
            }
        }
    }
    ReleaseSRWLockExclusive(&lb_lock);
    InterlockedIncrement(&lb_intent_gen);
    fi_on_log("lobby intent raised: ", action, via && via[0] ? " (overlay)." : ".");
}

void fi_on_intent_move(const char *via, const char *seat, size_t n) {
    lb_raise("move", via, seat, n);
}
void fi_on_intent_leave(void) {
    lb_raise("leave", "", 0, 0);
}

static void lb_member(FiJw *o, const char *key, const char *value) {
    jw_key(o, key, 0);
    if (value[0]) {
        jw_str(o, value);
    } else {
        jw_s(o, "null");
    }
}

unsigned fi_on_intent_answer(const char *query, char *out, size_t cap, size_t *size) {
    unsigned long long wait = 0, seq = 0;
    int has_wait = fi_on_query_number(query, "wait", &wait), has_seq = fi_on_query_number(query, "seq", &seq);
    if (has_wait < 0) return fi_on_state_answer(400, "invalid", "wait: seconds", out, cap, size);
    if (has_seq < 0) return fi_on_state_answer(400, "invalid", "seq: a number", out, cap, size);
    if (wait && has_seq) {
        /* nothing new: held until an intent is raised, or the wait is over */
        unsigned long long until = GetTickCount64() + (wait < LB_WAIT_MAX_S ? wait : LB_WAIT_MAX_S) * 1000ull;
        for (;;) {
            AcquireSRWLockShared(&lb_lock);
            unsigned long long now_seq = lb_intent.seq;
            ReleaseSRWLockShared(&lb_lock);
            if (now_seq != seq || fi_on_stopped() || GetTickCount64() >= until) break;
            Sleep(50);
        }
    }
    FiJw o;
    jw_init(&o, out, cap);
    AcquireSRWLockShared(&lb_lock);
    jw_s(&o, "{\"seq\":");
    jw_u64(&o, lb_intent.seq);
    if (!lb_intent.seq) {
        jw_s(&o, ",\"action\":\"none\",\"via\":null,\"game\":null,\"lobbyId\":null,\"activity\":null,\"kind\":null,\"hostXuid\":null,"
                 "\"deadline\":null,\"gameSession\":null");
    } else {
        lb_member(&o, "action", lb_intent.action);
        lb_member(&o, "via", lb_intent.via);
        lb_member(&o, "game", lb_intent.game);
        lb_member(&o, "lobbyId", lb_intent.lobby_id);
        lb_member(&o, "activity", lb_intent.activity);
        lb_member(&o, "kind", lb_intent.kind);
        lb_member(&o, "hostXuid", lb_intent.host);
        lb_member(&o, "deadline", lb_intent.deadline);
        jw_s(&o, ",\"gameSession\":");
        jw_s(&o, lb_intent.session[0] ? lb_intent.session : "null");
    }
    jw_s(&o, "}");
    ReleaseSRWLockShared(&lb_lock);
    *size = o.over ? 0 : o.n;
    if (o.over) out[0] = 0;
    return 200;
}

/* The notice of how an intent went (its moved answer). */
static void lb_moved_notice(int leave, const char *via, int ok, const char *reason) {
    if (leave) {
        if (ok) {
            fi_on_notice("success", fi_on_text(T_LEFT_SOLO), 0);
        } else {
            fi_on_notice("info", fi_on_text(T_LEFT_MANUAL), 0);
        }
        return;
    }
    if (fi_on_same(reason, "started")) {
        fi_on_notice("success", fi_on_text(fi_on_same(via, "invite") ? T_MOVE_INVITE : T_MOVE_STARTED), 0);
    } else if (fi_on_same(reason, "already")) {
        /* the game is in that lobby already: nothing to say */
    } else if (fi_on_same(reason, "manual")) {
        fi_on_notice("info", fi_on_text(T_MOVE_MANUAL), 0);
    } else if (fi_on_same(reason, "in_event")) {
        fi_on_notice("info", fi_on_text(T_MOVE_IN_EVENT), 0);
    } else if (fi_on_same(reason, "not_ready")) {
        fi_on_notice("info", fi_on_text(T_MOVE_NOT_READY), 0);
    } else {
        fi_on_notice("warning", fi_on_text(T_MOVE_FAILED), 0);
    }
}

unsigned fi_on_moved_answer(const char *body, size_t n, char *out, size_t cap, size_t *size) {
    static const char *const reasons[7] = {"started", "already", "manual", "in_event", "not_ready", "failed", "timeout"};
    unsigned long long seq = 0;
    const char *v = 0, *e = 0;
    char reason[16];
    int ok = body && json_u64(body, n, "seq", &seq) && json_member(body, n, "ok", &v, &e) &&
             ((e - v == 4 && memory_equal(v, "true", 4)) || (e - v == 5 && memory_equal(v, "false", 5))) &&
             jr_text(body, n, "reason", reason, sizeof(reason));
    int known = 0;
    for (unsigned i = 0; ok && i < 7; ++i) known |= fi_on_same(reason, reasons[i]);
    if (!ok || !known) {
        return fi_on_state_answer(400, "invalid",
                                  "seq (number), ok (bool), reason: started, already, manual, in_event, not_ready, failed or timeout",
                                  out, cap, size);
    }
    int went = e - v == 4;
    char via[8];
    AcquireSRWLockExclusive(&lb_lock);
    int open = lb_intent.open && lb_intent.seq == seq;
    int leave = fi_on_same(lb_intent.action, "leave");
    fi_on_copy(via, sizeof(via), lb_intent.via);
    if (open) lb_intent.open = 0;
    ReleaseSRWLockExclusive(&lb_lock);
    if (!open) {
        const char *stale = "{\"state\":\"stale\"}";
        size_t m = text_length(stale);
        if (m < cap) {
            memory_copy(out, stale, m + 1);
            *size = m;
        }
        return 409;
    }
    fi_on_log("lobby intent answered by the game: ", reason, ".");
    lb_moved_notice(leave, via, went, reason);
    *size = 0;
    if (cap) out[0] = 0;
    return 204;
}

/* ------------------------------------------------------------------------------------------------ the overlay's actions */
/* A lobby action's own buffers (fi_on_work_new): no lock is held across its call to the server; online_overlay.c keeps two
   lobby actions from running at once. */
typedef struct {
    char body[LB_BODY_MAX], token[FI_ON_BEARER_MAX], request[64];
} LbWork;

/* A failure's answer: the status and the text. */
static unsigned lb_refusal(const OnFailure *f, int pin, const char **message) {
    if (pin) {
        if (fi_on_code_is(f, "PIN_UNKNOWN")) {
            *message = fi_on_text(T_PIN_UNKNOWN);
        } else if (fi_on_code_is(f, "LOBBY_FULL")) {
            *message = fi_on_text(T_PIN_FULL);
        } else if (fi_on_code_is(f, "BARRED")) {
            *message = fi_on_text(T_PIN_BARRED);
        } else if (fi_on_code_is(f, "GAME_MISMATCH")) {
            *message = fi_on_text(T_PIN_GAME);
        } else if (fi_on_code_is(f, "PRIVATE_NOT_SERVED")) {
            *message = fi_on_text(T_PIN_NOT_SERVED);
        } else if (f->kind == ON_LIMITED) {
            *message = fi_on_text(T_TOO_MANY);
        } else if (fi_on_code_is(f, "SESSION_REQUIRED") || f->kind == ON_SIGNED_OUT) {
            *message = fi_on_text(T_NOT_SEATED);
        } else {
            *message = fi_on_text(T_PIN_FAILED);
        }
        return 409;
    }
    *message = f->kind == ON_LIMITED ? fi_on_text(T_TOO_MANY) : fi_on_text(T_LEAVE_FAILED);
    return 409;
}

unsigned fi_on_lobby_join_pin(const char *pin, const char **message) {
    *message = 0;
    size_t n = text_length(pin);
    int digits = n == 6;
    for (size_t i = 0; digits && i < n; ++i) digits = pin[i] >= '0' && pin[i] <= '9';
    if (!digits) {
        *message = fi_on_text(T_PIN_DIGITS);
        return 400;
    }
    {
        AcquireSRWLockShared(&lb_lock);
        int in_private = lb_now.in_lobby && fi_on_same(lb_now.kind, "private");
        ReleaseSRWLockShared(&lb_lock);
        if (in_private) {
            *message = fi_on_text(T_PIN_IN_PRIVATE);
            return 409;
        }
    }
    unsigned answer = 200;
    LbWork *w = (LbWork *)fi_on_work_new(sizeof(LbWork));
    if (!w) {
        *message = fi_on_text(T_PIN_FAILED);
        return 409;
    }
    if (!fi_on_presence(w->token, sizeof(w->token))) {
        *message = fi_on_text(T_NOT_SEATED);
        answer = 409;
    } else {
        FiJw o;
        jw_init(&o, w->request, sizeof(w->request));
        jw_s(&o, "{\"pin\":\"");
        jw_s(&o, pin);
        jw_s(&o, "\"}");
        FiOnlineReply r;
        unsigned status = fi_on_server_call(L"POST", "/seat/v1/lobby/pin", w->token, 0, w->request, 15000u, w->body, sizeof(w->body), &r);
        fi_udp_zero(w->request, sizeof(w->request));
        const char *v = 0, *e = 0;
        if (status >= 200 && status < 300 && json_member(w->body, r.size, "seat", &v, &e) && v < e && *v == '{' &&
            fi_on_take_seat(v, (size_t)(e - v))) {
            fi_on_log("joined a private lobby with a PIN: the game is asked to move.", "", "");
            fi_on_intent_move("pin", v, (size_t)(e - v));
        } else {
            OnFailure f;
            fi_on_fail(status, w->body, r.size, r.retry_after, &f);
            if (f.kind == ON_SIGNED_OUT) fi_on_presence_lost(w->token);
            if (status >= 200 && status < 300) f.code[0] = 0; /* an answer without a seat */
            answer = lb_refusal(&f, 1, message);
            fi_on_log("the PIN join was refused: ", f.code[0] ? f.code : "no seat in the answer", ".");
        }
    }
    fi_on_work_free(w, sizeof(LbWork));
    fi_on_bump();
    return answer;
}

unsigned fi_on_lobby_leave(const char **message) {
    *message = 0;
    {
        AcquireSRWLockShared(&lb_lock);
        int in = lb_now.in_lobby;
        ReleaseSRWLockShared(&lb_lock);
        if (!in) return 404;
    }
    unsigned answer = 200;
    LbWork *w = (LbWork *)fi_on_work_new(sizeof(LbWork));
    if (!w) {
        *message = fi_on_text(T_LEAVE_FAILED);
        return 409;
    }
    if (!fi_on_presence(w->token, sizeof(w->token))) {
        *message = fi_on_text(T_NOT_SEATED);
        answer = 409;
    } else {
        FiOnlineReply r;
        unsigned status = fi_on_server_call(L"DELETE", "/seat/v1/lobby", w->token, 0, 0, 15000u, w->body, sizeof(w->body), &r);
        if (status == 204 || status == 200 || status == 404) {
            /* 404: in no lobby already; either way the game goes back to playing alone */
            fi_on_take_seat(0, 0);
            AcquireSRWLockExclusive(&lb_lock);
            fi_udp_zero(&lb_now, sizeof(lb_now));
            ReleaseSRWLockExclusive(&lb_lock);
            fi_on_log("left the lobby: the game is asked to play alone.", "", "");
            fi_on_intent_leave();
        } else {
            OnFailure f;
            fi_on_fail(status, w->body, r.size, r.retry_after, &f);
            if (f.kind == ON_SIGNED_OUT) fi_on_presence_lost(w->token);
            answer = lb_refusal(&f, 0, message);
            fi_on_log("the lobby leave was refused: ", f.code[0] ? f.code : "no answer", ".");
        }
    }
    fi_on_work_free(w, sizeof(LbWork));
    fi_on_bump();
    return answer;
}
