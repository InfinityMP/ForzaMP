/* Host test for src/forzamp/freeroam/ (a unity build of its modules), built for Windows by tests/freeroam_test.py and
   run there or under wine. Azimuth's WinRT objects are stood in for by small fakes; the
   Winsock redirection is run on this program's own imports. */
#include <winsock2.h>
#include <ws2tcpip.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "../src/forzamp/freeroam/freeroam_line.c"
#include "../src/forzamp/freeroam/freeroam_com.c"
#include "adapters/forzamp/freeroam/freeroam_sockets.c"
#include "../src/forzamp/freeroam/freeroam_world.c"
#include "../src/forzamp/freeroam/freeroam_qos.c"
#include "../src/forzamp/freeroam/freeroam_observe.c"
#include "../src/forzamp/freeroam/freeroam_ready.c"
#include "../src/forzamp/freeroam/freeroam.c"

static int test_carmeet_applied;
void fi_carmeet_apply(unsigned char *game_image) {
    (void)game_image;
    ++test_carmeet_applied;
}
void fi_follow_apply(unsigned char *game_image) {
    (void)game_image;
}
static int test_follow_left;
void fi_follow_left(void) {
    ++test_follow_left;
}
/* T34: CreateAssociationAsync tells ticket_guard.c a found target was joined */
static int test_associated;
void fi_ticket_guard_associated(void) {
    ++test_associated;
}
/* T38b: the association's DestroyAsync logs the race connectivity */
static int test_race_teardowns;
void fi_race_conn_teardown(void) {
    ++test_race_teardowns;
}
/* W8: the selected game's ops, as FH2's reach the modules this test stands in for */
static const FiGameOps test_game_ops = {.id = "test", .world_leaving = fi_race_conn_teardown, .world_left = fi_follow_left,
                                        .main_update_ticking = fi_game_ready_ticking};
const FiGameOps *fi_game_ops(void) {
    return &test_game_ops;
}
/* What the module logged, for the observation tests (cleared by log_clear). */
static char test_log[1 << 17], test_all_log[1 << 18];
static size_t test_log_size, test_all_size;
void log_append(const char *message) {
    fputs(message, stderr);
    size_t n = strlen(message);
    if (test_log_size + n < sizeof(test_log)) {
        memcpy(test_log + test_log_size, message, n);
        test_log_size += n;
        test_log[test_log_size] = 0;
    }
    if (test_all_size + n < sizeof(test_all_log)) {
        memcpy(test_all_log + test_all_size, message, n);
        test_all_size += n;
        test_all_log[test_all_size] = 0;
    }
}
static int test_protocol, test_proxy_mode;
static unsigned test_event_kind;
static char test_event_detail[32];
static int test_network_allowed = 1;
int fi_launch_network_allowed(void) { return test_network_allowed; }
/* the launch protocol (launch.c): these tests run outside a launcher session */
int fi_launch_protocol(void) {
    return test_protocol;
}
/* W-10: whether a lobby is pending for the game (launch.c); Party(15946429).6 forwards only then */
static int test_lobby_pending;
int fi_launch_lobby_pending(void) { return test_lobby_pending; }
/* W1b: the proxy's route to the seat's world is up (proxy.c); Party(15946429).6 completes here then */
static int test_world_ready;
int azimuth_proxy_world_ready(void) { return test_world_ready; }
/* T-L4: the launcher serves private lobbies (its Capture{12, 1}): SystemUI slot 9 completes here (launch.c sends InviteFriends) */
static int test_invite_friends, test_invite_asks;
int fi_launch_invite_friends(void) {
    ++test_invite_asks;
    return test_invite_friends;
}
void fi_launch_event(unsigned kind, const char *detail) {
    test_event_kind = kind;
    snprintf(test_event_detail, sizeof(test_event_detail), "%s", detail);
}
size_t text_length(const char *text) {
    return strlen(text);
}
void memory_copy(void *destination, const void *source, size_t size) {
    memmove(destination, source, size);
}
int memory_equal(const void *left, const void *right, size_t size) {
    return !memcmp(left, right, size);
}
int memory_read(const void *address, void *output, size_t size) {
    if (!address) return 0;
    memcpy(output, address, size);
    return 1;
}
int text_equal_ignore_case(const char *left, const char *right) {
    return !_stricmp(left, right);
}
int path_join(wchar_t output[PATH_CAPACITY], const wchar_t *directory, const wchar_t *name) {
    _snwprintf(output, PATH_CAPACITY, L"%ls\\%ls", directory, name);
    return 1;
}
/* ForzaMP.cfg [hook] as the start reads it (cfg.c has its own test) */
static FiConfig test_config = {.net_mode = FI_NET_PROXY, .freeroam = 1};
const FiConfig *fi_cfg(void) {
    return &test_config;
}
int azimuth_net_proxy_enabled(void) {
    return 1;
}
void azimuth_world_set_directory(const wchar_t *directory) {
    (void)directory;
}
void azimuth_world_left(void) {
}
/* the world's own LAN socket for carstate (livery_world.c): not under test here */
void azimuth_world_lan_entered(const void *remote) {
    (void)remote;
}
void azimuth_world_lan_left(void) {
}
void azimuth_world_hash_car_db(const wchar_t *executable) {
    (void)executable;
}
/* azimuth_proxy.c has its own test (tests/proxy_test.c): here the game goes to the world. */
int azimuth_proxy_start(const void *world, void *local) {
    (void)world;
    if (test_proxy_mode == 1) {
        FrSockaddrIn6 *address = local;
        memset(address, 0, sizeof(*address));
        address->family = AF_INET6;
        address->port = htons(42000);
        address->address[15] = 1;
    }
    return test_proxy_mode;
}
void azimuth_proxy_stop(void) {
}

/* Azimuth's HSTRING layout, as fr_hstring reads it. */
typedef struct {
    unsigned magic, length;
    unsigned long long reserved;
    const wchar_t *text;
    wchar_t storage[128];
} FakeString;
HRESULT azimuth_net_make_hstring(const wchar_t *text, void **out) {
    FakeString *s = calloc(1, sizeof(*s));
    s->magic = FR_HSTRING_MAGIC;
    s->length = (unsigned)wcslen(text);
    wcsncpy(s->storage, text, 127);
    s->text = s->storage;
    *out = s;
    return S_OK;
}

