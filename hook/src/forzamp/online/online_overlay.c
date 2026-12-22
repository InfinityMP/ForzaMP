/* ForzaMP hook, GPL-3.0-or-later (see LICENSE).

   The overlay's routes for an Infinity Launcher start (docs/contracts/MOD_OVERLAY.md 3, LAUNCHER_API.md "In-game overlay"):
   the overlay DLL asks them in-process (its host's lapi_send, lapi.c), the same JSON the ForzaMP launcher answers.
     GET  /local/v1/overlay/view[?wait=S&seq=N]   the page: Game and Lobby, the Invite column's friends
     POST /local/v1/overlay/action                show (at once); joinPin, leaveLobby, invite (202: on a worker)
     GET  /local/v1/toasts[?wait=S&seq=N]         the invite toasts (hold Y to accept, X to decline) and the hook's notices
     POST /local/v1/toasts/{id}/action            accept, decline, dismiss
   What the view omits is not drawn: no Friends pane, no lobby to make or list, no quit. The colours are the overlay's own
   defaults (a light page, dark toasts); the words are online_texts.c's. A poll waits at most 25 s. Every answer is built from
   copies taken under the other modules' locks, in this module's scratch under ov_build_lock; no lock is held across a call
   to the server. */
#include "online_internal.h"
#include "../forzamp.h"

#define OV_SCRATCH_MAX 131072u
#define OV_WAIT_MAX_S 25u
#define OV_NOTICES_MAX 6u
#define OV_BUSY_MAX 8u
#define OV_INVITES_SHOWN 3u

static SRWLOCK ov_lock = SRWLOCK_INIT; /* the state below */
static volatile LONG ov_gen;
static char ov_pane[16];
static char ov_busy[OV_BUSY_MAX][32];
static unsigned ov_busy_count;
static unsigned long long ov_view_seq, ov_toasts_seq, ov_notice_next = 1;
static unsigned ov_view_hash, ov_toasts_hash;
static volatile LONG ov_view_asked, ov_toasts_asked;
static struct {
    char id[12], kind[8], title[384], body[96];
    unsigned long long expires_at, stay_ms;
} ov_notices[OV_NOTICES_MAX];
static unsigned ov_notice_count;

/* ------------------------------------------------------------------------------------------------ state */
void fi_on_bump(void) {
    InterlockedIncrement(&ov_gen);
}

int fi_on_page_open(void) {
    AcquireSRWLockShared(&ov_lock);
    int open = ov_pane[0] != 0;
    ReleaseSRWLockShared(&ov_lock);
    return open;
}

static void ov_notice_add(const char *kind, const char *text, const char *name, const char *body, unsigned long long n,
                          unsigned long long total, unsigned stay_ms) {
    FiJw t;
    char title[384];
    jw_init(&t, title, sizeof(title));
    jw_text(&t, text, name, n, total);
    if (t.over) return;
    unsigned long long now = GetTickCount64(), stay = stay_ms ? stay_ms : fi_on_same(kind, "error") ? 8000u : 6000u;
    AcquireSRWLockExclusive(&ov_lock);
    if (ov_notice_count == OV_NOTICES_MAX) { /* the oldest goes */
        for (unsigned i = 0; i + 1 < OV_NOTICES_MAX; ++i) memory_copy(&ov_notices[i], &ov_notices[i + 1], sizeof(ov_notices[0]));
        --ov_notice_count;
    }
    unsigned k = ov_notice_count++;
    FiJw id;
    jw_init(&id, ov_notices[k].id, sizeof(ov_notices[k].id));
    jw_s(&id, "n");
    jw_u64(&id, ov_notice_next++);
    fi_on_copy(ov_notices[k].kind, sizeof(ov_notices[k].kind), kind);
    fi_on_copy(ov_notices[k].title, sizeof(ov_notices[k].title), title);
    fi_on_copy(ov_notices[k].body, sizeof(ov_notices[k].body), body ? body : "");
    ov_notices[k].stay_ms = stay;
    ov_notices[k].expires_at = now + stay;
    ReleaseSRWLockExclusive(&ov_lock);
    fi_on_bump();
}
void fi_on_notice_body(const char *kind, const char *text, const char *name, const char *body) {
    ov_notice_add(kind, text, name, body, 0, 0, 0);
}
void fi_on_notice_count(const char *kind, const char *text, unsigned long long n, unsigned long long total, unsigned stay_ms) {
    ov_notice_add(kind, text, 0, 0, n, total, stay_ms);
}
void fi_on_notice(const char *kind, const char *text, const char *name) {
    fi_on_notice_body(kind, text, name, 0);
}

