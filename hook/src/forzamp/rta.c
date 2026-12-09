/* ForzaMP hook, GPL-3.0-or-later (see LICENSE).

   4.0 (FH3, the FH3 list W7): a fake Xbox Live RTA (real-time activity) websocket.

   FH3's party session write is chained behind "RTA connected and the sessiondirectory connections/ subscription answered with
   a ConnectionId", and Azimuth's MessageWebSocket never reaches rta.xboxlive.com (G4-rta.md 0, 4). XSAPI (Microsoft.Xbox.Services.dll,
   cpprestsdk's WinRT websocket client) opens ONE websocket for it: Windows.Networking.Sockets.MessageWebSocket, sub-protocol
   rta.xboxlive.com.V2, ConnectAsync(wss://rta.xboxlive.com/connect). This module wraps the MessageWebSocket class (net.c's
   net_get_activation_factory calls azimuth_rta_filter) so that:

     - every call goes to Azimuth's real socket, until ConnectAsync: its Uri decides (rta.h fi_rta_uri_is). Any other socket is
       Azimuth's from then on too, nothing replaced;
     - the RTA socket's ConnectAsync completes at once, nothing is connected, and it never closes unless the game closes it;
     - its OutputStream is ours, and so is the DataWriter made over it (the IDataWriterFactory of Windows.Storage.Streams.DataWriter
       is wrapped for that one stream: WriteBytes, StoreAsync = one frame). Each frame is a JSON array (rta.h fi_rta_handle answers
       subscribe [1,seq,uri] and unsubscribe [2,seq,subId]); the reply is one Utf8 message delivered to the game's MessageReceived
       delegate, from a thread of ours a few milliseconds after the write has returned (XSAPI registers the pending subscription
       before it sends; it holds its locks while it does). No events, no keepalive.

   Every frame in and out is logged (they hold no secrets: the ConnectionId is made here). Which Uri other sockets connect to is not
   logged, and no header the game sets is touched. The game's own profile row switches it on (game_profile.h fake_rta).

   Interfaces (Windows SDK 10.0.26100 ABI, slot numbers counted from IUnknown = 0): IMessageWebSocket (get_Control 6, get_Information 7,
   add_MessageReceived 8, remove_MessageReceived 9), IWebSocket (get_OutputStream 6, ConnectAsync 7, SetRequestHeader 8, add_Closed 9,
   remove_Closed 10, CloseWithStatus 11), IClosable (Close 6), IOutputStream (WriteAsync 6, FlushAsync 7), IDataWriter (WriteBytes 12,
   StoreAsync 29, FlushAsync 30, DetachStream 32), IDataWriterFactory (CreateDataWriter 6), IDataReader (UnconsumedBufferLength 6,
   ReadBytes 14), IMessageWebSocketMessageReceivedEventArgs (MessageType 6, GetDataReader 7), IAsyncAction / IAsyncOperation<T>
   (put_Completed 6, get_Completed 7, GetResults 8) and IAsyncInfo. */
#include "forzamp.h"
#include "rta.h"
#include "../core/logging.h"
#include "../core/sha256.h"
#include "../core/support.h"

#define RTA_E_NOTIMPL ((HRESULT)0x80004001L)
#define RTA_E_BOUNDS ((HRESULT)0x8000000BL)
#define RTA_E_CLOSED ((HRESULT)0x80000013L)
#define RTA_E_ILLEGAL_DELEGATE ((HRESULT)0x80000018L)
#define RTA_HSTRING_MAGIC 0x32485346u
#define RTA_REPLY_DELAY_MS 15u
#define RTA_IDLE_MS 3000u
#define RTA_FACES 4

static const GUID rta_iid_unknown = {0x00000000, 0x0000, 0x0000, {0xc0, 0, 0, 0, 0, 0, 0, 0x46}};
static const GUID rta_iid_inspectable = {0xaf86e2e0, 0xb12d, 0x4c6a, {0x9c, 0x5a, 0xd7, 0xaa, 0x65, 0x10, 0x1e, 0x90}};
static const GUID rta_iid_agile = {0x94ea2b94, 0xe9cc, 0x49e0, {0xc0, 0xff, 0xee, 0x64, 0xca, 0x8f, 0x5b, 0x90}};
static const GUID rta_iid_activation_factory = {0x00000035, 0x0000, 0x0000, {0xc0, 0, 0, 0, 0, 0, 0, 0x46}};
static const GUID rta_iid_async_info = {0x00000036, 0x0000, 0x0000, {0xc0, 0, 0, 0, 0, 0, 0, 0x46}};
static const GUID rta_iid_closable = {0x30d5a829, 0x7fa4, 0x4026, {0x83, 0xbb, 0xd7, 0x5b, 0xae, 0x4e, 0xa9, 0x9e}};
static const GUID rta_iid_message_websocket = {0x33727d08, 0x34d5, 0x4746, {0xad, 0x7b, 0x8d, 0xde, 0x5b, 0xc2, 0xef, 0x88}};
static const GUID rta_iid_websocket = {0xf877396f, 0x99b1, 0x4e18, {0xbc, 0x08, 0x85, 0x0c, 0x9a, 0xdf, 0x15, 0x6e}};
static const GUID rta_iid_output_stream = {0x905a0fe6, 0xbc53, 0x11df, {0x8c, 0x49, 0x00, 0x1e, 0x4f, 0xc6, 0x86, 0xda}};
static const GUID rta_iid_data_writer = {0x64b89265, 0xd341, 0x4922, {0xb3, 0x8a, 0xdd, 0x4a, 0xf8, 0x80, 0x8c, 0x4e}};
static const GUID rta_iid_data_writer_factory = {0x338c67c2, 0x8b84, 0x4c2b, {0x9c, 0x50, 0x7b, 0x87, 0x67, 0x84, 0x7a, 0x1f}};
static const GUID rta_iid_data_reader = {0xe2b50029, 0xb4c1, 0x4314, {0xa4, 0xb8, 0xfb, 0x81, 0x3a, 0x2f, 0x27, 0x5e}};
static const GUID rta_iid_received_args = {0x478c22ac, 0x4c4b, 0x42ed, {0x9e, 0xd7, 0x1e, 0xf9, 0xf9, 0x4f, 0xa3, 0xd5}};

typedef struct RtaCom RtaCom;
struct RtaCom {
    void *const *lpVtbl;
};
typedef HRESULT(STDMETHODCALLTYPE *RtaCall2)(void *, uintptr_t);
typedef HRESULT(STDMETHODCALLTYPE *RtaCall3)(void *, uintptr_t, uintptr_t);
typedef HRESULT(STDMETHODCALLTYPE *RtaCall4)(void *, uintptr_t, uintptr_t, uintptr_t);

static void *rta_alloc(size_t size) {
    return HeapAlloc(GetProcessHeap(), HEAP_ZERO_MEMORY, size);
}
static void rta_free(void *pointer) {
    if (pointer) HeapFree(GetProcessHeap(), 0, pointer);
}
static int rta_guid_is(REFIID iid, const GUID *guid) {
    return iid && memory_equal(iid, guid, sizeof(GUID));
}
static int rta_wide_equal(const wchar_t *left, const wchar_t *right) {
    while (*left && *left == *right) ++left, ++right;
    return *left == *right;
}
/* IUnknown's family of classic COM interfaces (IMarshal, IWeakReferenceSource...): refused. */
static int rta_is_classic_com(REFIID iid) {
    static const unsigned char tail[12] = {0, 0, 0, 0, 0xc0, 0, 0, 0, 0, 0, 0, 0x46};
    return !rta_guid_is(iid, &rta_iid_unknown) && memory_equal((const unsigned char *)iid + 4, tail, sizeof(tail));
}
#define RTA_SLOT(object, n) (((void *const *)(const void *)((RtaCom *)(object))->lpVtbl)[n])

