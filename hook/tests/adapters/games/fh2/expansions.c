#include "../../test_declarations.h"
#include "../../../../src/games/fh2/expansions.c"
/* tests/game_patch_test.c: the licence pass statement on a mapped game image, as for a profile
   with Storm Island (1 when the lea points at the cave). */
int fi_test_expansions_game(unsigned char *game) {
    expansions_game = game;
    InterlockedExchange(&expansions_done, 0);
    expansions_unlock();
    int32_t displacement = 0;
    memory_copy(&displacement, game + EXPANSIONS_RESET_LEA_RVA + 3, sizeof(displacement));
    return game + EXPANSIONS_RESET_LEA_RVA + 7 + displacement == game + EXPANSIONS_CAVE_RVA;
}

/* tests/expansions_test.c: what the statement byte reads ('0', '1' or 0) on `game`, and which
   statement the lea points at now (0 neither, 1 ours, 2 ours with ExtraOptions' unlock). */
char fi_test_expansions_reset_value(unsigned char *game) {
    expansions_game = game;
    return expansions_reset_value();
}
int fi_test_expansions_variant(void) {
    return (int)expansions_variant;
}
