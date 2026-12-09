/* ForzaMP hook, GPL-3.0-or-later (see LICENSE). */
/* What the network layer's COM and WinRT objects share (net.c): the Azimuth build the hook runs in, the interface
   ids they answer to, and just enough of Azimuth's own objects to call them. */
#ifndef FI_WINRT_COM_H
#define FI_WINRT_COM_H
#include "../../core/forzamp_base.h"
#include "../offsets.h"

/* Written once by azimuth_apply_network, before the game's threads run: azimuth.exe's image and the offsets of its
   build (0 on a build the hook was not made for). */
extern const AzimuthOffsets *net_offsets;
extern unsigned char *net_azimuth_base;

extern const unsigned char net_iid_unknown[16];
extern const unsigned char net_iid_xhr2[16];
extern const unsigned char net_iid_agile[16];
extern const unsigned char net_iid_inspectable[16];
extern const unsigned char net_iid_activation_factory[16];

#define NET_E_NOTIMPL ((HRESULT)0x80004001L)

/* Just enough of the interfaces we call on Azimuth's objects. */
typedef struct NetCom NetCom;
typedef struct {
    HRESULT(STDMETHODCALLTYPE *QueryInterface)(NetCom *, REFIID, void **);
    ULONG(STDMETHODCALLTYPE *AddRef)(NetCom *);
    ULONG(STDMETHODCALLTYPE *Release)(NetCom *);
    HRESULT(STDMETHODCALLTYPE *GetIids)(NetCom *, ULONG *, void **);
    HRESULT(STDMETHODCALLTYPE *GetRuntimeClassName)(NetCom *, void **);
    HRESULT(STDMETHODCALLTYPE *GetTrustLevel)(NetCom *, int *);
    /* IActivationFactory::ActivateInstance, IBufferFactory::Create,
       IBuffer::get_Capacity or IDataWriter::get_UnstoredBufferLength */
    HRESULT(STDMETHODCALLTYPE *Slot6)(NetCom *, void *);
    void *slots7to11[5];
    HRESULT(STDMETHODCALLTYPE *WriteBytes)(NetCom *, UINT32, BYTE *); /* IDataWriter */
    void *slots13to30[18];
    HRESULT(STDMETHODCALLTYPE *DetachBuffer)(NetCom *, NetCom **); /* IDataWriter */
} NetComVtbl;
struct NetCom {
    const NetComVtbl *lpVtbl;
};
#endif
