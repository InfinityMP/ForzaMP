/* ForzaMP hook, GPL-3.0-or-later (see LICENSE).

   FH2's own modules, as fh2_ops.c and each other call them (shared code reaches them only through FiGameOps). */
#ifndef FI_GAMES_FH2_H
#define FI_GAMES_FH2_H
#include "../../forzamp/forzamp.h"

/* free_roam_waits.c: the free roam entry's weather and traffic waits skipped (install_free_roam). */
void fi_free_roam_waits_apply(unsigned char *game);
/* lobby_intent.c: a launcher's lobby intent through follow.c's game-thread moves (FiGameOps lobby_intent). */
const char *fi_follow_lobby_intent(const FiIntent *intent);

void azimuth_apply_livery_compatibility(void);
void fi_game_ready_apply(unsigned char *game_image);
/* race_conn.c (T38b): the lobby's race connectivity (0 Undefined, 1 Online), read only. check: the
   build's bytes as expected; apply (from fi_game_ready_apply); read: the value, 0 when unreadable;
   tick (the main update's sample): a change is one bounded line; teardown: the value at the
   association's DestroyAsync, one bounded line. */
int fi_race_conn_check(const unsigned char *image);
void fi_race_conn_apply(unsigned char *image);
int fi_race_conn_read(int *value);
void fi_race_conn_tick(void);
void fi_race_conn_teardown(void);
void azimuth_apply_economy_probe(unsigned char *game_image);
/* events.c: an event entered in free roam online runs when the world's relay grants it; it goes
   back to free roam when the relay denies it, or does not answer within EV_ANSWER_WAIT_MS (races
   off, or an older relay). */
void azimuth_apply_events(unsigned char *game_image);
void azimuth_apply_no_game_clips(unsigned char *game_image);
/* livery.c: FiOverlayHost.livery_sync (the OD-65 pre-world upload, retired by CR-S59) answers
   FI_LIVERY_UNAVAILABLE at once: the server keeps the liveries. Codes as include/fi_overlay.h. */
#define FI_LIVERY_UNAVAILABLE (-3)
int fi_livery_sync(unsigned timeout_ms);
/* livery_world.c (CR-S59): net.c notes the game's livery calls here in a launcher session (1: a
   livery call, logged; nothing is answered here, every one goes to the server). */
int fi_livery_route(const wchar_t *headers, const unsigned char *body, size_t size);
void fi_livery_reply(const wchar_t *headers, const unsigned char *request_body, size_t request_size,
                     unsigned status, const unsigned char *reply, size_t reply_size);
/* The remote-paint receiver boundary, installed on the game image (runtime.c). Policy v1: mode 0
   only, a pass-through since CR-S59; Capture.what 5 reports this readiness. */
void fi_livery_apply(unsigned char *game_image);
/* livery_share.c (T19, OD-138): a share preview over 409600 bytes scaled down to an RGBA PNG by the
   overlay's fi_overlay_fit_png (game_stream.c), or the share goes without one; the Create stub's
   refusals logged. Install: bit 0 the preview detour, bit 1 the stub's. */
int fi_livery_share_install(unsigned char *game_image);
void fi_livery_share_apply(unsigned char *game_image);
int fi_livery_share_original_fits(unsigned size);
int fi_livery_remote_ready(void);
int fi_livery_remote_policy(unsigned mode);
/* OD-112: the game's PLAYER DETAILS opens the overlay's player pane instead of the system
   profile card (gamer_card.c; one vtable slot, guarded by the game build and its bytes). */
void fi_gamer_card_apply(unsigned char *game_image);
/* OD-193 F-2: the game's PLAYER ACTIONS offers ADD / REMOVE / ACCEPT / CANCEL FRIEND and REPORT PLAYER through the
   overlay's fi_overlay_player_* exports (player_actions.c; guarded by the game build, its bytes and slots). */
void fi_player_actions_apply(unsigned char *game_image);
/* activity.c (OD-121): the odometer, input idle and screen wrappers (launcher sessions only). */
void fi_activity_apply(unsigned char *game_image);
/* "X-Fi-Activity: v1.<seq>.<odo_m>.<idle_s>.<rp>" for a RetrieveForUser request (no CRLF): its
   length, 0 when nothing is sent. */
size_t fi_activity_header(const wchar_t *request_headers, wchar_t *out, size_t cap);
/* The response's X-Fi-Activity-State, if any: a new state goes to the launcher (Event 7). */
void fi_activity_answer(const wchar_t *response_headers);
/* progress.c: a profile sync (OnlineProfile.UpdateAll) beyond what play earns since the
   last one sent is held back (1); the totals it reads and the limit check, for the tests. */
