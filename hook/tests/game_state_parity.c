/* W8 (per-game modules): every game's POST /local/v1/game/state body over a grid of its inputs (screen, lobby, matchmaking,
   the seat's kind), one "<game> <screen> <lobby> <matchmaking> <seat>=<body>" line each, for tests/game_parity_test.py to
   hold to tests/fixtures/game-state-golden.txt (the bodies before the games became modules). Pure: no hook DLL. */
#include <stdio.h>
#include <string.h>

#include "../src/forzamp/game_state.h"
#include "../src/games/fh2/state.h"
#include "../src/games/fm5/state.h"

enum { FI_STATE_FH2 = 1, FI_STATE_FM5 = 2 };

/* The body game `game` reports for these inputs (each game's own rules, games/<game>/state.h). */
static void body_of(unsigned game, int screen, unsigned lobby, int matchmaking, const char *seat, char *out, size_t cap) {
    FiStateInput in = {screen, lobby, matchmaking, seat};
    FiState state;
    if (game == FI_STATE_FH2) fi_fh2_state_of(&in, &state);
    else fi_fm5_state_of(&in, &state);
    if (!fi_state_json(&state, out, cap)) out[0] = 0;
}

static void line(const char *name, unsigned game, int screen, unsigned lobby, int matchmaking, const char *seat) {
    char body[FI_STATE_BODY_MAX];
    body_of(game, screen, lobby, matchmaking, seat, body, sizeof(body));
    printf("%s %d %u %d %s=%s\n", name, screen, lobby, matchmaking, seat[0] ? seat : "-", body);
}

int main(void) {
    static const unsigned fh2_lobbies[] = {0, 1, 2, 3, 6, 7};
    static const int fm5_screens[] = {-1, 0, 34, 67, 68, 98, 101, 110, 154, 155, 211, 254};
    static const unsigned fm5_lobbies[] = {0, 1, 5, 7};
    static const char *const seats[] = {"", "open", "private", "other"};
    for (int s = -1; s <= 38; ++s)
        for (unsigned l = 0; l < sizeof(fh2_lobbies) / sizeof(fh2_lobbies[0]); ++l) line("fh2", FI_STATE_FH2, s, fh2_lobbies[l], 0, "open");
    for (unsigned s = 0; s < sizeof(fm5_screens) / sizeof(fm5_screens[0]); ++s)
        for (unsigned l = 0; l < sizeof(fm5_lobbies) / sizeof(fm5_lobbies[0]); ++l) line("fm5", FI_STATE_FM5, fm5_screens[s], fm5_lobbies[l], 0, "open");
    static const int fh2_some[] = {-1, 2, 18}, fm5_some[] = {-1, 67, 68};
    static const unsigned fh2_some_lobbies[] = {0, 2, 3}, fm5_some_lobbies[] = {0, 5, 7};
    for (unsigned s = 0; s < 3; ++s)
        for (unsigned l = 0; l < 3; ++l)
            for (unsigned k = 0; k < 4; ++k)
                for (int m = 0; m < 2; ++m) {
                    line("fh2", FI_STATE_FH2, fh2_some[s], fh2_some_lobbies[l], m, seats[k]);
                    line("fm5", FI_STATE_FM5, fm5_some[s], fm5_some_lobbies[l], m, seats[k]);
                }
    return 0;
}
