/* ForzaMP hook, GPL-3.0-or-later (see LICENSE).

   Friend invites for the overlay of an Infinity Launcher start (docs/contracts/MOD_OVERLAY.md 3.4, LOBBY_API.md 8): the
   friends list (GET /seat/v1/friends, long poll) for the Invite column, the invites inbox (GET /seat/v1/invites, long poll) for
   the hold-Y invite toasts, the invite sent (POST /seat/v1/invites, with the Identity Provider's carry for a friend who is not on
   this server, taken back when that fails), the accept (a seat, then the move intent) and the decline. Invitations into another
   game, or on another server (the Identity Provider's notices), are info toasts only: nothing to accept here.
   Each list is read only once the overlay asks for what shows it. Gamertags and ids are logged, tokens never. */
#include "online_internal.h"
#include "../forzamp.h"

#define IV_BODY_MAX 65536u
#define IV_POLL_TIMEOUT_MS 32000u
#define IV_ELSEWHERE_MS 10000u
#define IV_SEEN_MAX 64u
#define IV_SENDING_MAX 8u

static SRWLOCK iv_lock = SRWLOCK_INIT; /* everything below that is not a thread's own */
static FiOnFriend iv_friends[FI_ON_FRIENDS_MAX];
static unsigned iv_friend_count;
static int iv_friends_loaded;
static FiOnInvite iv_incoming[FI_ON_INCOMING_MAX];
static unsigned iv_incoming_count;
static char iv_sent[IV_SENDING_MAX][FI_ON_TAG_MAX];    /* pending invites the player sent (the inbox's `sent`) */
static unsigned iv_sent_count;
static char iv_sending[IV_SENDING_MAX][FI_ON_TAG_MAX]; /* invites being sent now */
static unsigned iv_sending_count;
static unsigned iv_dismissed[IV_SEEN_MAX];             /* invite ids the player put away (their hash) */
static unsigned iv_dismissed_at;
static unsigned iv_seen[IV_SEEN_MAX];                  /* invitations from elsewhere already told (their hash) */
static unsigned iv_seen_at;
static volatile LONG iv_friends_started, iv_inbox_started;

static unsigned iv_hash(const char *a, const char *b) {
    unsigned h = 2166136261u;
    for (const char *p = a; p && *p; ++p) h = (h ^ (unsigned char)*p) * 16777619u;
    h = (h ^ 0xffu) * 16777619u;
    for (const char *p = b; p && *p; ++p) h = (h ^ (unsigned char)*p) * 16777619u;
    return h ? h : 1u;
}
static int iv_in(const unsigned *set, unsigned h) {
    for (unsigned i = 0; i < IV_SEEN_MAX; ++i) {
        if (set[i] == h) return 1;
    }
    return 0;
}

/* ------------------------------------------------------------------------------------------------ the friends list */
static char iv_friends_body[IV_BODY_MAX], iv_friends_token[FI_ON_BEARER_MAX];
static FiOnFriend iv_friends_read[FI_ON_FRIENDS_MAX];

/* GET /seat/v1/friends as a long poll (SEAT_API.md 5.1): the Invite column's rows. Its thread only. */
static unsigned iv_friends_parse(size_t n) {
    unsigned count = 0;
    FiJson it;
    const char *v = 0, *e = 0;
    fi_udp_zero(iv_friends_read, sizeof(iv_friends_read));
    if (!jr_array(iv_friends_body, n, "friends", &it)) return 0;
    while (count < FI_ON_FRIENDS_MAX && jr_next(&it, &v, &e)) {
        if (*v != '{') continue;
        size_t m = (size_t)(e - v);
        FiOnFriend *f = &iv_friends_read[count];
        char state[12];
        if (!jr_text(v, m, "name", f->tag, sizeof(f->tag)) || !fi_on_tag_ok(f->tag)) continue;
        jr_digits(v, m, "xuid", f->xuid, sizeof(f->xuid));
        jr_text(v, m, "state", state, sizeof(state));
        f->state = fi_on_same(state, "playing") ? FI_ON_PLAYING : fi_on_same(state, "online") ? FI_ON_ONLINE : FI_ON_OFFLINE;
        const char *pv = 0, *pe = 0;
        if (json_member(v, m, "playing", &pv, &pe) && pv < pe && *pv == '{') {
            jr_text(pv, (size_t)(pe - pv), "game", f->game, sizeof(f->game));
            jr_text(pv, (size_t)(pe - pv), "mode", f->mode, sizeof(f->mode));
        }
        ++count;
    }
    return count;
}

