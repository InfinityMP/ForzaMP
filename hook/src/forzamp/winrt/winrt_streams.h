/* ForzaMP hook, GPL-3.0-or-later (see LICENSE). */
/* winrt_writer.c and winrt_reader.c: what the DataWriter and the DataReader share, and their filters for the
   activation (winrt_activation.c). */
#ifndef FI_WINRT_STREAMS_H
#define FI_WINRT_STREAMS_H
#include "winrt_com.h"

#define NET_E_BOUNDS ((HRESULT)0x8000000BL)
#define NET_RO_E_CLOSED ((HRESULT)0x80000013L)

/* IClosable, as both objects carry it. */
typedef struct NetWriterClosable NetWriterClosable;
typedef struct {
    HRESULT(STDMETHODCALLTYPE *QueryInterface)(NetWriterClosable *, REFIID, void **);
    ULONG(STDMETHODCALLTYPE *AddRef)(NetWriterClosable *);
    ULONG(STDMETHODCALLTYPE *Release)(NetWriterClosable *);
    HRESULT(STDMETHODCALLTYPE *GetIids)(NetWriterClosable *, ULONG *, void **);
    HRESULT(STDMETHODCALLTYPE *GetRuntimeClassName)(NetWriterClosable *, void **);
    HRESULT(STDMETHODCALLTYPE *GetTrustLevel)(NetWriterClosable *, int *);
    HRESULT(STDMETHODCALLTYPE *Close)(NetWriterClosable *);
} NetWriterClosableVtbl;
struct NetWriterClosable {
    const NetWriterClosableVtbl *lpVtbl;
};

/* One lock for both self-test states and the Buffer factory (W-13: never held across a call into Azimuth). */
extern SRWLOCK net_writer_lock;
/* One flag for both: at most one of their "not implemented" or not-an-HSTRING lines in all. */
extern volatile LONG net_writer_logged;
extern const unsigned char net_iid_closable[16];
extern const unsigned char net_iid_data_reader_statics[16];

/* An Azimuth IBuffer's bytes and length; a new Azimuth Buffer holding a copy of `data`. */
int net_buffer_bytes(NetCom *buffer, BYTE **data, UINT32 *length);
HRESULT net_buffer_create(const unsigned char *data, size_t size, NetCom **out);
/* An Azimuth HSTRING's text and length (null is the empty string); 0 when `value` is not one. */
int net_writer_hstring(void *value, const wchar_t **text, unsigned *length);
/* IInspectable's GetIids, GetRuntimeClassName and GetTrustLevel on an IClosable (the reader's too). */
HRESULT STDMETHODCALLTYPE net_closable_iids(NetWriterClosable *self, ULONG *count, void **iids);
HRESULT STDMETHODCALLTYPE net_closable_class_name(NetWriterClosable *self, void **name);
HRESULT STDMETHODCALLTYPE net_closable_trust(NetWriterClosable *self, int *level);

/* Azimuth's DataWriter activation factory, or its DataReaderStatics: replaced by the hook's when its self-test fails
   (the caller's reference is taken over). */
void net_writer_filter(void **factory);
void net_reader_filter(void **statics);
#endif
