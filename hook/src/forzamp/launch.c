/* ForzaMP hook, GPL-3.0-or-later (see LICENSE). */
/* The launcher's session (FI_LAUNCH=v1;pipe=<nonce>): ONLINE_OFFLINE.md section 3, launcher
   ORCHESTRATOR.md section 5, HOOK_MIGRATION.md section 4.

   forzamp.exe creates \\.\pipe\ForzaMP-<nonce> (first instance, current user only, remote
   clients refused) and starts azimuth.exe with FI_LAUNCH in its environment. cfg.c classifies the
   value at DLL_PROCESS_ATTACH (no I/O there); account.c starts launch_thread instead of the Beta
   account thread, and the game's identity getters wait for it (at most 5 s). The thread:
   1. WaitNamedPipeW (5 s), CreateFileW (read/write, no sharing, SQOS identification), and
      checks that the pipe's server is the process that started the game
      (GetNamedPipeServerProcessId against the parent pid that Toolhelp32 reports for this
      process): another process holding the name gets nothing;
   2. writes Hello{1, pid, MOD_VERSION} and reads one frame, Ticket or Refused, within 5 s.
   Every failure plays offline, as without the launcher, and diagnostics record why.

   Frames (fi_launcher_core::session::Frame, golden bytes in session.rs): u32 LE length of type +
   payload (at most 65536), u8 type, payload; strings and blobs are u16 LE length + bytes. One
   static buffer holds a frame; nothing here uses the heap. Kernel32 only: the pipe and Toolhelp32
   functions are looked up with GetProcAddress (as account.c does), the rest is in kernel32.def.

   4.0 (FI_V4, the ForzaMP launcher's docs/HOOK.md 3.1, step H2): none of the above is built. No pipe client, no
   frames in or out, no launch ticket v1, no LocalTicket (PASETO) or CustomTrust, no production-host allowlist, no
   relay frames (0x16-0x1e) and no FreeRoamNeed handshake; the session is the launcher's seat answer (the 4.0 block
   below). Every caller that would queue a frame still runs: the frame is logged once per type and not sent
   (launch_v4_unsent), until a later step reports it through the launcher's local API (lapi.c). */
#include "forzamp.h"
#include "overlay_host.h"
#include "freeroam/session_ready.h"
#include "game_state.h"
#include "../core/logging.h"
#include "../core/support.h"
#include "../core/sha256.h"
#include <tlhelp32.h>

#define LAUNCH_PROTOCOL 1u
#define LAUNCH_MAX_FRAME 65536u   /* type + payload: session::MAX_FRAME */
#define LAUNCH_MAX_CLAIMS 4096u   /* longer claims are refused (HOOK_MIGRATION.md section 4) */
#define LAUNCH_MAX_TOKEN 1024u    /* a PASETO v4.public session token is about 400 bytes */
#define LAUNCH_PIPE_WAIT_MS 5000u
#define LAUNCH_FRAME_WAIT_MS 5000u
#define LAUNCH_MAX_LIFETIME 900u     /* exp - iat (fi_auth::ticket::MAX_LIFETIME_SECS) */
#define LAUNCH_MAX_SKEW 86400u       /* the PC clock may be off by a day (dual boot) */
#define LAUNCH_REFRESH_MS 120000u    /* RefreshRequest when the token has less than 2 minutes */
#define LAUNCH_READ_POLL_MS 100u     /* the reader loop's wait for a frame between its other work */
#define LAUNCH_OUTBOX 65536u
#define LAUNCH_WRITE_WAIT_MS 2000u /* backpressure must not strand a token or a suspend frame */
#define LAUNCH_EXIT_RELAUNCH 0x46490001u /* fi_launcher_core::launch::EXIT_RELAUNCH ("FI" 1) */

enum {
    FRAME_HELLO = 0x01,
    FRAME_TICKET = 0x02,
    FRAME_REFRESH_REQUEST = 0x03,
    FRAME_TOKEN = 0x04,
    FRAME_NOTICE = 0x05,
    FRAME_RELAUNCH_REQUEST = 0x06,
    FRAME_BYE = 0x07,
    FRAME_REFUSED = 0x08,
    FRAME_EVENT = 0x09,
    FRAME_CAPTURE = 0x13,
    FRAME_OVERLAY = 0x14,
    FRAME_ONLINE_SUSPEND = 0x15,
    FRAME_RELAY_CONTEXT = 0x16,
    /* 0x1b ModsReport is retired with the native mod runtime (OD-246: every mod loads through ExtraOptions) */
    FRAME_CUSTOM_TRUST = 0x1c,
    /* CR-S57, back for player-hosted lobbies (OD-253 CR-L54, DEDICATED_SERVER.md 5.1; OD-208 had retired them) */
    FRAME_RELAY_LEG = 0x1d,      /* launcher -> hook: the joiner's relay leg (proxy.c) */
    FRAME_RELAY_FALLBACK = 0x1e, /* hook -> launcher: {grant[16], u8 state 1-4} */
    /* 0x1f FreeRoamNeed and 0x20 FreeRoamReady are retired (W1): 4.0's server places a seatless ticket itself and the hook
       asks the launcher's seat right after it (fi_launch_seat_watch) */
    FRAME_PROGRESS = 0x21,        /* hook -> launcher, CR-L41.3: {u32 level, u64 credits} */
    FRAME_CAR = 0x22,             /* hook -> launcher, CR-L41.3: {i32 carKey} */
    FRAME_FOLLOW_HOST = 0x23,     /* launcher -> hook, OD-151: {u8 lobby type 1-2, u8 public 0-1}, the move (follow.c) */
    FRAME_CANCEL_MATCHMAKING = 0x24, /* launcher -> hook: {} (the launcher gave up on its seat; follow.c) */
    FRAME_WATCH = 0x25,           /* launcher -> hook, AC-2: the Hardcore world's watch rules, version 0 clears (watch.c) */
    FRAME_OBSERVED = 0x26,        /* hook -> launcher, AC-2: one ended episode of another player's car (watch.c) */
    FRAME_PLAYER_PARTS = 0x27,    /* hook -> launcher, NR-6: another player's model and part rows (watch.c) */
    /* 0x28 PrivateSession is retired with the held private create (W1: 4.0 forwards that write, CR-S174) */
    FRAME_INVITE_FRIENDS = 0x29,  /* hook -> launcher, T-L4: {} the game's Invite friends (SystemUI slot 9), completed here */
    /* 0x2a SessionReady and 0x2b SessionReadyResult are retired: 4.0's lobby intent names the session (FiGameOps lobby_intent) */
    FRAME_LOCAL_TICKET = 0x2c,    /* launcher -> hook, OD-253 CR-S119: {str server, str token}, the launch ticket v2 */
};
/* CR-L41.3 Car: a key goes out once it has stayed the same this long (the game replaces the car
   object on a change), and two Car frames are at least LAUNCH_CAR_MIN_MS apart. */
#ifndef LAUNCH_CAR_STABLE_MS
#define LAUNCH_CAR_STABLE_MS 1000u
#endif
#ifndef LAUNCH_CAR_MIN_MS
#define LAUNCH_CAR_MIN_MS 5000u
#endif
/* Capture.what 7 (CR-S57, back with OD-253 CR-L54): this hook's joiner proxy speaks the relay fallback
   (RelayLeg and RelayFallback); sent once with ok=1 at every handshake. */
#define LAUNCH_CAPTURE_RELAY_JOINER 7u
/* Capture.what 8 to 11, 13 and 14: what a game itself takes (game_profile.h FI_CAPTURE_*, its row's launcher_captures). */
/* T-L6 (OD-204, WORLDS_OFFICIAL 12.2): Capture{12, 1}, "this hook knows the game's private session create". 4.0 never holds
   that write (the server makes the private lobby from it, CR-S174); the capability is still reported with the others. */
#define LAUNCH_CAPTURE_PRIVATE_CREATE 12u
/* FollowHost's flags (FI_CAPTURE_FOLLOW_MOVE): an accepted invite's move. */
#define LAUNCH_FOLLOW_MOVE 1u
/* fi_launch_private_kind's answer (T-L6): a private free roam created in the game's own menu. */
#define LAUNCH_KIND_PRIVATE_FREE_ROAM 3u

/* CustomTrust (0x1c, CR-L39): a custom server the player chose publishes its own launch-ticket keys
   (/launcher/v1/info trust, pinned by the launcher per realm). The launcher sends them right before
   the Ticket, over this already authenticated pipe; with them the ticket verifies only against these
   keys and may name a plain http game server on any host, never an official one. Without the frame
   nothing changes: the compiled keys and the exact official servers. */

/* Where the session stands (launch_state). */
enum { LAUNCH_IDLE, LAUNCH_WAITING, LAUNCH_ONLINE, LAUNCH_OFFLINE, LAUNCH_LATE };
/* Why this launcher session is offline (launch_why), for diagnostics. */
enum {
    LAUNCH_WHY_NONE,
    LAUNCH_WHY_NO_PIPE,   /* no pipe, or it did not answer in time */
    LAUNCH_WHY_PID,       /* the pipe's server is not the process that started the game */
    LAUNCH_WHY_REFUSED,   /* the launcher refused this start */
    LAUNCH_WHY_TICKET,    /* the ticket does not check out */
    LAUNCH_WHY_PROTOCOL,  /* a frame this protocol does not allow */
    LAUNCH_WHY_LATE,      /* the game asked who plays before the launcher answered */
};

/* 4.0: of Kernel32's looked-up functions only the clock is used (no pipe, no Toolhelp32) */
typedef void(WINAPI *GetSystemTimeAsFileTimeFn)(LPFILETIME);
static struct {
    GetSystemTimeAsFileTimeFn system_time;
} launch_api;

static volatile LONG launch_state;
static volatile LONG launch_why;
/* The session token for game traffic (X-Fi-Session) and when it expires (GetTickCount64 ms, so
   a clock change during play moves nothing). launch_lock guards both. */
static SRWLOCK launch_lock = SRWLOCK_INIT;
static char launch_token[LAUNCH_MAX_TOKEN + 1];
static unsigned long long launch_deadline_ms;
/* The server's clock minus this PC's, when this PC's is far off (from the ticket's iat). */
static long long launch_clock_offset;
static unsigned long long launch_proof_epoch, launch_proof_tick;
static SRWLOCK launch_proof_clock_lock=SRWLOCK_INIT;
unsigned long long fi_launch_server_unix(void) {
    AcquireSRWLockShared(&launch_proof_clock_lock);
    unsigned long long now=launch_proof_epoch ? launch_proof_epoch + (GetTickCount64()-launch_proof_tick)/1000u : 0;
    ReleaseSRWLockShared(&launch_proof_clock_lock);return now;
}
static volatile LONG launch_ended;      /* the game plane refused the session twice: offline */
static volatile LONG launch_suspended;  /* terminal: no token or networking can resume */
static volatile LONG launch_refused_401; /* 401s since the last token */
static volatile LONG launch_refresh_wanted;
static volatile LONG launch_refresh_sent;  /* a RefreshRequest went for the current token */
static wchar_t launch_bin[PATH_CAPACITY];

/* ------------------------------------------------------------------ text */

static void launch_text_add(char *out, size_t cap, const char *text) {
    size_t n = text_length(out);
    while (text && *text && n + 1 < cap) {
        out[n++] = *text++;
    }
    out[n] = 0;
}

static void launch_number(char *out, size_t cap, unsigned long long value) {
    char digits[24];
    int n = 0;
    do {
        digits[n++] = (char)('0' + value % 10);
        value /= 10;
    } while (value);
    char text[24];
    for (int i = 0; i < n; ++i) {
        text[i] = digits[n - 1 - i];
    }
    text[n] = 0;
    launch_text_add(out, cap, text);
}

/* "LAUNCH: <text><number><tail>\r\n" (number left out when `with_number` is 0). */
static void launch_log(const char *text, int with_number, unsigned long long number, const char *tail) {
    char line[400];
    line[0] = 0;
    launch_text_add(line, sizeof(line), "LAUNCH: ");
    launch_text_add(line, sizeof(line), text);
    if (with_number) {
        launch_number(line, sizeof(line), number);
    }
    launch_text_add(line, sizeof(line), tail);
    launch_text_add(line, sizeof(line), "\r\n");
    log_append(line);
}

/* ----------------------------------------------------------------- state */

int fi_launch_protocol(void) {
    return fi_cfg()->launch == FI_LAUNCH_PROTOCOL;
}

/* M1 DEV (OD-254) and 4.0: the start's game id (X-Fi-Game) and its lobby seat's udpEndpoint (the M1 DEV block below). */
static char launch_dev_game[16];
static char launch_dev_endpoint_text[80];
static char launch_dev_candidates_text[512];
static SRWLOCK launch_dev_lock = SRWLOCK_INIT;
int fi_launch_dev(void) {
    return fi_cfg()->launch_dev != 0;
}
int fi_launch_v4(void) {
    return fi_cfg()->launch_dev == FI_SEAT_V4;
}
/* H8: the lobbyId of the lobby seat now applied ("" none), under launch_dev_lock; the launch thread asks the seat at once while
   launch_v4_seat_now is set (a lobby move). */
static char launch_v4_seat_lobby[40];
static volatile LONG launch_v4_seat_now;
/* A3 (POST /local/v1/game/state, game_state.h): FM5's screen and lobby kind as its watch rows last reported them (Event 9 and 10;
   -1 none yet), the tick of the game's last momatch request, and the lobby seat's kind ("open", "private"; under launch_dev_lock). */
static volatile LONG launch_v4_game_screen = -1, launch_v4_game_lobby = -1;
static volatile LONG64 launch_v4_momatch_at;
static char launch_v4_seat_kind[8];
void fi_launch_v4_momatch(void) { InterlockedExchange64(&launch_v4_momatch_at, (LONG64)GetTickCount64()); }

int fi_launch_suspended(void) {
    return launch_suspended != 0;
}

/* Identity stays pinned for local saves. Only online authority and networking are discarded.
   Latch before cleanup so an in-flight join or worker can never reopen the session. */
static void launch_suspend(unsigned reason) {
    if (InterlockedExchange(&launch_suspended, 1)) return;
    AcquireSRWLockExclusive(&launch_proof_clock_lock);launch_proof_epoch=launch_proof_tick=0;ReleaseSRWLockExclusive(&launch_proof_clock_lock);
    InterlockedExchange(&launch_ended, 1);
    AcquireSRWLockExclusive(&launch_lock);
    for (size_t i = 0; i < sizeof(launch_token); ++i) ((volatile char *)launch_token)[i] = 0;
    launch_deadline_ms = 0;
    launch_clock_offset = 0;
    ReleaseSRWLockExclusive(&launch_lock);
    InterlockedExchange(&launch_refresh_wanted, 0);
    InterlockedExchange(&launch_refresh_sent, 1);
    azimuth_freeroam_suspend();
    fi_udp_context_clear();
    if (fi_game_ops()->session_ended) fi_game_ops()->session_ended();
    azimuth_proxy_stop();
    azimuth_world_lan_left();
    azimuth_world_launcher_host(0);
    launch_log("online suspended for this process (reason ", 1, reason, "); local play continues.");
}

