/* ForzaMP hook, GPL-3.0-or-later (see LICENSE). */
/* Identity bridge: the launcher ticket's identity, or the launcher's offline profile (W12: a start without the launcher
   plays Azimuth's own offline profile; there is no Beta account any more). No profile, social or world UI lives in the
   hook (OD-73). */
#include "forzamp.h"
#include "offsets.h"
#include "online/online.h"
#include "../core/logging.h"
#include "../core/support.h"

#define ACCOUNT_LAUNCH_WAIT_MS 5000u
/* Infinity Launcher's start (MOD_ONLINE.md 3): the hook signs in from nothing (WinHTTP, the Identity Provider's presence and
   token, the session's create, each a new TLS connection), so the game's first identity request waits longer for the seat */
#define ACCOUNT_ONLINE_WAIT_MS 20000u

typedef HRESULT (*AccountGetterFn)(void *, void **);
typedef HRESULT (*AccountHstringCreateFn)(const wchar_t *, unsigned, void **);
typedef void(WINAPI *SleepFn)(DWORD);

/* The getters' slots and the player-name string for this Azimuth build (azimuth_offsets.c). */
static const AzimuthOffsets *account_offsets;
static AccountGetterFn account_info_original[3];
static AccountGetterFn account_xuid_original;

static unsigned char *account_host;
static volatile LONG account_ready = 1; /* the launcher's handshake finished (or not needed) */
static volatile LONG account_storm_island; /* the online profile has Storm Island */
static int account_active;              /* this session plays as the account */
static wchar_t account_xuid[24];
static wchar_t account_gamertag[32]; /* Name#12345: up to 20 + 6 */
static SleepFn account_sleep;

/* ------------------------------------------------------------------ text */

static size_t wide_len(const wchar_t *text) {
    size_t n = 0;
    while (text && text[n]) {
        ++n;
    }
    return n;
}

/* Appends ASCII `text` to `out` (capacity `cap`, kept NUL-terminated). */
static void text_add(char *out, size_t cap, const char *text) {
    size_t n = text_length(out);
    while (*text && n + 1 < cap) {
        out[n++] = *text++;
    }
    out[n] = 0;
}

static void wide_to_ascii(const wchar_t *in, char *out, size_t cap) {
    size_t n = 0;
    while (in && in[n] && n + 1 < cap) {
        out[n] = in[n] < 128 ? (char)in[n] : '?';
        ++n;
    }
    out[n] = 0;
}

/* UTF-8 (server messages) to UTF-16. */
static void utf8_to_wide(const char *in, wchar_t *out, size_t cap) {
    out[0] = 0;
    if (in && *in) {
        int n = MultiByteToWideChar(CP_UTF8, 0, in, -1, out, (int)cap);
        out[n > 0 ? n - 1 : 0] = 0;
    }
}

static void account_log(const char *prefix, const char *detail) {
    static char line[640];
    line[0] = 0;
    text_add(line, sizeof(line), "ACCOUNT: ");
    text_add(line, sizeof(line), prefix);
    text_add(line, sizeof(line), detail);
    text_add(line, sizeof(line), "\r\n");
    log_append(line);
}

/* -------------------------------------------------------- identity patch */

/* Rewrites Azimuth's player-name std::wstring (ptr/inline buffer, size +0x10, capacity
   +0x18) in place; the gamertag fits whenever "Player 1"-style names already did. */
/* The name the game shows: its gamertag fields hold 15 characters, so the name is cut at 15
   (Store::game_tag). OD-120: names are plain; a legacy Name#12345 (a ticket from a server before
   OD-120) shows as the name alone, never its number. */
static void account_plain_tag(wchar_t *out, size_t cap) {
    size_t k = 0;
    while (k + 1 < cap && account_gamertag[k] && account_gamertag[k] != L'#') {
        out[k] = account_gamertag[k];
        ++k;
    }
    out[k] = 0;
}

static void account_game_tag(wchar_t out[16]) {
    account_plain_tag(out, 16);
}

