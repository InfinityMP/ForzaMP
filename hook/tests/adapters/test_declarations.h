#pragma once
#include "../../src/forzamp/forzamp.h"
#include "../../src/games/fh2/fh2.h"
/* tests/game_patch_test.c: each module's writes on explicit images (no settings, threads or
   network), driven by runtime.c's Fh2TestApplyHost / Fh2TestApplyGame. */
__declspec(dllexport) int Fh2TestAzimuthPlacementTextures(void *image);
int fi_test_net_host(unsigned char *host);
int fi_test_account_host(unsigned char *host);
int fi_test_freeroam_game(unsigned char *game);
int fi_test_expansions_game(unsigned char *game);
void fi_test_eo_reset(void);
int fi_test_carstate_game(unsigned char *game);
int fi_test_game_ready_install(unsigned char *game);
void fi_test_cfg_server(const wchar_t *server);
void fi_test_cfg_set_launch(int kind);
void fi_test_launch_session(const char *token, int state);
void fi_test_account_xuid(const char *xuid);
int fi_test_account_apply(const wchar_t *directory);
int fi_test_world_relay(wchar_t *exe, size_t exe_cap, wchar_t *command, size_t command_cap);
int fi_test_world_relay_probe(void *process, unsigned *code);
void fi_test_world_relay_reset(void);
