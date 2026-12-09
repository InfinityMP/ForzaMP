/* ForzaMP hook, GPL-3.0-or-later (see LICENSE). */
/* net_config.c: the network layer's settings, one owner each (written at start, before the game's threads; net_mode
   also by azimuth_apply_network, net_server_* by the launcher ticket's server). */
#ifndef FI_NET_CONFIG_H
#define FI_NET_CONFIG_H
#include "../../core/forzamp_base.h"
#include <winhttp.h>

enum { NET_MODE_OFF, NET_MODE_CAPTURE, NET_MODE_PROXY };

extern int net_mode;
/* Where game requests and the hook's own calls go: [hook] Server, or on a launcher start the ticket's
   (azimuth_net_set_launch_server); empty until then. */
extern wchar_t net_server_host[256];
extern INTERNET_PORT net_server_port;
extern int net_server_secure;
/* forzamp-network.jsonl in the start's directory; empty: no capture file. */
extern wchar_t net_log_path[PATH_CAPACITY];

/* ForzaMP.cfg [hook] NetMode and Server (cfg.c, read at start). */
void net_read_settings(const wchar_t *directory);
/* Whether the selected game's map rows go in now (game_profile.h fi_game_map_rows_wanted). */
int net_map_rows_wanted(void);
#endif
