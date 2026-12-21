/* ForzaMP hook, GPL-3.0-or-later (see LICENSE).

   The interface between the hook's modules (src/forzamp). Function names keep the azimuth_
   prefix of the Beta line (0.2.74+fh2online.N), whose code this is; the new modules use fi_. */
#ifndef FI_FORZAMP_H
#define FI_FORZAMP_H
#include "../core/azimuth_host.h"
#include "../core/forzamp_base.h"
#include "../games/game_ops.h"

/* W-13 (watchdog.c): the hang watchdog. The launcher pipe thread beats with each 1 Hz Capture
   lease and disarms at its end; a beat missing 3 s dumps every thread's stack and the hook's locks
   to forzamp.log. Started with the launcher session (fi_launch_start). */
int fi_watchdog_start(void);
void fi_watchdog_beat(void);
void fi_watchdog_disarm(void);
/* The hook's SRW locks, watched (owner, shared count, last waiter) for the dump. Built with
   FI_LOCK_WATCH (build.py, the DLL only), every Acquire/Release in src/forzamp goes through
   these; unit tests that compile one module keep the plain Windows calls. */
void fi_lock_exclusive(SRWLOCK *lock, const char *name);
void fi_unlock_exclusive(SRWLOCK *lock);
void fi_lock_shared(SRWLOCK *lock, const char *name);
void fi_unlock_shared(SRWLOCK *lock);
#ifdef FI_LOCK_WATCH
#define AcquireSRWLockExclusive(lock) fi_lock_exclusive((lock), #lock)
#define ReleaseSRWLockExclusive(lock) fi_unlock_exclusive(lock)
#define AcquireSRWLockShared(lock) fi_lock_shared((lock), #lock)
#define ReleaseSRWLockShared(lock) fi_unlock_shared(lock)
#endif

int fi_launch_relay_network_hint(const unsigned char *payload,size_t size);
int fi_launch_udp_diagnostic(const unsigned char *payload,size_t size);
int azimuth_proxy_relay_candidates(const unsigned char *payload,size_t size);
/* CR-S57 joiner relay fallback, back for player-hosted lobbies (OD-253 CR-L54, DEDICATED_SERVER.md 5.1):
   RelayLeg (launcher frame 0x1d) in, RelayFallback (0x1e) out. */
int azimuth_proxy_relay_leg(const unsigned char *payload,size_t size);
void azimuth_proxy_relay_leg_clear(void);
int fi_launch_relay_fallback(const unsigned char grant[16],unsigned state);
/* CR-L41.3 Discord presence (launch.c): Progress (0x21) after an UpdateAll the hook lets through,
   Car (0x22) from the readiness sample's current car key (current+0x40, `now_ms` GetTickCount64);
   each sent only in a live session and only when changed (Car also held 1 s and at most one per
   5 s; a key <= 0 never). */
int fi_launch_progress(unsigned level, unsigned long long credits);
int fi_launch_car(int car_key, unsigned long long now_ms);

/* cfg.c: <Azimuth>\ForzaMP.cfg. [hook] is the hook's (PLAN.md "ForzaMP.cfg [hook]"), read
   once at start (and written once, when the section is missing, from the older hooks'
   data\bin\FH2_ExtraOptions.ini). */
