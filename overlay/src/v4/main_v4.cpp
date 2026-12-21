// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-only; see LICENSE and NOTICE.
// ForzaMP overlay, 4.0: the fi_overlay_start entry for the 4.0 hook
// (include/fi_overlay_v4.h), the log and the passthrough. The same shape as main.cpp (3.x), which this flavour does not
// build: no UI pipe, no 3.x sidebar (the overlay page is the launcher's, drawn by overlay_v4.cpp from its local API).
// It returns at once; the work runs on the overlay's own threads and in the game's
// Present (dx12.cpp, the same hooks as 3.x). Any fault turns the overlay off and the game keeps running untouched.
#include "../overlay.h"
#include "kit_v4.h"
#include "toasts_v4.h"

#include <MinHook.h>

#include <atomic>
#include <cstdarg>
#include <cstdio>
#include <mutex>

#include "fi_overlay_v4.h"

namespace fi {

namespace {
std::atomic<bool> g_started{false};
std::atomic<bool> g_passthrough{false};
std::mutex g_log_lock;
void (*g_host_log)(const char *) = nullptr;
wchar_t g_log_path[MAX_PATH] = L"";
bool g_dev = false;
HMODULE g_self = nullptr;
unsigned g_port = 0;
char g_token[160] = "";
v4::LapiSend g_in_process = nullptr; // Infinity Launcher's start: the hook's own answers (FiOverlayHostV4.lapi_send)

void WriteLogLine(const char *line) {
    if (g_host_log) {
        g_host_log(line);
        return;
    }
    std::lock_guard<std::mutex> lock(g_log_lock);
    HANDLE file = CreateFileW(g_log_path, FILE_APPEND_DATA, FILE_SHARE_READ, nullptr, OPEN_ALWAYS, 0, nullptr);
    if (file == INVALID_HANDLE_VALUE) {
        return;
    }
    DWORD written = 0;
    WriteFile(file, line, static_cast<DWORD>(strlen(line)), &written, nullptr);
    WriteFile(file, "\r\n", 2, &written, nullptr);
    CloseHandle(file);
}

DWORD WINAPI StartThread(void *) {
    // the render hooks first: a game that creates its swapchain early (FM5) must not wait (OD-206 T3)
    if (MH_Initialize() != MH_OK) {
        Passthrough("MinHook did not initialise");
        return 0;
    }
    if (!InstallRenderHooks()) {
        Passthrough("the D3D12 hooks could not be installed");
        return 0;
    }
    // the game's own reading of the pad: LB + RB held (or Guide) opens the overlay page and the game then reads an idle pad; Y fills
    // the invite toasts' hold (and is kept from the game while one is up)
    InstallGamepadHook();
    const bool http = v4::KitStart(g_self, g_port, g_token, g_in_process);
    SecureZeroMemory(g_token, sizeof(g_token)); // the kit keeps its own copy (the Authorization header)
    if (!http) {
        Log("4.0 overlay: WinHTTP is not available: the launcher's window shows its toasts and its overlay");
        return 0;
    }
    if (g_in_process) Log("4.0 overlay: the hook answers the page and the toasts in-process (no launcher to reach)");
    v4::StartToasts();
    v4::StartOverlay();
    Log("4.0 overlay: hooks installed; waiting for the game's first frame");
    return 0;
}
} // namespace

void Log(const char *format, ...) {
    char line[512];
    va_list args;
    va_start(args, format);
    vsnprintf(line, sizeof(line), format, args);
    va_end(args);
    WriteLogLine(line);
}

void Passthrough(const char *why) {
    if (g_passthrough.exchange(true)) {
        return;
    }
    MH_DisableHook(MH_ALL_HOOKS);
    Log("passthrough: %s (the game runs without the overlay; the launcher shows its toasts in its own window)", why);
}

bool InPassthrough() { return g_passthrough.load(); }

bool DevHost() { return g_dev; }

bool OfflineSession() { return false; }

void SetGameReadiness(bool) {}

bool GameReady() { return true; }

} // namespace fi

extern "C" __declspec(dllexport) int32_t fi_overlay_start(const FiOverlayHost *host) {
    if (!host) {
        return FI_OVERLAY_E_NULL;
    }
    if (host->abi != FI_OVERLAY_ABI) {
        return FI_OVERLAY_E_ABI;
    }
    // 4.0 only: the launcher's local API, not a UI pipe (a 3.x hook's host is refused, the game runs without the overlay)
    if (host->size < FI_OVERLAY_V4_HOST_OLD || !(host->flags & FI_OVERLAY_V4)) {
        return FI_OVERLAY_E_SIZE;
    }
    const auto *v4 = reinterpret_cast<const FiOverlayHostV4 *>(host);
    size_t token = 0;
    if (v4->lapi_token) {
        while (token < sizeof(fi::g_token) && v4->lapi_token[token]) {
            const char c = v4->lapi_token[token];
            if (c <= 0x20 || c >= 0x7f) return FI_OVERLAY_E_PIPE;
            ++token;
        }
    }
    // size 72: the hook's in-process answer; with no port and no token it takes every request (Infinity Launcher's start)
    const fi::v4::LapiSend in_process = host->size >= sizeof(FiOverlayHostV4) ? v4->lapi_send : nullptr;
    const bool hook_answers = in_process && !v4->lapi_port && token == 0;
    if (!hook_answers && (!v4->lapi_port || v4->lapi_port > 65535 || token == 0 || token >= sizeof(fi::g_token))) {
        return FI_OVERLAY_E_PIPE; // no local API to reach
    }
    if (fi::g_started.exchange(true)) {
        return FI_OVERLAY_E_AGAIN;
    }
    // pinned: nothing can unload the code the game's Present now jumps into
    HMODULE self = nullptr;
    GetModuleHandleExW(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_PIN,
                       reinterpret_cast<LPCWSTR>(&fi_overlay_start), &self);
    fi::g_self = self;
    fi::g_host_log = host->log;
    fi::g_dev = (host->flags & FI_OVERLAY_DEV) != 0;
    fi::g_port = v4->lapi_port;
    if (token) memcpy(fi::g_token, v4->lapi_token, token); // the hook's buffer is not ours to keep
    fi::g_token[token] = 0;
    fi::g_in_process = hook_answers ? in_process : nullptr;
    if (!fi::g_host_log) {
        GetModuleFileNameW(self, fi::g_log_path, MAX_PATH);
        if (wchar_t *slash = wcsrchr(fi::g_log_path, L'\\')) {
            wcscpy_s(slash + 1, MAX_PATH - (slash + 1 - fi::g_log_path), L"forzamp-overlay.log");
        }
    }
    HANDLE thread = CreateThread(nullptr, 0, fi::StartThread, nullptr, 0, nullptr);
    if (!thread) {
        return FI_OVERLAY_E_PANIC;
    }
    CloseHandle(thread);
    return FI_OVERLAY_OK;
}

BOOL WINAPI DllMain(HINSTANCE, DWORD, LPVOID) { return TRUE; }
