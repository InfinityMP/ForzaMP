/* ForzaMP hook, GPL-3.0-or-later (see LICENSE). */
/* The Party and SystemUI statics, observed (freeroam_observe.h): every call logged without its arguments and
   forwarded, its async outs watched from the main update without a lock (each watch entry's state is its own claim);
   the Party session registrations, the local users' action and the Invite friends UI answered here when they must. */
#include "freeroam_observe.h"
#include "../forzamp.h"
#include "../../core/support.h"
#include "freeroam_line.h"
#include "../winrt/winrt_abi.h"

_Static_assert(FR_SLOTS == WINRT_SLOTS, "the stand-ins' vtables hold every WinRT slot winrt_abi.h names");

/* ---------------------------------------------------------- observation */
/* What the game asks the Party statics (IPartyStatics and three more interfaces of the same
   class) and ISystemUIStatics, for a two-player session to read. Observation only: an
   observed slot calls Azimuth's slot with the same arguments and hands back its HRESULT and
   outs untouched. No argument is logged (no user, XUID, gamertag or string): only the slot,
   the HRESULT, whether the out was set and, for an asynchronous out, its IAsyncInfo status.
   Each (interface, slot) logs its first FR_OBS_FIRST calls, then its count at every power of
   two. An out still Started is watched (one reference, FR_OBS_WATCH at most) from the main
   update (azimuth_freeroam_observe_tick) until it settles, and released then. */
#define FR_OBS_FIRST 8
#define FR_OBS_WATCH 16
#define FR_OBS_GIVE_UP_MS 120000ull
#define FR_OBS_CALLS_MAX 0x7fffffffL
#define FR_ASYNC_STARTED 0
#define FR_ASYNC_ERROR 3
const char *const fr_obs_names[FR_OBS_KINDS] = {
    "IPartyStatics(e6110c4c)", "Party statics(4b907f32)", "Party statics(15946429)",
    "Party statics(87521843)", "ISystemUIStatics(1a0dd80e)"};
static volatile LONG fr_obs_calls[FR_OBS_KINDS][FR_SLOTS];

/* The next call number of a slot, saturated (never wraps). */
LONG fr_obs_next(int kind, unsigned slot) {
    volatile LONG *calls = &fr_obs_calls[kind][slot];
    for (;;) {
        LONG seen = *calls;
        if (seen >= FR_OBS_CALLS_MAX) return FR_OBS_CALLS_MAX;
        if (InterlockedCompareExchange(calls, seen + 1, seen) == seen) return seen + 1;
    }
}

typedef HRESULT(STDMETHODCALLTYPE *FrGetInt)(FrCom *, int *);
typedef struct {
    volatile LONG state; /* 0 free, 1 being filled, 2 watched, 3 being polled */
    FrCom *info;          /* our IAsyncInfo reference */
    int kind;
    unsigned slot, call;
    unsigned long long since;
} FrWatch;
static FrWatch fr_obs_watch[FR_OBS_WATCH];
static volatile LONG fr_obs_watched;

static void fr_obs_head(FrLine *line, const char *note, int kind, unsigned slot, LONG call) {
    fr_text(line, "FREEROAM: ");
    fr_text(line, note ? note : "observed");
    fr_text(line, note ? ": " : " ");
    fr_text(line, fr_obs_names[kind]);
    fr_text(line, ".");
    fr_number(line, slot);
    fr_text(line, " #");
    fr_number(line, (unsigned long long)call);
}

static void fr_obs_status(FrLine *line, int status, HRESULT error) {
    static const char *const names[4] = {"Started", "Completed", "Canceled", "Error"};
    fr_text(line, status >= 0 && status < 4 ? names[status] : "unreadable");
    if (status == FR_ASYNC_ERROR) {
        fr_text(line, " 0x");
        fr_hex(line, (unsigned)error, 8);
    }
}

/* IAsyncInfo (IInspectable, then Id 6, Status 7, ErrorCode 8): -1 when it does not answer. */
static int fr_obs_read(FrCom *info, HRESULT *error) {
    int status = -1;
    *error = S_OK;
    FrGetInt get = (FrGetInt)((void *const *)(const void *)info->lpVtbl)[7];
    if (FAILED(get(info, &status))) return -1;
    if (status == FR_ASYNC_ERROR) {
        get = (FrGetInt)((void *const *)(const void *)info->lpVtbl)[8];
        if (FAILED(get(info, (int *)error))) *error = S_OK;
    }
    return status;
}