enum { FI_NET_OFF, FI_NET_CAPTURE, FI_NET_PROXY };
enum { FI_CARSTATE_AUTO, FI_CARSTATE_OFF };
enum { FI_LANG_AUTO, FI_LANG_EN, FI_LANG_PT_BR };
enum { FI_CFG_NONE, FI_CFG_UTF16LE, FI_CFG_UTF8, FI_CFG_UTF8_BOM, FI_CFG_ANSI };
typedef struct {
    int net_mode;             /* NetMode: FI_NET_* (default Proxy) */
    wchar_t server[256];      /* Server (default https://api.infinity-horizon.com) */
    int auto_update;          /* AutoUpdate 0/1 (1) */
    int freeroam;             /* FreeRoam 0/1 (1) */
    wchar_t freeroam_world[128]; /* FreeRoamWorld host:port ("") */
    int carstate;             /* CarState: FI_CARSTATE_* (auto) */
    int language;             /* Language: FI_LANG_* (auto) */
    int log;                  /* Log 0/1 (1) */
    int encoding;             /* FI_CFG_*: how ForzaMP.cfg is written (FI_CFG_NONE: no file) */
    int has_hook_section;     /* the file has [hook] now */
    int launch;               /* FI_LAUNCH_*: started by the launcher (FI_LAUNCH set) */
    unsigned char launch_nonce[16]; /* FI_LAUNCH_PROTOCOL: the nonce of v1;pipe= (never logged) */
    /* FI_SEAT_*: a FI_LAUNCH_PROTOCOL start whose game session is the seat's, without the launcher pipe (launch.c):
       M1 DEV (OD-254, FI_LAUNCH=v1;dev, the DEV client's environment) or 4.0 (the ForzaMP launcher's local API) */
    int launch_dev;
} FiConfig;
enum { FI_SEAT_NONE, FI_SEAT_DEV, FI_SEAT_V4 };
/* PROTOCOL: v1;pipe=<nonce>, online through launch.c; every other value plays offline. */
enum { FI_LAUNCH_NONE, FI_LAUNCH_OFFLINE, FI_LAUNCH_PROTOCOL, FI_LAUNCH_MALFORMED, FI_LAUNCH_FILE };
void fi_cfg_load(const wchar_t *root, const wchar_t *bin);
const FiConfig *fi_cfg(void);
const wchar_t *fi_cfg_path(void);
/* 1 when this start moved the older hooks' data\bin\FH2_ExtraOptions.ini keys into [hook]
   (the first start after 0.2.74+fh2online.58, whose DLL had ExtraOptions' features inside). */
int fi_cfg_migrated(void);
/* Writes the CFG: lines of fi_cfg_load to forzamp.log (once it is open). */
void fi_cfg_flush_log(void);

int fi_game_ready(unsigned *generation);
/* OD-206 W9: a polled game's readiness (game_patches.h), published as the detoured one is: `first` and
   `second` are the identity whose change starts a new generation. */
void fi_game_ready_polled(int ready, void *first, void *second);
/* The same from a game's own sample (games/fh2/main_update.c): `player`, `record`, `car` and `garage_id` are its identity; and
   when the last sample was taken (GetTickCount64, 0 never). */
void fi_game_ready_observe(int ready, void *player, void *record, void *car, unsigned garage_id, unsigned long long now);
unsigned long long fi_game_ready_sampled(void);
/* OD-239 8 (game_patches.h): every session's Azimuth save rows (Azimuth's main save User_9000000000000), online and offline,
   before the game reads its identity (one kind of profile, the player's own Azimuth profile). 1 applied, 0 the game has no rows yet (logged: it plays on
   its per-XUID container), -1 refused (nothing written, logged): the caller then calls azimuth_account_azimuth_save_refused. */
int fi_game_azimuth_save(void);
/* account.c (OD-239 #7): a session whose save rows were refused ends before the game reads a save, exit 0x46490006
   (LaunchPlan.cs ExitDisposition.AzimuthSaveRefused), online and offline alike; never returns. */
void azimuth_account_azimuth_save_refused(void);
void azimuth_apply_network(const wchar_t *directory);
/* net.c (4.0): the selected game's map rows (game_profile.h map_patches), once, as the image is mapped, right after
   azimuth_apply_network, only while the game's requests are meant for the ForzaMP server */
void fi_game_map_patches(void);

/* net.c: NetMode=Proxy with the network layer written. */
int azimuth_net_proxy_enabled(void);

/* launch.c: the launcher's session (FI_LAUNCH=v1;pipe=<nonce>, ONLINE_OFFLINE.md section 3). */
int fi_launch_protocol(void);
/* M1 DEV (OD-254, DEV builds only) and 4.0 (FI_V4): 1 for a start whose game session is the seat's (FI_LAUNCH=v1;dev:
   the DEV client's environment; 4.0: the ForzaMP launcher's POST /local/v1/seat), no launcher pipe.
   fi_launch_dev_endpoint: the current lobby seat's udpEndpoint text into `out` (its length, 0 without a seat).
   fi_launch_dev_refused: the server's own refusal of a game request (401 SESSION_NOT_FOUND ends online; 409
   SESSION_QUEUED/GAME_MISMATCH/... refuses that request): 1 when the game gets the offline answer. */
