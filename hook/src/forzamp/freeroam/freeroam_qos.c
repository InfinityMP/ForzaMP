/* ForzaMP hook, GPL-3.0-or-later (see LICENSE). */
/* QualityOfService (freeroam_qos.h): MeasureQualityOfServiceAsync completes at once, every address the game passed
   measured at FR_QOS_LATENCY_MS. */
#include "freeroam_qos.h"
#include "../forzamp.h"
#include "freeroam_line.h"
#include "freeroam_com.h"

#define FR_QOS_LATENCY_MS FI_WIRE_QOS_LATENCY_MS
#define FR_QOS_MAX 16

/* ------------------------------------------------------------------ QoS */
/* What the game reads (0x14179B030): result slot 8 GetMeasurementsForMetric(metric, out
   IVectorView), QI'd for IIterable and walked (First 6; iterator Current 6, HasCurrent 7,
   MoveNext 8). Per measurement: Status 6 (1 = success), Metric 7, MetricValue 8 (an
   IPropertyValue read with GetUInt32) and DeviceAddress 9 (the address it passed in). */

typedef struct {
    volatile LONG references;
    FrCom *address[FR_QOS_MAX];
    unsigned count;
    int metric;
} FrQosData;

static void fr_qos_data_release(FrQosData *data) {
    if (!InterlockedDecrement(&data->references)) {
        for (unsigned i = 0; i < data->count; ++i) data->address[i]->lpVtbl->Release(data->address[i]);
        fr_free(data);
    }
}

/* Every object below: lpVtbl, references, data, index. */
typedef struct {
    void *const *lpVtbl;
    volatile LONG references;
    FrQosData *data;
    unsigned index;
    void *const *iterable; /* a list's second interface, IIterable */
} FrQosObject;

static HRESULT STDMETHODCALLTYPE fr_qos_query(FrQosObject *self, REFIID iid, void **out) {
    if (!out) return E_POINTER;
    *out = 0;
    if (fr_is_classic_com(iid)) return E_NOINTERFACE;
    InterlockedIncrement(&self->references);
    *out = self;
    return S_OK;
}
static ULONG STDMETHODCALLTYPE fr_qos_add_ref(FrQosObject *self) {
    return (ULONG)InterlockedIncrement(&self->references);
}
static ULONG STDMETHODCALLTYPE fr_qos_release(FrQosObject *self) {
    LONG left = InterlockedDecrement(&self->references);
    if (!left) {
        if (self->data) fr_qos_data_release(self->data);
        fr_free(self);
    }
    return (ULONG)left;
}
static FrQosObject *fr_qos_new(void *const *vtable, FrQosData *data, unsigned index) {
    FrQosObject *object = fr_alloc(sizeof(*object));
    if (object) {
        object->lpVtbl = vtable;
        object->references = 1;
        object->data = data;
        object->index = index;
        if (data) InterlockedIncrement(&data->references);
    }
    return object;
}
static HRESULT STDMETHODCALLTYPE fr_qos_none(FrQosObject *self) {
    (void)self;
    return FR_E_NOTIMPL;
}

