#include "../../test_declarations.h"
#include "../../../../src/forzamp/net/net.c"
/* the modules the tests reach through this adapter */
#include "../../../../src/forzamp/net/net_capture.h"
#include "../../../../src/forzamp/net/net_answers.h"
#include "../../../../src/forzamp/net/net_forward.h"
/* tests/game_patch_test.c: the host writes of this module on a mapped azimuth.exe. */
int fi_test_net_host(unsigned char *host) {
    net_mode = NET_MODE_PROXY; /* what Infinity Launcher's start does */
    net_azimuth_base = host;
    int hook = net_install_co_create(host);
    if (net_offsets) {
        net_install_trace();
    }
    return hook;
}
/* tests/v4_launch_test.c: the network settings as the start reads them (Infinity Launcher's start: proxy, no server yet). */
int fi_test_net_read(void) {
    net_read_settings(L".");
    return net_mode == NET_MODE_PROXY;
}
/* tests/v4_launch_test.c (4.0, FH3): the map-row decision as the start makes it right after the network settings (net.c
   net_map_rows_wanted: Infinity Launcher's start). */
int fi_test_net_map_rows(void) {
    return net_map_rows_wanted();
}
/* tests/net_bound_test.c, net_deadline_test.c, net_tier_test.c: the network layer on its own, pointed at a test server.
   Test-only switch (the shipped hook has no standalone network mode: online only through Infinity Launcher's online.ini):
   the start's settings as net_read_settings reads them, then proxy on and the server set as a seat answer sets it. */
__declspec(dllexport) int Fh2TestNetSetup(const wchar_t *server) {
    char narrow[256];
    size_t n = 0;
    while (server[n] && n + 1 < sizeof(narrow)) {
        narrow[n] = (char)server[n];
        ++n;
    }
    narrow[n] = 0;
    fi_test_cfg_network_on();
    net_read_settings(L".");
    net_mode = NET_MODE_PROXY;
    return azimuth_net_set_launch_server(narrow);
}

/* tests/net_tier_test.c: a launcher start (fi_launch_protocol) whose session is in `state`
   (launch.c fi_test_launch_session: 1 live, 2 token expired, 0 offline), with the ticket's server, session token and XUID.
   As at a real start, the server is the one the seat names (azimuth_net_set_launch_server). */
__declspec(dllexport) int Fh2TestNetLaunchSetup(const char *server, const char *token, const char *xuid, int state) {
    wchar_t wide[256];
    size_t n = text_length(server);
    if (n >= ARRAY_COUNT(wide)) return 0;
    for (size_t i = 0; i <= n; ++i) wide[i] = (wchar_t)(unsigned char)server[i];
    (void)wide;
    fi_test_cfg_network_on();
    fi_test_cfg_set_launch(FI_LAUNCH_PROTOCOL);
    net_read_settings(L".");
    if (net_server_host[0] || !fi_launch_protocol()) return 0; /* no server until the seat names one */
    fi_test_launch_session(token, state);
    fi_test_account_xuid(xuid);
    return net_mode == NET_MODE_PROXY && azimuth_net_set_launch_server(server) && fi_launch_live() == (state == 1);
}

/* One game request through the same steps as net_worker: the HTTP status the game would get
   (0 when nothing answered), the body's first bytes in `body` (`*size` its length). */
__declspec(dllexport) unsigned Fh2TestNetRequest(const wchar_t *method, const wchar_t *url, const wchar_t *headers,
                                                 unsigned char *body, unsigned capacity, unsigned *size) {
    NetRequest *request = net_alloc(sizeof(NetRequest));
    if (!request) {
        return 0;
    }
    InterlockedIncrement(&net_live_requests); /* net_request_destroy counts it out */
    request->lpVtbl = 0;
    request->references = 1;
    buffer_append_wide(&request->method, method);
    buffer_append_wide(&request->url, url);
    for (const wchar_t *h = headers; h && *h;) {
        const wchar_t *end = h;
        while (*end && *end != L'|') {
            ++end;
        }
        buffer_append(&request->request_headers, h, (size_t)(end - h) * sizeof(wchar_t));
        buffer_append_wide(&request->request_headers, L"\r\n");
        h = *end ? end + 1 : end;
    }
    HRESULT error = NET_OFFLINE_ERROR;
    int answered = net_answer_without_profile(request) || net_answer_foreign(request) || net_answer_livery(request) ||
                   net_hold_progress(request) || net_answer_backoff(request) || net_forward_noted(request, &error);
    if (answered && fi_launch_protocol() && fi_game_ops()->livery_answer) {
        fi_game_ops()->livery_answer(buffer_wide(&request->request_headers), request->request_body.data, request->request_body.size,
                        (unsigned)request->status, request->response_body.data, request->response_body.size);
    }
    unsigned status = answered ? request->status : 0;
    unsigned n = (unsigned)(request->response_body.size < capacity ? request->response_body.size : capacity);
    if (n) {
        memory_copy(body, request->response_body.data, n);
    }
    *size = (unsigned)request->response_body.size;
    net_request_release(request);
    return status;
}

