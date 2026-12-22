/* ForzaMP hook, GPL-3.0-or-later (see LICENSE). */
/* net_config.c: the network layer's settings, one owner each (written at start, before the game's threads; net_mode
   also by azimuth_apply_network, net_server_* by the launcher ticket's server). */
#ifndef FI_NET_CONFIG_H
#define FI_NET_CONFIG_H
#include "../../core/forzamp_base.h"
#include <winhttp.h>

enum { NET_MODE_OFF, NET_MODE_PROXY = 2 };

extern int net_mode;
/* Where game requests go: on Infinity Launcher's start the seat's gameBase (azimuth_net_set_launch_server); empty until then. */
extern wchar_t net_server_host[256];
extern INTERNET_PORT net_server_port;
extern int net_server_secure;
/* forzamp-network.jsonl in the start's directory; empty: no capture file. */
extern wchar_t net_log_path[PATH_CAPACITY];

/* The start's network mode (cfg.c cfg_launch), read at start. */
void net_read_settings(const wchar_t *directory);
/* Whether the selected game's map rows go in now (game_profile.h fi_game_map_rows_wanted). */
int net_map_rows_wanted(void);
#endif