static int failures;
#define CHECK(condition)                                                     \
    do {                                                                     \
        if (!(condition)) {                                                  \
            fprintf(stderr, "FAIL %s:%d: %s\n", __FILE__, __LINE__, #condition); \
            ++failures;                                                      \
        }                                                                    \
    } while (0)

/* ------------------------------------------------- fakes of Azimuth's objects */

typedef struct {
    void *const *lpVtbl;
    LONG references;
    int kind;
} Fake;
static LONG fake_alive;

static HRESULT STDMETHODCALLTYPE fake_query(Fake *self, REFIID iid, void **out) {
    (void)iid;
    InterlockedIncrement(&self->references);
    *out = self;
    return S_OK;
}
static ULONG STDMETHODCALLTYPE fake_add_ref(Fake *self) {
    return (ULONG)InterlockedIncrement(&self->references);
}
static ULONG STDMETHODCALLTYPE fake_release(Fake *self) {
    LONG left = InterlockedDecrement(&self->references);
    if (!left) {
        InterlockedDecrement(&fake_alive);
        free(self);
    }
    return (ULONG)left;
}
static HRESULT STDMETHODCALLTYPE fake_nothing(Fake *self) {
    (void)self;
    return E_NOTIMPL;
}
static Fake *fake_new(void *const *vtable, int kind);

/* An address object: Azimuth's answers an empty base64 (slot 10). */
static HRESULT STDMETHODCALLTYPE fake_address_base64(Fake *self, void **out) {
    (void)self;
    return azimuth_net_make_hstring(L"", out);
}
static void *const fake_address_vtable[16] = {
    (void *)fake_query, (void *)fake_add_ref, (void *)fake_release, (void *)fake_nothing,
    (void *)fake_nothing, (void *)fake_nothing, (void *)fake_nothing, (void *)fake_nothing,
    (void *)fake_nothing, (void *)fake_nothing, (void *)fake_address_base64, (void *)fake_nothing,
    (void *)fake_nothing, (void *)fake_nothing, (void *)fake_nothing, (void *)fake_nothing};

/* The address statics: slot 11 FromBase64String makes an address. */
static HRESULT STDMETHODCALLTYPE fake_from_base64(Fake *self, void *text, void **out) {
    (void)self, (void)text;
    *out = fake_new(fake_address_vtable, 1);
    return S_OK;
}
static void *const fake_address_statics_vtable[14] = {
    (void *)fake_query, (void *)fake_add_ref, (void *)fake_release, (void *)fake_nothing,
    (void *)fake_nothing, (void *)fake_nothing, (void *)fake_nothing, (void *)fake_nothing,
    (void *)fake_nothing, (void *)fake_nothing, (void *)fake_nothing, (void *)fake_from_base64,
    (void *)fake_nothing, (void *)fake_nothing};

/* The template statics: slot 6 GetTemplateByName; the template's slot 8 is never reached. */
static void *const fake_template_vtable[16] = {
    (void *)fake_query, (void *)fake_add_ref, (void *)fake_release, (void *)fake_nothing,
    (void *)fake_nothing, (void *)fake_nothing, (void *)fake_nothing, (void *)fake_nothing,
    (void *)fake_nothing, (void *)fake_nothing, (void *)fake_nothing, (void *)fake_nothing,
    (void *)fake_nothing, (void *)fake_nothing, (void *)fake_nothing, (void *)fake_nothing};
static HRESULT STDMETHODCALLTYPE fake_template_by_name(Fake *self, void *name, void **out) {
    (void)self, (void)name;
    *out = fake_new(fake_template_vtable, 2);
    return S_OK;
}
static void *const fake_template_statics_vtable[10] = {
    (void *)fake_query, (void *)fake_add_ref, (void *)fake_release, (void *)fake_nothing,
    (void *)fake_nothing, (void *)fake_nothing, (void *)fake_template_by_name, (void *)fake_nothing,
    (void *)fake_nothing, (void *)fake_nothing};

/* Statics with nothing of their own (QoS, Party): every slot refuses. */
static void *const fake_plain_vtable[30] = {
    (void *)fake_query, (void *)fake_add_ref, (void *)fake_release, (void *)fake_nothing,
    (void *)fake_nothing, (void *)fake_nothing, (void *)fake_nothing, (void *)fake_nothing,
    (void *)fake_nothing, (void *)fake_nothing, (void *)fake_nothing, (void *)fake_nothing,
    (void *)fake_nothing, (void *)fake_nothing, (void *)fake_nothing, (void *)fake_nothing,
    (void *)fake_nothing, (void *)fake_nothing, (void *)fake_nothing, (void *)fake_nothing,
    (void *)fake_nothing, (void *)fake_nothing, (void *)fake_nothing, (void *)fake_nothing,
    (void *)fake_nothing, (void *)fake_nothing, (void *)fake_nothing, (void *)fake_nothing,
    (void *)fake_nothing, (void *)fake_nothing};

/* The game's IIterable<SecureDeviceAddress> of two addresses (First 6; iterator 6/7/8). */
typedef struct {
    void *const *lpVtbl;
    LONG references;
    int kind, index;
} FakeIterator;
static HRESULT STDMETHODCALLTYPE fake_iter_current(FakeIterator *self, void **out) {
    (void)self;
    *out = fake_new(fake_address_vtable, 1);
    return S_OK;
}
static HRESULT STDMETHODCALLTYPE fake_iter_has(FakeIterator *self, BYTE *has) {
    *has = self->index < 2;
    return S_OK;
}
static HRESULT STDMETHODCALLTYPE fake_iter_next(FakeIterator *self, BYTE *has) {
    ++self->index;
    *has = self->index < 2;
    return S_OK;
}
static void *const fake_iterator_vtable[10] = {
    (void *)fake_query, (void *)fake_add_ref, (void *)fake_release, (void *)fake_nothing,
    (void *)fake_nothing, (void *)fake_nothing, (void *)fake_iter_current, (void *)fake_iter_has,
    (void *)fake_iter_next, (void *)fake_nothing};
static HRESULT STDMETHODCALLTYPE fake_iterable_first(Fake *self, void **out) {
    (void)self;
    FakeIterator *it = calloc(1, sizeof(*it));
    it->lpVtbl = fake_iterator_vtable;
    it->references = 1;
    InterlockedIncrement(&fake_alive);
    *out = it;
    return S_OK;
}
static void *const fake_iterable_vtable[7] = {
    (void *)fake_query, (void *)fake_add_ref, (void *)fake_release, (void *)fake_nothing,
    (void *)fake_nothing, (void *)fake_nothing, (void *)fake_iterable_first};

static Fake *fake_new(void *const *vtable, int kind) {
    Fake *f = calloc(1, sizeof(*f));
    f->lpVtbl = vtable;
    f->references = 1;
    f->kind = kind;
    InterlockedIncrement(&fake_alive);
    return f;
}

/* A completion handler: Invoke (slot 3) records the status. */
typedef struct {
    void *const *lpVtbl;
    LONG references;
    int invoked, status;
} Handler;
static HRESULT STDMETHODCALLTYPE handler_query(Handler *self, REFIID iid, void **out) {
    (void)iid;
    *out = self;
    return S_OK;
}
static ULONG STDMETHODCALLTYPE handler_add_ref(Handler *self) {
    return (ULONG)++self->references;
}
static ULONG STDMETHODCALLTYPE handler_release(Handler *self) {
    return (ULONG)--self->references;
}
static HRESULT STDMETHODCALLTYPE handler_invoke(Handler *self, void *operation, int status) {
    (void)operation;
    ++self->invoked;
    self->status = status;
    return S_OK;
}
static void *const handler_vtable[4] = {(void *)handler_query, (void *)handler_add_ref,
                                        (void *)handler_release, (void *)handler_invoke};

/* ------------------------------------------------------------------ helpers */

typedef HRESULT(STDMETHODCALLTYPE *Out1)(void *, void **);
typedef HRESULT(STDMETHODCALLTYPE *In1Out1)(void *, void *, void **);
#define SLOT(object, n) (((void *const *)*(void **)(object))[n])
#define RELEASE(object) ((ULONG(STDMETHODCALLTYPE *)(void *))SLOT(object, 2))(object)

/* Checks a completed operation and returns its result (a new reference), or null. */
static void *completed_result(void *operation) {
    Handler handler = {handler_vtable, 1, 0, 0};
    CHECK(((HRESULT(STDMETHODCALLTYPE *)(void *, void *))SLOT(operation, 6))(operation, &handler) == S_OK);
    CHECK(handler.invoked == 1 && handler.status == 1);
    void *info = 0;
    CHECK(((HRESULT(STDMETHODCALLTYPE *)(void *, REFIID, void **))SLOT(operation, 0))(
              operation, &fr_iid_async_info, &info) == S_OK);
    int status = 0;
    CHECK(((HRESULT(STDMETHODCALLTYPE *)(void *, int *))SLOT(info, 7))(info, &status) == S_OK && status == 1);
    RELEASE(info);
    void *result = 0;
    ((HRESULT(STDMETHODCALLTYPE *)(void *, void **))SLOT(operation, 8))(operation, &result);
    RELEASE(operation);
    return result;
}

static FrSockaddrIn6 world_of(const char *spec) {
    wchar_t base64[128];
    char text[96];
    snprintf(text, sizeof(text), "fh2inf:%s", spec);
    fr_base64_encode(text, base64, 128);
    return fr_world_address(base64);
}

static void test_addresses(void) {
    char decoded[64];
    /* The server's example (server/src/freeroam.rs). */
    CHECK(fr_base64_decode(L"ZmgyaW5mOjE5Mi4xNjguMTAuNDA6NTEwMQ==", decoded, sizeof(decoded)) == 25);
    CHECK(!strcmp(decoded, "fh2inf:192.168.10.40:5101"));
    wchar_t encoded[64];
    fr_base64_encode("fh2inf:192.168.10.40:5101", encoded, 64);
    CHECK(!wcscmp(encoded, L"ZmgyaW5mOjE5Mi4xNjguMTAuNDA6NTEwMQ=="));
    CHECK(fr_base64_decode(L"not*base64", decoded, sizeof(decoded)) < 0);

    FrSockaddrIn6 a = world_of("192.168.10.40:5101");
    static const unsigned char mapped[16] = {0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0xff, 0xff, 192, 168, 10, 40};
    CHECK(a.family == AF_INET6 && a.port == htons(5101) && !memcmp(a.address, mapped, 16));
    a = world_of("[2001:db8::1]:6000");
    static const unsigned char v6[16] = {0x20, 0x01, 0x0d, 0xb8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1};
    CHECK(a.port == htons(6000) && !memcmp(a.address, v6, 16));
    a = world_of("10.0.0.2"); /* no port */
    CHECK(a.port == htons(5101) && a.address[15] == 2);
    static const unsigned char loopback[16] = {0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1};
    a = fr_world_address(L"ZmgybmV0LWdhbWUtc2VydmVy"); /* fh2-mods' placeholder */
    CHECK(a.port == htons(5101) && !memcmp(a.address, loopback, 16));
    a = fr_world_address(L"");
    CHECK(!memcmp(a.address, loopback, 16));
    wcscpy(fr_world_override, L"172.16.0.9:7000");
    a = world_of("192.168.10.40:5101");
    CHECK(a.port == htons(7000) && a.address[15] == 9);
    /* OD-140: no tier gate in any protocol; the override is every profile's, in a launcher session too */
    test_protocol = 1;
    a = world_of("192.168.10.40:5101");
    CHECK(a.port == htons(7000) && a.address[15] == 9);
    test_protocol = 0;
    fr_world_override[0] = 0;
}

static void test_association(void) {
    /* The address statics: GetLocal and FromBase64String hand out wrapped objects whose
       GetBase64String answers what they were made from. */
    void *statics = fake_new(fake_address_statics_vtable, 0);
    CHECK(azimuth_freeroam_filter(L"Windows.Xbox.Networking.SecureDeviceAddress", &fr_iid_address_statics, &statics));
    void *local = 0, *text = 0;
    CHECK(((Out1)SLOT(statics, 9))(statics, &local) == S_OK && local);
    CHECK(((Out1)SLOT(local, 10))(local, &text) == S_OK);
    wchar_t got[96];
    fr_hstring(text, got, 96);
    char decoded[32];
    CHECK(fr_base64_decode(got, decoded, sizeof(decoded)) > 0 && !strcmp(decoded, "fh2inf:local"));
    RELEASE(local);

    void *session_text = 0, *remote = 0;
    wchar_t base64[64];
    fr_base64_encode("fh2inf:192.168.10.40:5101", base64, 64);
    azimuth_net_make_hstring(base64, &session_text);
    CHECK(((In1Out1)SLOT(statics, 11))(statics, session_text, &remote) == S_OK && remote);

    /* The template statics: the template is wrapped, and CreateAssociationAsync completes
       with the world's address. */
    void *template_statics = fake_new(fake_template_statics_vtable, 0);
    CHECK(azimuth_freeroam_filter(L"Windows.Xbox.Networking.SecureDeviceAssociationTemplate",
                                  &fr_iid_template_statics, &template_statics));
    void *name = 0, *template = 0, *operation = 0;
    azimuth_net_make_hstring(L"SecurePeerTraffic", &name);
    CHECK(((In1Out1)SLOT(template_statics, 6))(template_statics, name, &template) == S_OK && template);
    test_associated = 0;
    CHECK(((HRESULT(STDMETHODCALLTYPE *)(void *, void *, int, void **))SLOT(template, 8))(
              template, remote, 0, &operation) == S_OK);
    CHECK(test_associated == 1); /* T34: the found target counts as joined */
    void *association = completed_result(operation);
    CHECK(association != 0);
    if (association) {
        struct sockaddr_in6 peer;
        CHECK(((HRESULT(STDMETHODCALLTYPE *)(void *, UINT32, BYTE *))SLOT(association, 9))(
                  association, sizeof(peer), (BYTE *)&peer) == S_OK);
        CHECK(peer.sin6_family == AF_INET6 && peer.sin6_port == htons(5101));
        CHECK(peer.sin6_addr.s6_addr[10] == 0xff && peer.sin6_addr.s6_addr[12] == 192 &&
              peer.sin6_addr.s6_addr[15] == 40);
        CHECK(((HRESULT(STDMETHODCALLTYPE *)(void *, UINT32, BYTE *))SLOT(association, 9))(
                  association, 8, (BYTE *)&peer) == E_INVALIDARG);
        void *destroy = 0;
        test_race_teardowns = 0;
        CHECK(((Out1)SLOT(association, 8))(association, &destroy) == S_OK);
        CHECK(test_race_teardowns == 1); /* T38b: the connectivity at teardown */
        CHECK(completed_result(destroy) == 0);
        RELEASE(association);
    }
    test_protocol = 1;
    test_proxy_mode = 1;
    CHECK(((HRESULT(STDMETHODCALLTYPE *)(void *, void *, int, void **))SLOT(template, 8))(
              template, remote, 0, &operation) == S_OK);
    association = completed_result(operation);
    CHECK(association != 0);
    /* another PC's world: a join, and this PC hosts nothing */
    CHECK(test_event_kind == FI_EVENT_FREE_ROAM_ENTERED &&
          !strcmp(test_event_detail, "join"));
    if (association) RELEASE(association);
    /* OD-253 CR-L54: this PC's own Lobby Engine on loopback (127.0.0.1, any 127/8, ::1): "host:<port>" (4.0: the server runs
       every lobby, so the port is only noted, azimuth_world_launcher_host is a no-op); leaving the world is Event 4 */
    static const char *const hosted[] = {"fh2inf:127.0.0.1:5101", "fh2inf:127.3.2.1:40000", "fh2inf:[::1]:6000",
                                         "fh2inf:127.0.0.1:65535"};
    static const char *const details[] = {"host:5101", "host:40000", "host:6000", "host:65535"};
    test_proxy_mode = 0; /* a loopback world needs no proxy (proxy_test.c) */
    for (int i = 0; i < 4; ++i) {
        void *host_text = 0, *host_remote = 0;
        fr_base64_encode(hosted[i], base64, 64);
        azimuth_net_make_hstring(base64, &host_text);
        CHECK(((In1Out1)SLOT(statics, 11))(statics, host_text, &host_remote) == S_OK && host_remote);
        test_event_detail[0] = 0;
        CHECK(((HRESULT(STDMETHODCALLTYPE *)(void *, void *, int, void **))SLOT(template, 8))(
                  template, host_remote, 0, &operation) == S_OK);
        association = completed_result(operation);
        CHECK(association != 0);
        CHECK(test_event_kind == FI_EVENT_FREE_ROAM_ENTERED &&
              !strcmp(test_event_detail, details[i]));
        if (association) {
            void *destroy = 0;
            CHECK(((Out1)SLOT(association, 8))(association, &destroy) == S_OK);
            CHECK(test_event_kind == FI_EVENT_FREE_ROAM_LEFT);
            RELEASE(association);
        }
        RELEASE(host_remote);
    }
    /* a private address on this network is a join, never a host (only loopback is this PC) */
    {
        void *lan_text = 0, *lan_remote = 0;
        fr_base64_encode("fh2inf:128.0.0.1:5101", base64, 64);
        azimuth_net_make_hstring(base64, &lan_text);
        CHECK(((In1Out1)SLOT(statics, 11))(statics, lan_text, &lan_remote) == S_OK && lan_remote);
        test_proxy_mode = 1;
        CHECK(((HRESULT(STDMETHODCALLTYPE *)(void *, void *, int, void **))SLOT(template, 8))(
                  template, lan_remote, 0, &operation) == S_OK);
        association = completed_result(operation);
        CHECK(association != 0 && !strcmp(test_event_detail, "join"));
        if (association) RELEASE(association);
        RELEASE(lan_remote);
    }
    test_proxy_mode = -1;
    operation = (void *)1;
    CHECK(((HRESULT(STDMETHODCALLTYPE *)(void *, void *, int, void **))SLOT(template, 8))(
              template, remote, 0, &operation) == E_ACCESSDENIED && operation == NULL);
    test_protocol = test_proxy_mode = 0;
    RELEASE(remote);
    RELEASE(template);
    RELEASE(template_statics);
    RELEASE(statics);
}

static void test_qos(void) {
    void *statics = fake_new(fake_plain_vtable, 0);
    CHECK(azimuth_freeroam_filter(L"Windows.Xbox.Networking.QualityOfService", &fr_iid_qos_statics, &statics));
    Fake *addresses = fake_new(fake_iterable_vtable, 3);
    void *operation = 0;
    CHECK(((HRESULT(STDMETHODCALLTYPE *)(void *, void *, void *, UINT32, UINT32, void **))SLOT(statics, 6))(
              statics, addresses, 0, 1000, 4, &operation) == S_OK);
    void *result = completed_result(operation);
    CHECK(result != 0);
    void *list = 0, *iterable = 0, *iterator = 0;
    CHECK(((HRESULT(STDMETHODCALLTYPE *)(void *, int, void **))SLOT(result, 8))(result, 2, &list) == S_OK);
    UINT32 size = 0;
    CHECK(((HRESULT(STDMETHODCALLTYPE *)(void *, UINT32 *))SLOT(list, 7))(list, &size) == S_OK && size == 2);
    CHECK(((HRESULT(STDMETHODCALLTYPE *)(void *, REFIID, void **))SLOT(list, 0))(list, &fr_iid_qos_iterable,
                                                                                &iterable) == S_OK);
    CHECK(iterable != list);
    CHECK(((Out1)SLOT(iterable, 6))(iterable, &iterator) == S_OK);
    unsigned seen = 0;
    BYTE has = 0;
    ((HRESULT(STDMETHODCALLTYPE *)(void *, BYTE *))SLOT(iterator, 7))(iterator, &has);
    while (has) {
        void *measurement = 0, *value = 0, *address = 0;
        int status = 0, metric = 0;
        UINT32 latency = 0;
        CHECK(((Out1)SLOT(iterator, 6))(iterator, &measurement) == S_OK);
        CHECK(((HRESULT(STDMETHODCALLTYPE *)(void *, int *))SLOT(measurement, 6))(measurement, &status) == S_OK && status == 1);
        CHECK(((HRESULT(STDMETHODCALLTYPE *)(void *, int *))SLOT(measurement, 7))(measurement, &metric) == S_OK && metric == 2);
        CHECK(((Out1)SLOT(measurement, 8))(measurement, &value) == S_OK);
        CHECK(((HRESULT(STDMETHODCALLTYPE *)(void *, UINT32 *))SLOT(value, 11))(value, &latency) == S_OK && latency == 20);
        CHECK(((Out1)SLOT(measurement, 9))(measurement, &address) == S_OK && ((Fake *)address)->kind == 1);
        RELEASE(address);
        RELEASE(value);
        RELEASE(measurement);
        ++seen;
        ((HRESULT(STDMETHODCALLTYPE *)(void *, BYTE *))SLOT(iterator, 8))(iterator, &has);
    }
    CHECK(seen == 2);
    RELEASE(iterator);
    RELEASE(iterable);
    RELEASE(list);
    RELEASE(result);
    RELEASE(addresses);
    RELEASE(statics);
}

static void test_party(void) {
    void *statics = fake_new(fake_plain_vtable, 0);
    CHECK(azimuth_freeroam_filter(L"Windows.Xbox.Multiplayer.Party", &fr_iid_party_statics, &statics));
    for (int slot = 6; slot <= 7; ++slot) {
        void *action = 0;
        CHECK(((HRESULT(STDMETHODCALLTYPE *)(void *, void *, void *, void **))SLOT(statics, slot))(
                  statics, 0, 0, &action) == S_OK);
        CHECK(completed_result(action) == 0);
    }
    /* Other slots still reach Azimuth's object. */
    CHECK(((HRESULT(STDMETHODCALLTYPE *)(void *))SLOT(statics, 9))(statics) == E_NOTIMPL);
    RELEASE(statics);
    /* Another class is left alone. */
    void *other = fake_new(fake_plain_vtable, 0), *before = other;
    CHECK(!azimuth_freeroam_filter(L"Windows.Xbox.Multiplayer.Party", &fr_iid_qos_statics, &other));
    CHECK(other == before);
    RELEASE(other);
}

/* ------------------------------------------------------------- observation */

static void log_clear(void) {
    test_log_size = 0;
    test_log[0] = 0;
}
static unsigned log_count(const char *needle) {
    unsigned count = 0;
    for (const char *at = strstr(test_log, needle); at; at = strstr(at + 1, needle)) ++count;
    return count;
}
static void counters_reset(void) {
    memset((void *)fr_obs_calls, 0, sizeof(fr_obs_calls));
}
static void observe_reset(void) {
    counters_reset();
    log_clear();
}
/* game_ready.c's main-update hook (it has its own test): installed unless a test says not */
static int test_ticking = 1;
int fi_game_ready_ticking(void) {
    return test_ticking;
}

/* An async out: IAsyncInfo (Id 6, Status 7, ErrorCode 8) when `async`, else it refuses it. */
typedef struct {
    void *const *lpVtbl;
    LONG references;
    int status, async;
    HRESULT error;
} FakeAsync;
static HRESULT STDMETHODCALLTYPE async_query(FakeAsync *self, REFIID iid, void **out) {
    if (!self->async && !memcmp(iid, &fr_iid_async_info, sizeof(GUID))) {
        *out = 0;
        return E_NOINTERFACE;
    }
    InterlockedIncrement(&self->references);
    *out = self;
    return S_OK;
}
static ULONG STDMETHODCALLTYPE async_add_ref(FakeAsync *self) {
    return (ULONG)InterlockedIncrement(&self->references);
}
static ULONG STDMETHODCALLTYPE async_release(FakeAsync *self) {
    LONG left = InterlockedDecrement(&self->references);
    if (!left) {
        InterlockedDecrement(&fake_alive);
        free(self);
    }
    return (ULONG)left;
}
static HRESULT STDMETHODCALLTYPE async_id(FakeAsync *self, unsigned *id) {
    (void)self;
    *id = 7;
    return S_OK;
}
static HRESULT STDMETHODCALLTYPE async_status(FakeAsync *self, int *status) {
    *status = self->status;
    return S_OK;
}
static HRESULT STDMETHODCALLTYPE async_error(FakeAsync *self, HRESULT *error) {
    *error = self->error;
    return S_OK;
}
static void *const fake_async_vtable[11] = {
    (void *)async_query,  (void *)async_add_ref, (void *)async_release, (void *)fake_nothing,
    (void *)fake_nothing, (void *)fake_nothing,  (void *)async_id,      (void *)async_status,
    (void *)async_error,  (void *)fake_nothing,  (void *)fake_nothing};

/* Azimuth's statics as a recorder: every slot keeps its arguments, writes the out the test
   asks for (a new FakeAsync, or an event token) and answers the test's HRESULT. */
typedef struct {
    void *const *lpVtbl;
    LONG references;
    unsigned slot, calls, out_at;
    int out_token, out_status, out_async;
    HRESULT answer, out_error;
    uintptr_t args[6];
    FakeAsync *made;
    void *out_raw; /* when set, written as the out instead of a new FakeAsync */
} Recorder;
#define TEST_TOKEN 0x1122334455667788ull
static HRESULT rec_call(Recorder *self, unsigned slot, uintptr_t a, uintptr_t b, uintptr_t c, uintptr_t d,
                        uintptr_t e, uintptr_t f) {
    uintptr_t args[6] = {a, b, c, d, e, f};
    self->slot = slot;
    ++self->calls;
    memcpy(self->args, args, sizeof(args));
    self->made = 0;
    if (self->out_at && args[self->out_at - 1]) {
        if (self->out_token) {
            *(unsigned long long *)args[self->out_at - 1] = TEST_TOKEN;
        } else if (self->out_raw) {
            *(void **)args[self->out_at - 1] = self->out_raw;
        } else {
            FakeAsync *made = calloc(1, sizeof(*made));
            made->lpVtbl = fake_async_vtable;
            made->references = 1;
            made->status = self->out_status;
            made->async = self->out_async;
            made->error = self->out_error;
            InterlockedIncrement(&fake_alive);
            self->made = made;
            *(void **)args[self->out_at - 1] = made;
        }
    }
    return self->answer;
}
#define REC(n)                                                                                     \
    static HRESULT STDMETHODCALLTYPE rec##n(Recorder *self, uintptr_t a, uintptr_t b, uintptr_t c, \
                                            uintptr_t d, uintptr_t e, uintptr_t f) {               \
        return rec_call(self, n, a, b, c, d, e, f);                                                \
    }
