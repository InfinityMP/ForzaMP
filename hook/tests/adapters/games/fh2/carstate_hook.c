#include "../../test_declarations.h"
#include "../../../../src/games/fh2/carstate_hook.c"
/* tests/game_patch_test.c, tests/carstate_test.c: the two detours on a mapped or synthetic image,
   whatever the settings say (1 in place). */
int fi_test_carstate_game(unsigned char *game) {
    InterlockedExchange(&cs_installed, 0);
    return cs_install(game);
}