int fi_launch_dev(void);
size_t fi_launch_dev_endpoint(char *out, size_t cap);
/* The seat's udpCandidates: where else the same lobby may answer (a player's PC), "address:port" joined by commas. */
size_t fi_launch_dev_candidates(char *out, size_t cap);
int fi_launch_dev_refused(DWORD status, const unsigned char *body, size_t size);
/* 4.0 (docs/HOOK.md of the ForzaMP launcher, step 1): 1 for a start with the ForzaMP launcher (no FI_LAUNCH, and
   <Azimuth>\data\forzamp\forzamp.toml names the launcher's local API). */
int fi_launch_v4(void);
/* lapi.c: the ForzaMP launcher's local API on 127.0.0.1 (TARGETS.md "What the hook inside the game must speak").
   fi_lapi_load reads <root>\data\forzamp\forzamp.toml: 1 when it has launcher = "127.0.0.1:<port>" and
   launcher_token (kept in memory, never logged). fi_lapi_call: one request with Authorization: Bearer <token>; the
   HTTP status (0: no answer), the body into `out` (NUL-terminated, its length in `*size`; 0 when it did not fit). */
int fi_lapi_load(const wchar_t *root);
unsigned fi_lapi_call(const wchar_t *method, const wchar_t *path, char *out, size_t cap, size_t *size);
/* The same with a JSON body (`body_size` bytes, Content-Type: application/json; body 0: none). */
unsigned fi_lapi_send(const wchar_t *method, const wchar_t *path, const char *body, size_t body_size, char *out, size_t cap,
                      size_t *size);
/* The 4.0 overlay (the launcher's toasts in the game's frame): its path, <root>\data\forzamp\forzamp-overlay.dll, and what it
   needs to reach the local API itself (the port, the token into `token`: the caller zeroes it once the overlay copied it).
   1 when the session file named the local API, or on Infinity Launcher's start (online/online.h): then with port 0 and token
   "", the overlay asking this hook in-process (overlay_host.h lapi_send). */
int fi_lapi_overlay(wchar_t *path, size_t path_cap, unsigned *port, char *token, size_t token_cap);
/* Starts the launch thread (account.c, instead of the Beta account thread): 1 when it runs. */
int fi_launch_start(const wchar_t *bin);
/* launch.c (OD-118): the overlay named for the launcher's Play offline (FI_OFFLINE_OVERLAY*); 1 when loading. */
int fi_launch_offline_overlay(void);
/* offline_identity.c (OD-118): the launcher's Play offline profile, FI_OFFLINE_XUID/FI_OFFLINE_GAMERTAG; 1 when valid. */
int fi_offline_identity(const wchar_t *xuid, const wchar_t *gamertag, unsigned long long *value);
/* The game asked who plays before the handshake ended: 1 when the session is now offline for
   good, 0 when it went online in that same moment. */
int fi_launch_late(void);
/* The ticket checked out (the session went online, perhaps ended since). */
int fi_launch_online(void);
/* A live session: online, not ended by the game plane, the token not expired. */
int fi_launch_live(void);
/* CR-L32: terminal online quarantine; local identity/save ownership stays unchanged. */
int fi_launch_suspended(void);
/* Also denies UDP work at the token deadline, before the control thread's next turn. */
int fi_launch_network_allowed(void);
/* "X-Fi-Session: <token>\r\nX-Fi-Hook: <MOD_VERSION>" into `out`: its length, 0 without a live
   session. */
size_t fi_launch_headers(wchar_t *out, size_t cap);
/* The game plane answered `status` to a request sent with the session: 1 when the game gets the
   local offline 503 instead (401/403, CR-S4); a first 401 asks the launcher for a token. */
int fi_launch_refused(DWORD status);
/* Frames for the launcher, written by the launch thread: Event{kind, detail} (1 a save revision
   was written) and Capture{what, ok} (1 DXGI queue and swapchain, 4 the overlay's load). Nothing
   without a launcher session. */
void fi_launch_event(unsigned kind, const char *detail);
/* fi_launch_event kinds (the launcher's HookEvents): 3 the game joined a free roam world (detail
   "host:<port>" when it is this PC's own Lobby Engine on loopback, OD-253 CR-L54; "join" otherwise), 4 it left free roam, 6 a notice for
   the player (detail "<level>|<text>", level 0 info, 1 warning, 2 error; the text already in the
   game's language, cut at 250 bytes on a UTF-8 boundary): the launcher shows it as an overlay toast
   (OD-73, instead of the pause menu's lines). */