static DWORD WINAPI iv_friends_thread(void *unused) {
    (void)unused;
    unsigned long long cursor = 0;
    int has_cursor = 0;
    char path[64];
    while (!fi_on_stopped()) {
        if (!fi_on_presence(iv_friends_token, sizeof(iv_friends_token))) {
            has_cursor = 0;
            fi_on_nap(1000);
            continue;
        }
        FiJw o;
        jw_init(&o, path, sizeof(path));
        jw_s(&o, "/seat/v1/friends");
        if (has_cursor) {
            jw_s(&o, "?since=");
            jw_u64(&o, cursor);
        }
        FiOnlineReply r;
        unsigned status =
            fi_on_server_call(L"GET", path, iv_friends_token, 0, 0, IV_POLL_TIMEOUT_MS, iv_friends_body, sizeof(iv_friends_body), &r);
        unsigned long long got = 0;
        if (status == 200 && json_u64(iv_friends_body, r.size, "cursor", &got)) {
            fi_udp_zero(iv_friends_token, sizeof(iv_friends_token));
            unsigned count = iv_friends_parse(r.size);
            int changed = !has_cursor || got != cursor;
            cursor = got;
            has_cursor = 1;
            AcquireSRWLockExclusive(&iv_lock);
            changed |= !iv_friends_loaded || count != iv_friend_count ||
                       !memory_equal(iv_friends, iv_friends_read, sizeof(FiOnFriend) * count);
            memory_copy(iv_friends, iv_friends_read, sizeof(iv_friends));
            iv_friend_count = count;
            iv_friends_loaded = 1;
            ReleaseSRWLockExclusive(&iv_lock);
            fi_udp_zero(iv_friends_body, sizeof(iv_friends_body));
            if (changed) fi_on_bump();
            fi_on_nap(300);
            continue;
        }
        OnFailure f;
        fi_on_fail(status, iv_friends_body, r.size, r.retry_after, &f);
        fi_udp_zero(iv_friends_body, sizeof(iv_friends_body));
        if (f.kind == ON_SIGNED_OUT) fi_on_presence_lost(iv_friends_token);
        fi_udp_zero(iv_friends_token, sizeof(iv_friends_token));
        has_cursor = 0;
        unsigned wait = f.kind == ON_LIMITED ? (f.seconds < 120u ? (f.seconds ? f.seconds : 10u) : 120u) : f.kind == ON_SIGNED_OUT ? 1u : 10u;
        fi_on_log("the friends list did not answer; asked again later (", f.code[0] ? f.code : "no answer", ").");
        fi_on_nap(wait * 1000u);
    }
    return 0;
}

void fi_on_invites_want_friends(void) {
    if (InterlockedExchange(&iv_friends_started, 1)) return;
    HANDLE thread = CreateThread(0, 0, iv_friends_thread, 0, 0, 0);
    if (thread) {
        CloseHandle(thread);
    } else {
        InterlockedExchange(&iv_friends_started, 0);
    }
}

unsigned fi_on_friends_get(FiOnFriend *out, unsigned cap, int *loaded) {
    AcquireSRWLockShared(&iv_lock);
    unsigned n = iv_friend_count < cap ? iv_friend_count : cap;
    memory_copy(out, iv_friends, sizeof(FiOnFriend) * n);
    for (unsigned i = 0; i < n; ++i) {
        out[i].sending = out[i].sent = 0;
        for (unsigned k = 0; k < iv_sending_count; ++k) out[i].sending |= fi_on_same_tag(iv_sending[k], out[i].tag);
        for (unsigned k = 0; k < iv_sent_count; ++k) out[i].sent |= fi_on_same_tag(iv_sent[k], out[i].tag);
    }
    *loaded = iv_friends_loaded;
    ReleaseSRWLockShared(&iv_lock);
    return n;
}

/* ------------------------------------------------------------------------------------------------ the inbox */
static char iv_inbox_body[IV_BODY_MAX], iv_inbox_token[FI_ON_BEARER_MAX];
static FiOnInvite iv_incoming_read[FI_ON_INCOMING_MAX];
static char iv_sent_read[IV_SENDING_MAX][FI_ON_TAG_MAX];

