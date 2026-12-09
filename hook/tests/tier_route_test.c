/* ForzaMP hook, GPL-3.0-or-later (see LICENSE).

   Host test for src/forzamp/tier.c, built for Windows by tests/tier_route_test.py. OD-239 9
   (CR-S111) replaced OD-128's line gate: the ticket's save line routes nothing, so tier.c keeps only
   the foreign-XUID rule (another player's reads go to the server, writes are answered here, with or
   without a line) and the tier as display text (OD-140). net_tier_test covers the wire. */
#include <windows.h>
#include <stdio.h>
#include <string.h>

#include "../src/forzamp/tier.c"

static int failures;

int main(void) {
    /* foreign XUIDs: only the chosen profile (OWN) writes to the server; every read goes there */
    {
        static const unsigned long long OWN = 2535100000000043ull;
#define FOREIGN(m, u, expected)                                                                                       \
    do {                                                                                                              \
        int got = fi_tier_foreign_route(m, u, OWN);                                                                   \
        if (got != (expected)) {                                                                                      \
            ++failures;                                                                                               \
            wprintf(L"FAIL foreign %ls %ls: route %d, expected %d\n", m, u, got, expected);                           \
        }                                                                                                             \
    } while (0)
        /* the batch lookup (drivatars) names no XUID in the URL: the server answers it (OD-63) */
        FOREIGN(L"POST", L"https://profile.xboxlive.com/users/batch/profile/settings", FI_ROUTE_PASS);
        FOREIGN(L"GET", L"https://userpresence.xboxlive.com/users/xuid(2535100000000043)/groups/People", FI_ROUTE_PASS);
        FOREIGN(L"POST", L"https://userpresence.xboxlive.com/users/xuid(2535100000000043)/devices/current/titles/current",
                FI_ROUTE_PASS);
        /* OD-239 9: another player's reads go to the server on every host (a no-line ticket included) */
        FOREIGN(L"GET", L"https://userpresence.xboxlive.com/users/xuid(2535100000000044)", FI_ROUTE_PASS);
        FOREIGN(L"get", L"https://userpresence.xboxlive.com/users/xuid(2535100000000044)/groups/People?level=all",
                FI_ROUTE_PASS);
        FOREIGN(L"GET", L"https://social.xboxlive.com/users/xuid(2535100000000044)/people", FI_ROUTE_PASS);
        FOREIGN(L"GET", L"https://achievements.xboxlive.com/users/xuid(2535100000000044)/achievements", FI_ROUTE_PASS);
        FOREIGN(L"GET", L"https://sessiondirectory.xboxlive.com/serviceconfigs/x/sessions?xuid=2535100000000044",
                FI_ROUTE_PASS);
        /* writes about another player are not sent */
        FOREIGN(L"POST", L"https://userpresence.xboxlive.com/users/xuid(2535100000000044)/devices/current/titles/current",
                FI_ROUTE_UNAVAILABLE);
        FOREIGN(L"PUT", L"https://sessiondirectory.xboxlive.com/serviceconfigs/x/sessions?xuid=2535100000000044",
                FI_ROUTE_UNAVAILABLE);
        FOREIGN(L"GETX", L"https://social.xboxlive.com/users/xuid(2535100000000044)/people", FI_ROUTE_UNAVAILABLE);
        /* no XUID, an own one, or no number after the marker: sent */
        FOREIGN(L"POST", L"https://gameservices.fh2.forzamotorsport.net/Services.FH2Release/o.xtsw", FI_ROUTE_PASS);
        FOREIGN(L"PUT", L"https://sessiondirectory.xboxlive.com/serviceconfigs/x/sessions?xuid=2535100000000043",
                FI_ROUTE_PASS);
        FOREIGN(L"PUT", L"https://sessiondirectory.xboxlive.com/serviceconfigs/x/sessions?xuid", FI_ROUTE_PASS);
        /* no own XUID yet (before the identity) or no URL: nothing is answered here */
        if (fi_tier_foreign_route(L"POST", L"https://userpresence.xboxlive.com/users/xuid(2535100000000044)", 0) !=
                FI_ROUTE_PASS ||
            fi_tier_foreign_route(L"POST", 0, OWN) != FI_ROUTE_PASS) {
            ++failures;
            printf("FAIL foreign without an own XUID or a URL\n");
        }
    }
    /* OD-140: the tier stays readable as display text */
    {
        fi_tier_set(FI_TIER_FREE);
        if (fi_tier() != FI_TIER_FREE) {
            ++failures;
            printf("FAIL tier free: %d\n", fi_tier());
        }
        fi_tier_set(42);
        if (fi_tier() != FI_TIER_VIP) {
            ++failures;
            printf("FAIL tier other: %d\n", fi_tier());
        }
    }
    printf(failures ? "tier_route_test: %d failure(s)\n" : "tier_route_test: ok\n", failures);
    return failures != 0;
}
