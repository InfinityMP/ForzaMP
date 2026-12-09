/* ForzaMP hook, GPL-3.0-or-later (see LICENSE).

   Host test for src/forzamp/livery_world.c (CR-S59), built for Windows by tests/livery_world_test.py:
   the six livery calls the server keeps are noted and never answered here (no world ids, no
   local Create, Retrieve or RemoveReference answers), other calls are not livery calls; the
   world's own LAN socket for carstate closes once under racing cleanup and never reopens in a
   suspended session; and the remote-paint receiver boundary stays installed with its stock-only policy lifted (CR-S59). No
   network. */
#include <windows.h>
#include <stdio.h>
#include <string.h>

/* the hook's support functions, as the test needs them */
void memory_copy(void *d, const void *s, size_t n) { memcpy(d, s, n); }
int memory_equal(const void *a, const void *b, size_t n) { return memcmp(a, b, n) == 0; }
int memory_read(const void *address, void *out, size_t size) {
    SIZE_T read = 0;
    return address && ReadProcessMemory(GetCurrentProcess(), address, out, size, &read) && read == size;
}
int memory_read_pointer(const void *address, void **value) { return memory_read(address, value, sizeof(*value)) && *value; }
static char test_log[4096];
void log_append(const char *message) {
    size_t n = strlen(test_log), m = strlen(message);
    if (n + m < sizeof(test_log)) memcpy(test_log + n, message, m + 1);
}
int azimuth_proxy_proof_mode(void) {return 0;}
static int test_launcher_protocol = 1, test_capture_ok, test_capture_calls;
static int test_network_allowed = 1;
int fi_launch_network_allowed(void) { return test_network_allowed; }
int fi_launch_protocol(void) { return test_launcher_protocol; }
void fi_launch_capture(unsigned what, int ok) {
    if (what == 5) { test_capture_ok = ok; test_capture_calls++; }
}
void azimuth_carstate_received(const unsigned char *data, int size) {
    (void)data;
    (void)size;
}

#define FH2_TWEAKS_TEST 1
static int test_alloc_fail, test_protect_fail_at, test_protect_calls;
static LPVOID test_virtual_alloc(LPVOID at, SIZE_T size, DWORD allocation, DWORD protection) {
    return test_alloc_fail ? 0 : VirtualAlloc(at, size, allocation, protection);
}
static BOOL test_virtual_protect(LPVOID at, SIZE_T size, DWORD protection, PDWORD old) {
    if (++test_protect_calls == test_protect_fail_at) return 0;
    return VirtualProtect(at, size, protection, old);
}
#define VirtualAlloc test_virtual_alloc
#define VirtualProtect test_virtual_protect
#include "adapters/forzamp/livery_world.c"
#include "../src/games/fh2/livery_receiver.c"
#undef VirtualAlloc
#undef VirtualProtect
/* W8: the selected game's ops, as FH2's reach the LAN worker */
static const FiGameOps test_game_ops = {.id = "test", .relay_carstate = azimuth_carstate_received};
const FiGameOps *fi_game_ops(void) {
    return &test_game_ops;
}

static int failures;
#define CHECK(cond, what)                                                                                          \
    do {                                                                                                           \
        if (!(cond)) {                                                                                             \
            ++failures;                                                                                            \
            printf("FAIL %s\n", what);                                                                             \
        }                                                                                                          \
    } while (0)

static void put32(unsigned char *p, unsigned v) {
    p[0] = (unsigned char)(v >> 24); p[1] = (unsigned char)(v >> 16); p[2] = (unsigned char)(v >> 8); p[3] = (unsigned char)v;
}
static void put64(unsigned char *p, unsigned long long v) {
    put32(p, (unsigned)(v >> 32));
    put32(p + 4, (unsigned)v);
}

static int route(const wchar_t *cls, const wchar_t *method, const unsigned char *body, size_t size) {
    wchar_t headers[256];
    swprintf(headers, 256, L"X-ClassName: Forza.WebServices.%ls, Forza.WebServices\r\nX-Method: %ls\r\nContent-Type: bin/xtsw\r\n",
             cls, method);
    return fi_livery_route(headers, body, size);
}