/* The inbox's incoming (oldest first) and sent lists. Its thread only. */
static void iv_inbox_take(size_t n) {
    unsigned count = 0, sent = 0;
    unsigned long long now = GetTickCount64();
    FiJson it;
    const char *v = 0, *e = 0;
    fi_udp_zero(iv_incoming_read, sizeof(iv_incoming_read));
    fi_udp_zero(iv_sent_read, sizeof(iv_sent_read));
    if (jr_array(iv_inbox_body, n, "incoming", &it)) {
        while (count < FI_ON_INCOMING_MAX && jr_next(&it, &v, &e)) {
            if (*v != '{') continue;
            size_t m = (size_t)(e - v);
            FiOnInvite *x = &iv_incoming_read[count];
            unsigned long long expires = 0, generated = 0;
            if (!jr_text(v, m, "inviteId", x->id, sizeof(x->id)) || !fi_on_id_ok(x->id) ||
                !jr_text(v, m, "from", x->from, sizeof(x->from)) || !fi_on_tag_ok(x->from) || !json_u64(v, m, "expiresAt", &expires) ||
                !json_u64(v, m, "generatedAt", &generated) || expires <= generated) {
                fi_udp_zero(x, sizeof(*x));
                continue;
            }
            jr_text(v, m, "activity", x->activity, sizeof(x->activity));
            if (!jr_text(v, m, "lobbyKind", x->lobby_kind, sizeof(x->lobby_kind)) || !fi_on_same(x->lobby_kind, "private")) {
                fi_on_copy(x->lobby_kind, sizeof(x->lobby_kind), "open");
            }
            unsigned long long left = (expires - generated) * 1000ull;
            if (left > 600000ull) left = 600000ull;
            x->expires_at = now + left;
            x->stay_ms = left > 120000ull ? left : 120000ull; /* LOBBY_API.md 8.2: an invite lives 120 s here */
            ++count;
        }
    }
    if (jr_array(iv_inbox_body, n, "sent", &it)) {
        while (sent < IV_SENDING_MAX && jr_next(&it, &v, &e)) {
            if (*v != '{') continue;
            if (jr_text(v, (size_t)(e - v), "to", iv_sent_read[sent], FI_ON_TAG_MAX) && fi_on_tag_ok(iv_sent_read[sent])) ++sent;
        }
    }
    int changed = 0;
    AcquireSRWLockExclusive(&iv_lock);
    /* the invites the player put away stay away; one already listed keeps when it was first seen (its toast's place) */
    FiOnInvite next[FI_ON_INCOMING_MAX];
    unsigned kept = 0;
    for (unsigned i = 0; i < count; ++i) {
        if (iv_in(iv_dismissed, iv_hash(iv_incoming_read[i].id, ""))) continue;
        memory_copy(&next[kept], &iv_incoming_read[i], sizeof(FiOnInvite));
        next[kept].seen_at = now;
        for (unsigned k = 0; k < iv_incoming_count; ++k) {
            if (fi_on_same(iv_incoming[k].id, next[kept].id)) next[kept].seen_at = iv_incoming[k].seen_at;
        }
        ++kept;
    }
    changed = kept != iv_incoming_count;
    for (unsigned i = 0; !changed && i < kept; ++i) {
        changed = !fi_on_same(next[i].id, iv_incoming[i].id) ||
                  (next[i].expires_at > iv_incoming[i].expires_at + 2000u || next[i].expires_at + 2000u < iv_incoming[i].expires_at);
    }
    if (changed) {
        fi_udp_zero(iv_incoming, sizeof(iv_incoming));
        memory_copy(iv_incoming, next, sizeof(FiOnInvite) * kept);
        iv_incoming_count = kept;
    }
    if (sent != iv_sent_count || !memory_equal(iv_sent, iv_sent_read, sizeof(iv_sent))) {
        memory_copy(iv_sent, iv_sent_read, sizeof(iv_sent));
        iv_sent_count = sent;
        changed = 1;
    }
    ReleaseSRWLockExclusive(&iv_lock);
    if (changed) fi_on_bump();
}

static DWORD WINAPI iv_inbox_thread(void *unused) {
    (void)unused;
    unsigned long long cursor = 0;
    int has_cursor = 0;
    char path[64];
    while (!fi_on_stopped()) {
        if (!fi_on_presence(iv_inbox_token, sizeof(iv_inbox_token))) {
            has_cursor = 0;
            AcquireSRWLockExclusive(&iv_lock);
            int had = iv_incoming_count != 0;
            iv_incoming_count = 0;
            ReleaseSRWLockExclusive(&iv_lock);
            if (had) fi_on_bump();
            fi_on_nap(1000);
            continue;
        }
        FiJw o;
        jw_init(&o, path, sizeof(path));
        jw_s(&o, "/seat/v1/invites");
        if (has_cursor) {
            jw_s(&o, "?since=");
            jw_u64(&o, cursor);
        }
        FiOnlineReply r;
        unsigned status =
            fi_on_server_call(L"GET", path, iv_inbox_token, 0, 0, IV_POLL_TIMEOUT_MS, iv_inbox_body, sizeof(iv_inbox_body), &r);
        unsigned long long got = 0;
        if (status == 200 && json_u64(iv_inbox_body, r.size, "cursor", &got)) {
            fi_udp_zero(iv_inbox_token, sizeof(iv_inbox_token));
            cursor = got;
            has_cursor = 1;
            iv_inbox_take(r.size);
            fi_udp_zero(iv_inbox_body, sizeof(iv_inbox_body));
            fi_on_nap(300);
            continue;
        }
        OnFailure f;
        fi_on_fail(status, iv_inbox_body, r.size, r.retry_after, &f);
        fi_udp_zero(iv_inbox_body, sizeof(iv_inbox_body));
        if (f.kind == ON_SIGNED_OUT) fi_on_presence_lost(iv_inbox_token);
        fi_udp_zero(iv_inbox_token, sizeof(iv_inbox_token));
        has_cursor = 0;
        unsigned wait = f.kind == ON_LIMITED ? (f.seconds < 120u ? (f.seconds ? f.seconds : 10u) : 120u) : f.kind == ON_SIGNED_OUT ? 1u : 10u;
        fi_on_log("the invites inbox did not answer; asked again later (", f.code[0] ? f.code : "no answer", ").");
        fi_on_nap(wait * 1000u);
    }
    return 0;
}