static unsigned long long launch_token_left_ms(void);
static void launch_check_expiry(void) {
    if (launch_state == LAUNCH_ONLINE && !fi_launch_suspended() && !launch_token_left_ms()) launch_suspend(3);
}

/* Offline for the rest of this session (once the handshake failed). */
static void launch_fail(int why) {
    InterlockedExchange(&launch_why, why);
    InterlockedCompareExchange(&launch_state, LAUNCH_OFFLINE, LAUNCH_WAITING);
}

static int launch_resolve(void) {
    HMODULE kernel = GetModuleHandleW(L"kernel32.dll");
    if (!kernel) {
        return 0;
    }
    launch_api.system_time = (GetSystemTimeAsFileTimeFn)(uintptr_t)GetProcAddress(kernel, "GetSystemTimeAsFileTime");
    return launch_api.system_time != 0;
}

/* 4.0: a frame the launcher would have got over the pipe. There is no pipe: it is not sent, and the first one of each
   type is logged (its FRAME_* number, in decimal). Later steps (H7, H8) send what the launcher still needs through its
   local API (lapi.c). 0, as a launch_queue that had no room. */
static volatile LONG64 launch_v4_unsent_types;
static int launch_v4_unsent(unsigned type) {
    LONG64 bit = (LONG64)1 << (type & 63u);
    if (!(InterlockedOr64(&launch_v4_unsent_types, bit) & bit)) {
        launch_log("4.0: no launcher pipe: frame type ", 1, type,
                   " is not sent (logged once per type; the launcher's local API takes its place in a later step).");
    }
    return 0;
}
#define launch_queue_frame(type, payload, size) ((void)(payload), (void)(size), launch_v4_unsent(type))


/* ------------------------------------------------------- Discord presence */
/* CR-L41.3 (DISCORD_PRESENCE.md 2): what the launcher's presence shows from the game. Both go out
   only in a live launcher session and only when they changed since the last one queued. The
   values never reach the log (counts only). launch_presence_lock guards the state below. */
static SRWLOCK launch_presence_lock = SRWLOCK_INIT;
static int launch_progress_have;
static unsigned launch_progress_level;
static unsigned long long launch_progress_credits;
static unsigned launch_progress_count;
static int launch_car_seen_have, launch_car_sent_have, launch_car_seen_key, launch_car_sent_key;
static unsigned long long launch_car_seen_at, launch_car_sent_at;
static unsigned launch_car_count;

static void launch_le_bytes(unsigned char *out, unsigned long long value, unsigned size) {
    for (unsigned i = 0; i < size; ++i) out[i] = (unsigned char)(value >> (8 * i));
}

/* Progress (0x21): {u32 LE level, u64 LE credits}, after an UpdateAll this hook lets through
   (progress.c). 1 queued, 0 not live, unchanged or no room. */
int fi_launch_progress(unsigned level, unsigned long long credits) {
    if (!fi_launch_live()) return 0;
    unsigned char payload[12];
    launch_le_bytes(payload, level, 4);
    launch_le_bytes(payload + 4, credits, 8);
    AcquireSRWLockExclusive(&launch_presence_lock);
    int send = (!launch_progress_have || launch_progress_level != level || launch_progress_credits != credits) &&
               launch_queue_frame(FRAME_PROGRESS, payload, sizeof(payload));
    if (send) {
        launch_progress_have = 1;
        launch_progress_level = level;
        launch_progress_credits = credits;
        ++launch_progress_count;
    }
    unsigned count = launch_progress_count;
    ReleaseSRWLockExclusive(&launch_presence_lock);
    if (send) launch_log("presence: Progress queued (", 1, count, " this session).");
    return send;
}

/* Car (0x22): {i32 LE carKey}, the key raw from current+0x40 (Data_Car.Id x 1000; the launcher
   maps it to the car's name). Called with every readiness sample's key (game_ready.c, main thread,
   every 250 ms; `now_ms` GetTickCount64). A key <= 0 (not read) sends nothing and leaves the last
   one as it was. A key goes out once it held for LAUNCH_CAR_STABLE_MS, differs from the last one
   queued, and LAUNCH_CAR_MIN_MS passed since the previous Car. */
int fi_launch_car(int key, unsigned long long now_ms) {
    if (key <= 0) return 0;
    AcquireSRWLockExclusive(&launch_presence_lock);
    if (!launch_car_seen_have || key != launch_car_seen_key) {
        launch_car_seen_have = 1;
        launch_car_seen_key = key;
        launch_car_seen_at = now_ms;
    }
    int send = (!launch_car_sent_have || key != launch_car_sent_key) && now_ms - launch_car_seen_at >= LAUNCH_CAR_STABLE_MS &&
               (!launch_car_sent_have || now_ms - launch_car_sent_at >= LAUNCH_CAR_MIN_MS);
    if (send) {
        unsigned char payload[4];
        launch_le_bytes(payload, (unsigned)key, 4);
        send = fi_launch_live() && launch_queue_frame(FRAME_CAR, payload, sizeof(payload));
    }
    if (send) {
        launch_car_sent_have = 1;
        launch_car_sent_key = key;
        launch_car_sent_at = now_ms;
        ++launch_car_count;
    }
    unsigned count = launch_car_count;
    ReleaseSRWLockExclusive(&launch_presence_lock);
    if (send) launch_log("presence: Car queued (", 1, count, " this session).");
    return send;
}
/* Observed (0x26, AC-2): {u8 layout, u64 LE xuid, u8 kind 1 speed | 2 climb | 3 jump | 4 clock, u32 LE value
   (milli-km/h, mm or the clock ratio x 1000), u32 LE sustain ms (speed and climb only), u32 LE rules
   version, u8 peer index}; layout 1, or (NR-5, `per_car`: after a Watch with flags bit 2) layout 2 with
   {u32 LE held milli-km/h (speed only, at most the value; else 0), u32 LE car ordinal (speed only, at
   most 1e6; 0xFFFFFFFF unknown)} appended. Only in a live session (watch.c measures only after the
   launcher's Watch); the identity never reaches the log. 1 queued. */
int fi_launch_peer_observation(unsigned long long xuid, unsigned kind, unsigned value, unsigned sustain_ms, unsigned rules_version,
                               unsigned peer_index, int per_car, unsigned held, unsigned car) {
    if (!fi_launch_live() || fi_launch_suspended() || !xuid || kind < 1 || kind > 4 || !rules_version || !peer_index || peer_index > 254) return 0;
    if (kind > 2) sustain_ms = 0;
    if (kind != 1 || held > value) held = 0;
    if (kind != 1 || car > 1000000u) car = 0xffffffffu;
    unsigned char payload[31];
    payload[0] = per_car ? 2 : 1;
    launch_le_bytes(payload + 1, xuid, 8);
    payload[9] = (unsigned char)kind;
    launch_le_bytes(payload + 10, value, 4);
    launch_le_bytes(payload + 14, sustain_ms, 4);
    launch_le_bytes(payload + 18, rules_version, 4);
    payload[22] = (unsigned char)peer_index;
    launch_le_bytes(payload + 23, held, 4);
    launch_le_bytes(payload + 27, car, 4);
    return launch_queue_frame(FRAME_OBSERVED, payload, per_car ? 31u : 23u);
}
/* PlayerParts (0x27, NR-6): {u8 1, u64 LE xuid, u8 peer index, u8 flags (bit 0 model, bit 1 parts, bit 2 a
   new object), u32 LE model, 43 x u32 LE part rows}; an absent value is 0. Only in a live session (watch.c
   reads parts only after a Watch asking for them). 1 queued. */
int fi_launch_player_parts(unsigned long long xuid, unsigned peer_index, unsigned flags, unsigned model, const unsigned *parts) {
    if (!fi_launch_live() || fi_launch_suspended() || !xuid || !peer_index || peer_index > 254 || !flags || (flags & ~7u) || !parts) return 0;
    unsigned char payload[15 + 4 * 43];
    payload[0] = 1;
    launch_le_bytes(payload + 1, xuid, 8);
    payload[9] = (unsigned char)peer_index;
    payload[10] = (unsigned char)flags;
    launch_le_bytes(payload + 11, (flags & 1u) ? model : 0u, 4);
    for (unsigned i = 0; i < 43u; ++i) launch_le_bytes(payload + 15 + 4 * i, (flags & 2u) ? parts[i] : 0u, 4);
    return launch_queue_frame(FRAME_PLAYER_PARTS, payload, sizeof(payload));
}
/* 4.0: the proxy's UDP diagnostics (frame 0x1a) have no pipe; its "PROXY: UDP final" line stays in forzamp.log */
int fi_launch_udp_diagnostic(const unsigned char *payload,size_t size) {
    (void)payload;(void)size;
    return fi_launch_live() ? launch_v4_unsent(0x1a) : 0;
}

/* Event{kind, detail}; kind 2 is reserved legacy, kind 6 carries overlay notices. */
void fi_launch_event(unsigned kind, const char *detail) {
    unsigned char payload[260];
    size_t n = detail ? text_length(detail) : 0;
    if ((kind == FI_EVENT_SCREEN || kind == FI_EVENT_LOBBY_KIND) && n && n <= 3) { /* A3: the decimal 0..255 of the watch rows */
        LONG value = 0;
        for (size_t i = 0; i < n && value >= 0; ++i) value = detail[i] >= '0' && detail[i] <= '9' ? value * 10 + (detail[i] - '0') : -1;
        if (value >= 0) InterlockedExchange(kind == FI_EVENT_SCREEN ? &launch_v4_game_screen : &launch_v4_game_lobby, value);
    }
    if (!fi_launch_protocol() || n > sizeof(payload) - 3 || (fi_launch_suspended() && (kind == 3 || kind == 5))) {
        return;
    }
    payload[0] = (unsigned char)kind;
    payload[1] = (unsigned char)n;
    payload[2] = (unsigned char)(n >> 8);
    memory_copy(payload + 3, detail, n);
    launch_queue_frame(FRAME_EVENT, payload, n + 3);
}

/* Event 6's detail into `out` (at least 253 bytes): "<level>|<text>", the text cut at 250 bytes,
   never inside a UTF-8 sequence; its length, 0 for no text. */
static size_t launch_notice_detail(unsigned level, const char *utf8, char *out) {
    size_t n = utf8 ? text_length(utf8) : 0;
    if (!n) {
        return 0;
    }
    if (n > 250) {
        n = 250;
        while (n > 0 && ((unsigned char)utf8[n] & 0xc0u) == 0x80u) {
            --n; /* utf8[n] continues a sequence: cut before the sequence's first byte */
        }
    }
    out[0] = (char)('0' + (level > FI_NOTICE_ERROR ? FI_NOTICE_ERROR : level));
    out[1] = '|';
    memory_copy(out + 2, utf8, n);
    out[n + 2] = 0;
    return n + 2;
}

void fi_launch_notice(unsigned level, const char *utf8) {
    char detail[256];
    if (launch_notice_detail(level, utf8, detail)) {
        fi_launch_event(FI_EVENT_NOTICE, detail);
    }
}

/* Capture{what, ok} (1 the DXGI queue and swapchain, 4 the overlay's load; ORCHESTRATOR.md 6). */
void fi_launch_capture(unsigned what, int ok) {
    unsigned char payload[2] = {(unsigned char)what, (unsigned char)(ok != 0)};
    if (fi_launch_protocol()) {
        launch_queue_frame(FRAME_CAPTURE, payload, sizeof(payload));
    }
}

/* ------------------------------------------------------- free roam online */
/* The game's own matchmaking tickets (its row's hoppers: FREE ROAM ONLINE, a car meet, an online Road Trip). Under the 3.x
   pipe the ticket waited here for the launcher's FreeRoamNeed/FreeRoamReady handshake; 4.0 has no such frame: the server
   places a seatless caller itself (LOBBY_API.md 6), and the seat that gives reaches the hook through the launcher's seat
   answer, which is asked every second for a while right after the ticket's answer (fi_launch_seat_watch, below). */
static wchar_t launch_lower(wchar_t c) {
    return c >= L'A' && c <= L'Z' ? (wchar_t)(c + 32) : c;
}

/* `text` starts with `prefix` (ASCII, lower case), ignoring case. */
static int launch_wide_starts(const wchar_t *text, const wchar_t *prefix) {
    for (; *prefix; ++text, ++prefix) {
        if (launch_lower(*text) != *prefix) return 0;
    }
    return 1;
}

/* The game's POST to momatch.xboxlive.com .../hoppers/<name> of one of its row's hoppers (FI_HOPPER_*: FH2's FreeRoam_qos
   1, CarMeet_qos 2, RoadTrip_qos 3), case-insensitive; 0 for their /tickets sub-paths and every other
   hopper. A car meet or an online Road Trip entered outside a lobby needs a world first, like FREE ROAM
   ONLINE: its ticket goes to the world the player is seated in or hosts, whose car meet or Road Trip
   the world server keeps. */
static int launch_hopper_at(const wchar_t *at, const wchar_t *hopper, size_t length) {
    if (!launch_wide_starts(at, hopper)) return 0;
    const wchar_t *end = at + length;
    if (*end == L'/') ++end;
    return !*end || *end == L'?' || *end == L'#';
}

int fi_launch_free_roam_request(const wchar_t *method, const wchar_t *url) {
    static const wchar_t host[] = L"momatch.xboxlive.com", hoppers[] = L"/hoppers/";
    const FiGameProfile *game = fi_game_profile();
    if (!method || !url || !launch_wide_starts(method, L"post") || method[4]) return 0;
    const wchar_t *at = url;
    if (launch_wide_starts(at, L"https://")) at += 8;
    else if (launch_wide_starts(at, L"http://")) at += 7;
    else return 0;
    if (!launch_wide_starts(at, host)) return 0;
    at += sizeof(host) / sizeof(host[0]) - 1;
    if (*at == L':') {
        while (*++at >= L'0' && *at <= L'9') {}
    }
    if (*at != L'/') return 0;
    for (; *at && *at != L'?' && *at != L'#'; ++at) {
        if (!launch_wide_starts(at, hoppers)) continue;
        for (unsigned kind = FI_HOPPER_FREE_ROAM; kind <= FI_HOPPER_KINDS; ++kind) {
            const wchar_t *name = game->hoppers[kind - 1];
            size_t length = 0;
            while (name && name[length]) ++length;
            if (length && launch_hopper_at(at + ARRAY_COUNT(hoppers) - 1, name, length)) return (int)kind;
        }
    }
    return 0;
}