#define FI_EVENT_FREE_ROAM_ENTERED 3u
#define FI_EVENT_FREE_ROAM_LEFT 4u
#define FI_EVENT_NOTICE 6u
/* 7 (OD-121): the server's X-Fi-Activity-State for this session (detail "active|menu|idle|no_signal"
   with ";evict_in=N" while eviction is enforced): the launcher warns through the overlay. */
#define FI_EVENT_ACTIVITY 7u
/* OD-208: the game left the online world on its own (detail "cars": the car database changed); the launcher leaves the seat */
#define FI_EVENT_WORLD_LEFT 8u
/* OD-211 (CR-S102): the game's rich-presence screen id changed (detail its decimal id, 0..255; activity.c): the launcher's online
   toasts are not shown on a race screen */
#define FI_EVENT_SCREEN 9u
/* OD-224 (T-1108-L): the game's lobby kind changed (detail its decimal value, 0..255, 0 none; game_profile.h
   FI_WATCH_EVENT_LOBBY_KIND rows, FM5 only): the launcher ends a private lobby's seat when the game leaves it */
#define FI_EVENT_LOBBY_KIND 10u
/* the decimal detail of Event 9 and 10 into `out` (at least 4 bytes, NUL-terminated; past 255 it is 255); its length */
static inline size_t fi_event_decimal(unsigned value, char *out) {
    char digits[4];
    size_t n = 0, at = 0;
    if (value > 255) value = 255;
    do {
        digits[n++] = (char)('0' + value % 10);
        value /= 10;
    } while (value && n < 3);
    while (n) out[at++] = digits[--n];
    out[at] = 0;
    return at;
}
#define FI_NOTICE_INFO 0u
#define FI_NOTICE_WARNING 1u
#define FI_NOTICE_ERROR 2u
void fi_launch_notice(unsigned level, const char *utf8);


/* The world's own LAN socket for carstate.c: freeroam.c says when a world is joined and left. */
void azimuth_world_lan_entered(const void *remote);
void azimuth_world_lan_left(void);
int azimuth_world_lan_send(const void *data, int size);
void fi_launch_capture(unsigned what, int ok);
/* The game's own matchmaking ticket (a POST momatch .../hoppers/<name> of one of its row's hoppers): its FI_HOPPER_* kind, 0
   for anything else (the tickets' sub-paths included). */
int fi_launch_free_roam_request(const wchar_t *method, const wchar_t *url);
/* W1 (4.0): after the answer to a game request (net_worker.c): a matchmaking ticket's, or a write of a server-made session,
   makes the launcher's seat asked every second for 15 s, so a seat the server gives becomes the FIUP context at once. */
void fi_launch_seat_watch(const wchar_t *method, const wchar_t *url);
/* T34 (OD-182): the launcher's seat for a lobby kind (0 free roam, 1 car meet, 2 Road Trip) as a 3.x FreeRoamNeed handshake
   left it (1 ready, 0 none, FI_SEAT_CANCELLED after a CancelMatchmaking); 4.0 has no handshake: always -1 (unknown), and
   fi_launch_seat_ask, which asked the launcher again, is -1 too. */
#define FI_SEAT_CANCELLED (-2)
int fi_launch_seat(unsigned kind);
int fi_launch_seat_ask(unsigned kind, volatile LONG *aborted);
/* W-10: 0 only when the launcher's seat answer holds no lobby seat in a live session (launch.c); 1 otherwise. */
int fi_launch_lobby_pending(void);
/* T-L6 (OD-204, WORLDS_OFFICIAL 12.2), 4.0 (CR-S174): the game's session writes before they are forwarded: a lobby move's own
   write of the host's session, and a private create (logged once; forwarded as it is, the server makes the private lobby
   from it). fi_launch_private_kind: the private create predicate alone (3, or 0). */
void fi_launch_private_create(const wchar_t *method, const wchar_t *url, const unsigned char *body, size_t size);
unsigned fi_launch_private_kind(const wchar_t *method, const wchar_t *url, const unsigned char *body, size_t size);
/* T-L4 (OD-204, WORLDS_OFFICIAL 12.5): the game's Invite friends (SystemUI slot 9). 1: the launcher serves private lobbies
   (Capture{12, 1}): the slot completes locally and InviteFriends (0x29) asks the launcher for its friend picker. 0: forward the
   slot to Azimuth as before (an older launcher, or no private lobbies). */