/* A COM object whose QueryInterface is code of a loaded module, read without faulting. */
int fr_obs_com(void *object) {
    void *vtable = 0, *query = 0;
    HMODULE module = 0;
    return object && memory_read(object, &vtable, sizeof(vtable)) && vtable &&
           memory_read(vtable, &query, sizeof(query)) && query &&
           GetModuleHandleExW(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
                              (LPCWSTR)query, &module) && module;
}

/* A free watch entry, filled but not yet published (state 1); null when none is free. */
static FrWatch *fr_obs_watch_claim(FrCom *info, int kind, unsigned slot, LONG call) {
    for (unsigned i = 0; i < FR_OBS_WATCH; ++i) {
        FrWatch *watch = &fr_obs_watch[i];
        if (InterlockedCompareExchange(&watch->state, 1, 0) == 0) {
            watch->info = info;
            watch->kind = kind;
            watch->slot = slot;
            watch->call = (unsigned)call;
            watch->since = GetTickCount64();
            InterlockedIncrement(&fr_obs_watched);
            return watch;
        }
    }
    return 0;
}

/* An async out: its status now; while Started, a claimed watch entry the caller publishes
   after its line is written. Without the main update nothing is watched. Every reference
   this takes is released (a watched one when it settles). */
static FrWatch *fr_obs_async(FrLine *line, int kind, unsigned slot, LONG call, FrCom *object) {
    FrCom *info = 0;
    if (!fr_obs_com(object)) {
        fr_text(line, ", not a COM object");
        return 0;
    }
    if (FAILED(object->lpVtbl->QueryInterface(object, &fr_iid_async_info, (void **)&info)) || !info) {
        fr_text(line, ", not async");
        return 0;
    }
    HRESULT error;
    int status = fr_obs_read(info, &error);
    fr_text(line, ", async ");
    fr_obs_status(line, status, error);
    if (status == FR_ASYNC_STARTED) {
        FrWatch *watch = fi_game_ops()->main_update_ticking && fi_game_ops()->main_update_ticking() ? fr_obs_watch_claim(info, kind, slot, call) : 0;
        if (watch) {
            fr_text(line, " (watched)");
            return watch;
        }
        fr_text(line, " (not watched)");
    }
    info->lpVtbl->Release(info);
    return 0;
}

/* One observed call, numbered `call` (fr_obs_next). */
void fr_observed(FrWrap *self, unsigned slot, LONG call, HRESULT result, const char *note,
                        uintptr_t a, uintptr_t b, uintptr_t c, uintptr_t d, uintptr_t e, uintptr_t f) {
    int kind = self->observe;
    FR_LINE(line);
    if (call > FR_OBS_FIRST) {
        if (call & (call - 1)) return;
        fr_text(&line, "FREEROAM: observed ");
        fr_text(&line, fr_obs_names[kind]);
        fr_text(&line, ".");
        fr_number(&line, slot);
        fr_text(&line, " called ");
        fr_number(&line, (unsigned long long)call);
        fr_text(&line, " times (last 0x");
        fr_hex(&line, (unsigned)result, 8);
        fr_text(&line, ").");
        fr_end(&line);
        return;
    }
    fr_obs_head(&line, note, kind, slot, call);
    fr_text(&line, " -> 0x");
    fr_hex(&line, (unsigned)result, 8);
    FrWatch *watch = 0;
    unsigned out = winrt_observed_out((unsigned)kind, slot), at = out & 15; /* winrt_abi.h */
    if (at) {
        uintptr_t args[6] = {a, b, c, d, e, f};
        void *pointer = (void *)args[at - 1], *value = 0;
        if (!pointer) {
            fr_text(&line, ", no out pointer");
        } else if (FAILED(result) || !memory_read(pointer, &value, sizeof(value)) || !value) {
            fr_text(&line, ", out empty");
        } else if (out & WINRT_OUT_TOKEN) {
            fr_text(&line, ", out token set");
        } else {
            fr_text(&line, ", out object");
            if (out & WINRT_OUT_ASYNC) watch = fr_obs_async(&line, kind, slot, call, (FrCom *)value);
        }
    }
    fr_text(&line, ".");
    fr_end(&line);
    /* published after its line, so "settled" never comes first */
    if (watch) InterlockedExchange(&watch->state, 2);
}