/* `action` into the busy list, unless it (or `other`, an action it must not overlap) is there: 1 when taken. */
static int ov_busy_take2(const char *action, const char *other) {
    int taken = 0;
    AcquireSRWLockExclusive(&ov_lock);
    int there = 0;
    for (unsigned i = 0; i < ov_busy_count; ++i) there |= fi_on_same(ov_busy[i], action) || (other && fi_on_same(ov_busy[i], other));
    if (!there && ov_busy_count < OV_BUSY_MAX) {
        fi_on_copy(ov_busy[ov_busy_count++], sizeof(ov_busy[0]), action);
        taken = 1;
    }
    ReleaseSRWLockExclusive(&ov_lock);
    if (taken) fi_on_bump();
    return taken;
}
static int ov_busy_take(const char *action) {
    return ov_busy_take2(action, 0);
}
static void ov_busy_drop(const char *action) {
    AcquireSRWLockExclusive(&ov_lock);
    for (unsigned i = 0; i < ov_busy_count; ++i) {
        if (!fi_on_same(ov_busy[i], action)) continue;
        memory_copy(ov_busy[i], ov_busy[ov_busy_count - 1], sizeof(ov_busy[0]));
        --ov_busy_count;
        break;
    }
    ReleaseSRWLockExclusive(&ov_lock);
    fi_on_bump();
}

/* ------------------------------------------------------------------------------------------------ the avatar (AvatarArt) */
static const unsigned ov_discs[10] = {0xFF2F6BFFu, 0xFF7A4DFFu, 0xFFE2498Au, 0xFFF0443Au, 0xFFF08A1Au,
                                      0xFF12A86Bu, 0xFF0E9DB8u, 0xFF5B5BD6u, 0xFFC0399Fu, 0xFF4E8F2Du};

static char ov_upper(char c) {
    return c >= 'a' && c <= 'z' ? (char)(c - 32) : c;
}
static int ov_split(char c) {
    return c == ' ' || c == '_' || c == '-' || c == '.';
}
/* `,"initials":"..","disc":"#AARRGGBB"` of a gamertag (ASCII: the hash over its characters is the launcher's). */
static void ov_avatar(FiJw *o, const char *name) {
    static const char hex[] = "0123456789ABCDEF";
    unsigned h = 2166136261u;
    for (const char *p = name; *p; ++p) h = (h ^ (unsigned char)*p) * 16777619u;
    unsigned disc = ov_discs[h % 10u];
    char initials[3] = {0, 0, 0};
    const char *first = 0, *last = 0;
    unsigned parts = 0;
    for (const char *p = name; *p; ++p) {
        if (ov_split(*p) || (p != name && !ov_split(p[-1]))) continue;
        if (!first) first = p;
        last = p;
        ++parts;
    }
    if (!parts) {
        initials[0] = '?';
    } else if (parts == 1) {
        initials[0] = ov_upper(*first);
        for (const char *p = first + 1; *p && !ov_split(*p); ++p) {
            if ((*p >= 'A' && *p <= 'Z') || (*p >= '0' && *p <= '9')) {
                initials[1] = *p;
                break;
            }
        }
    } else {
        initials[0] = ov_upper(*first);
        initials[1] = ov_upper(*last);
    }
    char colour[10] = {'#'};
    for (unsigned i = 0; i < 8; ++i) colour[1 + i] = hex[(disc >> (28 - 4 * i)) & 15u];
    colour[9] = 0;
    jw_kstr(o, "initials", initials, 0);
    jw_kstr(o, "disc", colour, 0);
}

/* ------------------------------------------------------------------------------------------------ the view */
static SRWLOCK ov_build_lock = SRWLOCK_INIT; /* the scratch below */
static char ov_scratch[OV_SCRATCH_MAX];
static FiOnLobby ov_lobby;
static FiOnFriend ov_friends[FI_ON_FRIENDS_MAX];
static FiOnInvite ov_invites[FI_ON_INCOMING_MAX];

static unsigned ov_hash(const char *p, size_t n) {
    unsigned h = 2166136261u;
    for (size_t i = 0; i < n; ++i) h = (h ^ (unsigned char)p[i]) * 16777619u;
    return h;
}

static void ov_confirm(FiJw *o, const char *key, FiOnText label, FiOnText title, FiOnText body, FiOnText yes) {
    jw_key(o, key, 0);
    jw_s(o, "{");
    jw_ktext(o, "label", fi_on_text(label), 0, 1);
    jw_ktext(o, "title", fi_on_text(title), 0, 0);
    jw_ktext(o, "body", fi_on_text(body), 0, 0);
    jw_ktext(o, "yes", fi_on_text(yes), 0, 0);
    jw_ktext(o, "no", fi_on_text(T_CANCEL), 0, 0);
}

/* Who may invite now, and why not (InviteRules.CanInvite): 1 when the player may. */
static int ov_can_invite(const FiOnLobby *l, const char *me, const FiGameProfile *row, FiOnText *why) {
    unsigned kind = fi_on_same(l->kind, "private") ? FI_LOBBY_PRIVATE : FI_LOBBY_OPEN;
    if (!l->in_lobby || !(row->invite_lobbies & kind)) {
        *why = T_WHY_NO_LOBBY;
        return 0;
    }
    if (kind == FI_LOBBY_PRIVATE && !(l->leader[0] && fi_on_same_tag(l->leader, me))) {
        *why = T_WHY_NOT_LEADER;
        return 0;
    }
    *why = T_NONE;
    return 1;
}

