/* ForzaMP hook, GPL-3.0-or-later (see LICENSE).

   4.0 (FH3, the FH3 list W7): the QoS echo.

   FH3 measures a server's quality of service with UDP probes to <serverFqdn>:3075 (G3-qos.md): 100 bytes, FF FF, then '0'+i, which the
   server answers with a datagram whose byte 2 is the same ('0'+i); the game does not check bytes 0-1 or the length, so the datagram
   sent back unchanged is a valid answer. The ForzaMP server names 127.0.0.1 as that server (a measurement that never leaves the PC
   cannot fail), and this module is what answers there: a UDP echo on 127.0.0.1:3075, every datagram back to its sender as it came.

   One thread of its own, started for the games whose profile says so (game_profile.h qos_echo); the game is never waited for.
   Windows' ws2_32, loaded on the thread (freeroam.c does the same: the mod imports Kernel32 only, and Azimuth's own Winsock is not used).
   The receive wakes every 250 ms, so the thread leaves within that when asked to stop (fi_qos_echo_stop; the tests); at the end of the
   process it is simply gone with the process, a blocked receive holding nothing. A port already taken is logged and the game carries on
   without the echo. One line at start, then the count at each power of two, never one per datagram. */
#include "forzamp.h"
#include "../core/logging.h"
#include "../core/support.h"

#define QE_PORT FI_WIRE_QOS_ECHO_PORT
#define QE_BUFFER 2048
#define QE_RECEIVE_MS 250u
#define QE_FAILURES 50u /* in a row, then the thread gives up (and says so) */

typedef UINT_PTR QeSocket;
/* sockaddr_in */
typedef struct {
    unsigned short family, port; /* port in network order */
    unsigned char address[4];
    unsigned char zero[8];
} QeAddress;
typedef int(WINAPI *QeStartupFn)(WORD, void *);
typedef int(WINAPI *QeVoidFn)(void);
typedef QeSocket(WINAPI *QeSocketFn)(int, int, int);
typedef int(WINAPI *QeBindFn)(QeSocket, const void *, int);
typedef int(WINAPI *QeReceiveFn)(QeSocket, char *, int, int, void *, int *);
typedef int(WINAPI *QeSendFn)(QeSocket, const char *, int, int, const void *, int);
typedef int(WINAPI *QeCloseFn)(QeSocket);
typedef int(WINAPI *QeOptionFn)(QeSocket, int, int, const char *, int);

static volatile LONG qe_state;     /* 0 stopped, 1 running (or starting) */
static volatile LONG qe_stop;      /* the thread is asked to leave */
static volatile LONG qe_bound;     /* 1 once the port is ours (the thread's start line), 2 when it was not */
static volatile LONG qe_failed;    /* the thread ended on its own */
static volatile LONG64 qe_datagrams; /* echoed, this run of the thread */
static HANDLE qe_thread;

/* The count is logged at 1, 2, 4, 8, ... and never between. Pure, for tests. */
static inline int fi_qos_echo_log_due(unsigned long long count) {
    return count && !(count & (count - 1));
}

static void qe_line(const char *head, unsigned long long a, const char *middle, unsigned long long b, const char *tail) {
    char text[200];
    size_t n = 0;
    const char *parts[3] = {head, middle, tail};
    unsigned long long numbers[2] = {a, b};
    for (unsigned i = 0; i < 3; ++i) {
        for (const char *p = parts[i]; p && *p && n + 24 < sizeof(text); ++p) text[n++] = *p;
        if (i < 2 && (i == 0 ? a != (unsigned long long)-1 : b != (unsigned long long)-1)) {
            char digits[24];
            unsigned count = 0;
            unsigned long long value = numbers[i];
            do {
                digits[count++] = (char)('0' + value % 10);
                value /= 10;
            } while (value);
            while (count) text[n++] = digits[--count];
        }
    }
    text[n++] = '\r';
    text[n++] = '\n';
    text[n] = 0;
    log_append(text);
}
#define QE_NONE ((unsigned long long)-1)