int fi_launch_invite_friends(void);
/* W7b (OD-206, CR-S99 4, lobby spec 11.3-11.4, route 1; freeroam.c): fire the GameSessionReady delegate the game added at
   IPartyStatics slot 16 with an args object whose slot 6 hands out a MultiplayerSessionReference of exactly this session (sender
   NULL). Only for a profile with party_session_ready. Returns a session_ready.h FI_SESSION_READY_* result; `hresult` gets the
   failing HRESULT (S_OK otherwise). Every step is logged, without a XUID or a gamertag. */
unsigned fi_party_session_ready(const char *scid, const char *template_name, const char *name, unsigned *hresult);
/* W-10 (freeroam.c): the Party calls still watched (async, Started), logged with `why`; and
   follow.c's game-thread check after a CancelMatchmaking. */
void azimuth_freeroam_pending_log(const char *why);
/* ticket_guard.c (T34, OD-182): a "found" matchmaking ticket answer (GET momatch .../hoppers/
   {FreeRoam,CarMeet,RoadTrip}_qos/tickets/{id}) reaches the game only while the launcher holds a
   seat; otherwise the launcher is asked again and the answer says "searching" (the game polls it
   again; also once after a successful ask) or, after FI_TICKET_ASKS asks in one search or with
   online closed, "expired" (the game's own end of a search); after a CancelMatchmaking, "canceled".
   fi_ticket_guard_search: a new search (the hopper's POST) starts the asks again. The status the
   answer should carry instead, 0 to pass it through. Then the rewrite of
   the body (fi_ticket_rewrite: its new size, 0 when it does not fit). A target the game then leaves
   (a session directory PUT of members.me null on it before any association) is logged loudly:
   fi_ticket_guard_request on each forwarded request, fi_ticket_guard_associated from
   CreateAssociationAsync. */
#define FI_TICKET_ASKS 3u
int fi_ticket_hopper(const wchar_t *method, const wchar_t *url);
int fi_ticket_found(const unsigned char *body, size_t size, size_t *value_at);
size_t fi_ticket_target(const unsigned char *body, size_t size, char *name, size_t capacity);
const char *fi_ticket_guard_check(unsigned kind, const wchar_t *url, const unsigned char *body, size_t size,
                                  volatile LONG *aborted);
void fi_ticket_guard_search(unsigned kind);
size_t fi_ticket_rewrite(const unsigned char *body, size_t size, size_t value_at, const char *status, unsigned char *out,
                         size_t capacity);
void fi_ticket_guard_request(const wchar_t *method, const wchar_t *url, const unsigned char *body, size_t size);
void fi_ticket_guard_associated(void);
/* An optional export of the overlay the launcher had loaded (0 without one). */
void *fi_launch_overlay_export(const char *name);
/* proxy.c: the joiner's proxy socket has a world to forward to (freeroam_observe.c) */
int azimuth_proxy_world_ready(void);
/* RelaunchRequest{reason}, then ExitProcess(0x46490001): the launcher starts the game again
   (never returns). */
void fi_launch_relaunch(unsigned reason);
/* account.c: the handshake is over (the identity getters stop waiting). */
void azimuth_account_launch_done(void);
/* account.c: the identity of the launcher's ticket (xuid decimal, gamertag UTF-8; tier FI_TIER_*,
   display only). */
void azimuth_account_launch_identity(const char *xuid, const char *gamertag, int tier, int storm_island);
/* The header line(s) that authenticate the hook's requests: X-Fi-Session and X-Fi-Hook in a
   launcher session, nothing otherwise. Its length, 0 when there is none. */
size_t azimuth_account_auth_header(wchar_t *out, size_t cap);
/* net.c: the launcher ticket's server (https://host[:port]; http://127.0.0.1:port in a
   development build): 1 when it parses. */
int azimuth_net_set_launch_server(const char *url);