/* ------------------------------------------------------------------------------------------------ invitations from elsewhere */
static char iv_else_body[IV_BODY_MAX], iv_else_token[FI_ON_BEARER_MAX], iv_else_data[1024];

/* Tells an invitation once (its hash not seen yet): an info toast "{from} is inviting you to play", the game's name below. */
static void iv_tell(const char *from, const char *key, int other_server, const char *game) {
    unsigned h = iv_hash(from, key);
    AcquireSRWLockExclusive(&iv_lock);
    int seen = iv_in(iv_seen, h);
    if (!seen) {
        iv_seen[iv_seen_at] = h;
        iv_seen_at = (iv_seen_at + 1u) % IV_SEEN_MAX;
    }
    ReleaseSRWLockExclusive(&iv_lock);
    if (seen) return;
    const FiGameProfile *row = fi_on_profile_of(game);
    fi_on_notice_body("info", fi_on_text(other_server ? T_ELSEWHERE_SERVER : T_ELSEWHERE), from,
                      row && row->display_name ? row->display_name : 0);
}

/* The other games' inboxes on this server (GET /seat/v1/invites with their X-Fi-Game). */
static void iv_other_games(void) {
    char own[20], id[8];
    fi_on_game(own, sizeof(own));
    for (unsigned g = 0; g < sizeof(fi_game_profiles) / sizeof(*fi_game_profiles) && !fi_on_stopped(); ++g) {
        fi_on_profile_id(&fi_game_profiles[g], id);
        if (!id[0] || fi_on_same(id, own)) continue;
        if (!fi_on_presence(iv_else_token, sizeof(iv_else_token))) return;
        FiOnlineReply r;
        unsigned status = fi_on_server_call(L"GET", "/seat/v1/invites", iv_else_token, id, 0, 10000u, iv_else_body, sizeof(iv_else_body), &r);
        fi_udp_zero(iv_else_token, sizeof(iv_else_token));
        FiJson it;
        const char *v = 0, *e = 0;
        if (status == 200 && jr_array(iv_else_body, r.size, "incoming", &it)) {
            while (jr_next(&it, &v, &e)) {
                char from[FI_ON_TAG_MAX], invite[FI_ON_ID_MAX];
                if (*v != '{' || !jr_text(v, (size_t)(e - v), "from", from, sizeof(from)) || !fi_on_tag_ok(from) ||
                    !jr_text(v, (size_t)(e - v), "inviteId", invite, sizeof(invite))) {
                    continue;
                }
                iv_tell(from, invite, 0, id);
            }
        }
        fi_udp_zero(iv_else_body, sizeof(iv_else_body));
    }
}

static int iv_hex(char c) {
    return c >= '0' && c <= '9' ? c - '0' : c >= 'a' && c <= 'f' ? c - 'a' + 10 : c >= 'A' && c <= 'F' ? c - 'A' + 10 : -1;
}

/* The Identity Provider's notices (GET /identity/v1/invites?game=forzamp): those for this game on this server are in the inbox
   already (accepted there); any other is told. */
static void iv_identity(void) {
    FiOnlineReply r;
    unsigned status = fi_on_idp_call(L"GET", "/identity/v1/invites?game=forzamp", 0, 10000u, iv_else_body, sizeof(iv_else_body), &r);
    FiJson it;
    const char *v = 0, *e = 0;
    char own[20], server[256];
    fi_on_game(own, sizeof(own));
    fi_on_server_url(server, sizeof(server));
    if (status == 200 && jr_array(iv_else_body, r.size, "invites", &it)) {
        while (jr_next(&it, &v, &e)) {
            static char hex[2048]; /* the elsewhere thread only */
            char from[FI_ON_TAG_MAX], at[24], game[16], their[256], unique[FI_ON_ID_MAX], key[24 + 1 + FI_ON_ID_MAX];
            size_t m = (size_t)(e - v);
            if (*v != '{' || !jr_text(v, m, "from", from, sizeof(from)) || !fi_on_tag_ok(from)) continue;
            if (!jr_digits(v, m, "at", at, sizeof(at)) && !jr_text(v, m, "at", at, sizeof(at))) at[0] = 0;
            game[0] = their[0] = 0;
            if (!jr_text(v, m, "id", unique, sizeof(unique))) unique[0] = 0; /* the notice's own id, when it has one */
            size_t d = 0;
            if (jr_text(v, m, "data", hex, sizeof(hex))) {
                size_t h = text_length(hex);
                for (size_t i = 0; i + 1 < h && d + 1 < sizeof(iv_else_data); i += 2) {
                    int hi = iv_hex(hex[i]), lo = iv_hex(hex[i + 1]);
                    if (hi < 0 || lo < 0) {
                        d = 0;
                        break;
                    }
                    iv_else_data[d++] = (char)(hi * 16 + lo);
                }
                iv_else_data[d] = 0;
                if (d) {
                    jr_text(iv_else_data, d, "game", game, sizeof(game));
                    jr_text(iv_else_data, d, "server", their, sizeof(their));
                    if (!unique[0]) jr_text(iv_else_data, d, "inviteId", unique, sizeof(unique));
                    for (size_t n = text_length(their); n && their[n - 1] == '/'; --n) their[n - 1] = 0;
                }
            }
            int here = their[0] && text_equal_ignore_case(their, server);
            /* told once per notice: its time and its id (or its invite's), so that a later invitation from the same friend is
               told too */
            FiJw k;
            jw_init(&k, key, sizeof(key));
            jw_s(&k, at);
            jw_s(&k, ":");
            jw_s(&k, unique);
            if (k.over) key[0] = 0;
            if (!key[1] && d) {
                /* no time and no id: the notice's data itself */
                unsigned h = 2166136261u;
                for (size_t i = 0; i < d; ++i) h = (h ^ (unsigned char)iv_else_data[i]) * 16777619u;
                jw_init(&k, key, sizeof(key));
                jw_s(&k, ":d");
                jw_u64(&k, h);
            }
            if (!(here && fi_on_same(game, own))) iv_tell(from, key, !here, game);
            fi_udp_zero(iv_else_data, sizeof(iv_else_data));
        }
    }
    fi_udp_zero(iv_else_body, sizeof(iv_else_body));
}