/* The view after its seq (`"text":...}`), into ov_scratch; its length, 0 when it did not fit. Under ov_build_lock. */
static size_t ov_view_build(void) {
    const FiGameProfile *row = fi_game_profile();
    char me[FI_ON_TAG_MAX], host[256];
    int seated = fi_on_seated(), loaded = 0;
    fi_on_name(me, sizeof(me));
    fi_on_server_host(host, sizeof(host));
    fi_on_lobby_get(&ov_lobby);
    unsigned friends = fi_on_friends_get(ov_friends, FI_ON_FRIENDS_MAX, &loaded);
    const FiOnLobby *l = &ov_lobby;
    if (!seated) l = 0;
    FiOnText why = T_NONE;
    int can_invite = l && ov_can_invite(l, me, row, &why);
    if (!l) why = T_WHY_NO_LOBBY;
    int private_lobby = l && l->in_lobby && fi_on_same(l->kind, "private");
    int leader = l && l->in_lobby && l->leader[0] && fi_on_same_tag(l->leader, me);

    FiJw o;
    jw_init(&o, ov_scratch, sizeof(ov_scratch));
    jw_s(&o, "\"text\":{");
    jw_ktext(&o, "title", fi_on_text(T_TITLE), 0, 1);
    jw_ktext(&o, "typeHint", fi_on_text(T_TYPE_HINT), 0, 0);
    jw_ktext(&o, "ok", fi_on_text(T_OK), 0, 0);
    jw_ktext(&o, "back", fi_on_text(T_BACK), 0, 0);
    jw_ktext(&o, "backToGame", fi_on_text(T_BACK_TO_GAME), 0, 0);
    jw_ktext(&o, "invite", fi_on_text(T_INVITE), 0, 0);
    jw_ktext(&o, "cancel", fi_on_text(T_CANCEL), 0, 0);
    jw_ktext(&o, "select", fi_on_text(T_SELECT), 0, 0);
    jw_s(&o, "},\"entries\":[{");
    jw_kstr(&o, "key", "game", 1);
    jw_ktext(&o, "title", fi_on_text(T_GAME), 0, 0);
    jw_s(&o, ",\"icon\":\"gamepad\"},{");
    jw_kstr(&o, "key", "lobby", 1);
    jw_ktext(&o, "title", fi_on_text(T_LOBBY), 0, 0);
    jw_s(&o, ",\"icon\":\"friends\"}],\"busy\":[");
    AcquireSRWLockShared(&ov_lock);
    for (unsigned i = 0; i < ov_busy_count; ++i) {
        if (i) jw_s(&o, ",");
        jw_str(&o, ov_busy[i]);
    }
    ReleaseSRWLockShared(&ov_lock);
    /* the Game pane: the game's name and where it plays (no quit: the game's own menu quits) */
    jw_s(&o, "],\"game\":{");
    jw_kstr(&o, "name", row->display_name ? row->display_name : "", 1);
    jw_key(&o, "status", 0);
    jw_s(&o, "\"");
    jw_text(&o, fi_on_text(seated ? T_PLAYING_ON : T_PLAYING_OFFLINE), host, 0, 0);
    jw_s(&o, "\"");
    jw_ktext(&o, "backToGame", fi_on_text(T_BACK_TO_GAME), 0, 0);
    /* the Lobby pane */
    jw_s(&o, "},\"lobby\":{");
    jw_key(&o, "seated", 1);
    jw_s(&o, seated ? "true" : "false");
    jw_key(&o, "inLobby", 0);
    jw_s(&o, l && l->in_lobby ? "true" : "false");
    jw_kstr(&o, "kind", l && l->in_lobby ? l->kind : "", 0);
    jw_key(&o, "leader", 0);
    jw_s(&o, leader ? "true" : "false");
    jw_ktext(&o, "you", fi_on_text(T_YOU), 0, 0);
    if (l && l->in_lobby) {
        jw_key(&o, "title", 0);
        if (l->name[0]) {
            jw_str(&o, l->name);
        } else {
            jw_s(&o, "\"");
            jw_text(&o, fi_on_text(private_lobby ? T_PRIVATE : T_OPEN), 0, 0, 0);
            jw_s(&o, "\"");
        }
        jw_key(&o, "subtitle", 0);
        jw_s(&o, "\"");
        const char *activity = fi_on_activity_text(l->activity);
        if (activity[0]) {
            jw_text(&o, activity, 0, 0, 0);
            jw_s(&o, " \\u00b7 ");
        }
        jw_text(&o, fi_on_text(l->capacity ? T_COUNT : T_COUNT_OPEN), 0, l->count, l->capacity);
        jw_s(&o, "\"");
        jw_kstr(&o, "note", "", 0);
    } else {
        jw_kstr(&o, "title", "", 0);
        jw_kstr(&o, "subtitle", "", 0);
        jw_ktext(&o, "note", fi_on_text(seated ? T_NOT_IN : T_LOAD_GAME), 0, 0);
    }
    if (l && l->in_lobby && (row->invite_lobbies & (private_lobby ? FI_LOBBY_PRIVATE : FI_LOBBY_OPEN))) {
        jw_s(&o, ",\"invite\":{");
        jw_ktext(&o, "label", fi_on_text(T_INVITE_FRIENDS), 0, 1);
        jw_key(&o, "enabled", 0);
        jw_s(&o, can_invite ? "true" : "false");
        jw_ktext(&o, "why", can_invite ? "" : fi_on_text(why), 0, 0);
        jw_s(&o, "}");
    }
    if (private_lobby && l->pin[0]) {
        char shown[8] = {l->pin[0], l->pin[1], l->pin[2], ' ', l->pin[3], l->pin[4], l->pin[5], 0};
        jw_s(&o, ",\"pin\":{");
        jw_ktext(&o, "label", fi_on_text(T_PIN), 0, 1);
        jw_kstr(&o, "text", shown, 0);
        jw_ktext(&o, "caption", fi_on_text(T_PIN_CAPTION), 0, 0);
        jw_s(&o, "}");
        fi_udp_zero(shown, sizeof(shown));
    }
    if (seated && (row->invite_lobbies & FI_LOBBY_PRIVATE) && !private_lobby) { /* InviteRules.PinShown */
        ov_confirm(&o, "joinPin", T_JOIN_PIN, T_JOIN_PIN_TITLE, T_JOIN_PIN_BODY, T_JOIN_PIN_YES);
        jw_ktext(&o, "erase", fi_on_text(T_ERASE), 0, 0);
        jw_s(&o, "}");
    }
    jw_s(&o, ",\"players\":[");
    for (unsigned i = 0; l && l->in_lobby && i < l->count; ++i) {
        jw_s(&o, i ? ",{" : "{");
        jw_kstr(&o, "name", l->players[i].tag, 1);
        ov_avatar(&o, l->players[i].tag);
        jw_key(&o, "you", 0);
        jw_s(&o, l->players[i].you ? "true" : "false");
        jw_key(&o, "xuid", 0);
        if (l->players[i].xuid[0]) {
            jw_str(&o, l->players[i].xuid);
        } else {
            jw_s(&o, "null");
        }
        jw_s(&o, "}");
    }
    jw_s(&o, "]");
    if (l && l->in_lobby) {
        ov_confirm(&o, "leave", T_LEAVE, T_LEAVE_TITLE,
                   leader && private_lobby ? T_LEAVE_BODY_LEADER : private_lobby ? T_LEAVE_BODY_PRIVATE : T_LEAVE_BODY, T_LEAVE_YES);
        jw_s(&o, "}");
    }
    /* the Invite column (the page has no Friends pane): the friends, each with its pill */
    jw_s(&o, "},\"friends\":{\"signedIn\":");
    jw_s(&o, seated ? "true" : "false");
    jw_key(&o, "loading", 0);
    jw_s(&o, seated && !loaded ? "true" : "false");
    jw_s(&o, ",\"invite\":{");
    jw_ktext(&o, "title", fi_on_text(T_INV_TITLE), 0, 1);
    jw_ktext(&o, "subtitle", fi_on_text(T_INV_SUBTITLE), 0, 0);
    jw_ktext(&o, "empty", fi_on_text(T_INV_EMPTY), 0, 0);
    jw_ktext(&o, "search", fi_on_text(T_INV_SEARCH), 0, 0);
    jw_ktext(&o, "noMatch", fi_on_text(T_INV_NO_MATCH), 0, 0);
    jw_s(&o, "},\"sections\":[{\"key\":\"friends\",\"title\":\"\",\"rows\":[");
    for (unsigned i = 0; seated && i < friends; ++i) {
        const FiOnFriend *f = &ov_friends[i];
        int here = 0;
        for (unsigned k = 0; l && l->in_lobby && k < l->count; ++k) here |= fi_on_same_tag(l->players[k].tag, f->tag);
        const char *state = !can_invite ? "noLobby" : here ? "inLobby" : f->sending ? "sending" : f->sent ? "invited" : "available";
        FiOnText pill = !can_invite ? T_PILL_NO_LOBBY : here ? T_PILL_IN_LOBBY : f->sending ? T_PILL_SENDING : f->sent ? T_PILL_INVITED : T_PILL_INVITE;
        jw_s(&o, i ? ",{" : "{");
        jw_kstr(&o, "kind", "friend", 1);
        jw_kstr(&o, "id", f->tag, 0);
        jw_kstr(&o, "name", f->tag, 0);
        ov_avatar(&o, f->tag);
        jw_kstr(&o, "presence", f->state == FI_ON_PLAYING ? "playing" : f->state == FI_ON_ONLINE ? "online" : "offline", 0);
        const FiGameProfile *theirs = f->state == FI_ON_PLAYING ? fi_on_profile_of(f->game) : 0;
        if (theirs && theirs->display_name) {
            jw_kstr(&o, "state", theirs->display_name, 0);
        } else {
            jw_ktext(&o, "state", f->state == FI_ON_OFFLINE ? "" : fi_on_text(T_ONLINE), 0, 0);
        }
        jw_s(&o, ",\"pill\":{");
        jw_ktext(&o, "text", fi_on_text(pill), 0, 1);
        jw_kstr(&o, "state", state, 0);
        jw_s(&o, "},\"showPill\":true,\"canInvite\":");
        jw_s(&o, can_invite && !here && !f->sending && !f->sent && f->state != FI_ON_OFFLINE ? "true" : "false");
        jw_key(&o, "xuid", 0);
        if (f->xuid[0]) {
            jw_str(&o, f->xuid);
        } else {
            jw_s(&o, "null");
        }
        jw_s(&o, "}");
    }
    jw_s(&o, "]}]}}");
    fi_udp_zero(&ov_lobby, sizeof(ov_lobby)); /* the PIN with it */
    return o.over ? 0 : o.n;
}

