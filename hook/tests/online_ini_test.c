/* ForzaMP hook, GPL-3.0-or-later (see LICENSE).

   src/forzamp/online/online_ini.c (docs/contracts/MOD_ONLINE.md 2), built for Windows by tests/online_ini_test.py:
     online_ini_test.exe parse <file> <expected pin>   fi_online_ini_parse of the file's bytes
     online_ini_test.exe load <root> <expected pin>    fi_online_load(<root>) as cfg.c calls it (INFINITY_LAUNCHER as the
                                                       test set it); what fi_online_begin was handed
   prints "key=value" lines; the pin itself is never printed, only whether it is the expected one. */
#include <stdio.h>
#include <string.h>
#include <wchar.h>

#include "../src/forzamp/online/online_ini.c"

size_t text_length(const char *text) {
    return strlen(text);
}
void memory_copy(void *destination, const void *source, size_t size) {
    memmove(destination, source, size);
}
int memory_equal(const void *left, const void *right, size_t size) {
    return !memcmp(left, right, size);
}
int path_join(wchar_t output[PATH_CAPACITY], const wchar_t *directory, const wchar_t *name) {
    return swprintf(output, PATH_CAPACITY, L"%ls\\%ls", directory, name) > 0;
}
void fi_udp_zero(void *memory, size_t size) {
    volatile unsigned char *p = (volatile unsigned char *)memory;
    while (size--) *p++ = 0;
}

static FiOnlineIni begun;
static int begin_calls;
void fi_online_begin(const FiOnlineIni *ini) {
    begun = *ini;
    ++begin_calls;
}

static char expected_pin[64];

static void show(const FiOnlineIni *ini) {
    printf("server=%s\nidentity=%s\nname=%s\npin_set=%d\npin_match=%d\nconsent=%d\ndiscord=%d\n", ini->server, ini->identity,
           ini->name, ini->pin[0] != 0, !strcmp(ini->pin, expected_pin), ini->consent, ini->discord);
}

int wmain(int count, wchar_t **arguments) {
    if (count != 4) return 2;
    wcstombs(expected_pin, arguments[3], sizeof(expected_pin) - 1);
    if (!wcscmp(arguments[1], L"parse")) {
        static char text[65536];
        FILE *f = _wfopen(arguments[2], L"rb");
        if (!f) return 3;
        size_t n = fread(text, 1, sizeof(text), f);
        fclose(f);
        FiOnlineIni ini;
        const char *why = fi_online_ini_parse(text, n, &ini);
        printf("why=%s\n", why ? why : "");
        show(&ini);
        return 0;
    }
    if (!wcscmp(arguments[1], L"load")) {
        const char *why = 0;
        int ok = fi_online_load(arguments[2], &why);
        printf("ok=%d\nwhy=%s\nbegin_calls=%d\n", ok, why ? why : "(null)", begin_calls);
        show(&begun);
        return 0;
    }
    return 2;
}
