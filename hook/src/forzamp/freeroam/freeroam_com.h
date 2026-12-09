/* ForzaMP hook, GPL-3.0-or-later (see LICENSE). */
/* freeroam_com.c: what every free roam stand-in is made of. */
#ifndef FI_FREEROAM_COM_H
#define FI_FREEROAM_COM_H
#include "../../core/forzamp_base.h"

#define FR_SLOTS 32
#define FR_E_BOUNDS ((HRESULT)0x8000000BL)
#define FR_E_NOTIMPL ((HRESULT)0x80004001L)
#define FR_E_ILLEGAL_DELEGATE ((HRESULT)0x80000018L)

typedef struct FrCom FrCom;
typedef struct {
    HRESULT(STDMETHODCALLTYPE *QueryInterface)(FrCom *, REFIID, void **);
    ULONG(STDMETHODCALLTYPE *AddRef)(FrCom *);
    ULONG(STDMETHODCALLTYPE *Release)(FrCom *);
} FrComVtbl;
struct FrCom {
    const FrComVtbl *lpVtbl;
};
typedef HRESULT(STDMETHODCALLTYPE *FrCall6)(void *, uintptr_t, uintptr_t, uintptr_t, uintptr_t,
                                            uintptr_t, uintptr_t);

extern const GUID fr_iid_unknown;
extern const GUID fr_iid_inspectable;
extern const GUID fr_iid_agile;
extern const GUID fr_iid_async_info;
extern const GUID fr_iid_qos_statics;
extern const GUID fr_iid_address_statics;
extern const GUID fr_iid_template_statics;
extern const GUID fr_iid_party_statics;
extern const GUID fr_iid_party_4b90;
extern const GUID fr_iid_party_1594;
extern const GUID fr_iid_party_8752;
extern const GUID fr_iid_system_ui_statics;
extern const GUID fr_iid_qos_iterable;

void *fr_alloc(size_t size);
void fr_free(void *pointer);
int fr_guid_is(REFIID iid, const GUID *guid);
/* IUnknown's family of classic COM interfaces (IMarshal, IWeakReferenceSource...), IUnknown itself aside. */
int fr_is_classic_com(REFIID iid);
/* IInspectable's GetIids, GetRuntimeClassName and GetTrustLevel, answered empty. */
HRESULT STDMETHODCALLTYPE fr_iids(void *self, ULONG *count, void **iids);
HRESULT STDMETHODCALLTYPE fr_class_name(void *self, void **name);
HRESULT STDMETHODCALLTYPE fr_trust(void *self, int *level);
/* A completed IAsyncOperation holding `result` (its reference taken over), or an IAsyncAction for null. */
HRESULT fr_completed(FrCom *result, void **out);

typedef struct {
    void *const *lpVtbl;
    volatile LONG references;
    FrCom *inner;
    const GUID *iid;
    int observe; /* observed statics: their FR_OBS_* kind */
    wchar_t base64[96]; /* addresses: what the object was made from */
} FrWrap;
/* A wrapper's vtable: QueryInterface, AddRef and Release of the wrapper, every other slot forwarded. */
void fr_vtable_base(void **vtable);
/* `inner` wrapped (its reference taken over; on failure the caller keeps it). */
FrWrap *fr_wrap(FrCom *inner, void *const *vtable, const GUID *iid);
#endif