/* ------------------------------------------------------------------ log */
typedef struct {
    char text[1400];
    size_t size;
} RtaLine;
#define RTA_LINE(name) \
    RtaLine name;      \
    name.size = 0;     \
    name.text[0] = 0

static void rta_text(RtaLine *line, const char *text) {
    while (text && *text && line->size + 8 < sizeof(line->text)) line->text[line->size++] = *text++;
    line->text[line->size] = 0;
}
static void rta_number(RtaLine *line, unsigned long long value) {
    char digits[24], text[24];
    unsigned count = 0;
    do {
        digits[count++] = (char)('0' + value % 10);
        value /= 10;
    } while (value);
    for (unsigned i = 0; i < count; ++i) text[i] = digits[count - 1 - i];
    text[count] = 0;
    rta_text(line, text);
}
static void rta_hex(RtaLine *line, unsigned long long value, unsigned digits) {
    static const char hex[] = "0123456789abcdef";
    char text[20];
    for (unsigned i = 0; i < digits && i < 16; ++i) text[i] = hex[(value >> (4 * (digits - 1 - i))) & 15];
    text[digits < 16 ? digits : 16] = 0;
    rta_text(line, text);
}
/* A frame, printable: other bytes are \xNN, and a long one is cut. */
static void rta_frame(RtaLine *line, const char *data, size_t size) {
    static const char hex[] = "0123456789abcdef";
    for (size_t i = 0; i < size && line->size + 12 < sizeof(line->text); ++i) {
        unsigned char c = (unsigned char)data[i];
        if (i >= 700) {
            rta_text(line, "...");
            break;
        }
        if (c >= 0x20 && c < 0x7f && c != '\\') {
            line->text[line->size++] = (char)c;
        } else {
            line->text[line->size++] = '\\';
            line->text[line->size++] = 'x';
            line->text[line->size++] = hex[c >> 4];
            line->text[line->size++] = hex[c & 15];
        }
    }
    line->text[line->size] = 0;
}
static void rta_end(RtaLine *line) {
    rta_text(line, "\r\n");
    log_append(line->text);
}

/* An HSTRING's text (Azimuth's layout, as freeroam.c reads them); null is the empty string. */
static size_t rta_hstring(void *value, wchar_t *out, size_t capacity) {
    struct {
        unsigned magic, length;
        unsigned long long reserved;
        const wchar_t *text;
    } header;
    out[0] = 0;
    if (!value || !memory_read(value, &header, sizeof(header)) || header.magic != RTA_HSTRING_MAGIC) return 0;
    size_t length = header.length < capacity - 1 ? header.length : capacity - 1;
    if (length && !memory_read(header.text, out, length * sizeof(wchar_t))) length = 0;
    out[length] = 0;
    return length;
}

static HRESULT rta_query_com(RtaCom *object, const GUID *iid, void **out) {
    return ((HRESULT(STDMETHODCALLTYPE *)(void *, const GUID *, void **))object->lpVtbl[0])(object, iid, out);
}
static void rta_release_com(RtaCom *object) {
    if (object) ((ULONG(STDMETHODCALLTYPE *)(void *))object->lpVtbl[2])(object);
}
static void rta_add_ref_com(RtaCom *object) {
    if (object) ((ULONG(STDMETHODCALLTYPE *)(void *))object->lpVtbl[1])(object);
}
/* ------------------------------------------------------------ COM heads */
/* Every object of this module: up to RTA_FACES interface pointers (&head->face[n] is interface n, its first word the vtable; the faces
   are laid out in a row so a method finds its head from its `this` and its face number), one reference count, and the IIDs each face
   answers. IUnknown, IInspectable and IAgileObject answer face 0. `fallback` (an object of Azimuth's) answers what this one does not;
   `any` makes an unknown IID answer face 0 (async operations: the generic interface's IID is not known here). */
typedef struct RtaHead RtaHead;
struct RtaHead {
    void *const *face[RTA_FACES];
    volatile LONG references;
    const GUID *iid[RTA_FACES];
    int any;
    RtaCom *fallback;
    void (*destroy)(RtaHead *);
};

static RtaHead *rta_head_of(void *self, unsigned face) {
    return (RtaHead *)(void *)((unsigned char *)self - face * sizeof(void *));
}

static HRESULT rta_head_query(RtaHead *head, REFIID iid, void **out) {
    if (!out) return E_POINTER;
    *out = 0;
    void *found = 0;
    if (rta_guid_is(iid, &rta_iid_unknown) || rta_guid_is(iid, &rta_iid_inspectable) || rta_guid_is(iid, &rta_iid_agile)) {
        found = &head->face[0];
    }
    for (unsigned i = 0; !found && i < RTA_FACES; ++i) {
        if (head->iid[i] && rta_guid_is(iid, head->iid[i])) found = &head->face[i];
    }
    if (!found && head->any && !rta_is_classic_com(iid)) found = &head->face[0];
    if (!found) {
        return head->fallback ? rta_query_com(head->fallback, iid, out) : E_NOINTERFACE;
    }
    InterlockedIncrement(&head->references);
    *out = found;
    return S_OK;
}
static ULONG rta_head_add_ref(RtaHead *head) {
    return (ULONG)InterlockedIncrement(&head->references);
}
static ULONG rta_head_release(RtaHead *head) {
    LONG left = InterlockedDecrement(&head->references);
    if (!left) {
        if (head->destroy) head->destroy(head);
        rta_free(head);
    }
    return (ULONG)left;
}

#define RTA_FACE_UNKNOWN(n)                                                                                      \
    static HRESULT STDMETHODCALLTYPE rta_query##n(void *self, REFIID iid, void **out) {                          \
        return rta_head_query(rta_head_of(self, n), iid, out);                                                   \
    }                                                                                                            \
    static ULONG STDMETHODCALLTYPE rta_add_ref##n(void *self) { return rta_head_add_ref(rta_head_of(self, n)); } \
    static ULONG STDMETHODCALLTYPE rta_release##n(void *self) { return rta_head_release(rta_head_of(self, n)); }
RTA_FACE_UNKNOWN(0)
RTA_FACE_UNKNOWN(1)
RTA_FACE_UNKNOWN(2)
RTA_FACE_UNKNOWN(3)
#undef RTA_FACE_UNKNOWN

static HRESULT STDMETHODCALLTYPE rta_iids(void *self, ULONG *count, void **iids) {
    (void)self;
    if (count) *count = 0;
    if (iids) *iids = 0;
    return S_OK;
}
static HRESULT STDMETHODCALLTYPE rta_class_name(void *self, void **name) {
    (void)self;
    if (name) *name = 0;
    return S_OK;
}
static HRESULT STDMETHODCALLTYPE rta_trust(void *self, int *level) {
    (void)self;
    if (level) *level = 0;
    return S_OK;
}
static HRESULT STDMETHODCALLTYPE rta_none(void *self) {
    (void)self;
    return RTA_E_NOTIMPL;
}
static HRESULT STDMETHODCALLTYPE rta_nothing(void *self) {
    (void)self;
    return S_OK;
}
#define RTA_UNKNOWN(n)                                                                                           \
    (void *)(uintptr_t)rta_query##n, (void *)(uintptr_t)rta_add_ref##n, (void *)(uintptr_t)rta_release##n,       \
        (void *)(uintptr_t)rta_iids, (void *)(uintptr_t)rta_class_name, (void *)(uintptr_t)rta_trust