/* tests/net_bound_test.c (T32): the game's own path through the XHR object (CoCreateInstance, Open,
   SetProperty timeout, Send, the worker, the callbacks), with Abort and Release while in flight.
   `abort`: 0 never, 1 right after Send, n > 1 after n - 1 ms. */
typedef struct TestXhr TestXhr;
typedef struct {
    HRESULT(STDMETHODCALLTYPE *QueryInterface)(TestXhr *, REFIID, void **);
    ULONG(STDMETHODCALLTYPE *AddRef)(TestXhr *);
    ULONG(STDMETHODCALLTYPE *Release)(TestXhr *);
    HRESULT(STDMETHODCALLTYPE *OnRedirect)(TestXhr *, NetRequest *, const WCHAR *);
    HRESULT(STDMETHODCALLTYPE *OnHeadersAvailable)(TestXhr *, NetRequest *, DWORD, const WCHAR *);
    HRESULT(STDMETHODCALLTYPE *OnDataAvailable)(TestXhr *, NetRequest *, SequentialStream *);
    HRESULT(STDMETHODCALLTYPE *OnResponseReceived)(TestXhr *, NetRequest *, SequentialStream *);
    HRESULT(STDMETHODCALLTYPE *OnError)(TestXhr *, NetRequest *, HRESULT);
} TestXhrVtbl;
struct TestXhr {
    const TestXhrVtbl *lpVtbl;
    volatile LONG references, outcome, finals; /* outcome 1 a response, 2 an error; finals: final callbacks */
    HANDLE done;
    HRESULT error;
    DWORD status;
    NetRequest *request; /* the game's reference, or 0 once released */
};
static HRESULT STDMETHODCALLTYPE test_xhr_query(TestXhr *self, REFIID iid, void **out) {
    (void)iid;
    InterlockedIncrement(&self->references);
    *out = self;
    return S_OK;
}
static ULONG STDMETHODCALLTYPE test_xhr_add_ref(TestXhr *self) { return (ULONG)InterlockedIncrement(&self->references); }
static ULONG STDMETHODCALLTYPE test_xhr_release(TestXhr *self) { return (ULONG)InterlockedDecrement(&self->references); }
static HRESULT STDMETHODCALLTYPE test_xhr_redirect(TestXhr *self, NetRequest *r, const WCHAR *u) {
    (void)self; (void)r; (void)u;
    return S_OK;
}
static HRESULT STDMETHODCALLTYPE test_xhr_headers(TestXhr *self, NetRequest *r, DWORD status, const WCHAR *t) {
    (void)r; (void)t;
    self->status = status;
    return S_OK;
}
static HRESULT STDMETHODCALLTYPE test_xhr_data(TestXhr *self, NetRequest *r, SequentialStream *s) {
    (void)self; (void)r; (void)s;
    return S_OK;
}
static HRESULT STDMETHODCALLTYPE test_xhr_received(TestXhr *self, NetRequest *r, SequentialStream *s) {
    (void)r; (void)s;
    InterlockedIncrement(&self->finals);
    InterlockedExchange(&self->outcome, 1);
    SetEvent(self->done);
    return S_OK;
}
static HRESULT STDMETHODCALLTYPE test_xhr_error(TestXhr *self, NetRequest *r, HRESULT error) {
    (void)r;
    self->error = error;
    InterlockedIncrement(&self->finals);
    InterlockedExchange(&self->outcome, 2);
    SetEvent(self->done);
    return S_OK;
}
static const TestXhrVtbl test_xhr_vtable = {test_xhr_query,   test_xhr_add_ref, test_xhr_release,  test_xhr_redirect,
                                            test_xhr_headers, test_xhr_data,    test_xhr_received, test_xhr_error};