/* ------------------------------------------------------------------------------------------------ the toasts */
static void ov_toasts_build_into(FiJw *o, int times, unsigned long long now) {
    unsigned shown = 0;
    int page = fi_on_page_open();
    unsigned invites = page ? 0 : fi_on_incoming_get(ov_invites, FI_ON_INCOMING_MAX); /* hidden while the page is open */
    if (invites > OV_INVITES_SHOWN) invites = OV_INVITES_SHOWN;
    jw_s(o, "\"toasts\":[");
    for (unsigned i = 0; i < invites; ++i) {
        const FiOnInvite *x = &ov_invites[i];
        const char *activity = fi_on_activity_text(x->activity);
        if (!activity[0] && fi_on_same(x->lobby_kind, "private")) activity = fi_on_text(T_ACT_PRIVATE);
        jw_s(o, shown++ ? ",{" : "{");
        jw_kstr(o, "id", x->id, 1);
        jw_kstr(o, "kind", "invite", 0);
        jw_ktext(o, "title", fi_on_text(T_TOAST_TITLE), x->from, 0);
        jw_ktext(o, "body", activity, 0, 0);
        jw_s(o, ",\"icon\":null");
        if (times) {
            jw_key(o, "expiresInMs", 0);
            jw_u64(o, x->expires_at > now ? x->expires_at - now : 0);
            jw_key(o, "stayMs", 0);
            jw_u64(o, x->stay_ms);
        }
        jw_s(o, ",\"invite\":{");
        jw_kstr(o, "from", x->from, 1);
        ov_avatar(o, x->from);
        jw_ktext(o, "activity", activity, 0, 0);
        jw_s(o, i == 0 ? ",\"holdProgress\":0,\"takesY\":true,\"top\":true" : ",\"holdProgress\":0,\"takesY\":false,\"top\":false");
        jw_s(o, ",\"notice\":false,\"padGlyph\":false}}");
    }
    AcquireSRWLockExclusive(&ov_lock);
    unsigned kept = 0;
    for (unsigned i = 0; i < ov_notice_count; ++i) { /* the notices whose time is over go */
        if (ov_notices[i].expires_at > now && kept++ != i) memory_copy(&ov_notices[kept - 1], &ov_notices[i], sizeof(ov_notices[0]));
    }
    ov_notice_count = kept;
    for (unsigned i = 0; i < ov_notice_count; ++i) {
        const char *kind = ov_notices[i].kind;
        jw_s(o, shown++ ? ",{" : "{");
        jw_kstr(o, "id", ov_notices[i].id, 1);
        jw_kstr(o, "kind", kind, 0);
        jw_ktext(o, "title", ov_notices[i].title, 0, 0);
        jw_kstr(o, "body", ov_notices[i].body, 0);
        jw_kstr(o, "icon", fi_on_same(kind, "success") ? "check" : fi_on_same(kind, "warning") ? "warning" : fi_on_same(kind, "error") ? "error" : "info", 0);
        if (times) {
            jw_key(o, "expiresInMs", 0);
            jw_u64(o, ov_notices[i].expires_at - now);
            jw_key(o, "stayMs", 0);
            jw_u64(o, ov_notices[i].stay_ms);
        }
        jw_s(o, ",\"invite\":null}");
    }
    ReleaseSRWLockExclusive(&ov_lock);
    /* the top invite's hold: Y (F6) accepts, X (F7) declines; kept from the game until let go */
    jw_s(o, invites ? "],\"suppress\":[\"y\",\"f6\",\"x\",\"f7\"],\"text\":{" : "],\"suppress\":[],\"text\":{");
    jw_ktext(o, "hold", fi_on_text(T_HOLD), 0, 1);
    jw_ktext(o, "toAccept", fi_on_text(T_TO_ACCEPT), 0, 0);
    jw_ktext(o, "toDecline", fi_on_text(T_TO_DECLINE), 0, 0);
    jw_ktext(o, "next", fi_on_text(T_NEXT), 0, 0);
    jw_ktext(o, "seconds", fi_on_text(T_SECONDS), 0, 0);
    jw_s(o, "}}");
}

