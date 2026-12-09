/* The fake RTA websocket (the FH3 list W7): src/forzamp/rta.h's pure frame parse and reply, the Uri gate, the profile
   gate, and rta.c's COM objects run end to end on fakes of Azimuth's (a MessageWebSocket factory and sockets, a Uri, DataWriter's
   IDataWriterFactory, the game's delegates). No game, no network. */
#include "../src/forzamp/forzamp.h"
#include "../src/forzamp/rta.h"
#include "../src/core/logging.h"
#include "../src/core/support.h"
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <wchar.h>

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
int memory_read(const void *address, void *output, size_t size) {
    MEMORY_BASIC_INFORMATION info;
    if (!VirtualQuery(address, &info, sizeof(info)) || info.State != MEM_COMMIT || (info.Protect & (PAGE_NOACCESS | PAGE_GUARD))) return 0;
    memcpy(output, address, size);
    return 1;
}
void memory_copy(void *destination, const void *source, size_t size) { memcpy(destination, source, size); }
int memory_equal(const void *left, const void *right, size_t size) { return !memcmp(left, right, size); }
void fi_launch_event(unsigned kind, const char *detail) { (void)kind; (void)detail; }

/* Azimuth's HSTRING layout (what rta.c reads): magic, length, reserved, text */
typedef struct {
    unsigned magic, length;
    unsigned long long reserved;
    const wchar_t *text;
} FakeHstring;
HRESULT azimuth_net_make_hstring(const wchar_t *text, void **out) {
    FakeHstring *h = calloc(1, sizeof(*h));
    h->magic = 0x32485346u;
    h->length = (unsigned)wcslen(text);
    h->text = text;
    *out = h;
    return S_OK;
}

#include "../src/core/sha256.c"
#include "../src/forzamp/rta.c"

/* ---------------------------------------------------------------- the pure half */
#define SUBSCRIBE "[1,%s,\"https://sessiondirectory.xboxlive.com/connections/\"]"
#define CID "0123456789abcdef0123456789abcdef"

static int handle(FiRtaSession *s, const char *frame, char *reply, size_t capacity, size_t *n) {
    return fi_rta_handle(s, frame, strlen(frame), reply, capacity, n);
}

static void test_uri_gate(void) {
    CHECK(fi_rta_uri_is(L"wss://rta.xboxlive.com/connect"));
    CHECK(fi_rta_uri_is(L"WSS://RTA.XBOXLIVE.COM/connect")); /* scheme and host in any case */
    CHECK(!fi_rta_uri_is(0));
    CHECK(!fi_rta_uri_is(L""));
    CHECK(!fi_rta_uri_is(L"wss://rta.xboxlive.com"));
    CHECK(!fi_rta_uri_is(L"wss://rta.xboxlive.com/"));
    CHECK(!fi_rta_uri_is(L"wss://rta.xboxlive.com/connect/"));
    CHECK(!fi_rta_uri_is(L"wss://rta.xboxlive.com/connect?x=1"));
    CHECK(!fi_rta_uri_is(L"wss://rta.xboxlive.com/connect#f"));
    CHECK(!fi_rta_uri_is(L"wss://rta.xboxlive.com/connect "));
    CHECK(!fi_rta_uri_is(L"wss://rta.xboxlive.com/Connect"));
    CHECK(!fi_rta_uri_is(L"wss://rta.xboxlive.com/connectx"));
    CHECK(!fi_rta_uri_is(L"wss://rta.xboxlive.com:443/connect"));
    CHECK(!fi_rta_uri_is(L"ws://rta.xboxlive.com/connect"));
    CHECK(!fi_rta_uri_is(L"https://rta.xboxlive.com/connect"));
    CHECK(!fi_rta_uri_is(L"wss://xrta.xboxlive.com/connect"));
    CHECK(!fi_rta_uri_is(L"wss://rta.xboxlive.com.evil.example/connect"));
    CHECK(!fi_rta_uri_is(L"wss://example.com/connect"));
    CHECK(!fi_rta_uri_is(L"https://sessiondirectory.xboxlive.com/connections/"));
    wchar_t wide[] = {L'w', L's', L's', 0x212a, 0}; /* a character above 127 never folds into ASCII */
    CHECK(!fi_rta_uri_is(wide));
}

static void test_guid_text(void) {
    unsigned char bytes[16];
    char text[FI_RTA_GUID_CAPACITY];
    for (unsigned i = 0; i < 16; ++i) bytes[i] = (unsigned char)i;
    fi_rta_guid_text(bytes, text);
    CHECK(!strcmp(text, "00010203-0405-4607-8809-0a0b0c0d0e0f")); /* version 4 and variant bits set in the text */
    CHECK(bytes[6] == 6 && bytes[8] == 8);                           /* the input is not changed */
    memset(bytes, 0xff, sizeof(bytes));
    fi_rta_guid_text(bytes, text);
    CHECK(!strcmp(text, "ffffffff-ffff-4fff-bfff-ffffffffffff"));
}