/* CR-S59: every livery call goes to the server; the hook keeps nothing and answers nothing. */
static void route_checks(void) {
    static unsigned char body[2048];
    /* UpdateLivery {name, carId, numberOfLayers, isLocked, creatorXuid, data} */
    put32(body, 8); memcpy(body + 4, "Livery 1", 8);
    put32(body + 12, 2253); body[16] = 0; body[17] = 37; body[18] = 0;
    put64(body + 19, 2535000000000001ull); put32(body + 27, 300);
    for (unsigned i = 0; i < 300; ++i) body[31 + i] = (unsigned char)(i * 7 + 3);
    test_log[0] = 0;
    CHECK(route(L"OnlineProfile", L"UpdateLivery", body, 331) == 1, "UpdateLivery is a livery call, passed on");
    CHECK(strstr(test_log, "LIVERY: OnlineProfile.UpdateLivery passed to the server, bytes 331.") != 0,
          "UpdateLivery is logged as passed to the server, with its size only");
    /* CreateVersionedLivery {name, carId, LiveryThumbnail} right after: the server's (no 01... id here) */
    put32(body, 8); memcpy(body + 4, "Livery 1", 8); put32(body + 12, 2253); put32(body + 16, 0);
    test_log[0] = 0;
    CHECK(route(L"ContentVersioning", L"CreateVersionedLivery", body, 20) == 1, "CreateVersionedLivery passed on");
    CHECK(strstr(test_log, "CreateVersionedLivery passed to the server") && !strstr(test_log, "answered"),
          "CreateVersionedLivery is never answered here");
    /* Retrieve and RemoveReference by any id, a relay-era 01... id and -1 included */
    static const unsigned long long ids[] = {0x4fbd849dde584614ull, 0x3567a0c2d4e10005ull, ~0ull, 1};
    for (size_t i = 0; i < sizeof(ids) / sizeof(ids[0]); ++i) {
        put64(body, ids[i]); body[8] = 0;
        CHECK(route(L"ContentVersioning", L"RetrieveVersionedLiveryById", body, 9) == 1, "Retrieve passed on, any id");
        CHECK(route(L"ContentVersioning", L"RemoveReferenceToVersionedLivery", body, 8) == 1, "RemoveReference passed on, any id");
    }
    put64(body, 0x3567a0c2d4e10005ull);
    test_log[0] = 0;
    route(L"ContentVersioning", L"RetrieveVersionedLiveryById", body, 9);
    CHECK(strstr(test_log, "RetrieveVersionedLiveryById passed to the server id 3848221165266993157, bytes 9.") != 0,
          "Retrieve logs the id it asks the server for");
    /* the two Storefront lists: passed on, not logged (the game asks in a loop) */
    put32(body, 2253); put32(body + 4, 10);
    test_log[0] = 0;
    CHECK(route(L"Storefront", L"GetLiveriesForDrivatar", body, 8) == 1, "GetLiveriesForDrivatar passed on");
    CHECK(route(L"Storefront", L"GetFeaturedLiveriesForRandomCars", body, 4) == 1, "GetFeaturedLiveriesForRandomCars passed on");
    CHECK(test_log[0] == 0, "the Storefront lists are not logged");
    /* not livery calls */
    CHECK(route(L"ContentVersioning", L"CreateVersionedTuneFromStructs", body, 8) == 0, "a tune is not a livery call");
    CHECK(route(L"Storefront", L"SearchLiveryFiles", body, 8) == 0, "the rest of Storefront is not a livery call");
    CHECK(route(L"OnlineProfile", L"UpdateAll", body, 8) == 0, "a profile sync is not a livery call");
    CHECK(route(L"ContentVersioning", L"RetrieveVersionedLiveryByIdX", body, 8) == 0, "only the exact method names");
    CHECK(fi_livery_route(L"X-Method: UpdateLivery\r\n", body, 8) == 0, "no class, no livery call");
    CHECK(fi_livery_route(0, body, 8) == 0, "no headers, no livery call");
    put64(body, 1);
    CHECK(route(L"ContentVersioning", L"RetrieveVersionedLiveryById", body, 0) == 1 &&
          route(L"ContentVersioning", L"RetrieveVersionedLiveryById", 0, 0) == 1, "a short or missing body is still passed on");
}

static HANDLE test_leave_start;
static volatile LONG test_socket_closes;
static int WINAPI test_close_socket(UINT_PTR socket) {
    (void)socket;
    InterlockedIncrement(&test_socket_closes);
    Sleep(20); /* both cleanup callers reach ownership transfer before the close returns */
    return 0;
}
static DWORD WINAPI test_leave_world(void *unused) {
    (void)unused;
    WaitForSingleObject(test_leave_start, 2000);
    azimuth_world_lan_left();
    return 0;
}

