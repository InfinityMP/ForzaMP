/* The seat route's proxy (src/forzamp/proxy.c) towards a world on loopback (PLAYER_HOSTED.md 1.3: the host plays on its
   own forzamp-server; M2's link serves a friend's server as 127.0.0.1:<port>), on real UDP over 127.0.0.1 and ::1.
   A fake engine on a loopback port plays the world's side of FIUP (UDP_SOCKET_PROOF.md) with the seat's key. Checked, for
   a seat udpEndpoint of 127.0.0.1:<port> and of [::1]:<port>:
   - the proxy starts (not refused, not skipped) and gives the game [::1]:<its port>, never the engine's own port;
   - both kinds (game 0, hook 1) are proven hello -> challenge -> response -> ack, from the proxy's one socket;
   - the game's datagram sent before the proof never reaches the engine, the one after it does (from the proxy);
   - the engine's reply (from loopback, as the game's packets are) reaches the game and is not sent back to the engine.
   Outside the seat route (no FI_DEV/4.0 seat) a loopback world keeps the OD-253 path: no proxy without a seat context,
   refused with one. Synthetic ids, xuids and key only; no traffic beyond loopback. Built with -DFI_V4=1. */
#include <winsock2.h>
#include <ws2tcpip.h>
#include <stdio.h>
#include <string.h>
#include "../src/forzamp/forzamp.h"
#include "../src/core/logging.h"
#include "../src/core/support.h"