#define RTA_PTR(function) (void *)(uintptr_t)(function)

static void *rta_new(size_t size, void *const *vtable, const GUID *iid) {
    RtaHead *head = rta_alloc(size);
    if (head) {
        head->face[0] = vtable;
        head->iid[0] = iid;
        head->references = 1;
    }
    return head;
}

/* ------------------------------------------------------ async operations */
/* A completed IAsyncAction (kind ACTION), IAsyncOperation<UInt32> (GetResults writes `value`) or IAsyncOperation<Boolean> (writes 1).
   Face 0 the operation, face 1 IAsyncInfo; put_Completed invokes the handler at once, as WinRT does for a completed operation. */
enum { RTA_OP_ACTION, RTA_OP_UINT32, RTA_OP_BOOL };
typedef struct {
    RtaHead head;
    int kind;
    UINT32 value;
    unsigned id;
    RtaCom *handler;
    volatile LONG handler_set;
} RtaOp;
static volatile LONG rta_operation_ids;

static void rta_op_destroy(RtaHead *head) {
    rta_release_com(((RtaOp *)head)->handler);
}
static HRESULT STDMETHODCALLTYPE rta_op_put_completed(void *self, RtaCom *handler) {
    RtaOp *op = (RtaOp *)rta_head_of(self, 0);
    if (InterlockedCompareExchange(&op->handler_set, 1, 0)) return RTA_E_ILLEGAL_DELEGATE;
    if (handler) {
        rta_add_ref_com(handler);
        op->handler = handler;
        ((HRESULT(STDMETHODCALLTYPE *)(void *, void *, int))handler->lpVtbl[3])(handler, self, 1 /* Completed */);
    }
    return S_OK;
}
static HRESULT STDMETHODCALLTYPE rta_op_get_completed(void *self, RtaCom **handler) {
    RtaOp *op = (RtaOp *)rta_head_of(self, 0);
    if (!handler) return E_POINTER;
    *handler = op->handler;
    rta_add_ref_com(op->handler);
    return S_OK;
}
static HRESULT STDMETHODCALLTYPE rta_op_get_results(void *self, void *result) {
    RtaOp *op = (RtaOp *)rta_head_of(self, 0);
    if (op->kind == RTA_OP_ACTION) return S_OK; /* IAsyncAction::GetResults takes no argument */
    if (!result) return E_POINTER;
    if (op->kind == RTA_OP_BOOL) *(BYTE *)result = 1;
    else *(UINT32 *)result = op->value;
    return S_OK;
}
static HRESULT STDMETHODCALLTYPE rta_op_get_id(void *self, unsigned *id) {
    if (!id) return E_POINTER;
    *id = ((RtaOp *)rta_head_of(self, 1))->id;
    return S_OK;
}
static HRESULT STDMETHODCALLTYPE rta_op_get_status(void *self, int *status) {
    (void)self;
    if (!status) return E_POINTER;
    *status = 1; /* AsyncStatus::Completed */
    return S_OK;
}
static HRESULT STDMETHODCALLTYPE rta_op_get_error(void *self, HRESULT *error) {
    (void)self;
    if (!error) return E_POINTER;
    *error = S_OK;
    return S_OK;
}
static void *rta_vt_op[9], *rta_vt_op_info[11];

static HRESULT rta_completed(int kind, UINT32 value, void **out) {
    if (!out) return E_POINTER;
    *out = 0;
    RtaOp *op = rta_new(sizeof(*op), rta_vt_op, 0);
    if (!op) return E_OUTOFMEMORY;
    op->head.face[1] = rta_vt_op_info;
    op->head.iid[1] = &rta_iid_async_info;
    op->head.any = 1;
    op->head.destroy = rta_op_destroy;
    op->kind = kind;
    op->value = value;
    op->id = (unsigned)InterlockedIncrement(&rta_operation_ids);
    *out = &op->head.face[0];
    return S_OK;
}

/* ---------------------------------------------------------------- socket */
enum { RTA_UNDECIDED = 0, RTA_FAKE = 1, RTA_REAL = 2 };
typedef struct {
    RtaHead head; /* faces: 0 IInspectable, 1 IMessageWebSocket, 2 IWebSocket, 3 IClosable */
    RtaCom *inner;                                 /* Azimuth's socket (IInspectable) */
    RtaCom *inner_message, *inner_socket, *inner_closable; /* its interfaces, null where it has none */
    volatile LONG mode, closed;
    unsigned serial;
    SRWLOCK lock;
    RtaCom *handler;      /* the game's MessageReceived delegate (AddRef'd) */
    long long handler_token;
    FiRtaSession session; /* under lock */
} RtaSocket;
static volatile LONG rta_socket_serials;

static void rta_socket_destroy(RtaHead *head) {
    RtaSocket *socket = (RtaSocket *)head;
    rta_release_com(socket->handler);
    rta_release_com(socket->inner_message);
    rta_release_com(socket->inner_socket);
    rta_release_com(socket->inner_closable);
    rta_release_com(socket->inner);
}

/* ---- replies are delivered from one thread of ours, in order, a few ms after the write that asked for them */
typedef struct RtaJob RtaJob;
struct RtaJob {
    RtaJob *next;
    RtaSocket *socket; /* a reference */
    size_t size;
    char text[FI_RTA_REPLY_MAX];
};
static SRWLOCK rta_queue_lock = SRWLOCK_INIT;
static RtaJob *rta_queue_first, *rta_queue_last;
static volatile LONG rta_worker_running; /* a worker thread exists (under rta_queue_lock) */

/* Data the delegate reads: the message's reader. */
typedef struct {
    RtaHead head; /* faces: 0 IDataReader, 1 IClosable */
    unsigned char *data;
    size_t size, position;
    int encoding, order, options;
} RtaReader;

