/* ForzaMP hook, GPL-3.0-or-later (see LICENSE).

   W8: FM5's behaviour (games/game_ops.h); its row is profile.h's. */
#include "fm5.h"
#include "state.h"

/* A3: its watch rows' screen and lobby kind (profile.h, Event 9 and 10), the momatch note and the seat's kind. */
static int fm5_report_state(const FiStateEnv *env, FiState *state) {
    FiStateInput in = {env->watch_screen, env->watch_lobby, env->matchmaking, env->seat_kind};
    fi_fm5_state_of(&in, state);
    return 1;
}

const FiGameOps fi_fm5_ops = {
    .id = "fm5",
    .lobby_intent = fi_fm5_lobby_intent,
    .report_state = fm5_report_state,
};