int azimuth_progress_hold(const wchar_t *headers, const void *body, size_t size);
int azimuth_progress_read(const unsigned char *body, size_t size, unsigned out[4]);
int azimuth_progress_over(const unsigned base[4], const unsigned now[4], double hours);
/* carstate.c: the ExtraOptions headlights (0 the game's, 1 forced on, 2 forced off) and
   roof (0 closed, 1 open) of the players' cars, through the world's relay; only while the
   supported ExtraOptions (FI_EO_NAME) is active (fi_eo_sync_enabled). carstate_hook.c: the car update
   and animation event detours that read and show them. */
void fi_carstate_apply(unsigned char *game_image);
/* carmeet.c: car meet invitation joins and the online car meet entries (free roam on). */
void fi_carmeet_apply(unsigned char *game_image);
/* follow.c (OD-151): the game starts its own matchmaking for the launcher's FollowHost move
   (the player confirms with (X)). Applied with car meets (free roam on). */
void fi_follow_apply(unsigned char *game_image);
void fi_follow_host(unsigned lobby, unsigned is_public, int move);
/* The launcher's CancelMatchmaking (0x24): it gave up on its seat; the game's own matchmaking
   disconnect is sent on the module's next update (follow.c). */
void fi_follow_cancel(void);
/* The joiner's proxy: each datagram the game sends its world (an OpenConnection's lobby type is
   what the game is in; follow.c skips a start of it). fi_follow_left: an association destroyed; the
   game left its session unless it sent an OpenConnection in the last 3 s (the new connection's). */
void fi_follow_datagram(const unsigned char *data, size_t size);
void fi_follow_left(void);
/* 4.0 (H8, the launcher's docs/HOOK.md 4.2 A4): the launcher's lobby intents, carried out on the game thread by follow.c's
   Update detour. fi_follow_v4_move: the game's own matchmaking for `lobby` (1 Road Trip, 2 online free roam), and once the game
   found the session it is joined at once (the game's own NetworkMatchmakingJoinSession, the (X) of its prompt).
   fi_follow_v4_leave: the game leaves its online session (the game's NetworkSessionRequestDisconnect, as Horizon Solo).
   fi_follow_v4_cancel: the game's search is cancelled (as CancelMatchmaking). Each answers once through fi_follow_v4_result:
   FI_MOVE_PENDING until the game thread took it (fi_follow_v4_withdraw drops one it never took). */
enum { FI_MOVE_PENDING = 0, FI_MOVE_STARTED, FI_MOVE_ALREADY, FI_MOVE_IN_EVENT, FI_MOVE_NOT_READY, FI_MOVE_FAILED };
void fi_follow_v4_move(long seq, unsigned lobby);
void fi_follow_v4_leave(long seq);
void fi_follow_v4_cancel(long seq);
int fi_follow_v4_result(long seq);
int fi_follow_v4_withdraw(long seq);
/* The lobby type the game last connected its world with (0: none, its session left). */
unsigned fi_follow_v4_connected(void);
/* activity.c: the game's rich-presence screen is a race or an event's (FH2 4-8 and 18), as last sampled (0: not, or unknown). */
int fi_activity_racing(void);
/* 4.0 (the launcher's docs/HOOK.md 4.2 A3, POST /local/v1/game/state; game_state.h): FH2's matchmaking search runs (the module's
   entity at +0xc0, as follow.c's Update detour last saw it within 3 s); FH2's rich-presence screen id, -1 when the module did not
   tick within 5 s; net.c: the game opened a momatch request (launch.c keeps its tick). */
int fi_follow_v4_searching(void);
int fi_activity_screen_now(void);
/* watch.c (AC-2): in a Hardcore world the joiner measures the other players' cars against the
   launcher's rules (Watch, 0x25: fi_watch_rules, 0 when it does not parse; version 0 clears) and
   reports each ended episode (Observed, 0x26: fi_launch_peer_observation, 1 queued; `per_car`, NR-5:
   layout 2 with the held speed and the car ordinal, 0xFFFFFFFF unknown). The proxy
   passes each datagram the world sends the game (fi_watch_datagram) and the world's watch roster
   (fi_watch_roster, STUN kind 0x3E95 attribute 0xC0F7: peer index -> XUID). fi_watch_stop: the session ended. */
int fi_watch_rules(const unsigned char *payload, size_t size);
void fi_watch_datagram(const unsigned char *data, size_t size);
void fi_watch_roster(const unsigned char *data, int size);
void fi_watch_stop(void);
/* CR-L53 (MATCHMAKING_API §5f): the car state datagram. 0xC0F1 core layout 1 (lights, roof) as
   ever; 0xC0FC parts and signals (FH2 ANNA's: sent and applied only while FH2ANNA.dll is in this
   process); 0..2 0xC0FD mod blobs (only mods registered through include/infinity_carsync.h). */