/* account.c: the player's identity (the launcher's ticket or offline profile; none without the launcher). */
void azimuth_apply_account(const wchar_t *directory);
const wchar_t *azimuth_account_token(void);
/* The same once the profile has been read (waits for it at the start, up to 30 s). */
const wchar_t *azimuth_account_token_wait(void);
/* The XUID this session plays as online (0 offline). */
unsigned long long azimuth_account_xuid_value(void);
/* FIUP proof material is private to authenticated control/proxy memory. */
unsigned long long fi_launch_server_unix(void);
void fi_udp_zero(void *memory, size_t size);
unsigned long long fi_udp_u64(const unsigned char *p);
void fi_udp_context_clear(void);
int fi_udp_context_set(const unsigned char *p, size_t n);
int fi_udp_context_get(unsigned char *out, unsigned long *serial);
int fi_udp_random(unsigned char *out, size_t n);
int fi_udp_valid(const unsigned char *p, size_t n);
int fi_udp_sign(unsigned char *p, size_t n, const unsigned char *key);
int fi_udp_verify(const unsigned char *p, size_t n, const unsigned char *key);
int azimuth_proxy_proof_mode(void);
/* proxy.c (F3): the joining player's UDP proxy between the game and a world on another
   PC (STUN, the FIUP proof, the source filter; a launcher session only, OD-208). start returns 1 with `local` (a 28-byte
   sockaddr_in6) when the game should send there instead of `world`. */
int azimuth_proxy_start(const void *world, void *local);
void azimuth_proxy_stop(void);
/* Sends to the world from the proxy's socket (the address the relay knows this player by); 0
   while there is no world (or no proxy). */
int azimuth_proxy_send_world(const void *data, int size);
/* carmeet_ticket.c: the CarMeet_qos POST's ticketAttributes (identifying keys left out) in one log line. */
void fi_carmeet_ticket_log(const unsigned char *body, size_t size);
/* net/net_observe.c: matchmaking and session directory answers in the log (observation only). The
   family of a URL by its host (momatch.* or sessiondirectory.*, ignoring case); whether an open
   line of that family is still within its own budget (GET and non-GET apart; a repeat of a polled
   request collapses into a count; past the budget, a count line at each power of two); one bounded
   answer line (a few safe fields of a JSON body, or the HRESULT when nothing answered), or a count
   when it equals the last answer of the same method and URL. */
enum { FI_NETOBS_NONE, FI_NETOBS_MOMATCH, FI_NETOBS_SESSIONDIRECTORY, FI_NETOBS_FAMILIES };
int fi_netobs_family(const wchar_t *url, size_t length);
int fi_netobs_open(int family, long id, const wchar_t *method, size_t method_length, const wchar_t *url,
                   size_t url_length);
void fi_netobs_answer(int family, long id, const wchar_t *method, size_t method_length, const wchar_t *url,
                      size_t url_length, int answered, unsigned status, HRESULT error, const unsigned char *body,
                      size_t size);
void fi_netobs_answer_text(char *out, size_t capacity, long id, unsigned status, const unsigned char *body,
                           size_t size);
/* A session document's members line ("NETWORK: session #<id> host=... gsp=... members: ..."; no
   identity, tokens as lengths); 0 when the body is not a session. Logged by fi_netobs_answer for
   sessiondirectory answers when it changed for the URL. */
int fi_netobs_session_text(char *out, size_t capacity, long id, const unsigned char *body, size_t size);
/* launch.c: the lobby intents' long poll (GET /local/v1/lobby/intent, POST /local/v1/lobby/moved), started once online. */
void fi_launch_v4_intents_start(void);
/* net.c: the game opened a momatch request (launch.c keeps its tick for game_state.h's FiStateEnv). */
void fi_launch_v4_momatch(void);
/* Observed (0x26) and PlayerParts (0x27) for the launcher (a game's Watch, FH2's watch.c). */
int fi_launch_peer_observation(unsigned long long xuid, unsigned kind, unsigned value, unsigned sustain_ms, unsigned rules_version,
                               unsigned peer_index, int per_car, unsigned held, unsigned car);
/* NR-6: another player's model and 43 part rows read from its relayed player object (PlayerParts, 0x27;
   flags bit 0 the model, bit 1 the parts, bit 2 a new object); 1 queued. */