static void test_frames(void) {
    FiRtaSession s;
    char reply[FI_RTA_REPLY_MAX], frame[256];
    size_t n = 99;
    fi_rta_session_init(&s, CID);

    /* subscribe to the connections uri: [1,seq,0,subId,{"ConnectionId":...}], subIds from 1 and unique */
    snprintf(frame, sizeof(frame), SUBSCRIBE, "1");
    CHECK(handle(&s, frame, reply, sizeof(reply), &n) == FI_RTA_SUBSCRIBED);
    CHECK(!strcmp(reply, "[1,1,0,1,{\"ConnectionId\":\"" CID "\"}]") && n == strlen(reply));
    snprintf(frame, sizeof(frame), SUBSCRIBE, "2");
    CHECK(handle(&s, frame, reply, sizeof(reply), &n) == FI_RTA_SUBSCRIBED);
    CHECK(!strcmp(reply, "[1,2,0,2,{\"ConnectionId\":\"" CID "\"}]"));
    /* the same ConnectionId every time on one socket; the sequence number comes back digit for digit */
    snprintf(frame, sizeof(frame), SUBSCRIBE, "123456789012");
    CHECK(handle(&s, frame, reply, sizeof(reply), &n) == FI_RTA_SUBSCRIBED);
    CHECK(!strcmp(reply, "[1,123456789012,0,3,{\"ConnectionId\":\"" CID "\"}]"));
    /* cpprestsdk may escape the slashes; white space is allowed anywhere between tokens */
    CHECK(handle(&s, "[1,4,\"https:\\/\\/sessiondirectory.xboxlive.com\\/connections\\/\"]", reply, sizeof(reply), &n) == FI_RTA_SUBSCRIBED);
    CHECK(!strcmp(reply, "[1,4,0,4,{\"ConnectionId\":\"" CID "\"}]"));
    CHECK(handle(&s, " [ 1 , 5 , \"https://sessiondirectory.xboxlive.com/connections/\" ] \r\n", reply, sizeof(reply), &n) == FI_RTA_SUBSCRIBED);
    CHECK(!strcmp(reply, "[1,5,0,5,{\"ConnectionId\":\"" CID "\"}]"));
    CHECK(handle(&s, "[1,6,\"https:\\u002f\\u002fsessiondirectory.xboxlive.com\\u002fconnections\\u002f\"]", reply, sizeof(reply), &n) == FI_RTA_SUBSCRIBED);

    /* another uri (userstats, ...): error 1 with a STRING in element 3 */
    CHECK(handle(&s, "[1,7,\"https://userstats.xboxlive.com/users/xuid(2533274790395904)/scids/abc/stats/Wins\"]", reply, sizeof(reply), &n) ==
          FI_RTA_REFUSED);
    CHECK(!strcmp(reply, "[1,7,1,\"not supported\"]") && n == strlen(reply));
    CHECK(handle(&s, "[1,8,\"https://sessiondirectory.xboxlive.com/connections\"]", reply, sizeof(reply), &n) == FI_RTA_REFUSED); /* no slash */
    CHECK(handle(&s, "[1,9,\"https://sessiondirectory.xboxlive.com/connections/x\"]", reply, sizeof(reply), &n) == FI_RTA_REFUSED);
    CHECK(handle(&s, "[1,10,\"\"]", reply, sizeof(reply), &n) == FI_RTA_REFUSED);
    CHECK(!strcmp(reply, "[1,10,1,\"not supported\"]"));
    CHECK(s.next_subscription == 7); /* refusals took no subscription id */

    /* unsubscribe */
    CHECK(handle(&s, "[2,11,3]", reply, sizeof(reply), &n) == FI_RTA_UNSUBSCRIBED);
    CHECK(!strcmp(reply, "[2,11,0]") && n == strlen(reply));
    CHECK(handle(&s, "[2,12,999]", reply, sizeof(reply), &n) == FI_RTA_UNSUBSCRIBED); /* any id: the game closes its own */
    CHECK(!strcmp(reply, "[2,12,0]"));
    CHECK(s.next_subscription == 7);

    /* two sockets, two sessions: independent counters */
    FiRtaSession t;
    fi_rta_session_init(&t, "other");
    snprintf(frame, sizeof(frame), SUBSCRIBE, "1");
    CHECK(handle(&t, frame, reply, sizeof(reply), &n) == FI_RTA_SUBSCRIBED);
    CHECK(!strcmp(reply, "[1,1,0,1,{\"ConnectionId\":\"other\"}]"));

    /* malformed: no reply, nothing changes */
    static const char *const bad[] = {
        "", " ", "[]", "[1]", "[1,2]", "[1,2,]", "[1,2,3]", "[1,2,null]", "[1,2,{}]", "[1,2,[\"x\"]]", "[2,1,\"x\"]", "[2,1]", "[2,1,-1]",
        "[2,1,1.5]", "[3,1,2]", "[4]", "[0,1,\"u\"]", "[11,1,\"u\"]", "[1,-1,\"u\"]", "[1,1.5,\"u\"]", "[1,1e2,\"u\"]", "[1,01,\"u\"]",
        "[1,1234567890123456789,\"u\"]", "[\"1\",1,\"u\"]", "{\"a\":1}", "not json", "[1,1,\"u\"] x", "[1,1,\"u\"]]", "[1,1,\"u\"",
        "[1,1,\"unterminated]", "[1,1,\"bad\\q\"]", "[1,1,\"bad\\u12\"]", "[1,1,\"bad\\uzzzz\"]", "[1,1,\"u\",4]", "[1,1,\"u\"],", "1,1,\"u\"]",
        "[1 1 \"u\"]", "[1,,\"u\"]", "[1,1,\"tab\there\"]", "[1,1,\"https:"};
    unsigned next = s.next_subscription;
    for (unsigned i = 0; i < sizeof(bad) / sizeof(bad[0]); ++i) {
        n = 77;
        reply[0] = 'x';
        int kind = handle(&s, bad[i], reply, sizeof(reply), &n);
        if (kind != FI_RTA_MALFORMED || n != 0 || reply[0]) printf("  malformed case %u: \"%s\" -> %d, %u, \"%s\"\n", i, bad[i], kind, (unsigned)n, reply);
        CHECK(kind == FI_RTA_MALFORMED && n == 0 && reply[0] == 0);
    }
    CHECK(s.next_subscription == next);
    /* a frame that is not text-terminated, and a null one */
    n = 5;
    CHECK(fi_rta_handle(&s, "[2,1,1]xxxx", 7 /* "[2,1,1]" only */, reply, sizeof(reply), &n) == FI_RTA_UNSUBSCRIBED && !strcmp(reply, "[2,1,0]"));
    CHECK(fi_rta_handle(&s, "[2,1,1]", 6, reply, sizeof(reply), &n) == FI_RTA_MALFORMED && n == 0); /* cut before the bracket */
    CHECK(fi_rta_handle(&s, 0, 0, reply, sizeof(reply), &n) == FI_RTA_MALFORMED && n == 0);
    CHECK(fi_rta_handle(&s, "[2,1,1]", 7, reply, 0, &n) == FI_RTA_MALFORMED && n == 0); /* no room at all */

    /* a reply that does not fit is never written past the buffer */
    struct {
        char reply[24];
        char canary[8];
    } small;
    memset(&small, 'C', sizeof(small));
    snprintf(frame, sizeof(frame), SUBSCRIBE, "1");
    CHECK(fi_rta_handle(&s, frame, strlen(frame), small.reply, sizeof(small.reply), &n) == FI_RTA_MALFORMED && n == 0);
    for (unsigned i = 0; i < sizeof(small.canary); ++i) CHECK(small.canary[i] == 'C');
    /* the largest reply fits FI_RTA_REPLY_MAX: 18 digit seq, 10 digit sub id, a 36 character id */
    fi_rta_session_init(&s, "xxxxxxxx-xxxx-4xxx-yxxx-xxxxxxxxxxxx");
    s.next_subscription = 4000000000u;
    CHECK(handle(&s, "[1,999999999999999999,\"https://sessiondirectory.xboxlive.com/connections/\"]", reply, sizeof(reply), &n) == FI_RTA_SUBSCRIBED);
    CHECK(strstr(reply, ",0,4000000000,{") && n < FI_RTA_REPLY_MAX);
    /* a session's id is cut at 36 characters */
    fi_rta_session_init(&s, "0123456789012345678901234567890123456789");
    CHECK(strlen(s.connection_id) == 36);
}

