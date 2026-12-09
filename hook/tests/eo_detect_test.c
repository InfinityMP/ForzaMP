/* ForzaMP hook, GPL-3.0-or-later (see LICENSE).

   Runs src/forzamp/eo_detect.c in a process set up as one case of tests/eo_detect_test.py and
   prints what it found. Built for Windows; the folder of this program stands for azimuth.exe's.
   Usage: eo_detect_test.exe none|system|load|load+system|system+load [auto|off] [rename]
     none         no winmm.dll in the process
     system       Windows' own winmm.dll (as Wine loads it without the winmm=n,b override)
     load         the winmm.dll next to this program, by its full path
     load+system  that one, then System32's by its full path (as ExtraOptions' proxy loads the
                  winmm it forwards to on its first forwarded call): two modules named winmm.dll
     system+load  the same two, System32's first
     rename       then the file is renamed, so only the mapped module can say what it is
   It also prints the player's
   summary (fi_eo_summary) with whether lang.c has its pt-BR text (translated). Built with and
   without FI_EO_BUILD (ExtraOptions.ForzaMP: the supported build is 0.6.1+dae2380 (FILEVERSION 0.6.1.0), not 0.2.98). */
#include <windows.h>
#include <stdio.h>
#include <string.h>

#define FH2_TWEAKS_TEST 1
#include "adapters/forzamp/eo_detect.c"
#include "../src/forzamp/lang.c"

void log_append_value(const char *message, int value) {
    (void)message, (void)value;
}
int memory_read_pointer(const void *address, void **value) {
    return memory_read(address, value, sizeof(*value)) && *value;
}

static char logged[1024];
void log_append(const char *message) {
    strncat(logged, message, sizeof(logged) - strlen(logged) - 1);
}
size_t text_length(const char *text) {
    return strlen(text);
}
void memory_copy(void *destination, const void *source, size_t size) {
    memmove(destination, source, size);
}
int memory_equal(const void *left, const void *right, size_t size) {
    return !memcmp(left, right, size);
}
int memory_read(const void *address, void *output, size_t size) {
    SIZE_T got = 0;
    return ReadProcessMemory(GetCurrentProcess(), address, output, size, &got) && got == size;
}
static FiConfig test_config;
const FiConfig *fi_cfg(void) {
    return &test_config;
}

int main(int argc, char **argv) {
    if (argc < 2) {
        return 2;
    }
    test_config.carstate = argc > 2 && !strcmp(argv[2], "off") ? FI_CARSTATE_OFF : FI_CARSTATE_AUTO;
    printf("before=%d\n", GetModuleHandleW(L"winmm.dll") != 0);
    printf("not_yet=%d sync_before=%d\n", fi_eo() == 0, fi_eo_sync_enabled());
    wchar_t self[MAX_PATH], path[MAX_PATH], moved[MAX_PATH];
    GetModuleFileNameW(0, self, MAX_PATH);
    wcscpy(path, self);
    *(wcsrchr(path, L'\\') + 1) = 0;
    wcscat(path, L"winmm.dll");
    wchar_t system_path[MAX_PATH];
    GetSystemDirectoryW(system_path, MAX_PATH);
    wcscat(system_path, L"\\winmm.dll");
    HMODULE loaded = 0, system = 0;
    if (!strcmp(argv[1], "system")) {
        loaded = LoadLibraryExW(L"winmm.dll", 0, LOAD_LIBRARY_SEARCH_SYSTEM32);
    } else if (!strcmp(argv[1], "load")) {
        loaded = LoadLibraryW(path);
    } else if (!strcmp(argv[1], "load+system")) {
        loaded = LoadLibraryW(path);
        system = LoadLibraryExW(system_path, 0, LOAD_LIBRARY_SEARCH_SYSTEM32);
    } else if (!strcmp(argv[1], "system+load")) {
        system = LoadLibraryExW(system_path, 0, LOAD_LIBRARY_SEARCH_SYSTEM32);
        loaded = LoadLibraryW(path);
    }
    printf("loaded=%d\n", loaded != 0);
    if (!strcmp(argv[1], "load+system") || !strcmp(argv[1], "system+load")) {
        wchar_t by_name[MAX_PATH] = L"";
        GetModuleFileNameW(GetModuleHandleW(L"winmm.dll"), by_name, MAX_PATH);
        /* two distinct modules; which one the base name finds is the loader's business */
        printf("two=%d\nby_name=%ls\n", system && loaded && system != loaded, by_name);
    }
    if (argc > 3 && !strcmp(argv[3], "rename")) {
        wcscpy(moved, path);
        wcscat(moved, L".mapped");
        printf("renamed=%d\n", MoveFileW(path, moved) != 0);
    }
    fi_eo_detect();
    const FiEo *eo = fi_eo();
    printf("state=%d\nversion=%s\nstatus=%s\non_disk=%d\nsync=%d\nline=%s\n", eo ? eo->state : -1,
           eo ? eo->version : "", eo ? eo->status : "", eo ? eo->on_disk : -1, fi_eo_sync_enabled(), fi_eo_line());
    int version_follows = 0;
    const wchar_t *summary = fi_eo_summary(&version_follows);
    azimuth_lang_force(FI_LANG_PT_BR);
    printf("summary=%ls\ntranslated=%d\nfollows=%d\n", summary, azimuth_tr(summary) != summary, version_follows);
    printf("log=%s", logged);
    return 0;
}