static DWORD WINAPI qe_main(void *parameter) {
    unsigned short port = (unsigned short)(uintptr_t)parameter;
    HMODULE ws2 = LoadLibraryExW(L"ws2_32.dll", 0, LOAD_LIBRARY_SEARCH_SYSTEM32);
    QeStartupFn startup = ws2 ? (QeStartupFn)(uintptr_t)GetProcAddress(ws2, "WSAStartup") : 0;
    QeVoidFn cleanup = ws2 ? (QeVoidFn)(uintptr_t)GetProcAddress(ws2, "WSACleanup") : 0;
    QeVoidFn last_error = ws2 ? (QeVoidFn)(uintptr_t)GetProcAddress(ws2, "WSAGetLastError") : 0;
    QeSocketFn open = ws2 ? (QeSocketFn)(uintptr_t)GetProcAddress(ws2, "socket") : 0;
    QeBindFn bind_to = ws2 ? (QeBindFn)(uintptr_t)GetProcAddress(ws2, "bind") : 0;
    QeReceiveFn receive = ws2 ? (QeReceiveFn)(uintptr_t)GetProcAddress(ws2, "recvfrom") : 0;
    QeSendFn send_to = ws2 ? (QeSendFn)(uintptr_t)GetProcAddress(ws2, "sendto") : 0;
    QeCloseFn close_socket = ws2 ? (QeCloseFn)(uintptr_t)GetProcAddress(ws2, "closesocket") : 0;
    QeOptionFn set_option = ws2 ? (QeOptionFn)(uintptr_t)GetProcAddress(ws2, "setsockopt") : 0;
    unsigned char data[512];
    if (!startup || !cleanup || !last_error || !open || !bind_to || !receive || !send_to || !close_socket || !set_option ||
        startup(0x0202, data) != 0) {
        qe_line("QOS: echo not started: ws2_32 is not usable.", QE_NONE, "", QE_NONE, "");
        InterlockedExchange(&qe_bound, 2);
        InterlockedExchange(&qe_failed, 1);
        return 0;
    }
    QeSocket socket = open(2 /* AF_INET */, 2 /* SOCK_DGRAM */, 17 /* IPPROTO_UDP */);
    QeAddress local = {2, (unsigned short)(((port & 0xffu) << 8) | (port >> 8)), {127, 0, 0, 1}, {0}};
    if (socket == (QeSocket)~(QeSocket)0 || bind_to(socket, &local, sizeof(local)) != 0) {
        int error = last_error();
        qe_line("QOS: echo not started: 127.0.0.1:", port, " is not free (Winsock error ", (unsigned long long)error,
                "); the game's QoS probes get no answer.");
        if (socket != (QeSocket)~(QeSocket)0) close_socket(socket);
        cleanup();
        InterlockedExchange(&qe_bound, 2);
        InterlockedExchange(&qe_failed, 1);
        return 0;
    }
    DWORD timeout = QE_RECEIVE_MS;
    set_option(socket, 0xffff /* SOL_SOCKET */, 0x1006 /* SO_RCVTIMEO */, (const char *)&timeout, sizeof(timeout));
    qe_line("QOS: echo on 127.0.0.1:", port, " (UDP) started; every datagram goes back to its sender unchanged.", QE_NONE, "");
    InterlockedExchange(&qe_bound, 1);
    unsigned failures = 0;
    static char buffer[QE_BUFFER];
    while (!qe_stop) {
        QeAddress from;
        int from_size = sizeof(from);
        int size = receive(socket, buffer, sizeof(buffer), 0, &from, &from_size);
        if (size >= 0) {
            failures = 0;
            if (send_to(socket, buffer, size, 0, &from, from_size) == size) {
                unsigned long long count = (unsigned long long)InterlockedIncrement64(&qe_datagrams);
                if (fi_qos_echo_log_due(count)) qe_line("QOS: echo: ", count, " datagram(s) answered (the last one ", (unsigned long long)size, " bytes).");
            }
            continue;
        }
        int error = last_error();
        /* a timeout is the idle tick; 10054 is the ICMP "port unreachable" of an earlier answer; 10040 a datagram past the buffer */
        if (error == 10060 || error == 10054 || error == 10040) {
            failures = 0;
            continue;
        }
        if (qe_stop) break;
        if (++failures >= QE_FAILURES) {
            qe_line("QOS: echo stopped: the receive keeps failing (Winsock error ", (unsigned long long)error, ").", QE_NONE, "");
            InterlockedExchange(&qe_failed, 1);
            break;
        }
        Sleep(20);
    }
    close_socket(socket);
    cleanup();
    qe_line("QOS: echo stopped after ", (unsigned long long)qe_datagrams, " datagram(s).", QE_NONE, "");
    return 0;
}

/* The echo on 127.0.0.1:`port`, on a thread of its own; returns at once. 1 when the thread was started, 0 when one already runs.
   Whether the port is free is the thread's to find out (it logs the outcome: a taken port is a line, not a failure). */
int fi_qos_echo_start_on(unsigned short port) {
    if (InterlockedCompareExchange(&qe_state, 1, 0)) return 0;
    qe_stop = 0;
    qe_bound = 0;
    qe_failed = 0;
    qe_datagrams = 0;
    qe_thread = CreateThread(0, 0, qe_main, (void *)(uintptr_t)port, 0, 0);
    if (!qe_thread) {
        qe_line("QOS: echo not started: no thread.", QE_NONE, "", QE_NONE, "");
        InterlockedExchange(&qe_state, 0);
        return 0;
    }
    return 1;
}

/* The game's echo: the port FH3's probes use. */
void fi_qos_echo_start(void) {
    if (fi_game_profile()->qos_echo) fi_qos_echo_start_on((unsigned short)QE_PORT);
}

/* Asks the thread to leave and waits for it (it wakes within QE_RECEIVE_MS). The port is free again afterwards. */
void fi_qos_echo_stop(void) {
    if (qe_state != 1) return;
    InterlockedExchange(&qe_stop, 1);
    if (qe_thread) {
        WaitForSingleObject(qe_thread, 3000);
        CloseHandle(qe_thread);
        qe_thread = 0;
    }
    InterlockedExchange(&qe_state, 0);
}

/* Datagrams answered since the thread started. */
unsigned long long fi_qos_echo_count(void) {
    return (unsigned long long)qe_datagrams;
}