REC(3) REC(4) REC(5) REC(6) REC(7) REC(8) REC(9) REC(10) REC(11) REC(12) REC(13) REC(14) REC(15)
REC(16) REC(17) REC(18) REC(19) REC(20) REC(21) REC(22) REC(23) REC(24) REC(25) REC(26) REC(27)
REC(28) REC(29) REC(30) REC(31)
#undef REC
static void *const recorder_vtable[32] = {
    (void *)fake_query, (void *)fake_add_ref, (void *)fake_release, (void *)rec3, (void *)rec4,
    (void *)rec5,       (void *)rec6,         (void *)rec7,         (void *)rec8, (void *)rec9,
    (void *)rec10,      (void *)rec11,        (void *)rec12,        (void *)rec13, (void *)rec14,
    (void *)rec15,      (void *)rec16,        (void *)rec17,        (void *)rec18, (void *)rec19,
    (void *)rec20,      (void *)rec21,        (void *)rec22,        (void *)rec23, (void *)rec24,
    (void *)rec25,      (void *)rec26,        (void *)rec27,        (void *)rec28, (void *)rec29,
    (void *)rec30,      (void *)rec31};
static Recorder *recorder_new(void) {
    Recorder *r = calloc(1, sizeof(*r));
    r->lpVtbl = recorder_vtable;
    r->references = 1;
    r->out_status = 1;
    r->out_async = 1;
    InterlockedIncrement(&fake_alive);
    return r;
}

typedef HRESULT(STDMETHODCALLTYPE *Call6)(void *, uintptr_t, uintptr_t, uintptr_t, uintptr_t, uintptr_t,
                                          uintptr_t);
static HRESULT call_slot(void *object, unsigned slot, const uintptr_t *args) {
    return ((Call6)SLOT(object, slot))(object, args[0], args[1], args[2], args[3], args[4], args[5]);
}

/* A XUID-like number and the same digits as an HSTRING: neither may reach the log. */
#define TEST_XUID 2533274977424242ull
static void *test_xuid_text;

/* Every slot from 6 to 31 of an observed wrap reaches the recorder with the same arguments,
   answers its HRESULT and hands back its out unchanged; the references are the game's own. */
static void check_forwarding(void *wrapped, Recorder *inner, int kind, unsigned first) {
    for (unsigned slot = first; slot < FR_SLOTS; ++slot) {
        unsigned out = winrt_observed_out((unsigned)kind, slot), at = out & 15;
        unsigned long long out_value = 0;
        uintptr_t args[6] = {(uintptr_t)test_xuid_text, (uintptr_t)TEST_XUID, 0x3333, 0x4444, 0x5555, 0x6666};
        if (at) args[at - 1] = (uintptr_t)&out_value;
        inner->out_at = at;
        inner->out_token = (out & WINRT_OUT_TOKEN) != 0;
        inner->out_status = 1;
        inner->out_async = 1;
        inner->answer = slot % 5 == 0 ? (HRESULT)(0x80070000u | slot) : (HRESULT)slot % 2; /* S_OK, S_FALSE, failures */
        LONG references = inner->references;
        unsigned calls = inner->calls;
        CHECK(call_slot(wrapped, slot, args) == inner->answer);
        CHECK(inner->slot == slot && inner->calls == calls + 1);
        CHECK(!memcmp(inner->args, args, sizeof(args)));
        CHECK(inner->references == references);
        if (at && inner->out_token) {
            CHECK(out_value == TEST_TOKEN);
        } else if (at) {
            CHECK(out_value == (uintptr_t)inner->made && inner->made);
            if (inner->made) {
                CHECK(inner->made->references == 1);
                RELEASE(inner->made);
            }
        }
    }
}