static DWORD WINAPI iv_elsewhere_thread(void *unused) {
    (void)unused;
    while (!fi_on_stopped()) {
        if (fi_on_seated()) {
            iv_other_games();
            iv_identity();
        }
        fi_on_nap(IV_ELSEWHERE_MS);
    }
    return 0;
}

void fi_on_invites_want_inbox(void) {
    static volatile LONG inbox_up, elsewhere_up; /* each thread once; one that could not start is tried again next time */
    if (InterlockedExchange(&iv_inbox_started, 1)) return;
    if (!InterlockedCompareExchange(&inbox_up, 1, 0)) {
        HANDLE a = CreateThread(0, 0, iv_inbox_thread, 0, 0, 0);
        if (a) CloseHandle(a);
        else InterlockedExchange(&inbox_up, 0);
    }
    if (!InterlockedCompareExchange(&elsewhere_up, 1, 0)) {
        HANDLE b = CreateThread(0, 0, iv_elsewhere_thread, 0, 0, 0);
        if (b) CloseHandle(b);
        else InterlockedExchange(&elsewhere_up, 0);
    }
    if (!inbox_up || !elsewhere_up) InterlockedExchange(&iv_inbox_started, 0);
}

unsigned fi_on_incoming_get(FiOnInvite *out, unsigned cap) {
    unsigned long long now = GetTickCount64();
    AcquireSRWLockShared(&iv_lock);
    unsigned n = 0;
    for (unsigned i = 0; i < iv_incoming_count && n < cap; ++i) {
        if (iv_incoming[i].expires_at > now) memory_copy(&out[n++], &iv_incoming[i], sizeof(FiOnInvite));
    }
    ReleaseSRWLockShared(&iv_lock);
    return n;
}

/* ------------------------------------------------------------------------------------------------ the overlay's actions */
/* An invite action's own buffers (fi_on_work_new): no lock is held across its calls to the server, so an accept or a decline
   never waits behind an invite being sent. */
typedef struct {
    char body[16384], token[FI_ON_BEARER_MAX], request[2048], path[128], data[640];
    FiOnLobby lobby;
} IvWork;

static void iv_sending_set(const char *name, int on) {
    AcquireSRWLockExclusive(&iv_lock);
    if (on && iv_sending_count < IV_SENDING_MAX) {
        fi_on_copy(iv_sending[iv_sending_count++], FI_ON_TAG_MAX, name);
    } else if (!on) {
        for (unsigned i = 0; i < iv_sending_count; ++i) {
            if (!fi_on_same_tag(iv_sending[i], name)) continue;
            memory_copy(iv_sending[i], iv_sending[iv_sending_count - 1], FI_ON_TAG_MAX);
            --iv_sending_count;
            break;
        }
    }
    ReleaseSRWLockExclusive(&iv_lock);
    fi_on_bump();
}
static void iv_sent_set(const char *name, int on) {
    AcquireSRWLockExclusive(&iv_lock);
    int there = 0;
    for (unsigned i = 0; i < iv_sent_count; ++i) {
        if (!fi_on_same_tag(iv_sent[i], name)) continue;
        there = 1;
        if (!on) {
            memory_copy(iv_sent[i], iv_sent[iv_sent_count - 1], FI_ON_TAG_MAX);
            --iv_sent_count;
        }
        break;
    }
    if (on && !there && iv_sent_count < IV_SENDING_MAX) fi_on_copy(iv_sent[iv_sent_count++], FI_ON_TAG_MAX, name);
    ReleaseSRWLockExclusive(&iv_lock);
}