static int failures;
#define CHECK(condition)                                          \
    do {                                                          \
        if (!(condition)) {                                       \
            printf("FAILED line %d: %s\n", __LINE__, #condition); \
            ++failures;                                           \
        }                                                         \
    } while (0)

#define NOW 1700000000ull
#define PEER_XUID 2ull
static char logged[1 << 16];
static SRWLOCK logged_lock = SRWLOCK_INIT;
void log_append(const char *message) {
    AcquireSRWLockExclusive(&logged_lock);
    size_t used = strlen(logged), length = strlen(message);
    if (used + length < sizeof(logged)) memcpy(logged + used, message, length + 1);
    ReleaseSRWLockExclusive(&logged_lock);
}
void log_append_value(const char *label, int value) { (void)label; (void)value; }
void memory_copy(void *destination, const void *source, size_t size) { memmove(destination, source, size); }
int memory_equal(const void *left, const void *right, size_t size) { return !memcmp(left, right, size); }
static int test_dev = 1;
static char test_endpoint[80];
int fi_launch_protocol(void) { return 1; }
int fi_launch_network_allowed(void) { return 1; }
int fi_launch_dev(void) { return test_dev; }
size_t fi_launch_dev_endpoint(char *out, size_t cap) {
    size_t n = strlen(test_endpoint);
    if (n >= cap) n = 0;
    memcpy(out, test_endpoint, n);
    if (cap) out[n] = 0;
    return n;
}
static char test_candidates[160];
size_t fi_launch_dev_candidates(char *out, size_t cap) {
    size_t n = strlen(test_candidates);
    if (n >= cap) n = 0;
    memcpy(out, test_candidates, n);
    if (cap) out[n] = 0;
    return n;
}
unsigned long long fi_launch_server_unix(void) { return NOW; }
unsigned long long azimuth_account_xuid_value(void) { return PEER_XUID; }
int fi_launch_udp_diagnostic(const unsigned char *payload, size_t size) { (void)payload; (void)size; return 1; }
void fi_launch_event(unsigned kind, const char *detail) { (void)kind; (void)detail; }
static FiGameOps test_ops;
const FiGameOps *fi_game_ops(void) { return &test_ops; }

#include "../src/core/sha256.c"
#include "../src/forzamp/udp_proof.c"
#define PX_SILENT_MS 3000u
#include "../src/forzamp/proxy.c"

static unsigned char key[32];
static unsigned char ids[48]; /* grant, lobby, host xuid, peer xuid: as the hook's context names them */

static void set_context_of(unsigned char grant) {
    unsigned char c[89];
    memset(c, 0, sizeof(c));
    c[0] = 1;
    for (int i = 0; i < 16; ++i) c[1 + i] = (unsigned char)(grant + i), c[17 + i] = (unsigned char)(0x40 + i);
    c[40] = 7;                /* host xuid 7 (synthetic) */
    c[48] = (unsigned char)PEER_XUID;
    for (int i = 0; i < 8; ++i) c[49 + i] = (unsigned char)((NOW + 60) >> (56 - 8 * i));
    for (int i = 0; i < 32; ++i) key[i] = (unsigned char)(0xa0 ^ i);
    memcpy(c + 57, key, 32);
    memcpy(ids, c + 1, 48);
    CHECK(fi_udp_context_set(c, sizeof(c)));
}

static void set_context(void) { set_context_of(0x10); }

static int count_of(const char *needle) {
    int n = 0;
    AcquireSRWLockShared(&logged_lock);
    for (const char *p = logged; (p = strstr(p, needle)); p += strlen(needle)) ++n;
    ReleaseSRWLockShared(&logged_lock);
    return n;
}

static SOCKET loopback_socket(int family, struct sockaddr_storage *bound, int *bound_size) {
    SOCKET s = socket(family, SOCK_DGRAM, IPPROTO_UDP);
    struct sockaddr_storage a;
    memset(&a, 0, sizeof(a));
    if (family == AF_INET) {
        ((struct sockaddr_in *)&a)->sin_family = AF_INET;
        ((struct sockaddr_in *)&a)->sin_addr.s_addr = htonl(INADDR_LOOPBACK);
        *bound_size = sizeof(struct sockaddr_in);
    } else {
        ((struct sockaddr_in6 *)&a)->sin6_family = AF_INET6;
        ((struct sockaddr_in6 *)&a)->sin6_addr = in6addr_loopback;
        *bound_size = sizeof(struct sockaddr_in6);
    }
    DWORD timeout = 100;
    setsockopt(s, SOL_SOCKET, SO_RCVTIMEO, (const char *)&timeout, sizeof(timeout));
    if (bind(s, (struct sockaddr *)&a, *bound_size) != 0) return INVALID_SOCKET;
    getsockname(s, (struct sockaddr *)bound, bound_size);
    return s;
}

static unsigned short port_of(const struct sockaddr_storage *a) {
    return ntohs(a->ss_family == AF_INET ? ((const struct sockaddr_in *)a)->sin_port : ((const struct sockaddr_in6 *)a)->sin6_port);
}

static int is_fiup(const char *p, int n) { return n >= 4 && !memcmp(p, "FIUP", 4); }

/* The world's side of one good FIUP frame: a hello gets its challenge, a response its ack (then 1). */
static int engine_answer(SOCKET engine, unsigned char *p, int n, const struct sockaddr_storage *from, int from_size, int i) {
    if (p[5] == 1 && n == 104) {
        unsigned char c[147];
        memset(c, 0, sizeof(c));
        memcpy(c, p, 72); /* header, ids, the hello's nonce */
        c[5] = 2;
        for (int k = 0; k < 16; ++k) c[72 + k] = (unsigned char)(0x5a + k + i);
        if (from->ss_family == AF_INET) {
            c[88] = 4;
            memcpy(c + 89, &((const struct sockaddr_in *)from)->sin_addr, 4);
        } else {
            c[88] = 6;
            memcpy(c + 89, &((const struct sockaddr_in6 *)from)->sin6_addr, 16);
        }
        unsigned short observed = port_of(from);
        c[105] = (unsigned char)(observed >> 8);
        c[106] = (unsigned char)observed;
        for (int k = 0; k < 8; ++k) c[107 + k] = (unsigned char)((NOW + 50) >> (56 - 8 * k));
        fi_udp_sign(c, 147, key);
        sendto(engine, (const char *)c, 147, 0, (const struct sockaddr *)from, from_size);
    } else if (p[5] == 3 && n == 147) {
        p[5] = 4;
        fi_udp_sign(p, 147, key);
        sendto(engine, (const char *)p, 147, 0, (const struct sockaddr *)from, from_size);
        return 1;
    }
    return 0;
}

/* One loopback world: the seat's udpEndpoint names the fake engine; the proxy must prove and then forward both ways. */
static void loopback_world(int family) {
    struct sockaddr_storage engine_at, game_at, from;
    int engine_size, game_size, from_size;
    SOCKET engine = loopback_socket(family, &engine_at, &engine_size);
    SOCKET game = loopback_socket(AF_INET6, &game_at, &game_size);
    CHECK(engine != INVALID_SOCKET && game != INVALID_SOCKET);
    unsigned short engine_port = port_of(&engine_at);
    CHECK(engine_port != 8140); /* an ephemeral port: never a local forzamp-server's default */
    snprintf(test_endpoint, sizeof(test_endpoint), family == AF_INET ? "127.0.0.1:%u" : "[::1]:%u", engine_port);
    logged[0] = 0;
    test_dev = 1;
    set_context();

    PxAddr session, local;
    memset(&session, 0, sizeof(session));
    session.family = PX_AF_INET6;
    session.port = htons(9);
    session.address[15] = 1; /* the session's own address does not matter on the seat route */
    memset(&local, 0, sizeof(local));
    CHECK(azimuth_proxy_start(&session, &local) == 1);
    CHECK(count_of("refused") == 0 && count_of("PROXY: on, port ") == 1);
    static const unsigned char v6_loopback[16] = {0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1};
    CHECK(local.family == PX_AF_INET6 && !memcmp(local.address, v6_loopback, 16) && local.port != 0);
    CHECK(ntohs(local.port) != engine_port); /* the game talks to the proxy, never straight to the engine */

    /* the game sends before any proof: it must not reach the engine */
    sendto(game, "GAME-EARLY", 10, 0, (const struct sockaddr *)&local, sizeof(local));

    char packet[2048];
    unsigned short proxy_port = 0;
    int proved[2] = {0, 0}, unproven_data = 0, bad_mac = 0;
    for (int i = 0; i < 80 && !(proved[0] && proved[1]); ++i) {
        from_size = sizeof(from);
        int n = recvfrom(engine, packet, sizeof(packet), 0, (struct sockaddr *)&from, &from_size);
        if (n <= 0) continue;
        if (!is_fiup(packet, n)) {
            ++unproven_data;
            continue;
        }
        if (!proxy_port) proxy_port = port_of(&from);
        CHECK(port_of(&from) == proxy_port); /* both kinds from the proxy's one socket */
        unsigned char *p = (unsigned char *)packet;
        if (!fi_udp_verify(p, (size_t)n, key) || memcmp(p + 8, ids, 48)) {
            ++bad_mac;
            continue;
        }
        if (engine_answer(engine, p, n, &from, from_size, i)) proved[p[6] & 1] = 1;
    }
    CHECK(proved[0] && proved[1] && !bad_mac);
    CHECK(unproven_data == 0); /* no datagram of the game's before the proof */
    CHECK(proxy_port != 0 && proxy_port == ntohs(local.port));

    /* after the acks the route is up: the game's datagrams go to the engine through the proxy */
    for (int i = 0; i < 40 && !count_of("PROXY: authenticated UDP route selected."); ++i) Sleep(25);
    CHECK(count_of("PROXY: authenticated UDP route selected.") == 1);
    Sleep(100); /* the proxy thread marks the game kind proved on its own loop */
    sendto(game, "GAME-DATA", 9, 0, (const struct sockaddr *)&local, sizeof(local));
    int got_game = 0;
    for (int i = 0; i < 20 && !got_game; ++i) {
        from_size = sizeof(from);
        int n = recvfrom(engine, packet, sizeof(packet), 0, (struct sockaddr *)&from, &from_size);
        if (n == 9 && !memcmp(packet, "GAME-DATA", 9)) got_game = port_of(&from) == proxy_port;
        else if (n > 0 && !is_fiup(packet, n)) ++unproven_data;
    }
    CHECK(got_game && unproven_data == 0);

    /* the engine's reply comes from loopback too: it is the world's, so it goes to the game, not back to the engine */
    sendto(engine, "WORLD-DATA", 10, 0, (struct sockaddr *)&from, from_size);
    int got_world = 0;
    for (int i = 0; i < 20 && !got_world; ++i) {
        struct sockaddr_storage g;
        int g_size = sizeof(g);
        int n = recvfrom(game, packet, sizeof(packet), 0, (struct sockaddr *)&g, &g_size);
        if (n == 10 && !memcmp(packet, "WORLD-DATA", 10)) got_world = port_of(&g) == proxy_port;
    }
    CHECK(got_world);
    int looped = 0;
    for (int i = 0; i < 4; ++i) {
        from_size = sizeof(from);
        int n = recvfrom(engine, packet, sizeof(packet), 0, (struct sockaddr *)&from, &from_size);
        if (n == 10 && !memcmp(packet, "WORLD-DATA", 10)) looped = 1;
    }
    CHECK(!looped);

    azimuth_proxy_stop();
    CHECK(px_socket == PX_INVALID);
    fi_udp_context_clear();
    closesocket(engine);
    closesocket(game);
    printf("proxy_loopback_test: %s seat udpEndpoint proxied and proven (FIUP game+hook), forwarded both ways, no self-loop\n",
           family == AF_INET ? "127.0.0.1" : "[::1]");
}

/* Waits for a datagram of `size` bytes that starts with `head`; its sender in `from`. */
static int heard(SOCKET s, const char *head, size_t head_size, int size, struct sockaddr_storage *from, int *from_size) {
    char packet[2048];
    for (int i = 0; i < 30; ++i) {
        *from_size = sizeof(*from);
        int n = recvfrom(s, packet, sizeof(packet), 0, (struct sockaddr *)from, from_size);
        if (n == size && !memcmp(packet, head, head_size)) return 1;
    }
    return 0;
}

/* A lobby on a player's PC: the seat names the relay and the PC's own addresses. Each is asked, the relay's 38-byte question
   goes back as it came (only to an address of the seat), and another seat's addresses replace the first one's. */
static void seat_addresses(void) {
    struct sockaddr_storage at[4], from;
    SOCKET s[4];
    unsigned short port[4];
    int size, from_size;
    for (int i = 0; i < 4; ++i) {
        s[i] = loopback_socket(AF_INET, &at[i], &size);
        port[i] = port_of(&at[i]);
    }
    snprintf(test_endpoint, sizeof(test_endpoint), "127.0.0.1:%u", port[0]);
    snprintf(test_candidates, sizeof(test_candidates), "nonsense,127.0.0.1:%u", port[1]);
    logged[0] = 0;
    set_context();
    PxAddr session, local;
    memset(&session, 0, sizeof(session));
    session.family = PX_AF_INET6;
    session.address[15] = 1;
    CHECK(azimuth_proxy_start(&session, &local) == 1);
    CHECK(heard(s[1], "FIUP", 4, 104, &from, &from_size)); /* the PC itself */
    CHECK(heard(s[0], "FIUP", 4, 104, &from, &from_size)); /* the relay */

    char ask[38] = "FLNK\x01\x07";
    for (int i = 6; i < 38; ++i) ask[i] = (char)i;
    sendto(s[0], ask, 38, 0, (struct sockaddr *)&from, from_size);
    CHECK(heard(s[0], ask, 38, 38, &from, &from_size));
    sendto(s[2], ask, 38, 0, (struct sockaddr *)&from, from_size); /* not an address of the seat */
    CHECK(!heard(s[2], "", 0, 38, &from, &from_size));

    snprintf(test_endpoint, sizeof(test_endpoint), "127.0.0.1:%u", port[3]);
    test_candidates[0] = 0;
    set_context_of(0x60);
    CHECK(heard(s[3], "FIUP", 4, 104, &from, &from_size));
    azimuth_proxy_stop();
    fi_udp_context_clear();
    for (int i = 0; i < 4; ++i) closesocket(s[i]);
    puts("proxy_loopback_test: every address of the seat asked, the relay's question sent back, a new seat's addresses taken");
}

/* The path that was proven goes silent (the PC that runs the lobby got another address): the relay is tried again. */
static void dead_path(void) {
    struct sockaddr_storage at[2], from;
    int size, from_size;
    SOCKET relay = loopback_socket(AF_INET, &at[0], &size), pc = loopback_socket(AF_INET, &at[1], &size);
    snprintf(test_endpoint, sizeof(test_endpoint), "127.0.0.1:%u", port_of(&at[0]));
    snprintf(test_candidates, sizeof(test_candidates), "127.0.0.1:%u", port_of(&at[1]));
    logged[0] = 0;
    set_context();
    PxAddr session, local;
    memset(&session, 0, sizeof(session));
    session.family = PX_AF_INET6;
    session.address[15] = 1;
    CHECK(azimuth_proxy_start(&session, &local) == 1);
    unsigned char p[2048];
    for (int i = 0; i < 40 && !count_of("route selected"); ++i) {
        from_size = sizeof(from);
        int n = recvfrom(pc, (char *)p, sizeof(p), 0, (struct sockaddr *)&from, &from_size);
        if (n > 0) engine_answer(pc, p, n, &from, from_size, i);
    }
    CHECK(count_of("route selected") == 1);
    Sleep(100);
    while (recvfrom(relay, (char *)p, sizeof(p), 0, 0, 0) > 0) {}
    from_size = sizeof(from);
    CHECK(recvfrom(relay, (char *)p, sizeof(p), 0, (struct sockaddr *)&from, &from_size) <= 0); /* one path while it lives */
    int again = 0;
    for (int i = 0; i < 3 && !again; ++i) again = heard(relay, "FIUP", 4, 104, &from, &from_size);
    CHECK(again);
    azimuth_proxy_stop();
    fi_udp_context_clear();
    closesocket(relay);
    closesocket(pc);
    puts("proxy_loopback_test: a silent path is left and every address tried again");
}

/* Outside the seat route (no FI_DEV/4.0 seat), the OD-253 own-engine path is unchanged. */
static void own_engine_path(void) {
    PxAddr world, local;
    memset(&world, 0, sizeof(world));
    world.family = PX_AF_INET6;
    world.port = htons(5101);
    world.address[10] = world.address[11] = 0xff;
    world.address[12] = 127;
    world.address[15] = 1;
    test_dev = 0;
    logged[0] = 0;
    fi_udp_context_clear();
    local = world;
    CHECK(azimuth_proxy_start(&world, &local) == 0); /* no seat context: the game goes to its own engine itself */
    CHECK(!memcmp(&local, &world, sizeof(world)) && px_socket == PX_INVALID);
    set_context();
    CHECK(azimuth_proxy_start(&world, &local) == -1); /* a seat elsewhere: refused, as before */
    CHECK(count_of("PROXY: a loopback world while this PC holds a seat elsewhere; refused.") == 1);
    fi_udp_context_clear();
    test_dev = 1;
}

int main(void) {
    WSADATA wsa;
    WSAStartup(MAKEWORD(2, 2), &wsa);
    own_engine_path();
    loopback_world(AF_INET);
    loopback_world(AF_INET6);
    seat_addresses();
    dead_path();
    if (failures) {
        printf("proxy_loopback_test: %d FAILED\n", failures);
        return 1;
    }
    puts("proxy_loopback_test: PASS");
    return 0;
}