/* The main update (game_ready.c), every 250 ms: a watched out that settled gets its final
   line and its reference back. */
void azimuth_freeroam_observe_tick(void) {
    if (!fr_obs_watched) return;
    for (unsigned i = 0; i < FR_OBS_WATCH; ++i) {
        FrWatch *watch = &fr_obs_watch[i];
        if (InterlockedCompareExchange(&watch->state, 3, 2) != 2) continue;
        HRESULT error;
        int status = fr_obs_read(watch->info, &error);
        unsigned long long now = GetTickCount64();
        unsigned long long waited = now > watch->since ? now - watch->since : 0;
        if (status == FR_ASYNC_STARTED && waited < FR_OBS_GIVE_UP_MS) {
            InterlockedExchange(&watch->state, 2);
            continue;
        }
        FR_LINE(line);
        fr_obs_head(&line, 0, watch->kind, watch->slot, (LONG)watch->call);
        if (status == FR_ASYNC_STARTED) {
            fr_text(&line, " still Started after ");
            fr_number(&line, waited);
            fr_text(&line, " ms; no longer watched.");
        } else {
            fr_text(&line, " settled ");
            fr_obs_status(&line, status, error);
            fr_text(&line, " after ");
            fr_number(&line, waited);
            fr_text(&line, " ms.");
        }
        fr_end(&line);
        FrCom *info = watch->info;
        watch->info = 0;
        info->lpVtbl->Release(info);
        InterlockedDecrement(&fr_obs_watched);
        InterlockedExchange(&watch->state, 0);
    }
}

#define FR_OBSERVE(slot)                                                                           \
    HRESULT STDMETHODCALLTYPE fr_observe##slot(FrWrap *self, uintptr_t a, uintptr_t b,             \
                                                      uintptr_t c, uintptr_t d, uintptr_t e,       \
                                                      uintptr_t f) {                               \
        FrCall6 call = (FrCall6)((void *const *)(const void *)self->inner->lpVtbl)[slot];          \
        HRESULT result = call(self->inner, a, b, c, d, e, f);                                      \
        fr_observed(self, slot, fr_obs_next(self->observe, slot), result, 0, a, b, c, d, e, f);   \
        return result;                                                                             \
    }
FR_OBSERVE(6) FR_OBSERVE(7) FR_OBSERVE(8) FR_OBSERVE(9) FR_OBSERVE(10) FR_OBSERVE(11)
FR_OBSERVE(12) FR_OBSERVE(13) FR_OBSERVE(14) FR_OBSERVE(15) FR_OBSERVE(16) FR_OBSERVE(17)
FR_OBSERVE(18) FR_OBSERVE(19) FR_OBSERVE(20) FR_OBSERVE(21) FR_OBSERVE(22) FR_OBSERVE(23)
FR_OBSERVE(24) FR_OBSERVE(25) FR_OBSERVE(26) FR_OBSERVE(27) FR_OBSERVE(28) FR_OBSERVE(29)
FR_OBSERVE(30) FR_OBSERVE(31)
#undef FR_OBSERVE

/* IInspectable's slots are forwarded; 6 to 31 are observed. */
static void fr_vtable_observed(void **vtable) {
    static void *const observers[FR_SLOTS - 6] = {
        (void *)(uintptr_t)fr_observe6, (void *)(uintptr_t)fr_observe7,
        (void *)(uintptr_t)fr_observe8, (void *)(uintptr_t)fr_observe9,
        (void *)(uintptr_t)fr_observe10, (void *)(uintptr_t)fr_observe11,
        (void *)(uintptr_t)fr_observe12, (void *)(uintptr_t)fr_observe13,
        (void *)(uintptr_t)fr_observe14, (void *)(uintptr_t)fr_observe15,
        (void *)(uintptr_t)fr_observe16, (void *)(uintptr_t)fr_observe17,
        (void *)(uintptr_t)fr_observe18, (void *)(uintptr_t)fr_observe19,
        (void *)(uintptr_t)fr_observe20, (void *)(uintptr_t)fr_observe21,
        (void *)(uintptr_t)fr_observe22, (void *)(uintptr_t)fr_observe23,
        (void *)(uintptr_t)fr_observe24, (void *)(uintptr_t)fr_observe25,
        (void *)(uintptr_t)fr_observe26, (void *)(uintptr_t)fr_observe27,
        (void *)(uintptr_t)fr_observe28, (void *)(uintptr_t)fr_observe29,
        (void *)(uintptr_t)fr_observe30, (void *)(uintptr_t)fr_observe31};
    fr_vtable_base(vtable);
    memory_copy(vtable + 6, observers, sizeof(observers));
}

