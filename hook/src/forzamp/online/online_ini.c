/* ForzaMP hook, GPL-3.0-or-later (see LICENSE).

   online.ini, Infinity Launcher's settings file for the mod (docs/contracts/MOD_ONLINE.md 2): flat key=value lines, values
   with or without quotes, rewritten before every start. Nothing of it is logged; the secret is zeroed once copied. */
#include "online.h"
#include "../forzamp.h"
#include "../../core/support.h"

#define INI_FILE_MAX 8192u

static int ini_is(const char *text, size_t size, const char *want) {
    return size == text_length(want) && memory_equal(text, want, size);
}

static int ini_space(char c) {
    return c == ' ' || c == '\t';
}

static int ini_lower(char c) {
    return c >= 'A' && c <= 'Z' ? c + 32 : c;
}

/* A dotted IPv4 literal into `a`: 1 when it is one. */
static int ini_ipv4(const char *h, size_t n, unsigned a[4]) {
    size_t at = 0;
    for (int part = 0; part < 4; ++part) {
        size_t start = at;
        unsigned v = 0;
        while (at < n && h[at] >= '0' && h[at] <= '9' && at - start < 3) v = v * 10u + (unsigned)(h[at++] - '0');
        if (at == start || v > 255) return 0;
        a[part] = v;
        if (part < 3 && (at >= n || h[at++] != '.')) return 0;
    }
    return at == n;
}

/* Plain http is for this PC and its own network only (the private ranges livery_world.c's lw_private takes): localhost,
   a name under .local (mDNS on the LAN), 127/8, 10/8, 172.16/12, 192.168/16, 169.254/16, [::1], [fc00::/7], [fe80::/10]. */
static int ini_private_host(const char *h, size_t n) {
    unsigned a[4];
    if (n == 9) {
        int same = 1;
        for (size_t i = 0; i < 9; ++i) same &= ini_lower(h[i]) == "localhost"[i];
        if (same) return 1;
    }
    if (n > 6 && h[n - 6] == '.' && ini_lower(h[n - 5]) == 'l' && ini_lower(h[n - 4]) == 'o' && ini_lower(h[n - 3]) == 'c' &&
        ini_lower(h[n - 2]) == 'a' && ini_lower(h[n - 1]) == 'l') {
        return 1;
    }
    if (ini_ipv4(h, n, a)) {
        return a[0] == 127 || a[0] == 10 || (a[0] == 172 && (a[1] & 0xf0u) == 16) || (a[0] == 192 && a[1] == 168) ||
               (a[0] == 169 && a[1] == 254);
    }
    if (n >= 2 && h[0] == '[' && h[n - 1] == ']') {
        if (n == 5 && memory_equal(h, "[::1]", 5)) return 1;
        char c0 = n > 2 ? ini_lower(h[1]) : 0, c1 = n > 3 ? ini_lower(h[2]) : 0, c2 = n > 4 ? ini_lower(h[3]) : 0;
        if (c0 == 'f' && (c1 == 'c' || c1 == 'd') && n > 5 && h[5] == ':') return 1; /* fc00::/7, four hex digits */
        if (c0 == 'f' && c1 == 'e' && (c2 == '8' || c2 == '9' || c2 == 'a' || c2 == 'b') && n > 5 && h[5] == ':') return 1;
    }
    return 0;
}

/* http[s]://host[:port][/path], nothing else: a host of [A-Za-z0-9.-] or a bracketed IPv6 literal, no userinfo, query or
   fragment; the path printable ASCII without '"', '\\', '@', '?', '#' or a space; plain http only for a private host
   (ini_private_host); at most `cap` - 1 bytes. */
