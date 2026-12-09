/* ForzaMP hook, GPL-3.0-or-later (see LICENSE). */
/* game_patches.c: the selected game's patch, watch and readiness rows (fi_game_azimuth_save is forzamp.h's). */
#ifndef FI_GAME_PATCHES_H
#define FI_GAME_PATCHES_H

/* The selected game's map rows; `wanted`: game_profile.h fi_game_map_rows_wanted. 1 written, 0 none to write or
   refused, -1 a write failed. */
int game_map_patches(int wanted);
/* The game's first IXMLHTTPRequest2 (net.c): its patch rows, watches and polled readiness, once. */
void game_first_request(void);
#endif