static void terminal_socket_ownership_checks(void) {
    LwCloseFn previous = lw_ws.closesocket;
    lw_ws.closesocket = test_close_socket;
    lw_socket = 123;
    lw_lan = 1;
    test_leave_start = CreateEventW(NULL, TRUE, FALSE, NULL);
    HANDLE first = CreateThread(NULL, 0, test_leave_world, NULL, 0, NULL);
    HANDLE second = CreateThread(NULL, 0, test_leave_world, NULL, 0, NULL);
    SetEvent(test_leave_start);
    CHECK(first && second && WaitForSingleObject(first, 2000) == WAIT_OBJECT_0 &&
          WaitForSingleObject(second, 2000) == WAIT_OBJECT_0, "terminal and ordinary leave finish");
    CHECK(test_socket_closes == 1 && lw_socket == LW_INVALID && !lw_lan, "concurrent cleanup closes owned socket exactly once");
    if (first) CloseHandle(first);
    if (second) CloseHandle(second);
    CloseHandle(test_leave_start);
    lw_ws.closesocket = previous;
}

typedef struct { void *vtable; unsigned releases; } TestNotify;
static unsigned test_queued, test_cleanup_calls;
static unsigned long long test_queue_id;
static uintptr_t test_queue_opaque;
static void *test_queue_manager;
static void test_queue_original(void *manager, unsigned long long id, void **notify, uintptr_t opaque) {
    test_queue_manager = manager; test_queue_id = id; test_queue_opaque = opaque; test_cleanup_calls++;
    if (id != ~0ull) test_queued++; /* represents cache lookup/parser; must stay zero online */
    if (notify && *notify) ((TestNotify *)*notify)->releases++;
}

