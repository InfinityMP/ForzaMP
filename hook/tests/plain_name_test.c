/* ForzaMP hook, GPL-3.0-or-later (see LICENSE).

   OD-120 (CR-S44): the names the --test hook (forzamp-test.dll: Fh2TestAccountNames) gives the
   game for a launcher ticket's gamertag. Plain names pass as they are (the in-game name cut at the
   15 characters the game holds); a legacy Name#12345 from a server before OD-120 shows as the name
   alone. Built for Windows by tests/plain_name_test.py. Usage: plain_name_test.exe <dll> */
#include <windows.h>
#include <stdio.h>
#include <wchar.h>

typedef void (*NamesFn)(const wchar_t *, wchar_t *, wchar_t *);

static int failures;

static void expect(NamesFn names, const wchar_t *gamertag, const wchar_t *game, const wchar_t *shown) {
    wchar_t got_game[16] = {0}, got_shown[32] = {0};
    names(gamertag, got_game, got_shown);
    if (wcscmp(got_game, game) || wcscmp(got_shown, shown)) {
        fwprintf(stderr, L"FAIL: %ls -> game '%ls' (want '%ls'), shown '%ls' (want '%ls')\n", gamertag, got_game, game, got_shown,
                 shown);
        ++failures;
    }
}

int main(int argc, char **argv) {
    if (argc != 2) {
        return 2;
    }
    HMODULE dll = LoadLibraryA(argv[1]);
    NamesFn names = dll ? (NamesFn)(uintptr_t)GetProcAddress(dll, "Fh2TestAccountNames") : 0;
    if (!names) {
        puts("the test DLL has no Fh2TestAccountNames");
        return 1;
    }
    expect(names, L"Alex", L"Alex", L"Alex");
    expect(names, L"Abcdefghijklmn2", L"Abcdefghijklmn2", L"Abcdefghijklmn2"); /* a clash rename within the 15 */
    expect(names, L"Abcdefghijklmnopqrst", L"Abcdefghijklmno", L"Abcdefghijklmnopqrst"); /* 20: the game holds 15 */
    expect(names, L"Speedy42#00731", L"Speedy42", L"Speedy42"); /* legacy, short: no number either */
    expect(names, L"Abcdefghijklmnopq#12345", L"Abcdefghijklmno", L"Abcdefghijklmnopq");
    expect(names, L"", L"", L"");
    if (failures) {
        fprintf(stderr, "plain_name_test: %d failure(s)\n", failures);
        return 1;
    }
    puts("plain_name_test: ok");
    return 0;
}