static void test_observed_party(void) {
    observe_reset();
    /* IPartyStatics: 6/7 still complete here without Azimuth; 8 to 31 are forwarded. */
    Recorder *inner = recorder_new();
    void *statics = inner;
    CHECK(azimuth_freeroam_filter(L"Windows.Xbox.Multiplayer.Party", &fr_iid_party_statics, &statics));
    CHECK(statics != inner);
    for (int slot = 6; slot <= 7; ++slot) {
        void *action = 0;
        uintptr_t args[6] = {(uintptr_t)test_xuid_text, (uintptr_t)TEST_XUID, (uintptr_t)&action, 0, 0, 0};
        CHECK(call_slot(statics, slot, args) == S_OK);
        CHECK(inner->calls == 0);
        CHECK(completed_result(action) == 0);
    }
    CHECK(log_count("FREEROAM: Party session registered (completed): IPartyStatics(e6110c4c).6 #1 -> 0x00000000, "
                    "out object, async Completed.") == 1);
    CHECK(log_count("IPartyStatics(e6110c4c).7 #1 -> 0x00000000, out object, async Completed.") == 1);
    check_forwarding(statics, inner, FR_OBS_PARTY, 8);
    /* an interface out that is not known to be async is only reported, never queried */
    CHECK(log_count("observed IPartyStatics(e6110c4c).13 #1 -> 0x00000001, out object.") == 1);
    CHECK(log_count("observed IPartyStatics(e6110c4c).11 #1 -> 0x00000001, out object.") == 1);
    CHECK(log_count("observed IPartyStatics(e6110c4c).14 #1 -> 0x00000000.") == 1); /* no confirmed out */
    CHECK(log_count("observed IPartyStatics(e6110c4c).16 #1 -> 0x00000000, out token set.") == 1);
    CHECK(log_count("observed IPartyStatics(e6110c4c).25 #1 -> 0x80070019.") == 1);
    CHECK(log_count("observed IPartyStatics(e6110c4c).10 #1 -> 0x8007000a, out empty.") == 1);
    CHECK(inner->calls == 24 && inner->references == 1);

    /* The bound: the first 8 calls of a slot, then a count at 16, 32, ... (6 too: no cap of 4). */
    log_clear();
    uintptr_t args[6] = {0, 0, 0, 0, 0, 0};
    inner->out_at = 0;
    inner->answer = S_OK;
    for (int i = 0; i < 40; ++i) call_slot(statics, 9, args);
    for (int i = 0; i < 20; ++i) {
        void *action = 0;
        args[2] = (uintptr_t)&action;
        call_slot(statics, 6, args);
        RELEASE(action);
    }
    args[2] = 0;
    CHECK(log_count("observed IPartyStatics(e6110c4c).9 #") == 7); /* #1 was check_forwarding's */
    CHECK(log_count("IPartyStatics(e6110c4c).9 #9") == 0);
    CHECK(log_count("observed IPartyStatics(e6110c4c).9 called 16 times (last 0x00000000).") == 1);
    CHECK(log_count("observed IPartyStatics(e6110c4c).9 called 32 times (last 0x00000000).") == 1);
    CHECK(log_count("IPartyStatics(e6110c4c).9 called") == 2);
    CHECK(log_count("Party session registered (completed): IPartyStatics(e6110c4c).6 #") == 7);
    CHECK(log_count("observed IPartyStatics(e6110c4c).6 called 16 times") == 1);
    CHECK(fr_obs_calls[FR_OBS_PARTY][6] == 21 && fr_obs_calls[FR_OBS_PARTY][9] == 41);
    RELEASE(statics);

    /* The three other Party statics: forwarded, with the class named once. */
    log_clear();
    static const GUID *const iids[3] = {&fr_iid_party_4b90, &fr_iid_party_1594, &fr_iid_party_8752};
    static const char *const named[3] = {
        "FREEROAM: Party statics(4b907f32) wrapped for observation (class Windows.Xbox.Multiplayer.Party).",
        "FREEROAM: Party statics(15946429) wrapped for observation (class Windows.Xbox.Multiplayer.Party).",
        "FREEROAM: Party statics(87521843) wrapped for observation (class Windows.Xbox.Multiplayer.Party)."};
    for (int i = 0; i < 3; ++i) {
        for (int twice = 0; twice < 2; ++twice) {
            Recorder *other = recorder_new();
            void *wrapped = other;
            CHECK(azimuth_freeroam_filter(L"Windows.Xbox.Multiplayer.Party", iids[i], &wrapped) && wrapped != other);
            test_lobby_pending = 1; /* W-10: 15946429's slot 6 forwards only with a lobby pending */
            check_forwarding(wrapped, other, FR_OBS_PARTY_4B90 + i, 6);
            test_lobby_pending = 0;
            CHECK(other->references == 1);
            RELEASE(wrapped);
        }
        CHECK(log_count(named[i]) == 1);
    }
    CHECK(log_count("observed Party statics(4b907f32).8 #1 -> 0x00000000, out object.") == 1);
    /* T36: 15946429's slot 6 (the local users' party action) is async: its status is read and logged */
    CHECK(log_count("forwarded (a lobby is pending): Party statics(15946429).6 #1 -> 0x00000000, out object, async Completed.") == 1);
    CHECK(log_count("observed Party statics(87521843).6 #1 -> 0x00000000, out object.") == 1);
    CHECK(log_count("async Completed.") == 2 && log_count("async") == 2); /* slot 6's #1 and #2; no other */
    CHECK(log_count("observed Party statics(87521843).7 #1 -> 0x00000001.") == 1); /* no known out */

    /* Not wrapped: an unknown IID with the same first 32 bits, a class outside Windows.Xbox,
       a SystemUI IID on another class, the Party IID on another class, free roam off. */
    static const GUID same_data1 = {0x4b907f32, 0, 0, {0, 0, 0, 0, 0, 0, 0, 0}};
    struct {
        const wchar_t *name;
        const GUID *iid;
    } refused[] = {{L"Windows.Xbox.Multiplayer.Party", &same_data1},
                   {L"Contoso.Multiplayer.Party", &fr_iid_party_4b90},
                   {L"Windows.Xbox.Multiplayer.PartyView", &fr_iid_party_4b90},
                   {L"Windows.Xbox.Multiplayer.Part", &fr_iid_party_1594},
                   {L"Windows.Xbox.UI.SystemUI", &fr_iid_party_8752},
                   {L"Windows.Xbox.UI.SystemUIx", &fr_iid_system_ui_statics},
                   {L"Windows.Xbox.Multiplayer.Party", &fr_iid_system_ui_statics},
                   {L"Windows.Xbox.Multiplayer.PartyX", &fr_iid_party_statics}};
    for (unsigned i = 0; i < ARRAY_COUNT(refused); ++i) {
        void *plain = fake_new(fake_plain_vtable, 0), *before = plain;
        CHECK(!azimuth_freeroam_filter(refused[i].name, refused[i].iid, &plain));
        CHECK(plain == before && ((Fake *)plain)->references == 1);
        RELEASE(plain);
    }
    fr_enabled = 0;
    void *plain = fake_new(fake_plain_vtable, 0), *before = plain;
    CHECK(!azimuth_freeroam_filter(L"Windows.Xbox.UI.SystemUI", &fr_iid_system_ui_statics, &plain) && plain == before);
    RELEASE(plain);
    fr_enabled = 1;
}

static FrWatch *watch_of(void *info) {
    for (unsigned i = 0; i < FR_OBS_WATCH; ++i) {
        if (fr_obs_watch[i].state == 2 && fr_obs_watch[i].info == info) return &fr_obs_watch[i];
    }
    return 0;
}

/* W-10 (F-5): Party statics(15946429).6, the party manager's action on the local users' party.
   With no lobby pending it completes here (Azimuth's action failed with 0x800704cf, "MATCHMAKING..."),
   never reaching Azimuth; with a lobby pending it is forwarded and watched while Started. The order
   pending-then-close: a forwarded call still Started is listed by azimuth_freeroam_pending_log at the
   matchmaking release (follow.c), and the next call after the release (no lobby pending) completes
   here with a terminal Completed, so nothing new waits on a world that is gone. */
static void test_party_local_users(void) {
    observe_reset();
    Recorder *inner = recorder_new();
    void *party = inner;
    CHECK(azimuth_freeroam_filter(L"Windows.Xbox.Multiplayer.Party", &fr_iid_party_1594, &party) && party != inner);
    void *action = 0;
    uintptr_t args[6] = {(uintptr_t)test_xuid_text, (uintptr_t)&action, 0, 0, 0, 0};
    inner->out_at = 2;
    inner->answer = S_OK;

    /* no lobby pending: completed here, Azimuth not called, a Completed IAsyncAction out */
    test_lobby_pending = 0;
    CHECK(call_slot(party, 6, args) == S_OK && inner->calls == 0 && action);
    {
        FrCom *op = action, *info = 0;
        CHECK(SUCCEEDED(op->lpVtbl->QueryInterface(op, &fr_iid_async_info, (void **)&info)) && info);
        HRESULT error = E_FAIL;
        CHECK(fr_obs_read(info, &error) == 1 && error == S_OK);
        info->lpVtbl->Release(info);
        op->lpVtbl->Release(op);
        action = 0;
    }
    CHECK(log_count("FREEROAM: completed here (no lobby pending): Party statics(15946429).6 #1 -> 0x00000000, out object, async Completed.") == 1);
    CHECK(fr_obs_watched == 0);

    /* a lobby pending: forwarded; Azimuth's action still Started is watched */
    test_lobby_pending = 1;
    inner->out_status = 0;
    CHECK(call_slot(party, 6, args) == S_OK && inner->calls == 1 && inner->slot == 6 && action == (void *)inner->made);
    FakeAsync *pending = inner->made;
    CHECK(pending && pending->references == 2 && fr_obs_watched == 1);
    CHECK(log_count("FREEROAM: forwarded (a lobby is pending): Party statics(15946429).6 #2 -> 0x00000000, out object, async Started (watched).") == 1);

    /* the world closes: the launcher's CancelMatchmaking ends the lobby (none pending) and the release lists the call */
    test_lobby_pending = 0;
    azimuth_freeroam_pending_log("at the matchmaking release");
    CHECK(log_count("FREEROAM: at the matchmaking release: Party statics(15946429).6 #2 Started ") == 1);
    /* the next call after the release: terminal at once, Azimuth not called */
    action = 0;
    CHECK(call_slot(party, 6, args) == S_OK && inner->calls == 1 && action);
    ((FrCom *)action)->lpVtbl->Release((FrCom *)action);
    CHECK(log_count("FREEROAM: completed here (no lobby pending): Party statics(15946429).6 #3 -> 0x00000000, out object, async Completed.") == 1);
    /* Azimuth's own action settles later: its watch ends and the reference goes back */
    pending->status = 3;
    pending->error = (HRESULT)0x800704cf;
    azimuth_freeroam_observe_tick();
    CHECK(fr_obs_watched == 0 && pending->references == 1);
    CHECK(log_count("Party statics(15946429).6 #2 settled Error 0x800704cf after ") == 1);
    azimuth_freeroam_pending_log("3 s after the release");
    CHECK(log_count("FREEROAM: 3 s after the release: no Party call pending.") == 1);
    RELEASE(pending);
    CHECK(inner->references == 1);

    /* W1b: the seat still held, but the game is in the seat's world (a car meet's move into the group free roam): completed
       here, Azimuth not called (its failed action dropped the game out of that world); out of the world again, a held seat
       forwards as before (T36) */
    test_lobby_pending = 1;
    test_world_ready = 1;
    action = 0;
    CHECK(call_slot(party, 6, args) == S_OK && inner->calls == 1 && action);
    {
        FrCom *op = action, *info = 0;
        CHECK(SUCCEEDED(op->lpVtbl->QueryInterface(op, &fr_iid_async_info, (void **)&info)) && info);
        HRESULT error = E_FAIL;
        CHECK(fr_obs_read(info, &error) == 1 && error == S_OK);
        info->lpVtbl->Release(info);
        op->lpVtbl->Release(op);
    }
    CHECK(log_count("FREEROAM: completed here (the game is in the seat's world): Party statics(15946429).6 #4 -> 0x00000000, out object, async Completed.") == 1);
    CHECK(fr_obs_watched == 0);
    test_world_ready = 0;
    action = 0;
    inner->out_status = 1;
    CHECK(call_slot(party, 6, args) == S_OK && inner->calls == 2 && action == (void *)inner->made);
    CHECK(log_count("FREEROAM: forwarded (a lobby is pending): Party statics(15946429).6 #5 -> 0x00000000, out object, async Completed.") == 1);
    RELEASE(inner->made);
    test_lobby_pending = 0;
    CHECK(inner->references == 1);
    RELEASE(party); /* the wrap's release ends Azimuth's statics too */
}
/* T-L4 (OD-204, WORLDS_OFFICIAL 12.5): with the launcher's private capability the game's Invite friends (slot 9) completes here
   with a Completed IAsyncAction, Azimuth never called, and launch.c asks the launcher (InviteFriends); without it the slot is
   forwarded to Azimuth as before (test_observed_system_ui, every call asks launch.c first). */