#define FI_CS_PARTS_MASK 0x0fffu /* parts bits 0 roof .. 11 active aero */
#define FI_CS_BLOB_MAX 64
#define FI_CS_BLOBS_PER_DATAGRAM 2
typedef struct {
    unsigned char id, version, length;
    unsigned char bytes[FI_CS_BLOB_MAX];
} FiCarBlob;
typedef struct {
    unsigned char lights, roof, peer, flags;
    unsigned short sequence;
    unsigned long long xuid;
    int has_position;
    float position[3];
    int has_parts; /* a valid 0xC0FC came */
    unsigned char signals;
    unsigned short parts;
    int blob_count;
    FiCarBlob blobs[FI_CS_BLOBS_PER_DATAGRAM];
} FiCarState;
/* An up datagram (hook -> world) of `state` (lights, roof, sequence, xuid; has_parts, signals and
   parts; its blobs) into `out`: its length, 0 when it does not fit or a field is out of range. */
int fi_carstate_encode_up(unsigned char *out, int capacity, const FiCarState *state);
/* A down datagram (world -> hook): 1 with `state` filled when it holds a valid 0xC0F1 layout 1 of
   28 bytes; a 0xC0FC or 0xC0FD that breaks §5f's shape is left out (has_parts 0, no blob). */
int fi_carstate_decode_down(const unsigned char *data, int size, FiCarState *state);
/* FH2ANNA.dll is loaded in this process (looked at once a second). */
int fi_anna_loaded(void);
/* The local car's state (carstate_hook.c, each update of it): lights 0/1/2, roof 0/1, signals
   0 off / 1 hazards / 2 left / 3 right, parts as 0xC0FC's bits (bit 0 is the roof). */
void azimuth_carstate_local(int lights, int roof, int signals, unsigned parts);
void azimuth_carstate_received(const unsigned char *data, int size);
int azimuth_carstate_any(void);
/* car is no longer shown as a player's (not a network car, the game's own again, or its slot was
   reused): no player stays matched to it. */
void azimuth_carstate_unmatch(void *car);
/* Whether azimuth_carstate_wanted needs `car`'s position now (else it is passed NULL). */
int azimuth_carstate_needs_position(void *car);
/* What a remote player's car should show (has_parts only when it came with 0xC0FC and FH2 ANNA is
   loaded here). */
typedef struct {
    int lights, roof;
    int has_parts;
    unsigned signals, parts;
} FiCarWanted;
/* A ForzaCar that may be another player's (+0x4d08 kind 2, 3 or 5: neither the local player's 0 nor
   the AI's and traffic's 1/4; live test 2026-11-17: another human was kind 3, and kind 2 also covers
   drivatars and pooled session cars, so kind only pre-filters: the match is by position). The kind
   read goes to *kind (0xffffffff unreadable) when kind is not NULL. */
int fi_car_remote_kind(const void *car, unsigned *kind);
/* For the diagnostic line: a player with a fresh position and no car matched exists (cheap when not),
   and a car of another kind near it was seen. */
int azimuth_carstate_unmatched_fresh(void);
void azimuth_carstate_candidate(void *car, unsigned kind, const float position[3]);
/* What car `car` (fi_car_remote_kind, at `position`, NULL if unknown) should show, when it is a
   player's: 1 and the state, else 0. */
int azimuth_carstate_wanted(void *car, const float position[3], FiCarWanted *wanted);
/* carlights.c: daylight headlights of the player's car on presets of its own (CR-L53). With its
   headlights forced on it gets its own copies of its headlight presets (amount types 13 and 17,
   beams and glows) with a daylight threshold of 0, attached to its own light records; the shared
   per-model presets are never written (no same-model traffic lit). Remote cars: none in v1
   (OD-248 answers). fi_carlights_local: ExtraOptions' headlight_beams.c, each update of the car;
   fi_carlights_upload: called just before the game uploads the beams (glow 0) or glows (glow 1)
   of a scene (ExtraOptions.ForzaMP's upload detour): copies attached, released copies put back. */
void fi_carlights_bind(unsigned char *game_image);
void fi_carlights_local(void *car, int on);
void fi_carlights_upload(void *system, int glow);
int fi_game_ready_ticking(void);
/* expansions.c: Storm Island for profiles that have it (the server's /me lists it). */
void azimuth_apply_expansions(unsigned char *game_image);
void azimuth_expansions_granted(void);
/* The game's own statement may change when the player's ExtraOptions patches it (after our
   DllMain): called once from the first game callback (fi_game_callback). */
void azimuth_expansions_after_eo(void);
#endif
