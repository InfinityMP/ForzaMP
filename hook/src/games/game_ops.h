/* ForzaMP hook, GPL-3.0-or-later (see LICENSE).

   W8: what a game does, behind one interface. Each game fills one FiGameOps in its own folder (src/games/<game>/<game>_ops.c);
   its profile row (src/games/<game>/profile.h) stays data. Shared code asks the selected game's ops (fi_game_ops) or reads its
   row, never which game it is (tools/check_game_names.py). A NULL slot means the game does not have that behaviour: the shared
   code then does what the slot's comment says, which is what it did for every game without it before the games became
   modules. */
#ifndef FI_GAME_OPS_H
#define FI_GAME_OPS_H
#include "../forzamp/game_state.h"

/* A lobby intent of the launcher's (GET /local/v1/lobby/intent, launch.c), for the running game. */
enum { FI_INTENT_MOVE = 1, FI_INTENT_LEAVE, FI_INTENT_CANCEL };
typedef struct FiIntent {
    unsigned long long seq;
    int action;              /* FI_INTENT_* */
    unsigned lobby;          /* a move: its activity's lobby type, 2 online free roam (also none named), 1 Road Trip, 0 another */
    const char *lobby_id;    /* its lobbyId (not NUL-terminated), 0 none */
    size_t lobby_id_size;
    /* a move into a private lobby made in the game: its gameSession {scid, templateName, name} (CR-S174, the host's session
       as the game wrote it; forzamp/session_ready.h's parts, checked), each 0 without one */
    const char *scid, *template_name, *session_name;
    int (*seat_is)(const char *lobby_id, size_t size); /* that is the launcher's current lobby seat */
    void (*seat_first)(void);       /* the new lobby seat first (the proxy's endpoint and FIUP context), hurried for 10 s */
    void (*joining)(const char *session_name); /* the game is about to join that session: its own writes of it are logged */
    void (*log)(const char *text);  /* one "LAUNCH: <text>" line */
} FiIntent;

typedef struct FiGameOps {
    /* The launcher's name for the game ("game" in POST /local/v1/game/state and in a lobby intent). */
    const char *id;

    /* ---- the start (runtime.c fi_runtime_initialize), in this order */
    /* Before the network: Azimuth's livery compatibility. NULL: nothing. */
    void (*livery_compatibility)(void);
    /* freeroam.c azimuth_apply_freeroam, with free roam on: the game's own free roam patches. NULL: only the shared Winsock and
       WinRT replacements. */
    void (*install_free_roam)(unsigned char *image);
    /* After the network, free roam and the account: the game's modules at its addresses. NULL: "GAME: <name>; the game modules
       stay off." */
    void (*install_modules)(unsigned char *image);
    /* The first game callback after the player's ExtraOptions patched the game (runtime.c fi_game_first), after the hook looked
       at ExtraOptions (fi_eo_detect). NULL: neither runs. */
    void (*after_extraoptions)(void);

    /* ---- the account (account.c) */
    /* The profile has the Storm Island expansion (the launcher ticket's word). NULL: nothing. */
    void (*expansions_granted)(void);

    /* ---- the game's requests (net.c) */
    /* 1: a profile sync beyond what play earns, held (answered as the server answers an UpdateAll). NULL: never held. */
    int (*profile_sync_held)(const wchar_t *headers, const void *body, size_t size);
    /* In a launcher session: a request before it is forwarded, and its answer, for the game's livery calls. NULL: nothing. */
    int (*livery_request)(const wchar_t *headers, const unsigned char *body, size_t size);
    void (*livery_answer)(const wchar_t *headers, const unsigned char *request_body, size_t request_size, unsigned status,
                          const unsigned char *reply, size_t reply_size);
    /* In a launcher session: the X-Fi-Activity header line a request carries (its length, 0 none), and the server's
       X-Fi-Activity-State on its answer. NULL: no header, the answer's state is not read. */
    size_t (*activity_header)(const wchar_t *request_headers, wchar_t *out, size_t cap);
    void (*activity_answer)(const wchar_t *response_headers);

    /* ---- the world (proxy.c, livery_world.c, freeroam.c) */
    /* From the world's relay, its source checked: another player's car state (STUN kind 0x3E91) and the world's roster
       (0x3E95). NULL: dropped. */
    void (*relay_carstate)(const unsigned char *data, int size);
    void (*relay_roster)(const unsigned char *data, int size);
    /* The joiner's proxy: each datagram the game sends its world, and each the world sends the game, before it is passed
       on. NULL: passed on only. */
    void (*game_datagram)(const unsigned char *data, size_t size);
    void (*world_datagram)(const unsigned char *data, size_t size);
    /* The game's association with its world is destroyed: before the proxy stops, and after. NULL: nothing. */
    void (*world_leaving)(void);
    void (*world_left)(void);
    /* 1 once the game's main update is detoured (freeroam.c then watches the Party calls it settles). NULL: never. */
    int (*main_update_ticking)(void);

    /* ---- the launcher link (launch.c) */
    /* Capture.what 5 (CR-L29): the remote-paint receiver boundary is installed. NULL: 0. */
    int (*livery_receiver_ready)(void);
    /* The launcher session ended (suspended). NULL: nothing. */
    void (*session_ended)(void);
    /* A lobby intent for this game (its id named, or none named), carried out: its answer's reason ("started" and "already"
       are ok, anything else is not). NULL: every intent is "manual" (the player's). */
    const char *(*lobby_intent)(const FiIntent *intent);
    /* POST /local/v1/game/state (forzamp/game_state.h): 1 and the game's state from what every game shares, at most every
       200 ms. NULL: the game reports nothing (the state thread ends). */
    int (*report_state)(const FiStateEnv *env, FiState *state);
} FiGameOps;

/* The selected game's ops (registry.c; the registry's first game's when none is selected). */
const FiGameOps *fi_game_ops(void);
#endif