static void receiver_stock_only_checks(void) {
    test_launcher_protocol = 1;
    unsigned char *image = VirtualAlloc(0, FI_FH2_IMAGE_SIZE, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE);
    CHECK(image != 0, "synthetic receiver image allocated");
    if (!image) return;
    IMAGE_DOS_HEADER *dos = (IMAGE_DOS_HEADER *)image;
    dos->e_magic = IMAGE_DOS_SIGNATURE; dos->e_lfanew = 0x80;
    IMAGE_NT_HEADERS64 *nt = (IMAGE_NT_HEADERS64 *)(image + dos->e_lfanew);
    nt->Signature = IMAGE_NT_SIGNATURE; nt->FileHeader.Machine = IMAGE_FILE_MACHINE_AMD64;
    nt->FileHeader.TimeDateStamp = FI_FH2_TIMESTAMP;
    nt->OptionalHeader.Magic = IMAGE_NT_OPTIONAL_HDR64_MAGIC;
    nt->OptionalHeader.SizeOfImage = FI_FH2_IMAGE_SIZE;
    memcpy(image + LW_QUEUE_REMOTE_RVA, lw_queue_bytes, sizeof(lw_queue_bytes));
    memcpy(image + LW_NOTIFY_FAILURE_RVA, lw_failure_bytes, sizeof(lw_failure_bytes));
    memcpy(image + LW_NOTIFY_RELEASE_RVA, lw_release_bytes, sizeof(lw_release_bytes));
    uintptr_t *vtable = (uintptr_t *)(image + LW_NOTIFY_VTABLE_RVA);
    vtable[8] = (uintptr_t)(image + LW_NOTIFY_FAILURE_RVA);
    vtable[3] = (uintptr_t)(image + LW_NOTIFY_RELEASE_RVA);
    CHECK(!fi_livery_remote_ready() && !fi_livery_remote_policy(0), "receiver is unavailable until verified boundary installed");
    for (unsigned i = 0; i < sizeof(lw_queue_bytes); ++i) {
        image[LW_QUEUE_REMOTE_RVA + i] ^= 1;
        fi_livery_apply(image);
        CHECK(!fi_livery_remote_ready() && !test_capture_ok, "any changed queue instruction fails readiness");
        image[LW_QUEUE_REMOTE_RVA + i] ^= 1;
    }
    for (unsigned i = 0; i < sizeof(lw_release_bytes); ++i) {
        image[LW_NOTIFY_RELEASE_RVA + i] ^= 1;
        CHECK(!lw_receiver_install(image), "changed reference release instruction is refused");
        image[LW_NOTIFY_RELEASE_RVA + i] ^= 1;
    }
    image[LW_NOTIFY_FAILURE_RVA] ^= 1;
    CHECK(!lw_receiver_install(image), "changed failure callback is refused");
    image[LW_NOTIFY_FAILURE_RVA] ^= 1;
    vtable[8]++;
    CHECK(!lw_receiver_install(image), "unexpected failure slot is refused");
    vtable[8]--;
    vtable[3]++;
    CHECK(!lw_receiver_install(image), "unexpected release slot is refused");
    vtable[3]--;
    nt->FileHeader.TimeDateStamp++;
    CHECK(!lw_receiver_install(image), "unsupported executable timestamp is refused");
    nt->FileHeader.TimeDateStamp--;
    nt->OptionalHeader.SizeOfImage--;
    CHECK(!lw_receiver_install(image), "unsupported image size is refused");
    nt->OptionalHeader.SizeOfImage++;
    test_alloc_fail = 1;
    CHECK(!lw_receiver_install(image), "trampoline allocation failure leaves receiver unavailable");
    test_alloc_fail = 0;
    for (int at = 1; at <= 2; ++at) {
        test_protect_calls = 0; test_protect_fail_at = at;
        CHECK(!lw_receiver_install(image) && !fi_livery_remote_ready(), "failed memory protection cannot report installation success");
        CHECK(memcmp(image + LW_QUEUE_REMOTE_RVA, lw_queue_bytes, sizeof(lw_queue_bytes)) == 0,
              "failed installation leaves original queue bytes untouched");
    }
    test_protect_fail_at = 0; test_protect_calls = 0;
    DWORD previous;
    VirtualProtect(image + LW_NOTIFY_FAILURE_RVA, 3, PAGE_EXECUTE_READ, &previous);
    fi_livery_apply(image);
    CHECK(fi_livery_remote_ready() && test_capture_ok && fi_livery_remote_policy(0), "verified stock-only boundary reports readiness");
    CHECK(!fi_livery_remote_policy(1) && !fi_livery_remote_policy(~0u), "unsupported policy cannot enable remote paints");
    CHECK(image[LW_QUEUE_REMOTE_RVA] == 0xff && image[LW_QUEUE_REMOTE_RVA + 1] == 0x25,
          "queue entry receives checked absolute jump");
    unsigned char *trampoline = (unsigned char *)(uintptr_t)lw_queue_original;
    CHECK(memcmp(trampoline, lw_queue_bytes, sizeof(lw_queue_bytes)) == 0 && trampoline[16] == 0xff && trampoline[17] == 0x25,
          "trampoline preserves all complete position-independent instructions");
    lw_queue_original = test_queue_original;
    TestNotify listener = {vtable, 0}; void *owned = &listener;
    /* CR-S59: the owner lifted the stock-only policy; another player's livery loads as the game loads it */
    for (unsigned i = 0; i < 1000; ++i) lw_queue_remote((void *)42, 0x4000000000000011ull + i, &owned, 123);
    CHECK(listener.releases == 1000 && test_cleanup_calls == 1000 && test_queued == 1000 &&
          test_queue_id == 0x4000000000000011ull + 999 && test_queue_opaque == 123 && test_queue_manager == (void *)42,
          "launcher-session remote load keeps its id, ownership and original ABI (stock-only lifted)");
    lw_queue_remote((void *)42, 17, &owned, 456);
    CHECK(test_queued == 1001 && test_queue_id == 17 && test_queue_opaque == 456, "a server livery id loads as the game asked");
    test_launcher_protocol = 0;
    lw_queue_remote((void *)42, 18, &owned, 789);
    CHECK(test_queued == 1002 && test_queue_id == 18 && test_queue_opaque == 789,
          "non-launcher legacy call retains original id and ownership ABI");
    test_launcher_protocol = 1;
    uintptr_t unknown_vtable[9] = {0}; unknown_vtable[3] = (uintptr_t)(image + LW_NOTIFY_RELEASE_RVA);
    listener.vtable = unknown_vtable;
    lw_queue_remote((void *)42, 19, &owned, 0);
    CHECK(test_queue_id == 19 && fi_livery_remote_ready() && test_capture_ok,
          "an unexpected notify is the game's own business now: passed on, readiness kept");
    CHECK(test_capture_calls >= 17, "installation changes report receiver readiness"); /* 16 refused + 1 installed */
    lw_queue_original = 0; lw_receiver_image = 0; lw_game = 0;
    InterlockedExchange(&lw_receiver_ready, 0); InterlockedExchange(&lw_receiver_faulted, 0);
    VirtualFree(trampoline, 0, MEM_RELEASE);
    VirtualProtect(image + LW_QUEUE_REMOTE_RVA, sizeof(lw_queue_bytes), PAGE_READWRITE, &previous);
    memcpy(image + LW_QUEUE_REMOTE_RVA, lw_queue_bytes, sizeof(lw_queue_bytes));
    test_protect_calls = 0; test_protect_fail_at = 3;
    fi_livery_apply(image);
    CHECK(!fi_livery_remote_ready() && !test_capture_ok && lw_receiver_faulted && lw_queue_original,
          "failed protection restoration leaves conservative jump but refuses world readiness");
    VirtualFree((void *)(uintptr_t)lw_queue_original, 0, MEM_RELEASE);
    lw_queue_original = 0; lw_receiver_image = 0; lw_game = 0;
    InterlockedExchange(&lw_receiver_ready, 0); InterlockedExchange(&lw_receiver_faulted, 0);
    VirtualFree(image, 0, MEM_RELEASE);
    test_protect_fail_at = 0;
}

