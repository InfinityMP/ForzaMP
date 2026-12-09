/* ForzaMP hook, GPL-3.0-or-later (see LICENSE). */
/* Free roam's COM plumbing (freeroam_com.h): the interface ids, the heap, completed WinRT operations and the
   wrapper that forwards an Azimuth object's slots and replaces a few. */
#include "freeroam_com.h"
#include "../forzamp.h"
#include "../../core/support.h"

const GUID fr_iid_unknown = {0x00000000, 0x0000, 0x0000, {0xc0, 0, 0, 0, 0, 0, 0, 0x46}};
const GUID fr_iid_inspectable = {0xaf86e2e0, 0xb12d, 0x4c6a, {0x9c, 0x5a, 0xd7, 0xaa, 0x65, 0x10, 0x1e, 0x90}};
const GUID fr_iid_agile = {0x94ea2b94, 0xe9cc, 0x49e0, {0xc0, 0xff, 0xee, 0x64, 0xca, 0x8f, 0x5b, 0x90}};
const GUID fr_iid_async_info = {0x00000036, 0x0000, 0x0000, {0xc0, 0, 0, 0, 0, 0, 0, 0x46}};
const GUID fr_iid_qos_statics = {0xe58ad357, 0xb957, 0x4cce, {0x92, 0xad, 0x83, 0x30, 0xfb, 0x13, 0x35, 0x2e}};
const GUID fr_iid_address_statics = {0x02addb0f, 0x4880, 0x4b1e, {0x98, 0xb8, 0xee, 0x63, 0x8a, 0xd8, 0x9b, 0x55}};
const GUID fr_iid_template_statics = {0x46745a18, 0x697a, 0x47e1, {0xbb, 0x62, 0xcc, 0x71, 0xde, 0x0f, 0xdd, 0x8c}};
const GUID fr_iid_party_statics = {0xe6110c4c, 0x3660, 0x4230, {0x98, 0x80, 0x20, 0x8b, 0x14, 0x9a, 0x3c, 0xa4}};
/* Three more statics interfaces the game asks Windows.Xbox.Multiplayer.Party for, and
   ISystemUIStatics: observed only (see "observation" below). */
const GUID fr_iid_party_4b90 = {0x4b907f32, 0x9165, 0x4193, {0x9c, 0xce, 0x1d, 0x5c, 0xcd, 0xdd, 0x06, 0x0e}};
const GUID fr_iid_party_1594 = {0x15946429, 0x17a1, 0x4fdf, {0x9d, 0x67, 0x76, 0x6e, 0xd0, 0xf4, 0xb8, 0x68}};
const GUID fr_iid_party_8752 = {0x87521843, 0x2298, 0x43c4, {0x81, 0xf1, 0xc7, 0xc5, 0x0a, 0xb7, 0x94, 0xe1}};
const GUID fr_iid_system_ui_statics = {0x1a0dd80e, 0x3f9d, 0x4cfa, {0x8e, 0x50, 0x0e, 0x2e, 0xbd, 0x1a, 0xa7, 0x2f}};
/* IIterable<Windows.Xbox.Networking.QualityOfServiceMeasurement> */
const GUID fr_iid_qos_iterable = {0x36a3a9bb, 0x712a, 0x5297, {0xb5, 0xa0, 0xec, 0xdc, 0x0c, 0xb2, 0x4b, 0x9f}};

/* ---------------------------------------------------------------- helpers */

void *fr_alloc(size_t size) {
    return HeapAlloc(GetProcessHeap(), HEAP_ZERO_MEMORY, size);
}

void fr_free(void *pointer) {
    if (pointer) {
        HeapFree(GetProcessHeap(), 0, pointer);
    }
}

int fr_guid_is(REFIID iid, const GUID *guid) {
    return iid && memory_equal(iid, guid, sizeof(GUID));
}

/* IUnknown's family of classic COM interfaces (IMarshal, IWeakReferenceSource...): refused. */
int fr_is_classic_com(REFIID iid) {
    const unsigned char *id = (const unsigned char *)iid;
    static const unsigned char tail[12] = {0, 0, 0, 0, 0xc0, 0, 0, 0, 0, 0, 0, 0x46};
    return !fr_guid_is(iid, &fr_iid_unknown) && memory_equal(id + 4, tail, sizeof(tail));
}

