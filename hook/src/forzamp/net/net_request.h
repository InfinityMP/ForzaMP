/* ForzaMP hook, GPL-3.0-or-later (see LICENSE). */
/* The game's request (IXMLHTTPRequest2, net_xhr.c), as every network module sees it: types only. */
#ifndef FI_NET_REQUEST_H
#define FI_NET_REQUEST_H
#include "../../core/forzamp_base.h"
#include "net_buffer.h"

#define NET_OFFLINE_ERROR ((HRESULT)0x800C0005L) /* INET_E_RESOURCE_NOT_FOUND */
#define NET_MAX_BODY (64u << 20)
#define NET_XHR_PROP_TIMEOUT 2

typedef struct SequentialStream SequentialStream;
typedef struct {
    HRESULT(STDMETHODCALLTYPE *QueryInterface)(SequentialStream *, REFIID, void **);
    ULONG(STDMETHODCALLTYPE *AddRef)(SequentialStream *);
    ULONG(STDMETHODCALLTYPE *Release)(SequentialStream *);
    HRESULT(STDMETHODCALLTYPE *Read)(SequentialStream *, void *, ULONG, ULONG *);
    HRESULT(STDMETHODCALLTYPE *Write)(SequentialStream *, const void *, ULONG, ULONG *);
} SequentialStreamVtbl;
struct SequentialStream {
    const SequentialStreamVtbl *lpVtbl;
};

typedef struct NetRequest NetRequest;
typedef struct XhrCallback XhrCallback;
typedef struct {
    HRESULT(STDMETHODCALLTYPE *QueryInterface)(XhrCallback *, REFIID, void **);
    ULONG(STDMETHODCALLTYPE *AddRef)(XhrCallback *);
    ULONG(STDMETHODCALLTYPE *Release)(XhrCallback *);
    HRESULT(STDMETHODCALLTYPE *OnRedirect)(XhrCallback *, NetRequest *, const WCHAR *);
    HRESULT(STDMETHODCALLTYPE *OnHeadersAvailable)(XhrCallback *, NetRequest *, DWORD,
                                                   const WCHAR *);
    HRESULT(STDMETHODCALLTYPE *OnDataAvailable)(XhrCallback *, NetRequest *, SequentialStream *);
    HRESULT(STDMETHODCALLTYPE *OnResponseReceived)(XhrCallback *, NetRequest *,
                                                   SequentialStream *);
    HRESULT(STDMETHODCALLTYPE *OnError)(XhrCallback *, NetRequest *, HRESULT);
} XhrCallbackVtbl;
struct XhrCallback {
    const XhrCallbackVtbl *lpVtbl;
};

typedef struct {
    HRESULT(STDMETHODCALLTYPE *QueryInterface)(NetRequest *, REFIID, void **);
    ULONG(STDMETHODCALLTYPE *AddRef)(NetRequest *);
    ULONG(STDMETHODCALLTYPE *Release)(NetRequest *);
    HRESULT(STDMETHODCALLTYPE *Open)(NetRequest *, const WCHAR *, const WCHAR *, XhrCallback *,
                                     const WCHAR *, const WCHAR *, const WCHAR *, const WCHAR *);
    HRESULT(STDMETHODCALLTYPE *Send)(NetRequest *, SequentialStream *, ULONGLONG);
    HRESULT(STDMETHODCALLTYPE *Abort)(NetRequest *);
    HRESULT(STDMETHODCALLTYPE *SetCookie)(NetRequest *, const void *, DWORD *);
    HRESULT(STDMETHODCALLTYPE *SetCustomResponseStream)(NetRequest *, SequentialStream *);
    HRESULT(STDMETHODCALLTYPE *SetProperty)(NetRequest *, int, ULONGLONG);
    HRESULT(STDMETHODCALLTYPE *SetRequestHeader)(NetRequest *, const WCHAR *, const WCHAR *);
    HRESULT(STDMETHODCALLTYPE *GetAllResponseHeaders)(NetRequest *, WCHAR **);
    HRESULT(STDMETHODCALLTYPE *GetCookie)(NetRequest *, const WCHAR *, const WCHAR *, DWORD,
                                          DWORD *, void **);
    HRESULT(STDMETHODCALLTYPE *GetResponseHeader)(NetRequest *, const WCHAR *, WCHAR **);
} NetRequestVtbl;

struct NetRequest {
    const NetRequestVtbl *lpVtbl;
    volatile LONG references, sent, aborted, opened;
    volatile LONG timed_out;      /* the hook's forward deadline passed (net_forward_bounded) */
    volatile LONG failure_logged; /* its "no answer" line is written (once, by the worker or the forward) */
    LONG traced;                  /* diagnostics lines for this request (net_trace) */
    HRESULT send_error;           /* Send could not take the request: the worker answers OnError with it */
    void *volatile http_handle;   /* the forward's WinHTTP request handle while it is open; closed by whoever takes it */
    LONG id;
    DWORD timeout_ms;
    Buffer method, url, request_headers, request_body;
    XhrCallback *callback;
    SequentialStream *custom_stream;
    DWORD status;
    Buffer status_text, response_headers, response_body;
};

/* net_xhr.c: a reference given back (the last one destroys the request); the requests not yet destroyed. */
ULONG STDMETHODCALLTYPE net_request_release(NetRequest *self);
extern volatile LONG net_live_requests;
#endif