/* ------------------------------------------------------------------------------------------------ answers */
static unsigned ov_plain(unsigned status, const char *json, char *out, size_t cap, size_t *size) {
    size_t n = text_length(json);
    if (n < cap) {
        memory_copy(out, json, n + 1);
        *size = n;
    }
    return status;
}

/* One view or toasts answer: built, its seq moved when it changed; `wait` holds it while the seq asked is the current one. */
static unsigned ov_answer(int toasts, const char *query, char *out, size_t cap, size_t *size) {
    unsigned long long wait = 0, seq = 0;
    int has_wait = fi_on_query_number(query, "wait", &wait), has_seq = fi_on_query_number(query, "seq", &seq);
    if (has_wait < 0 || has_seq < 0) return fi_on_state_answer(400, "invalid", "wait: seconds, seq: a number", out, cap, size);
    if (wait > OV_WAIT_MAX_S) wait = OV_WAIT_MAX_S;
    unsigned long long start = GetTickCount64(), until = start + wait * 1000ull, built_at = 0;
    LONG built_gen = 0;
    for (;;) {
        unsigned long long now = GetTickCount64();
        LONG gen = ov_gen;
        int rebuild = !built_at || gen != built_gen || now - built_at >= (toasts ? 500u : 1000u);
        if (rebuild) {
            AcquireSRWLockExclusive(&ov_build_lock);
            size_t n = 0;
            unsigned h = 0;
            if (toasts) {
                FiJw key;
                jw_init(&key, ov_scratch, sizeof(ov_scratch));
                ov_toasts_build_into(&key, 0, now); /* the seq follows what is shown, not the time left */
                n = key.over ? 0 : key.n;
                h = ov_hash(ov_scratch, n);
            } else {
                n = ov_view_build();
                h = ov_hash(ov_scratch, n);
            }
            unsigned long long current;
            AcquireSRWLockExclusive(&ov_lock);
            unsigned *last = toasts ? &ov_toasts_hash : &ov_view_hash;
            unsigned long long *s = toasts ? &ov_toasts_seq : &ov_view_seq;
            if (n && (h != *last || !*s)) {
                *last = h;
                *s += 1;
            }
            current = *s;
            ReleaseSRWLockExclusive(&ov_lock);
            built_gen = gen;
            built_at = now;
            if (!(wait && has_seq && seq == current) || fi_on_stopped() || now >= until) {
                FiJw o;
                jw_init(&o, out, cap);
                jw_s(&o, "{\"seq\":");
                jw_u64(&o, current);
                jw_s(&o, ",");
                if (toasts) {
                    ov_toasts_build_into(&o, 1, GetTickCount64());
                } else if (n) {
                    jw_n(&o, ov_scratch, n);
                } else {
                    o.over = 1;
                }
                fi_udp_zero(ov_scratch, n ? n : sizeof(ov_scratch)); /* n 0: it overflowed, all of it written */
                ReleaseSRWLockExclusive(&ov_build_lock);
                if (o.over) {
                    fi_udp_zero(out, cap);
                    *size = 0;
                    return fi_on_state_answer(503, "unavailable", "the answer does not fit", out, cap, size);
                }
                *size = o.n;
                return 200;
            }
            fi_udp_zero(ov_scratch, n ? n : sizeof(ov_scratch));
            ReleaseSRWLockExclusive(&ov_build_lock);
        }
        if (fi_on_stopped() || now >= until) {
            built_at = 0; /* one more build answers */
            wait = 0;
            continue;
        }
        Sleep(50);
    }
}