static int account_set_player_name(void) {
    if (!account_host || !account_offsets) {
        return 0;
    }
    unsigned char *string = account_host + account_offsets->account_name;
    unsigned long long capacity = 0;
    wchar_t tag[16];
    account_game_tag(tag);
    size_t length = wide_len(tag);
    if (!memory_read(string + 0x18, &capacity, 8) || capacity < length || capacity > 4096) {
        return 0;
    }
    wchar_t *text = capacity > 7 ? *(wchar_t **)string : (wchar_t *)string;
    if (!text || !memory_is_writable(text, (length + 1) * sizeof(wchar_t))) {
        return 0;
    }
    memory_copy(text, tag, (length + 1) * sizeof(wchar_t));
    *(unsigned long long *)(string + 0x10) = length;
    return 1;
}

/* B1: a launcher session never lets the game run as Azimuth's own player (its offline XUID): the
   session's identity is always the profile's (the save container is the rows' business, OD-239 8).
   When no profile identity can be set, the game is ended before it reads a save, with this exit code,
   which the launcher explains (LaunchPlan.cs ExitDisposition.IdentityRefused). */
#define ACCOUNT_EXIT_IDENTITY 0x46490005u

static void account_refuse(const char *why) {
    log_append("ACCOUNT: REFUSED: ");
    log_append(why);
    log_append("; the game is closed before it reads a save (never Azimuth's own profile in a launcher session).\r\n");
    TerminateProcess(GetCurrentProcess(), ACCOUNT_EXIT_IDENTITY);
    ExitProcess(ACCOUNT_EXIT_IDENTITY);
}

/* OD-239 8 (T-1111-AZIMUTH; owner, 2026-12-04): every offline identity plays Azimuth's main save container too, through the
   same rows as every online session (game_patches.h fi_game_azimuth_save, all or nothing), whatever the profile's mode (the
   launcher's FI_OFFLINE_MODE is no longer read: it only chose the save). A refusal, here or online (launch.c), ends the game
   before it reads a save, with this exit code, which the launcher explains (LaunchPlan.cs ExitDisposition.AzimuthSaveRefused). */
#define ACCOUNT_EXIT_AZIMUTH_SAVE 0x46490006u

void azimuth_account_azimuth_save_refused(void) {
    log_append("ACCOUNT: REFUSED: the session could not open Azimuth's main save; the game is closed before it reads a "
               "save.\r\n");
    TerminateProcess(GetCurrentProcess(), ACCOUNT_EXIT_AZIMUTH_SAVE);
    ExitProcess(ACCOUNT_EXIT_AZIMUTH_SAVE);
}

/* Before the game reads the offline identity: the save rows, or the game ends. */
static void account_offline_azimuth_save(void) {
    if (fi_game_azimuth_save() < 0) {
        azimuth_account_azimuth_save_refused();
    }
}

/* B1: the profile's own offline identity (FI_OFFLINE_XUID / FI_OFFLINE_GAMERTAG, offline_identity.c),
   which the launcher also names on an online start: when the online identity was not set (ticket
   refused, handshake late or lost), the game plays offline under the profile's identity, on Azimuth's main save
   (account_offline_azimuth_save). 1 when set. */
static int account_fallback_identity(void) {
    wchar_t xuid[24], tag[24];
    DWORD nx = GetEnvironmentVariableW(L"FI_OFFLINE_XUID", xuid, ARRAY_COUNT(xuid));
    DWORD nt = GetEnvironmentVariableW(L"FI_OFFLINE_GAMERTAG", tag, ARRAY_COUNT(tag));
    unsigned long long value = 0;
    if (!nx || nx >= ARRAY_COUNT(xuid) || !nt || nt >= ARRAY_COUNT(tag) || !fi_offline_identity(xuid, tag, &value)) {
        return 0;
    }
    account_offline_azimuth_save(); /* OD-239: the game has not read its identity yet (this getter has not returned) */
    memory_copy(account_xuid, xuid, (wide_len(xuid) + 1) * sizeof(wchar_t));
    memory_copy(account_gamertag, tag, (wide_len(tag) + 1) * sizeof(wchar_t));
    account_active = 1;
    char ascii[32];
    wide_to_ascii(account_gamertag, ascii, sizeof(ascii));
    account_log("the online identity was not set: playing offline as ", ascii);
    return 1;
}

