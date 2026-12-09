/* ForzaMP hook, GPL-3.0-or-later (see LICENSE).

   The world's LAN socket (CR-S59, GAME_PLATFORM.md 3a "Liveries"): for a world on this PC or this network that the game reached
   directly (no proxy socket to speak from), the hook speaks to the relay from a socket of its own (the relay binds a private
   peer's other ports), and the relay's answers come back on it: another car's state (to the selected game's relay_carstate,
   games/game_ops.h). Anything else the relay might still send there (an older relay's voice kinds 0x3E93/0x3E94 included)
   is dropped unread.
   OD-66's live livery channel through the world's relay is retired; the game's livery calls and the remote-paint receiver
   boundary are FH2's (games/fh2/livery_receiver.c).

   Nothing here logs a player's XUID. */
#include "forzamp.h"
#include "../core/logging.h"
#include "../core/support.h"

static unsigned lw_be16(const unsigned char *p) { return (unsigned)p[0] << 8 | p[1]; }

/* ------------------------------------------------------------- the world's LAN socket */

typedef UINT_PTR(WINAPI *LwSocketFn)(int, int, int);
typedef int(WINAPI *LwSetOptionFn)(UINT_PTR, int, int, const char *, int);
typedef int(WINAPI *LwRecvFromFn)(UINT_PTR, char *, int, int, void *, int *);
typedef int(WINAPI *LwSendToFn)(UINT_PTR, const char *, int, int, const void *, int);
typedef int(WINAPI *LwCloseFn)(UINT_PTR);
typedef int(WINAPI *LwStartupFn)(WORD, void *);
#define LW_INVALID ((UINT_PTR)~(UINT_PTR)0)

static struct {
    LwSocketFn socket;
    LwSetOptionFn setsockopt;
    LwRecvFromFn recvfrom;
    LwSendToFn sendto;
    LwCloseFn closesocket;
    LwStartupFn startup;
} lw_ws;
static volatile LONG lw_ws_loaded;

static int lw_ws_load(void) {
    if (lw_ws_loaded) return lw_ws_loaded > 0;
    HMODULE ws2 = LoadLibraryExW(L"ws2_32.dll", 0, LOAD_LIBRARY_SEARCH_SYSTEM32);
    if (ws2) {
        lw_ws.socket = (LwSocketFn)(uintptr_t)GetProcAddress(ws2, "socket");
        lw_ws.setsockopt = (LwSetOptionFn)(uintptr_t)GetProcAddress(ws2, "setsockopt");
        lw_ws.recvfrom = (LwRecvFromFn)(uintptr_t)GetProcAddress(ws2, "recvfrom");
        lw_ws.sendto = (LwSendToFn)(uintptr_t)GetProcAddress(ws2, "sendto");
        lw_ws.closesocket = (LwCloseFn)(uintptr_t)GetProcAddress(ws2, "closesocket");
        lw_ws.startup = (LwStartupFn)(uintptr_t)GetProcAddress(ws2, "WSAStartup");
    }
    int ok = ws2 && lw_ws.socket && lw_ws.setsockopt && lw_ws.recvfrom && lw_ws.sendto && lw_ws.closesocket &&
             lw_ws.startup;
    if (ok) {
        static unsigned char data[512]; /* WSADATA */
        ok = lw_ws.startup(0x0202, data) == 0;
    }
    lw_ws_loaded = ok ? 1 : -1;
    return ok;
}

/* the world (a sockaddr_in6, as freeroam.c has it) and whether the own socket speaks to it */
static unsigned char lw_world[28];
static volatile LONG lw_serial; /* a new world, or none: the worker of an older one stops */
static int lw_lan;              /* 1 the own socket is open for this world */
static UINT_PTR lw_socket = LW_INVALID;
/* Leave and terminal control may race. Transfer ownership before closing so they cannot
   close the same descriptor twice (the second close could hit an unrelated reused handle). */
static void lw_close_socket(void) {
    UINT_PTR owned = (UINT_PTR)InterlockedExchangePointer((void *volatile *)&lw_socket, (void *)LW_INVALID);
    if (owned != LW_INVALID) lw_ws.closesocket(owned);
}