static void rta_reader_destroy(RtaHead *head) {
    rta_free(((RtaReader *)head)->data);
}
static HRESULT STDMETHODCALLTYPE rta_reader_unconsumed(void *self, UINT32 *value) {
    RtaReader *reader = (RtaReader *)rta_head_of(self, 0);
    if (!value) return E_POINTER;
    *value = (UINT32)(reader->size - reader->position);
    return S_OK;
}
static HRESULT STDMETHODCALLTYPE rta_reader_get_encoding(void *self, int *value) {
    if (!value) return E_POINTER;
    *value = ((RtaReader *)rta_head_of(self, 0))->encoding;
    return S_OK;
}
static HRESULT STDMETHODCALLTYPE rta_reader_put_encoding(void *self, int value) {
    ((RtaReader *)rta_head_of(self, 0))->encoding = value;
    return S_OK;
}
static HRESULT STDMETHODCALLTYPE rta_reader_get_order(void *self, int *value) {
    if (!value) return E_POINTER;
    *value = ((RtaReader *)rta_head_of(self, 0))->order;
    return S_OK;
}
static HRESULT STDMETHODCALLTYPE rta_reader_put_order(void *self, int value) {
    ((RtaReader *)rta_head_of(self, 0))->order = value;
    return S_OK;
}
static HRESULT STDMETHODCALLTYPE rta_reader_get_options(void *self, int *value) {
    if (!value) return E_POINTER;
    *value = ((RtaReader *)rta_head_of(self, 0))->options;
    return S_OK;
}
static HRESULT STDMETHODCALLTYPE rta_reader_put_options(void *self, int value) {
    ((RtaReader *)rta_head_of(self, 0))->options = value;
    return S_OK;
}
static HRESULT STDMETHODCALLTYPE rta_reader_read_byte(void *self, BYTE *value) {
    RtaReader *reader = (RtaReader *)rta_head_of(self, 0);
    if (!value) return E_POINTER;
    if (reader->position >= reader->size) return RTA_E_BOUNDS;
    *value = reader->data[reader->position++];
    return S_OK;
}
static HRESULT STDMETHODCALLTYPE rta_reader_read_bytes(void *self, UINT32 count, BYTE *value) {
    RtaReader *reader = (RtaReader *)rta_head_of(self, 0);
    if (count && !value) return E_POINTER;
    if (count > reader->size - reader->position) return RTA_E_BOUNDS;
    if (count) memory_copy(value, reader->data + reader->position, count);
    reader->position += count;
    return S_OK;
}
/* ReadString(codeUnitCount, out): the next bytes as Utf8 (the encoding every message here has). */
static HRESULT STDMETHODCALLTYPE rta_reader_read_string(void *self, UINT32 count, void **out) {
    RtaReader *reader = (RtaReader *)rta_head_of(self, 0);
    wchar_t text[FI_RTA_REPLY_MAX + 1];
    if (!out) return E_POINTER;
    *out = 0;
    if (count > reader->size - reader->position || count >= FI_RTA_REPLY_MAX) return RTA_E_BOUNDS;
    int length = count ? MultiByteToWideChar(CP_UTF8, 0, (const char *)reader->data + reader->position, (int)count, text,
                                              FI_RTA_REPLY_MAX) : 0;
    if (count && length <= 0) return E_FAIL;
    text[length] = 0;
    reader->position += count;
    return azimuth_net_make_hstring(text, out);
}
static HRESULT STDMETHODCALLTYPE rta_reader_load(void *self, UINT32 count, void **out) {
    RtaReader *reader = (RtaReader *)rta_head_of(self, 0);
    (void)count;
    return rta_completed(RTA_OP_UINT32, (UINT32)(reader->size - reader->position), out);
}
static HRESULT STDMETHODCALLTYPE rta_reader_detach_stream(void *self, void **out) {
    (void)self;
    if (!out) return E_POINTER;
    *out = 0;
    return S_OK;
}
static HRESULT STDMETHODCALLTYPE rta_closable_close(void *self) {
    (void)self;
    return S_OK;
}
/* The vtables (rta_build_vtables fills them: IInspectable's slots, then E_NOTIMPL, then the slots below). */
static void *rta_vt_reader_closable[7], *rta_vt_writer_closable[7], *rta_vt_stream_closable[7], *rta_vt_reader[32];

static RtaReader *rta_reader_new(const void *data, size_t size) {
    RtaReader *reader = rta_new(sizeof(*reader), rta_vt_reader, &rta_iid_data_reader);
    if (!reader) return 0;
    reader->head.face[1] = rta_vt_reader_closable;
    reader->head.iid[1] = &rta_iid_closable;
    reader->head.destroy = rta_reader_destroy;
    reader->data = rta_alloc(size ? size : 1);
    if (!reader->data) {
        rta_head_release(&reader->head);
        return 0;
    }
    if (size) memory_copy(reader->data, data, size);
    reader->size = size;
    return reader;
}

/* MessageWebSocketMessageReceivedEventArgs of one reply. */
typedef struct {
    RtaHead head;
    unsigned char *data;
    size_t size;
} RtaArgs;
static void rta_args_destroy(RtaHead *head) {
    rta_free(((RtaArgs *)head)->data);
}
static HRESULT STDMETHODCALLTYPE rta_args_message_type(void *self, int *type) {
    (void)self;
    if (!type) return E_POINTER;
    *type = 1; /* SocketMessageType::Utf8 */
    return S_OK;
}
static HRESULT STDMETHODCALLTYPE rta_args_reader(void *self, void **out) {
    RtaArgs *args = (RtaArgs *)rta_head_of(self, 0);
    if (!out) return E_POINTER;
    RtaReader *reader = rta_reader_new(args->data, args->size);
    *out = reader ? (void *)&reader->head.face[0] : 0;
    return reader ? S_OK : E_OUTOFMEMORY;
}
static void *rta_vt_args[9];

static DWORD WINAPI rta_worker(void *unused) {
    (void)unused;
    unsigned idle = 0;
    for (;;) {
        {
            AcquireSRWLockExclusive(&rta_queue_lock);
            RtaJob *job = rta_queue_first;
            if (job) {
                rta_queue_first = job->next;
                if (!rta_queue_first) rta_queue_last = 0;
            } else if (idle >= RTA_IDLE_MS) {
                rta_worker_running = 0; /* idle: the thread ends, the next reply starts another */
                ReleaseSRWLockExclusive(&rta_queue_lock);
                return 0;
            }
            ReleaseSRWLockExclusive(&rta_queue_lock);
            if (!job) {
                Sleep(10);
                idle += 10;
                continue;
            }
            idle = 0;
            Sleep(RTA_REPLY_DELAY_MS);
            RtaSocket *socket = job->socket;
            RtaCom *handler = 0;
            AcquireSRWLockExclusive(&socket->lock);
            if (socket->handler && !socket->closed) {
                handler = socket->handler;
                rta_add_ref_com(handler);
            }
            ReleaseSRWLockExclusive(&socket->lock);
            RTA_LINE(line);
            rta_text(&line, "RTA: socket ");
            rta_number(&line, socket->serial);
            if (!handler) {
                rta_text(&line, " reply dropped (closed, or the game has no MessageReceived handler): ");
                rta_frame(&line, job->text, job->size);
                rta_end(&line);
            } else {
                RtaArgs *args = rta_new(sizeof(*args), rta_vt_args, &rta_iid_received_args);
                if (args) {
                    args->head.destroy = rta_args_destroy;
                    args->data = rta_alloc(job->size ? job->size : 1);
                    if (args->data) memory_copy(args->data, job->text, job->size);
                    args->size = job->size;
                    HRESULT result = ((HRESULT(STDMETHODCALLTYPE *)(void *, void *, void *))handler->lpVtbl[3])(
                        handler, &socket->head.face[1], &args->head.face[0]);
                    rta_text(&line, " -> ");
                    rta_frame(&line, job->text, job->size);
                    if (FAILED(result)) {
                        rta_text(&line, " (the handler returned 0x");
                        rta_hex(&line, (unsigned)result, 8);
                        rta_text(&line, ")");
                    }
                    rta_end(&line);
                    rta_head_release(&args->head);
                }
                rta_release_com(handler);
            }
            rta_head_release(&socket->head);
            rta_free(job);
        }
    }
}

