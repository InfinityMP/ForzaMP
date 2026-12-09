/* ForzaMP hook, GPL-3.0-or-later (see LICENSE).

   FH2's POST /local/v1/game/state (forzamp/game_state.h: the body and the schedule), pure: fh2_ops.c report_state gathers the
   inputs, tests/v4_state_test.c and tests/game_state_parity.c check every rule here without a game.
   - `screen`: the RichPresenceModule's current id (activity.c, RichPresenceModule slot 4, this+0x70), -1 when it did not
     tick within 5 s (fi_activity_screen_now). The enum (re/afk-activity-signals.md R3): 0 INVALID, 1 SPLASH, 2 FREEROAM,
     3 EVENT_ROADTRIP, 4-8 the solo events, 9 BUCKETLIST, 10 PHOTO, 11 AUTOSHOW, 12 PAINTSHOP, 13 GARAGE, 14 ONLINE_ROADTRIP,
     15 ONLINE_FREEROAM, 16 ONLINE_KING, 17 ONLINE_INFECTED, 18 ONLINE_RACE, 19 ONLINE_BUCKETLIST, 20 ONLINE_WAGER, 21 CAR_MEET,
     22-37 the ISLAND_* variants (their order is not mapped: no mode there).
   - `lobby`: the lobby type the game last connected its world with (follow.c fh_connected, the OpenConnection's A seen by
     the joiner's proxy; 0 none): 1 Road Trip, 2 online free roam, 3 and 6 a car meet.
   - `matchmaking`: the game's own momatch request opened within the last 8 s (net.c), or its matchmaking search running
     (follow.c: the module's entity at +0xc0). */
#ifndef FI_GAMES_FH2_STATE_H
#define FI_GAMES_FH2_STATE_H
#include "../../forzamp/game_state.h"

/* The rich-presence name of `screen` ("" past the mapped enum). */
static inline const char *fi_fh2_state_name(int screen) {
    static const char *const names[22] = {"INVALID",        "SPLASH",          "FREEROAM",        "EVENT_ROADTRIP",
                                          "EVENT_CIRCUIT_OR_P2P", "EVENT_STREET", "EVENT_CROSSCOUNTRY", "EVENT_SHOWCASE",
                                          "EVENT_SHOWCASE_GENERIC", "BUCKETLIST", "PHOTO",           "AUTOSHOW",
                                          "PAINTSHOP",      "GARAGE",          "ONLINE_ROADTRIP", "ONLINE_FREEROAM",
                                          "ONLINE_KING",    "ONLINE_INFECTED", "ONLINE_RACE",     "ONLINE_BUCKETLIST",
                                          "ONLINE_WAGER",   "CAR_MEET"};
    return screen >= 0 && screen < 22 ? names[screen] : "";
}

/* The race and event screens (4-8, and 18 ONLINE_RACE; FI INVITES.md 73-80): H8's in_event gate (activity.c fi_activity_racing). */
static inline int fi_fh2_state_racing(int screen) { return (screen >= 4 && screen <= 8) || screen == 18; }

/* The mode (owner rule, 2026-11-24), or 0 when it is not confidently known. Pure.
   A race screen -> race; INVALID / SPLASH -> menus; an ISLAND_* or unmapped screen -> none; then the connected lobby type:
   1 roadtrip, 3 or 6 carmeet, 2 freeroam (the session wins over its sub-screens: garage, photo, a playground game), any other
   none; in no session: ONLINE_FREEROAM (before the world's OpenConnection) freeroam, ONLINE_ROADTRIP / EVENT_ROADTRIP roadtrip,
   CAR_MEET carmeet, FREEROAM / BUCKETLIST / PHOTO / AUTOSHOW / PAINTSHOP / GARAGE solo (Horizon Solo, single player), the other
   online screens none. FH2's own private online free roam is not told apart (the server overrides it from the lobby seat). */
static inline const char *fi_fh2_state_mode(const FiStateInput *in) {
    int s = in->screen;
    if (s < 0) return 0;
    if (fi_fh2_state_racing(s)) return "race";
    if (s == 0 || s == 1) return "menus";
    if (s > 21) return 0;
    if (in->lobby == 1) return "roadtrip";
    if (in->lobby == 3 || in->lobby == 6) return "carmeet";
    if (in->lobby == 2) return "freeroam";
    if (in->lobby) return 0;
    if (s == 15) return "freeroam";
    if (s == 3 || s == 14) return "roadtrip";
    if (s == 21) return "carmeet";
    if (s == 2 || (s >= 9 && s <= 13)) return "solo";
    return 0;
}

/* The whole state from the inputs. Pure.
   loaded: a known screen past INVALID / SPLASH. inEvent: as H8's gates (a race screen, or connected with a lobby type other
   than online free roam). canAcceptInvite: in free roam (online or solo) and not in an event. lobbyKind: the launcher's lobby
   seat kind while the game is in a lobby (connected), else "". */
static inline void fi_fh2_state_of(const FiStateInput *in, FiState *out) {
    int s = in->screen < 0 ? -1 : in->screen;
    const char *seat = fi_state_seat(in);
    out->game = "fh2";
    out->screen = s;
    out->mode = fi_fh2_state_mode(in);
    out->matchmaking = in->matchmaking != 0;
    out->racing = s >= 0 && fi_fh2_state_racing(s);
    out->loaded = s >= 0 && s > 1;
    out->activity = fi_fh2_state_name(s);
    out->in_event = out->racing || (in->lobby && in->lobby != 2);
    out->can_accept_invite = out->loaded && !out->in_event && out->mode &&
                             (fi_state_same(out->mode, "freeroam") || fi_state_same(out->mode, "solo"));
    out->lobby_kind = in->lobby ? seat : "";
}
#endif