/* IPropertyValue holding the latency: every numeric getter answers it. */
static HRESULT STDMETHODCALLTYPE fr_value_type(void *self, int *type) { (void)self; *type = 6; return S_OK; } /* UInt32 */
static HRESULT STDMETHODCALLTYPE fr_value_scalar(void *self, BYTE *value) { (void)self; *value = 1; return S_OK; }
static HRESULT STDMETHODCALLTYPE fr_value_8(void *self, BYTE *value) { (void)self; *value = FR_QOS_LATENCY_MS; return S_OK; }
static HRESULT STDMETHODCALLTYPE fr_value_16(void *self, UINT16 *value) { (void)self; *value = FR_QOS_LATENCY_MS; return S_OK; }
static HRESULT STDMETHODCALLTYPE fr_value_32(void *self, UINT32 *value) { (void)self; *value = FR_QOS_LATENCY_MS; return S_OK; }
static HRESULT STDMETHODCALLTYPE fr_value_64(void *self, UINT64 *value) { (void)self; *value = FR_QOS_LATENCY_MS; return S_OK; }
static HRESULT STDMETHODCALLTYPE fr_value_f32(void *self, float *value) { (void)self; *value = (float)FR_QOS_LATENCY_MS; return S_OK; }
static HRESULT STDMETHODCALLTYPE fr_value_f64(void *self, double *value) { (void)self; *value = FR_QOS_LATENCY_MS; return S_OK; }
static void *const fr_value_vtable[24] = {
    (void *)(uintptr_t)fr_qos_query,   (void *)(uintptr_t)fr_qos_add_ref,
    (void *)(uintptr_t)fr_qos_release, (void *)(uintptr_t)fr_iids,
    (void *)(uintptr_t)fr_class_name,  (void *)(uintptr_t)fr_trust,
    (void *)(uintptr_t)fr_value_type,  (void *)(uintptr_t)fr_value_scalar,
    (void *)(uintptr_t)fr_value_8,     (void *)(uintptr_t)fr_value_16,
    (void *)(uintptr_t)fr_value_16,    (void *)(uintptr_t)fr_value_32,
    (void *)(uintptr_t)fr_value_32,    (void *)(uintptr_t)fr_value_64,
    (void *)(uintptr_t)fr_value_64,    (void *)(uintptr_t)fr_value_f32,
    (void *)(uintptr_t)fr_value_f64,   (void *)(uintptr_t)fr_qos_none,
    (void *)(uintptr_t)fr_qos_none,    (void *)(uintptr_t)fr_qos_none,
    (void *)(uintptr_t)fr_qos_none,    (void *)(uintptr_t)fr_qos_none,
    (void *)(uintptr_t)fr_qos_none,    (void *)(uintptr_t)fr_qos_none};

/* QualityOfServiceMeasurement */
static HRESULT STDMETHODCALLTYPE fr_measure_status(FrQosObject *self, int *status) { (void)self; *status = 1; return S_OK; }
static HRESULT STDMETHODCALLTYPE fr_measure_metric(FrQosObject *self, int *metric) { *metric = self->data->metric; return S_OK; }
static HRESULT STDMETHODCALLTYPE fr_measure_value(FrQosObject *self, void **value) {
    (void)self;
    *value = fr_qos_new(fr_value_vtable, 0, 0);
    return *value ? S_OK : E_OUTOFMEMORY;
}
static HRESULT STDMETHODCALLTYPE fr_measure_address(FrQosObject *self, FrCom **address) {
    *address = self->data->address[self->index];
    (*address)->lpVtbl->AddRef(*address);
    return S_OK;
}
static void *const fr_measure_vtable[14] = {
    (void *)(uintptr_t)fr_qos_query,       (void *)(uintptr_t)fr_qos_add_ref,
    (void *)(uintptr_t)fr_qos_release,     (void *)(uintptr_t)fr_iids,
    (void *)(uintptr_t)fr_class_name,      (void *)(uintptr_t)fr_trust,
    (void *)(uintptr_t)fr_measure_status,  (void *)(uintptr_t)fr_measure_metric,
    (void *)(uintptr_t)fr_measure_value,   (void *)(uintptr_t)fr_measure_address,
    (void *)(uintptr_t)fr_qos_none,        (void *)(uintptr_t)fr_qos_none,
    (void *)(uintptr_t)fr_qos_none,        (void *)(uintptr_t)fr_qos_none};