static int lw_private(const unsigned char *a /* 16 bytes */) {
    int mapped = 1;
    for (int i = 0; i < 10 && mapped; ++i) mapped = a[i] == 0;
    mapped = mapped && a[10] == 0xff && a[11] == 0xff;
    if (mapped) {
        const unsigned char *v4 = a + 12;
        return v4[0] == 10 || v4[0] == 127 || (v4[0] == 172 && (v4[1] & 0xf0) == 16) ||
               (v4[0] == 192 && v4[1] == 168) || (v4[0] == 169 && v4[1] == 254);
    }
    int loopback = 1;
    for (int i = 0; i < 15 && loopback; ++i) loopback = a[i] == 0;
    return (loopback && a[15] == 1) || (a[0] & 0xfe) == 0xfc || (a[0] == 0xfe && (a[1] & 0xc0) == 0x80);
}

/* The world's worker: the relay's carstate answers on the own socket. */
static DWORD WINAPI lw_worker(void *argument) {
    LONG serial = (LONG)(intptr_t)argument;
    static unsigned char packet[1024];
    unsigned char from[64];
    while (lw_serial == serial && fi_launch_network_allowed()) {
        UINT_PTR s = lw_socket;
        if (s == LW_INVALID) break;
        int from_size = (int)sizeof(from);
        int n = lw_ws.recvfrom(s, (char *)packet, sizeof(packet), 0, from, &from_size);
        if (lw_serial != serial || !fi_launch_network_allowed()) break;
        if (n >= 2 && lw_be16(packet) == 0x3E91u) {
            /* the relay passing another car's state: only from the world itself (family and port, then the address) */
            if (from_size >= 24 && memory_equal(from, lw_world, 4) && memory_equal(from + 8, lw_world + 8, 16) && fi_game_ops()->relay_carstate) fi_game_ops()->relay_carstate(packet, n);
        } else if (n < 0) {
            Sleep(100); /* nothing sent from it yet (unbound), or the timeout */
        }
    }
    return 0;
}

/* freeroam.c: the game joined a world (`remote`: its sockaddr_in6). */
void azimuth_world_lan_entered(const void *remote) {
    if (!fi_launch_protocol() || !remote || !fi_launch_network_allowed()) return;
    const unsigned char *r = remote;
    LONG serial = InterlockedIncrement(&lw_serial);
    lw_lan = 0;
    lw_close_socket();
    memory_copy(lw_world, r, sizeof(lw_world));
    /* FIUP proves game and hook kinds separately on the forwarding socket, and a world elsewhere is
       reached through the joining player's proxy socket: no own socket for either */
    if (azimuth_proxy_proof_mode() || !lw_private(r + 8)) return;
    UINT_PTR s = lw_ws_load() ? lw_ws.socket(23 /* AF_INET6 */, 2 /* SOCK_DGRAM */, 17 /* IPPROTO_UDP */) : LW_INVALID;
    if (s == LW_INVALID) {
        log_append("CARSTATE: no socket for the world's relay on this network; other cars' lights and roofs stay "
                   "as the game has them.\r\n");
        return;
    }
    DWORD off = 0, timeout = 100;
    lw_ws.setsockopt(s, 41 /* IPPROTO_IPV6 */, 27 /* IPV6_V6ONLY */, (const char *)&off, sizeof(off));
    lw_ws.setsockopt(s, 0xffff /* SOL_SOCKET */, 0x1006 /* SO_RCVTIMEO */, (const char *)&timeout, sizeof(timeout));
    lw_socket = s;
    lw_lan = 1;
    if (!fi_launch_network_allowed()) {
        azimuth_world_lan_left();
        return;
    }
    HANDLE t = CreateThread(0, 0, lw_worker, (void *)(intptr_t)serial, 0, 0);
    if (t) CloseHandle(t);
    log_append("CARSTATE: the world's relay on this network is reached from this PC's own socket.\r\n");
}

/* carstate.c: a message to the world's relay from this hook's own socket, for a world on this
   network that the game reached directly (no proxy socket to speak from; the relay binds a
   private peer's other ports). 1 sent. The relay's answers come back on the same socket. */
int azimuth_world_lan_send(const void *data, int size) {
    UINT_PTR s = lw_socket;
    if (!fi_launch_network_allowed() || !lw_lan || s == LW_INVALID) return 0;
    return lw_ws.sendto(s, (const char *)data, size, 0, lw_world, (int)sizeof(lw_world)) == size;
}

/* freeroam.c and launch.c: the game left the world (or online was suspended). */
void azimuth_world_lan_left(void) {
    InterlockedIncrement(&lw_serial);
    lw_lan = 0;
    lw_close_socket();
}
