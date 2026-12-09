/* ForzaMP hook, GPL-3.0-or-later (see LICENSE).

   4.0 (H8, the launcher's docs/HOOK.md 4.2 A4): FH2's lobby intents (FiGameOps lobby_intent), carried out by the game's own
   matchmaking on its game thread (follow.c's Update detour): a move into online free roam or a Road Trip, a leave to Horizon
   Solo, a cancel of the search. launch.c answers the launcher with the reason returned here. */
#include "fh2.h"

#define FH2_INTENT_TAKE_MS 5000u /* the game thread takes an intent within this, or the game is not ready */

/* The game thread's answer to the intent `seq`, waited for; one it never took is withdrawn (the game is not ready). */
static int fh2_intent_wait(long seq) {
    unsigned long long until = GetTickCount64() + FH2_INTENT_TAKE_MS;
    int result;
    while ((result = fi_follow_v4_result(seq)) == FI_MOVE_PENDING && GetTickCount64() < until) Sleep(50);
    if (result == FI_MOVE_PENDING && fi_follow_v4_withdraw(seq)) return FI_MOVE_NOT_READY;
    for (int i = 0; result == FI_MOVE_PENDING && i < 40; ++i) { /* taken just now: its answer comes */
        Sleep(50);
        result = fi_follow_v4_result(seq);
    }
    return result == FI_MOVE_PENDING ? FI_MOVE_NOT_READY : result;
}

const char *fi_follow_lobby_intent(const FiIntent *intent) {
    int result;
    if (intent->action == FI_INTENT_MOVE) {
        unsigned lobby = intent->lobby;
        if (!lobby) {
            intent->log("4.0: a lobby move into an activity the game has no matchmaking for (a car meet): the player picks it.");
            return "manual";
        }
        if (intent->lobby_id && fi_follow_v4_connected() == lobby && intent->seat_is(intent->lobby_id, intent->lobby_id_size)) {
            intent->log("4.0: a lobby move into the lobby the game is already connected to: nothing to do.");
            return "already";
        }
        /* the new lobby seat first: the proxy's endpoint and FIUP context for the session the game is about to ask */
        intent->seat_first();
        intent->log(lobby == 1 ? "4.0: a lobby move: the game's own Road Trip matchmaking."
                               : "4.0: a lobby move: the game's own online free roam matchmaking.");
        fi_follow_v4_move((long)intent->seq, lobby);
        result = fh2_intent_wait((long)intent->seq);
    } else if (intent->action == FI_INTENT_LEAVE) {
        intent->log("4.0: the launcher left the lobby: the game goes to Horizon Solo.");
        fi_follow_v4_leave((long)intent->seq);
        result = fh2_intent_wait((long)intent->seq);
    } else {
        fi_follow_v4_cancel((long)intent->seq);
        result = fh2_intent_wait((long)intent->seq);
    }
    return result == FI_MOVE_STARTED     ? "started"
           : result == FI_MOVE_ALREADY   ? "already"
           : result == FI_MOVE_IN_EVENT  ? "in_event"
           : result == FI_MOVE_NOT_READY ? "not_ready"
                                         : "failed";
}
