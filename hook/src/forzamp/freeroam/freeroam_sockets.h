/* ForzaMP hook, GPL-3.0-or-later (see LICENSE). */
/* freeroam_sockets.c: the game's Winsock, as free roam needs it (azimuth_freeroam_suspend and _cut are forzamp.h's). */
#ifndef FI_FREEROAM_SOCKETS_H
#define FI_FREEROAM_SOCKETS_H
#include "../../core/forzamp_base.h"

#define FR_AF_INET 2
#define FR_AF_INET6 23

typedef struct {
    unsigned short family, port; /* port in network order */
    unsigned flow;
    unsigned char address[16];
    unsigned scope;
} FrSockaddrIn6;

void fr_sockets_set_game(unsigned char *game_image);
/* Windows' ws2_32 loaded and every function the hook uses found (1), else 0. */
int fr_load_ws2(void);
int fr_pton(int family, const wchar_t *host, void *address);
/* The game's ws2_32 imports redirected, once (on the first WinRT activation, a game thread). */
void fr_sockets(void);
#endif