/* Queues `text` as one Utf8 message to `socket`'s handler. 1 when queued. */
static int rta_deliver(RtaSocket *socket, const char *text, size_t size) {
    if (size > FI_RTA_REPLY_MAX) return 0;
    RtaJob *job = rta_alloc(sizeof(*job));
    if (!job) return 0;
    job->socket = socket;
    rta_head_add_ref(&socket->head);
    job->size = size;
    memory_copy(job->text, text, size);
    AcquireSRWLockExclusive(&rta_queue_lock);
    if (rta_queue_last) rta_queue_last->next = job;
    else rta_queue_first = job;
    rta_queue_last = job;
    int start = !rta_worker_running;
    rta_worker_running = 1;
    ReleaseSRWLockExclusive(&rta_queue_lock);
    if (start) {
        HANDLE thread = CreateThread(0, 0, rta_worker, 0, 0, 0);
        if (!thread) {
            /* nobody will take the queue: what is queued is dropped */
            AcquireSRWLockExclusive(&rta_queue_lock);
            rta_worker_running = 0;
            RtaJob *drop = rta_queue_first;
            rta_queue_first = rta_queue_last = 0;
            ReleaseSRWLockExclusive(&rta_queue_lock);
            while (drop) {
                RtaJob *next = drop->next;
                rta_head_release(&drop->socket->head);
                rta_free(drop);
                drop = next;
            }
            return 0;
        }
        CloseHandle(thread);
    }
    return 1;
}

/* One frame the game stored on the RTA socket: logged, answered (rta.h), the reply queued. */
static void rta_socket_frame(RtaSocket *socket, const char *frame, size_t size) {
    char reply[FI_RTA_REPLY_MAX];
    size_t reply_size = 0;
    RTA_LINE(line);
    rta_text(&line, "RTA: socket ");
    rta_number(&line, socket->serial);
    rta_text(&line, " <- ");
    rta_frame(&line, frame, size);
    AcquireSRWLockExclusive(&socket->lock);
    int kind = fi_rta_handle(&socket->session, frame, size, reply, sizeof(reply), &reply_size);
    ReleaseSRWLockExclusive(&socket->lock);
    static const char *const names[4] = {" (malformed: no reply)", " (subscribe)", " (subscribe: not supported)", " (unsubscribe)"};
    rta_text(&line, names[kind >= 0 && kind < 4 ? kind : 0]);
    rta_end(&line);
    if (reply_size && !rta_deliver(socket, reply, reply_size)) {
        RTA_LINE(failed);
        rta_text(&failed, "RTA: socket ");
        rta_number(&failed, socket->serial);
        rta_text(&failed, " reply not queued: ");
        rta_frame(&failed, reply, reply_size);
        rta_end(&failed);
    }
}

/* ---- the OutputStream, and the DataWriter over it */
typedef struct {
    RtaHead head; /* faces: 0 IOutputStream, 1 IClosable */
    RtaSocket *socket;
} RtaStream;
static void rta_stream_destroy(RtaHead *head) {
    RtaStream *stream = (RtaStream *)head;
    if (stream->socket) rta_head_release(&stream->socket->head);
}
static void *rta_vt_stream[8];

typedef struct {
    RtaHead head; /* faces: 0 IDataWriter, 1 IClosable */
    RtaSocket *socket;
    unsigned char *data;
    size_t size, capacity;
    int encoding, order;
} RtaWriter;
static void rta_writer_destroy(RtaHead *head) {
    RtaWriter *writer = (RtaWriter *)head;
    rta_free(writer->data);
    if (writer->socket) rta_head_release(&writer->socket->head);
}
static int rta_writer_append(RtaWriter *writer, const void *data, size_t size) {
    if (size > 0x100000u || writer->size + size > 0x100000u) return 0;
    if (writer->size + size > writer->capacity) {
        size_t capacity = writer->capacity ? writer->capacity : 256;
        while (capacity < writer->size + size) capacity *= 2;
        unsigned char *grown = rta_alloc(capacity);
        if (!grown) return 0;
        if (writer->size) memory_copy(grown, writer->data, writer->size);
        rta_free(writer->data);
        writer->data = grown;
        writer->capacity = capacity;
    }
    if (size) memory_copy(writer->data + writer->size, data, size);
    writer->size += size;
    return 1;
}
static HRESULT STDMETHODCALLTYPE rta_writer_unstored(void *self, UINT32 *value) {
    if (!value) return E_POINTER;
    *value = (UINT32)((RtaWriter *)rta_head_of(self, 0))->size;
    return S_OK;
}
static HRESULT STDMETHODCALLTYPE rta_writer_get_encoding(void *self, int *value) {
    if (!value) return E_POINTER;
    *value = ((RtaWriter *)rta_head_of(self, 0))->encoding;
    return S_OK;
}
static HRESULT STDMETHODCALLTYPE rta_writer_put_encoding(void *self, int value) {
    ((RtaWriter *)rta_head_of(self, 0))->encoding = value;
    return S_OK;
}
static HRESULT STDMETHODCALLTYPE rta_writer_get_order(void *self, int *value) {
    if (!value) return E_POINTER;
    *value = ((RtaWriter *)rta_head_of(self, 0))->order;
    return S_OK;
}
static HRESULT STDMETHODCALLTYPE rta_writer_put_order(void *self, int value) {
    ((RtaWriter *)rta_head_of(self, 0))->order = value;
    return S_OK;
}
static HRESULT STDMETHODCALLTYPE rta_writer_write_byte(void *self, BYTE value) {
    return rta_writer_append((RtaWriter *)rta_head_of(self, 0), &value, 1) ? S_OK : E_OUTOFMEMORY;
}
static HRESULT STDMETHODCALLTYPE rta_writer_write_bytes(void *self, UINT32 count, BYTE *value) {
    if (count && !value) return E_POINTER;
    return rta_writer_append((RtaWriter *)rta_head_of(self, 0), value, count) ? S_OK : E_OUTOFMEMORY;
}
/* WriteString(text, out written): the text as Utf8 (the writer's default encoding; another one is refused). */
static HRESULT STDMETHODCALLTYPE rta_writer_write_string(void *self, void *text, UINT32 *written) {
    RtaWriter *writer = (RtaWriter *)rta_head_of(self, 0);
    wchar_t wide[512];
    char utf8[1600];
    if (writer->encoding != 0) return RTA_E_NOTIMPL;
    size_t length = rta_hstring(text, wide, sizeof(wide) / sizeof(wide[0]));
    int bytes = length ? WideCharToMultiByte(CP_UTF8, 0, wide, (int)length, utf8, sizeof(utf8), 0, 0) : 0;
    if (length && bytes <= 0) return E_FAIL;
    if (!rta_writer_append(writer, utf8, (size_t)bytes)) return E_OUTOFMEMORY;
    if (written) *written = (UINT32)bytes;
    return S_OK;
}
/* StoreAsync: what was written since the last store is one frame; the operation completes with its size. */
static HRESULT STDMETHODCALLTYPE rta_writer_store(void *self, void **out) {
    RtaWriter *writer = (RtaWriter *)rta_head_of(self, 0);
    if (!out) return E_POINTER;
    size_t size = writer->size;
    if (size && writer->socket && !writer->socket->closed) rta_socket_frame(writer->socket, (const char *)writer->data, size);
    writer->size = 0;
    return rta_completed(RTA_OP_UINT32, (UINT32)size, out);
}
static HRESULT STDMETHODCALLTYPE rta_writer_flush(void *self, void **out) {
    (void)self;
    return rta_completed(RTA_OP_BOOL, 1, out);
}
static HRESULT STDMETHODCALLTYPE rta_writer_detach_stream(void *self, void **out) {
    RtaWriter *writer = (RtaWriter *)rta_head_of(self, 0);
    if (!out) return E_POINTER;
    *out = 0;
    RtaStream *stream = rta_new(sizeof(*stream), rta_vt_stream, &rta_iid_output_stream);
    if (!stream) return E_OUTOFMEMORY;
    stream->head.face[1] = rta_vt_stream_closable;
    stream->head.iid[1] = &rta_iid_closable;
    stream->head.destroy = rta_stream_destroy;
    stream->socket = writer->socket;
    if (stream->socket) rta_head_add_ref(&stream->socket->head);
    *out = &stream->head.face[0];
    return S_OK;
}
static void *rta_vt_writer[33];