/* ------------------------------------------------------ completed operations */
/* IAsyncOperation<T> / IAsyncAction already completed: the operation interface at +0,
   IAsyncInfo at +8. Every interface the caller asks for except IAsyncInfo and classic COM
   is the operation itself (the IIDs are generic instances this build does not spell out). */

typedef struct FrOperation FrOperation;
struct FrOperation {
    void *const *operation;
    void *const *info;
    volatile LONG references, handler_set;
    unsigned id;
    FrCom *result; /* null for an action */
    FrCom *handler;
};
static volatile LONG fr_operation_ids;

static FrOperation *fr_op(void *self, int info) {
    return (FrOperation *)((unsigned char *)self - (info ? sizeof(void *) : 0));
}

static HRESULT fr_op_query(FrOperation *op, REFIID iid, void **out) {
    if (!out) {
        return E_POINTER;
    }
    *out = 0;
    if (fr_guid_is(iid, &fr_iid_async_info)) {
        *out = &op->info;
    } else if (fr_is_classic_com(iid)) {
        return E_NOINTERFACE;
    } else {
        *out = &op->operation;
    }
    InterlockedIncrement(&op->references);
    return S_OK;
}
static ULONG fr_op_release(FrOperation *op) {
    LONG left = InterlockedDecrement(&op->references);
    if (!left) {
        if (op->handler) {
            op->handler->lpVtbl->Release(op->handler);
        }
        if (op->result) {
            op->result->lpVtbl->Release(op->result);
        }
        fr_free(op);
    }
    return (ULONG)left;
}
static HRESULT STDMETHODCALLTYPE fr_opa_query(void *s, REFIID i, void **o) { return fr_op_query(fr_op(s, 0), i, o); }
static ULONG STDMETHODCALLTYPE fr_opa_add_ref(void *s) { return (ULONG)InterlockedIncrement(&fr_op(s, 0)->references); }
static ULONG STDMETHODCALLTYPE fr_opa_release(void *s) { return fr_op_release(fr_op(s, 0)); }
static HRESULT STDMETHODCALLTYPE fr_opi_query(void *s, REFIID i, void **o) { return fr_op_query(fr_op(s, 1), i, o); }
static ULONG STDMETHODCALLTYPE fr_opi_add_ref(void *s) { return (ULONG)InterlockedIncrement(&fr_op(s, 1)->references); }
static ULONG STDMETHODCALLTYPE fr_opi_release(void *s) { return fr_op_release(fr_op(s, 1)); }

HRESULT STDMETHODCALLTYPE fr_iids(void *self, ULONG *count, void **iids) {
    (void)self;
    if (count) *count = 0;
    if (iids) *iids = 0;
    return S_OK;
}
HRESULT STDMETHODCALLTYPE fr_class_name(void *self, void **name) {
    (void)self;
    if (name) *name = 0;
    return S_OK;
}
HRESULT STDMETHODCALLTYPE fr_trust(void *self, int *level) {
    (void)self;
    if (level) *level = 0;
    return S_OK;
}