/* T34 (OD-182): the seat a lobby kind's last FreeRoamNeed handshake left. 4.0 asks the launcher no such thing: always -1
   (unknown), so the ticket guard passes every "found" answer (ticket_guard.c), and fi_launch_seat_ask has nothing to ask. */
int fi_launch_seat(unsigned kind) {
    (void)kind;
    return -1;
}

int fi_launch_seat_ask(unsigned kind, volatile LONG *aborted) {
    (void)kind;
    (void)aborted;
    return -1;
}

/* --------------------------------------------------------- private create */
/* T-L6 (OD-204, WORLDS_OFFICIAL 12.2, MATCHMAKING_API 2.10). A private free roam created in the game's own menu writes a new
   session (T-R2, 12.8a: PUT sessiondirectory .../sessionTemplates/<t>/sessions/<new guid>, constants.custom.hopperId 2 and
   gameServerPlatform, no momatch) and then joins the server that session names. Under the 3.x pipe the net worker held
   that PUT until the launcher had the player's private lobby (FreeRoamNeed kind 3). 4.0 (CR-S174) forwards it as it is:
   the server makes the private lobby and its seat from the write itself, and the launcher learns the seat from its
   roster. The predicate below only names such a write in the log, once. */

#define LAUNCH_SESSION_TEXT 128u
static SRWLOCK launch_private_lock = SRWLOCK_INIT; /* guards launch_join_session (session ready, below) */

static int launch_session_char(wchar_t c) {
    return (c >= L'a' && c <= L'z') || (c >= L'A' && c <= L'Z') || (c >= L'0' && c <= L'9') || c == L'-' || c == L'_' ||
           c == L'.';
}

/* One path segment at `*at` (`[A-Za-z0-9._-]{1,128}`) into `out`, lower-cased when `lower`; `*at` moves past it. */
static int launch_session_segment(const wchar_t **at, char *out, int lower) {
    size_t n = 0;
    for (; launch_session_char(**at); ++*at) {
        if (n >= LAUNCH_SESSION_TEXT) return 0;
        wchar_t c = lower ? launch_lower(**at) : **at;
        out[n++] = (char)c;
    }
    out[n] = 0;
    return n != 0;
}

/* The key `"key"` (exact case) as a JSON member name in the request body: the quoted text followed by optional blanks and
   ':'. Points just past the ':' (0 when absent). */
static const unsigned char *launch_body_member(const unsigned char *body, size_t size, const char *key) {
    size_t k = text_length(key);
    for (size_t i = 0; body && i + k + 2 <= size; ++i) {
        if (body[i] != '"' || body[i + k + 1] != '"') continue;
        size_t j = 0;
        while (j < k && body[i + 1 + j] == (unsigned char)key[j]) ++j;
        if (j != k) continue;
        size_t at = i + k + 2;
        while (at < size && (body[at] == ' ' || body[at] == '\t' || body[at] == '\r' || body[at] == '\n')) ++at;
        if (at < size && body[at] == ':') return body + at + 1;
    }
    return 0;
}

/* WORLDS_OFFICIAL 12.2 item 1 (F2): the FreeRoamNeed kind of a private create (3 private free roam), 0 for anything else.
   All must hold: a PUT to sessiondirectory.xboxlive.com .../serviceconfigs/<scid>/sessionTemplates/<template>/sessions/<name>
   (the session itself: no member or other sub-path), a name without the fh2inf- prefix (every server-made group, invitation
   and move session has it, MATCHMAKING_API 3.8), and a body with "gameServerPlatform", hopperId 2 and no "matchmaking"
   (CreatedPrivateSession is not a trigger: T-R2 saw no such property in the body). Road Trip's marker is unknown (12.8a: a
   second attempt sent the same body), so this hook never derives kind 4 yet; another hopper is logged once and goes on as
   before. `ref` gets scid, template and name (as sent; the name also lower-cased in `lower_name`). */
typedef struct {
    char scid[LAUNCH_SESSION_TEXT + 1], template_name[LAUNCH_SESSION_TEXT + 1], name[LAUNCH_SESSION_TEXT + 1],
        lower_name[LAUNCH_SESSION_TEXT + 1];
} LaunchSessionRef;

/* The URL part alone: a PUT to the session itself (no sub-path), its parts into `ref`. */
static int launch_session_put(const wchar_t *method, const wchar_t *url, LaunchSessionRef *ref) {
    static const wchar_t host[] = L"sessiondirectory.xboxlive.com";
    if (!method || !url || !launch_wide_starts(method, L"put") || method[3]) return 0;
    const wchar_t *at = url;
    if (launch_wide_starts(at, L"https://")) at += 8;
    else if (launch_wide_starts(at, L"http://")) at += 7;
    else return 0;
    if (!launch_wide_starts(at, host)) return 0;
    at += sizeof(host) / sizeof(host[0]) - 1;
    if (*at == L':') {
        while (*++at >= L'0' && *at <= L'9') {}
    }
    char lower[LAUNCH_SESSION_TEXT + 1];
    if (!launch_wide_starts(at, L"/serviceconfigs/")) return 0;
    at += 16;
    if (!launch_session_segment(&at, ref->scid, 0) || !launch_wide_starts(at, L"/sessiontemplates/")) return 0;
    at += 18;
    if (!launch_session_segment(&at, ref->template_name, 0) || !launch_wide_starts(at, L"/sessions/")) return 0;
    at += 10;
    const wchar_t *name_at = at;
    if (!launch_session_segment(&at, ref->name, 0) || (*at && *at != L'?' && *at != L'#')) return 0;
    if (!launch_session_segment(&name_at, lower, 1)) return 0;
    memory_copy(ref->lower_name, lower, sizeof(lower));
    return 1;
}

static unsigned launch_private_kind(const wchar_t *method, const wchar_t *url, const unsigned char *body, size_t size,
                                    LaunchSessionRef *ref) {
    if (!launch_session_put(method, url, ref)) return 0;
    const char *lower = ref->lower_name;
    static const char server_made[] = FI_WIRE_FR_SESSION_PREFIX; /* a server-made session (group, invitation, move) */
    size_t prefix = 0;
    while (prefix < sizeof(server_made) - 1 && lower[prefix] == server_made[prefix]) ++prefix;
    if (prefix == sizeof(server_made) - 1) return 0;
    if (!launch_body_member(body, size, "gameServerPlatform") || launch_body_member(body, size, "matchmaking")) return 0;
    const unsigned char *hopper = launch_body_member(body, size, "hopperId");
    if (!hopper) return 0;
    int parsed;
    if (!fi_hopper_parse(hopper, body + size, &parsed)) return 0;
    /* FH2's private create says hopper 2, FM5's -1 (OD-206; the lobby spec's joiner needs -1) */
    if (parsed == fi_game_profile()->private_hopper) return LAUNCH_KIND_PRIVATE_FREE_ROAM;
    if (parsed < 0) return 0;
    unsigned value = (unsigned)parsed;
    static volatile LONG logged;
    if (!InterlockedExchange(&logged, 1)) {
        launch_log("PRIVATE CREATE: a private-looking session write with hopperId ", 1, value,
                   " is not a known private create (Road Trip's marker is open, T-R2); it goes on as before.");
    }
    return 0;
}

/* --------------------------------------------------------- session ready */
/* W7b (OD-206, CR-S99 2 item 4 and 4, lobby spec 11.3-11.4, route 1), 4.0 (H8, CR-S174): a lobby move a game carries out with
   its own GameSessionReady (FiGameOps lobby_intent) names the session it is about to join (FiIntent joining). The session's
   name is kept here: the joiner's own writes of that session (its member PUT, CR-S96 "added on first read or write") are
   another player's session, never a private create, and each is logged (OPEN, lobby spec 11.4: must it clear "reserved" or
   carry a member index?). The body itself is in forzamp-network.jsonl (net_capture). */
static char launch_join_session[LAUNCH_SESSION_TEXT + 1]; /* lower case, under launch_private_lock */
/* A write of the session a lobby move named (1: log it and forward it as it is). Never logs a XUID or a gamertag. */
static int launch_join_write(const wchar_t *method, const wchar_t *url, const unsigned char *body, size_t size) {
    LaunchSessionRef ref;
    if (!launch_join_session[0] || !launch_session_put(method, url, &ref)) return 0; /* no lobby move named a session */
    AcquireSRWLockShared(&launch_private_lock);
    int ours = launch_join_session[0] && text_equal_ignore_case(launch_join_session, ref.lower_name);
    ReleaseSRWLockShared(&launch_private_lock);
    if (!ours) return 0;
    char line[360];
    line[0] = 0;
    launch_text_add(line, sizeof(line), "JOIN SESSION: the game writes to the host's session ");
    launch_text_add(line, sizeof(line), ref.name);
    launch_text_add(line, sizeof(line), " (PUT, body ");
    launch_number(line, sizeof(line), size);
    launch_text_add(line, sizeof(line), " bytes; \"members\" ");
    launch_text_add(line, sizeof(line), launch_body_member(body, size, "members") ? "yes" : "no");
    launch_text_add(line, sizeof(line), ", \"me\" ");
    launch_text_add(line, sizeof(line), launch_body_member(body, size, "me") ? "yes" : "no");
    launch_text_add(line, sizeof(line), ", \"reserved\" ");
    launch_text_add(line, sizeof(line), launch_body_member(body, size, "reserved") ? "yes" : "no");
    launch_text_add(line, sizeof(line), ", \"index\" ");
    launch_text_add(line, sizeof(line), launch_body_member(body, size, "index") ? "yes" : "no");
    launch_text_add(line, sizeof(line), ", \"memberId\" ");
    launch_text_add(line, sizeof(line), launch_body_member(body, size, "memberId") ? "yes" : "no");
    launch_text_add(line, sizeof(line), "); forwarded (W7b; body in forzamp-network.jsonl).");
    launch_log(line, 0, 0, "");
    return 1;
}

void fi_launch_private_create(const wchar_t *method, const wchar_t *url, const unsigned char *body, size_t size) {
    if (!fi_launch_protocol()) return;
    if (launch_join_write(method, url, body, size)) return; /* W7b: the invited player's write of the host's session */
    LaunchSessionRef ref;
    if (!launch_private_kind(method, url, body, size, &ref)) return;
    static volatile LONG logged;
    if (!InterlockedExchange(&logged, 1)) {
        launch_log("PRIVATE CREATE: the game writes a new private session: forwarded as it is (the server makes the private "
                   "lobby and its seat from it, CR-S174).", 0, 0, "");
    }
}
/* T-L6 tests: the predicate alone (kind, 0 for none). */
unsigned fi_launch_private_kind(const wchar_t *method, const wchar_t *url, const unsigned char *body, size_t size) {
    LaunchSessionRef ref;
    return launch_private_kind(method, url, body, size, &ref);
}

/* T-L4 (OD-204, WORLDS_OFFICIAL 12.5): the game's Invite friends (ISystemUIStatics slot 9, freeroam.c). Azimuth's slot completes
   at once and shows nothing (T-R2, 12.8a), so the picker is the launcher's: behind the same capability as the private create (the
   launcher answered Capture{12, 1}) the call completes here and InviteFriends (0x29, no payload) asks the launcher, which opens
   the overlay's friend picker or says why not. Without that answer (an older launcher, or no private lobbies on its server) the
   slot is forwarded to Azimuth as before (0). 1: completed here (sent, or no live session to send it to). */
int fi_launch_invite_friends(void) {
    /* 4.0 (owner, 2026-11-24): the in-game overlay's Invite column (fi_overlay_v4_open, include/fi_overlay_v4.h), over the game; the
       call completes here, as 3.x completed it for the launcher's picker. Without an overlay that opens it now (none loaded, an
       older one, the launcher not answering its overlay page, no game frame yet) the slot goes to Azimuth as before. */
    typedef int32_t (*LaunchV4OpenFn)(uint32_t kind, const char *xuid, const char *gamertag);
    LaunchV4OpenFn open = (LaunchV4OpenFn)(uintptr_t)fi_launch_overlay_export("fi_overlay_v4_open");
    if (open && open(1u, 0, 0) == 1) {
        launch_log("4.0: INVITE FRIENDS: completed here; the in-game overlay opens its Invite column.", 0, 0, "");
        return 1;
    }
    launch_log(open ? "4.0: INVITE FRIENDS: the in-game overlay cannot open its Invite column now: the game's call goes to Azimuth as before."
                    : "4.0: INVITE FRIENDS: no in-game overlay with an Invite column: the game's call goes to Azimuth as before.",
               0, 0, "");
    return 0;
}

/* --------------------------------------------------------------- ticket */

/* The Ticket frame's parts (they point into launch_frame). */
typedef struct {
    const unsigned char *claims, *signature, *token;
    size_t claims_size, token_size;
    unsigned long long token_expires;
} LaunchTicket;


/* ----------------------------------------------------------------- claims */
/* The claims are one flat JSON object (fi_auth::ticket::TicketClaims: strings and integers;
   fields this hook does not know are skipped, whatever they hold). This reader walks the object
   member by member, so a key is only ever matched where a key stands, never inside a value. The
   signature is checked over the raw bytes before anything but `kid` is read. */

typedef struct {
    const char *at, *end;
} LaunchJson;

static void json_space(LaunchJson *j) {
    while (j->at < j->end && (*j->at == ' ' || *j->at == '\t' || *j->at == '\r' || *j->at == '\n')) {
        ++j->at;
    }
}

/* Past one string (at its opening quote): 1, or 0 when it does not end. */
static int json_skip_string(LaunchJson *j) {
    for (++j->at; j->at < j->end; ++j->at) {
        if (*j->at == '\\') {
            ++j->at;
        } else if (*j->at == '"') {
            ++j->at;
            return 1;
        }
    }
    return 0;
}

/* Past one value of any kind (nested objects and arrays by depth): 1, or 0 when malformed. */
static int json_skip_value(LaunchJson *j) {
    int depth = 0;
    json_space(j);
    do {
        if (j->at >= j->end) {
            return 0;
        }
        char c = *j->at;
        if (c == '"') {
            if (!json_skip_string(j)) {
                return 0;
            }
        } else if (c == '{' || c == '[') {
            ++depth;
            ++j->at;
        } else if (c == '}' || c == ']') {
            if (--depth < 0) {
                return 0;
            }
            ++j->at;
        } else {
            /* a number or a literal; inside a nested value also a separator or a space */
            const char *start = j->at;
            while (j->at < j->end && *j->at != ',' && *j->at != '}' && *j->at != ']' && *j->at != '"' &&
                   *j->at != '{' && *j->at != '[' && *j->at != ' ' && *j->at != '\t' && *j->at != '\r' &&
                   *j->at != '\n') {
                ++j->at;
            }
            if (j->at == start) {
                if (depth == 0) {
                    return 0;
                }
                ++j->at;
            }
        }
    } while (depth > 0);
    return 1;
}