/* The Identity Provider's carry of an invite to a friend who is not on this server (LOBBY_API.md 8.5): 1 when it took it. */
static int iv_carry(IvWork *w, const char *name, const char *invite_id) {
    static const char hex[] = "0123456789abcdef";
    char server[256], game[20];
    fi_on_lobby_get(&w->lobby);
    fi_on_server_url(server, sizeof(server));
    fi_on_game(game, sizeof(game));
    FiJw d;
    jw_init(&d, w->data, sizeof(w->data));
    jw_s(&d, "{");
    jw_kstr(&d, "server", server, 1);
    jw_kstr(&d, "game", game, 0);
    jw_kstr(&d, "inviteId", invite_id, 0);
    jw_kstr(&d, "lobbyKind", w->lobby.kind[0] ? w->lobby.kind : "open", 0);
    jw_kstr(&d, "activity", w->lobby.activity, 0);
    jw_s(&d, "}");
    fi_udp_zero(&w->lobby, sizeof(w->lobby));
    if (d.over) return 0;
    FiJw o;
    jw_init(&o, w->request, sizeof(w->request));
    jw_s(&o, "{\"to\":[");
    jw_str(&o, name);
    jw_s(&o, "],\"game\":\"forzamp\",\"data\":\"");
    for (size_t i = 0; i < d.n; ++i) {
        char two[2] = {hex[(unsigned char)w->data[i] >> 4], hex[(unsigned char)w->data[i] & 15]};
        jw_n(&o, two, 2);
    }
    jw_s(&o, "\"}");
    fi_udp_zero(w->data, sizeof(w->data));
    if (o.over) return 0;
    FiOnlineReply r;
    unsigned status = fi_on_idp_call(L"POST", "/identity/v1/invites", w->request, 10000u, w->body, sizeof(w->body), &r);
    fi_udp_zero(w->request, sizeof(w->request));
    fi_udp_zero(w->body, sizeof(w->body));
    return status >= 200 && status < 300;
}

/* POST /seat/v1/invites/{id}/<verb> with the action's token: the answer (any status) in w->body, its size and Retry-After in
   `r`. */
static unsigned iv_invite_call(IvWork *w, const char *id, const char *verb, FiOnlineReply *r) {
    FiJw p;
    fi_udp_zero(r, sizeof(*r));
    jw_init(&p, w->path, sizeof(w->path));
    jw_s(&p, "/seat/v1/invites/");
    jw_s(&p, id);
    jw_s(&p, "/");
    jw_s(&p, verb);
    if (p.over) return 0;
    unsigned status = fi_on_server_call(L"POST", w->path, w->token, 0, 0, 15000u, w->body, sizeof(w->body), r);
    if (r->size >= sizeof(w->body)) r->size = sizeof(w->body) - 1;
    w->body[r->size] = 0;
    return status;
}

/* The checks that need no server (InviteRules: a lobby of a kind the game invites into, in a private one only its leader; a
   friend; not being sent already): 200, or the refusal and its words. */
unsigned fi_on_invite_check(const char *name, const char **message) {
    *message = 0;
    if (!fi_on_tag_ok(name)) return 400;
    static SRWLOCK check_lock = SRWLOCK_INIT;
    static FiOnLobby lobby; /* under check_lock: it holds the PIN, zeroed after */
    AcquireSRWLockExclusive(&check_lock);
    fi_on_lobby_get(&lobby);
    const FiGameProfile *row = fi_game_profile();
    unsigned kind = fi_on_same(lobby.kind, "private") ? FI_LOBBY_PRIVATE : FI_LOBBY_OPEN;
    int in_lobby = lobby.in_lobby;
    char me[FI_ON_TAG_MAX];
    fi_on_name(me, sizeof(me));
    int leader = lobby.leader[0] && fi_on_same_tag(lobby.leader, me);
    fi_udp_zero(&lobby, sizeof(lobby));
    ReleaseSRWLockExclusive(&check_lock);
    if (!in_lobby || !(row->invite_lobbies & kind)) {
        *message = fi_on_text(T_WHY_NO_LOBBY);
        return 409;
    }
    if (kind == FI_LOBBY_PRIVATE && !leader) {
        *message = fi_on_text(T_WHY_NOT_LEADER);
        return 409;
    }
    int known = 0, busy = 0;
    AcquireSRWLockShared(&iv_lock);
    for (unsigned i = 0; i < iv_friend_count; ++i) known |= fi_on_same_tag(iv_friends[i].tag, name);
    for (unsigned i = 0; i < iv_sending_count; ++i) busy |= fi_on_same_tag(iv_sending[i], name);
    ReleaseSRWLockShared(&iv_lock);
    if (!known) {
        *message = fi_on_text(T_INVITE_NOT_FRIEND);
        return 404;
    }
    if (busy) {
        *message = fi_on_text(T_PILL_SENDING);
        return 409;
    }
    return 200;
}