typedef HRESULT(STDMETHODCALLTYPE *FrInvokeFn)(FrCom *, void *, int);
static HRESULT STDMETHODCALLTYPE fr_op_put_completed(void *self, FrCom *handler) {
    FrOperation *op = fr_op(self, 0);
    if (InterlockedCompareExchange(&op->handler_set, 1, 0)) {
        return FR_E_ILLEGAL_DELEGATE;
    }
    if (handler) {
        handler->lpVtbl->AddRef(handler);
        op->handler = handler;
        /* Already complete: WinRT invokes the handler right away. */
        ((FrInvokeFn)((void *const *)(const void *)handler->lpVtbl)[3])(handler, &op->operation, 1);
    }
    return S_OK;
}
static HRESULT STDMETHODCALLTYPE fr_op_get_completed(void *self, FrCom **handler) {
    FrOperation *op = fr_op(self, 0);
    if (!handler) {
        return E_POINTER;
    }
    *handler = op->handler;
    if (op->handler) {
        op->handler->lpVtbl->AddRef(op->handler);
    }
    return S_OK;
}
static HRESULT STDMETHODCALLTYPE fr_op_get_results(void *self, FrCom **result) {
    FrOperation *op = fr_op(self, 0);
    if (!op->result) {
        return S_OK; /* IAsyncAction::GetResults takes no argument */
    }
    if (!result) {
        return E_POINTER;
    }
    op->result->lpVtbl->AddRef(op->result);
    *result = op->result;
    return S_OK;
}
static HRESULT STDMETHODCALLTYPE fr_op_get_id(void *self, unsigned *id) {
    if (!id) return E_POINTER;
    *id = fr_op(self, 1)->id;
    return S_OK;
}
static HRESULT STDMETHODCALLTYPE fr_op_get_status(void *self, int *status) {
    (void)self;
    if (!status) return E_POINTER;
    *status = 1; /* AsyncStatus::Completed */
    return S_OK;
}
static HRESULT STDMETHODCALLTYPE fr_op_get_error(void *self, HRESULT *error) {
    (void)self;
    if (!error) return E_POINTER;
    *error = S_OK;
    return S_OK;
}
static HRESULT STDMETHODCALLTYPE fr_op_nothing(void *self) {
    (void)self;
    return S_OK;
}
static void *const fr_op_vtable[9] = {
    (void *)(uintptr_t)fr_opa_query,        (void *)(uintptr_t)fr_opa_add_ref,
    (void *)(uintptr_t)fr_opa_release,      (void *)(uintptr_t)fr_iids,
    (void *)(uintptr_t)fr_class_name,       (void *)(uintptr_t)fr_trust,
    (void *)(uintptr_t)fr_op_put_completed, (void *)(uintptr_t)fr_op_get_completed,
    (void *)(uintptr_t)fr_op_get_results};
static void *const fr_op_info_vtable[11] = {
    (void *)(uintptr_t)fr_opi_query,     (void *)(uintptr_t)fr_opi_add_ref,
    (void *)(uintptr_t)fr_opi_release,   (void *)(uintptr_t)fr_iids,
    (void *)(uintptr_t)fr_class_name,    (void *)(uintptr_t)fr_trust,
    (void *)(uintptr_t)fr_op_get_id,     (void *)(uintptr_t)fr_op_get_status,
    (void *)(uintptr_t)fr_op_get_error,  (void *)(uintptr_t)fr_op_nothing,
    (void *)(uintptr_t)fr_op_nothing};

/* Takes over a reference to `result` (null makes an IAsyncAction). */
HRESULT fr_completed(FrCom *result, void **out) {
    if (!out) {
        if (result) result->lpVtbl->Release(result);
        return E_POINTER;
    }
    *out = 0;
    FrOperation *op = fr_alloc(sizeof(*op));
    if (!op) {
        if (result) result->lpVtbl->Release(result);
        return E_OUTOFMEMORY;
    }
    op->operation = fr_op_vtable;
    op->info = fr_op_info_vtable;
    op->references = 1;
    op->id = (unsigned)InterlockedIncrement(&fr_operation_ids);
    op->result = result;
    *out = &op->operation;
    return S_OK;
}

/* ------------------------------------------------------------- wrappers */
/* A wrapper around one of Azimuth's objects: answers its own interface (iid) and the
   IInspectable family itself, forwards every other slot, and replaces a few. Methods past
   IInspectable take at most six integer or pointer arguments in these interfaces. */

#define FR_FORWARD(slot)                                                                           \
    static HRESULT STDMETHODCALLTYPE fr_forward##slot(FrWrap *self, uintptr_t a, uintptr_t b,      \
                                                      uintptr_t c, uintptr_t d, uintptr_t e,       \
                                                      uintptr_t f) {                               \
        FrCall6 call = (FrCall6)((void *const *)(const void *)self->inner->lpVtbl)[slot];          \
        return call(self->inner, a, b, c, d, e, f);                                                \
    }