/* The value of member `key` of the object `json` (`size` bytes): its first byte in `*value`
   and its extent in `*value_end` (a string: from the quote after the opening one to the closing
   one). 1 found, 0 absent or malformed. */
static int json_member(const char *json, size_t size, const char *key, const char **value, const char **value_end) {
    LaunchJson j = {json, json + size};
    size_t key_size = text_length(key);
    json_space(&j);
    if (j.at >= j.end || *j.at++ != '{') {
        return 0;
    }
    for (;;) {
        json_space(&j);
        if (j.at < j.end && *j.at == '}') {
            return 0;
        }
        if (j.at >= j.end || *j.at != '"') {
            return 0;
        }
        const char *name = j.at + 1;
        if (!json_skip_string(&j)) {
            return 0;
        }
        size_t name_size = (size_t)(j.at - 1 - name);
        json_space(&j);
        if (j.at >= j.end || *j.at++ != ':') {
            return 0;
        }
        json_space(&j);
        const char *start = j.at;
        if (!json_skip_value(&j)) {
            return 0;
        }
        if (name_size == key_size && memory_equal(name, key, key_size)) {
            *value = start;
            *value_end = j.at;
            return 1;
        }
        json_space(&j);
        if (j.at < j.end && *j.at == ',') {
            ++j.at;
            continue;
        }
        return 0;
    }
}

/* A string member without escapes (every claim this hook reads is plain ASCII or UTF-8 without
   quotes): its bytes in `*text`, its length in `*size`. */
static int json_text(const char *json, size_t size, const char *key, const char **text, size_t *length) {
    const char *value, *end;
    if (!json_member(json, size, key, &value, &end) || end - value < 2 || *value != '"' || end[-1] != '"') {
        return 0;
    }
    for (const char *p = value + 1; p < end - 1; ++p) {
        if (*p == '\\' || (unsigned char)*p < 0x20) {
            return 0;
        }
    }
    *text = value + 1;
    *length = (size_t)(end - value - 2);
    return 1;
}

/* An unsigned integer member (JSON number, digits only, below 2^64; the tickets, and 4.0's lobby intent seq). */
static int json_u64(const char *json, size_t size, const char *key, unsigned long long *out) {
    const char *value, *end;
    unsigned long long n = 0;
    if (!json_member(json, size, key, &value, &end) || value == end) {
        return 0;
    }
    for (const char *p = value; p < end; ++p) {
        if (*p < '0' || *p > '9' || n > (~0ull - (unsigned)(*p - '0')) / 10) {
            return 0;
        }
        n = n * 10 + (unsigned)(*p - '0');
    }
    *out = n;
    return 1;
}

static int launch_starts(const char *text, size_t size, const char *prefix) {
    size_t n = text_length(prefix);
    return size >= n && memory_equal(text, prefix, n);
}

static unsigned long long launch_unix_now(void) {
    FILETIME now;
    launch_api.system_time(&now);
    unsigned long long ticks = (unsigned long long)now.dwHighDateTime << 32 | now.dwLowDateTime;
    return ticks / 10000000ull - 11644473600ull;
}

/* What the ticket says, once it checked out. */
static struct {
    char xuid[24], gamertag[40], tier[16], server[256];
    unsigned long long iat, exp;
    int storm_island;
    int line; /* CR-S51: the session holds its save line (the server keeps this profile's cloud data) */
} launch_claims;

static int launch_copy(char *out, size_t cap, const char *text, size_t size) {
    if (!size || size >= cap) {
        return 0;
    }
    memory_copy(out, text, size);
    out[size] = 0;
    return 1;
}

/* 4.0: the production-host allowlist is not built (the M1 DEV start of a --dev --v4 build still refuses an official
   gameBase with launch_mentions_production). */


/* A custom server's game server (CR-L39, owner: "Plain http anywhere"): http:// or https://, a host of
   [A-Za-z0-9.-], an optional :port (1-65535), an optional trailing '/', nothing else; the shape
   azimuth_net_set_launch_server parses. */
static int launch_custom_server_ok(const char *text, size_t length) {
    size_t i = launch_starts(text, length, "https://") ? 8 : launch_starts(text, length, "http://") ? 7 : 0;
    if (!i) {
        return 0;
    }
    size_t host = i;
    while (i < length && ((text[i] >= 'a' && text[i] <= 'z') || (text[i] >= 'A' && text[i] <= 'Z') ||
                          (text[i] >= '0' && text[i] <= '9') || text[i] == '.' || text[i] == '-')) {
        ++i;
    }
    if (i == host) {
        return 0;
    }
    if (i < length && text[i] == ':') {
        size_t port_start = ++i;
        unsigned port = 0;
        while (i < length && text[i] >= '0' && text[i] <= '9' && i - port_start < 5) {
            port = port * 10u + (unsigned)(text[i] - '0');
            ++i;
        }
        if (i == port_start || !port || port > 65535u) {
            return 0;
        }
    }
    return i == length || (i + 1 == length && text[i] == '/');
}



/* The ticket's checks (ONLINE_OFFLINE.md 3.2, fi_launcher_core::session::verify_ticket): the
   strict Ed25519 signature under the key its kid names, v 1, this launch's nonce, a lifetime of
   at most 15 minutes, the PC clock within a day of it, an https:// server (a development build
   also takes http://127.0.0.1:). Then the identity it names. 1 when all hold. */

/* ------------------------------------------------------- launch ticket v2 */
/* OD-253 (LOCAL_SERVER.md section 5, CR-S119): the launcher mints the ticket itself for its own local server
   (fi-world). PASETO v4.public by a per-run Ed25519 key the launcher generated for this launch and handed over in
   the CustomTrust right before (its only key). LocalTicket (0x2c) = {str server, str token}: the server is
   http://127.0.0.1:<port> (fi-world binds the loopback only, section 1), the token goes out as X-Fi-Session.
   An anti-other-process token, never an identity (section 5a): fi-world is its verifier; the hook checks it
   too, so it presents exactly the registered gamertag and XUID the launcher named. Claims: exactly
   {v 2, sid, xuid, gt, game, aud "local", cdb "", iat, exp} (fi_protocol::local::LaunchTicketClaims, unknown
   claims refused), iat/exp wire instants with exp = iat + 86400. The C# LocalTicketVerifier makes the same
   checks; the shared vectors keep them equal. */
#define LAUNCH_LOCAL_TTL 86400ull     /* fi_protocol::local::TICKET_TTL_SECS */
#define LAUNCH_LOCAL_SKEW 300ull      /* the launcher and the hook share one clock: a minted iat is at most this ahead */
#define LAUNCH_LOCAL_GAMERTAG 15u     /* REGISTRY_API.md 2.1 NAME_MAX */

static int launch_local; /* this session's ticket is a launch ticket v2 (the local server) */


/* A wire instant "YYYY-MM-DDTHH:MM:SS.ffffffZ" (UTC, microseconds) as Unix seconds: 1, or 0 when malformed. */
static int launch_instant(const char *t, size_t length, unsigned long long *out) {
    static const char shape[] = "dddd-dd-ddTdd:dd:dd.ddddddZ";
    if (length != sizeof(shape) - 1) {
        return 0;
    }
    for (size_t i = 0; i < length; ++i) {
        if (shape[i] == 'd' ? t[i] < '0' || t[i] > '9' : t[i] != shape[i]) {
            return 0;
        }
    }
    unsigned year = 0, month = 0, day = 0, hour = 0, minute = 0, second = 0;
    for (int i = 0; i < 4; ++i) year = year * 10u + (unsigned)(t[i] - '0');
    month = (unsigned)(t[5] - '0') * 10u + (unsigned)(t[6] - '0');
    day = (unsigned)(t[8] - '0') * 10u + (unsigned)(t[9] - '0');
    hour = (unsigned)(t[11] - '0') * 10u + (unsigned)(t[12] - '0');
    minute = (unsigned)(t[14] - '0') * 10u + (unsigned)(t[15] - '0');
    second = (unsigned)(t[17] - '0') * 10u + (unsigned)(t[18] - '0');
    static const unsigned char days[12] = {31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31};
    int leap = (year % 4 == 0 && year % 100 != 0) || year % 400 == 0;
    if (year < 1970 || month < 1 || month > 12 || day < 1 || day > days[month - 1] + (month == 2 && leap) || hour > 23 ||
        minute > 59 || second > 59) {
        return 0;
    }
    /* days from the civil date (H. Hinnant's algorithm), year >= 1970 so every term stays unsigned */
    unsigned y = month <= 2 ? year - 1 : year, era = y / 400, yoe = y - era * 400;
    unsigned doy = (153u * (month > 2 ? month - 3 : month + 9) + 2u) / 5u + day - 1u;
    unsigned long long doe = (unsigned long long)yoe * 365u + yoe / 4u - yoe / 100u + doy;
    unsigned long long days_since = (unsigned long long)era * 146097u + doe - 719468u;
    *out = days_since * 86400u + hour * 3600u + minute * 60u + second;
    return 1;
}


/* ---------------------------------------------------------------- token */

/* The token `token` (`size` bytes, printable ASCII) that expires at `expires_unix` (the
   server's clock) becomes the one game traffic carries: 1, or 0 when it is not a token. */
static int launch_set_token(const unsigned char *token, size_t size, unsigned long long expires_unix) {
    if (!size || size > LAUNCH_MAX_TOKEN) {
        return 0;
    }
    for (size_t i = 0; i < size; ++i) {
        if (token[i] <= 0x20 || token[i] >= 0x7f) {
            return 0;
        }
    }
    long long now = (long long)launch_unix_now() + launch_clock_offset;
    long long left = (long long)expires_unix - now;
    if (left < 0) {
        left = 0;
    } else if (left > (launch_local ? (long long)LAUNCH_LOCAL_TTL : 3600)) {
        /* a session token lives 15 minutes (ACCOUNTS.md section 4); a launch ticket v2 a day (LOCAL_SERVER.md 5) */
        left = launch_local ? (long long)LAUNCH_LOCAL_TTL : 3600;
    }
    AcquireSRWLockExclusive(&launch_lock);
    if (fi_launch_suspended()) {
        ReleaseSRWLockExclusive(&launch_lock);
        return 0;
    }
    /* The previous token is the lease, not the arrival of a newer frame. Check its deadline
       while holding the same lock as replacement; a late refresh can never reopen it. */
    if (launch_state == LAUNCH_ONLINE && GetTickCount64() >= launch_deadline_ms) {
        ReleaseSRWLockExclusive(&launch_lock);
        launch_suspend(3);
        return 0;
    }
    memory_copy(launch_token, token, size);
    launch_token[size] = 0;
    launch_deadline_ms = GetTickCount64() + (unsigned long long)left * 1000u;
    ReleaseSRWLockExclusive(&launch_lock);
    InterlockedExchange(&launch_refused_401, 0);
    InterlockedExchange(&launch_refresh_wanted, 0);
    return 1;
}

/* Milliseconds the token has left (0 when there is none or it expired). */
static unsigned long long launch_token_left_ms(void) {
    unsigned long long now = GetTickCount64(), left = 0;
    AcquireSRWLockExclusive(&launch_lock);
    if (launch_token[0] && launch_deadline_ms > now) {
        left = launch_deadline_ms - now;
    }
    ReleaseSRWLockExclusive(&launch_lock);
    return left;
}

/* A live session: the ticket checked out, control is trusted and its token has not expired. */
int fi_launch_live(void) {
    return launch_state == LAUNCH_ONLINE && !launch_ended && !fi_launch_suspended() && launch_token_left_ms() > 0;
}

int fi_launch_network_allowed(void) {
    if (fi_cfg()->launch == FI_LAUNCH_OFFLINE) {
        return 0; /* OD-118: Play offline: no world, relay, STUN, livery or UDP proof */
    }
    return !fi_launch_protocol() || (!fi_launch_suspended() && (launch_state != LAUNCH_ONLINE || fi_launch_live()));
}

/* "X-Fi-Session: <token>\r\nX-Fi-Hook: <MOD_VERSION>" into `out`: its length, 0 without a live
   session (or when it does not fit). */
size_t fi_launch_headers(wchar_t *out, size_t cap) {
    static const char session[] = "X-Fi-Session: ", hook[] = "\r\nX-Fi-Hook: " MOD_VERSION;
    size_t n = 0;
    if (!fi_launch_live() || !cap) {
        return 0;
    }
    AcquireSRWLockExclusive(&launch_lock);
    if (fi_launch_suspended() || !launch_token[0] || GetTickCount64() >= launch_deadline_ms) {
        ReleaseSRWLockExclusive(&launch_lock);
        return 0;
    }
    size_t want = sizeof(session) - 1 + text_length(launch_token) + sizeof(hook) - 1;
    for (const char *parts[3] = {session, launch_token, hook}, **p = parts; p < parts + 3; ++p) {
        for (const char *c = *p; *c && n + 1 < cap; ++c) {
            out[n++] = (wchar_t)(unsigned char)*c;
        }
    }
    ReleaseSRWLockExclusive(&launch_lock);
    out[n] = 0;
    /* M1 DEV, 4.0: every game request also names its game (SEAT_API.md 1 and 10.2, SERVER.md 9) */
    if (n == want && fi_launch_dev()) {
        static const char game[] = "\r\nX-Fi-Game: ";
        want += sizeof(game) - 1 + text_length(launch_dev_game);
        for (const char *parts[2] = {game, launch_dev_game}, **p = parts; p < parts + 2; ++p) {
            for (const char *c = *p; *c && n + 1 < cap; ++c) {
                out[n++] = (wchar_t)(unsigned char)*c;
            }
        }
        out[n] = 0;
    }
    return n == want ? n : 0;
}

/* The game plane answered `status` to a request sent with the session (CR-S4,
   ONLINE_OFFLINE.md section 10): 401 and 403 are never passed to the game, which gets the
   local offline 503 instead (1). A first 401 (AUTH.SESSION_EXPIRED) asks the launcher for a
   new token; a second one before a new token arrived ends the session: offline from then on.
   403 (another pool, a refused car database or hook) refuses that request only. */