static void test_system_ui_invite_local(void) {
    observe_reset();
    Recorder *inner = recorder_new();
    void *ui = inner;
    CHECK(azimuth_freeroam_filter(L"Windows.Xbox.UI.SystemUI", &fr_iid_system_ui_statics, &ui) && ui != inner);
    void *action = 0;
    uintptr_t args[6] = {(uintptr_t)test_xuid_text, (uintptr_t)&action, (uintptr_t)TEST_XUID, 0, 0, 0};
    inner->out_at = 2;
    inner->answer = S_OK;
    test_invite_friends = 1;
    test_invite_asks = 0;
    CHECK(call_slot(ui, 9, args) == S_OK && inner->calls == 0 && action && test_invite_asks == 1);
    {
        FrCom *op = action, *info = 0;
        CHECK(SUCCEEDED(op->lpVtbl->QueryInterface(op, &fr_iid_async_info, (void **)&info)) && info);
        HRESULT error = E_FAIL;
        CHECK(fr_obs_read(info, &error) == 1 && error == S_OK); /* Completed, S_OK */
        info->lpVtbl->Release(info);
        op->lpVtbl->Release(op);
        action = 0;
    }
    CHECK(log_count("FREEROAM: completed here (Invite friends: the launcher's friend picker): ISystemUIStatics(1a0dd80e).9 #1 -> 0x00000000, out object, async Completed.") == 1);
    CHECK(log_count("entered (system party invite UI)") == 0 && fr_obs_watched == 0);
    /* no out pointer: E_POINTER, still never Azimuth */
    args[1] = 0;
    CHECK(call_slot(ui, 9, args) == E_POINTER && inner->calls == 0);
    args[1] = (uintptr_t)&action;
    /* the capability gone (another launcher session): forwarded to Azimuth again */
    test_invite_friends = 0;
    inner->out_status = 1;
    CHECK(call_slot(ui, 9, args) == S_OK && inner->calls == 1 && inner->slot == 9 && action == (void *)inner->made);
    RELEASE(inner->made);
    CHECK(test_invite_asks == 3);
    CHECK(inner->references == 1);
    RELEASE(ui);
}
static void test_observed_system_ui(void) {
    observe_reset();
    Recorder *inner = recorder_new();
    void *ui = inner;
    CHECK(azimuth_freeroam_filter(L"Windows.Xbox.UI.SystemUI", &fr_iid_system_ui_statics, &ui) && ui != inner);
    CHECK(log_count("FREEROAM: ISystemUIStatics(1a0dd80e) wrapped for observation (class Windows.Xbox.UI.SystemUI).") == 1);
    void *action = 0;
    uintptr_t args[6] = {(uintptr_t)test_xuid_text, (uintptr_t)&action, (uintptr_t)TEST_XUID, 0, 0, 0};
    inner->out_at = 2;
    inner->answer = S_OK;

    /* 1: Started, watched (one reference of ours), then settles with an error. */
    inner->out_status = 0;
    CHECK(call_slot(ui, 9, args) == S_OK && inner->slot == 9 && !memcmp(inner->args, args, sizeof(args)));
    FakeAsync *op = inner->made;
    CHECK(op && action == (void *)op && op->references == 2 && fr_obs_watched == 1);
    CHECK(log_count("FREEROAM: observed ISystemUIStatics(1a0dd80e).9 #1 entered (system party invite UI).") == 1);
    CHECK(log_count("FREEROAM: observed ISystemUIStatics(1a0dd80e).9 #1 -> 0x00000000, out object, async Started (watched).") == 1);
    azimuth_freeroam_observe_tick();
    CHECK(op->references == 2 && fr_obs_watched == 1 && log_count("settled") == 0);
    op->status = 3;
    op->error = (HRESULT)0x80070005;
    azimuth_freeroam_observe_tick();
    CHECK(op->references == 1 && fr_obs_watched == 0);
    CHECK(log_count("FREEROAM: observed ISystemUIStatics(1a0dd80e).9 #1 settled Error 0x80070005 after ") == 1);
    azimuth_freeroam_observe_tick();
    CHECK(log_count("settled") == 1);
    CHECK(inner->references == 1);
    RELEASE(op);

    /* 2: Started, then Canceled. */
    CHECK(call_slot(ui, 9, args) == S_OK);
    op = inner->made;
    op->status = 2;
    azimuth_freeroam_observe_tick();
    CHECK(op->references == 1 && log_count(".9 #2 settled Canceled after ") == 1);
    RELEASE(op);

    /* 3: Started forever: given up after FR_OBS_GIVE_UP_MS, the reference back. */
    CHECK(call_slot(ui, 9, args) == S_OK);
    op = inner->made;
    FrWatch *watch = watch_of(op);
    CHECK(watch != 0);
    if (watch) watch->since -= FR_OBS_GIVE_UP_MS;
    azimuth_freeroam_observe_tick();
    CHECK(op->references == 1 && fr_obs_watched == 0 && log_count(".9 #3 still Started after ") == 1);
    RELEASE(op);

    /* 4-8: already Completed, already failed, not async, a failed call, no out pointer. */
    inner->out_status = 1;
    CHECK(call_slot(ui, 9, args) == S_OK && inner->made->references == 1);
    RELEASE(inner->made);
    inner->out_status = 3;
    inner->out_error = (HRESULT)0x8007000e;
    CHECK(call_slot(ui, 9, args) == S_OK && inner->made->references == 1);
    RELEASE(inner->made);
    inner->out_async = 0;
    CHECK(call_slot(ui, 9, args) == S_OK && inner->made->references == 1);
    RELEASE(inner->made);
    inner->out_async = 1;
    inner->out_status = 0;
    inner->answer = (HRESULT)0x80004005;
    CHECK(call_slot(ui, 9, args) == (HRESULT)0x80004005 && inner->made->references == 1 && !fr_obs_watched);
    RELEASE(inner->made);
    inner->answer = S_OK;
    args[1] = 0;
    CHECK(call_slot(ui, 9, args) == S_OK && !inner->made);
    CHECK(log_count(".9 #4 -> 0x00000000, out object, async Completed.") == 1);
    CHECK(log_count(".9 #5 -> 0x00000000, out object, async Error 0x8007000e.") == 1);
    CHECK(log_count(".9 #6 -> 0x00000000, out object, not async.") == 1);
    CHECK(log_count(".9 #7 -> 0x80004005, out empty.") == 1);
    CHECK(log_count(".9 #8 -> 0x00000000, no out pointer.") == 1);
    /* the ninth is past the bound: neither its entry nor its return is logged */
    CHECK(call_slot(ui, 9, args) == S_OK);
    CHECK(log_count("ISystemUIStatics(1a0dd80e).9 #9") == 0 && log_count("entered") == 8);
    CHECK(inner->references == 1 && fr_obs_watched == 0);

    /* Past the bound again (fresh counters): an entry whose start is later than the tick's
       clock is not given up at once (the tick reads the time per entry). */
    counters_reset();
    log_clear();
    args[1] = (uintptr_t)&action;
    inner->out_status = 0;
    CHECK(call_slot(ui, 9, args) == S_OK);
    op = inner->made;
    watch = watch_of(op);
    CHECK(watch != 0);
    if (watch) watch->since = GetTickCount64() + 60000;
    azimuth_freeroam_observe_tick();
    CHECK(op->references == 2 && fr_obs_watched == 1 && log_count("still Started") == 0);
    op->status = 1;
    azimuth_freeroam_observe_tick();
    CHECK(op->references == 1 && fr_obs_watched == 0 && log_count(".9 #1 settled Completed after 0 ms.") == 1);
    /* the "(watched)" line is written before its entry can settle */
    const char *watched_at = strstr(test_log, "(watched)"), *settled_at = strstr(test_log, "settled");
    CHECK(watched_at && settled_at && watched_at < settled_at);
    RELEASE(op);

    /* Without the main-update hook nothing is watched: the reference goes back at once. */
    test_ticking = 0;
    CHECK(call_slot(ui, 9, args) == S_OK);
    op = inner->made;
    CHECK(op->references == 1 && fr_obs_watched == 0 && !watch_of(op));
    CHECK(log_count(".9 #2 -> 0x00000000, out object, async Started (not watched).") == 1);
    RELEASE(op);
    test_ticking = 1;

    /* An out that is not a COM object of a loaded module is never called. */
    void **heap_vtable = calloc(3, sizeof(void *));
    heap_vtable[0] = heap_vtable[1] = heap_vtable[2] = heap_vtable; /* no code of any module */
    void **raw = calloc(1, sizeof(void *));
    raw[0] = heap_vtable;
    inner->out_raw = raw;
    CHECK(call_slot(ui, 9, args) == S_OK && action == (void *)raw);
    CHECK(log_count(".9 #3 -> 0x00000000, out object, not a COM object.") == 1);
    inner->out_raw = 0;
    free(raw);
    free(heap_vtable);

    /* The counter saturates: no wrap, no line. */
    fr_obs_calls[FR_OBS_SYSTEM_UI][9] = FR_OBS_CALLS_MAX;
    log_clear();
    inner->out_status = 1;
    CHECK(call_slot(ui, 9, args) == S_OK);
    RELEASE(inner->made);
    CHECK(fr_obs_calls[FR_OBS_SYSTEM_UI][9] == FR_OBS_CALLS_MAX && test_log_size == 0);
    CHECK(fr_obs_next(FR_OBS_SYSTEM_UI, 9) == FR_OBS_CALLS_MAX);

    /* The other SystemUI slots forward too, HRESULT only (8: the profile card). */
    counters_reset();
    log_clear();
    check_forwarding(ui, inner, FR_OBS_SYSTEM_UI, 6);
    CHECK(log_count("observed ISystemUIStatics(1a0dd80e).8 #1 -> 0x00000000.") == 1);
    CHECK(log_count("observed ISystemUIStatics(1a0dd80e).13 #1 -> 0x00000001.") == 1);
    CHECK(inner->references == 1);

    /* A full watch table: past FR_OBS_WATCH, a Started out is not watched and keeps only the
       game's reference (counters reset every 8 calls to stay within the bound). */
    log_clear();
    FakeAsync *made[24];
    inner->out_at = 2;
    inner->out_status = 0;
    inner->answer = S_OK;
    for (int i = 0; i < 24; ++i) {
        if (i % 8 == 0) counters_reset();
        void *out = 0;
        uintptr_t ui_args[6] = {0, (uintptr_t)&out, 0, 0, 0, 0};
        CHECK(call_slot(ui, 9, ui_args) == S_OK);
        made[i] = inner->made;
    }
    CHECK(fr_obs_watched == FR_OBS_WATCH);
    for (int i = 0; i < 24; ++i) CHECK(made[i]->references == (i < FR_OBS_WATCH ? 2 : 1));
    CHECK(log_count("(watched)") == FR_OBS_WATCH && log_count("async Started (not watched).") == 8);
    for (int i = 0; i < 24; ++i) made[i]->status = 1;
    azimuth_freeroam_observe_tick();
    CHECK(fr_obs_watched == 0 && log_count("settled Completed after ") == FR_OBS_WATCH);
    for (int i = 0; i < 24; ++i) {
        CHECK(made[i]->references == 1);
        RELEASE(made[i]);
    }
    CHECK(inner->references == 1);
    RELEASE(ui);
}

/* No XUID, gamertag or string argument reaches the log: no run of 10 or more digits at all. */
static void test_observed_privacy(const char *all) {
    CHECK(!strstr(all, "2533274977424242") && !strstr(all, "253327"));
    unsigned run = 0, longest = 0;
    for (const char *c = all; *c; ++c) {
        run = *c >= '0' && *c <= '9' ? run + 1 : 0;
        if (run > longest) longest = run;
    }
    CHECK(longest < 10);
}

static void test_observation(void) {
    azimuth_net_make_hstring(L"2533274977424242", &test_xuid_text);
    size_t from = test_all_size;
    test_observed_party();
    test_party_local_users();
    test_observed_system_ui();
    test_system_ui_invite_local(); /* after it: the wrap's one-time log line is that test's */
    CHECK(test_all_size + 512 < sizeof(test_all_log)); /* nothing was cut off */
    test_observed_privacy(test_all_log + from);
    free(test_xuid_text);
}

/* The redirection, run on this program's imports: bind goes through fr_bind, which makes an
   IPv6 socket dual-stack. */