/* One request as the game makes it: 0 when it could not be sent. `abort` calls Abort right after
   Send; `release` drops the game's reference right after (both while the worker runs). */
__declspec(dllexport) TestXhr *Fh2TestXhrStart(const wchar_t *method, const wchar_t *url, unsigned timeout_ms, int abort,
                                               int release) {
    TestXhr *self = net_alloc(sizeof(TestXhr));
    if (!self) return 0;
    self->lpVtbl = &test_xhr_vtable;
    self->references = 1;
    self->done = CreateEventW(0, TRUE, FALSE, 0);
    NetRequest *request = 0;
    if (FAILED(net_co_create_instance((REFCLSID)(const void *)net_clsid_xhr, 0, NET_CLSCTX_INPROC_SERVER,
                                      (REFIID)(const void *)net_iid_xhr2, (void **)&request)) || !request) {
        return 0;
    }
    if (FAILED(request->lpVtbl->Open(request, method, url, (XhrCallback *)(void *)self, 0, 0, 0, 0)) ||
        (timeout_ms && FAILED(request->lpVtbl->SetProperty(request, NET_XHR_PROP_TIMEOUT, timeout_ms))) ||
        FAILED(request->lpVtbl->Send(request, 0, 0))) {
        request->lpVtbl->Release(request);
        return 0;
    }
    if (abort > 1) Sleep((DWORD)abort - 1); /* in flight: the worker is past its first steps */
    if (abort) request->lpVtbl->Abort(request);
    if (release) {
        request->lpVtbl->Release(request);
        request = 0;
    }
    self->request = request;
    return self;
}

/* Waits up to `ms` for the final callback: 0 none yet, 1 a response (`*status`), 2 an error (`*error`). */
__declspec(dllexport) int Fh2TestXhrWait(TestXhr *self, unsigned ms, unsigned *status, unsigned *error) {
    WaitForSingleObject(self->done, ms);
    *status = self->status;
    *error = (unsigned)self->error;
    return (int)self->outcome;
}

/* The final callbacks seen, and whether the worker gave back its callback reference (1 left). */
__declspec(dllexport) int Fh2TestXhrFinals(TestXhr *self, int *callback_released) {
    *callback_released = self->references == 1;
    return (int)self->finals;
}

__declspec(dllexport) void Fh2TestXhrFree(TestXhr *self) {
    if (self->request) self->request->lpVtbl->Release(self->request);
    CloseHandle(self->done);
    net_free(self);
}

/* tests/net_deadline_test.c: the hook's forward deadline in ms (0: computed, as in the game). */
__declspec(dllexport) void Fh2TestNetForwardDeadline(unsigned ms) { net_forward_deadline_test_ms = ms; }

/* IXMLHTTPRequest2 objects alive in the hook; forwards that ended without an answer. */
__declspec(dllexport) int Fh2TestNetLive(void) { return (int)net_live_requests; }
__declspec(dllexport) int Fh2TestNetFailures(void) { return (int)net_failures; }
__declspec(dllexport) void Fh2TestLogHere(void) { log_set_directory(L"."); }

/* tests/launch_test.c (OD-239 8, T-1111-AZIMUTH): a synthetic game image, handed over as ExtraOptions' game-map callback does,
   holding the selected game's Azimuth save row's original bytes (`corrupt`: its last byte off); then that row's bytes as they
   are after the handshake. */
static unsigned char *test_azimuth_image;
__declspec(dllexport) int Fh2TestAzimuthSaveImage(int corrupt) {
    const FiGamePatch *row = fi_game_profile()->azimuth_save_patches;
    if (!row || !fi_game_profile()->azimuth_save_patch_count) return 0;
    test_azimuth_image = VirtualAlloc(0, row->rva + row->size, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE);
    if (!test_azimuth_image) return 0;
    memory_copy(test_azimuth_image + row->rva, row->original, row->size);
    if (corrupt) test_azimuth_image[row->rva + row->size - 1] ^= 0x01;
    fi_game_selected_image = test_azimuth_image;
    return 1;
}
__declspec(dllexport) unsigned Fh2TestAzimuthSaveBytes(unsigned char *out, unsigned cap) {
    const FiGamePatch *row = fi_game_profile()->azimuth_save_patches;
    if (!row || !test_azimuth_image || cap < row->size) return 0;
    memory_copy(out, test_azimuth_image + row->rva, row->size);
    return row->size;
}