int fi_launch_refused(DWORD status) {
    if (!fi_launch_protocol() || (status != 401 && status != 403)) {
        return 0;
    }
    if (fi_launch_suspended()) return 1;
    if (status == 401) {
        LONG count = InterlockedIncrement(&launch_refused_401);
        if (count == 1) {
            InterlockedExchange(&launch_refresh_wanted, 1);
            log_append("LAUNCH: the game plane refused the session token (401): asking the launcher for a new one.\r\n");
        } else if (count == 2) {
            launch_suspend(3); /* SessionEnded */
            log_append("LAUNCH: the game plane refused the session token again: online session ended, offline from now "
                       "on.\r\n");
        }
    } else {
        static volatile LONG logged;
        if (!InterlockedExchange(&logged, 1)) {
            log_append("LAUNCH: the game plane refused a request (403): the game gets the offline answer for it.\r\n");
        }
    }
    return 1;
}

/* The session goes live: the server, the token and the identity of the ticket. 1 when it did;
   0 when the game already read its identity (fi_launch_late won). */
static int launch_go_online(const LaunchTicket *t) {
    long long skew = (long long)launch_claims.iat - (long long)launch_unix_now();
    /* a ticket is minted at most 15 minutes before it arrives: a larger gap is this PC's clock */
    launch_clock_offset = skew > (long long)LAUNCH_MAX_LIFETIME || skew < -(long long)LAUNCH_MAX_LIFETIME ? skew : 0;
    if (!launch_set_token(t->token, t->token_size, t->token_expires)) {
        launch_log("REFUSED: the ticket's session token is not a token: offline.", 0, 0, "");
        return 0;
    }
    if (!azimuth_net_set_launch_server(launch_claims.server)) {
        launch_log("REFUSED: the ticket's game server address does not parse: offline.", 0, 0, "");
        return 0;
    }
    if (InterlockedCompareExchange(&launch_state, LAUNCH_ONLINE, LAUNCH_WAITING) != LAUNCH_WAITING) {
        launch_log("the ticket checked out after the game read its identity: offline this session.", 0, 0, "");
        return 0;
    }
    /* the tier is display text only (OD-140, CR-S69: the Supporter badge) */
    int free_tier = text_equal_ignore_case(launch_claims.tier, "free");
    /* OD-239 8 (T-1111-AZIMUTH; owner, 2026-12-04): every session plays on the player's main Azimuth save container
       User_9000000000000 while the game keeps the ticket's XUID everywhere else. There is one kind of profile, the player's own
       Azimuth profile (owner, 2026-12-04: no Hardcore/Noob modes). The rows go in here, after the state left WAITING (the game
       has not read its identity) and before azimuth_account_launch_done lets the game's getters return it, so before the game
       builds the container's name at profile load. */
    if (fi_game_azimuth_save() < 0) {
        azimuth_account_azimuth_save_refused(); /* OD-239 #7: never silently on a per-XUID User_<xuid>; the launcher says why */
    }
    azimuth_account_launch_identity(launch_claims.xuid, launch_claims.gamertag, free_tier ? FI_TIER_FREE : FI_TIER_VIP,
                                    launch_claims.storm_island);
    /* OD-239 9 (CR-S111): the save line (the session token's; a launch ticket naming one is honoured too) only says
       whether the profile has a cloud save; with or without it every game service goes to the server */
    const int line = launch_claims.line;
    launch_log(line ? "save line: this profile has a cloud save; every game service goes to the server."
                    : "no save line: this profile has no cloud save; every game service still goes to the server.",
               0, 0, "");
    launch_log(free_tier ? "online through the launcher's session (ForzaMP Racer, display only); token for " :
                           "online through the launcher's session (ForzaMP Supporter, display only); token for ",
               1, launch_token_left_ms() / 1000u, " s.");
    /* CR-L29 local capability, not attestation. A later livery_apply reports installation
       if the handshake ran first; every reconnect also gets the current fail-closed value. */
    const FiGameOps *game = fi_game_ops();
    fi_launch_capture(5, game->livery_receiver_ready && game->livery_receiver_ready());
    fi_launch_capture(6, 1); /* CR-L32: terminal OnlineSuspend is understood */
    fi_launch_capture(LAUNCH_CAPTURE_RELAY_JOINER, 1); /* CR-S57 / CR-L54: RelayLeg/RelayFallback */
    fi_launch_capture(LAUNCH_CAPTURE_PRIVATE_CREATE, 1); /* T-L6: kinds 3/4 once the launcher answers Capture{12, 1} */
    /* OD-206: what the game itself takes (its row's launcher_captures, game_profile.h FI_CAPTURE_*), in Capture.what order */
    for (unsigned what = 0; what < 32; ++what) {
        if (fi_game_profile()->launcher_captures >> what & 1u) fi_launch_capture(what, 1);
    }
    return 1;
}

/* ------------------------------------------------------------ M1 DEV launch */
/* M1 DEV (OD-254 M1, --dev builds only; DEV-only, never in a production build). FI_LAUNCH=v1;dev goes online
   without the launcher: the private DEV client (monorepo apps/launcher-win/tools/M1DevClient) holds the server's
   game session (SEAT_API.md 10: POST /seat/v1/sessions with X-Fi-Game, heartbeat, end) and names it here:
     FI_DEV_GAMEBASE   the session's gameBase, http[s]://host[:port]: game requests go to {gameBase}/{host}/{path}
     FI_DEV_SESSION    the sessionKey, sent as X-Fi-Session (opaque, never logged)
     FI_DEV_GAME       the game id (fh2), sent as X-Fi-Game
     FI_DEV_XUID       the session's xuid (decimal), FI_DEV_GAMERTAG its name: the LocalUser getters answer them
     FI_DEV_SEAT_FILE  the client's seat file, rewritten atomically: the lobby seat (SEAT_API.md 15.4) as JSON
                       {grantId, udpKey, lobbyId, hostXuid, udpEndpoint}, or {} without one. Polled every 500 ms
                       into the FIUP context (UDP_SOCKET_PROOF.md 2: grant = grantId, world = lobbyId, host =
                       hostXuid, peer = FI_DEV_XUID, MAC key = udpKey); proxy.c sends to its udpEndpoint only.
   No pipe, ticket, refresh, launcher frames (launch_queue drops them), relay leg, STUN or punching. The key's life
   is the server's (24 h sliding, 10.4); the hook re-arms its own lease while the process runs. A 401
   SESSION_NOT_FOUND from the game plane ends online for good; a 409 seat refusal (SESSION_QUEUED, GAME_MISMATCH,
   ...) gives that request the offline answer. Both are logged with the code.
   4.0 (FI_V4, the ForzaMP launcher's docs/HOOK.md step 1) is the same start, re-sourced: no FI_LAUNCH, and
   <Azimuth>\data\forzamp\forzamp.toml names the launcher's local API (cfg.c, lapi.c). Its POST /local/v1/seat
   answer "seated" gives what the environment gives here (sessionKey, gameBase, game, xuid, name) plus serverTime
   (the FIUP clock) and lobbySeat (the seat file's object). It is asked at the start and again every 20 s (every
   second while the proxy waits for a lobby seat); queued or unavailable at the start wait until the game asks who
   plays, refused or no answer play offline. */
#define LAUNCH_DEV_SEAT_POLL_MS 500u
#define LAUNCH_DEV_SEAT_MAX 4096u
#define LAUNCH_DEV_REARM_MS 600000ull
#define LAUNCH_DEV_CONTEXT_SECS 60u /* each tick's FIUP context lives this long (udp_proof.c takes at most 90) */

/* A nonzero decimal u64 of `n` digits. */
static int launch_dev_u64(const char *text, size_t n, unsigned long long *out) {
    unsigned long long v = 0;
    if (!n || n > 20) return 0;
    for (size_t i = 0; i < n; ++i) {
        if (text[i] < '0' || text[i] > '9') return 0;
        unsigned d = (unsigned)(text[i] - '0');
        if (v > (~0ull - d) / 10u) return 0;
        v = v * 10u + d;
    }
    *out = v;
    return v != 0;
}

static int launch_dev_nibble(char c) {
    return c >= '0' && c <= '9' ? c - '0' : c >= 'a' && c <= 'f' ? c - 'a' + 10 : c >= 'A' && c <= 'F' ? c - 'A' + 10 : -1;
}

/* A UUID (8-4-4-4-12 hex) as its 16 bytes, which must not all be zero. */
static int launch_dev_uuid(const char *t, size_t n, unsigned char out[16]) {
    unsigned k = 0, any = 0;
    if (n != 36) return 0;
    for (size_t i = 0; i < 36; ++i) {
        if (i == 8 || i == 13 || i == 18 || i == 23) {
            if (t[i] != '-') return 0;
            continue;
        }
        int v = launch_dev_nibble(t[i]);
        if (v < 0) return 0;
        out[k / 2] = (unsigned char)(k & 1 ? out[k / 2] | v : v << 4);
        ++k;
    }
    for (unsigned i = 0; i < 16; ++i) any |= out[i];
    return any != 0;
}

/* Standard padded base64 of exactly 32 bytes (44 characters, one '='), canonical. */
static int launch_dev_key(const char *t, size_t n, unsigned char out[32]) {
    unsigned value = 0, bits = 0;
    size_t k = 0;
    if (n != 44 || t[43] != '=') return 0;
    for (size_t i = 0; i < 43; ++i) {
        const char c = t[i];
        int v = c >= 'A' && c <= 'Z' ? c - 'A' : c >= 'a' && c <= 'z' ? c - 'a' + 26 : c >= '0' && c <= '9' ? c - '0' + 52
              : c == '+' ? 62 : c == '/' ? 63 : -1;
        if (v < 0) return 0;
        value = (value << 6 | (unsigned)v) & 0xffffu;
        bits += 6;
        if (bits >= 8) {
            bits -= 8;
            if (k >= 32) return 0;
            out[k++] = (unsigned char)(value >> bits);
        }
    }
    return k == 32 && !(value & ((1u << bits) - 1u));
}

static void launch_dev_be64(unsigned char *p, unsigned long long v) {
    for (int i = 7; i >= 0; --i, v >>= 8) p[i] = (unsigned char)v;
}


/* A lobby seat (`n` bytes of its JSON object: the seat file, or the launcher's lobbySeat; n 0 for none) becomes (or
   refreshes) the FIUP context and the proxy's endpoint; no seat clears both. Each change of state is logged once,
   never a key or an address. */
static void launch_dev_seat_apply(const char *text, size_t n) {
    static int last; /* 0 not read yet, 1 a seat, 2 no seat, 3 a seat that does not check out */
    unsigned char context[89];
    const char *grant = 0, *key = 0, *lobby = 0, *host = 0, *endpoint = 0;
    size_t grant_size = 0, key_size = 0, lobby_size = 0, host_size = 0, endpoint_size = 0;
    unsigned long long host_xuid = 0, peer_xuid = 0, now;
    int state = 2;
    now = fi_launch_server_unix();
    if (n && json_text(text, n, "grantId", &grant, &grant_size)) {
        state = json_text(text, n, "udpKey", &key, &key_size) && json_text(text, n, "lobbyId", &lobby, &lobby_size) &&
                        json_text(text, n, "hostXuid", &host, &host_size) &&
                        json_text(text, n, "udpEndpoint", &endpoint, &endpoint_size) &&
                        endpoint_size < sizeof(launch_dev_endpoint_text) && launch_dev_uuid(grant, grant_size, context + 1) &&
                        launch_dev_uuid(lobby, lobby_size, context + 17) && launch_dev_u64(host, host_size, &host_xuid) &&
                        launch_dev_u64(launch_claims.xuid, text_length(launch_claims.xuid), &peer_xuid) &&
                        launch_dev_key(key, key_size, context + 57) && now
                    ? 1
                    : 3;
    }
    const char *others = 0;
    size_t others_size = 0;
    if (state == 1 && (!json_text(text, n, "udpCandidates", &others, &others_size) ||
                       others_size >= sizeof(launch_dev_candidates_text))) {
        others_size = 0;
    }
    if (state == 1) {
        /* the addresses before the context: the proxy reads them again when it sees a new context */
        AcquireSRWLockExclusive(&launch_dev_lock);
        memory_copy(launch_dev_endpoint_text, endpoint, endpoint_size);
        launch_dev_endpoint_text[endpoint_size] = 0;
        memory_copy(launch_dev_candidates_text, others, others_size);
        launch_dev_candidates_text[others_size] = 0;
        ReleaseSRWLockExclusive(&launch_dev_lock);
        context[0] = 1;
        launch_dev_be64(context + 33, host_xuid);
        launch_dev_be64(context + 41, peer_xuid);
        launch_dev_be64(context + 49, now + LAUNCH_DEV_CONTEXT_SECS);
        if (!fi_udp_context_set(context, sizeof(context))) state = 3; /* e.g. the identity is not the game's yet */
    }
    fi_udp_zero(context, sizeof(context));
    AcquireSRWLockExclusive(&launch_dev_lock);
    if (state != 1) {
        launch_dev_endpoint_text[0] = 0;
        launch_dev_candidates_text[0] = 0;
    }
    /* H8: the lobby the seat is in (a lobby intent for it while the game is connected there is "already") */
    if (state == 1 && lobby_size < sizeof(launch_v4_seat_lobby)) {
        memory_copy(launch_v4_seat_lobby, lobby, lobby_size);
        launch_v4_seat_lobby[lobby_size] = 0;
    } else {
        launch_v4_seat_lobby[0] = 0;
    }
    /* A3: the seat's kind, for game/state's lobbyKind */
    const char *kind = 0;
    size_t kind_size = 0;
    launch_v4_seat_kind[0] = 0;
    if (state == 1 && json_text(text, n, "kind", &kind, &kind_size) &&
        ((kind_size == 4 && memory_equal(kind, "open", 4)) || (kind_size == 7 && memory_equal(kind, "private", 7)))) {
        memory_copy(launch_v4_seat_kind, kind, kind_size);
        launch_v4_seat_kind[kind_size] = 0;
    }
    ReleaseSRWLockExclusive(&launch_dev_lock);
    if (state != 1 && last == 1) fi_udp_context_clear();
    if (state != last) {
        if (fi_launch_v4()) {
            launch_log(state == 1   ? "4.0: the launcher's seat answer names a lobby seat: FIUP context set, the proxy sends to "
                                      "its udpEndpoint."
                       : state == 2 ? "4.0: no lobby seat in the launcher's seat answer (yet): no FIUP context."
                                    : "4.0 REFUSED: the launcher's lobby seat does not check out (grantId, udpKey, lobbyId, "
                                      "hostXuid, udpEndpoint): no FIUP context.",
                       0, 0, "");
        } else {
            launch_log(state == 1   ? "M1 DEV: the seat file names a lobby seat: FIUP context set, the proxy sends to its udpEndpoint."
                       : state == 2 ? "M1 DEV: no lobby seat in the seat file (yet): no FIUP context."
                                    : "M1 DEV REFUSED: the seat file's seat does not check out (grantId, udpKey, lobbyId, hostXuid, "
                                      "udpEndpoint): no FIUP context.",
                       0, 0, "");
        }
        last = state;
    }
}