static unsigned ov_ok(char *out, size_t cap, size_t *size) {
    return ov_plain(200, "{\"ok\":true}", out, cap, size);
}

/* A refused action: its words as the answer's message and as a notice (the page shows no refusal of its own). */
static unsigned ov_refused(unsigned status, const char *message, char *out, size_t cap, size_t *size) {
    if (status == 400) return ov_plain(400, "{\"state\":\"invalid\"}", out, cap, size);
    if (message && message[0]) fi_on_notice("warning", message, 0);
    if (status == 404) return ov_plain(404, "{\"state\":\"gone\"}", out, cap, size);
    return fi_on_state_answer(409, "refused", message ? message : "", out, cap, size);
}

/* joinPin, leaveLobby and invite call the server, so they run on a worker of their own and the action answers 202 at once
   (the overlay posts every action on one thread: a `show` must never wait behind them). How it went: the view (the busy
   list, the lobby, the pills) and, for a refusal, a warning notice. */
enum { OV_JOB_PIN, OV_JOB_LEAVE, OV_JOB_INVITE };
typedef struct {
    int kind;
    char arg[72], busy[32];
} OvJob;

static DWORD WINAPI ov_worker(void *p) {
    OvJob *job = (OvJob *)p;
    const char *message = 0;
    unsigned status = job->kind == OV_JOB_PIN     ? fi_on_lobby_join_pin(job->arg, &message)
                      : job->kind == OV_JOB_LEAVE ? fi_on_lobby_leave(&message)
                                                  : fi_on_invite_send(job->arg, &message);
    if (status != 200 && message && message[0]) fi_on_notice("warning", message, 0);
    ov_busy_drop(job->busy);
    fi_on_work_free(job, sizeof(OvJob)); /* the PIN with it */
    return 0;
}

