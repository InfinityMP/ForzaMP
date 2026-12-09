/* ForzaMP hook, GPL-3.0-or-later (see LICENSE).

   Host test for src/forzamp/freeroam/freeroam_world.c (W10), built for Windows by tests/freeroam_world_test.py and
   run there or under wine. No Winsock: InetPtonW is this test's (fr_pton injected), so every host and family the world
   address asks for is seen. Synthetic addresses only. Checked: fr_loopback (::1 and IPv4-mapped 127.0.0.0/8 only);
   fr_world_address's spec (host:port, [v6]:port, a bare IPv6 host, a bare host, the default port, ports out of range),
   the order it asks (IPv4 first, then IPv6), the fallbacks to ::1 (no session address, no ws2_32, an unreadable host,
   a session address without the fh2inf: prefix), [hook] FreeRoamWorld over the session's, and a launcher session's line
   that names no address. */
#include <windows.h>
#include <stdio.h>
#include <string.h>
#include <wchar.h>

#include "../src/forzamp/freeroam/freeroam_line.c"
#include "../src/forzamp/freeroam/freeroam_com.c"
#include "../src/forzamp/freeroam/freeroam_world.c"

static char test_log[8192];
void log_append(const char *message) { strncat(test_log, message, sizeof(test_log) - strlen(test_log) - 1); }
void memory_copy(void *destination, const void *source, size_t size) { memcpy(destination, source, size); }
int memory_equal(const void *left, const void *right, size_t size) { return !memcmp(left, right, size); }
int memory_read(const void *address, void *output, size_t size) {
    memcpy(output, address, size);
    return 1;
}
size_t text_length(const char *text) { return strlen(text); }

/* freeroam_sockets.c's, injected */
static int test_ws2 = 1, test_pton_calls, test_pton_families[4];
static wchar_t test_pton_hosts[4][96];
int fr_load_ws2(void) { return test_ws2; }
int fr_pton(int family, const wchar_t *host, void *address) {
    if (test_pton_calls < 4) {
        test_pton_families[test_pton_calls] = family;
        wcsncpy(test_pton_hosts[test_pton_calls], host, 95);
    }
    ++test_pton_calls;
    unsigned char *out = address;
    if (family == FR_AF_INET) {
        unsigned part = 0, parts = 0, digits = 0;
        for (const wchar_t *p = host;; ++p) {
            if (*p >= L'0' && *p <= L'9' && digits < 3) {
                part = part * 10 + (unsigned)(*p - L'0');
                ++digits;
            } else if ((*p == L'.' || !*p) && digits && part < 256 && parts < 4) {
                out[parts++] = (unsigned char)part;
                part = digits = 0;
                if (!*p) break;
            } else {
                return 0;
            }
        }
        return parts == 4;
    }
    if (family == FR_AF_INET6 && !wcscmp(host, L"2001:db8::1")) {
        static const unsigned char v6[16] = {0x20, 0x01, 0x0d, 0xb8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1};
        memcpy(out, v6, 16);
        return 1;
    }
    return 0;
}

/* what the association reaches past this test (never called here) */
static FiGameOps test_ops;
const FiGameOps *fi_game_ops(void) { return &test_ops; }
static int test_protocol;
int fi_launch_protocol(void) { return test_protocol; }
int fi_launch_network_allowed(void) { return 1; }
void fi_launch_event(unsigned kind, const char *detail) { (void)kind; (void)detail; }
void azimuth_world_lan_entered(const void *remote) { (void)remote; }
void azimuth_world_lan_left(void) {}
void fi_ticket_guard_associated(void) {}
int azimuth_proxy_start(const void *world, void *local) { (void)world; (void)local; return 0; }
void azimuth_proxy_stop(void) {}
HRESULT azimuth_net_make_hstring(const wchar_t *text, void **out) { (void)text; *out = 0; return E_FAIL; }

static int failures;
static void check(int ok, const char *what) {
    printf("  %-82s %s\n", what, ok ? "ok" : "FAIL");
    failures += !ok;
}

static int loopback(const unsigned char tail[6]) {
    unsigned char a[16] = {0};
    memcpy(a + 10, tail, 6);
    return fr_loopback(a);
}

/* The world address of a session's "fh2inf:<spec>" (or of `raw` itself when not null), the calls and log reset first. */
static FrSockaddrIn6 world(const char *spec, const wchar_t *raw) {
    wchar_t base64[128];
    char text[128];
    test_pton_calls = 0;
    test_log[0] = 0;
    snprintf(text, sizeof(text), "fh2inf:%s", spec ? spec : "");
    fr_base64_encode(text, base64, 128);
    return fr_world_address(raw ? raw : base64);
}
static unsigned port_of(FrSockaddrIn6 a) { return ((a.port & 0xffu) << 8) | (a.port >> 8); }
static int is_loopback6(FrSockaddrIn6 a) {
    static const unsigned char one[16] = {0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1};
    return !memcmp(a.address, one, 16);
}