/* 4.0: until this tick (GetTickCount64) the launcher's seat is asked every second: the proxy waits for a lobby seat. */
static volatile LONG64 launch_v4_hurry_until;

size_t fi_launch_dev_endpoint(char *out, size_t cap) {
    size_t n = 0;
    AcquireSRWLockShared(&launch_dev_lock);
    if (fi_launch_dev() && fi_launch_live()) {
        n = text_length(launch_dev_endpoint_text);
        if (n >= cap) n = 0;
        memory_copy(out, launch_dev_endpoint_text, n);
    }
    ReleaseSRWLockShared(&launch_dev_lock);
    if (cap) out[n] = 0;
    if (!n && fi_launch_v4()) InterlockedExchange64(&launch_v4_hurry_until, (LONG64)(GetTickCount64() + 6000u));
    return n;
}

size_t fi_launch_dev_candidates(char *out, size_t cap) {
    size_t n = 0;
    AcquireSRWLockShared(&launch_dev_lock);
    if (fi_launch_dev() && fi_launch_live()) {
        n = text_length(launch_dev_candidates_text);
        if (n >= cap) n = 0;
        memory_copy(out, launch_dev_candidates_text, n);
    }
    ReleaseSRWLockShared(&launch_dev_lock);
    if (cap) out[n] = 0;
    return n;
}

/* W-10 (4.0): 0 only when the launcher's seat answer says the player holds no lobby seat (reserved or seated) in a live
   session: Party(15946429).6 is completed here then (freeroam_observe.c), so the game's search drops back cleanly. A seat
   held, or no live launcher session (an M1 DEV seat file counts as the seat answer), is 1: it is forwarded, as before. */
int fi_launch_lobby_pending(void) {
    if (!fi_launch_protocol() || !fi_launch_dev() || !fi_launch_live() || fi_launch_suspended()) return 1;
    AcquireSRWLockShared(&launch_dev_lock);
    int held = launch_dev_endpoint_text[0] != 0;
    ReleaseSRWLockShared(&launch_dev_lock);
    return held;
}

/* W1 (4.0): a seat the server gives on the game plane by itself (its placement of a seatless matchmaking ticket, a car meet's
   move into a group lobby) reaches the hook only through the launcher's seat answer. So, right after the answer to one of
   the row's matchmaking tickets (fi_launch_free_roam_request) or to a write of a server-made session (FI_WIRE_FR_SESSION_PREFIX:
   the target a found ticket names, a group or move session), the seat is asked at once and then every second for
   LAUNCH_V4_WATCH_MS (launch_dev_session); a changed lobbySeat becomes the FIUP context as at any other ask. One log line when
   such a watch starts and one when the seat is asked every 20 s again; no secret in either. */
#define LAUNCH_V4_WATCH_MS 15000u
static volatile LONG launch_v4_watching; /* a watch's start was logged, its end not yet */

static int launch_v4_server_session(const wchar_t *method, const wchar_t *url) {
    static const char server_made[] = FI_WIRE_FR_SESSION_PREFIX;
    LaunchSessionRef ref;
    if (!launch_session_put(method, url, &ref)) return 0;
    for (size_t i = 0; i < sizeof(server_made) - 1; ++i) {
        if (ref.lower_name[i] != server_made[i]) return 0;
    }
    return 1;
}

void fi_launch_seat_watch(const wchar_t *method, const wchar_t *url) {
    if (!fi_launch_v4() || !fi_launch_live() || fi_launch_suspended()) return;
    const char *why = fi_launch_free_roam_request(method, url) ? "a matchmaking ticket was answered"
                      : launch_v4_server_session(method, url) ? "the game wrote a server-made session"
                                                              : 0;
    if (!why) return;
    LONG64 until = (LONG64)(GetTickCount64() + LAUNCH_V4_WATCH_MS);
    for (LONG64 was = launch_v4_hurry_until; was < until;) {
        LONG64 seen = InterlockedCompareExchange64(&launch_v4_hurry_until, until, was);
        if (seen == was) break;
        was = seen;
    }
    InterlockedExchange(&launch_v4_seat_now, 1);
    if (!InterlockedExchange(&launch_v4_watching, 1)) {
        char line[160];
        line[0] = 0;
        launch_text_add(line, sizeof(line), "4.0: ");
        launch_text_add(line, sizeof(line), why);
        launch_text_add(line, sizeof(line), ": the launcher's seat is asked every second for ");
        launch_log(line, 1, LAUNCH_V4_WATCH_MS / 1000u, " s (a seat the server gives is taken at once).");
    }
}

/* The server's own refusal (the seat envelope {"error":{"code":...}}, SEAT_API.md 1 and 12) of a game request. */
int fi_launch_dev_refused(DWORD status, const unsigned char *body, size_t size) {
    const char *value = 0, *end = 0, *code = 0;
    size_t code_size = 0;
    char line[96];
    if (!fi_launch_dev() || (status != 401 && status != 409) || !body ||
        !json_member((const char *)body, size, "error", &value, &end) ||
        !json_text(value, (size_t)(end - value), "code", &code, &code_size) || !code_size || code_size > 40) {
        return 0;
    }
    line[0] = 0;
    for (size_t i = 0; i < code_size; ++i) {
        if (!((code[i] >= 'A' && code[i] <= 'Z') || code[i] == '_')) return 0; /* bare upper-case codes only */
    }
    memory_copy(line, code, code_size);
    line[code_size] = ')';
    line[code_size + 1] = 0;
    const int v4 = fi_launch_v4();
    if (status == 401) {
        if (!fi_launch_suspended()) {
            launch_log(v4 ? "4.0: the server refused the session key (401 " : "M1 DEV: the server refused the session key (401 ",
                       0, 0, line);
            launch_log(v4 ? "4.0: the game session ended, expired or was taken over: online ended, offline from now on "
                            "(restart the game from the launcher)."
                          : "M1 DEV: the game session ended, expired or was taken over: online ended, offline from now on "
                            "(start the DEV client again).",
                       0, 0, "");
            launch_suspend(3); /* SessionEnded: fail closed */
        }
    } else {
        static volatile LONG logged;
        if (InterlockedIncrement(&logged) <= 20) {
            launch_log(v4 ? "4.0: the server refused a game request (409 " : "M1 DEV: the server refused a game request (409 ",
                       0, 0, line);
            launch_log(v4 ? "4.0: that request gets the offline answer." : "M1 DEV: that request gets the offline answer.", 0,
                       0, "");
        }
    }
    return 1;
}


/* ------------------------------------------------------------ 4.0: the launcher's seat */
#define LAUNCH_V4_ANSWER_MAX 8192u
#define LAUNCH_V4_POLL_MS 20000ull /* TARGETS.md: the seat again at least every 20 s while online */
#define LAUNCH_V4_HURRY_MS 1000ull /* while the proxy waits for a lobby seat */
#define LAUNCH_V4_WAIT_MS 1000u    /* queued or unavailable at the start: asked again after this */
static char launch_v4_answer[LAUNCH_V4_ANSWER_MAX]; /* the launch thread only; zeroed after each use (keys) */

/* POST /local/v1/seat: the HTTP status (0: no answer), the answer's length and its "state" (none: 0). */
static unsigned launch_v4_seat(size_t *size, const char **state, size_t *state_size) {
    unsigned status = fi_lapi_call(L"POST", L"/local/v1/seat", launch_v4_answer, sizeof(launch_v4_answer), size);
    if (!status || !json_text(launch_v4_answer, *size, "state", state, state_size)) {
        *state = 0;
        *state_size = 0;
    }
    return status;
}

static int launch_v4_is(const char *state, size_t size, const char *want) {
    return state && size == text_length(want) && memory_equal(state, want, size);
}

/* A string member of the answer of printable ASCII without spaces into `out`: its length, 0 when absent or not that. */
static size_t launch_v4_text(size_t n, const char *key, char *out, size_t cap) {
    const char *t = 0;
    size_t size = 0;
    if (!json_text(launch_v4_answer, n, key, &t, &size) || !size || size >= cap) return 0;
    for (size_t i = 0; i < size; ++i) {
        if (t[i] <= 0x20 || t[i] >= 0x7f) return 0;
    }
    memory_copy(out, t, size);
    out[size] = 0;
    return size;
}

/* The answer's serverTime (RFC 3339 UTC, six fraction digits) as the FIUP clock: 1 when it set it. */
static int launch_v4_clock(size_t n) {
    const char *t = 0;
    size_t size = 0;
    unsigned long long at = 0;
    if (!json_text(launch_v4_answer, n, "serverTime", &t, &size) || !launch_instant(t, size, &at)) return 0;
    AcquireSRWLockExclusive(&launch_proof_clock_lock);
    launch_proof_epoch = at;
    launch_proof_tick = GetTickCount64();
    ReleaseSRWLockExclusive(&launch_proof_clock_lock);
    return 1;
}

/* The answer's lobbySeat (an object, or null without one) becomes the FIUP context and the proxy's endpoint. */
static void launch_v4_lobby_seat(size_t n) {
    const char *value = 0, *end = 0;
    if (json_member(launch_v4_answer, n, "lobbySeat", &value, &end) && value < end && *value == '{') {
        launch_dev_seat_apply(value, (size_t)(end - value));
    } else {
        launch_dev_seat_apply(0, 0);
    }
}

/* The 4.0 start: the launcher's seat answer goes online as the M1 DEV environment does. 1 online, 0 offline (logged). */
static int launch_v4_handshake(void) {
    static char token[LAUNCH_MAX_TOKEN + 1];
    char base[256], xuid[24], tag[24], message[96];
    const char *state = 0;
    size_t n = 0, state_size = 0;
    unsigned status = 0;
    int waited = 0;
    for (;;) {
        status = launch_v4_seat(&n, &state, &state_size);
        if (status == 200 && launch_v4_is(state, state_size, "seated")) break;
        int wait = (status == 200 && launch_v4_is(state, state_size, "queued")) ||
                   (status == 503 && launch_v4_is(state, state_size, "unavailable")) || status == 429;
        if (!wait || launch_state != LAUNCH_WAITING) {
            const char *why = !status        ? "the launcher's local API does not answer (no launcher running?)"
                              : status == 401 ? "the launcher refused the session file's token (the launcher started again?)"
                              : status == 409 ? "the launcher refused the seat"
                              : wait          ? "the game asked who plays before the launcher had a seat"
                                              : "the launcher's seat answer is not one this hook knows";
            message[0] = 0;
            const char *text = 0;
            size_t text_size = 0;
            if (status && json_text(launch_v4_answer, n, "message", &text, &text_size) && text_size < sizeof(message)) {
                memory_copy(message, text, text_size);
                message[text_size] = 0;
            }
            fi_udp_zero(launch_v4_answer, sizeof(launch_v4_answer));
            launch_dev_game[0] = 0;
            launch_log("4.0 REFUSED: ", 0, 0, why);
            if (message[0]) launch_log("4.0: the launcher says: ", 0, 0, message);
            launch_log("4.0: offline this session (HTTP status ", 1, status, ").");
            launch_fail(wait ? LAUNCH_WHY_LATE : LAUNCH_WHY_TICKET);
            return 0;
        }
        if (!waited) {
            launch_log("4.0: the launcher has no seat yet (queued or unavailable): asking again every second until the "
                       "game asks who plays.", 0, 0, "");
            waited = 1;
        }
        Sleep(LAUNCH_V4_WAIT_MS);
    }
    unsigned long long xuid_value = 0, now = launch_api.system_time ? launch_unix_now() : 0;
    size_t token_size = launch_v4_text(n, "sessionKey", token, sizeof(token));
    size_t base_size = launch_v4_text(n, "gameBase", base, sizeof(base));
    size_t game_size = launch_v4_text(n, "game", launch_dev_game, sizeof(launch_dev_game));
    size_t xuid_size = launch_v4_text(n, "xuid", xuid, sizeof(xuid));
    size_t tag_size = launch_v4_text(n, "name", tag, 17); /* 1-16: a provider's gamertag; the game shows 15 */
    int game_ok = game_size > 0, tag_ok = tag_size > 0;
    for (size_t i = 0; i < game_size; ++i) game_ok &= (launch_dev_game[i] >= 'a' && launch_dev_game[i] <= 'z') ||
                                                     (launch_dev_game[i] >= '0' && launch_dev_game[i] <= '9');
    for (size_t i = 0; i < tag_size; ++i) tag_ok &= (tag[i] >= 'a' && tag[i] <= 'z') || (tag[i] >= 'A' && tag[i] <= 'Z') ||
                                                   (tag[i] >= '0' && tag[i] <= '9') || tag[i] == '_' || tag[i] == '-';
    const char *why = !token_size ? "the seat answer has no sessionKey"
                      : !base_size || !launch_custom_server_ok(base, base_size) ? "the seat answer's gameBase is not http[s]://host[:port]"
                      : !game_ok ? "the seat answer's game is not a game id (lower-case letters and digits)"
                      : !launch_dev_u64(xuid, xuid_size, &xuid_value) ? "the seat answer's xuid is not a decimal XUID"
                      : !tag_ok ? "the seat answer's name is not 1-16 letters, digits, '_' or '-'"
                      : !now ? "no clock"
                             : 0;
    if (why) {
        fi_udp_zero(token, sizeof(token));
        fi_udp_zero(launch_v4_answer, sizeof(launch_v4_answer));
        launch_dev_game[0] = 0;
        launch_log("4.0 REFUSED: ", 0, 0, why);
        launch_log("4.0: offline this session.", 0, 0, "");
        launch_fail(LAUNCH_WHY_TICKET);
        return 0;
    }
    if (base[base_size - 1] == '/') base[--base_size] = 0;
    launch_copy(launch_claims.server, sizeof(launch_claims.server), base, base_size);
    launch_claims.xuid[0] = 0;
    launch_number(launch_claims.xuid, sizeof(launch_claims.xuid), xuid_value);
    launch_copy(launch_claims.gamertag, sizeof(launch_claims.gamertag), tag, tag_size);
    launch_copy(launch_claims.tier, sizeof(launch_claims.tier), "free", 4); /* display only */
    launch_claims.iat = now;
    launch_claims.exp = now + LAUNCH_LOCAL_TTL;
    /* the FIUP context's clock (frame 0x19 otherwise): the server's serverTime, else this PC's */
    int server_clock = launch_v4_clock(n);
    if (!server_clock) {
        AcquireSRWLockExclusive(&launch_proof_clock_lock);
        launch_proof_epoch = now;
        launch_proof_tick = GetTickCount64();
        ReleaseSRWLockExclusive(&launch_proof_clock_lock);
    }
    launch_local = 1; /* the lease is a day, as a launch ticket v2's */
    LaunchTicket t = {0, 0, (const unsigned char *)token, 0, token_size, now + LAUNCH_LOCAL_TTL};
    int online = launch_go_online(&t);
    fi_udp_zero(token, sizeof(token));
    if (!online) {
        fi_udp_zero(launch_v4_answer, sizeof(launch_v4_answer));
        launch_fail(launch_state == LAUNCH_LATE ? LAUNCH_WHY_LATE : LAUNCH_WHY_TICKET);
        return 0;
    }
    launch_log("4.0: online through the ForzaMP launcher's seat; every game request carries X-Fi-Session and X-Fi-Game: ",
               0, 0, launch_dev_game);
    launch_log(server_clock ? "4.0: the FIUP clock is the server's (serverTime)."
                            : "4.0: the seat answer has no serverTime: the FIUP clock is this PC's.",
               0, 0, "");
    launch_v4_lobby_seat(n);
    fi_udp_zero(launch_v4_answer, sizeof(launch_v4_answer));
    return 1;
}