/* IIterator<QualityOfServiceMeasurement> */
static HRESULT STDMETHODCALLTYPE fr_iter_current(FrQosObject *self, void **out) {
    *out = 0;
    if (self->index >= self->data->count) return FR_E_BOUNDS;
    *out = fr_qos_new(fr_measure_vtable, self->data, self->index);
    return *out ? S_OK : E_OUTOFMEMORY;
}
static HRESULT STDMETHODCALLTYPE fr_iter_has(FrQosObject *self, BYTE *has) {
    *has = self->index < self->data->count;
    return S_OK;
}
static HRESULT STDMETHODCALLTYPE fr_iter_next(FrQosObject *self, BYTE *has) {
    if (self->index < self->data->count) ++self->index;
    *has = self->index < self->data->count;
    return S_OK;
}
static void *const fr_iter_vtable[10] = {
    (void *)(uintptr_t)fr_qos_query,    (void *)(uintptr_t)fr_qos_add_ref,
    (void *)(uintptr_t)fr_qos_release,  (void *)(uintptr_t)fr_iids,
    (void *)(uintptr_t)fr_class_name,   (void *)(uintptr_t)fr_trust,
    (void *)(uintptr_t)fr_iter_current, (void *)(uintptr_t)fr_iter_has,
    (void *)(uintptr_t)fr_iter_next,    (void *)(uintptr_t)fr_qos_none};

/* IVectorView<QualityOfServiceMeasurement> at +0 and IIterable<...> at `iterable`. */
static FrQosObject *fr_list_from_iterable(void *self) {
    return (FrQosObject *)((unsigned char *)self - offsetof(FrQosObject, iterable));
}
static HRESULT STDMETHODCALLTYPE fr_list_query(FrQosObject *self, REFIID iid, void **out) {
    if (!out) return E_POINTER;
    *out = 0;
    if (fr_is_classic_com(iid)) return E_NOINTERFACE;
    InterlockedIncrement(&self->references);
    *out = fr_guid_is(iid, &fr_iid_qos_iterable) ? (void *)&self->iterable : (void *)self;
    return S_OK;
}
static HRESULT STDMETHODCALLTYPE fr_list_at(FrQosObject *self, UINT32 index, void **out) {
    *out = 0;
    if (index >= self->data->count) return FR_E_BOUNDS;
    *out = fr_qos_new(fr_measure_vtable, self->data, index);
    return *out ? S_OK : E_OUTOFMEMORY;
}
static HRESULT STDMETHODCALLTYPE fr_list_size(FrQosObject *self, UINT32 *size) {
    *size = self->data->count;
    return S_OK;
}
static HRESULT STDMETHODCALLTYPE fr_iterable_query(void *self, REFIID iid, void **out) { return fr_list_query(fr_list_from_iterable(self), iid, out); }
static ULONG STDMETHODCALLTYPE fr_iterable_add_ref(void *self) { return fr_qos_add_ref(fr_list_from_iterable(self)); }
static ULONG STDMETHODCALLTYPE fr_iterable_release(void *self) { return fr_qos_release(fr_list_from_iterable(self)); }
static HRESULT STDMETHODCALLTYPE fr_iterable_first(void *self, void **out) {
    *out = fr_qos_new(fr_iter_vtable, fr_list_from_iterable(self)->data, 0);
    return *out ? S_OK : E_OUTOFMEMORY;
}
static void *const fr_list_vtable[10] = {
    (void *)(uintptr_t)fr_list_query,  (void *)(uintptr_t)fr_qos_add_ref,
    (void *)(uintptr_t)fr_qos_release, (void *)(uintptr_t)fr_iids,
    (void *)(uintptr_t)fr_class_name,  (void *)(uintptr_t)fr_trust,
    (void *)(uintptr_t)fr_list_at,     (void *)(uintptr_t)fr_list_size,
    (void *)(uintptr_t)fr_qos_none,    (void *)(uintptr_t)fr_qos_none};
static void *const fr_iterable_vtable[7] = {
    (void *)(uintptr_t)fr_iterable_query,   (void *)(uintptr_t)fr_iterable_add_ref,
    (void *)(uintptr_t)fr_iterable_release, (void *)(uintptr_t)fr_iids,
    (void *)(uintptr_t)fr_class_name,       (void *)(uintptr_t)fr_trust,
    (void *)(uintptr_t)fr_iterable_first};