/* ------------------------------------------------------------ the profile gate */
static void test_profile_gate(void) {
    unsigned with_rta = 0, with_echo = 0;
    for (unsigned i = 0; i < sizeof(fi_game_profiles) / sizeof(fi_game_profiles[0]); ++i) {
        const FiGameProfile *p = &fi_game_profiles[i];
        printf("  row %s: fake_rta %d, qos_echo %d\n", p->name, p->fake_rta, p->qos_echo);
        CHECK(!!p->fake_rta == (p->id == FI_GAME_FH3));
        CHECK(!!p->qos_echo == (p->id == FI_GAME_FH3));
        with_rta += p->fake_rta != 0;
        with_echo += p->qos_echo != 0;
    }
    CHECK(with_rta == 1 && with_echo == 1);
    const FiGameProfile *fh3 = fi_game_profile_lookup(FI_FH3_TIMESTAMP, FI_FH3_IMAGE_SIZE);
    CHECK(fh3 && fh3->id == FI_GAME_FH3 && fh3->fake_rta && fh3->qos_echo);
    CHECK(!fi_game_profile()->fake_rta && !fi_game_profile()->qos_echo); /* nothing selected: FH2 */
}

/* ----------------------------------------------------- fakes of Azimuth's objects */
typedef HRESULT(STDMETHODCALLTYPE *Call)(void *, uintptr_t, uintptr_t, uintptr_t);
#define V(object, slot) (((void *const *)(*(void *const **)(object)))[slot])
#define CALL3(object, slot, a, b, c) ((Call)V(object, slot))((object), (uintptr_t)(a), (uintptr_t)(b), (uintptr_t)(c))
#define E_FAKE_FAILED ((HRESULT)0x80004005L)

