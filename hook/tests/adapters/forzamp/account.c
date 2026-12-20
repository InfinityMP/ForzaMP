#include "../test_declarations.h"
#include "../../../src/forzamp/account.c"
/* tests/game_patch_test.c: the LocalUser getter slots on a mapped azimuth.exe (4 when all four
   held the functions this build is known to have there). */
int fi_test_account_host(unsigned char *host) {
    account_host = host;
    account_offsets = azimuth_offsets(host);
    if (!account_offsets) {
        return 0;
    }
    int patched = account_patch_slot(account_offsets->account_xuid_slot, account_offsets->account_xuid_target,
                                     account_get_xuid, &account_xuid_original);
    for (unsigned i = 0; i < 3; ++i) {
        patched += account_patch_slot(account_offsets->account_info_slots[i], account_offsets->account_info_targets[i],
                                      account_info_hooks[i], &account_info_original[i]);
    }
    return patched;
}
/* tests/net_tier_test.c: a profile playing online, with the tier the server gave it (display only,
   OD-140). tier: FI_TIER_VIP or FI_TIER_FREE. The ticket's save line routes nothing
   (OD-239 9, CR-S111), so the hook keeps no copy of it to set here. */
__declspec(dllexport) void Fh2TestAccountSession(int tier) {
    account_active = 1;
    InterlockedExchange(&account_ready, 1);
    fi_tier_set(tier);
}
/* tests/plain_name_test.c (OD-120): the names the game is given for the launcher ticket's gamertag: the 15-character
   in-game name (game) and the LocalUser getters' name (shown); neither ever carries a legacy "#NNNNN". */
__declspec(dllexport) void Fh2TestAccountNames(const wchar_t *gamertag, wchar_t *game, wchar_t *shown) {
    size_t n = wide_len(gamertag);
    if (n >= ARRAY_COUNT(account_gamertag)) {
        n = ARRAY_COUNT(account_gamertag) - 1;
    }
    memory_copy(account_gamertag, gamertag, n * sizeof(wchar_t));
    account_gamertag[n] = 0;
    account_game_tag(game);
    account_plain_tag(shown, ARRAY_COUNT(account_gamertag));
}
/* tests/offline_network_test.c (OD-118): the start's identity step in this folder; 1 when it set an identity of the hook's
   (a Play offline that names no profile sets none), 0 when it stayed off. */
int fi_test_account_apply(const wchar_t *directory) {
    account_apply(directory);
    return account_active;
}
/* tests/net_tier_test.c (launcher session): the XUID the ticket named, as azimuth_account_launch_identity keeps it (without
   its player-name write, which needs a mapped game); net_answer_foreign compares URLs with it. */
void fi_test_account_xuid(const char *xuid) {
    utf8_to_wide(xuid, account_xuid, ARRAY_COUNT(account_xuid));
}
/* tests/online_flow_test.c: the game's first identity request as the LocalUser getters make it (account_wait): armed before
   the launch starts, as account_apply_launch does; Fh2TestAccountWait answers how long it waited, in ms. */
__declspec(dllexport) void Fh2TestAccountArm(void) {
    account_sleep = Sleep;
    InterlockedExchange(&account_ready, 0);
}
__declspec(dllexport) unsigned Fh2TestAccountWait(void) {
    ULONGLONG at = GetTickCount64();
    account_wait();
    return (unsigned)(GetTickCount64() - at);
}