/* One ask of the launcher's seat while online: serverTime, a new sessionKey (the session taken again) and the lobby
   seat. An answer that is not "seated" changes nothing (the server's own 401 ends online); a change is logged once. */
static void launch_v4_tick(void) {
    static char token[LAUNCH_MAX_TOKEN + 1];
    static int last = 1; /* the last answer was seated */
    const char *state = 0;
    size_t n = 0, state_size = 0;
    unsigned status = launch_v4_seat(&n, &state, &state_size);
    int seated = status == 200 && launch_v4_is(state, state_size, "seated");
    if (seated) {
        (void)launch_v4_clock(n);
        size_t size = launch_v4_text(n, "sessionKey", token, sizeof(token));
        AcquireSRWLockExclusive(&launch_lock);
        int same = size && text_length(launch_token) == size && memory_equal(launch_token, token, size);
        ReleaseSRWLockExclusive(&launch_lock);
        if (size && !same && launch_set_token((const unsigned char *)token, size, launch_unix_now() + LAUNCH_LOCAL_TTL)) {
            launch_log("4.0: the launcher's game session has a new key (taken again): it is used from now on.", 0, 0, "");
        }
        fi_udp_zero(token, sizeof(token));
        launch_v4_lobby_seat(n);
    }
    fi_udp_zero(launch_v4_answer, sizeof(launch_v4_answer));
    if (seated != last) {
        if (seated) {
            launch_log("4.0: the launcher's seat answers seated again.", 0, 0, "");
        } else {
            launch_log("4.0: the launcher's seat does not answer seated (HTTP status ", 1, status,
                       "): the session and its lobby seat are kept until the server ends them.");
        }
        last = seated;
    }
}

/* ------------------------------------------------------------ 4.0 (H8): the launcher's lobby intents
   GET /local/v1/lobby/intent?wait=15&seq=N (the launcher's docs/contracts/LAUNCHER_API.md "Lobby move-in") on its own thread
   while online, after a first ask with wait=0 whose answer is the launcher's past. A new seq with action "move" (the launcher seated the player in a new lobby: a friend's, an accepted invite) is
   the game's own matchmaking for the lobby's activity, the found session joined at once (follow.c), and the seat asked again at
   once (its lobbySeat is the FIUP context the move needs); "leave" is Horizon Solo; "cancel" the game's search cancelled. Each
   is answered once with POST /local/v1/lobby/moved {seq, ok, reason}. The intent holds no secret: the seat route keeps them. */
#define LAUNCH_V4_INTENT_MAX 2048u
static char launch_v4_intent_answer[LAUNCH_V4_INTENT_MAX];

static int launch_v4_intent_is(size_t n, const char *key, const char *want) {
    const char *t = 0;
    size_t size = 0;
    return json_text(launch_v4_intent_answer, n, key, &t, &size) && size == text_length(want) && memory_equal(t, want, size);
}

/* The lobby type of the intent's activity: 2 online free roam, 1 Road Trip, 0 none that the game starts by itself (a car meet). */
static unsigned launch_v4_intent_lobby(size_t n) {
    const char *t = 0;
    size_t size = 0;
    if (!json_text(launch_v4_intent_answer, n, "activity", &t, &size)) return 2; /* none named: free roam, as the launcher's notices */
    if ((size == 8 && memory_equal(t, "freeroam", 8)) || (size == 9 && memory_equal(t, "free_roam", 9))) return 2;
    if ((size == 8 && memory_equal(t, "roadtrip", 8)) || (size == 9 && memory_equal(t, "road_trip", 9))) return 1;
    return 0;
}

static void launch_v4_moved(unsigned long long seq, int ok, const char *reason) {
    char body[96], out[256];
    size_t n = 0, got = 0;
    body[0] = 0;
    launch_text_add(body, sizeof(body), "{\"seq\":");
    launch_number(body, sizeof(body), seq);
    launch_text_add(body, sizeof(body), ok ? ",\"ok\":true,\"reason\":\"" : ",\"ok\":false,\"reason\":\"");
    launch_text_add(body, sizeof(body), reason);
    launch_text_add(body, sizeof(body), "\"}");
    n = text_length(body);
    unsigned status = fi_lapi_send(L"POST", L"/local/v1/lobby/moved", body, n, out, sizeof(out), &got);
    launch_log("4.0: lobby intent answered: ", 0, 0, reason);
    if (status != 204) launch_log("4.0: the launcher took the lobby intent's answer with HTTP status ", 1, status, ".");
}

/* What a game's lobby_intent (games/game_ops.h FiIntent) asks of the launcher link. */
static void launch_v4_intent_log(const char *text) {
    launch_log(text, 0, 0, "");
}
static int launch_v4_intent_seat_is(const char *lobby_id, size_t size) {
    AcquireSRWLockShared(&launch_dev_lock);
    int same = size && text_length(launch_v4_seat_lobby) == size && memory_equal(launch_v4_seat_lobby, lobby_id, size);
    ReleaseSRWLockShared(&launch_dev_lock);
    return same;
}
static void launch_v4_intent_seat_first(void) {
    InterlockedExchange(&launch_v4_seat_now, 1);
    InterlockedExchange64(&launch_v4_hurry_until, (LONG64)(GetTickCount64() + 10000u));
}

static void launch_v4_intent_joining(const char *session_name) {
    char lower[LAUNCH_SESSION_TEXT + 1];
    size_t k = 0;
    for (; session_name[k] && k < LAUNCH_SESSION_TEXT; ++k) {
        lower[k] = (char)launch_lower((wchar_t)(unsigned char)session_name[k]);
    }
    lower[k] = 0;
    AcquireSRWLockExclusive(&launch_private_lock);
    memory_copy(launch_join_session, lower, k + 1);
    ReleaseSRWLockExclusive(&launch_private_lock);
}

/* One part of the intent's gameSession {scid, templateName, name} into `out` (session_ready.h's characters, 1-128). */
static int launch_v4_session_part(const char *object, size_t size, const char *key, char *out) {
    const char *t = 0;
    size_t length = 0;
    out[0] = 0;
    return json_text(object, size, key, &t, &length) && fi_session_ready_part(t, length, out);
}

/* The intent's gameSession (CR-S174: a private lobby made in the game; the launcher passes the seat's, also in POST
   /local/v1/seat's lobbySeat) into `ref`: 1 with all three parts, 0 without one (null, absent or not that shape). */
static int launch_v4_intent_session(size_t n, FiSessionReadyRef *ref) {
    const char *value = 0, *end = 0;
    return json_member(launch_v4_intent_answer, n, "gameSession", &value, &end) && value < end && *value == '{' &&
           launch_v4_session_part(value, (size_t)(end - value), "scid", ref->scid) &&
           launch_v4_session_part(value, (size_t)(end - value), "templateName", ref->template_name) &&
           launch_v4_session_part(value, (size_t)(end - value), "name", ref->name);
}

static void launch_v4_intent(size_t n, unsigned long long seq) {
    const char *game_named = 0, *lobby_id = 0, *deadline = 0;
    size_t game_size = 0, lobby_size = 0, deadline_size = 0;
    unsigned long long until = 0, now = fi_launch_server_unix();
    int move = launch_v4_intent_is(n, "action", "move"), leave = launch_v4_intent_is(n, "action", "leave"),
        cancel = launch_v4_intent_is(n, "action", "cancel");
    if (!move && !leave && !cancel) return; /* "none", or an action this hook does not know */
    if (json_text(launch_v4_intent_answer, n, "deadline", &deadline, &deadline_size) &&
        launch_instant(deadline, deadline_size, &until) && now && now > until) {
        launch_log("4.0: a lobby intent came after its deadline: not done.", 0, 0, "");
        launch_v4_moved(seq, 0, "timeout");
        return;
    }
    /* the running game's intent (its id named, or none) goes to its own lobby_intent; any other, or a game without one, is the
       player's */
    const FiGameOps *game = fi_game_ops();
    size_t id_size = text_length(game->id);
    int game_known = json_text(launch_v4_intent_answer, n, "game", &game_named, &game_size);
    int mine = !game_known || (game_size == id_size && memory_equal(game_named, game->id, id_size));
    if (!mine || !game->lobby_intent) {
        launch_log("4.0: a lobby intent for a game this hook does not move (not the running game's, or it has no lobby moves): "
                   "the player's, in the game.",
                   0, 0, "");
        launch_v4_moved(seq, 0, "manual");
        return;
    }
    FiIntent intent = {seq, move ? FI_INTENT_MOVE : leave ? FI_INTENT_LEAVE : FI_INTENT_CANCEL, move ? launch_v4_intent_lobby(n) : 0,
                       0, 0, 0, 0, 0, launch_v4_intent_seat_is, launch_v4_intent_seat_first, launch_v4_intent_joining,
                       launch_v4_intent_log};
    if (json_text(launch_v4_intent_answer, n, "lobbyId", &lobby_id, &lobby_size)) {
        intent.lobby_id = lobby_id;
        intent.lobby_id_size = lobby_size;
    }
    static FiSessionReadyRef session; /* the intents' thread only */
    if (move && launch_v4_intent_session(n, &session)) {
        intent.scid = session.scid;
        intent.template_name = session.template_name;
        intent.session_name = session.name;
    }
    const char *reason = game->lobby_intent(&intent);
    launch_v4_moved(seq, fi_state_same(reason, "started") || fi_state_same(reason, "already"), reason);
}
static DWORD WINAPI launch_v4_intent_thread(void *unused) {
    (void)unused;
    unsigned long long seq = 0, handled = 0;
    int first = 1, quiet = 0;
    while (!fi_launch_suspended()) {
        wchar_t path[80];
        /* the first ask is answered at once: an intent raised while a first long poll waited would be taken for the past */
        static const wchar_t ask[] = L"/local/v1/lobby/intent?wait=0&seq=", poll[] = L"/local/v1/lobby/intent?wait=15&seq=";
        const wchar_t *prefix = first ? ask : poll;
        size_t p = 0, n = 0;
        for (; prefix[p]; ++p) path[p] = prefix[p];
        char digits[24];
        digits[0] = 0;
        launch_number(digits, sizeof(digits), seq);
        for (size_t i = 0; digits[i] && p + 1 < ARRAY_COUNT(path); ++i) path[p++] = (wchar_t)digits[i];
        path[p] = 0;
        unsigned status = fi_lapi_call(L"GET", path, launch_v4_intent_answer, sizeof(launch_v4_intent_answer), &n);
        if (status == 404 || status == 401) {
            launch_log(status == 404 ? "4.0: the launcher has no lobby intents (an older launcher): lobby moves stay the player's."
                                     : "4.0: the launcher refused the lobby intents' token: lobby moves stay the player's.",
                       0, 0, "");
            return 0;
        }
        unsigned long long got = 0;
        if (status != 200 || !json_u64(launch_v4_intent_answer, n, "seq", &got)) {
            if (!quiet) launch_log("4.0: the launcher's lobby intents do not answer (HTTP status ", 1, status, "); asked again.");
            quiet = 1;
            Sleep(status == 429 ? 2000u : 5000u);
            continue;
        }
        quiet = 0;
        if (first) {
            /* what was raised before this hook first asked is the launcher's past (an intent for a game that was not running) */
            handled = got;
            first = 0;
            launch_log("4.0: the launcher's lobby intents are followed (moves into a friend's lobby or an accepted invite, "
                       "solo on leave).", 0, 0, "");
        } else if (got > handled) {
            handled = got;
            launch_v4_intent(n, got);
        }
        seq = got;
    }
    return 0;
}

void fi_launch_v4_intents_start(void) {
    static volatile LONG started;
    if (InterlockedExchange(&started, 1)) return;
    HANDLE thread = CreateThread(0, 0, launch_v4_intent_thread, 0, 0, 0);
    if (thread) {
        CloseHandle(thread);
    } else {
        launch_log("4.0: the lobby intents' thread did not start: lobby moves stay the player's.", 0, 0, "");
    }
}

/* ------------------------------------------------------------ 4.0 (A3): POST /local/v1/game/state
   What the game is doing (the launcher's docs/HOOK.md 4.2 A3; game_state.h: the body, the mode and the schedule), on its own
   thread while online: on every change (never two posts within 500 ms) and at least every 10 s; a 404 (an older launcher) holds
   it for 60 s, any other failure keeps the 10 s cadence. Each new kind of result is logged once. The game thread is never
   waited on: every input is a value another part of the hook already keeps. */
#define LAUNCH_V4_STATE_POLL_MS 200u
#define LAUNCH_V4_MOMATCH_MS 8000u /* a momatch request this recent: the game's own matchmaking is in flight */

static void launch_v4_state_env(FiStateEnv *env, char *seat_kind, size_t cap) {
    unsigned long long now = GetTickCount64(), momatch = (unsigned long long)launch_v4_momatch_at;
    env->matchmaking = momatch && now - momatch <= LAUNCH_V4_MOMATCH_MS;
    LONG screen = launch_v4_game_screen, lobby = launch_v4_game_lobby;
    env->watch_screen = screen < 0 || screen >= (LONG)FI_WATCH_SCREEN_UNKNOWN ? -1 : (int)screen;
    env->watch_lobby = lobby < 0 || lobby >= (LONG)FI_WATCH_SCREEN_UNKNOWN ? 0u : (unsigned)lobby;
    AcquireSRWLockShared(&launch_dev_lock);
    size_t k = 0;
    for (; launch_v4_seat_kind[k] && k + 1 < cap; ++k) seat_kind[k] = launch_v4_seat_kind[k];
    seat_kind[k] = 0;
    ReleaseSRWLockShared(&launch_dev_lock);
    env->seat_kind = seat_kind;
}