/* Once per process, from the first identity request of a launcher session that has none: the
   profile's offline identity, or the game ends. Other callers wait for the first to decide. */
static volatile LONG account_fallback_state; /* 0 not tried, 1 deciding, 2 decided */
static void account_require_identity(void) {
    if (account_active || !fi_launch_protocol()) {
        return;
    }
    if (InterlockedCompareExchange(&account_fallback_state, 1, 0) == 0) {
        if (!account_fallback_identity()) {
            account_refuse("the launcher's session set no identity and named no profile to fall back to");
        }
        InterlockedExchange(&account_fallback_state, 2);
        return;
    }
    while (account_fallback_state != 2) {
        Sleep(5);
    }
}

static void account_wait(void) {
    /* a launcher start waits for the pipe handshake only (launch.c, at most 5 s): then the session
       is offline for good (an identity read now cannot change later), unless it went online in
       that same moment */
    /* only a launcher start clears account_ready; an Infinity Launcher start waits for its own online session (20 s), any other 5 s */
    int online = fi_online_active();
    unsigned limit = online ? ACCOUNT_ONLINE_WAIT_MS : ACCOUNT_LAUNCH_WAIT_MS;
    unsigned long long began = GetTickCount64();
    for (unsigned counted = 0; !account_ready; counted += 20) {
        /* Infinity's 20 s by the clock (a 20 ms sleep takes ~31 ms at the default timer resolution); the other starts
           count their sleeps as before */
        unsigned waited = online ? (unsigned)(GetTickCount64() - began) : counted;
        if (waited >= limit) {
            if (fi_launch_late() || waited >= limit + ACCOUNT_LAUNCH_WAIT_MS) {
                InterlockedExchange(&account_ready, 1);
                break;
            }
        }
        account_sleep(20);
    }
}

/* launch.c: the handshake is over (online or not); the getters stop waiting. */
void azimuth_account_launch_done(void) {
    InterlockedExchange(&account_ready, 1);
}

/* launch.c, once the ticket checked out and before account_ready: the identity it names (the launcher owns
   profiles). */
void azimuth_account_launch_identity(const char *xuid, const char *gamertag, int tier, int storm_island) {
    char tag[32];
    utf8_to_wide(xuid, account_xuid, ARRAY_COUNT(account_xuid));
    utf8_to_wide(gamertag, account_gamertag, ARRAY_COUNT(account_gamertag));
    fi_tier_set(tier); /* display only (OD-140) */
    InterlockedExchange(&account_storm_island, storm_island);
    if (storm_island && fi_game_ops()->expansions_granted) {
        fi_game_ops()->expansions_granted();
    }
    account_active = 1;
    wide_to_ascii(account_gamertag, tag, sizeof(tag));
    account_log(account_set_player_name() ? "playing as " : "playing as (name not applied) ", tag);
}

static HRESULT account_get_xuid(void *self, void **out) {
    fi_game_callback_from("the game's first identity request");
    account_wait();
    account_require_identity();
    if (!account_active || !out) {
        return account_xuid_original(self, out);
    }
    AccountHstringCreateFn create = (AccountHstringCreateFn)(uintptr_t)(account_host + account_offsets->hstring_create);
    return create(account_xuid, (unsigned)wide_len(account_xuid), out);
}

/* Gamertag / display names: answered from the account directly. Azimuth rewrites its
   player-name string (e.g. when a controller is paired again), so patching it once is not
   enough. */
