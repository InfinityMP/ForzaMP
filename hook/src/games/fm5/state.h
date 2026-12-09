/* ForzaMP hook, GPL-3.0-or-later (see LICENSE).

   FM5's POST /local/v1/game/state (forzamp/game_state.h: the body and the schedule), pure: fm5_ops.c report_state passes the
   inputs on, tests/v4_state_test.c and tests/game_state_parity.c check every rule here without a game.
   - `screen`: the top screen id (profile.h "FM5 WATCH top screen id", **(*(*(*(U+0x58)+0x20)+8)+0x10), U=*0x25f88a0, its
     Event 9), -1 when the walk fails or the hoppers' cloud config is not loaded (fi_watch_screen_gated's 255). the live
     map: 101 main menu, 67 hoppers, 34 joining, 110 lobby, 98/68 race load/race, 155/154/211 results.
   - `lobby`: the CLobby kind (profile.h "FM5 WATCH lobby kind +38", *(*0x25e6e40)+0x38, its Event 10; 0 no lobby object): 5 a
     private match (it stays 5 through that match's race and results), 7 Waiting-to-Start.
   - `matchmaking`: the game's own momatch request opened within the last 8 s (net.c). */
#ifndef FI_GAMES_FM5_STATE_H
#define FI_GAMES_FM5_STATE_H
#include "../../forzamp/game_state.h"

/* The race load and race (98, 68). */
static inline int fi_fm5_state_racing(int screen) { return screen == 98 || screen == 68; }

/* The mode (owner rule, 2026-11-24), or 0 when it is not confidently known. Pure.
   Race load / race -> race; a private match's lobby kind (5) -> private; main menu, hoppers, joining -> menus; anything else
   (a public lobby, results, an unmapped screen) none. Single player driving is not told apart: never solo. */
static inline const char *fi_fm5_state_mode(const FiStateInput *in) {
    int s = in->screen;
    if (s < 0) return 0;
    if (fi_fm5_state_racing(s)) return "race";
    if (in->lobby == 5) return "private";
    if (s == 101 || s == 67 || s == 34) return "menus";
    return 0;
}

/* The whole state from the inputs. Pure.
   loaded: a known screen (the hoppers' cloud config loaded). inEvent: a race, or in a game lobby (kind not 0).
   canAcceptInvite: its hoppers screen (67), in no lobby. lobbyKind: a private match "private"; else the launcher's lobby seat
   kind while the game is in a lobby (a lobby kind); else "". */
static inline void fi_fm5_state_of(const FiStateInput *in, FiState *out) {
    int s = in->screen < 0 ? -1 : in->screen;
    const char *seat = fi_state_seat(in);
    out->game = "fm5";
    out->screen = s;
    out->mode = fi_fm5_state_mode(in);
    out->matchmaking = in->matchmaking != 0;
    out->racing = s >= 0 && fi_fm5_state_racing(s);
    out->loaded = s >= 0;
    out->activity = "";
    out->in_event = out->racing || in->lobby != 0;
    out->can_accept_invite = s == 67 && !out->in_event;
    out->lobby_kind = in->lobby == 5 ? "private" : in->lobby ? seat : "";
}
#endif