FR_FORWARD(3) FR_FORWARD(4) FR_FORWARD(5) FR_FORWARD(6) FR_FORWARD(7) FR_FORWARD(8)
FR_FORWARD(9) FR_FORWARD(10) FR_FORWARD(11) FR_FORWARD(12) FR_FORWARD(13) FR_FORWARD(14)
FR_FORWARD(15) FR_FORWARD(16) FR_FORWARD(17) FR_FORWARD(18) FR_FORWARD(19) FR_FORWARD(20)
FR_FORWARD(21) FR_FORWARD(22) FR_FORWARD(23) FR_FORWARD(24) FR_FORWARD(25) FR_FORWARD(26)
FR_FORWARD(27) FR_FORWARD(28) FR_FORWARD(29) FR_FORWARD(30) FR_FORWARD(31)
#undef FR_FORWARD

static HRESULT STDMETHODCALLTYPE fr_wrap_query(FrWrap *self, REFIID iid, void **out) {
    if (!out) {
        return E_POINTER;
    }
    *out = 0;
    if (fr_guid_is(iid, &fr_iid_unknown) || fr_guid_is(iid, &fr_iid_inspectable) ||
        fr_guid_is(iid, &fr_iid_agile) || (self->iid && fr_guid_is(iid, self->iid))) {
        InterlockedIncrement(&self->references);
        *out = self;
        return S_OK;
    }
    HRESULT result = self->inner->lpVtbl->QueryInterface(self->inner, iid, out);
    if (SUCCEEDED(result) && *out == (void *)self->inner) {
        /* The same interface of the inner object: hand out the wrapper instead. */
        self->inner->lpVtbl->Release(self->inner);
        InterlockedIncrement(&self->references);
        *out = self;
    }
    return result;
}
static ULONG STDMETHODCALLTYPE fr_wrap_add_ref(FrWrap *self) {
    return (ULONG)InterlockedIncrement(&self->references);
}
static ULONG STDMETHODCALLTYPE fr_wrap_release(FrWrap *self) {
    LONG left = InterlockedDecrement(&self->references);
    if (!left) {
        self->inner->lpVtbl->Release(self->inner);
        fr_free(self);
    }
    return (ULONG)left;
}

void fr_vtable_base(void **vtable) {
    static void *const forwards[FR_SLOTS] = {
        (void *)(uintptr_t)fr_wrap_query, (void *)(uintptr_t)fr_wrap_add_ref,
        (void *)(uintptr_t)fr_wrap_release, (void *)(uintptr_t)fr_forward3,
        (void *)(uintptr_t)fr_forward4, (void *)(uintptr_t)fr_forward5,
        (void *)(uintptr_t)fr_forward6, (void *)(uintptr_t)fr_forward7,
        (void *)(uintptr_t)fr_forward8, (void *)(uintptr_t)fr_forward9,
        (void *)(uintptr_t)fr_forward10, (void *)(uintptr_t)fr_forward11,
        (void *)(uintptr_t)fr_forward12, (void *)(uintptr_t)fr_forward13,
        (void *)(uintptr_t)fr_forward14, (void *)(uintptr_t)fr_forward15,
        (void *)(uintptr_t)fr_forward16, (void *)(uintptr_t)fr_forward17,
        (void *)(uintptr_t)fr_forward18, (void *)(uintptr_t)fr_forward19,
        (void *)(uintptr_t)fr_forward20, (void *)(uintptr_t)fr_forward21,
        (void *)(uintptr_t)fr_forward22, (void *)(uintptr_t)fr_forward23,
        (void *)(uintptr_t)fr_forward24, (void *)(uintptr_t)fr_forward25,
        (void *)(uintptr_t)fr_forward26, (void *)(uintptr_t)fr_forward27,
        (void *)(uintptr_t)fr_forward28, (void *)(uintptr_t)fr_forward29,
        (void *)(uintptr_t)fr_forward30, (void *)(uintptr_t)fr_forward31};
    memory_copy(vtable, forwards, sizeof(forwards));
}

/* Takes over the caller's reference to `inner`; on failure the caller keeps it. */
FrWrap *fr_wrap(FrCom *inner, void *const *vtable, const GUID *iid) {
    FrWrap *wrap = fr_alloc(sizeof(*wrap));
    if (wrap) {
        wrap->lpVtbl = vtable;
        wrap->references = 1;
        wrap->inner = inner;
        wrap->iid = iid;
    }
    return wrap;
}