int main(void) {
    static const unsigned char one[6] = {0, 0, 0, 0, 0, 1}, mapped_lo[6] = {0xff, 0xff, 127, 0, 0, 1},
                               mapped_lo2[6] = {0xff, 0xff, 127, 5, 6, 7}, mapped_lan[6] = {0xff, 0xff, 10, 0, 0, 1},
                               two[6] = {0, 0, 0, 0, 0, 2}, zero[6] = {0};
    check(loopback(one) && loopback(mapped_lo) && loopback(mapped_lo2), "loopback: ::1 and ::ffff:127.x.y.z");
    check(!loopback(mapped_lan) && !loopback(two) && !loopback(zero), "not loopback: ::ffff:10.0.0.1, ::2, ::");
    unsigned char remote6[16] = {0x20, 0x01, 0x0d, 0xb8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1};
    unsigned char mapped_remote6[16] = {1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0xff, 0xff, 127, 0, 0, 1};
    check(!fr_loopback(remote6) && !fr_loopback(mapped_remote6), "not loopback: 2001:db8::1, 127.0.0.1 behind a nonzero prefix");

    FrSockaddrIn6 a = world("192.168.10.40:5101", 0);
    static const unsigned char v4[16] = {0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0xff, 0xff, 192, 168, 10, 40};
    check(a.family == FR_AF_INET6 && port_of(a) == 5101 && !memcmp(a.address, v4, 16) && !a.flow && !a.scope,
          "host:port: an IPv4-mapped sockaddr_in6, the port in network order");
    check(test_pton_calls == 1 && test_pton_families[0] == FR_AF_INET && !wcscmp(test_pton_hosts[0], L"192.168.10.40"),
          "IPv4 asked first, with the host alone");
    check(strstr(test_log, "FREEROAM: world [192.168.10.40]:5101 (from the session).") != 0, "its line names the source");

    a = world("[2001:db8::1]:6000", 0);
    check(port_of(a) == 6000 && !memcmp(a.address, remote6, 16) && test_pton_calls == 2 &&
              test_pton_families[1] == FR_AF_INET6 && !wcscmp(test_pton_hosts[1], L"2001:db8::1"),
          "[v6]:port: IPv4 refused, then IPv6, the brackets off");
    a = world("2001:db8::1", 0);
    check(port_of(a) == 5101 && !memcmp(a.address, remote6, 16), "a bare IPv6 host keeps the default port");
    a = world("10.0.0.2", 0);
    check(port_of(a) == 5101 && a.address[15] == 2, "a bare host: the default port");
    a = world("10.0.0.2:0", 0);
    check(port_of(a) == 5101, "port 0: the default port");
    a = world("10.0.0.2:70000", 0);
    check(port_of(a) == 5101, "a port past 65535: the default port");
    a = world("10.0.0.2:65535", 0);
    check(port_of(a) == 65535, "port 65535 kept");

    a = world("not a host:7000", 0);
    check(is_loopback6(a) && port_of(a) == 7000 && strstr(test_log, "(from the unreadable host; default).") != 0,
          "an unreadable host: ::1, its port kept, said so");
    a = world(0, L"ZmgybmV0LWdhbWUtc2VydmVy"); /* fh2-mods' placeholder, no fh2inf: prefix */
    check(is_loopback6(a) && port_of(a) == 5101 && !test_pton_calls && strstr(test_log, "(from the default)."),
          "no fh2inf: address: ::1 on the default port, nothing asked");
    a = world(0, L"");
    check(is_loopback6(a) && !test_pton_calls, "no session address: ::1");
    a = world(0, L"not*base64");
    check(is_loopback6(a) && !test_pton_calls, "not base64: ::1");
    test_ws2 = 0;
    a = world("192.168.10.40:5101", 0);
    check(is_loopback6(a) && port_of(a) == 5101 && !test_pton_calls && strstr(test_log, "(from the no ws2_32; default)."),
          "no ws2_32: ::1, nothing asked, said so");
    test_ws2 = 1;

    check(fr_world_set_override(L"172.16.0.9:7000"), "[hook] FreeRoamWorld set");
    a = world("192.168.10.40:5101", 0);
    check(port_of(a) == 7000 && a.address[15] == 9 && !wcscmp(test_pton_hosts[0], L"172.16.0.9") &&
              strstr(test_log, "(from the [hook] FreeRoamWorld).") != 0,
          "[hook] FreeRoamWorld wins over the session's");
    check(!fr_world_set_override(L""), "[hook] FreeRoamWorld cleared");
    test_protocol = 1;
    a = world("192.168.10.40:5101", 0);
    check(!memcmp(a.address, v4, 16) && !strcmp(test_log, "FREEROAM: session destination resolved (address omitted).\r\n"),
          "a launcher session: the same address, a line without it");
    test_protocol = 0;

    printf(failures ? "freeroam_world_test: %d FAILED\n" : "freeroam_world_test: ok\n", failures);
    return failures != 0;
}