/* The job started (its busy entry taken by the caller): 202, or the busy entry given back and 409. */
static unsigned ov_start(int kind, const char *arg, const char *busy, char *out, size_t cap, size_t *size) {
    OvJob *job = (OvJob *)fi_on_work_new(sizeof(OvJob));
    HANDLE thread = 0;
    if (job) {
        job->kind = kind;
        fi_on_copy(job->arg, sizeof(job->arg), arg);
        fi_on_copy(job->busy, sizeof(job->busy), busy);
        thread = CreateThread(0, 0, ov_worker, job, 0, 0);
    }
    if (!thread) {
        fi_on_work_free(job, sizeof(OvJob));
        ov_busy_drop(busy);
        return ov_refused(409, 0, out, cap, size);
    }
    CloseHandle(thread);
    return ov_plain(202, "{\"state\":\"started\"}", out, cap, size);
}

/* POST /local/v1/overlay/action {action, args}: show at once; the server's actions on a worker (202). */
static unsigned ov_action(const char *body, size_t n, char *out, size_t cap, size_t *size) {
    char action[16], arg[72];
    const char *args = 0, *end = 0;
    if (!body || !jr_text(body, n, "action", action, sizeof(action))) return ov_plain(400, "{\"state\":\"invalid\"}", out, cap, size);
    int has_args = json_member(body, n, "args", &args, &end) && args < end && *args == '{';
    size_t m = has_args ? (size_t)(end - args) : 0;
    const char *message = 0;
    unsigned status = 400;
    if (fi_on_same(action, "show")) {
        char pane[16];
        pane[0] = 0;
        if (has_args) jr_text(args, m, "pane", pane, sizeof(pane));
        AcquireSRWLockExclusive(&ov_lock);
        fi_on_copy(ov_pane, sizeof(ov_pane), pane);
        ReleaseSRWLockExclusive(&ov_lock);
        fi_on_bump();
        return ov_ok(out, cap, size);
    }
    if (fi_on_same(action, "joinPin")) {
        int digits = has_args && jr_digits(args, m, "pin", arg, sizeof(arg)) && text_length(arg) == 6;
        for (size_t i = 0; digits && i < 6; ++i) digits = arg[i] >= '0' && arg[i] <= '9';
        if (!digits) {
            fi_udp_zero(arg, sizeof(arg));
            return ov_refused(400, 0, out, cap, size);
        }
        if (!ov_busy_take2("joinPin", "leaveLobby")) { /* one lobby action at a time */
            fi_udp_zero(arg, sizeof(arg));
            return ov_refused(409, 0, out, cap, size);
        }
        status = ov_start(OV_JOB_PIN, arg, "joinPin", out, cap, size);
        fi_udp_zero(arg, sizeof(arg));
        return status;
    }
    if (fi_on_same(action, "leaveLobby")) {
        if (!ov_busy_take2("leaveLobby", "joinPin")) return ov_refused(409, 0, out, cap, size);
        return ov_start(OV_JOB_LEAVE, "", "leaveLobby", out, cap, size);
    }
    if (fi_on_same(action, "invite")) {
        char busy[32];
        if (!has_args || !jr_text(args, m, "name", arg, sizeof(arg)) || !fi_on_tag_ok(arg)) {
            return ov_plain(400, "{\"state\":\"invalid\"}", out, cap, size);
        }
        status = fi_on_invite_check(arg, &message); /* no server: a refusal is told at once */
        if (status != 200) return ov_refused(status, message, out, cap, size);
        FiJw b;
        jw_init(&b, busy, sizeof(busy));
        jw_s(&b, "invite:");
        jw_s(&b, arg);
        if (!ov_busy_take(busy)) return ov_refused(409, 0, out, cap, size);
        return ov_start(OV_JOB_INVITE, arg, busy, out, cap, size);
    }
    return ov_plain(400, "{\"state\":\"invalid\"}", out, cap, size); /* createLobby and the launcher's others included */
}

