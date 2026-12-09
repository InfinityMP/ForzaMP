/* ForzaMP hook, GPL-3.0-or-later (see LICENSE). */
/* The game's IXMLHTTPRequest2 (net_xhr.h): Open, the headers and the body it sends, Send (which hands the request
   to net_worker on a thread of its own), Abort, the response's headers for the game, and the response stream. */
#include "net_xhr.h"
#include "../forzamp.h"
#include "../../core/logging.h"
#include "../../core/support.h"
#include "net_buffer.h"
#include "net_http.h"
#include "net_capture.h"
#include "net_worker.h"
#include "../winrt/winrt_com.h"

#define NET_HEADER_NOT_FOUND ((HRESULT)0x80072F76L)
#define NET_UNEXPECTED ((HRESULT)0x8000FFFFL)

static const unsigned char net_iid_sequential_stream[16] = {0x30, 0x3a, 0x73, 0x0c, 0x1c, 0x2a,
                                                            0xce, 0x11, 0xad, 0xe5, 0x00, 0xaa,
                                                            0x00, 0x44, 0x77, 0x3d};
volatile LONG net_live_requests; /* IXMLHTTPRequest2 objects not yet destroyed */

/* ------------------------------------------------------- response streams */

typedef struct {
    const SequentialStreamVtbl *lpVtbl;
    volatile LONG references;
    Buffer data;
    size_t position;
} MemoryStream;

static HRESULT STDMETHODCALLTYPE memory_stream_query(SequentialStream *self, REFIID iid,
                                                     void **out) {
    if (!out) {
        return E_POINTER;
    }
    *out = 0;
    if (memory_equal(iid, net_iid_unknown, 16) || memory_equal(iid, net_iid_sequential_stream, 16)) {
        *out = self;
        self->lpVtbl->AddRef(self);
        return S_OK;
    }
    log_append("NETWORK: response stream asked for an interface other than ISequentialStream.\r\n");
    return E_NOINTERFACE;
}

static ULONG STDMETHODCALLTYPE memory_stream_add_ref(SequentialStream *self) {
    return (ULONG)InterlockedIncrement(&((MemoryStream *)self)->references);
}

static ULONG STDMETHODCALLTYPE memory_stream_release(SequentialStream *self) {
    MemoryStream *stream = (MemoryStream *)self;
    LONG left = InterlockedDecrement(&stream->references);
    if (!left) {
        buffer_free(&stream->data);
        net_free(stream);
    }
    return (ULONG)left;
}

static HRESULT STDMETHODCALLTYPE memory_stream_read(SequentialStream *self, void *output,
                                                    ULONG size, ULONG *read) {
    MemoryStream *stream = (MemoryStream *)self;
    size_t available = stream->data.size - stream->position, count = size;
    if (!output && size) {
        return STG_E_INVALIDPOINTER;
    }
    if (count > available) {
        count = available;
    }
    if (count) {
        memory_copy(output, stream->data.data + stream->position, count);
    }
    stream->position += count;
    if (read) {
        *read = (ULONG)count;
    }
    return count == size ? S_OK : S_FALSE;
}

static HRESULT STDMETHODCALLTYPE memory_stream_write(SequentialStream *self, const void *input,
                                                     ULONG size, ULONG *written) {
    (void)self;
    (void)input;
    (void)size;
    if (written) {
        *written = 0;
    }
    return STG_E_ACCESSDENIED;
}

static const SequentialStreamVtbl memory_stream_vtable = {
    memory_stream_query, memory_stream_add_ref, memory_stream_release, memory_stream_read,
    memory_stream_write};

SequentialStream *memory_stream_create(const Buffer *body) {
    MemoryStream *stream = net_alloc(sizeof(*stream));
    if (!stream) {
        return 0;
    }
    stream->lpVtbl = &memory_stream_vtable;
    stream->references = 1;
    if (body->size && !buffer_append(&stream->data, body->data, body->size)) {
        net_free(stream);
        return 0;
    }
    return (SequentialStream *)stream;
}

/* ------------------------------------------------------------ the request */

static void net_request_destroy(NetRequest *request) {
    if (request->callback) {
        request->callback->lpVtbl->Release(request->callback);
    }
    if (request->custom_stream) {
        request->custom_stream->lpVtbl->Release(request->custom_stream);
    }
    buffer_free(&request->method);
    buffer_free(&request->url);
    buffer_free(&request->request_headers);
    buffer_free(&request->request_body);
    buffer_free(&request->status_text);
    buffer_free(&request->response_headers);
    buffer_free(&request->response_body);
    net_free(request);
    InterlockedDecrement(&net_live_requests);
}