/* MeasureQualityOfServiceResult: slot 8 GetMeasurementsForMetric(metric, out). */
static HRESULT STDMETHODCALLTYPE fr_result_for_metric(FrQosObject *self, int metric, void **out) {
    FrQosObject *list = fr_qos_new(fr_list_vtable, self->data, 0);
    *out = list;
    if (!list) return E_OUTOFMEMORY;
    list->iterable = fr_iterable_vtable;
    self->data->metric = metric;
    return S_OK;
}
static void *const fr_result_vtable[13] = {
    (void *)(uintptr_t)fr_qos_query,         (void *)(uintptr_t)fr_qos_add_ref,
    (void *)(uintptr_t)fr_qos_release,       (void *)(uintptr_t)fr_iids,
    (void *)(uintptr_t)fr_class_name,        (void *)(uintptr_t)fr_trust,
    (void *)(uintptr_t)fr_qos_none,          (void *)(uintptr_t)fr_qos_none,
    (void *)(uintptr_t)fr_result_for_metric, (void *)(uintptr_t)fr_qos_none,
    (void *)(uintptr_t)fr_qos_none,          (void *)(uintptr_t)fr_qos_none,
    (void *)(uintptr_t)fr_qos_none};

/* The addresses the game measures: its IIterable<SecureDeviceAddress>, walked (First 6;
   iterator Current 6, HasCurrent 7, MoveNext 8). */
static void fr_qos_collect(FrQosData *data, FrCom *iterable) {
    typedef HRESULT(STDMETHODCALLTYPE * OutFn)(FrCom *, FrCom **);
    typedef HRESULT(STDMETHODCALLTYPE * FlagFn)(FrCom *, BYTE *);
    FrCom *iterator = 0;
    if (!iterable ||
        FAILED(((OutFn)((void *const *)(const void *)iterable->lpVtbl)[6])(iterable, &iterator)) ||
        !iterator) {
        return;
    }
    void *const *slots = (void *const *)(const void *)iterator->lpVtbl;
    BYTE has = 0;
    ((FlagFn)slots[7])(iterator, &has);
    while (has && data->count < FR_QOS_MAX) {
        FrCom *address = 0;
        if (SUCCEEDED(((OutFn)slots[6])(iterator, &address)) && address) {
            data->address[data->count++] = address;
        }
        if (FAILED(((FlagFn)slots[8])(iterator, &has))) break;
    }
    iterator->lpVtbl->Release(iterator);
}

/* Statics slot 6: MeasureQualityOfServiceAsync(addresses, metrics, timeout, probes, out). */
static HRESULT STDMETHODCALLTYPE fr_qos_measure(FrWrap *self, FrCom *addresses, void *metrics,
                                               UINT32 timeout, UINT32 probes, void **out) {
    (void)self, (void)metrics, (void)timeout, (void)probes;
    FrQosData *data = fr_alloc(sizeof(*data));
    if (!data) return E_OUTOFMEMORY;
    data->references = 1;
    fr_qos_collect(data, addresses);
    FrQosObject *result = fr_qos_new(fr_result_vtable, data, 0);
    fr_qos_data_release(data);
    if (!result) return E_OUTOFMEMORY;
    FR_LINE(line);
    fr_text(&line, "FREEROAM: QualityOfService measured ");
    fr_number(&line, data->count);
    fr_text(&line, " address(es) at ");
    fr_number(&line, FR_QOS_LATENCY_MS);
    fr_text(&line, " ms.");
    fr_end(&line);
    return fr_completed((FrCom *)(void *)result, out);
}

/* fr_build_vtables (freeroam.c): the QualityOfService statics. */
void fr_qos_vtables(void **qos_statics) {
    fr_vtable_base(qos_statics);
    qos_statics[6] = (void *)(uintptr_t)fr_qos_measure;
}
