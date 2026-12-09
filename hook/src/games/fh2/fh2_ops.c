/* ForzaMP hook, GPL-3.0-or-later (see LICENSE).

   W8: FH2's behaviour (games/game_ops.h); its row is profile.h's. */
#include "fh2.h"
#include "state.h"

/* freeroam.c azimuth_apply_freeroam, with free roam on: the entry's waits, car meets and follow. */
static void fh2_install_free_roam(unsigned char *image) {
    fi_free_roam_waits_apply(image);
    fi_carmeet_apply(image);
    fi_follow_apply(image);
}

/* runtime.c, after the network, free roam and the account: FH2's modules, in this order. */
static void fh2_install_modules(unsigned char *game_image) {
    /* OD-73: no game page, menu or text is edited any more; the language is only read */
    azimuth_lang_apply(game_image);
    azimuth_apply_expansions(game_image);
    azimuth_apply_events(game_image);
    azimuth_apply_economy_probe(game_image);
    azimuth_apply_no_game_clips(game_image);
    fi_carstate_apply(game_image);
    fi_livery_apply(game_image);
    fi_livery_share_apply(game_image); /* T19: the share's preview (OD-138) */
    fi_game_ready_apply(game_image);
    fi_gamer_card_apply(game_image); /* OD-112: PLAYER DETAILS opens the overlay's player pane */
    fi_player_actions_apply(game_image); /* OD-193 F-2: friend and report items in PLAYER ACTIONS */
    fi_activity_apply(game_image);   /* OD-121: the activity report on RetrieveForUser */
}

/* A3: the rich-presence screen (activity.c), the lobby type the game connected its world with and its own search
   (follow.c), and the momatch note and the seat's kind every game shares. */
static int fh2_report_state(const FiStateEnv *env, FiState *state) {
    FiStateInput in;
    in.matchmaking = env->matchmaking;
    in.screen = fi_activity_screen_now();
    in.lobby = fi_follow_v4_connected();
    in.matchmaking |= fi_follow_v4_searching();
    in.seat_kind = env->seat_kind;
    fi_fh2_state_of(&in, state);
    return 1;
}

const FiGameOps fi_fh2_ops = {
    .id = "fh2",
    .livery_compatibility = azimuth_apply_livery_compatibility,
    .install_free_roam = fh2_install_free_roam,
    .install_modules = fh2_install_modules,
    .after_extraoptions = azimuth_expansions_after_eo,
    .expansions_granted = azimuth_expansions_granted,
    .profile_sync_held = azimuth_progress_hold,
    .livery_request = fi_livery_route,
    .livery_answer = fi_livery_reply,
    .activity_header = fi_activity_header,
    .activity_answer = fi_activity_answer,
    .relay_carstate = azimuth_carstate_received,
    .relay_roster = fi_watch_roster,
    .game_datagram = fi_follow_datagram,
    .world_datagram = fi_watch_datagram,
    .world_leaving = fi_race_conn_teardown,
    .world_left = fi_follow_left,
    .main_update_ticking = fi_game_ready_ticking,
    .livery_receiver_ready = fi_livery_remote_ready,
    .session_ended = fi_watch_stop,
    .lobby_intent = fi_follow_lobby_intent,
    .report_state = fh2_report_state,
};