HRESULT STDMETHODCALLTYPE net_request_query(NetRequest *self, REFIID iid, void **out) {
    if (!out) {
        return E_POINTER;
    }
    *out = 0;
    if (memory_equal(iid, net_iid_unknown, 16) || memory_equal(iid, net_iid_xhr2, 16) ||
        memory_equal(iid, net_iid_agile, 16)) {
        *out = self;
        InterlockedIncrement(&self->references);
        return S_OK;
    }
    return E_NOINTERFACE;
}

static ULONG STDMETHODCALLTYPE net_request_add_ref(NetRequest *self) {
    return (ULONG)InterlockedIncrement(&self->references);
}

ULONG STDMETHODCALLTYPE net_request_release(NetRequest *self) {
    LONG left = InterlockedDecrement(&self->references);
    if (!left) {
        net_request_destroy(self);
    }
    return (ULONG)left;
}

static HRESULT STDMETHODCALLTYPE net_request_open(NetRequest *self, const WCHAR *method,
                                                  const WCHAR *url, XhrCallback *callback,
                                                  const WCHAR *user, const WCHAR *password,
                                                  const WCHAR *proxy_user,
                                                  const WCHAR *proxy_password) {
    (void)user;
    (void)password;
    (void)proxy_user;
    (void)proxy_password;
    if (!method || !url || !callback) {
        return E_INVALIDARG;
    }
    if (self->sent || InterlockedCompareExchange(&self->opened, 1, 0)) {
        return NET_UNEXPECTED;
    }
    if (!buffer_append_wide(&self->method, method) || !buffer_append_wide(&self->url, url)) {
        InterlockedExchange(&self->opened, 0);
        return E_OUTOFMEMORY;
    }
    callback->lpVtbl->AddRef(callback);
    self->callback = callback;
    net_log_open(self);
    return S_OK;
}

static HRESULT STDMETHODCALLTYPE net_request_set_header(NetRequest *self, const WCHAR *name,
                                                        const WCHAR *value) {
    if (!name || !*name) {
        return E_INVALIDARG;
    }
    if (!buffer_append_wide(&self->request_headers, name) ||
        !buffer_append_wide(&self->request_headers, L": ") ||
        !buffer_append_wide(&self->request_headers, value ? value : L"") ||
        !buffer_append_wide(&self->request_headers, L"\r\n")) {
        return E_OUTOFMEMORY;
    }
    return S_OK;
}

static int net_read_body(NetRequest *request, SequentialStream *body, ULONGLONG size) {
    unsigned char chunk[2048];
    ULONGLONG total = 0;
    if (!body || !size) {
        return 1; /* XHR2: size 0 means no body. */
    }
    if (size > NET_MAX_BODY) {
        return 0;
    }
    while (total < size) {
        ULONG want = sizeof(chunk), got = 0;
        if (size && size - total < want) {
            want = (ULONG)(size - total);
        }
        HRESULT result = body->lpVtbl->Read(body, chunk, want, &got);
        if (FAILED(result)) {
            return 0;
        }
        if (got && !buffer_append(&request->request_body, chunk, got)) {
            return 0;
        }
        total += got;
        if (!got || result == S_FALSE) {
            break;
        }
    }
    return 1;
}

int net_write_all(SequentialStream *stream, const unsigned char *data, size_t size) {
    while (size) {
        ULONG chunk = size > 0x40000000u ? 0x40000000u : (ULONG)size, written = 0;
        HRESULT result = stream->lpVtbl->Write(stream, data, chunk, &written);
        if (FAILED(result) || !written || written > chunk) {
            return 0;
        }
        data += written;
        size -= written;
    }
    return 1;
}

/* Send: once it returns S_OK the game gets exactly one final callback (the worker's), even when the
   body could not be read; when it fails (never opened, sent twice, no thread at all) there is none,
   as the XHR contract has it, and the reason is logged (once per kind: a game that misuses the
   object could repeat it). */