/* The running game's state now (FiGameOps report_state): 1 with `state`, 0 when the game reports none. */
static int launch_v4_state_now(FiState *state, char *seat_kind, size_t cap) {
    FiStateEnv env;
    launch_v4_state_env(&env, seat_kind, cap);
    const FiGameOps *game = fi_game_ops();
    return game->report_state && game->report_state(&env, state);
}

static DWORD WINAPI launch_v4_state_thread(void *unused) {
    (void)unused;
    static FiStateSchedule schedule;
    static char body[FI_STATE_BODY_MAX], answer[256];
    char seat_kind[8];
    while (!fi_launch_suspended()) {
        FiState state;
        if (!launch_v4_state_now(&state, seat_kind, sizeof(seat_kind))) return 0;
        size_t n = fi_state_json(&state, body, sizeof(body)), got = 0;
        unsigned long long now = GetTickCount64();
        if (fi_state_due(&schedule, now, body, n)) {
            fi_state_sent(&schedule, now, body, n);
            unsigned status = fi_lapi_send(L"POST", L"/local/v1/game/state", body, n, answer, sizeof(answer), &got);
            switch (fi_state_result(&schedule, GetTickCount64(), status)) {
            case FI_STATE_RESULT_OK:
                launch_log("4.0: the game's state is reported to the launcher (POST /local/v1/game/state, at least every 10 s).", 0,
                           0, "");
                break;
            case FI_STATE_RESULT_GONE:
                launch_log("4.0: the launcher has no game/state route (404, an older launcher): asked again every 60 s.", 0, 0, "");
                break;
            case FI_STATE_RESULT_REFUSED:
                launch_log("4.0: the launcher refused the game state's token (HTTP status ", 1, status, "); asked again every 10 s.");
                break;
            case FI_STATE_RESULT_STATUS:
                launch_log("4.0: the launcher took the game state with HTTP status ", 1, status, "; asked again every 10 s.");
                break;
            case FI_STATE_RESULT_NO_ANSWER:
                launch_log("4.0: the launcher's local API does not answer the game state; asked again every 10 s.", 0, 0, "");
                break;
            default:
                break;
            }
        }
        Sleep(LAUNCH_V4_STATE_POLL_MS);
    }
    launch_log("4.0: online ended: the game's state is no longer reported.", 0, 0, "");
    return 0;
}

static void launch_v4_state_start(void) {
    static volatile LONG started;
    if (InterlockedExchange(&started, 1)) return;
    HANDLE thread = CreateThread(0, 0, launch_v4_state_thread, 0, 0, 0);
    if (thread) {
        CloseHandle(thread);
    } else {
        launch_log("4.0: the game state's thread did not start: the launcher sees no game state.", 0, 0, "");
    }
}

/* The DEV session (and 4.0's): the seat's poll and the lease's re-arm, until online is suspended. */
static void launch_dev_session(void) {
    static char token[LAUNCH_MAX_TOKEN + 1];
    unsigned long long rearm = GetTickCount64() + LAUNCH_DEV_REARM_MS;
    unsigned long long seat_at = GetTickCount64(), seat_next = seat_at + LAUNCH_V4_POLL_MS;
    while (!fi_launch_suspended()) {
        launch_check_expiry();
        if (GetTickCount64() >= rearm && !fi_launch_suspended()) {
            AcquireSRWLockExclusive(&launch_lock);
            size_t n = text_length(launch_token);
            memory_copy(token, launch_token, n + 1);
            ReleaseSRWLockExclusive(&launch_lock);
            if (n) (void)launch_set_token((const unsigned char *)token, n, launch_unix_now() + LAUNCH_LOCAL_TTL);
            fi_udp_zero(token, sizeof(token));
            rearm = GetTickCount64() + LAUNCH_DEV_REARM_MS;
        }
        if (fi_launch_v4() && !fi_launch_suspended()) {
            unsigned long long at = GetTickCount64();
            if (at >= seat_next || (launch_v4_seat_now && InterlockedExchange(&launch_v4_seat_now, 0)) ||
                (at < (unsigned long long)launch_v4_hurry_until && at >= seat_at + LAUNCH_V4_HURRY_MS)) {
                launch_v4_tick();
                seat_at = at;
                seat_next = at + LAUNCH_V4_POLL_MS;
            }
            /* watching first: a new watch sets it only after its deadline, so that deadline is the one read here */
            if (launch_v4_watching && at >= (unsigned long long)launch_v4_hurry_until &&
                InterlockedExchange(&launch_v4_watching, 0)) {
                launch_log("4.0: the seat watch ended: the launcher's seat is asked every 20 s again.", 0, 0, "");
            }
        }
        Sleep(LAUNCH_DEV_SEAT_POLL_MS);
    }
    AcquireSRWLockExclusive(&launch_dev_lock);
    launch_dev_endpoint_text[0] = 0;
    launch_dev_candidates_text[0] = 0;
    ReleaseSRWLockExclusive(&launch_dev_lock);
    fi_udp_context_clear();
    launch_log(fi_launch_v4() ? "4.0: online ended; the launcher's seat is no longer asked."
                                : "M1 DEV: online ended; the seat file is no longer read.",
               0, 0, "");
}

/* --------------------------------------------------------------- thread */


/* The game has to start again (a profile or setting change that needs a new process): the
   launcher does it (it holds the session and the saves), so instead of starting azimuth.exe
   here the hook asks with RelaunchRequest{reason} and exits with EXIT_RELAUNCH, which the
   launcher's exit classification turns into a new launch (ORCHESTRATOR.md 1.5, B10). The
   frame gets 2 s to go; the exit code alone is enough when the pipe is gone. */
/* 4.0: no RelaunchRequest frame (no pipe): the exit code alone */
void fi_launch_relaunch(unsigned reason) {
    if (fi_launch_suspended()) return;
    launch_log("4.0: the game must start again (reason ", 1, reason, "); no launcher pipe to ask: exit code 0x46490001.");
    ExitProcess(LAUNCH_EXIT_RELAUNCH);
}



/* 4.0: a launcher-protocol start that is neither the launcher's seat nor M1 DEV's environment (cfg.c makes none). */
static int launch_no_pipe(void) {
    launch_log("4.0: this build has no launcher pipe (FI_LAUNCH=v1;pipe= is not taken): offline.", 0, 0, "");
    launch_fail(LAUNCH_WHY_NO_PIPE);
    return 0;
}

static void launch_v4_overlay(void);

static DWORD WINAPI launch_thread(void *unused) {
    (void)unused;
    int online = 0;
    if (fi_launch_v4()) launch_v4_overlay(); /* the launcher's toasts in the game's frame, online or not (its own thread) */
    if (!launch_resolve()) {
        log_append("LAUNCH: Kernel32 has no GetSystemTimeAsFileTime: offline.\r\n");
        launch_fail(LAUNCH_WHY_NO_PIPE);
    } else {
        online = fi_launch_v4() ? launch_v4_handshake() : launch_no_pipe(); /* 4.0: the launcher's local API, no pipe */
    }
    azimuth_account_launch_done();
    if (online && fi_launch_dev()) {
        if (fi_launch_v4()) {
            fi_launch_v4_intents_start(); /* H8: the launcher's lobby intents */
            launch_v4_state_start();      /* A3: POST /local/v1/game/state */
        }
        launch_dev_session();
        return 0;
    }
    return 0;
}

/* The overlay loader (ORCHESTRATOR.md 4.2, include/fi_overlay.h of fi-launcher-overlay): the
   launcher names forzamp-overlay.dll and its SHA-256; a worker thread checks the file, loads it
   (LoadLibraryExW with the full path, never in DllMain) and calls fi_overlay_start once. The
   overlay talks to the launcher on its own -ui pipe; Capture{4, ok} tells the launcher. */
/* LaunchOverlayHost: overlay_host.h (ABI 2: 48 bytes, no voice) */
typedef int (*LaunchOverlayStart)(const LaunchOverlayHost *host);


/* The overlay DLL once fi_overlay_start accepted it (it is never unloaded). */
static void *volatile launch_overlay_module;

/* An optional export of the started overlay (gamer_card.c: fi_overlay_player_card), or 0. */
void *fi_launch_overlay_export(const char *name) {
    HMODULE dll = (HMODULE)launch_overlay_module;
    return dll ? (void *)GetProcAddress(dll, name) : 0;
}


/* 4.0 (the ForzaMP launcher's docs/HOOK.md 3.2, its docs/contracts/LAUNCHER_API.md "In-game toasts"): the overlay draws the
   launcher's toasts in the game's frame, on Windows and under Proton. The launcher installs it as
   <Azimuth>\data\forzamp\forzamp-overlay.dll; it is loaded from there with no SHA-256 check (the launcher repairs its
   files), on a worker thread, never in DllMain, and started once with the local API's port and token (the session file's).
   No file: the launcher's own window shows its toasts. The 3.x overlay refuses this host (no UI pipe), and this hook never
   gives it its pipe: a 3.x DLL put there leaves the game untouched. */
static void launch_v4_overlay_log(const char *line) {
    char text[512];
    text[0] = 0;
    launch_text_add(text, sizeof(text), "OVERLAY: ");
    launch_text_add(text, sizeof(text), line);
    launch_text_add(text, sizeof(text), "\r\n");
    log_append(text);
}

static DWORD WINAPI launch_v4_overlay_thread(void *unused) {
    (void)unused;
    static wchar_t path[PATH_CAPACITY];
    static char token[160];
    unsigned port = 0;
    if (!fi_lapi_overlay(path, PATH_CAPACITY, &port, token, sizeof(token))) {
        fi_udp_zero(token, sizeof(token));
        return 0;
    }
    if (GetFileAttributesW(path) == INVALID_FILE_ATTRIBUTES) {
        fi_udp_zero(token, sizeof(token));
        launch_log("4.0: no overlay (data\\forzamp\\forzamp-overlay.dll): the launcher's own window shows its toasts.", 0, 0, "");
        return 0;
    }
    HMODULE dll = LoadLibraryExW(path, 0, LOAD_WITH_ALTERED_SEARCH_PATH);
    if (!dll) {
        fi_udp_zero(token, sizeof(token));
        launch_log("4.0: the overlay could not be loaded (error ", 1, GetLastError(), "): the launcher's own window shows its toasts.");
        return 0;
    }
    LaunchOverlayStart start = (LaunchOverlayStart)(void *)GetProcAddress(dll, "fi_overlay_start");
    if (!start) {
        fi_udp_zero(token, sizeof(token));
        launch_log("4.0: the overlay DLL has no fi_overlay_start.", 0, 0, "");
        return 0;
    }
    LaunchOverlayHostV4 host = {{LAUNCH_OVERLAY_ABI, (unsigned)sizeof(LaunchOverlayHostV4), L"", 0, launch_v4_overlay_log, LAUNCH_OVERLAY_V4, 0},
                                port, 0, token};
    int result = start(&host.base);
    fi_udp_zero(token, sizeof(token)); /* the overlay copied it */
    if (result == 0) InterlockedExchangePointer((void *volatile *)&launch_overlay_module, dll);
    launch_log(result == 0 ? "4.0: overlay started: the launcher's toasts are drawn in the game (GET /local/v1/toasts)."
                           : "4.0: fi_overlay_start refused (",
               result != 0, (unsigned long long)(long long)result,
               result == 0 ? "" : "): not the 4.0 overlay? The launcher's own window shows its toasts.");
    return 0;
}

static void launch_v4_overlay(void) {
    static volatile LONG started;
    if (InterlockedExchange(&started, 1)) return; /* one overlay per process */
    HANDLE thread = CreateThread(0, 0, launch_v4_overlay_thread, 0, 0, 0);
    if (!thread) {
        launch_log("4.0: the overlay's loader thread could not start.", 0, 0, "");
        return;
    }
    CloseHandle(thread);
}


/* OD-118: the launcher's Play offline (FI_LAUNCH=v1;offline) has no session pipe and no Overlay
   frame, so the launcher names the overlay in the environment instead: FI_OFFLINE_OVERLAY (its full
   path), FI_OFFLINE_OVERLAY_SHA256 (64 hex) and FI_OFFLINE_UI (the 32-hex nonce of its -ui pipe,
   served by the launcher for this process). The same SHA-256 check and loader as the Overlay frame;
   the overlay is told it is an offline session (FI_OVERLAY_OFFLINE). Absent: no overlay, as before. */
/* 4.0: no overlay from the old launcher's Play offline (its -ui pipe is gone); the headless overlay is H4's. */
int fi_launch_offline_overlay(void) {
    if (GetEnvironmentVariableW(L"FI_OFFLINE_OVERLAY", 0, 0)) {
        launch_log("4.0: FI_OFFLINE_OVERLAY is set but this build loads no overlay for it; no overlay.", 0, 0, "");
    }
    return 0;
}

/* account.c, instead of the Beta account thread: 1 when the thread runs. */
int fi_launch_start(const wchar_t *bin) {
    size_t n = 0;
    while (bin[n] && n + 1 < ARRAY_COUNT(launch_bin)) {
        launch_bin[n] = bin[n];
        ++n;
    }
    launch_bin[n] = 0;
    InterlockedExchange(&launch_state, LAUNCH_WAITING);
    fi_watchdog_start(); /* W-13: armed by the pipe thread's first heartbeat */
    HANDLE thread = CreateThread(0, 0, launch_thread, 0, 0, 0);
    if (!thread) {
        log_append("LAUNCH: the launch thread could not start: offline.\r\n");
        launch_fail(LAUNCH_WHY_NO_PIPE);
        return 0;
    }
    CloseHandle(thread);
    return 1;
}

/* The game asked who plays and the launcher has not answered in time: the session stays offline
   (an identity read now cannot change later). 1 when it did; 0 when the session went online just
   now (the caller waits for it). */
int fi_launch_late(void) {
    LONG before = InterlockedCompareExchange(&launch_state, LAUNCH_LATE, LAUNCH_WAITING);
    if (before == LAUNCH_WAITING) {
        InterlockedExchange(&launch_why, LAUNCH_WHY_LATE);
        log_append("LAUNCH: the game asked who plays before the launcher answered (5 s): offline this session.\r\n");
        return 1;
    }
    return before != LAUNCH_ONLINE;
}

int fi_launch_online(void) {
    return launch_state == LAUNCH_ONLINE;
}
