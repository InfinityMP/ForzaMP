/* Host test for src/forzamp/offline_identity.c (OD-118, P1, CR-L36): which FI_OFFLINE_XUID /
   FI_OFFLINE_GAMERTAG the hook accepts for the launcher's Play offline. Built for Windows by
   tests/offline_identity_test.py and run there or under wine. */
#include <windows.h>
#include <stdio.h>

#include "../src/forzamp/offline_identity.c"

static int failures;

static void expect(int ok, const wchar_t *xuid, const wchar_t *tag, unsigned long long want) {
    unsigned long long value = 0;
    int got = fi_offline_identity(xuid, tag, &value);
    if (got != ok || (ok && value != want)) {
        fwprintf(stderr, L"FAIL: %ls / %ls -> %d %llu\n", xuid ? xuid : L"(null)", tag ? tag : L"(null)", got, value);
        ++failures;
    }
}

int main(void) {
    /* the CR-L36 local range: 0x9000000000001 .. 0x90000000000FF */
    expect(1, L"2533274790395905", L"Alpha", 0x9000000000001ULL);
    expect(1, L"2533274790396159", L"Z9", 0x90000000000FFULL);
    expect(0, L"2533274790395904", L"Alpha", 0); /* Azimuth's own offline XUID is not a launcher profile */
    expect(0, L"2533274790396160", L"Alpha", 0); /* just past the range */
    /* a server-issued XUID (BETA_FLOOR and above): a Noob profile continuing its account save offline */
    expect(1, L"2535000000000123", L"Alpha", 2535000000000123ULL);
    expect(0, L"2534999999999999", L"Alpha", 0);
    /* malformed numbers */
    expect(0, L"", L"Alpha", 0);
    expect(0, L"02533274790395905", L"Alpha", 0);
    expect(0, L"25332747903959x5", L"Alpha", 0);
    expect(0, L"99999999999999999999", L"Alpha", 0); /* overflows */
    expect(0, L"123456789012345678901", L"Alpha", 0); /* 21 digits */
    /* the profile name rule: 1-20 ASCII letters, digits, '_' or '-' */
    expect(0, L"2533274790395905", L"", 0);
    expect(1, L"2533274790395905", L"1Alpha", 0x9000000000001ULL);
    expect(1, L"2533274790395905", L"_Al-pha_", 0x9000000000001ULL);
    expect(0, L"2533274790395905", L"Al pha", 0);
    expect(0, L"2533274790395905", L"Alpha#00001", 0);
    expect(0, L"2533274790395905", L"Alphabetagammadeltaep", 0); /* 21 characters */
    expect(1, L"2533274790395905", L"Alphabetagammadeltae", 0x9000000000001ULL);
    expect(0, L"2533274790395905", L"\x00C1lpha", 0); /* non-ASCII */
    expect(0, NULL, L"Alpha", 0);
    if (failures) {
        fprintf(stderr, "%d failure(s)\n", failures);
        return 1;
    }
    puts("offline identity: ok");
    return 0;
}