int fi_launch_player_parts(unsigned long long xuid, unsigned peer_index, unsigned flags, unsigned model, const unsigned *parts);
/* The legacy or launcher-ticket gamertag used for local identity replies. */
const wchar_t *azimuth_account_gamertag(void);
void azimuth_account_force_notice(const char *english);
/* Translated Event 6 toast when connected to the launcher. Legacy Beta callers have no
   overlay connection and their notice is not displayed. */
void azimuth_account_set_notice(const char *english);
/* lang.c: ForzaMP's texts in Portuguese (Brazil) when the game runs in it, else in
   English. azimuth_tr / azimuth_tr8 look a text up by its English. The game's language is read
   from its string-table manager in `game_image` whenever a text is needed. */
void azimuth_lang_apply(unsigned char *game_image);
/* ForzaMP.cfg [hook] Language (FI_LANG_*): en / pt-BR fix it, auto follows the game. */
void azimuth_lang_force(int language);
int azimuth_lang_portuguese(void);
const wchar_t *azimuth_tr(const wchar_t *english);
const char *azimuth_tr8(const char *english);
/* update.c: the self-update, offered the server's latestHook / latestRelease. */
enum { UPDATE_NONE, UPDATE_AVAILABLE, UPDATE_DOWNLOADING, UPDATE_INSTALLED };

/* net.c: an HSTRING made by Azimuth's WindowsCreateString. */
HRESULT azimuth_net_make_hstring(const wchar_t *text, void **out);
/* freeroam.c: free roam online ([FreeRoam] Enabled=1). The filter may wrap a WinRT
   class's statics that Azimuth answered; it returns 1 if it did. */
void azimuth_apply_freeroam(unsigned char *game_image);
int azimuth_freeroam_filter(const wchar_t *name, const void *iid, void **out);
/* rta.c (4.0; for a game whose row has fake_rta): the MessageWebSocket class and the DataWriter's IDataWriterFactory are wrapped so that
   the socket to wss://rta.xboxlive.com/connect is answered in the hook (rta.h); every other socket is Azimuth's. Replaces `*out`
   (Azimuth's factory, the caller's reference passes to the wrapper) and returns 1 when it did. */
int azimuth_rta_filter(const wchar_t *name, const void *iid, void **out);
/* qos_echo.c (4.0; for a game whose row has qos_echo): a UDP echo on 127.0.0.1:3075 for the game's QoS probes, on a thread of its own. Start
   returns at once; stop is for tests (the process end takes the thread with it). */
void fi_qos_echo_start(void);
void fi_qos_echo_stop(void);
/* A game's main update tick (FH2's main_update.c): logs and releases observed async calls that settled; without a tick
   (FiGameOps main_update_ticking) nothing is watched. */
void azimuth_freeroam_observe_tick(void);
/* Cuts the game's traffic to the world it is in (the car database changed). */
void azimuth_freeroam_cut(void);
void azimuth_freeroam_suspend(void);
/* 4.0 (the ForzaMP launcher's docs/HOOK.md 3.1, H2): the server runs every lobby, so this PC never hosts one (the game's
   loopback world is only noted, nothing is told). */
static inline void azimuth_world_launcher_host(unsigned port) { (void)port; }
static inline int azimuth_world_hosting(void) { return 0; }
static inline unsigned azimuth_world_port(void) { return 0; }
/* cardb.c:the SHA-256 of the game's car database (X-Fh2-CarDb), hashed on a thread at start (OD-208: players host no world). */
void azimuth_world_hash_car_db(const wchar_t *executable);
const wchar_t *azimuth_world_car_db_header(void);
/* Waits while the car database is still being hashed (at most `ms`). */
void azimuth_world_car_db_wait(unsigned ms);
/* account.c: whether the online profile has Storm Island (the launcher ticket's word). */
int azimuth_account_storm_island(void);

/* tier.c: the account's tier, display text only (OD-140: the "ForzaMP Racer" / "ForzaMP
   Supporter" badge; nothing routes or gates by it). The ticket's save line routes nothing either
   (OD-239 9, CR-S111): every game service goes to the server with or without it. */
enum { FI_TIER_VIP, FI_TIER_FREE };
enum { FI_ROUTE_PASS, FI_ROUTE_UNAVAILABLE };
void fi_tier_set(int tier);
int fi_tier(void);
/* Foreign XUIDs (owner via the Mac, 2026-10-19, GAME_PLATFORM §3a): in a launcher session only
   the chosen profile (`own`) writes to the server. A URL naming another XUID (xuid(N), xuid=N):
   reads sent (FI_ROUTE_PASS), writes 503 here (FI_ROUTE_UNAVAILABLE), with or without a save line. */
