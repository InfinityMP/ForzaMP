/* ForzaMP hook, GPL-3.0-or-later (see LICENSE).

   The games the hook knows (W8): one profile row each, from the game's own folder (src/games/<game>/profile.h), in this
   order. The first row is the default: the game an image no row matches and the standalone forzamp.dll run as (fi_game_profile).
   Each row's behaviour is its game's FiGameOps (game_ops.h), paired with the row by its id in registry.c. Adding a game: a
   folder with its profile.h and <game>_ops.c, one FI_GAME_* id, one row here, one entry in registry.c, and its sources in
   build.py. This file and registry.c are the only shared files that name the games (tools/check_game_names.py). */
#ifndef FI_GAMES_REGISTRY_H
#define FI_GAMES_REGISTRY_H

/* A row's id (FiGameProfile.id). */
enum { FI_GAME_FH2 = 1, FI_GAME_FM5 = 2, FI_GAME_FH3 = 3 };

#include "fh2/profile.h"
#include "fm5/profile.h"
#include "fh3/profile.h"

static const FiGameProfile fi_game_profiles[] = {FI_FH2_PROFILE, FI_FM5_PROFILE, FI_FH3_PROFILE};
#endif