static void test_sockets(void) {
    WSADATA data;
    CHECK(WSAStartup(MAKEWORD(2, 2), &data) == 0);
    fr_game = (unsigned char *)GetModuleHandleW(NULL);
    fr_sockets_state = 0;
    fr_sockets();
    CHECK(fr_sockets_state == 1);
    SOCKET s = socket(AF_INET6, SOCK_DGRAM, IPPROTO_UDP);
    CHECK(s != INVALID_SOCKET);
    struct sockaddr_in6 any;
    memset(&any, 0, sizeof(any));
    any.sin6_family = AF_INET6;
    CHECK(bind(s, (struct sockaddr *)&any, sizeof(any)) == 0);
    DWORD v6only = 1;
    int length = sizeof(v6only);
    CHECK(getsockopt(s, IPPROTO_IPV6, IPV6_V6ONLY, (char *)&v6only, &length) == 0 && v6only == 0);
    CHECK(fr_game_socket == s);
    CHECK(bind(s, (struct sockaddr *)&any, sizeof(any)) == SOCKET_ERROR); /* failed rebind retains quarantine ownership */
    SOCKET second = socket(AF_INET6, SOCK_DGRAM, IPPROTO_UDP);
    CHECK(bind(second, (struct sockaddr *)&any, sizeof(any)) == 0);
    struct sockaddr_in6 target = any;
    target.sin6_addr.s6_addr[15] = 1;
    target.sin6_port = htons(9);
    char pending_byte;
    WSABUF pending_buffer = {1, &pending_byte};
    WSAOVERLAPPED pending = {0};
    pending.hEvent = WSACreateEvent();
    DWORD pending_count = 0, pending_flags = 0;
    CHECK(fr_wsa_recvfrom(s, &pending_buffer, 1, &pending_count, &pending_flags, NULL, NULL, &pending, NULL) ==
          SOCKET_ERROR && WSAGetLastError() == WSA_IO_PENDING);
    test_network_allowed = 0;
    azimuth_freeroam_suspend();
    CHECK(WaitForSingleObject(pending.hEvent, 2000) == WAIT_OBJECT_0);
    CHECK(!WSAGetOverlappedResult(s, &pending, &pending_count, FALSE, &pending_flags) &&
          WSAGetLastError() == WSA_OPERATION_ABORTED);
    WSACloseEvent(pending.hEvent);
    CHECK(sendto(s, "x", 1, 0, (struct sockaddr *)&target, sizeof(target)) == SOCKET_ERROR &&
          WSAGetLastError() == WSAENETDOWN);
    CHECK(sendto(second, "x", 1, 0, (struct sockaddr *)&target, sizeof(target)) == SOCKET_ERROR &&
          WSAGetLastError() == WSAENETDOWN);
    char byte;
    CHECK(recvfrom(s, &byte, 1, 0, NULL, NULL) == SOCKET_ERROR && WSAGetLastError() == WSAENETDOWN);
    WSABUF buffer = {1, &byte};
    DWORD count = 0, flags = 0;
    CHECK(fr_wsa_sendto(s, &buffer, 1, &count, 0, &target, sizeof(target), NULL, NULL) == SOCKET_ERROR);
    CHECK(fr_wsa_recvfrom(s, &buffer, 1, &count, &flags, NULL, NULL, NULL, NULL) == SOCKET_ERROR);
    CHECK(fr_send(s, "x", 1, 0) == SOCKET_ERROR);
    CHECK(fr_recv(s, &byte, 1, 0) == SOCKET_ERROR);
    CHECK(fr_wsa_send(s, &buffer, 1, &count, 0, NULL, NULL) == SOCKET_ERROR);
    CHECK(fr_wsa_recv(s, &buffer, 1, &count, &flags, NULL, NULL) == SOCKET_ERROR);
    SOCKET late = socket(AF_INET6, SOCK_DGRAM, IPPROTO_UDP);
    CHECK(bind(late, (struct sockaddr *)&any, sizeof(any)) == SOCKET_ERROR && WSAGetLastError() == WSAENETDOWN);
    void *operation = (void *)1;
    CHECK(fr_template_create(NULL, NULL, 0, &operation) == E_ACCESSDENIED && operation == NULL);
    closesocket(second);
    closesocket(late);
    closesocket(s);
    CHECK(fr_game_socket == 0);
    WSACleanup();
}

/* T32: no hook lock is held across a ws2_32 call. A receive blocked on a socket (blocking
   recvfrom, or a WSARecvFrom left pending) must not keep a close, bind or the quarantine of any
   socket waiting; the close ends it with an error. (A socket made without the overlapped attribute
   is not used: Windows itself serializes its close behind a blocked receive, hook or not.) */
typedef struct {
    SOCKET s;
    int overlapped;
    volatile LONG result, error, done;
} RaceRecv;

static DWORD WINAPI race_recv(void *argument) {
    RaceRecv *r = argument;
    char byte;
    WSABUF buffer = {1, &byte};
    DWORD count = 0, flags = 0;
    WSAOVERLAPPED overlapped = {0};
    overlapped.hEvent = WSACreateEvent();
    struct sockaddr_in6 from;
    int from_size = sizeof(from);
    r->result = r->overlapped ? fr_wsa_recvfrom(r->s, &buffer, 1, &count, &flags, &from, &from_size, &overlapped, NULL)
                              : fr_recvfrom(r->s, &byte, 1, 0, &from, &from_size);
    r->error = WSAGetLastError();
    if (r->result == SOCKET_ERROR && r->error == WSA_IO_PENDING) {
        /* registered rather than blocked: it ends when the socket closes (its OVERLAPPED stays alive) */
        r->result = WSAGetOverlappedResult(r->s, &overlapped, &count, TRUE, &flags) ? 0 : SOCKET_ERROR;
        r->error = WSAGetLastError();
    }
    WSACloseEvent(overlapped.hEvent);
    InterlockedExchange(&r->done, 1);
    return 0;
}

typedef struct {
    SOCKET s;
    volatile LONG result;
} RaceClose;
static DWORD WINAPI race_close(void *argument) {
    RaceClose *c = argument;
    c->result = fr_close(c->s);
    return 0;
}

/* Proton's shape (T32): a WSARecvFrom with an OVERLAPPED that blocks until data or the close,
   stood in for by a plain blocking receive. Under the old lock it held fr_socket_lock. */
static FrWsaRecvFromFn race_saved_wsa_recvfrom;
static int WINAPI race_blocking_wsa_recvfrom(UINT_PTR s, void *buffers, DWORD count, DWORD *received, DWORD *flags,
                                            void *from, int *from_size, void *overlapped, void *completion) {
    (void)count; (void)flags; (void)overlapped; (void)completion;
    WSABUF *b = buffers;
    int n = fr_real_recvfrom(s, b->buf, (int)b->len, 0, from, from_size);
    if (received && n >= 0) *received = (DWORD)n;
    return n < 0 ? SOCKET_ERROR : 0;
}

static SOCKET race_socket(int overlapped_attribute) {
    SOCKET s = WSASocketW(AF_INET6, SOCK_DGRAM, IPPROTO_UDP, NULL, 0, overlapped_attribute ? WSA_FLAG_OVERLAPPED : 0);
    struct sockaddr_in6 any;
    memset(&any, 0, sizeof(any));
    any.sin6_family = AF_INET6;
    any.sin6_addr.s6_addr[15] = 1; /* [::1]: nothing sends to it */
    if (s == INVALID_SOCKET || fr_bind(s, &any, sizeof(any)) != 0) return INVALID_SOCKET;
    return s;
}

static int race_in_table(SOCKET s) {
    for (unsigned i = 0; i < FR_SOCKET_LIMIT; ++i) {
        if (fr_bound_sockets[i].socket == s || fr_bound_sockets[i].busy || fr_bound_sockets[i].pending) return 1;
    }
    return 0;
}

static void test_socket_races(void) {
    WSADATA data;
    CHECK(WSAStartup(MAKEWORD(2, 2), &data) == 0);
    CHECK(fr_load_ws2());
    race_saved_wsa_recvfrom = fr_real_wsa_recvfrom;
    fr_real_wsa_recvfrom = race_blocking_wsa_recvfrom;
    int closed_fast = 0, recv_failed = 0, table_clean = 0, blocked = 0;
    unsigned slowest = 0;
    for (int i = 0; i < 100; ++i) {
        RaceRecv r = {race_socket(1), i & 1, 0, 0, 0};
        if (r.s == INVALID_SOCKET) break;
        HANDLE reader = CreateThread(NULL, 0, race_recv, &r, 0, NULL);
        Sleep(i < 4 ? 50 : 5); /* the reader is in the receive (it blocks: nothing comes) */
        blocked += !r.done;
        RaceClose c = {r.s, -1};
        ULONGLONG t0 = GetTickCount64();
        HANDLE closer = CreateThread(NULL, 0, race_close, &c, 0, NULL);
        int close_ended = WaitForSingleObject(closer, 2000) == WAIT_OBJECT_0;
        unsigned took = (unsigned)(GetTickCount64() - t0);
        if (took > slowest) slowest = took;
        closed_fast += close_ended && c.result == 0 && took < 1000;
        int recv_ended = WaitForSingleObject(reader, 2000) == WAIT_OBJECT_0;
        recv_failed += recv_ended && r.result == SOCKET_ERROR;
        table_clean += !race_in_table(r.s);
        if (!close_ended || !recv_ended) {
            fprintf(stderr, "  race %d: close %s, receive %s (deadlock)\n", i, close_ended ? "ended" : "hung",
                    recv_ended ? "ended" : "hung");
            break; /* a hung thread holds the old lock: stop here */
        }
        CloseHandle(closer);
        CloseHandle(reader);
    }
    fprintf(stderr, "  100 blocked receives closed: %d prompt (slowest %u ms), %d failed, %d of them still blocked at the close\n",
            closed_fast, slowest, recv_failed, blocked);
    CHECK(closed_fast == 100);
    CHECK(recv_failed == 100);
    CHECK(table_clean == 100);
    CHECK(blocked >= 90);

    /* one socket's blocked receive never serializes another's bind, close or quarantine */
    RaceRecv r = {race_socket(1), 1, 0, 0, 0};
    HANDLE reader = CreateThread(NULL, 0, race_recv, &r, 0, NULL);
    Sleep(50);
    ULONGLONG t0 = GetTickCount64();
    SOCKET other = race_socket(1), third = race_socket(1);
    CHECK(other != INVALID_SOCKET && third != INVALID_SOCKET);
    CHECK(fr_close(other) == 0);
    unsigned took = (unsigned)(GetTickCount64() - t0);
    fprintf(stderr, "  bind, bind and close beside a blocked receive: %u ms\n", took);
    CHECK(took < 500 && !r.done);
    /* the quarantine beside it, then the close of the blocked socket while the quarantine owns
       nothing more: both prompt, the receive ends */
    t0 = GetTickCount64();
    azimuth_freeroam_suspend();
    took = (unsigned)(GetTickCount64() - t0);
    fprintf(stderr, "  the quarantine beside a blocked receive: %u ms\n", took);
    CHECK(took < 500);
    t0 = GetTickCount64();
    CHECK(fr_close(r.s) == 0 && fr_close(third) == 0);
    CHECK(WaitForSingleObject(reader, 2000) == WAIT_OBJECT_0 && r.result == SOCKET_ERROR);
    fprintf(stderr, "  then its close: the receive ended in %u ms\n", (unsigned)(GetTickCount64() - t0));
    CloseHandle(reader);
    fr_real_wsa_recvfrom = race_saved_wsa_recvfrom;

    /* the quarantine racing closes: never a close lost, never a slot left busy */
    int clean = 0;
    for (int i = 0; i < 100; ++i) {
        fr_quarantined = 0;
        SOCKET s = race_socket(1);
        RaceClose c = {s, -1};
        HANDLE closer = CreateThread(NULL, 0, race_close, &c, 0, NULL);
        azimuth_freeroam_suspend();
        WaitForSingleObject(closer, 2000);
        CloseHandle(closer);
        clean += c.result == 0 && !race_in_table(s);
    }
    fprintf(stderr, "  100 quarantines racing a close: %d clean\n", clean);
    CHECK(clean == 100);
    /* a bind that ends after the quarantine is shut and refused */
    fr_quarantined = 0;
    SOCKET late = race_socket(1);
    fr_quarantined = 1;
    struct sockaddr_in6 any;
    memset(&any, 0, sizeof(any));
    any.sin6_family = AF_INET6;
    SOCKET refused = WSASocketW(AF_INET6, SOCK_DGRAM, IPPROTO_UDP, NULL, 0, WSA_FLAG_OVERLAPPED);
    CHECK(fr_bind(refused, &any, sizeof(any)) == SOCKET_ERROR && WSAGetLastError() == WSAENETDOWN);
    CHECK(fr_close(late) == 0 && fr_close(refused) == 0);
    fr_quarantined = 0;
    for (unsigned i = 0; i < FR_SOCKET_LIMIT; ++i) CHECK(!fr_bound_sockets[i].socket && !fr_bound_sockets[i].busy);
    fr_game_socket = 0;
}