static HRESULT account_get_name(int slot, void *self, void **out) {
    fi_game_callback_from("the game's first identity request");
    account_wait();
    account_require_identity();
    if (!account_active || !out) {
        return account_info_original[slot](self, out);
    }
    AccountHstringCreateFn create = (AccountHstringCreateFn)(uintptr_t)(account_host + account_offsets->hstring_create);
    wchar_t name[ARRAY_COUNT(account_gamertag)];
    account_plain_tag(name, ARRAY_COUNT(name));
    return create(name, (unsigned)wide_len(name), out);
}
static HRESULT account_get_info_0(void *self, void **out) {
    return account_get_name(0, self, out);
}
static HRESULT account_get_info_1(void *self, void **out) {
    return account_get_name(1, self, out);
}
static HRESULT account_get_info_2(void *self, void **out) {
    return account_get_name(2, self, out);
}
static const AccountGetterFn account_info_hooks[3] = {account_get_info_0, account_get_info_1,
                                                       account_get_info_2};

static int account_patch_slot(unsigned slot_rva, unsigned target_rva, AccountGetterFn hook, AccountGetterFn *original) {
    void **slot = (void **)(account_host + slot_rva);
    void *expected = account_host + target_rva, *current = 0;
    DWORD old_protection, ignored;
    if (!memory_read(slot, &current, sizeof(current)) || current != expected ||
        !VirtualProtect(slot, sizeof(*slot), PAGE_READWRITE, &old_protection)) {
        return 0;
    }
    *original = (AccountGetterFn)(uintptr_t)expected;
    *slot = (void *)(uintptr_t)hook;
    VirtualProtect(slot, sizeof(*slot), old_protection, &ignored);
    return 1;
}

/* ------------------------------------------------------------ the session */

/* X-Fi-Session and X-Fi-Hook in a launcher session (ACCOUNTS.md section 11); nothing outside one (W12: no Beta token). */
size_t azimuth_account_auth_header(wchar_t *out, size_t cap) {
    if (fi_launch_protocol()) {
        return fi_launch_headers(out, cap);
    }
    if (cap) {
        out[0] = 0;
    }
    return 0;
}

int azimuth_account_storm_island(void) {
    return account_storm_island != 0;
}

const wchar_t *azimuth_account_gamertag(void) {
    return account_gamertag;
}

/* A notice for the player (English UTF-8, translated): an overlay toast through the launcher
   (OD-73); none without the launcher. */
void azimuth_account_set_notice(const char *english) {
    fi_launch_notice(FI_NOTICE_WARNING, azimuth_tr8(english));
}

void azimuth_account_force_notice(const char *english) {
    fi_launch_notice(FI_NOTICE_ERROR, azimuth_tr8(english));
}

unsigned long long azimuth_account_xuid_value(void) {
    unsigned long long xuid = 0;
    if (!account_ready || !account_active) {
        return 0;
    }
    for (const wchar_t *p = account_xuid; *p >= L'0' && *p <= L'9'; ++p) {
        xuid = xuid * 10 + (unsigned)(*p - L'0');
    }
    return xuid;
}

/* In a launcher session a marker while it is live (never sent: every request takes its header from
   azimuth_account_auth_header); 0 otherwise (W12: no Beta token). */
const wchar_t *azimuth_account_token(void) {
    return fi_launch_protocol() && account_ready && account_active && fi_launch_live() ? L"(launcher session)" : 0;
}

const wchar_t *azimuth_account_token_wait(void) {
    account_wait();
    return azimuth_account_token();
}

/* A launcher start (Infinity Launcher's data\forzamp\online.ini): the identity comes from the seat answer (launch.c), and
   profiles are owned by the launcher (ADR 0102). */
static void account_apply_launch(const wchar_t *directory) {
    account_host = (unsigned char *)GetModuleHandleW(NULL);
    HMODULE kernel = GetModuleHandleW(L"kernel32.dll");
    account_sleep = kernel ? (SleepFn)(uintptr_t)GetProcAddress(kernel, "Sleep") : 0;
    account_offsets = azimuth_offsets(account_host);
    if (!account_sleep || !account_offsets) {
        account_refuse("unsupported host: the launcher's session cannot set the profile's identity");
    }
    /* B1: wait for the handshake from the very first getter call, so none can see "no identity" early */
    account_ready = 0;
    int patched = account_patch_slot(account_offsets->account_xuid_slot, account_offsets->account_xuid_target,
                                     account_get_xuid, &account_xuid_original);
    for (unsigned i = 0; i < 3; ++i) {
        patched += account_patch_slot(account_offsets->account_info_slots[i], account_offsets->account_info_targets[i],
                                      account_info_hooks[i], &account_info_original[i]);
    }
    if (patched != 4) {
        account_refuse("LocalUser getters not where expected: the launcher's session cannot set the profile's identity");
    }

    account_ready = 0;
    if (!fi_launch_start(directory)) {
        account_ready = 1;
    }
}