unsigned fi_on_invite_send(const char *name, const char **message) {
    unsigned answer = fi_on_invite_check(name, message);
    if (answer != 200) return answer;
    IvWork *w = (IvWork *)fi_on_work_new(sizeof(IvWork));
    if (!w) {
        *message = fi_on_text(T_INVITE_FAILED);
        return 409;
    }
    iv_sending_set(name, 1);
    if (!fi_on_presence(w->token, sizeof(w->token))) {
        *message = fi_on_text(T_NOT_SEATED);
        answer = 409;
    } else {
        FiJw o;
        jw_init(&o, w->request, sizeof(w->request));
        jw_s(&o, "{");
        jw_kstr(&o, "name", name, 1);
        jw_s(&o, "}");
        FiOnlineReply r;
        unsigned status = fi_on_server_call(L"POST", "/seat/v1/invites", w->token, 0, w->request, 15000u, w->body, sizeof(w->body), &r);
        fi_udp_zero(w->request, sizeof(w->request));
        const char *v = 0, *e = 0;
        char id[FI_ON_ID_MAX];
        if ((status == 200 || status == 201) && json_member(w->body, r.size, "invite", &v, &e) && v < e && *v == '{' &&
            jr_text(v, (size_t)(e - v), "inviteId", id, sizeof(id)) && fi_on_id_ok(id)) {
            int away = jr_true(v, (size_t)(e - v), "away");
            fi_udp_zero(w->body, sizeof(w->body));
            if (away && !iv_carry(w, name, id)) {
                /* the friend would never hear of it: taken back */
                FiOnlineReply back;
                (void)iv_invite_call(w, id, "decline", &back);
                fi_udp_zero(w->body, sizeof(w->body));
                fi_on_log("an invite to a friend away from this server could not be carried: taken back (", name, ").");
                *message = fi_on_text(T_INVITE_FAILED);
                answer = 409;
            } else {
                iv_sent_set(name, 1);
                fi_on_log("invite sent to ", name, away ? " (through the Identity Provider)." : ".");
                fi_on_notice("success", fi_on_text(T_INVITE_SENT), name);
            }
        } else {
            OnFailure f;
            fi_on_fail(status, w->body, r.size, r.retry_after, &f);
            if (f.kind == ON_SIGNED_OUT) fi_on_presence_lost(w->token);
            *message = fi_on_code_is(&f, "NOT_FRIEND")      ? fi_on_text(T_INVITE_NOT_FRIEND)
                       : fi_on_code_is(&f, "NO_LOBBY")      ? fi_on_text(T_WHY_NO_LOBBY)
                       : fi_on_code_is(&f, "NOT_LEADER")    ? fi_on_text(T_WHY_NOT_LEADER)
                       : fi_on_code_is(&f, "IN_LOBBY")      ? fi_on_text(T_PILL_IN_LOBBY)
                       : fi_on_code_is(&f, "BARRED")        ? fi_on_text(T_INVITE_BARRED)
                       : fi_on_code_is(&f, "LOBBY_FULL")    ? fi_on_text(T_INVITE_FULL)
                       : fi_on_code_is(&f, "PENDING_LIMIT") ? fi_on_text(T_INVITE_PENDING_LIMIT)
                       : f.kind == ON_LIMITED               ? fi_on_text(T_TOO_MANY)
                                                            : fi_on_text(T_INVITE_FAILED);
            answer = fi_on_code_is(&f, "NOT_FRIEND") ? 404 : 409;
            fi_on_log("the invite was refused: ", f.code[0] ? f.code : "no answer", ".");
        }
    }
    fi_on_work_free(w, sizeof(IvWork));
    iv_sending_set(name, 0);
    return answer;
}

static void iv_forget(const char *id, int dismissed) {
    AcquireSRWLockExclusive(&iv_lock);
    for (unsigned i = 0; i < iv_incoming_count; ++i) {
        if (!fi_on_same(iv_incoming[i].id, id)) continue;
        for (unsigned k = i; k + 1 < iv_incoming_count; ++k) memory_copy(&iv_incoming[k], &iv_incoming[k + 1], sizeof(FiOnInvite));
        --iv_incoming_count;
        fi_udp_zero(&iv_incoming[iv_incoming_count], sizeof(FiOnInvite));
        break;
    }
    if (dismissed) {
        iv_dismissed[iv_dismissed_at] = iv_hash(id, "");
        iv_dismissed_at = (iv_dismissed_at + 1u) % IV_SEEN_MAX;
    }
    ReleaseSRWLockExclusive(&iv_lock);
    fi_on_bump();
}

static int iv_listed(const char *id) {
    AcquireSRWLockShared(&iv_lock);
    int there = 0;
    for (unsigned i = 0; i < iv_incoming_count; ++i) there |= fi_on_same(iv_incoming[i].id, id);
    ReleaseSRWLockShared(&iv_lock);
    return there;
}