/* A fake MessageWebSocket: IInspectable, IMessageWebSocket, IWebSocket, IClosable, one object. */
typedef struct {
    void *const *face[4];
    LONG refs;
    int connects, headers, add_received, add_closed, output_calls, closes, status_closes;
    int control_calls;
    void *received_handler;
} FakeSocket;
static FakeSocket *fake_sockets[8];
static int fake_socket_count, fake_releases;

static FakeSocket *fake_of(void *self) {
    for (int i = 0; i < fake_socket_count; ++i) {
        for (int f = 0; f < 4; ++f)
            if ((void *)&fake_sockets[i]->face[f] == self) return fake_sockets[i];
    }
    return 0;
}
static HRESULT STDMETHODCALLTYPE fk_query(void *self, REFIID iid, void **out) {
    FakeSocket *s = fake_of(self);
    static const GUID unknown = {0, 0, 0, {0xc0, 0, 0, 0, 0, 0, 0, 0x46}};
    int face = -1;
    if (!memcmp(iid, &unknown, 16) || !memcmp(iid, &rta_iid_inspectable, 16)) face = 0;
    else if (!memcmp(iid, &rta_iid_message_websocket, 16)) face = 1;
    else if (!memcmp(iid, &rta_iid_websocket, 16)) face = 2;
    else if (!memcmp(iid, &rta_iid_closable, 16)) face = 3;
    *out = 0;
    if (face < 0) return E_NOINTERFACE;
    ++s->refs;
    *out = &s->face[face];
    return S_OK;
}
static ULONG STDMETHODCALLTYPE fk_add_ref(void *self) { return (ULONG)++fake_of(self)->refs; }
static ULONG STDMETHODCALLTYPE fk_release(void *self) {
    ++fake_releases;
    return (ULONG)--fake_of(self)->refs;
}
static HRESULT STDMETHODCALLTYPE fk_none(void *self) { (void)self; return E_NOTIMPL; }
static HRESULT STDMETHODCALLTYPE fk_inspect(void *self, void *a, void *b) { (void)self; (void)a; (void)b; return S_OK; }
static HRESULT STDMETHODCALLTYPE fk_get_control(void *self, void **out) { ++fake_of(self)->control_calls; *out = (void *)(uintptr_t)0xC0; return S_OK; }
static HRESULT STDMETHODCALLTYPE fk_add_received(void *self, void *handler, long long *token) {
    FakeSocket *s = fake_of(self);
    ++s->add_received;
    s->received_handler = handler;
    *token = 7;
    return S_OK;
}
static HRESULT STDMETHODCALLTYPE fk_remove(void *self, long long token) { (void)self; (void)token; return S_OK; }
static HRESULT STDMETHODCALLTYPE fk_output(void *self, void **out) { ++fake_of(self)->output_calls; *out = (void *)(uintptr_t)0x0DD; return S_OK; }
static HRESULT STDMETHODCALLTYPE fk_connect(void *self, void *uri, void **out) { (void)uri; ++fake_of(self)->connects; *out = 0; return E_FAKE_FAILED; }
static HRESULT STDMETHODCALLTYPE fk_header(void *self, void *name, void *value) { (void)name; (void)value; ++fake_of(self)->headers; return S_OK; }
static HRESULT STDMETHODCALLTYPE fk_add_closed(void *self, void *handler, long long *token) { (void)handler; ++fake_of(self)->add_closed; *token = 9; return S_OK; }
static HRESULT STDMETHODCALLTYPE fk_close_status(void *self, unsigned code, void *reason) { (void)code; (void)reason; ++fake_of(self)->status_closes; return S_OK; }
static HRESULT STDMETHODCALLTYPE fk_close(void *self) { ++fake_of(self)->closes; return S_OK; }
#define FK_UNKNOWN (void *)fk_query, (void *)fk_add_ref, (void *)fk_release, (void *)fk_inspect, (void *)fk_inspect, (void *)fk_inspect
static void *const fk_vt_inspectable[6] = {FK_UNKNOWN};
static void *const fk_vt_message[10] = {FK_UNKNOWN, (void *)fk_get_control, (void *)fk_none, (void *)fk_add_received, (void *)fk_remove};
static void *const fk_vt_socket[12] = {FK_UNKNOWN, (void *)fk_output, (void *)fk_connect, (void *)fk_header, (void *)fk_add_closed, (void *)fk_remove,
                                       (void *)fk_close_status};
static void *const fk_vt_closable[7] = {FK_UNKNOWN, (void *)fk_close};