/* OD-118 (P1): the launcher's Play offline (FI_LAUNCH=v1;offline) names the chosen local profile
   (offline_identity.c); the getters answer with it at once, and the save rows put it on Azimuth's main
   save User_9000000000000 (OD-239 8). Absent (a manual start, not this launcher's):
   Azimuth's own offline profile; invalid or not applicable: the game ends (B1, account_refuse). */
static int account_apply_offline(void) {
    wchar_t xuid[24], tag[24];
    DWORD nx = GetEnvironmentVariableW(L"FI_OFFLINE_XUID", xuid, ARRAY_COUNT(xuid));
    DWORD nt = GetEnvironmentVariableW(L"FI_OFFLINE_GAMERTAG", tag, ARRAY_COUNT(tag));
    unsigned long long value = 0;
    if (!nx && !nt) {
        return 0;
    }
    /* B1: the launcher named a profile; the game never runs as Azimuth's own player */
    if (!nx || nx >= ARRAY_COUNT(xuid) || !nt || nt >= ARRAY_COUNT(tag) || !fi_offline_identity(xuid, tag, &value)) {
        account_refuse("the launcher's offline profile is not valid");
    }
    /* OD-239: runtime start (fi_runtime_initialize, after the image was handed over), before the getters exist */
    account_offline_azimuth_save();
    account_host = (unsigned char *)GetModuleHandleW(NULL);
    account_offsets = azimuth_offsets(account_host);
    if (!account_offsets) {
        account_refuse("unsupported host: the launcher's offline profile cannot be set");
    }
    int patched = account_patch_slot(account_offsets->account_xuid_slot, account_offsets->account_xuid_target,
                                     account_get_xuid, &account_xuid_original);
    for (unsigned i = 0; i < 3; ++i) {
        patched += account_patch_slot(account_offsets->account_info_slots[i], account_offsets->account_info_targets[i],
                                      account_info_hooks[i], &account_info_original[i]);
    }
    if (patched != 4) {
        account_refuse("LocalUser getters not where expected: the launcher's offline profile cannot be set");
    }
    memory_copy(account_xuid, xuid, (wide_len(xuid) + 1) * sizeof(wchar_t));
    memory_copy(account_gamertag, tag, (wide_len(tag) + 1) * sizeof(wchar_t));
    account_active = 1;
    account_ready = 1; /* nothing to wait for: the identity is known before the game asks */
    char ascii[32];
    wide_to_ascii(account_gamertag, ascii, sizeof(ascii));
    account_log("playing offline as ", ascii);
    return 1;
}

static void account_apply(const wchar_t *directory) {
    if (fi_cfg()->launch == FI_LAUNCH_OFFLINE) {
        fi_launch_offline_overlay(); /* OD-118: the overlay of the launcher's Play offline, if it named one */
        if (account_apply_offline()) {
            return;
        }
    }
    if (fi_launch_protocol()) {
        account_apply_launch(directory);
        return;
    }
    /* W12: a start without the launcher (no usable data\forzamp\online.ini, whatever [hook] NetMode and Server say) has no
       identity of the hook's: the game plays Azimuth's own offline profile, and nothing of the account goes online. */
    (void)directory;
    log_append("ACCOUNT: no launcher session: the game plays offline (online only through Infinity Launcher's online.ini).\r\n");
}

void azimuth_apply_account(const wchar_t *directory) {
    account_apply(directory);
}