/* ------------------------------------------------------ W7b GameSessionReady */
/* The game's delegate: Invoke at slot 3 (sender, args) reads args slot 6 as the game's 0x140bd64e0 does. */
typedef struct {
    void *const *lpVtbl;
    LONG references;
    unsigned invoked;
    void *sender, *args;
    wchar_t got[3][130];
    HRESULT answer, slot6;
} FakeDelegate;
static ULONG STDMETHODCALLTYPE delegate_add_ref(FakeDelegate *self) { return (ULONG)InterlockedIncrement(&self->references); }
static ULONG STDMETHODCALLTYPE delegate_release(FakeDelegate *self) { return (ULONG)InterlockedDecrement(&self->references); }
static HRESULT STDMETHODCALLTYPE delegate_query(FakeDelegate *self, REFIID iid, void **out) {
    (void)iid;
    delegate_add_ref(self);
    *out = self;
    return S_OK;
}
static void *test_remove_during_invoke; /* the statics whose remove_ (17) the game calls from inside its handler */
static HRESULT party_slot(void *statics, unsigned slot, uintptr_t a, uintptr_t b);
static HRESULT STDMETHODCALLTYPE delegate_invoke(FakeDelegate *self, void *sender, void *args) {
    ++self->invoked;
    if (test_remove_during_invoke) party_slot(test_remove_during_invoke, 17, (uintptr_t)TEST_TOKEN, 0);
    self->sender = sender;
    self->args = args;
    void *asked = 0;
    static const GUID some = {0x12345678, 0x1234, 0x5678, {1, 2, 3, 4, 5, 6, 7, 8}};
    CHECK(((HRESULT(STDMETHODCALLTYPE *)(void *, REFIID, void **))SLOT(args, 0))(args, &some, &asked) == S_OK && asked == args);
    RELEASE(asked);
    void *reference = 0;
    memset(self->got, 0, sizeof(self->got));
    self->slot6 = ((HRESULT(STDMETHODCALLTYPE *)(void *, void **))SLOT(args, 6))(args, &reference);
    if (reference) { /* the getters, as 0x140bc3310 reads them (lobby spec 11.9): 6 name, 7 scid, 8 template */
        for (unsigned i = 0; i < 3; ++i) {
            void *text = 0;
            if (SUCCEEDED(((HRESULT(STDMETHODCALLTYPE *)(void *, void **))SLOT(reference, 6 + i))(reference, &text))) {
                fr_hstring(text, self->got[i], 130);
            }
        }
        RELEASE(reference);
    }
    return self->answer;
}
static void *const fake_delegate_vtable[4] = {(void *)delegate_query, (void *)delegate_add_ref, (void *)delegate_release,
                                              (void *)delegate_invoke};

static HRESULT party_slot(void *statics, unsigned slot, uintptr_t a, uintptr_t b) {
    uintptr_t args[6] = {a, b, 0, 0, 0, 0};
    return call_slot(statics, slot, args);
}

static void test_session_ready(void) {
    const FiGameProfile *fm5 = fi_game_profile_lookup(0x53d8d1f2u, 0x279d000u);
    CHECK(fm5 && fm5->party_session_ready);
    FakeDelegate delegate = {fake_delegate_vtable, 1, 0, 0, 0, {{0}}, S_OK, S_OK};
    unsigned hresult = 1;

    /* FH2 (nothing selected): slot 16 is only observed, nothing is kept or fired */
    observe_reset();
    Recorder *inner = recorder_new();
    void *statics = inner;
    CHECK(azimuth_freeroam_filter(L"Windows.Xbox.Multiplayer.Party", &fr_iid_party_statics, &statics));
    unsigned long long token = 0;
    inner->out_at = 2;
    inner->out_token = 1;
    inner->answer = S_OK;
    CHECK(party_slot(statics, 16, (uintptr_t)&delegate, (uintptr_t)&token) == S_OK);
    CHECK(inner->slot == 16 && token == TEST_TOKEN && delegate.references == 1);
    CHECK(log_count("observed IPartyStatics(e6110c4c).16 #1 -> 0x00000000, out token set.") == 1);
    CHECK(log_count("delegate kept") == 0);
    CHECK(fi_party_session_ready("s", "t", "n", &hresult) == FI_SESSION_READY_NO_DELEGATE && hresult == S_OK);
    CHECK(delegate.invoked == 0 && log_count("the hook's own reference") == 0);

    /* FM5: the add_ goes to Azimuth (its token) and the delegate is kept, one reference */
    fi_game_selected = fm5;
    observe_reset();
    CHECK(fi_party_session_ready("s", "t", "n", &hresult) == FI_SESSION_READY_NO_DELEGATE);
    CHECK(log_count("no delegate is kept") == 1);
    token = 0;
    CHECK(party_slot(statics, 16, (uintptr_t)&delegate, (uintptr_t)&token) == S_OK);
    CHECK(inner->slot == 16 && token == TEST_TOKEN && delegate.references == 2);
    CHECK(log_count("forwarded (W7b: GameSessionReady add_, its delegate is kept): IPartyStatics(e6110c4c).16 #1 -> 0x00000000, "
                    "out token set.") == 1);
    CHECK(log_count("delegate kept from IPartyStatics.16 (Azimuth's add_ 0x00000000, token set).") == 1);
    /* a second add_ replaces it (one reference kept, never two) */
    CHECK(party_slot(statics, 16, (uintptr_t)&delegate, (uintptr_t)&token) == S_OK);
    CHECK(delegate.references == 2 && log_count("it replaces the one kept before") == 1);

    /* SessionReady (fm5-11): the args hand out the hook's own reference of name/scid/template, the delegate invoked with
       sender NULL */
    observe_reset();
    hresult = 1;
    CHECK(fi_party_session_ready("a72e0e3d-ce31-4ae0-89b8-741c625ab197", "defaultTemplate_qos", "6a1b2c3d-0000-4000-8000-000000000001",
                                 &hresult) == FI_SESSION_READY_INVOKED);
    CHECK(hresult == S_OK);
    CHECK(delegate.invoked == 1 && delegate.sender == 0 && delegate.args && delegate.slot6 == S_OK);
    CHECK(!wcscmp(delegate.got[0], L"6a1b2c3d-0000-4000-8000-000000000001"));
    CHECK(!wcscmp(delegate.got[1], L"a72e0e3d-ce31-4ae0-89b8-741c625ab197"));
    CHECK(!wcscmp(delegate.got[2], L"defaultTemplate_qos"));
    CHECK(delegate.references == 2); /* only the kept one is left */
    CHECK(log_count("the launcher's SessionReady for session 6a1b2c3d-0000-4000-8000-000000000001 (template defaultTemplate_qos), "
                    "on thread ") == 1);
    CHECK(log_count("the hook's own reference reads back: slot 6 session name, slot 7 scid, slot 8 template.") == 1);
    CHECK(log_count("(fallback): no game image is selected.") == 1);
    CHECK(log_count("args QueryInterface {12345678-1234-5678-0102-030405060708} answered with the args object.") == 1);
    CHECK(log_count("the game read args slot 6 (get_GameSession)") == 1);
    CHECK(log_count("Invoke(delegate, sender NULL, args 0x") == 1);
    CHECK(log_count("Invoke returned 0x00000000;") == 1);

    /* the game's failure is answered as such */
    delegate.answer = (HRESULT)0x80004005L;
    CHECK(fi_party_session_ready("s", "t", "n", &hresult) == FI_SESSION_READY_FAILED && hresult == 0x80004005u);
    delegate.answer = S_OK;
    CHECK(delegate.references == 2);

    /* remove_ (slot 17) of another token keeps it; of its own token releases it */
    observe_reset();
    inner->out_at = 0;
    CHECK(party_slot(statics, 17, 0x99, 0) == S_OK && inner->slot == 17);
    CHECK(delegate.references == 2 && log_count("named another token; the kept delegate stays.") == 1);
    CHECK(party_slot(statics, 17, (uintptr_t)TEST_TOKEN, 0) == S_OK);
    CHECK(delegate.references == 1 && log_count("it is no longer kept.") == 1);
    CHECK(fi_party_session_ready("s", "t", "n", &hresult) == FI_SESSION_READY_NO_DELEGATE);
    /* a remove_ of its token while it is fired (the kept reference is borrowed, W-13): it is let go after, never put back */
    inner->out_at = 2;
    CHECK(party_slot(statics, 16, (uintptr_t)&delegate, (uintptr_t)&token) == S_OK && delegate.references == 2);
    inner->out_at = 0;
    log_clear();
    test_remove_during_invoke = statics;
    CHECK(fi_party_session_ready("s", "t", "n", &hresult) == FI_SESSION_READY_INVOKED);
    test_remove_during_invoke = 0;
    CHECK(delegate.references == 1 && log_count("removed or replaced while it was fired") == 1);
    CHECK(fi_party_session_ready("s", "t", "n", &hresult) == FI_SESSION_READY_NO_DELEGATE);
    fi_game_selected = 0;
    RELEASE(statics);
}

/* fm5-9: a handler whose QueryInterface is in the mapped game image is kept, one with a wild pointer is not. */
static void test_ready_handler_image(void) {
    unsigned char *image = calloc(1, 4096);
    void *vt = 0, *qi = 0;
    void *in_image[3] = {image + 0x100, 0, 0};
    struct { void **lpVtbl; } kept = {in_image};
    CHECK(fr_ready_handler(&kept, image, 4096, &vt, &qi) == 1);
    CHECK(vt == (void *)in_image && qi == image + 0x100);
    void *wild[3] = {(void *)(uintptr_t)0x1234, 0, 0};
    struct { void **lpVtbl; } stray = {wild};
    CHECK(fr_ready_handler(&stray, image, 4096, &vt, &qi) == 0);
    void *past_end[3] = {image + 4096, 0, 0};
    struct { void **lpVtbl; } after = {past_end};
    CHECK(fr_ready_handler(&after, image, 4096, &vt, &qi) == 0);
    void *empty[3] = {0, 0, 0};
    struct { void **lpVtbl; } nothing = {empty};
    CHECK(fr_ready_handler(&nothing, image, 4096, &vt, &qi) == 0);
    struct { void **lpVtbl; } no_vtable = {0};
    CHECK(fr_ready_handler(&no_vtable, image, 4096, &vt, &qi) == 0);
    CHECK(fr_ready_handler(0, image, 4096, &vt, &qi) == 0 && !vt && !qi);
    /* this program's own code is a loaded module's: kept, with no game image at all (as before) */
    void *module_code[3] = {(void *)fake_query, 0, 0};
    struct { void **lpVtbl; } module = {module_code};
    CHECK(fr_ready_handler(&module, 0, 0, &vt, &qi) == 2);
    free(image);
}

/* fm5-10: the game's WindowsCreateString as this program stands in for it, counted. T3 (fm5-11): it is Azimuth's (0x14017f370),
   the FSH2 layout, so it makes the same strings as Azimuth's maker. */
static unsigned test_creates;
static HRESULT WINAPI test_create_string(const wchar_t *text, unsigned length, void **out) {
    ++test_creates;
    CHECK(length == wcslen(text));
    return azimuth_net_make_hstring(text, out);
}
/* fm5-12: the game's WindowsDeleteString as this program stands in for it, counted (it frees nothing). */
static unsigned test_deletes;
static HRESULT WINAPI test_delete_string(void *text) {
    CHECK(text != 0);
    ++test_deletes;
    return S_OK;
}
static HRESULT WINAPI test_create_string_fails(const wchar_t *text, unsigned length, void **out) {
    (void)text, (void)length, (void)out;
    return E_OUTOFMEMORY;
}

/* fm5-10: the IAT slot's pointer is taken only when it is code of the image or of a loaded module. */
static void test_ready_creator(void) {
    unsigned char *image = calloc(1, 4096);
    void *slot = (void *)1;
    int where = 9;
    /* null: no image, no RVA, an empty slot */
    CHECK(!fr_ready_creator(0, 4096, 0x100, &slot, &where) && !slot && !where);
    CHECK(!fr_ready_creator(image, 4096, 0, &slot, &where) && !slot && !where);
    CHECK(!fr_ready_creator(image, 4096, 0x100, &slot, &where) && !slot && !where);
    /* a wild pointer is refused, and so is a slot past the image's end */
    *(void **)(image + 0x100) = (void *)(uintptr_t)0x1234;
    CHECK(!fr_ready_creator(image, 4096, 0x100, &slot, &where) && slot == (void *)(uintptr_t)0x1234 && !where);
    CHECK(!fr_ready_creator(image, 4096, 4096 - 4, &slot, &where) && !slot);
    CHECK(!fr_ready_creator(image, 4096, 0xfffffff8u, &slot, &where) && !slot);
    /* a function of this program (a loaded module) is taken, and so is code inside the image */
    *(void **)(image + 0x100) = (void *)(uintptr_t)test_create_string;
    CHECK(fr_ready_creator(image, 4096, 0x100, &slot, &where) == test_create_string && where == 2);
    *(void **)(image + 0x100) = image + 0x800;
    CHECK(fr_ready_creator(image, 4096, 0x100, &slot, &where) == (FrCreateStringFn)(uintptr_t)(image + 0x800) && where == 1);
    /* fr_ready_string: the game's function, or Azimuth's maker without one */
    void *text = 0;
    wchar_t got[130];
    unsigned before = test_creates;
    CHECK(fr_ready_string(test_create_string, L"abc", &text) == S_OK && test_creates == before + 1);
    CHECK(fr_hstring(text, got, 130) == 3 && !wcscmp(got, L"abc"));
    CHECK(fr_ready_string(0, L"de", &text) == S_OK && test_creates == before + 1);
    CHECK(fr_hstring(text, got, 130) == 2 && !wcscmp(got, L"de"));
    CHECK(fr_ready_string(0, L"x", 0) == E_POINTER);
    free(image);
}