/* Azimuth's MessageWebSocket class factory: IActivationFactory */
static FakeSocket *fake_socket_make(void) {
    FakeSocket *s = calloc(1, sizeof(*s));
    s->face[0] = fk_vt_inspectable;
    s->face[1] = fk_vt_message;
    s->face[2] = fk_vt_socket;
    s->face[3] = fk_vt_closable;
    s->refs = 1;
    fake_sockets[fake_socket_count++] = s;
    return s;
}
typedef struct {
    void *const *vt;
    LONG refs;
    int activations, writers;
    void *last_stream;
} FakeFactory;
static HRESULT STDMETHODCALLTYPE ff_query(void *self, REFIID iid, void **out) {
    (void)iid;
    *out = self;
    ++((FakeFactory *)self)->refs;
    return S_OK;
}
static ULONG STDMETHODCALLTYPE ff_add_ref(void *self) { return (ULONG)++((FakeFactory *)self)->refs; }
static ULONG STDMETHODCALLTYPE ff_release(void *self) { return (ULONG)--((FakeFactory *)self)->refs; }
static HRESULT STDMETHODCALLTYPE ff_activate(void *self, void **out) {
    ++((FakeFactory *)self)->activations;
    *out = &fake_socket_make()->face[0];
    return S_OK;
}
static HRESULT STDMETHODCALLTYPE ff_create_writer(void *self, void *stream, void **out) {
    ((FakeFactory *)self)->last_stream = stream;
    ++((FakeFactory *)self)->writers;
    *out = (void *)(uintptr_t)0x777;
    return S_OK;
}
static void *const ff_vt_activation[7] = {(void *)ff_query, (void *)ff_add_ref, (void *)ff_release, (void *)fk_inspect, (void *)fk_inspect, (void *)fk_inspect,
                                          (void *)ff_activate};
static void *const ff_vt_writer[7] = {(void *)ff_query, (void *)ff_add_ref, (void *)ff_release, (void *)fk_inspect, (void *)fk_inspect, (void *)fk_inspect,
                                      (void *)ff_create_writer};

/* A Windows.Foundation.Uri: IUriRuntimeClass, get_AbsoluteUri at slot 6 */
typedef struct {
    void *const *vt;
    FakeHstring text;
} FakeUri;
static HRESULT STDMETHODCALLTYPE fu_absolute(void *self, void **out) { *out = &((FakeUri *)self)->text; return S_OK; }
static void *const fu_vt[7] = {(void *)ff_query, (void *)ff_add_ref, (void *)ff_release, (void *)fk_inspect, (void *)fk_inspect, (void *)fk_inspect,
                               (void *)fu_absolute};
static FakeUri fake_uri(const wchar_t *text) {
    FakeUri uri;
    uri.vt = fu_vt;
    uri.text.magic = 0x32485346u;
    uri.text.length = (unsigned)wcslen(text);
    uri.text.reserved = 0;
    uri.text.text = text;
    return uri;
}

/* the game's TypedEventHandler<MessageWebSocket, MessageWebSocketMessageReceivedEventArgs>: every message goes on a list */
typedef struct {
    void *const *vt;
    LONG refs;
} FakeHandler;
static char received[8][256];
static void *received_sender[8];
static int received_type[8];
static volatile LONG received_count;
static HANDLE received_signal;
static HRESULT STDMETHODCALLTYPE fh_invoke(void *self, void *sender, void *args) {
    (void)self;
    void *reader = 0;
    int type = -1;
    UINT32 size = 0;
    CALL3(args, 6, &type, 0, 0);
    CALL3(args, 7, &reader, 0, 0);
    CALL3(reader, 6, &size, 0, 0);
    LONG at = received_count;
    if (at < 8 && size < sizeof(received[0])) {
        CALL3(reader, 14, size, received[at], 0); /* ReadBytes(size, buffer) */
        received[at][size] = 0;
        received_sender[at] = sender;
        received_type[at] = type;
    }
    CALL3(reader, 2, 0, 0, 0); /* Release */
    InterlockedIncrement(&received_count);
    ReleaseSemaphore(received_signal, 1, 0);
    return S_OK;
}
static HRESULT STDMETHODCALLTYPE fh_query(void *self, REFIID iid, void **out) { (void)iid; *out = self; return S_OK; }
static ULONG STDMETHODCALLTYPE fh_add_ref(void *self) { return (ULONG)InterlockedIncrement(&((FakeHandler *)self)->refs); }
static ULONG STDMETHODCALLTYPE fh_release(void *self) { return (ULONG)InterlockedDecrement(&((FakeHandler *)self)->refs); }
static void *const fh_vt[4] = {(void *)fh_query, (void *)fh_add_ref, (void *)fh_release, (void *)fh_invoke};

static int wait_message(unsigned long long ms) { return WaitForSingleObject(received_signal, (DWORD)ms) == WAIT_OBJECT_0; }

/* the game's IAsyncActionCompletedHandler / IAsyncOperationCompletedHandler<UInt32> */
static int completed_calls, completed_status;
static HRESULT STDMETHODCALLTYPE fc_invoke(void *self, void *info, int status) { (void)self; (void)info; ++completed_calls; completed_status = status; return S_OK; }
static void *const fc_vt[4] = {(void *)fh_query, (void *)fh_add_ref, (void *)fh_release, (void *)fc_invoke};

