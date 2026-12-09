/* ForzaMP hook, GPL-3.0-or-later (see LICENSE). */
/* FH2Online network layer for the Azimuth adapter.

   Azimuth 0.9.7 binds the game's (and its XSAPI DLL's) CoCreateInstance to one
   host function at RVA 0x6dbe0. For CLSID_FreeThreadedXMLHTTP60 it returns
   azimuth::services::OfflineRequest, an IXMLHTTPRequest2 that always fails with
   INET_E_RESOURCE_NOT_FOUND, so FH2 never reaches the network. We detour that
   function and return NetRequest instead:

     Capture  log every request (method, URL, headers, body) to
              forzamp-network.jsonl, then fail exactly like Azimuth (offline).
     Proxy    also forward it over plain HTTP to a test server and hand the
              server's status, headers and body back to the game.

   The audio device enumerator keeps Azimuth's own factory (RVA 0x144400);
   every other class is refused, as Azimuth would. Freestanding like the rest
   of the mod: Kernel32 only, WinHTTP and OLE32 are loaded on first use. */
/* This file keeps the detour and the start. The rest of the layer: net/ (net_buffer, net_config, net_http,
   net_capture, net_answers, net_forward, net_xhr, net_worker; game_patches) and winrt/ (winrt_activation,
   winrt_writer, winrt_reader, winrt_connectivity, winrt_xbl_token). */
#include "../forzamp.h"
#include "../../core/logging.h"
#include "../../core/support.h"
#include "game_patches.h"
#include "net_buffer.h"
#include "net_config.h"
#include "net_xhr.h"
#include "../winrt/winrt_com.h"
#include "../winrt/winrt_activation.h"

#define NET_CLSCTX_INPROC_SERVER 0x1u
#define NET_HOOK_HASHED_BYTES 0x20u

static const unsigned char net_clsid_xhr[16] = {0x09, 0x6a, 0xd9, 0x88, 0x92, 0xf1, 0xd4, 0x11,
                                                0xa6, 0x5f, 0x00, 0x40, 0x96, 0x32, 0x51, 0xe5};
static const unsigned char net_clsid_mmdevice[16] = {0x95, 0x03, 0xde, 0xbc, 0x2f, 0xe5,
                                                     0x7c, 0x46, 0x8e, 0x3d, 0xc4, 0x57,
                                                     0x92, 0x91, 0x69, 0x2e};
const unsigned char net_iid_unknown[16] = {0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
                                                  0xc0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46};
const unsigned char net_iid_xhr2[16] = {0xc0, 0x7d, 0xd3, 0xe5, 0x2a, 0x55, 0x52, 0x4d,
                                               0x9c, 0xc0, 0xa1, 0x4d, 0x54, 0x6f, 0xbd, 0x04};
const unsigned char net_iid_agile[16] = {0x94, 0x2b, 0xea, 0x94, 0xcc, 0xe9, 0xe0, 0x49,
                                                0xc0, 0xff, 0xee, 0x64, 0xca, 0x8f, 0x5b, 0x90};
const unsigned char net_iid_inspectable[16] = {0xe0, 0xe2, 0x86, 0xaf, 0x2d, 0xb1,
                                                      0x6a, 0x4c, 0x9c, 0x5a, 0xd7, 0xaa,
                                                      0x65, 0x10, 0x1e, 0x90};
const unsigned char net_iid_activation_factory[16] = {0x35, 0x00, 0x00, 0x00, 0x00, 0x00,
                                                             0x00, 0x00, 0xc0, 0x00, 0x00, 0x00,
                                                             0x00, 0x00, 0x00, 0x46};
/* Where to hook this Azimuth build (azimuth_offsets.c); 0 on a build FH2Online was not made for. */
const AzimuthOffsets *net_offsets;

unsigned char *net_azimuth_base;
static volatile LONG net_next_id;

/* Diagnostics in forzamp.log: first occurrence of each event. */
static volatile LONG net_seen_xhr, net_seen_mmdevice;

/* ------------------------------------------------- CoCreateInstance detour */