static int ini_url(const char *v, size_t n, size_t cap) {
    int secure = n >= 8 && memory_equal(v, "https://", 8);
    size_t at = secure ? 8 : n >= 7 && memory_equal(v, "http://", 7) ? 7 : 0;
    if (!at || n <= at || n >= cap) return 0;
    size_t host = at;
    if (v[at] == '[') {
        ++at;
        while (at < n && ((v[at] >= '0' && v[at] <= '9') || (ini_lower(v[at]) >= 'a' && ini_lower(v[at]) <= 'f') ||
                          v[at] == ':' || v[at] == '.')) {
            ++at;
        }
        if (at >= n || v[at] != ']' || at == host + 1) return 0;
        ++at;
    } else {
        while (at < n && ((v[at] >= 'a' && v[at] <= 'z') || (v[at] >= 'A' && v[at] <= 'Z') || (v[at] >= '0' && v[at] <= '9') ||
                          v[at] == '.' || v[at] == '-')) {
            ++at;
        }
        if (at == host) return 0;
    }
    size_t host_end = at;
    if (at < n && v[at] == ':') {
        size_t digits = ++at;
        unsigned port = 0;
        while (at < n && v[at] >= '0' && v[at] <= '9' && at - digits < 5) port = port * 10u + (unsigned)(v[at++] - '0');
        if (at == digits || !port || port > 65535u) return 0;
    }
    if (at < n && v[at] != '/') return 0;
    for (; at < n; ++at) {
        char c = v[at];
        if (c <= 0x20 || c >= 0x7f || c == '"' || c == '\\' || c == '@' || c == '?' || c == '#') return 0;
    }
    return secure || ini_private_host(v + host, host_end - host);
}