int fi_tier_foreign_route(const wchar_t *method, const wchar_t *url, unsigned long long own);

/* The ExtraOptions build headlight and roof sync supports: the player's ExtraOptions 0.2.98 (the
   TLS-helper hook on Azimuth 0.9.10), or, in ExtraOptions.ForzaMP (FI_EO_BUILD, OD-125/OD-127,
   Azimuth 1.0.4), the ExtraOptions 0.6.1 linked into this same winmm.dll: its version resource
   (FILEVERSION 0.6.1.0) and its Fh2TweaksStatus are this module's own. The gate compares only
   that numeric FILEVERSION (FI_EO_SUPPORTED_MS/LS, eo_detect.c); FI_EO_SUPPORTED is the label
   (the release plus the pinned upstream commit, T-1116), which build.py checks against its own
   ProductVersion. FI_EO_NAME is for forzamp.log, FI_EO_SHOWN for the player (azimuth_tr's tables
   are keyed by it, lang.c); FI_EO_W makes a wide literal of either. */
#ifdef FI_EO_BUILD
#define FI_EO_SUPPORTED_MS 0x00000006u
#define FI_EO_SUPPORTED_LS 0x00010000u
#define FI_EO_SUPPORTED "0.6.1+dae2380"
#define FI_EO_NAME "ExtraOptions.ForzaMP (ExtraOptions 0.6.1+dae2380)"
#define FI_EO_SHOWN "ExtraOptions.ForzaMP (ExtraOptions v0.6.1+dae2380)"
#else
#define FI_EO_SUPPORTED_MS 0x00000002u
#define FI_EO_SUPPORTED_LS 0x00620000u
#define FI_EO_SUPPORTED "0.2.98"
#define FI_EO_NAME "ExtraOptions 0.2.98"
#define FI_EO_SHOWN "ExtraOptions v0.2.98"
#endif
#define FI_EO_W_(text) L##text
#define FI_EO_W(text) FI_EO_W_(text)

/* eo_detect.c: the ExtraOptions in this process (looked at once, from the first game callback,
   when ExtraOptions has run): absent, the supported build (FI_EO_SUPPORTED) active or not,
   another version, or a winmm.dll that is not ExtraOptions. The FI_EO_0298_* names are kept from
   the first supported build; they mean FI_EO_SUPPORTED in either build. */
enum { FI_EO_ABSENT = 1, FI_EO_0298_OK, FI_EO_0298_INACTIVE, FI_EO_OTHER_VERSION, FI_EO_FOREIGN_WINMM };
typedef struct {
    int state;          /* FI_EO_* */
    char version[24];   /* FI_EO_SUPPORTED, another ("0.2.88"), or "(no version)" */
    char status[160];   /* its Fh2TweaksStatus text (the supported build only) */
    int on_disk;        /* <Azimuth>\winmm.dll exists (whether or not it is loaded) */
} FiEo;
void fi_eo_detect(void);
/* 0 until fi_eo_detect ran. */
const FiEo *fi_eo(void);
/* Headlight and roof sync: the supported ExtraOptions (FI_EO_NAME) active, and [hook] CarState
   is not off. */
int fi_eo_sync_enabled(void);
/* The "EO: ..." line of forzamp.log. */
const char *fi_eo_line(void);
/* The same for the player (English, for azimuth_tr), with the version appended by the caller
   when `*version_follows` (another version). */
const wchar_t *fi_eo_summary(int *version_follows);
/* lang.c (W11): fi_eo_summary's "installed but not active" text, English (0) or Portuguese (1), naming the selected
   game's ExtraOptions log (FiGameProfile.eo_log_name). */
const wchar_t *fi_eo_inactive_text(int portuguese);

/* runtime.c: called by every game callback of ours (the car update): the
   first call, which comes after the player's ExtraOptions (if any) has patched the game, runs
   what needs that (ExtraOptions' state, the expansions statement). */
void fi_game_callback(void);
/* The same from the game's first identity or network request (`where` is logged): as a fallback before any car
   updates. */
void fi_game_callback_from(const char *where);

#endif