/* A refusal that settles the invite for good (it is gone, closed, or never to be taken): it is forgotten. Anything else (no
   answer, 5xx, 429, a re-sign-in, a full lobby) leaves it on screen to try again. */
static int iv_settled(unsigned status, const OnFailure *f) {
    return status == 403 || status == 404 || status == 410 || fi_on_code_is(f, "INVITE_EXPIRED") ||
           fi_on_code_is(f, "INVITE_NOT_FOUND") || fi_on_code_is(f, "LOBBY_NOT_FOUND") || fi_on_code_is(f, "BARRED") ||
           fi_on_code_is(f, "GAME_MISMATCH");
}

unsigned fi_on_invite_accept(const char *id, const char **message) {
    *message = 0;
    if (!fi_on_id_ok(id)) return 400;
    if (!iv_listed(id)) return 404;
    IvWork *w = (IvWork *)fi_on_work_new(sizeof(IvWork));
    if (!w) {
        *message = fi_on_text(T_INVITE_JOIN_FAILED);
        return 409;
    }
    unsigned answer = 200;
    int forget = 0;
    if (!fi_on_presence(w->token, sizeof(w->token))) {
        *message = fi_on_text(T_NOT_SEATED);
        answer = 409;
    } else {
        FiOnlineReply r;
        unsigned status = iv_invite_call(w, id, "accept", &r);
        const char *v = 0, *e = 0;
        if (status == 200 && json_member(w->body, r.size, "seat", &v, &e) && v < e && *v == '{' && fi_on_take_seat(v, (size_t)(e - v))) {
            fi_on_log("invite accepted: the game is asked to move into the lobby.", "", "");
            fi_on_intent_move("invite", v, (size_t)(e - v));
            forget = 1;
        } else {
            OnFailure f;
            fi_on_fail(status, w->body, r.size, r.retry_after, &f);
            if (f.kind == ON_SIGNED_OUT) fi_on_presence_lost(w->token);
            *message = fi_on_code_is(&f, "INVITE_EXPIRED")       ? fi_on_text(T_INVITE_EXPIRED)
                       : fi_on_code_is(&f, "INVITE_NOT_FOUND")   ? fi_on_text(T_INVITE_EXPIRED)
                       : fi_on_code_is(&f, "LOBBY_NOT_FOUND")    ? fi_on_text(T_INVITE_CLOSED)
                       : fi_on_code_is(&f, "LOBBY_FULL")         ? fi_on_text(T_INVITE_LOBBY_FULL)
                       : fi_on_code_is(&f, "BARRED")             ? fi_on_text(T_PIN_BARRED)
                       : fi_on_code_is(&f, "GAME_MISMATCH")      ? fi_on_text(T_PIN_GAME)
                       : fi_on_code_is(&f, "SESSION_REQUIRED")   ? fi_on_text(T_NOT_SEATED)
                       : f.kind == ON_LIMITED                    ? fi_on_text(T_TOO_MANY)
                                                                 : fi_on_text(T_INVITE_JOIN_FAILED);
            answer = 409;
            forget = status == 200 || iv_settled(status, &f); /* 200 without a seat: the server took it */
            fi_on_log("the invite's accept was refused: ", f.code[0] ? f.code : status ? "no seat in the answer" : "no answer", ".");
        }
    }
    fi_on_work_free(w, sizeof(IvWork));
    if (forget) iv_forget(id, 1);
    return answer;
}

unsigned fi_on_invite_decline(const char *id, const char **message) {
    *message = 0;
    if (!fi_on_id_ok(id)) return 400;
    if (!iv_listed(id)) return 404;
    IvWork *w = (IvWork *)fi_on_work_new(sizeof(IvWork));
    if (!w) {
        *message = fi_on_text(T_DECLINE_FAILED);
        return 409;
    }
    unsigned answer = 200;
    if (!fi_on_presence(w->token, sizeof(w->token))) {
        *message = fi_on_text(T_NOT_SEATED);
        answer = 409;
    } else {
        FiOnlineReply r;
        unsigned status = iv_invite_call(w, id, "decline", &r);
        OnFailure f;
        fi_on_fail(status, w->body, r.size, r.retry_after, &f);
        if (status >= 200 && status < 300) {
            fi_on_log("invite declined.", "", "");
        } else if (iv_settled(status, &f)) {
            fi_on_log("invite declined (gone on the server already).", "", "");
        } else {
            if (f.kind == ON_SIGNED_OUT) fi_on_presence_lost(w->token);
            *message = f.kind == ON_LIMITED ? fi_on_text(T_TOO_MANY) : fi_on_text(T_DECLINE_FAILED);
            answer = 409;
            fi_on_log("the invite's decline was refused: ", f.code[0] ? f.code : "no answer", ".");
        }
    }
    fi_on_work_free(w, sizeof(IvWork));
    if (answer == 200) iv_forget(id, 1);
    return answer;
}

void fi_on_invite_dismiss(const char *id) {
    iv_forget(id, 1);
}