/* A gamertag: 3-16 of A-Z a-z 0-9 _ - (AccountStore.ValidName). */
static int ini_name(const char *v, size_t n) {
    if (n < 3 || n > 16) return 0;
    for (size_t i = 0; i < n; ++i) {
        char c = v[i];
        if (!((c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') || (c >= '0' && c <= '9') || c == '_' || c == '-')) return 0;
    }
    return 1;
}

static int ini_hex_lower(const char *v, size_t n) {
    for (size_t i = 0; i < n; ++i) {
        if (!((v[i] >= '0' && v[i] <= '9') || (v[i] >= 'a' && v[i] <= 'f'))) return 0;
    }
    return 1;
}

/* A device key d.<8 hex>.<32 hex>, or six digits (AccountStore.ValidSecret). */
static int ini_secret(const char *v, size_t n) {
    if (n == 43) return v[0] == 'd' && v[1] == '.' && v[10] == '.' && ini_hex_lower(v + 2, 8) && ini_hex_lower(v + 11, 32);
    if (n != 6) return 0;
    for (size_t i = 0; i < 6; ++i) {
        if (v[i] < '0' || v[i] > '9') return 0;
    }
    return 1;
}

static void ini_copy(char *out, size_t cap, const char *v, size_t n) {
    if (n >= cap) n = cap - 1;
    memory_copy(out, v, n);
    out[n] = 0;
}

const char *fi_online_ini_parse(const char *text, size_t size, FiOnlineIni *out) {
    int has_server = 0, bad_server = 0, has_name = 0, bad_name = 0, has_pin = 0, bad_pin = 0, bad_identity = 0;
    int in_section = 0; /* Infinity Launcher writes top-level keys only: a key under any [section] is not one of them */
    out->server[0] = out->identity[0] = out->name[0] = out->pin[0] = 0;
    out->consent = out->discord = 0;
    size_t at = size >= 3 && (unsigned char)text[0] == 0xef && (unsigned char)text[1] == 0xbb && (unsigned char)text[2] == 0xbf
                    ? 3
                    : 0;
    while (at < size) {
        size_t end = at;
        while (end < size && text[end] != '\n') ++end;
        size_t a = at, b = end;
        at = end + 1;
        if (b > a && text[b - 1] == '\r') --b;
        while (a < b && ini_space(text[a])) ++a;
        while (b > a && ini_space(text[b - 1])) --b;
        if (a < b && text[a] == '[') in_section = 1;
        if (a == b || text[a] == ';' || text[a] == '#' || in_section) continue;
        size_t eq = a;
        while (eq < b && text[eq] != '=') ++eq;
        if (eq == b) continue;
        size_t ka = a, kb = eq, va = eq + 1, vb = b;
        while (kb > ka && ini_space(text[kb - 1])) --kb;
        while (va < vb && ini_space(text[va])) ++va;
        if (vb - va >= 2 && (text[va] == '"' || text[va] == '\'') && text[vb - 1] == text[va]) {
            ++va;
            --vb;
        }
        int control = 0;
        for (size_t i = va; i < vb; ++i) control |= (unsigned char)text[i] < 0x20 || (unsigned char)text[i] == 0x7f;
        const char *key = text + ka, *v = text + va;
        size_t key_size = kb - ka, n = vb - va;
        if (ini_is(key, key_size, "server")) {
            has_server = 1;
            while (n && v[n - 1] == '/') --n;
            bad_server = control || !ini_url(v, n, sizeof(out->server));
            if (!bad_server) ini_copy(out->server, sizeof(out->server), v, n);
        } else if (ini_is(key, key_size, "identity")) {
            while (n && v[n - 1] == '/') --n;
            bad_identity = control || (n && !ini_url(v, n, sizeof(out->identity)));
            out->identity[0] = 0;
            if (!bad_identity) ini_copy(out->identity, sizeof(out->identity), v, n);
        } else if (ini_is(key, key_size, "pin_name")) {
            has_name = 1;
            bad_name = control || !ini_name(v, n);
            if (!bad_name) ini_copy(out->name, sizeof(out->name), v, n);
        } else if (ini_is(key, key_size, "pin")) {
            has_pin = 1;
            bad_pin = control || !ini_secret(v, n);
            fi_udp_zero(out->pin, sizeof(out->pin));
            if (!bad_pin) ini_copy(out->pin, sizeof(out->pin), v, n);
        } else if (ini_is(key, key_size, "consent18")) {
            out->consent = !control && n == 1 && v[0] == '1';
        } else if (ini_is(key, key_size, "pin_discord")) {
            out->discord = !control && n == 1 && v[0] == '1';
        }
        /* beholder, infinity.store and any other key: not this step's */
    }
    const char *why = !has_server   ? "online.ini has no server"
                      : bad_server  ? "online.ini's server is not an https:// URL (plain http:// only for this PC or its local network)"
                      : bad_identity ? "online.ini's identity is not an https:// URL (plain http:// only for this PC or its local network)"
                      : !has_name   ? "online.ini has no pin_name"
                      : bad_name    ? "online.ini's pin_name is not a gamertag (3-16 letters, digits, '_' or '-')"
                      : !has_pin    ? "online.ini has no pin"
                      : bad_pin     ? "online.ini's pin is not a device key"
                                    : 0;
    if (why) fi_udp_zero(out->pin, sizeof(out->pin));
    return why;
}

static wchar_t online_root[PATH_CAPACITY]; /* <Azimuth> of a start fi_online_load took (the overlay's folder) */

int fi_online_load(const wchar_t *root, const char **why) {
    static wchar_t folder[PATH_CAPACITY], path[PATH_CAPACITY];
    static char text[INI_FILE_MAX];
    static FiOnlineIni ini;
    wchar_t flag[8];
    size_t n = 0;
    DWORD got = 0;
    *why = "";
    SetLastError(0);
    DWORD f = GetEnvironmentVariableW(L"INFINITY_LAUNCHER", flag, ARRAY_COUNT(flag));
    if (f != 1 || flag[0] != L'1') return 0;
    if (!path_join(folder, root, L"data\\forzamp") || !path_join(path, folder, L"online.ini")) {
        *why = "the path of data\\forzamp\\online.ini is too long";
        return 0;
    }
    HANDLE file = CreateFileW(path, GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, 0, OPEN_EXISTING,
                              FILE_ATTRIBUTE_NORMAL, 0);
    if (file == INVALID_HANDLE_VALUE) {
        *why = "data\\forzamp\\online.ini cannot be read";
        return 0;
    }
    while (n + 1 < sizeof(text) && ReadFile(file, text + n, (DWORD)(sizeof(text) - 1 - n), &got, 0) && got) n += got;
    CloseHandle(file);
    if (n + 1 >= sizeof(text)) {
        fi_udp_zero(text, sizeof(text));
        *why = "data\\forzamp\\online.ini is larger than 8 KiB";
        return 0;
    }
    const char *wrong = fi_online_ini_parse(text, n, &ini);
    fi_udp_zero(text, sizeof(text)); /* the secret */
    if (wrong) {
        *why = wrong;
        return 0;
    }
    for (n = 0; root[n] && n + 1 < PATH_CAPACITY; ++n) online_root[n] = root[n];
    online_root[n] = 0;
    fi_online_begin(&ini);
    fi_udp_zero(&ini, sizeof(ini));
    return 1;
}

const wchar_t *fi_online_root(void) {
    return online_root;
}