/* One of our streams: a COM object whose vtable is ours. */
static RtaStream *rta_stream_of(void *object) {
    void *vtable = 0;
    if (!object || !memory_read(object, &vtable, sizeof(vtable)) || vtable != (void *)rta_vt_stream) return 0;
    return (RtaStream *)(void *)object;
}

/* ---- the socket's interfaces */
typedef HRESULT(STDMETHODCALLTYPE *RtaForward6)(void *, uintptr_t, uintptr_t, uintptr_t, uintptr_t);
/* Calls `slot` of Azimuth's `target` with up to four arguments; `missing` when it has none (the interface is not Azimuth's). */
static HRESULT rta_forward(RtaCom *target, unsigned slot, HRESULT missing, uintptr_t a, uintptr_t b, uintptr_t c) {
    if (!target) return missing;
    return ((RtaForward6)RTA_SLOT(target, slot))(target, a, b, c, 0);
}

/* IMessageWebSocket */
static HRESULT STDMETHODCALLTYPE rta_ws_get_control(void *self, void **out) {
    RtaSocket *socket = (RtaSocket *)rta_head_of(self, 1);
    return rta_forward(socket->inner_message, 6, E_NOINTERFACE, (uintptr_t)out, 0, 0);
}
static HRESULT STDMETHODCALLTYPE rta_ws_get_information(void *self, void **out) {
    RtaSocket *socket = (RtaSocket *)rta_head_of(self, 1);
    return rta_forward(socket->inner_message, 7, E_NOINTERFACE, (uintptr_t)out, 0, 0);
}
/* add_MessageReceived(handler, token): the game's delegate is kept for the replies, and Azimuth's socket gets it as well. */
static HRESULT STDMETHODCALLTYPE rta_ws_add_received(void *self, RtaCom *handler, long long *token) {
    RtaSocket *socket = (RtaSocket *)rta_head_of(self, 1);
    long long own = 0;
    HRESULT result = rta_forward(socket->inner_message, 8, E_NOINTERFACE, (uintptr_t)handler, (uintptr_t)&own, 0);
    if (FAILED(result)) return result;
    rta_add_ref_com(handler);
    AcquireSRWLockExclusive(&socket->lock);
    RtaCom *old = socket->handler;
    socket->handler = handler;
    socket->handler_token = own;
    ReleaseSRWLockExclusive(&socket->lock);
    rta_release_com(old);
    if (token) *token = own;
    return result;
}
static HRESULT STDMETHODCALLTYPE rta_ws_remove_received(void *self, long long token) {
    RtaSocket *socket = (RtaSocket *)rta_head_of(self, 1);
    HRESULT result = rta_forward(socket->inner_message, 9, E_NOINTERFACE, (uintptr_t)token, 0, 0);
    AcquireSRWLockExclusive(&socket->lock);
    RtaCom *old = 0;
    if (socket->handler && socket->handler_token == token) {
        old = socket->handler;
        socket->handler = 0;
    }
    ReleaseSRWLockExclusive(&socket->lock);
    rta_release_com(old);
    return result;
}
static void *rta_vt_message[10];

/* IWebSocket */
static HRESULT STDMETHODCALLTYPE rta_ws_get_output(void *self, void **out) {
    RtaSocket *socket = (RtaSocket *)rta_head_of(self, 2);
    if (socket->mode != RTA_FAKE) return rta_forward(socket->inner_socket, 6, E_NOINTERFACE, (uintptr_t)out, 0, 0);
    if (!out) return E_POINTER;
    *out = 0;
    RtaStream *stream = rta_new(sizeof(*stream), rta_vt_stream, &rta_iid_output_stream);
    if (!stream) return E_OUTOFMEMORY;
    stream->head.face[1] = rta_vt_stream_closable;
    stream->head.iid[1] = &rta_iid_closable;
    stream->head.destroy = rta_stream_destroy;
    stream->socket = socket;
    rta_head_add_ref(&socket->head);
    *out = &stream->head.face[0];
    return S_OK;
}
/* ConnectAsync(uri, out): the RTA Uri (on a game whose profile has fake_rta) is answered here; any other is Azimuth's. */
static HRESULT STDMETHODCALLTYPE rta_ws_connect(void *self, RtaCom *uri, void **out) {
    RtaSocket *socket = (RtaSocket *)rta_head_of(self, 2);
    wchar_t text[256];
    void *absolute = 0;
    text[0] = 0;
    if (uri && SUCCEEDED(((HRESULT(STDMETHODCALLTYPE *)(void *, void **))RTA_SLOT(uri, 6))(uri, &absolute))) {
        rta_hstring(absolute, text, sizeof(text) / sizeof(text[0])); /* (the string is left to Azimuth; one per connect) */
    }
    if (fi_game_profile()->fake_rta && fi_rta_uri_is(text)) {
        if (InterlockedCompareExchange(&socket->mode, RTA_FAKE, RTA_UNDECIDED) == RTA_UNDECIDED) {
            RTA_LINE(line);
            rta_text(&line, "RTA: socket ");
            rta_number(&line, socket->serial);
            rta_text(&line, " ConnectAsync wss://rta.xboxlive.com/connect: answered here, connected (ConnectionId ");
            rta_text(&line, socket->session.connection_id);
            rta_text(&line, ").");
            rta_end(&line);
        }
        return rta_completed(RTA_OP_ACTION, 0, out);
    }
    InterlockedCompareExchange(&socket->mode, RTA_REAL, RTA_UNDECIDED);
    return rta_forward(socket->inner_socket, 7, E_NOINTERFACE, (uintptr_t)uri, (uintptr_t)out, 0);
}
static HRESULT STDMETHODCALLTYPE rta_ws_set_header(void *self, void *name, void *value) {
    RtaSocket *socket = (RtaSocket *)rta_head_of(self, 2);
    return rta_forward(socket->inner_socket, 8, E_NOINTERFACE, (uintptr_t)name, (uintptr_t)value, 0);
}
static HRESULT STDMETHODCALLTYPE rta_ws_add_closed(void *self, void *handler, long long *token) {
    RtaSocket *socket = (RtaSocket *)rta_head_of(self, 2);
    return rta_forward(socket->inner_socket, 9, E_NOINTERFACE, (uintptr_t)handler, (uintptr_t)token, 0);
}
static HRESULT STDMETHODCALLTYPE rta_ws_remove_closed(void *self, long long token) {
    RtaSocket *socket = (RtaSocket *)rta_head_of(self, 2);
    return rta_forward(socket->inner_socket, 10, E_NOINTERFACE, (uintptr_t)token, 0, 0);
}
static void rta_socket_closed(RtaSocket *socket, const char *how) {
    if (!InterlockedExchange(&socket->closed, 1)) {
        RTA_LINE(line);
        rta_text(&line, "RTA: socket ");
        rta_number(&line, socket->serial);
        rta_text(&line, " closed by the game (");
        rta_text(&line, how);
        rta_text(&line, ").");
        rta_end(&line);
    }
}
static HRESULT STDMETHODCALLTYPE rta_ws_close_status(void *self, unsigned code, void *reason) {
    RtaSocket *socket = (RtaSocket *)rta_head_of(self, 2);
    if (socket->mode == RTA_FAKE) {
        rta_socket_closed(socket, "IWebSocket.Close");
        return S_OK;
    }
    return rta_forward(socket->inner_socket, 11, E_NOINTERFACE, (uintptr_t)code, (uintptr_t)reason, 0);
}
static void *rta_vt_socket[12];

