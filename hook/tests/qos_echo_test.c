/* The QoS echo (the FH3 list W7): src/forzamp/qos_echo.c on real UDP over 127.0.0.1. A 100-byte probe (FF FF, '0'+i, ...)
   comes back byte for byte from the same address, the log has one start line and counts at powers of two only, a taken port is a line
   and not a failure, and stop leaves the port free. Built with -DFI_V4=1 (the profile field is 4.0's). The port is not 3075 (a PC may
   use it); the game's own start is only checked to follow the profile row. */
#include <winsock2.h>
#include <ws2tcpip.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include "../src/forzamp/forzamp.h"
#include "../src/core/logging.h"
#include "../src/core/support.h"

static int failures;
#define CHECK(condition)                                        \
    do {                                                        \
        if (!(condition)) {                                     \
            printf("FAILED line %d: %s\n", __LINE__, #condition); \
            ++failures;                                         \
        }                                                       \
    } while (0)

static char logged[1 << 16];
void log_append(const char *message) {
    size_t used = strlen(logged), length = strlen(message);
    if (used + length < sizeof(logged)) memcpy(logged + used, message, length + 1);
}
void log_append_value(const char *label, int value) { (void)label; (void)value; }
int memory_read(const void *address, void *output, size_t size) { memcpy(output, address, size); return 1; }
void memory_copy(void *destination, const void *source, size_t size) { memcpy(destination, source, size); }
int memory_equal(const void *left, const void *right, size_t size) { return !memcmp(left, right, size); }
void fi_launch_event(unsigned kind, const char *detail) { (void)kind; (void)detail; }

#include "../src/forzamp/qos_echo.c"

#define PORT 39075
static int count_of(const char *needle) {
    int n = 0;
    for (const char *p = logged; (p = strstr(p, needle)); p += strlen(needle)) ++n;
    return n;
}
static SOCKET client_socket(void) {
    SOCKET s = socket(AF_INET, SOCK_DGRAM, IPPROTO_UDP);
    DWORD timeout = 2000;
    setsockopt(s, SOL_SOCKET, SO_RCVTIMEO, (const char *)&timeout, sizeof(timeout));
    return s;
}
static struct sockaddr_in server_address(unsigned short port) {
    struct sockaddr_in a;
    memset(&a, 0, sizeof(a));
    a.sin_family = AF_INET;
    a.sin_port = htons(port);
    a.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
    return a;
}
static int wait_bound(void) {
    for (int i = 0; i < 100 && !qe_bound; ++i) Sleep(20);
    return qe_bound;
}

int main(void) {
    WSADATA wsa;
    WSAStartup(MAKEWORD(2, 2), &wsa);
    CHECK(QE_PORT == 3075);
    CHECK(fi_qos_echo_log_due(1) && fi_qos_echo_log_due(2) && fi_qos_echo_log_due(4) && fi_qos_echo_log_due(1024));
    CHECK(!fi_qos_echo_log_due(0) && !fi_qos_echo_log_due(3) && !fi_qos_echo_log_due(5) && !fi_qos_echo_log_due(100));

    /* the game's start follows its profile row: FH2 starts nothing */
    fi_game_selected = 0;
    fi_qos_echo_start();
    CHECK(qe_state == 0 && !qe_thread);

    /* a free port: one start line, the echo, byte for byte, from the server's own address */
    CHECK(fi_qos_echo_start_on(PORT) == 1);
    CHECK(fi_qos_echo_start_on(PORT) == 0); /* one thread */
    CHECK(wait_bound() == 1);
    CHECK(count_of("QOS: echo on 127.0.0.1:39075 (UDP) started") == 1);
    SOCKET c = client_socket();
    struct sockaddr_in to = server_address(PORT);
    int ok = 0;
    for (int i = 0; i < 20; ++i) {
        unsigned char probe[100], back[2048];
        probe[0] = probe[1] = 0xff;
        probe[2] = (unsigned char)('0' + (i % 10));
        for (int j = 3; j < 100; ++j) probe[j] = (unsigned char)(j * 7 + i);
        CHECK(sendto(c, (const char *)probe, 100, 0, (struct sockaddr *)&to, sizeof(to)) == 100);
        struct sockaddr_in from;
        int from_size = sizeof(from);
        int n = recvfrom(c, (char *)back, sizeof(back), 0, (struct sockaddr *)&from, &from_size);
        if (n == 100 && !memcmp(back, probe, 100) && back[2] == probe[2] && from.sin_port == to.sin_port &&
            from.sin_addr.s_addr == to.sin_addr.s_addr) ++ok;
    }
    CHECK(ok == 20);
    /* other sizes come back as they are, too (empty included) */
    {
        char big[1500], back[2048];
        memset(big, 0x5a, sizeof(big));
        int sizes[3] = {1, 1500, 0};
        for (int k = 0; k < 3; ++k) {
            sendto(c, big, sizes[k], 0, (struct sockaddr *)&to, sizeof(to));
            CHECK(recvfrom(c, back, sizeof(back), 0, 0, 0) == sizes[k]);
        }
    }
    /* the echo thread counts a datagram after its sendto returns, so the last echo can reach this thread before the thread
       has counted it (seen under load, W12): wait for it to settle (bounded), then the count is exactly 23 */
    for (int i = 0; i < 100 && fi_qos_echo_count() < 23; ++i) Sleep(10);
    CHECK(fi_qos_echo_count() == 23);
    /* a count now and then, never one line per datagram: 1, 2, 4, 8, 16 */
    CHECK(count_of("datagram(s) answered") == 5);
    CHECK(strstr(logged, "QOS: echo: 16 datagram(s) answered (the last one 100 bytes)"));
    closesocket(c);

    /* the port is taken: a line, no thread left running, nothing else */
    fi_qos_echo_stop();
    CHECK(qe_state == 0);
    CHECK(count_of("QOS: echo stopped after 23 datagram(s)") == 1);
    SOCKET holder = socket(AF_INET, SOCK_DGRAM, IPPROTO_UDP);
    struct sockaddr_in mine = server_address(PORT);
    CHECK(bind(holder, (struct sockaddr *)&mine, sizeof(mine)) == 0); /* stop freed the port */
    logged[0] = 0;
    CHECK(fi_qos_echo_start_on(PORT) == 1);
    CHECK(wait_bound() == 2);
    CHECK(count_of("QOS: echo not started: 127.0.0.1:39075 is not free") == 1 && count_of("started;") == 0);
    CHECK(count_of("\n") == 1);
    fi_qos_echo_stop();
    CHECK(qe_state == 0);
    closesocket(holder);

    /* restart on the freed port, and a stop right after the start returns promptly */
    CHECK(fi_qos_echo_start_on(PORT) == 1 && wait_bound() == 1);
    DWORD t0 = GetTickCount();
    fi_qos_echo_stop();
    CHECK(GetTickCount() - t0 < 1500);
    fi_qos_echo_stop(); /* twice is nothing */

    /* the game's own start: FH3's row asks for 3075 (free or taken, the thread says which and ends cleanly) */
    fi_game_selected = fi_game_profile_lookup(FI_FH3_TIMESTAMP, FI_FH3_IMAGE_SIZE);
    logged[0] = 0;
    fi_qos_echo_start();
    CHECK(qe_state == 1);
    for (int i = 0; i < 100 && !qe_bound; ++i) Sleep(20);
    CHECK(qe_bound != 0 && (strstr(logged, "127.0.0.1:3075 (UDP) started") || strstr(logged, "127.0.0.1:3075 is not free")));
    fi_qos_echo_stop();
    CHECK(qe_state == 0);
    fi_game_selected = 0;

    WSACleanup();
    if (failures) {
        printf("qos_echo_test: %d failure(s)\n", failures);
        return 1;
    }
    printf("qos_echo_test: ok\n");
    return 0;
}
