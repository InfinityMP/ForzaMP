/* ForzaMP hook, GPL-3.0-or-later (see LICENSE).

   What the hook does at DLL_PROCESS_ATTACH, once azimuth_tls.c found the mapped game image
   (TimeDateStamp and SizeOfImage of the supported build). There is no patch table and no
   ExtraOptions code here any more: every module checks the bytes of its own sites before it
   writes them, and none of those sites is one of the player's ExtraOptions 0.2.98
   (tests/eo098-sites.tsv, tools/collision_check.py). With ExtraOptions present this runs before
   it patches the game; without it, the same steps run the same way. */
#include "forzamp.h"
#include "../core/logging.h"
#include "../core/runtime.h"
#include "../core/support.h"

static volatile LONG fi_game_called;

/* What needs the player's ExtraOptions to have run: its state, the expansions statement it may
   have changed, and where its features went for a player who came from the hook that had them
   inside. Once, from the first of the triggers below. */
static void fi_game_first(const char *where) {
    const FiGameOps *game = fi_game_ops();
    if (!game->after_extraoptions) {
        return; /* OD-206: no ExtraOptions features, expansions or their notice on such a game */
    }
    if (where) {
        log_append("EO: looked at from ");
        log_append(where);
        log_append(" (before any car update callback).\r\n");
    }
    fi_eo_detect();
    game->after_extraoptions();
    /* the first start after the self-update from a hook that had ExtraOptions inside, and no
       ExtraOptions of the player's own: say where those features went (an overlay notice).
       ExtraOptions v0.2.98 runs only on Azimuth 0.9.10 (it refuses any other azimuth.exe), so on
       an older Azimuth the player is told to update that first. Not in ExtraOptions.ForzaMP
       (FI_EO_BUILD): this winmm.dll is ExtraOptions, so there is nothing separate to install. */
#ifndef FI_EO_BUILD
    const FiEo *eo = fi_eo();
    if (fi_cfg_migrated() && eo && eo->state == FI_EO_ABSENT) {
        if (azimuth_host_build((const unsigned char *)GetModuleHandleW(0)) == AZIMUTH_0910) {
            azimuth_account_set_notice("ExtraOptions features are now separate. Install ExtraOptions v0.2.98, then reinstall the ForzaMP hook from the launcher.");
        } else {
            azimuth_account_set_notice("ExtraOptions features are now separate. Update Azimuth to 0.9.10, install ExtraOptions v0.2.98, then reinstall the ForzaMP hook from the launcher.");
        }
    }
#endif
}

/* The car update (a game thread, after ExtraOptions). */
void fi_game_callback(void) {
    if (fi_game_called || InterlockedCompareExchange(&fi_game_called, 1, 0)) {
        return;
    }
    fi_game_first(0);
}

/* The first identity or network request can arrive before a car exists. */
void fi_game_callback_from(const char *where) {
    if (fi_game_called || InterlockedCompareExchange(&fi_game_called, 1, 0)) {
        return;
    }
    fi_game_first(where);
}

int fi_runtime_initialize(unsigned char *game_image, const wchar_t *executable_path, const wchar_t *bin,
                          const wchar_t *root) {
    const FiGameOps *game = fi_game_ops();
    log_reset();
    fi_cfg_load(root, bin);
    log_set_enabled(fi_cfg()->log);
    azimuth_lang_force(fi_cfg()->language);
    status_set("OK: ForzaMP hook initialized.");
    log_start(bin);
    log_set_directory(bin);
    fi_cfg_flush_log();
    if (game->livery_compatibility) {
        game->livery_compatibility();
    }
    azimuth_apply_network(bin);
    /* 4.0 (FH3): rows the game may reach before its first request (its web-service provider factories), before it runs, and
       only while its requests are meant for the ForzaMP server: an Infinity Launcher start (data\forzamp\online.ini) or [hook]
       Server, with NetMode=Proxy and the network layer written */
    fi_game_map_patches();
    /* 4.0: the QoS echo on 127.0.0.1:3075, on a thread of its own, for a game whose profile has qos_echo */
    fi_qos_echo_start();
    /* the car database's SHA-256 goes with every request (the server only lets the game's own
       cars play online) */
    if (azimuth_net_proxy_enabled()) {
        azimuth_world_hash_car_db(executable_path);
    }
    azimuth_apply_freeroam(game_image);
    azimuth_apply_account(bin);
    /* OD-206: every game takes the network, the free roam replacements, the account and the launcher's pipe.
       What follows is the game's own, at its addresses (games/<game>/<game>_ops.c install_modules). */
    if (!game->install_modules) {
        log_append("GAME: ");
        log_append(fi_game_profile()->name);
        log_append("; the game modules stay off.\r\n");
        return 1;
    }
    game->install_modules(game_image);
    return 1;
}