static const GUID iid_writer_factory_test = {0x338c67c2, 0x8b84, 0x4c2b, {0x9c, 0x50, 0x7b, 0x87, 0x67, 0x84, 0x7a, 0x1f}};

static void write_frame(void *writer, const char *frame, UINT32 *stored) {
    CHECK(CALL3(writer, 12, (UINT32)strlen(frame), frame, 0) == S_OK); /* WriteBytes */
    void *op = 0;
    CHECK(CALL3(writer, 29, &op, 0, 0) == S_OK && op);                  /* StoreAsync */
    CHECK(CALL3(op, 8, stored, 0, 0) == S_OK);                           /* GetResults */
    CALL3(op, 2, 0, 0, 0);
}

static void test_com(void) {
    memset(received, 0, sizeof(received));
    received_signal = CreateSemaphoreW(0, 0, 100, 0);
    FakeHandler handler = {fh_vt, 1};
    FakeHandler completed = {fc_vt, 1};

    /* A game that is not FH3 gets Azimuth's factories back untouched */
    fi_game_selected = 0;
    FakeFactory plain = {ff_vt_activation, 1, 0, 0, 0};
    void *factory = &plain.vt;
    CHECK(!azimuth_rta_filter(L"Windows.Networking.Sockets.MessageWebSocket", &rta_iid_activation_factory, &factory));
    CHECK(factory == &plain.vt);

    fi_game_selected = fi_game_profile_lookup(FI_FH3_TIMESTAMP, FI_FH3_IMAGE_SIZE);
    CHECK(fi_game_profile()->fake_rta);
    /* FH3: only these two classes, as these two interfaces */
    CHECK(!azimuth_rta_filter(L"Windows.Networking.Sockets.StreamSocket", &rta_iid_activation_factory, &factory));
    CHECK(!azimuth_rta_filter(L"Windows.Networking.Sockets.MessageWebSocket", &rta_iid_websocket, &factory));
    CHECK(!azimuth_rta_filter(L"Windows.Storage.Streams.DataWriter", &rta_iid_activation_factory, &factory));
    CHECK(!azimuth_rta_filter(0, &rta_iid_activation_factory, &factory));
    CHECK(factory == &plain.vt);

    CHECK(azimuth_rta_filter(L"Windows.Networking.Sockets.MessageWebSocket", &rta_iid_activation_factory, &factory) && factory != &plain.vt);
    void *socket_factory = factory;
    FakeFactory writers = {ff_vt_writer, 1, 0, 0, 0};
    void *writer_factory = &writers.vt;
    CHECK(azimuth_rta_filter(L"Windows.Storage.Streams.DataWriter", &iid_writer_factory_test, &writer_factory) && writer_factory != &writers.vt);

    /* ---- the RTA socket */
    void *inspectable = 0, *message = 0, *websocket = 0, *closable = 0;
    CHECK(CALL3(socket_factory, 6, &inspectable, 0, 0) == S_OK && inspectable && plain.activations == 1);
    CHECK(CALL3(inspectable, 0, &rta_iid_message_websocket, &message, 0) == S_OK && message);
    CHECK(CALL3(inspectable, 0, &rta_iid_websocket, &websocket, 0) == S_OK && websocket);
    CHECK(CALL3(inspectable, 0, &rta_iid_closable, &closable, 0) == S_OK && closable);
    CHECK(message != websocket && websocket != closable);
    FakeSocket *inner = fake_sockets[0];
    void *back = 0;
    CHECK(CALL3(websocket, 0, &rta_iid_inspectable, &back, 0) == S_OK && back == inspectable); /* one identity */
    CALL3(back, 2, 0, 0, 0);

    /* before ConnectAsync everything is Azimuth's: the control, a header, the handler (which is also kept here) */
    void *control = 0;
    CHECK(CALL3(message, 6, &control, 0, 0) == S_OK && control == (void *)(uintptr_t)0xC0 && inner->control_calls == 1);
    CHECK(CALL3(websocket, 8, 0, 0, 0) == S_OK && inner->headers == 1);
    long long token = 0;
    CHECK(CALL3(message, 8, &handler.vt, &token, 0) == S_OK && token == 7 && inner->add_received == 1 && inner->received_handler == &handler.vt);
    long long closed_token = 0;
    CHECK(CALL3(websocket, 9, &handler.vt, &closed_token, 0) == S_OK && closed_token == 9 && inner->add_closed == 1);

    /* ConnectAsync(wss://rta.xboxlive.com/connect) completes OK here, Azimuth's socket is not asked */
    FakeUri rta_uri = fake_uri(L"wss://rta.xboxlive.com/connect");
    void *action = 0;
    CHECK(CALL3(websocket, 7, &rta_uri.vt, &action, 0) == S_OK && action && inner->connects == 0);
    int status = -1;
    HRESULT error = E_FAIL;
    void *info = 0;
    CHECK(CALL3(action, 0, &rta_iid_async_info, &info, 0) == S_OK && info);
    CHECK(CALL3(info, 7, &status, 0, 0) == S_OK && status == 1); /* Completed */
    CHECK(CALL3(info, 8, &error, 0, 0) == S_OK && error == S_OK);
    CHECK(CALL3(action, 6, &completed.vt, 0, 0) == S_OK && completed_calls == 1 && completed_status == 1); /* put_Completed: invoked at once */
    CHECK(CALL3(action, 8, 0, 0, 0) == S_OK); /* GetResults */
    CALL3(info, 2, 0, 0, 0);
    CALL3(action, 2, 0, 0, 0);

    /* the OutputStream is ours; DataWriter over it is ours, any other stream's is Azimuth's */
    void *stream = 0, *writer = 0;
    CHECK(CALL3(websocket, 6, &stream, 0, 0) == S_OK && stream && inner->output_calls == 0);
    CHECK(CALL3(writer_factory, 6, stream, &writer, 0) == S_OK && writer && writer != (void *)(uintptr_t)0x777 && writers.writers == 0);
    void *foreign = 0;
    CHECK(CALL3(writer_factory, 6, (void *)(uintptr_t)0x0DD, &foreign, 0) == S_OK && foreign == (void *)(uintptr_t)0x777 && writers.writers == 1);

    /* subscribe: the reply is one Utf8 message to the game's MessageReceived handler, from another thread */
    UINT32 stored = 0;
    write_frame(writer, "[1,1,\"https://sessiondirectory.xboxlive.com/connections/\"]", &stored);
    CHECK(stored == strlen("[1,1,\"https://sessiondirectory.xboxlive.com/connections/\"]"));
    CHECK(wait_message(3000));
    CHECK(received_count == 1);
    CHECK(!strncmp(received[0], "[1,1,0,1,{\"ConnectionId\":\"", 26));
    char *id = received[0] + 26;
    CHECK(strlen(id) == 36 + 3 && !strcmp(id + 36, "\"}]"));
    CHECK(id[8] == '-' && id[13] == '-' && id[18] == '-' && id[23] == '-' && id[14] == '4');
    char first_id[37];
    memcpy(first_id, id, 36);
    first_id[36] = 0;
    CHECK(received_type[0] == 1);                                                       /* Utf8 */
    CHECK(received_sender[0] == message);                                               /* the IMessageWebSocket of the socket */
    CHECK(inner->received_handler == &handler.vt);

    /* another uri, then unsubscribe, then a second subscribe (the id is the socket's, the subscription is the next) */
    write_frame(writer, "[1,2,\"https://userstats.xboxlive.com/users/xuid(1)/scids/s/stats/x\"]", &stored);
    CHECK(wait_message(3000) && !strcmp(received[1], "[1,2,1,\"not supported\"]"));
    write_frame(writer, "[2,3,1]", &stored);
    CHECK(wait_message(3000) && !strcmp(received[2], "[2,3,0]"));
    write_frame(writer, "[1,4,\"https://sessiondirectory.xboxlive.com/connections/\"]", &stored);
    CHECK(wait_message(3000));
    CHECK(!strncmp(received[3], "[1,4,0,2,{\"ConnectionId\":\"", 26) && !strncmp(received[3] + 26, first_id, 36));
    /* two WriteBytes before one StoreAsync are one frame; malformed and empty stores answer nothing; no event, no keepalive follows */
    CHECK(CALL3(writer, 12, 4, "[2,5", 0) == S_OK && CALL3(writer, 12, 4, ",9]\n", 0) == S_OK);
    void *op = 0;
    CHECK(CALL3(writer, 29, &op, 0, 0) == S_OK);
    CALL3(op, 2, 0, 0, 0);
    CHECK(wait_message(3000) && !strcmp(received[4], "[2,5,0]"));
    write_frame(writer, "garbage", &stored);
    CHECK(stored == 7);
    CHECK(CALL3(writer, 29, &op, 0, 0) == S_OK); /* nothing written: stores 0 bytes */
    CALL3(op, 2, 0, 0, 0);
    CHECK(!wait_message(200));
    CHECK(received_count == 5);

    /* the log has every frame in and out, and none of the game's headers */
    CHECK(strstr(logged, "RTA: socket 1 <- [1,1,\"https://sessiondirectory.xboxlive.com/connections/\"] (subscribe)"));
    CHECK(strstr(logged, "RTA: socket 1 -> [1,1,0,1,{\"ConnectionId\":\""));
    CHECK(strstr(logged, "RTA: socket 1 <- [1,2,\"https://userstats.xboxlive.com/users/xuid(1)/scids/s/stats/x\"] (subscribe: not supported)"));
    CHECK(strstr(logged, "RTA: socket 1 -> [1,2,1,\"not supported\"]"));
    CHECK(strstr(logged, "RTA: socket 1 <- [2,3,1] (unsubscribe)") && strstr(logged, "RTA: socket 1 -> [2,3,0]"));
    CHECK(strstr(logged, "RTA: socket 1 <- garbage (malformed: no reply)"));
    CHECK(strstr(logged, "answered here, connected"));

    /* the socket never closes on its own: Azimuth's Closed handler was never told, nothing was closed */
    CHECK(inner->closes == 0 && inner->status_closes == 0 && inner->connects == 0);

    /* one ConnectionId per socket */
    void *inspectable2 = 0, *websocket2 = 0, *message2 = 0, *stream2 = 0, *writer2 = 0;
    CHECK(CALL3(socket_factory, 6, &inspectable2, 0, 0) == S_OK && plain.activations == 2);
    CALL3(inspectable2, 0, &rta_iid_websocket, &websocket2, 0);
    CALL3(inspectable2, 0, &rta_iid_message_websocket, &message2, 0);
    CALL3(message2, 8, &handler.vt, &token, 0);
    CHECK(CALL3(websocket2, 7, &rta_uri.vt, &action, 0) == S_OK && action);
    CALL3(action, 2, 0, 0, 0);
    CALL3(websocket2, 6, &stream2, 0, 0);
    CALL3(writer_factory, 6, stream2, &writer2, 0);
    write_frame(writer2, "[1,1,\"https://sessiondirectory.xboxlive.com/connections/\"]", &stored);
    CHECK(wait_message(3000) && !strncmp(received[5], "[1,1,0,1,{\"ConnectionId\":\"", 26) && strncmp(received[5] + 26, first_id, 36));

    /* a socket to any other uri is Azimuth's all the way: ConnectAsync is forwarded (its failure comes back), as is the OutputStream */
    void *inspectable3 = 0, *websocket3 = 0;
    CHECK(CALL3(socket_factory, 6, &inspectable3, 0, 0) == S_OK);
    CALL3(inspectable3, 0, &rta_iid_websocket, &websocket3, 0);
    FakeSocket *other = fake_sockets[2];
    FakeUri other_uri = fake_uri(L"wss://rta.xboxlive.com/connect/other");
    action = (void *)(uintptr_t)1;
    CHECK(CALL3(websocket3, 7, &other_uri.vt, &action, 0) == E_FAKE_FAILED && action == 0 && other->connects == 1);
    void *other_stream = 0;
    CHECK(CALL3(websocket3, 6, &other_stream, 0, 0) == S_OK && other_stream == (void *)(uintptr_t)0x0DD && other->output_calls == 1);
    FakeUri chat = fake_uri(L"wss://chat.example.com/socket");
    CHECK(CALL3(websocket3, 7, &chat.vt, &action, 0) == E_FAKE_FAILED && other->connects == 2);
    CHECK(CALL3(websocket3, 11, 1000, 0, 0) == S_OK && other->status_closes == 1); /* Close is Azimuth's too */
    void *other_closable = 0;
    CHECK(CALL3(inspectable3, 0, &rta_iid_closable, &other_closable, 0) == S_OK && CALL3(other_closable, 6, 0, 0, 0) == S_OK && other->closes == 1);
    CHECK(!strstr(logged, "chat.example.com") && !strstr(logged, "connect/other")); /* other sockets' uris are not logged */

    /* only the RTA socket's own Close closes it; then nothing more is answered */
    CHECK(CALL3(websocket, 11, 1000, 0, 0) == S_OK && inner->status_closes == 0);
    CHECK(strstr(logged, "RTA: socket 1 closed by the game"));
    write_frame(writer, "[1,9,\"https://sessiondirectory.xboxlive.com/connections/\"]", &stored);
    CHECK(!wait_message(200) && received_count == 6);
    /* any interface Azimuth's socket has and ours does not is Azimuth's */
    void *odd = 0;
    CHECK(CALL3(inspectable, 0, &rta_iid_data_reader, &odd, 0) == E_NOINTERFACE && !odd);

    /* release everything (a crash here is the failure) */
    CALL3(writer, 2, 0, 0, 0);
    CALL3(writer2, 2, 0, 0, 0);
    CALL3(stream, 2, 0, 0, 0);
    CALL3(stream2, 2, 0, 0, 0);
    CALL3(message, 2, 0, 0, 0);
    CALL3(websocket, 2, 0, 0, 0);
    CALL3(closable, 2, 0, 0, 0);
    CALL3(inspectable, 2, 0, 0, 0);
    CALL3(socket_factory, 2, 0, 0, 0);
    CALL3(writer_factory, 2, 0, 0, 0);
    CHECK(plain.refs == 0 && writers.refs == 0); /* the wrappers took Azimuth's references and gave them back */
    Sleep(100);                                  /* the worker holds no reference past the last reply */
    fi_game_selected = 0;
    CloseHandle(received_signal);
}

int main(void) {
    test_uri_gate();
    test_guid_text();
    test_frames();
    test_profile_gate();
    test_com();
    if (failures) {
        printf("rta_test: %d failure(s)\n", failures);
        return 1;
    }
    printf("rta_test: ok\n");
    return 0;
}
