/* ForzaMP hook, GPL-3.0-or-later (see LICENSE).

   FM5's module: what fm5_ops.c puts in its FiGameOps (games/game_ops.h). */
#ifndef FI_GAMES_FM5_H
#define FI_GAMES_FM5_H
#include "../../forzamp/forzamp.h"

/* session_join.c: a launcher's lobby intent, a move by the game's own GameSessionReady (FiGameOps lobby_intent). */
const char *fi_fm5_lobby_intent(const FiIntent *intent);
#endif