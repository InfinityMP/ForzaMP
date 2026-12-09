/* ForzaMP hook, GPL-3.0-or-later (see LICENSE).

   W8: FH3's behaviour (games/game_ops.h); its row is profile.h's. */
#include "../../forzamp/forzamp.h"

/* A launcher's lobby intent (FiGameOps lobby_intent; FH2's car meet "manual" path). FH3 is free roam only, and the hook has no
   matchmaking move of its own for it: a move (an accepted invite, a friend's lobby) asks the new lobby seat first, so the proxy's
   endpoint and FIUP context are the friend's world's before the game asks for one, and the player then picks online free roam
   in the game, which the server places in the seat's lobby (FREEROAM.md 8, rule 1). A leave and a cancel are the player's too. */
static const char *fh3_lobby_intent(const FiIntent *intent) {
    if (intent->action == FI_INTENT_MOVE) {
        intent->seat_first();
        intent->log("4.0: FH3 lobby move: the new lobby seat is asked first; the player picks online free roam in the game.");
    } else {
        intent->log(intent->action == FI_INTENT_LEAVE ? "4.0: FH3 lobby intent: a leave; the player leaves in the game."
                                                      : "4.0: FH3 lobby intent: a cancel; the game has no search of the launcher's.");
    }
    return "manual";
}

const FiGameOps fi_fh3_ops = {
    .id = "fh3",
    .lobby_intent = fh3_lobby_intent,
};