/* POST /local/v1/toasts/{id}/action {action}: `id` percent-decoded. */
static unsigned ov_toast_action(const char *id_in, const char *body, size_t n, char *out, size_t cap, size_t *size) {
    char id[FI_ON_ID_MAX], action[12];
    size_t k = 0;
    for (const char *p = id_in; *p; ++p) {
        if (k + 1 >= sizeof(id)) return ov_plain(404, "{\"state\":\"gone\"}", out, cap, size); /* longer than any id: refused */
        if (p[0] == '%' && p[1] && p[2]) {
            int hi = p[1] >= '0' && p[1] <= '9' ? p[1] - '0' : (p[1] | 32) >= 'a' && (p[1] | 32) <= 'f' ? (p[1] | 32) - 'a' + 10 : -1;
            int lo = p[2] >= '0' && p[2] <= '9' ? p[2] - '0' : (p[2] | 32) >= 'a' && (p[2] | 32) <= 'f' ? (p[2] | 32) - 'a' + 10 : -1;
            if (hi < 0 || lo < 0) return ov_plain(404, "{\"state\":\"gone\"}", out, cap, size);
            id[k++] = (char)(hi * 16 + lo);
            p += 2;
        } else {
            id[k++] = *p;
        }
    }
    id[k] = 0;
    if (!body || !jr_text(body, n, "action", action, sizeof(action)) ||
        !(fi_on_same(action, "accept") || fi_on_same(action, "decline") || fi_on_same(action, "dismiss"))) {
        return ov_plain(400, "{\"state\":\"invalid\"}", out, cap, size);
    }
    if (!fi_on_id_ok(id)) return ov_plain(404, "{\"state\":\"gone\"}", out, cap, size);
    /* a notice of the hook's own */
    AcquireSRWLockExclusive(&ov_lock);
    int notice = 0;
    for (unsigned i = 0; i < ov_notice_count; ++i) {
        if (!fi_on_same(ov_notices[i].id, id)) continue;
        notice = 1;
        if (fi_on_same(action, "dismiss")) {
            for (unsigned j = i; j + 1 < ov_notice_count; ++j) memory_copy(&ov_notices[j], &ov_notices[j + 1], sizeof(ov_notices[0]));
            --ov_notice_count;
        }
        break;
    }
    ReleaseSRWLockExclusive(&ov_lock);
    if (notice) {
        if (!fi_on_same(action, "dismiss")) return ov_plain(409, "{\"state\":\"refused\"}", out, cap, size);
        fi_on_bump();
        return ov_ok(out, cap, size);
    }
    /* an invite toast: only the top one is accepted */
    static SRWLOCK list_lock = SRWLOCK_INIT;
    static FiOnInvite list[FI_ON_INCOMING_MAX];
    int index = -1;
    AcquireSRWLockExclusive(&list_lock);
    unsigned count = fi_on_incoming_get(list, FI_ON_INCOMING_MAX);
    for (unsigned i = 0; i < count && i < OV_INVITES_SHOWN; ++i) {
        if (fi_on_same(list[i].id, id)) index = (int)i;
    }
    fi_udp_zero(list, sizeof(list));
    ReleaseSRWLockExclusive(&list_lock);
    if (index < 0) return ov_plain(404, "{\"state\":\"gone\"}", out, cap, size);
    if (fi_on_same(action, "accept")) {
        const char *message = 0;
        if (index != 0) return ov_plain(409, "{\"state\":\"refused\"}", out, cap, size);
        unsigned status = fi_on_invite_accept(id, &message);
        if (status == 404) return ov_plain(404, "{\"state\":\"gone\"}", out, cap, size);
        if (status != 200 && message && message[0]) fi_on_notice("warning", message, 0); /* how it went: the notice */
        return ov_ok(out, cap, size);
    }
    if (fi_on_same(action, "decline")) {
        const char *message = 0;
        unsigned status = fi_on_invite_decline(id, &message);
        if (status == 404) return ov_plain(404, "{\"state\":\"gone\"}", out, cap, size);
        if (status != 200) return ov_refused(409, message, out, cap, size); /* kept: it can be declined again */
        return ov_ok(out, cap, size);
    }
    fi_on_invite_dismiss(id);
    return ov_ok(out, cap, size);
}

int fi_on_overlay_route(const char *verb, const char *route, const char *query, const char *body, size_t n, char *out, size_t cap,
                        size_t *size, unsigned *status) {
    static const char toast_prefix[] = "/local/v1/toasts/", toast_suffix[] = "/action";
    if (fi_on_same(route, "/local/v1/overlay/view")) {
        if (!fi_on_same(verb, "GET")) {
            *status = ov_plain(405, "", out, cap, size);
            return 1;
        }
        if (!InterlockedExchange(&ov_view_asked, 1)) fi_on_log("the overlay asks for its page (in-process).", "", "");
        fi_on_invites_want_friends();
        *status = ov_answer(0, query, out, cap, size);
        return 1;
    }
    if (fi_on_same(route, "/local/v1/overlay/action")) {
        *status = fi_on_same(verb, "POST") ? ov_action(body, n, out, cap, size) : ov_plain(405, "", out, cap, size);
        return 1;
    }
    if (fi_on_same(route, "/local/v1/toasts")) {
        if (!fi_on_same(verb, "GET")) {
            *status = ov_plain(405, "", out, cap, size);
            return 1;
        }
        if (!InterlockedExchange(&ov_toasts_asked, 1)) fi_on_log("the overlay asks for its toasts (in-process).", "", "");
        fi_on_invites_want_inbox();
        *status = ov_answer(1, query, out, cap, size);
        return 1;
    }
    size_t r = text_length(route), p = sizeof(toast_prefix) - 1, s = sizeof(toast_suffix) - 1;
    if (r > p + s && memory_equal(route, toast_prefix, p) && memory_equal(route + r - s, toast_suffix, s)) {
        char id[200];
        if (r - p - s >= sizeof(id)) {
            *status = ov_plain(404, "{\"state\":\"gone\"}", out, cap, size);
            return 1;
        }
        memory_copy(id, route + p, r - p - s);
        id[r - p - s] = 0;
        *status = fi_on_same(verb, "POST") ? ov_toast_action(id, body, n, out, cap, size) : ov_plain(405, "", out, cap, size);
        return 1;
    }
    return 0;
}