/* ISystemUIStatics slot 9 (user, out action): the system "invite to party" UI, the game's Invite friends. T-L4 (OD-204,
   WORLDS_OFFICIAL 12.5): when the launcher serves private lobbies (launch.c fi_launch_invite_friends: its Capture{12, 1}) the
   action completes here, as IPartyStatics 6/7 do, and the launcher opens its own friend picker; nothing reaches Azimuth (its slot
   completes at once and shows nothing, T-R2). Otherwise it is forwarded as before: its entry is logged before Azimuth's slot
   runs, in case that never returns; both lines share one number. */
static HRESULT STDMETHODCALLTYPE fr_system_ui_invite(FrWrap *self, uintptr_t a, uintptr_t b, uintptr_t c,
                                                     uintptr_t d, uintptr_t e, uintptr_t f) {
    LONG number = fr_obs_next(self->observe, WINRT_SYSTEM_UI_INVITE);
    if (fi_launch_invite_friends()) {
        HRESULT result = fr_completed(0, (void **)b);
        fr_observed(self, WINRT_SYSTEM_UI_INVITE, number, result, "completed here (Invite friends: the launcher's friend picker)", a,
                    b, c, d, e, f);
        return result;
    }
    if (number <= FR_OBS_FIRST) {
        FR_LINE(line);
        fr_obs_head(&line, 0, self->observe, WINRT_SYSTEM_UI_INVITE, number);
        fr_text(&line, " entered (system party invite UI).");
        fr_end(&line);
    }
    FrCall6 call = (FrCall6)((void *const *)(const void *)self->inner->lpVtbl)[WINRT_SYSTEM_UI_INVITE];
    HRESULT result = call(self->inner, a, b, c, d, e, f);
    fr_observed(self, WINRT_SYSTEM_UI_INVITE, number, result, 0, a, b, c, d, e, f);
    return result;
}

/* ---------------------------------------------------------------- party */
/* Slots 6 and 7 (user, session reference, out): Register{Game,Match}SessionAsync, which the
   game calls after writing its sessions. Azimuth's actions fail, and that fails the session
   activity (0x1417AE470) before the world is reached. Both complete here, observed. */
#define FR_PARTY_REGISTER(slot)                                                                    \
    static HRESULT STDMETHODCALLTYPE fr_party_register##slot(FrWrap *self, uintptr_t a, uintptr_t b, \
                                                             uintptr_t c, uintptr_t d, uintptr_t e,  \
                                                             uintptr_t f) {                          \
        HRESULT result = fr_completed(0, (void **)c);                                               \
        fr_observed(self, slot, fr_obs_next(self->observe, slot), result,                           \
                    "Party session registered (completed)", a, b, c, d, e, f);                      \
        return result;                                                                              \
    }
FR_PARTY_REGISTER(6) FR_PARTY_REGISTER(7)
#undef FR_PARTY_REGISTER

/* W-10: Party statics(15946429) slot 6 (User.Users, &out action; called from 0x1417B57A0 by the
   party manager, FUN_141791000) is an action on the local users' party. Azimuth's action fails with
   0x800704cf (ERROR_NETWORK_UNREACHABLE; F-5, the "MATCHMAKING..." screen of a private host). The
   game's own end of that action is its completion: the party manager resets its party state
   (game+0x17adf10) and a search waiting for its ticket deletes it and leaves its own session
   (game+0x17ade10), i.e. the search drops back cleanly. A failed action instead throws in its
   continuation (a failed HRESULT throws, PARITY_PLAN V12). So when the launcher's seat answer holds no
   lobby seat (fi_launch_lobby_pending: a live session without a reserved or seated lobby seat) it completes
   here, as IPartyStatics 6/7 do. A lobby seat held, or no live launcher session, forwards and observes it
   as before (T36: the first car meet after a boot keeps and polls its ticket).
   W1b: the forward is only for a search still waiting on its ticket. Once the game is in the seat's world (the proxy's
   authenticated route to the seat's udpEndpoint is up, azimuth_proxy_world_ready) nothing is pending any more: the seat is
   still held, but Azimuth's failed action would throw in its continuation and drop the game out of that world (live,
   2026-12-04: a car meet's move into the group free roam, 13 s in). It completes here then. */
