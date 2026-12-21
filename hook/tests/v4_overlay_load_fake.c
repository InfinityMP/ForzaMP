/* v4_overlay_load_test: a stand-in forzamp-overlay.dll. fi_overlay_start writes what the 4.0 hook handed it (FiOverlayHostV4,
   native/overlay/include/fi_overlay_v4.h) to overlay-host.txt beside this DLL, logs one line through the host's log, and
   returns the value of FAKE_OVERLAY_RESULT (0 when unset). Synthetic, private (AGENTS.md rule 1). */
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <wchar.h>
#include <windows.h>

typedef struct {
    uint32_t abi, size;
    const wchar_t *ui_pipe;
    void *capture;
    void (*log)(const char *line);
    uint32_t flags;
    void *livery_sync;
    uint32_t lapi_port, reserved;
    const char *lapi_token;
    unsigned (*lapi_send)(const wchar_t *, const wchar_t *, const char *, size_t, char *, size_t, size_t *); /* size 72 */
} Host;

__declspec(dllexport) int32_t fi_overlay_start(const Host *host) {
    wchar_t path[MAX_PATH];
    HMODULE self = 0;
    GetModuleHandleExW(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, (LPCWSTR)(void *)&fi_overlay_start, &self);
    GetModuleFileNameW(self, path, MAX_PATH);
    wchar_t *slash = wcsrchr(path, L'\\');
    wcscpy(slash + 1, L"overlay-host.txt");
    FILE *f = _wfopen(path, L"w");
    if (f) {
        fprintf(f, "abi=%u\nsize=%u\nflags=%u\npipe_len=%u\nport=%u\ntoken=%s\nlog=%d\nsend=%d\n", host->abi, host->size, host->flags,
                host->ui_pipe ? (unsigned)wcslen(host->ui_pipe) : 9999u, host->size >= 64 ? host->lapi_port : 0,
                host->size >= 64 && host->lapi_token ? host->lapi_token : "", host->log != 0,
                host->size >= 72 && host->lapi_send != 0);
        fclose(f);
    }
    if (host->log) host->log("fake overlay: started by the hook");
    const char *result = getenv("FAKE_OVERLAY_RESULT");
    return result ? (int32_t)atoi(result) : 0;
}

/* The game's Invite friends / PLAYER DETAILS (include/fi_overlay_v4.h): writes overlay-open.txt beside this DLL (the kind and its
   arguments) and answers FAKE_OVERLAY_OPEN (1 when unset). */
__declspec(dllexport) int32_t fi_overlay_v4_open(uint32_t kind, const char *xuid, const char *gamertag) {
    wchar_t path[MAX_PATH];
    HMODULE self = 0;
    GetModuleHandleExW(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, (LPCWSTR)(void *)&fi_overlay_v4_open, &self);
    GetModuleFileNameW(self, path, MAX_PATH);
    wchar_t *slash = wcsrchr(path, L'\\');
    wcscpy(slash + 1, L"overlay-open.txt");
    FILE *f = _wfopen(path, L"a");
    if (f) {
        fprintf(f, "kind=%u xuid=%s gamertag=%s\n", kind, xuid ? xuid : "(null)", gamertag ? gamertag : "(null)");
        fclose(f);
    }
    const char *answer = getenv("FAKE_OVERLAY_OPEN");
    return answer ? (int32_t)atoi(answer) : 1;
}

BOOL WINAPI DllMain(HINSTANCE instance, DWORD reason, LPVOID reserved) {
    (void)instance, (void)reason, (void)reserved;
    return TRUE;
}
