#include "../../test_declarations.h"
#include "../../../../src/forzamp/freeroam/freeroam_sockets.c"
/* tests/game_patch_test.c: the weather and traffic waits and the Winsock imports of a mapped
   game image (1 when the imports were redirected). */
int fi_test_freeroam_game(unsigned char *game) {
    fr_game = game;
    if (fi_game_ops()->install_free_roam) fi_game_ops()->install_free_roam(game);
    return fr_install_sockets();
}