static HRESULT STDMETHODCALLTYPE fr_party_local_users(FrWrap *self, uintptr_t a, uintptr_t b, uintptr_t c,
                                                      uintptr_t d, uintptr_t e, uintptr_t f) {
    if (azimuth_proxy_world_ready()) {
        HRESULT result = fr_completed(0, (void **)b);
        fr_observed(self, WINRT_PARTY_1594_LOCAL_USERS, fr_obs_next(self->observe, WINRT_PARTY_1594_LOCAL_USERS), result,
                    "completed here (the game is in the seat's world)", a, b, c, d, e, f);
        return result;
    }
    if (fi_launch_lobby_pending()) {
        FrCall6 call = (FrCall6)((void *const *)(const void *)self->inner->lpVtbl)[WINRT_PARTY_1594_LOCAL_USERS];
        HRESULT result = call(self->inner, a, b, c, d, e, f);
        fr_observed(self, WINRT_PARTY_1594_LOCAL_USERS, fr_obs_next(self->observe, WINRT_PARTY_1594_LOCAL_USERS), result,
                    "forwarded (a lobby is pending)", a, b, c, d, e, f);
        return result;
    }
    HRESULT result = fr_completed(0, (void **)b);
    fr_observed(self, WINRT_PARTY_1594_LOCAL_USERS, fr_obs_next(self->observe, WINRT_PARTY_1594_LOCAL_USERS), result,
                "completed here (no lobby pending)", a, b, c, d, e, f);
    return result;
}

/* W-10 Q4: what is still pending when the launcher releases the game's matchmaking (a world closed
   or a seat left before the game played): the watched async Party/SystemUI outs, by interface and
   slot, without touching them. */
void azimuth_freeroam_pending_log(const char *why) {
    FR_LINE(line);
    fr_text(&line, "FREEROAM: ");
    fr_text(&line, why ? why : "pending calls");
    fr_text(&line, ": ");
    unsigned count = 0;
    for (unsigned i = 0; i < FR_OBS_WATCH; ++i) {
        FrWatch *watch = &fr_obs_watch[i];
        if (watch->state != 2) continue;
        if (count++) fr_text(&line, ", ");
        fr_text(&line, fr_obs_names[watch->kind]);
        fr_text(&line, ".");
        fr_number(&line, watch->slot);
        fr_text(&line, " #");
        fr_number(&line, watch->call);
        fr_text(&line, " Started ");
        unsigned long long now = GetTickCount64();
        fr_number(&line, now > watch->since ? now - watch->since : 0);
        fr_text(&line, " ms");
    }
    if (!count) fr_text(&line, "no Party call pending");
    fr_text(&line, ".");
    fr_end(&line);
}

/* fr_build_vtables (freeroam.c): IPartyStatics (its session registrations here), the observed-only statics, Party
   statics(15946429) (its local users' action) and ISystemUIStatics (Invite friends). */
void fr_observe_vtables(void **party_statics, void **observed, void **party_1594, void **system_ui) {
    fr_vtable_observed(party_statics);
    party_statics[WINRT_PARTY_REGISTER_GAME] = (void *)(uintptr_t)fr_party_register6;
    party_statics[WINRT_PARTY_REGISTER_MATCH] = (void *)(uintptr_t)fr_party_register7;
    fr_vtable_observed(observed);
    fr_vtable_observed(party_1594);
    party_1594[WINRT_PARTY_1594_LOCAL_USERS] = (void *)(uintptr_t)fr_party_local_users;
    fr_vtable_observed(system_ui);
    system_ui[WINRT_SYSTEM_UI_INVITE] = (void *)(uintptr_t)fr_system_ui_invite;
}
