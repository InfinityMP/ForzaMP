// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-only; see LICENSE and NOTICE.
// The tests' stand-in for the hook's lapi_send: the overlay asks the hook in-process, so these hosts answer for it by forwarding
// each request over loopback HTTP to a fixture server, with the fixture's bearer token (the hosts' drawing modes; run_all.py
// runs only their --selftest). Test code only: the overlay itself has no HTTP client.
#pragma once

#include <windows.h>
#include <winhttp.h>

#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <string>

#pragma comment(lib, "winhttp.lib")

namespace fixture {

inline unsigned g_port = 0;
inline std::wstring g_auth; // "Authorization: Bearer <token>\r\n"

// The session file of the fixture: launcher = "127.0.0.1:<port>" and launcher_token (never printed).
inline bool ReadSession(const wchar_t *path, unsigned &port, std::string &token) {
    FILE *f = nullptr;
    if (_wfopen_s(&f, path, L"rb") || !f) return false;
    char line[1024];
    while (std::fgets(line, sizeof(line), f)) {
        std::string l(line);
        auto value = [&l](const char *key) -> std::string {
            const std::string k = std::string(key) + " = \"";
            if (l.rfind(k, 0) != 0) return "";
            const size_t end = l.find('"', k.size());
            return end == std::string::npos ? "" : l.substr(k.size(), end - k.size());
        };
        if (auto v = value("launcher"); v.rfind("127.0.0.1:", 0) == 0) port = static_cast<unsigned>(std::atoi(v.c_str() + 10));
        if (auto v = value("launcher_token"); !v.empty()) token = v;
    }
    std::fclose(f);
    return port && !token.empty();
}

inline void Use(unsigned port, const std::string &token) {
    g_port = port;
    g_auth = L"Authorization: Bearer " + std::wstring(token.begin(), token.end()) + L"\r\n";
}

// FiOverlayHostV4.lapi_send
inline uint32_t Send(const wchar_t *method, const wchar_t *path, const char *body, size_t body_size, char *out, size_t cap, size_t *size) {
    *size = 0;
    if (cap) out[0] = 0;
    static HINTERNET session = WinHttpOpen(L"ForzaMPOverlayTestHost/4", WINHTTP_ACCESS_TYPE_NO_PROXY, WINHTTP_NO_PROXY_NAME, WINHTTP_NO_PROXY_BYPASS, 0);
    if (!session || !g_port || !cap) return 0;
    HINTERNET connection = WinHttpConnect(session, L"127.0.0.1", static_cast<INTERNET_PORT>(g_port), 0);
    if (!connection) return 0;
    HINTERNET request = WinHttpOpenRequest(connection, method, path, nullptr, WINHTTP_NO_REFERER, WINHTTP_DEFAULT_ACCEPT_TYPES, 0);
    DWORD status = 0, status_size = sizeof(status);
    if (request) {
        WinHttpSetTimeouts(request, 2000, 2000, 5000, 25000);
        std::wstring headers = g_auth;
        if (body && body_size) headers += L"Content-Type: application/json\r\n";
        const BOOL sent = WinHttpSendRequest(request, headers.c_str(), static_cast<DWORD>(-1L),
                                             body && body_size ? const_cast<char *>(body) : WINHTTP_NO_REQUEST_DATA,
                                             static_cast<DWORD>(body_size), static_cast<DWORD>(body_size), 0);
        size_t used = 0;
        if (sent && WinHttpReceiveResponse(request, nullptr) &&
            WinHttpQueryHeaders(request, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_HEADER_NAME_BY_INDEX, &status,
                                &status_size, WINHTTP_NO_HEADER_INDEX)) {
            for (;;) {
                DWORD available = 0, read = 0;
                if (!WinHttpQueryDataAvailable(request, &available) || !available) break;
                if (used + available >= cap) { status = 0; used = 0; break; }
                if (!WinHttpReadData(request, out + used, available, &read)) break;
                used += read;
            }
            out[used] = 0;
            *size = used;
        } else {
            status = 0;
        }
        WinHttpCloseHandle(request);
    }
    WinHttpCloseHandle(connection);
    return status;
}

} // namespace fixture
