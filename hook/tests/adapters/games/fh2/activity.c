#include "../../test_declarations.h"
#include "../../../../src/games/fh2/activity.c"
/* tests/game_parity_test.c (W8): the rich-presence module's tick (fi_activity_presence_after) with `screen` as its current
   screen, as the game's RichPresenceModule reports it. */
__declspec(dllexport) void Fh2TestActivityScreen(int screen) {
    static unsigned char module[ACT_SCREEN + 16];
    if (!act_game) {
        /* no game: an image of reserved pages, only the input manager's global committed (null: no input seen) */
        unsigned char *image = VirtualAlloc(0, ACT_INPUT_MANAGER_RVA + 0x3000u, MEM_RESERVE, PAGE_NOACCESS);
        if (!image || !VirtualAlloc(image + (ACT_INPUT_MANAGER_RVA & ~0xfffu), 0x2000u, MEM_COMMIT, PAGE_READWRITE)) return;
        act_game = image;
    }
    memory_copy(module + ACT_SCREEN, &screen, sizeof(screen));
    fi_activity_presence_after(module, 0);
}
