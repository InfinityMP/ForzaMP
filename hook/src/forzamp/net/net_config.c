/* ForzaMP hook, GPL-3.0-or-later (see LICENSE). */
/* The network layer's settings (net_config.h): the start's mode as cfg.c decided it, the seat's server, the capture
   file's path, and whether the selected game's map rows go in. */
#include "net_config.h"
#include "../forzamp.h"
#include "../../core/support.h"
#include "net_buffer.h"

#define NET_LOG_NAME FI_NETWORK_LOG_NAME

int net_mode;
wchar_t net_server_host[256];
INTERNET_PORT net_server_port = 8081;
int net_server_secure; /* https:// in the seat's gameBase */
wchar_t net_log_path[PATH_CAPACITY];

int azimuth_net_proxy_enabled(void) {
    return net_mode == NET_MODE_PROXY;
}

/* ----------------------------------------------------------------- setup */

/* The start's network mode (cfg.c cfg_launch): Proxy only for Infinity Launcher's start, whose server the seat answer names
   later (launch.c, azimuth_net_set_launch_server); every other start is off. There is no server of [hook]'s own. */
void net_read_settings(const wchar_t *directory) {
    const FiConfig *config = fi_cfg();
    net_mode = config->net_mode == FI_NET_PROXY && fi_launch_protocol() ? NET_MODE_PROXY : NET_MODE_OFF;
    net_server_host[0] = 0;
    net_server_secure = 0;
    if (!path_join(net_log_path, directory, NET_LOG_NAME)) {
        net_log_path[0] = 0;
    }
}

/* The launcher ticket's server (launch.c, before the session goes live): https://host[:port],
   or in a development build http://127.0.0.1:port. A path after the host is not used (game
   requests go to /<original host and path>). */
int azimuth_net_set_launch_server(const char *url) {
    size_t n = text_length(url), skip;
    int secure;
    if (n > 8 && memory_equal(url, "https://", 8)) {
        skip = 8;
        secure = 1;
    } else if (n > 7 && memory_equal(url, "http://", 7)) {
        skip = 7;
        secure = 0;
    } else {
        return 0;
    }
    size_t length = 0, colon = (size_t)-1;
    const char *host = url + skip;
    while (host[length] && host[length] != '/') {
        if (host[length] == ':') {
            colon = length;
        }
        ++length;
    }
    size_t host_length = colon == (size_t)-1 ? length : colon;
    unsigned port = secure ? INTERNET_DEFAULT_HTTPS_PORT : 80;
    if (colon != (size_t)-1) {
        port = 0;
        for (size_t i = colon + 1; i < length; ++i) {
            if (host[i] < '0' || host[i] > '9' || port > 65535) {
                return 0;
            }
            port = port * 10 + (unsigned)(host[i] - '0');
        }
    }
    if (!host_length || host_length >= ARRAY_COUNT(net_server_host) || !port || port > 65535) {
        return 0;
    }
    for (size_t i = 0; i < host_length; ++i) {
        char c = host[i];
        if (!((c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') || (c >= '0' && c <= '9') || c == '-' || c == '.')) {
            return 0;
        }
        net_server_host[i] = (wchar_t)c;
    }
    net_server_host[host_length] = 0;
    net_server_port = (INTERNET_PORT)port;
    net_server_secure = secure;
    return 1;
}

/* 4.0: whether the map rows go in now (game_profile.h fi_game_map_rows_wanted). On a launcher start net_server_host is still empty
   here (the seat answer names the server later), and that start is online all the same. */
int net_map_rows_wanted(void) {
    return fi_game_map_rows_wanted(net_mode == NET_MODE_PROXY, net_server_host[0] != 0, fi_launch_protocol());
}