/* IClosable */
static HRESULT STDMETHODCALLTYPE rta_ws_close(void *self) {
    RtaSocket *socket = (RtaSocket *)rta_head_of(self, 3);
    if (socket->mode == RTA_FAKE) {
        rta_socket_closed(socket, "IClosable.Close");
        return S_OK;
    }
    return socket->inner_closable ? ((HRESULT(STDMETHODCALLTYPE *)(void *))RTA_SLOT(socket->inner_closable, 6))(socket->inner_closable)
                                  : S_OK;
}
/* face 0: the object itself (IInspectable) */
static void *rta_vt_socket_closable[7], *rta_vt_socket_identity[6];

/* A ConnectionId for one socket: a version 4 guid from the cycle counter, the clock, the process, the thread and the socket's own address. */
static void rta_connection_id(RtaSocket *socket, char out[FI_RTA_GUID_CAPACITY]) {
    Sha256Context sha;
    unsigned char digest[32];
    unsigned long long seed[5];
    seed[0] = __builtin_ia32_rdtsc();
    seed[1] = GetTickCount64();
    seed[2] = ((unsigned long long)GetCurrentProcessId() << 32) | GetCurrentThreadId();
    seed[3] = (unsigned long long)(uintptr_t)socket;
    seed[4] = socket->serial;
    sha256_initialize(&sha);
    sha256_update(&sha, (const unsigned char *)seed, sizeof(seed));
    sha256_finalize(&sha, digest);
    fi_rta_guid_text(digest, out);
}

/* The wrapper of one MessageWebSocket Azimuth made; null when it cannot be made (the caller hands the game Azimuth's own). */
static RtaSocket *rta_socket_new(RtaCom *inner) {
    RtaSocket *socket = rta_new(sizeof(*socket), rta_vt_socket_identity, 0);
    if (!socket) return 0;
    socket->head.face[1] = rta_vt_message;
    socket->head.face[2] = rta_vt_socket;
    socket->head.face[3] = rta_vt_socket_closable;
    socket->head.iid[1] = &rta_iid_message_websocket;
    socket->head.iid[2] = &rta_iid_websocket;
    socket->head.iid[3] = &rta_iid_closable;
    socket->head.fallback = inner;
    socket->head.destroy = rta_socket_destroy;
    socket->inner = inner; /* takes over the caller's reference */
    socket->serial = (unsigned)InterlockedIncrement(&rta_socket_serials);
    rta_query_com(inner, &rta_iid_message_websocket, (void **)&socket->inner_message);
    rta_query_com(inner, &rta_iid_websocket, (void **)&socket->inner_socket);
    rta_query_com(inner, &rta_iid_closable, (void **)&socket->inner_closable);
    {
        char id[FI_RTA_GUID_CAPACITY];
        rta_connection_id(socket, id);
        fi_rta_session_init(&socket->session, id);
    }
    return socket;
}

/* ------------------------------------------------------------- factories */
/* MessageWebSocket's IActivationFactory: ActivateInstance wraps what Azimuth's makes. Windows.Storage.Streams.DataWriter's
   IDataWriterFactory: CreateDataWriter over one of our streams makes our writer, over any other stream Azimuth's. Every other
   interface is Azimuth's (`fallback`). */
typedef struct {
    RtaHead head;
    RtaCom *inner; /* Azimuth's factory, the same interface; null: none (only our streams get a writer) */
} RtaFactory;
static void rta_factory_destroy(RtaHead *head) {
    rta_release_com(((RtaFactory *)head)->inner);
}
static HRESULT STDMETHODCALLTYPE rta_factory_activate(void *self, void **out) {
    RtaFactory *factory = (RtaFactory *)rta_head_of(self, 0);
    RtaCom *instance = 0;
    if (!out) return E_POINTER;
    *out = 0;
    if (!factory->inner) return E_NOINTERFACE;
    HRESULT result = ((HRESULT(STDMETHODCALLTYPE *)(void *, void **))RTA_SLOT(factory->inner, 6))(factory->inner, (void **)&instance);
    if (FAILED(result) || !instance) {
        *out = instance;
        return result;
    }
    RtaSocket *socket = rta_socket_new(instance);
    *out = socket ? (void *)&socket->head.face[0] : (void *)instance; /* no wrapper: the game gets Azimuth's, as before */
    return result;
}
static HRESULT STDMETHODCALLTYPE rta_factory_create_writer(void *self, void *stream, void **out) {
    RtaFactory *factory = (RtaFactory *)rta_head_of(self, 0);
    RtaStream *ours = rta_stream_of(stream);
    if (!out) return E_POINTER;
    *out = 0;
    if (!ours) {
        return factory->inner ? ((HRESULT(STDMETHODCALLTYPE *)(void *, void *, void **))RTA_SLOT(factory->inner, 6))(factory->inner, stream,
                                                                                                                     out)
                              : E_NOINTERFACE;
    }
    RtaWriter *writer = rta_new(sizeof(*writer), rta_vt_writer, &rta_iid_data_writer);
    if (!writer) return E_OUTOFMEMORY;
    writer->head.face[1] = rta_vt_writer_closable;
    writer->head.iid[1] = &rta_iid_closable;
    writer->head.destroy = rta_writer_destroy;
    writer->socket = ours->socket;
    if (writer->socket) rta_head_add_ref(&writer->socket->head);
    *out = &writer->head.face[0];
    return S_OK;
}
static void *rta_vt_socket_factory[7], *rta_vt_writer_factory[7];

/* Every vtable: face `face`'s IUnknown slots and IInspectable's, E_NOTIMPL in the others up to `count`. Built once, before the first
   object (the filter below), then only read. */
static void rta_fill(void **vtable, unsigned count, unsigned face) {
    static void *const unknown[RTA_FACES][3] = {
        {RTA_PTR(rta_query0), RTA_PTR(rta_add_ref0), RTA_PTR(rta_release0)},
        {RTA_PTR(rta_query1), RTA_PTR(rta_add_ref1), RTA_PTR(rta_release1)},
        {RTA_PTR(rta_query2), RTA_PTR(rta_add_ref2), RTA_PTR(rta_release2)},
        {RTA_PTR(rta_query3), RTA_PTR(rta_add_ref3), RTA_PTR(rta_release3)}};
    for (unsigned i = 0; i < 3; ++i) vtable[i] = unknown[face][i];
    vtable[3] = RTA_PTR(rta_iids);
    vtable[4] = RTA_PTR(rta_class_name);
    vtable[5] = RTA_PTR(rta_trust);
    for (unsigned i = 6; i < count; ++i) vtable[i] = RTA_PTR(rta_none);
}