static void reply_checks(void) {
    static const unsigned char id[8] = {0x29, 0x49, 0x30, 0xa8, 0xf9, 0x22, 0x5d, 0xc2};
    static unsigned char served[40] = {0};
    static const unsigned char missing[16] = {0, 0, 0, 1, 0, 0, 0, 1};
    test_log[0] = 0;
    fi_livery_reply(L"X-ClassName: Forza.WebServices.ContentVersioning, Forza.WebServices\r\nX-Method: RetrieveVersionedLiveryById\r\n",
                    id, sizeof(id), 200, served, sizeof(served));
    CHECK(strstr(test_log, "LIVERY: ContentVersioning.RetrieveVersionedLiveryById id 2974962531147341250 answered HTTP 200, xtsw 0/0, bytes 40.") != 0,
          "a served livery's reply is logged with its id, status and size");
    test_log[0] = 0;
    fi_livery_reply(L"X-ClassName: Forza.WebServices.ContentVersioning\r\nX-Method: RetrieveVersionedLiveryById\r\n", id, sizeof(id), 200,
                    missing, sizeof(missing));
    CHECK(strstr(test_log, "answered HTTP 200, xtsw 1/1, bytes 16.") != 0, "no such livery shows the Xls error words");
    test_log[0] = 0;
    fi_livery_reply(L"X-ClassName: Forza.WebServices.Storefront\r\nX-Method: GetLiveriesForDrivatar\r\n", 0, 0, 200, served, 12);
    fi_livery_reply(L"X-ClassName: Forza.WebServices.User\r\nX-Method: Logon\r\n", 0, 0, 200, served, 12);
    CHECK(test_log[0] == 0, "the Storefront lists and other calls are not logged");
}

int main(void) {
    route_checks();
    reply_checks();    receiver_stock_only_checks();

    /* a world elsewhere (public address): no own socket, the proxy's speaks to the relay */
    unsigned char public_world[28] = {23};
    public_world[8 + 10] = 0xff; public_world[8 + 11] = 0xff;
    public_world[8 + 12] = 203; public_world[8 + 13] = 0; public_world[8 + 14] = 113; public_world[8 + 15] = 5;
    azimuth_world_lan_entered(public_world);
    CHECK(!lw_lan && lw_socket == LW_INVALID && !azimuth_world_lan_send("x", 1), "a public world opens no own socket");

    test_network_allowed = 0;
    terminal_socket_ownership_checks();
    azimuth_world_lan_left();
    unsigned char late_world[28] = {23};
    late_world[8 + 15] = 1; /* ::1 */
    azimuth_world_lan_entered(late_world);
    CHECK(!lw_lan && lw_socket == LW_INVALID, "suspended session cannot reopen the world's own socket");
    CHECK(!azimuth_world_lan_send("late", 4), "suspended session cannot send carstate to relay");

    if (!failures) printf("livery_world_test: ok\n");
    return failures ? 1 : 0;
}