static HRESULT STDMETHODCALLTYPE net_request_send(NetRequest *self, SequentialStream *body,
                                                  ULONGLONG size) {
    static volatile LONG unopened_logged, twice_logged, body_logged, thread_logged;
    if (!self->opened || !self->callback) {
        net_log_once(&unopened_logged, "NETWORK: Send before Open: refused (no callback to answer).\r\n");
        return NET_UNEXPECTED;
    }
    if (InterlockedCompareExchange(&self->sent, 1, 0)) {
        net_log_once(&twice_logged, "NETWORK: a second Send of one request: refused (the first one answers).\r\n");
        return NET_UNEXPECTED;
    }
    self->traced = net_trace_wanted(self);
    net_trace(self, "send", 0, 0);
    /* a game thread, after the player's ExtraOptions (if any) has run */
    fi_game_callback_from("the game's first network request");
    if (!net_read_body(self, body, size)) {
        net_log_once(&body_logged, "NETWORK: a request body could not be read: the game gets OnError(E_FAIL).\r\n");
        self->send_error = E_FAIL; /* the worker answers it, on its own thread as always */
    }
    InterlockedIncrement(&self->references);
    HANDLE thread = CreateThread(NULL, 0, net_worker, self, 0, NULL);
    if (thread) {
        CloseHandle(thread);
    } else if (!QueueUserWorkItem(net_worker, self, WT_EXECUTELONGFUNCTION)) {
        HRESULT result = HRESULT_FROM_WIN32(GetLastError());
        InterlockedDecrement(&self->references); /* the caller still holds its own */
        net_log_once(&thread_logged, "NETWORK: no thread for a request: its Send fails (no callback).\r\n");
        net_trace(self, "send", 1, result);
        return result;
    }
    net_trace(self, "send", 1, S_OK);
    return S_OK;
}

static HRESULT STDMETHODCALLTYPE net_request_abort(NetRequest *self) {
    InterlockedExchange(&self->aborted, 1);
    return S_OK;
}

static HRESULT STDMETHODCALLTYPE net_request_set_cookie(NetRequest *self, const void *cookie,
                                                        DWORD *state) {
    (void)self;
    (void)cookie;
    if (state) {
        *state = 0;
    }
    return S_OK;
}

static HRESULT STDMETHODCALLTYPE net_request_set_stream(NetRequest *self,
                                                        SequentialStream *stream) {
    if (self->custom_stream) {
        self->custom_stream->lpVtbl->Release(self->custom_stream);
    }
    self->custom_stream = stream;
    if (stream) {
        stream->lpVtbl->AddRef(stream);
        log_append("NETWORK: a request uses a custom response stream.\r\n");
    }
    return S_OK;
}

static HRESULT STDMETHODCALLTYPE net_request_set_property(NetRequest *self, int property,
                                                          ULONGLONG value) {
    if (property == NET_XHR_PROP_TIMEOUT) {
        self->timeout_ms = value > 0x7fffffffu ? 0x7fffffffu : (DWORD)value;
    }
    return S_OK;
}

static HRESULT net_copy_for_caller(const wchar_t *text, size_t length, WCHAR **out) {
    WCHAR *copy = net_task_alloc((length + 1) * sizeof(WCHAR));
    if (!copy) {
        return E_OUTOFMEMORY;
    }
    if (length) {
        memory_copy(copy, text, length * sizeof(WCHAR));
    }
    copy[length] = 0;
    *out = copy;
    return S_OK;
}

static HRESULT STDMETHODCALLTYPE net_request_all_headers(NetRequest *self, WCHAR **headers) {
    if (!headers) {
        return E_POINTER;
    }
    *headers = 0;
    return net_copy_for_caller(buffer_wide(&self->response_headers),
                               self->response_headers.size / sizeof(wchar_t), headers);
}

static HRESULT STDMETHODCALLTYPE net_request_get_cookie(NetRequest *self, const WCHAR *url,
                                                        const WCHAR *name, DWORD flags,
                                                        DWORD *count, void **cookies) {
    (void)self;
    (void)url;
    (void)name;
    (void)flags;
    if (count) {
        *count = 0;
    }
    if (cookies) {
        *cookies = 0;
    }
    return S_OK;
}

static HRESULT STDMETHODCALLTYPE net_request_header(NetRequest *self, const WCHAR *name,
                                                    WCHAR **value) {
    if (!name || !value) {
        return E_POINTER;
    }
    *value = 0;
    size_t name_length = wide_length(name);
    for (const wchar_t *line = buffer_wide(&self->response_headers); *line;) {
        size_t length = 0;
        while (line[length] && line[length] != L'\n') {
            ++length;
        }
        if (length > name_length && line[name_length] == L':' &&
            wide_starts_ignore_case(line, length, name)) {
            size_t start = name_length + 1, end = length;
            while (start < end && line[start] == L' ') {
                ++start;
            }
            while (end > start && (line[end - 1] == L'\r' || line[end - 1] == L' ')) {
                --end;
            }
            return net_copy_for_caller(line + start, end - start, value);
        }
        line += line[length] ? length + 1 : length;
    }
    return NET_HEADER_NOT_FOUND;
}

const NetRequestVtbl net_request_vtable = {
    net_request_query,        net_request_add_ref,     net_request_release,
    net_request_open,         net_request_send,        net_request_abort,
    net_request_set_cookie,   net_request_set_stream,  net_request_set_property,
    net_request_set_header,   net_request_all_headers, net_request_get_cookie,
    net_request_header};