static volatile LONG rta_vtables_state; /* 0 not built, 1 building, 2 built */
static void rta_build_vtables(void) {
    if (rta_vtables_state != 2) {
        if (InterlockedCompareExchange(&rta_vtables_state, 1, 0) != 0) {
            while (rta_vtables_state != 2) Sleep(0);
            return;
        }
        rta_fill(rta_vt_op, 9, 0);
        rta_vt_op[6] = RTA_PTR(rta_op_put_completed);
        rta_vt_op[7] = RTA_PTR(rta_op_get_completed);
        rta_vt_op[8] = RTA_PTR(rta_op_get_results);
        rta_fill(rta_vt_op_info, 11, 1);
        rta_vt_op_info[6] = RTA_PTR(rta_op_get_id);
        rta_vt_op_info[7] = RTA_PTR(rta_op_get_status);
        rta_vt_op_info[8] = RTA_PTR(rta_op_get_error);
        rta_vt_op_info[9] = RTA_PTR(rta_nothing); /* Cancel */
        rta_vt_op_info[10] = RTA_PTR(rta_nothing); /* Close */
        rta_fill(rta_vt_reader_closable, 7, 1);
        rta_vt_reader_closable[6] = RTA_PTR(rta_closable_close);
        rta_fill(rta_vt_writer_closable, 7, 1);
        rta_vt_writer_closable[6] = RTA_PTR(rta_closable_close);
        rta_fill(rta_vt_stream_closable, 7, 1);
        rta_vt_stream_closable[6] = RTA_PTR(rta_closable_close);
        rta_fill(rta_vt_reader, 32, 0);
        rta_vt_reader[6] = RTA_PTR(rta_reader_unconsumed);
        rta_vt_reader[7] = RTA_PTR(rta_reader_get_encoding);
        rta_vt_reader[8] = RTA_PTR(rta_reader_put_encoding);
        rta_vt_reader[9] = RTA_PTR(rta_reader_get_order);
        rta_vt_reader[10] = RTA_PTR(rta_reader_put_order);
        rta_vt_reader[11] = RTA_PTR(rta_reader_get_options);
        rta_vt_reader[12] = RTA_PTR(rta_reader_put_options);
        rta_vt_reader[13] = RTA_PTR(rta_reader_read_byte);
        rta_vt_reader[14] = RTA_PTR(rta_reader_read_bytes);
        rta_vt_reader[26] = RTA_PTR(rta_reader_read_string);
        rta_vt_reader[29] = RTA_PTR(rta_reader_load);
        rta_vt_reader[31] = RTA_PTR(rta_reader_detach_stream);
        rta_fill(rta_vt_args, 9, 0);
        rta_vt_args[6] = RTA_PTR(rta_args_message_type);
        rta_vt_args[7] = RTA_PTR(rta_args_reader);
        rta_fill(rta_vt_stream, 8, 0);
        rta_fill(rta_vt_writer, 33, 0);
        rta_vt_writer[6] = RTA_PTR(rta_writer_unstored);
        rta_vt_writer[7] = RTA_PTR(rta_writer_get_encoding);
        rta_vt_writer[8] = RTA_PTR(rta_writer_put_encoding);
        rta_vt_writer[9] = RTA_PTR(rta_writer_get_order);
        rta_vt_writer[10] = RTA_PTR(rta_writer_put_order);
        rta_vt_writer[11] = RTA_PTR(rta_writer_write_byte);
        rta_vt_writer[12] = RTA_PTR(rta_writer_write_bytes);
        rta_vt_writer[27] = RTA_PTR(rta_writer_write_string);
        rta_vt_writer[29] = RTA_PTR(rta_writer_store);
        rta_vt_writer[30] = RTA_PTR(rta_writer_flush);
        rta_vt_writer[32] = RTA_PTR(rta_writer_detach_stream);
        rta_fill(rta_vt_message, 10, 1);
        rta_vt_message[6] = RTA_PTR(rta_ws_get_control);
        rta_vt_message[7] = RTA_PTR(rta_ws_get_information);
        rta_vt_message[8] = RTA_PTR(rta_ws_add_received);
        rta_vt_message[9] = RTA_PTR(rta_ws_remove_received);
        rta_fill(rta_vt_socket, 12, 2);
        rta_vt_socket[6] = RTA_PTR(rta_ws_get_output);
        rta_vt_socket[7] = RTA_PTR(rta_ws_connect);
        rta_vt_socket[8] = RTA_PTR(rta_ws_set_header);
        rta_vt_socket[9] = RTA_PTR(rta_ws_add_closed);
        rta_vt_socket[10] = RTA_PTR(rta_ws_remove_closed);
        rta_vt_socket[11] = RTA_PTR(rta_ws_close_status);
        rta_fill(rta_vt_socket_closable, 7, 3);
        rta_vt_socket_closable[6] = RTA_PTR(rta_ws_close);
        rta_fill(rta_vt_socket_identity, 6, 0);
        rta_fill(rta_vt_socket_factory, 7, 0);
        rta_vt_socket_factory[6] = RTA_PTR(rta_factory_activate);
        rta_fill(rta_vt_writer_factory, 7, 0);
        rta_vt_writer_factory[6] = RTA_PTR(rta_factory_create_writer);
        InterlockedExchange(&rta_vtables_state, 2);
    }
}

static volatile LONG rta_filter_logs;

/* net.c net_get_activation_factory: `*out` is Azimuth's factory for `name` as `iid` (the caller's reference), possibly replaced here.
   1 when it was. Only for a game whose profile has fake_rta. */
int azimuth_rta_filter(const wchar_t *name, const void *iid, void **out) {
    if (!name || !iid || !out || !*out || !fi_game_profile()->fake_rta) return 0;
    rta_build_vtables();
    void *const *vtable = 0;
    const GUID *guid = 0;
    const char *what = 0;
    if (rta_guid_is(iid, &rta_iid_activation_factory) && rta_wide_equal(name, L"Windows.Networking.Sockets.MessageWebSocket")) {
        vtable = rta_vt_socket_factory, guid = &rta_iid_activation_factory, what = "MessageWebSocket";
    } else if (rta_guid_is(iid, &rta_iid_data_writer_factory) && rta_wide_equal(name, L"Windows.Storage.Streams.DataWriter")) {
        vtable = rta_vt_writer_factory, guid = &rta_iid_data_writer_factory, what = "DataWriter (IDataWriterFactory)";
    }
    if (!vtable) return 0;
    RtaFactory *factory = rta_new(sizeof(*factory), vtable, guid);
    if (!factory) return 0;
    factory->head.destroy = rta_factory_destroy;
    factory->inner = (RtaCom *)*out; /* takes over the caller's reference */
    factory->head.fallback = factory->inner;
    *out = &factory->head.face[0];
    if (InterlockedIncrement(&rta_filter_logs) <= 8) {
        RTA_LINE(line);
        rta_text(&line, "RTA: ");
        rta_text(&line, what);
        rta_text(&line, " wrapped; the RTA websocket (wss://rta.xboxlive.com/connect) is answered here, any other socket is Azimuth's.");
        rta_end(&line);
    }
    return 1;
}