/* The Azimuth build the network layer found (winrt_com.h; net.c's, not linked here): freeroam_ready.c's delete scan reads
   its signature (W11: offsets.c, the same bytes in every build). */
const AzimuthOffsets *net_offsets;
static const unsigned char test_delete_signature[] = {0x48, 0x85, 0xc9, 0x74, 0x00, 0x81, 0x39, 0x46, 0x53, 0x48, 0x32};

/* fm5-12: Azimuth's HSTRING delete is found from its create by the delete's first instructions, and never guessed. */
static void test_ready_deleter(void) {
    AzimuthOffsets azimuth;
    memset(&azimuth, 0, sizeof(azimuth));
    azimuth.hstring_delete_signature = test_delete_signature;
    azimuth.hstring_delete_signature_size = sizeof(test_delete_signature);
    azimuth.hstring_delete_any = 4;
    azimuth.hstring_delete_scan = 0x300;
    unsigned char *code = calloc(1, 0x1000 + 0x400);
    static const unsigned char delete_head[] = {0x40, 0x53, 0x48, 0x83, 0xec, 0x50, 0x48, 0x85, 0xc9, 0x74, 0x31, 0x81, 0x39,
                                                0x46, 0x53, 0x48, 0x32};
    CHECK(!fr_ready_deleter(0, &azimuth)); /* no create */
    CHECK(!fr_ready_deleter((FrCreateStringFn)(uintptr_t)code, &azimuth)); /* no signature: zeroes */
    memset(code, 0xcc, 0x30); /* the create, its padding, then the delete at +0xf0 */
    memset(code + 0x30, 0x90, 0xc0);
    memset(code + 0xf0, 0xcc, 0x10);
    memcpy(code + 0x100, delete_head, sizeof(delete_head));
    FrCreateStringFn create = (FrCreateStringFn)(uintptr_t)code;
    CHECK(fr_ready_deleter(create, &azimuth) == (FrDeleteStringFn)(uintptr_t)(code + 0x100));
    CHECK(!fr_ready_deleter(create, 0)); /* no Azimuth build known: no scan */
    code[0x100 + 10] = 0x20; /* a different jump distance is the same function */
    CHECK(fr_ready_deleter(create, &azimuth) == (FrDeleteStringFn)(uintptr_t)(code + 0x100));
    code[0x100 + 9] = 0x75; /* another opcode is not the delete */
    CHECK(!fr_ready_deleter(create, &azimuth));
    code[0x100 + 9] = 0x74;
    memset(code + 0xf0, 0x90, 0x10); /* no padding before it: not a function start, refused */
    CHECK(!fr_ready_deleter(create, &azimuth));
    fr_ready_free_string(create, 0); /* nothing to free, nothing called */
    fr_ready_free_string(0, code);
    free(code);
}

/* fm5-10, fm5-11: the hook's own reference, slots 6, 7, 8 (lobby spec 11.9), refcounted. */
static void test_ready_own_reference(void) {
    wchar_t parts[3][FI_SESSION_READY_PART + 1] = {L"name-1", L"scid-2", L"template-3"};
    FrCom *own = fr_ready_own_reference(test_create_string, (const wchar_t(*)[FI_SESSION_READY_PART + 1])parts);
    CHECK(own && ((FrReadyReference *)own)->references == 1);
    if (!own) return;
    const wchar_t *expected[3] = {L"name-1", L"scid-2", L"template-3"};
    unsigned before = test_creates;
    for (unsigned i = 0; i < 3; ++i) {
        void *text = 0;
        wchar_t got[130];
        CHECK(((HRESULT(STDMETHODCALLTYPE *)(void *, void **))SLOT(own, 6 + i))(own, &text) == S_OK);
        CHECK(fr_hstring(text, got, 130) == wcslen(expected[i]) && !wcscmp(got, expected[i]));
        CHECK(((HRESULT(STDMETHODCALLTYPE *)(void *, void **))SLOT(own, 6 + i))(own, 0) == E_POINTER);
    }
    CHECK(test_creates == before + 3); /* a new HSTRING per call, made by the game's function */
    CHECK(((HRESULT(STDMETHODCALLTYPE *)(void *))SLOT(own, 9))(own) == FR_E_NOTIMPL);
    /* QueryInterface: IUnknown, IInspectable and an unknown IID are this object (AddRef'd); IMarshal is refused */
    static const GUID marshal = {0x00000003, 0, 0, {0xc0, 0, 0, 0, 0, 0, 0, 0x46}};
    static const GUID other = {0x87654321, 0x4321, 0x8765, {8, 7, 6, 5, 4, 3, 2, 1}};
    void *asked = (void *)1;
    log_clear();
    CHECK(own->lpVtbl->QueryInterface(own, &fr_iid_unknown, &asked) == S_OK && asked == own);
    CHECK(own->lpVtbl->QueryInterface(own, &fr_iid_inspectable, &asked) == S_OK && asked == own);
    CHECK(own->lpVtbl->QueryInterface(own, &other, &asked) == S_OK && asked == own);
    CHECK(((FrReadyReference *)own)->references == 4);
    CHECK(log_count("own reference QueryInterface {87654321-4321-8765-0807-060504030201} answered") == 1);
    CHECK(own->lpVtbl->QueryInterface(own, &marshal, &asked) == E_NOINTERFACE && !asked);
    CHECK(own->lpVtbl->QueryInterface(own, &other, 0) == E_POINTER);
    CHECK(own->lpVtbl->AddRef(own) == 5);
    for (ULONG left = 4; left > 0; --left) CHECK(own->lpVtbl->Release(own) == left);
    CHECK(own->lpVtbl->Release(own) == 0); /* the last one frees it */
}

/* fm5-10, fm5-11: SessionReady with the game's WindowsCreateString in the row's IAT slot, and the fallbacks. */
static void test_session_ready_strings(void) {
    const FiGameProfile *fm5 = fi_game_profile_lookup(0x53d8d1f2u, 0x279d000u);
    FiGameProfile row = *fm5;
    unsigned char *image = calloc(1, 4096);
    row.image_size = 4096;
    row.hstring_create_rva = 0x100;
    row.hstring_delete_iat_rva = 0x180; /* fm5-12 */
    *(void **)(image + 0x100) = (void *)(uintptr_t)test_create_string;
    *(void **)(image + 0x180) = (void *)(uintptr_t)test_delete_string;
    fi_game_selected = &row;
    fi_game_selected_image = image;
    FakeDelegate delegate = {fake_delegate_vtable, 1, 0, 0, 0, {{0}}, S_OK, S_OK};
    unsigned hresult = 1;
    observe_reset();
    Recorder *inner = recorder_new();
    void *statics = inner;
    CHECK(azimuth_freeroam_filter(L"Windows.Xbox.Multiplayer.Party", &fr_iid_party_statics, &statics));
    unsigned long long token = 0;
    inner->out_at = 2;
    inner->out_token = 1;
    inner->answer = S_OK;
    CHECK(party_slot(statics, 16, (uintptr_t)&delegate, (uintptr_t)&token) == S_OK && delegate.references == 2);
    inner->out_at = 0;
    const char *scid = "a72e0e3d-ce31-4ae0-89b8-741c625ab197", *template_name = "defaultTemplate_qos",
               *name = "6a1b2c3d-0000-4000-8000-000000000001";

    /* the game's function makes the strings; the args hand out the hook's own reference (fm5-11, always) */
    log_clear();
    test_creates = 0;
    CHECK(fi_party_session_ready(scid, template_name, name, &hresult) == FI_SESSION_READY_INVOKED && hresult == S_OK);
    CHECK(log_count("strings by the game's WindowsCreateString 0x") == 1);
    CHECK(log_count("(its IAT slot at image RVA 0x00000100, in a loaded module).") == 1);
    CHECK(log_count("factory") == 0 && log_count("Azimuth's reference") == 0);
    CHECK(log_count("the hook's own reference slot 6 SessionName -> 0x00000000, text \"6a1b2c3d-0000-4000-8000-000000000001\".") == 1);
    CHECK(log_count("the hook's own reference slot 7 ServiceConfigurationId -> 0x00000000, text "
                    "\"a72e0e3d-ce31-4ae0-89b8-741c625ab197\".") == 1);
    CHECK(log_count("the hook's own reference slot 8 SessionTemplateName -> 0x00000000, text \"defaultTemplate_qos\".") == 1);
    CHECK(log_count("the hook's own reference reads back: slot 6 session name, slot 7 scid, slot 8 template.") == 1);
    CHECK(log_count("the game read args slot 6") == 1);
    CHECK(!wcscmp(delegate.got[0], L"6a1b2c3d-0000-4000-8000-000000000001"));
    CHECK(!wcscmp(delegate.got[1], L"a72e0e3d-ce31-4ae0-89b8-741c625ab197"));
    CHECK(!wcscmp(delegate.got[2], L"defaultTemplate_qos"));
    CHECK(test_creates == 7); /* 1 probe, 3 read back, 3 read by the game */
    CHECK(test_deletes == 4); /* the probe and the 3 read back, by the row's delete; the game's 3 are the game's */
    CHECK(log_count("HSTRINGs are freed by 0x") == 1 && log_count("found by the row's IAT slot.") == 1);
    CHECK(delegate.references == 2);

    /* a wild pointer in the slot: Azimuth's maker, said why */
    log_clear();
    test_creates = 0;
    *(void **)(image + 0x100) = (void *)(uintptr_t)0x1234;
    CHECK(fi_party_session_ready(scid, template_name, name, &hresult) == FI_SESSION_READY_INVOKED);
    CHECK(test_creates == 0);
    CHECK(log_count("strings by Azimuth's HSTRING maker (fallback): the IAT slot at image RVA 0x00000100 holds "
                    "0x0000000000001234, not code of the game image or a loaded module.") == 1);
    CHECK(log_count("the hook's own reference reads back: slot 6 session name, slot 7 scid, slot 8 template.") == 1);
    CHECK(!wcscmp(delegate.got[2], L"defaultTemplate_qos"));
    /* the game's function failing: Azimuth's maker */
    log_clear();
    *(void **)(image + 0x100) = (void *)(uintptr_t)test_create_string_fails;
    CHECK(fi_party_session_ready(scid, template_name, name, &hresult) == FI_SESSION_READY_INVOKED);
    CHECK(log_count(" answered 0x8007000e.") == 1);
    CHECK(!wcscmp(delegate.got[0], L"6a1b2c3d-0000-4000-8000-000000000001"));
    /* a row without the RVA */
    log_clear();
    row.hstring_create_rva = 0;
    CHECK(fi_party_session_ready(scid, template_name, name, &hresult) == FI_SESSION_READY_INVOKED);
    CHECK(log_count("(fallback): this game's row has no hstring_create_rva.") == 1);

    CHECK(party_slot(statics, 17, (uintptr_t)TEST_TOKEN, 0) == S_OK && delegate.references == 1);
    fi_game_selected = 0;
    fi_game_selected_image = 0;
    RELEASE(statics);
    free(image);
}

int main(void) {
    fr_enabled = 1;
    fr_sockets_state = 2; /* the COM tests run before the Winsock one */
    fr_base64_encode("fh2inf:local", fr_local_base64, 48);
    test_addresses();
    test_association();
    test_qos();
    test_party();
    test_observation();
    test_session_ready();
    test_ready_handler_image();
    test_ready_creator();
    test_ready_deleter();
    test_ready_own_reference();
    test_session_ready_strings();
    CHECK(fake_alive == 0);
    if (fake_alive) fprintf(stderr, "  %ld fake objects still alive\n", fake_alive);
    test_socket_races();
    test_sockets();
    printf(failures ? "freeroam_test: %d FAILED\n" : "freeroam_test: all ok\n", failures);
    return failures ? 1 : 0;
}
