/* ForzaMP hook, GPL-3.0-or-later (see LICENSE).

   W8: each game's ops, paired with its profile row (registry.h) by the row's id. */
#include "../forzamp/forzamp.h"

extern const FiGameOps fi_fh2_ops, fi_fm5_ops, fi_fh3_ops;

static const struct {
    FiGameId id;
    const FiGameOps *ops;
} fi_games[] = {{FI_GAME_FH2, &fi_fh2_ops}, {FI_GAME_FM5, &fi_fm5_ops}, {FI_GAME_FH3, &fi_fh3_ops}};

const FiGameOps *fi_game_ops(void) {
    FiGameId id = fi_game_profile()->id;
    for (unsigned i = 0; i < ARRAY_COUNT(fi_games); ++i) {
        if (fi_games[i].id == id) return fi_games[i].ops;
    }
    return fi_games[0].ops;
}
