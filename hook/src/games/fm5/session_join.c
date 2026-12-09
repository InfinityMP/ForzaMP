/* ForzaMP hook, GPL-3.0-or-later (see LICENSE).

   4.0 (H8, CR-S174, the launcher's docs/HOOK.md 4.2 A4 and docs/contracts/LAUNCHER_API.md "Lobby move-in"): FM5's lobby
   intents (FiGameOps lobby_intent). A move into a private lobby made in the game (an accepted invite, a friend's lobby) names
   that lobby's gameSession, the host's session as the game wrote it: the game's own GameSessionReady is fired for it (W7b,
   freeroam.c fi_party_session_ready) and the game shows its own Join popup, which the player accepts. A move without one (an
   open lobby, an older server), a leave (the game's own Leave, DELETE .../members/me, ends the seat on the server) and a cancel
   are the player's. launch.c answers the launcher (POST /local/v1/lobby/moved) with the reason returned here: "started" only
   when the game's delegate was invoked and answered S_OK. */
#include "fm5.h"
#include "../../forzamp/freeroam/session_ready.h"

#define FM5_SEAT_FIRST_MS 1500u /* the new lobby seat (its FIUP context) is asked before the game reads the session */

const char *fi_fm5_lobby_intent(const FiIntent *intent) {
    if (intent->action != FI_INTENT_MOVE) {
        intent->log(intent->action == FI_INTENT_LEAVE
                        ? "4.0: FM5 lobby intent received: a leave; the player leaves in the game (its own Leave ends the seat)."
                        : "4.0: FM5 lobby intent received: a cancel; the game has no search of the launcher's to cancel.");
        return "manual";
    }
    if (!intent->session_name) {
        intent->log("4.0: FM5 lobby intent received: a move with no game session to join (not a lobby made in the game): the "
                    "player joins it.");
        return "manual";
    }
    intent->log("4.0: FM5 lobby intent received: a move into a private lobby made in the game (its gameSession named).");
    intent->seat_first();
    Sleep(FM5_SEAT_FIRST_MS);
    intent->joining(intent->session_name);
    intent->log("4.0: FM5: firing the game's GameSessionReady for the lobby's game session (W7b).");
    unsigned hresult = 0;
    unsigned result = fi_party_session_ready(intent->scid, intent->template_name, intent->session_name, &hresult);
    intent->log(result == FI_SESSION_READY_INVOKED
                    ? "4.0: FM5: GameSessionReady invoked, the game answered S_OK: its Join popup is the player's (started)."
                : result == FI_SESSION_READY_NO_DELEGATE
                    ? "4.0: FM5: GameSessionReady not invoked: the game added no handler yet (not_ready)."
                : result == FI_SESSION_READY_NO_REFERENCE
                    ? "4.0: FM5: GameSessionReady not invoked: no session reference could be made (failed)."
                    : "4.0: FM5: GameSessionReady invoked, the game refused it (failed).");
    return result == FI_SESSION_READY_INVOKED       ? "started"
           : result == FI_SESSION_READY_NO_DELEGATE ? "not_ready"
                                                    : "failed";
}