typedef HRESULT (*MmDeviceFactoryFn)(REFIID, void **);

static HRESULT net_co_create_instance(REFCLSID clsid, void *outer, DWORD context, REFIID iid,
                                      void **out) {
    if (!out) {
        return E_POINTER;
    }
    *out = 0;
    if (memory_equal(clsid, net_clsid_xhr, 16)) {
        if (outer) {
            return CLASS_E_NOAGGREGATION;
        }
        net_log_once(&net_seen_xhr, "NETWORK: game created its first IXMLHTTPRequest2.\r\n");
        game_first_request();
        NetRequest *request = net_alloc(sizeof(*request));
        if (!request) {
            return E_OUTOFMEMORY;
        }
        InterlockedIncrement(&net_live_requests);
        request->lpVtbl = &net_request_vtable;
        request->references = 1;
        request->id = InterlockedIncrement(&net_next_id);
        HRESULT result = net_request_query(request, iid, out);
        net_request_release(request);
        return result;
    }
    if (memory_equal(clsid, net_clsid_mmdevice, 16)) {
        if (outer) {
            return CLASS_E_NOAGGREGATION;
        }
        if (!(context & NET_CLSCTX_INPROC_SERVER)) {
            return E_INVALIDARG;
        }
        net_log_once(&net_seen_mmdevice,
                     "NETWORK: CoCreateInstance reached the hook (MMDeviceEnumerator -> Azimuth).\r\n");
        MmDeviceFactoryFn factory =
            (MmDeviceFactoryFn)(uintptr_t)(net_azimuth_base + net_offsets->net_mmdevice_factory);
        return factory(iid, out);
    }
    net_log_guid("NETWORK: refused CoCreateInstance for unknown CLSID ", (const unsigned char *)clsid);
    return REGDB_E_CLASSNOTREG;
}

/* The CoCreateInstance detour on this Azimuth build (net_offsets):
   1 = installed, 2 = already installed, 0 = unsupported host, -1 = write failed. */
static int net_install_co_create(unsigned char *base) {
    net_offsets = azimuth_offsets(base);
    return net_offsets ? net_write_jump(base + net_offsets->net_hook, (const void *)net_co_create_instance,
                                        net_offsets->net_hook_hash, NET_HOOK_HASHED_BYTES)
                       : 0;
}

void azimuth_apply_network(const wchar_t *directory) {
    net_read_settings(directory);
    if (net_mode == NET_MODE_OFF) {
        log_append("NETWORK: off (ForzaMP.cfg [hook] NetMode=Off; Proxy or Capture turns it on).\r\n");
        return;
    }
    net_azimuth_base = (unsigned char *)GetModuleHandleW(NULL);
    int result = net_install_co_create(net_azimuth_base);
    if (result > 0) {
        log_append("NETWORK: Azimuth ");
        log_append(net_offsets->name);
        log_append(".\r\n");
        net_install_trace();
        log_append(net_mode == NET_MODE_PROXY
                       ? "NETWORK: HTTP hook installed; requests are captured to "
                         "forzamp-network.jsonl and forwarded to the [hook] Server.\r\n"
                       : "NETWORK: HTTP hook installed; requests are captured to "
                         "forzamp-network.jsonl and answered offline, as Azimuth does.\r\n");
    } else if (result < 0) {
        net_mode = NET_MODE_OFF;
        log_append("NETWORK: HTTP hook could not be written; network layer disabled.\r\n");
    } else {
        net_mode = NET_MODE_OFF;
        log_append("NETWORK: skipped; the hook supports Azimuth 0.9.7, 0.9.9 and 0.9.10, not this build "
                   "(the game plays offline).\r\n");
    }
}

/* 4.0: the selected game's map rows (FH3's cleartext web services), once, right after azimuth_apply_network decided the mode
   (game_patches.h game_map_patches). */
void fi_game_map_patches(void) {
    static volatile LONG done;
    if (InterlockedExchange(&done, 1)) {
        return;
    }
    (void)game_map_patches(net_map_rows_wanted());
}
