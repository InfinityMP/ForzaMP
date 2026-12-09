/* ForzaMP hook, GPL-3.0-or-later (see LICENSE). */
/* The world free roam joins (freeroam_world.h): its address (the session's or [hook] FreeRoamWorld), the
   SecureDeviceAssociation to it, the association template and the device addresses. */
#include "freeroam_world.h"
#include "../forzamp.h"
#include "../../core/logging.h"
#include "../../core/support.h"
#include "freeroam_line.h"
#include "freeroam_com.h"
#include "freeroam_sockets.h"
#include "../winrt/winrt_abi.h"

#define FR_DEFAULT_PORT FI_WIRE_FR_WORLD_PORT
#define FR_PREFIX_LENGTH (sizeof(FI_WIRE_FR_ADDRESS_PREFIX) - 1)

static wchar_t fr_world_override[128];

/* --------------------------------------------------------- the world address */

static FrSockaddrIn6 fr_world_address(const wchar_t *base64) {
    FrSockaddrIn6 address;
    address.family = FR_AF_INET6;
    address.port = 0;
    address.flow = 0;
    address.scope = 0;
    for (unsigned i = 0; i < 16; ++i) {
        ((volatile unsigned char *)address.address)[i] = 0;
    }
    wchar_t host[96];
    unsigned port = FR_DEFAULT_PORT;
    const char *source = "default";
    char decoded[128];
    host[0] = 0;
    const wchar_t *spec = 0;
    wchar_t spec_buffer[128];
    /* [hook] FreeRoamWorld is every profile's (OD-140: no tier gate, in any protocol) */
    if (fr_world_override[0]) {
        spec = fr_world_override;
        source = "[hook] FreeRoamWorld";
    } else if (base64 && base64[0] && fr_base64_decode(base64, decoded, sizeof(decoded)) > (int)FR_PREFIX_LENGTH &&
               memory_equal(decoded, FI_WIRE_FR_ADDRESS_PREFIX, FR_PREFIX_LENGTH)) {
        size_t i = 0;
        for (; decoded[FR_PREFIX_LENGTH + i] && i + 1 < ARRAY_COUNT(spec_buffer); ++i) {
            spec_buffer[i] = (wchar_t)(unsigned char)decoded[FR_PREFIX_LENGTH + i];
        }
        spec_buffer[i] = 0;
        spec = spec_buffer;
        source = "session";
    }
    if (spec) {
        /* host:port, [v6]:port, or a bare host */
        size_t length = fr_wide_length(spec), start = 0, end = length, colon = (size_t)-1;
        if (spec[0] == L'[') {
            start = 1;
            for (end = 1; end < length && spec[end] != L']'; ++end) {
            }
            if (end + 1 < length && spec[end + 1] == L':') colon = end + 1;
        } else {
            for (size_t i = 0; i < length; ++i) {
                if (spec[i] == L':') {
                    colon = colon == (size_t)-1 ? i : (size_t)-2; /* two colons: bare IPv6 */
                }
            }
            if (colon == (size_t)-2) colon = (size_t)-1;
            else if (colon != (size_t)-1) end = colon;
        }
        if (end - start < ARRAY_COUNT(host)) {
            memory_copy(host, spec + start, (end - start) * sizeof(wchar_t));
            host[end - start] = 0;
        }
        if (colon != (size_t)-1) {
            unsigned value = 0;
            for (size_t i = colon + 1; i < length && spec[i] >= L'0' && spec[i] <= L'9'; ++i) {
                value = value * 10 + (unsigned)(spec[i] - L'0');
            }
            if (value && value < 65536) port = value;
        }
    }
    unsigned char v4[4];
    if (!host[0] || !fr_load_ws2()) {
        address.address[15] = 1; /* ::1, a dedicated_server on this PC */
        source = host[0] ? "no ws2_32; default" : source;
    } else if (fr_pton(FR_AF_INET, host, v4) == 1) {
        address.address[10] = address.address[11] = 0xff; /* ::ffff:a.b.c.d */
        memory_copy(address.address + 12, v4, 4);
    } else if (fr_pton(FR_AF_INET6, host, address.address) != 1) {
        for (unsigned i = 0; i < 16; ++i) {
            ((volatile unsigned char *)address.address)[i] = 0;
        }
        address.address[15] = 1;
        source = "unreadable host; default";
    }
    address.port = (unsigned short)(((port & 0xff) << 8) | (port >> 8));
    if(fi_launch_protocol()) {
        log_append("FREEROAM: session destination resolved (address omitted).\r\n");
        return address;
    }
    FR_LINE(line);
    fr_text(&line, "FREEROAM: world [");
    fr_wide(&line, host[0] ? host : L"::1", host[0] ? fr_wide_length(host) : 3);
    fr_text(&line, "]:");
    fr_number(&line, port);
    fr_text(&line, " (from the ");
    fr_text(&line, source);
    fr_text(&line, ").");
    fr_end(&line);
    return address;
}

/* -------------------------------------------------------- the association */
/* The game (SecureIPResolver, 0x1417A0FF0) reads slot 9 (WINRT_ASSOC_REMOTE_BYTES), GetRemoteSocketAddressBytes(length,
   bytes), and calls slot 8 (WINRT_ASSOC_DESTROY), DestroyAsync, when it leaves (0x14179EA70). Other slots are
   logged and refused until a capture shows the game using them. */

typedef struct {
    void *const *lpVtbl;
    volatile LONG references;
    FrSockaddrIn6 remote;
} FrAssociation;

static HRESULT STDMETHODCALLTYPE fr_assoc_query(FrAssociation *self, REFIID iid, void **out) {
    if (!out) return E_POINTER;
    *out = 0;
    if (fr_is_classic_com(iid)) return E_NOINTERFACE;
    InterlockedIncrement(&self->references);
    *out = self;
    return S_OK;
}
static ULONG STDMETHODCALLTYPE fr_assoc_add_ref(FrAssociation *self) {
    return (ULONG)InterlockedIncrement(&self->references);
}
static ULONG STDMETHODCALLTYPE fr_assoc_release(FrAssociation *self) {
    LONG left = InterlockedDecrement(&self->references);
    if (!left) fr_free(self);
    return (ULONG)left;
}
static HRESULT STDMETHODCALLTYPE fr_assoc_destroy(FrAssociation *self, void **out) {
    (void)self;
    if (fi_game_ops()->world_leaving) fi_game_ops()->world_leaving(); /* T38b (FH2): the race connectivity the game left its world with */
    fr_log("association DestroyAsync -> completed.");
    azimuth_proxy_stop();
    if (fi_game_ops()->world_left) fi_game_ops()->world_left(); /* FH2: no lobby type until the game's next OpenConnection */
    azimuth_world_lan_left();
    azimuth_world_launcher_host(0); /* OD-253 CR-L54: no longer in this PC's own lobby */
    if (fi_launch_protocol()) {
        /* W-17's order: the proxy, the follow state, the LAN socket and the host port go before the launcher hears it (OD-57) */
        fi_launch_event(FI_EVENT_FREE_ROAM_LEFT, "");
    }
    return fr_completed(0, out);
}
static HRESULT STDMETHODCALLTYPE fr_assoc_remote_bytes(FrAssociation *self, UINT32 length, BYTE *bytes) {
    if (!bytes || length < sizeof(self->remote)) {
        return E_INVALIDARG;
    }
    for (UINT32 i = 0; i < length; ++i) {
        ((volatile BYTE *)bytes)[i] = 0;
    }
    memory_copy(bytes, &self->remote, sizeof(self->remote));
    return S_OK;
}
static volatile LONG fr_assoc_unknown_logged;
#define FR_ASSOC_UNKNOWN(slot)                                                                     \
    static HRESULT STDMETHODCALLTYPE fr_assoc_slot##slot(FrAssociation *self) {                    \
        (void)self;                                                                                \
        if (InterlockedIncrement(&fr_assoc_unknown_logged) <= 20) {                                \
            fr_log("association slot " #slot " called; not implemented.");                         \
        }                                                                                          \
        return FR_E_NOTIMPL;                                                                       \
    }
FR_ASSOC_UNKNOWN(6) FR_ASSOC_UNKNOWN(7) FR_ASSOC_UNKNOWN(10) FR_ASSOC_UNKNOWN(11)
FR_ASSOC_UNKNOWN(12) FR_ASSOC_UNKNOWN(13) FR_ASSOC_UNKNOWN(14) FR_ASSOC_UNKNOWN(15)
#undef FR_ASSOC_UNKNOWN
static void *const fr_assoc_vtable[16] = {
    [0] = (void *)(uintptr_t)fr_assoc_query,    [1] = (void *)(uintptr_t)fr_assoc_add_ref,
    [2] = (void *)(uintptr_t)fr_assoc_release,  [3] = (void *)(uintptr_t)fr_iids,
    [4] = (void *)(uintptr_t)fr_class_name,     [5] = (void *)(uintptr_t)fr_trust,
    [6] = (void *)(uintptr_t)fr_assoc_slot6,    [7] = (void *)(uintptr_t)fr_assoc_slot7,
    [WINRT_ASSOC_DESTROY] = (void *)(uintptr_t)fr_assoc_destroy,
    [WINRT_ASSOC_REMOTE_BYTES] = (void *)(uintptr_t)fr_assoc_remote_bytes,
    [10] = (void *)(uintptr_t)fr_assoc_slot10,  [11] = (void *)(uintptr_t)fr_assoc_slot11,
    [12] = (void *)(uintptr_t)fr_assoc_slot12,  [13] = (void *)(uintptr_t)fr_assoc_slot13,
    [14] = (void *)(uintptr_t)fr_assoc_slot14,  [15] = (void *)(uintptr_t)fr_assoc_slot15};

/* ::1, or IPv4-mapped 127.0.0.0/8 (a sockaddr_in6's 16 address bytes): this PC's own Lobby Engine. */
static int fr_loopback(const unsigned char *a) {
    int zero = 1;
    for (int i = 0; i < 10 && zero; ++i) {
        zero = a[i] == 0;
    }
    if (zero && a[10] == 0xff && a[11] == 0xff) {
        return a[12] == 127;
    }
    for (int i = 10; i < 15 && zero; ++i) {
        zero = a[i] == 0;
    }
    return zero && a[15] == 1;
}

/* Template slot 8 (WINRT_TEMPLATE_CREATE): CreateAssociationAsync(remote SecureDeviceAddress, behavior, out). */
static HRESULT STDMETHODCALLTYPE fr_template_create(FrWrap *self, FrCom *remote, int behavior, void **out) {
    (void)self;
    (void)behavior;
    if (!fi_launch_network_allowed()) {
        if (out) *out = 0;
        return E_ACCESSDENIED;
    }
    wchar_t base64[128];
    base64[0] = 0;
    if (remote) {
        typedef HRESULT(STDMETHODCALLTYPE * Base64Fn)(FrCom *, void **);
        void *text = 0;
        Base64Fn get = (Base64Fn)((void *const *)(const void *)remote->lpVtbl)[10];
        if (SUCCEEDED(get(remote, &text))) {
            fr_hstring(text, base64, ARRAY_COUNT(base64));
        }
        /* The HSTRING is the caller's to free; Azimuth's strings are reference-less here, as in
           azimuth_net.c, so it is left alone. */
    }
    FrAssociation *association = fr_alloc(sizeof(*association));
    if (!association) {
        return E_OUTOFMEMORY;
    }
    association->lpVtbl = fr_assoc_vtable;
    association->references = 1;
    association->remote = fr_world_address(base64);
    if (!fi_launch_network_allowed()) {
        fr_assoc_release(association);
        if (out) *out = 0;
        return E_ACCESSDENIED;
    }
    /* Role comes from the server's destination, before a joining proxy rewrites it to loopback. */
    FrSockaddrIn6 original_remote = association->remote;
    if (azimuth_proxy_start(&association->remote, &association->remote) < 0) {
        fr_assoc_release(association);
        if (out) *out = 0;
        return E_ACCESSDENIED;
    }
    azimuth_world_lan_entered(&association->remote); /* carstate's own socket for a world on this network */
    if (fi_launch_protocol()) {
        /* OD-253 CR-L54 (OD-54's shape): the world is this PC's own Lobby Engine on loopback when it
           hosts (the lobby's session names the host 127.0.0.1:<port> or [::1]:<port>); the launcher
           hears which. Only that loopback port is ever in a frame, never another address. */
        unsigned port = ((original_remote.port & 0xffu) << 8) | (original_remote.port >> 8);
        if (port && port != 9) { /* ::1 port 9 is "nowhere" */
            if (fr_loopback(original_remote.address)) {
                char detail[16] = "host:";
                size_t n = 5;
                char digits[6];
                int d = 0;
                for (unsigned p = port; p && d < 5; p /= 10) {
                    digits[d++] = (char)('0' + p % 10);
                }
                while (d) {
                    detail[n++] = digits[--d];
                }
                detail[n] = 0;
                azimuth_world_launcher_host(port);
                fr_log("the world is this PC's own lobby (loopback); the launcher hears its port.");
                fi_launch_event(FI_EVENT_FREE_ROAM_ENTERED, detail);
            } else {
                azimuth_world_launcher_host(0);
                fi_launch_event(FI_EVENT_FREE_ROAM_ENTERED, "join");
            }
        }
    }
    fi_ticket_guard_associated(); /* T34: a found target was joined, not left */
    fr_log("SecureDeviceAssociationTemplate.CreateAssociationAsync -> completed.");
    return fr_completed((FrCom *)(void *)association, out);
}

static void *fr_template_vtable[FR_SLOTS];

/* Statics slot 6: GetTemplateByName(name, out); the template is wrapped. */
static HRESULT STDMETHODCALLTYPE fr_template_by_name(FrWrap *self, void *name, FrCom **out) {
    typedef HRESULT(STDMETHODCALLTYPE * Fn)(FrCom *, void *, FrCom **);
    HRESULT result = ((Fn)((void *const *)(const void *)self->inner->lpVtbl)[6])(self->inner, name, out);
    if (SUCCEEDED(result) && out && *out) {
        FrWrap *wrap = fr_wrap(*out, fr_template_vtable, 0);
        if (wrap) *out = (FrCom *)(void *)wrap;
    }
    wchar_t text[64];
    FR_LINE(line);
    fr_text(&line, "FREEROAM: association template \"");
    fr_wide(&line, text, fr_hstring(name, text, ARRAY_COUNT(text)));
    fr_text(&line, SUCCEEDED(result) ? "\" wrapped." : "\" refused by Azimuth.");
    fr_end(&line);
    return result;
}

/* -------------------------------------------------------- device addresses */
/* Statics slot 9 GetLocal(out), slot 11 FromBase64String(text, out); instance slot 10
   GetBase64String(out) answers what the object was made from. */

static wchar_t fr_local_base64[48];

static HRESULT STDMETHODCALLTYPE fr_address_base64(FrWrap *self, void **out) {
    return azimuth_net_make_hstring(self->base64, out);
}
static void *fr_address_vtable[FR_SLOTS];

static HRESULT fr_address_from(FrWrap *statics, const wchar_t *base64, FrCom **out) {
    typedef HRESULT(STDMETHODCALLTYPE * Fn)(FrCom *, void *, FrCom **);
    void *text = 0;
    HRESULT result = azimuth_net_make_hstring(base64, &text);
    if (FAILED(result)) {
        return result;
    }
    result = ((Fn)((void *const *)(const void *)statics->inner->lpVtbl)[11])(statics->inner, text, out);
    if (SUCCEEDED(result) && out && *out) {
        FrWrap *wrap = fr_wrap(*out, fr_address_vtable, 0);
        if (wrap) {
            size_t length = fr_wide_length(base64);
            if (length >= ARRAY_COUNT(wrap->base64)) length = ARRAY_COUNT(wrap->base64) - 1;
            memory_copy(wrap->base64, base64, length * sizeof(wchar_t));
            wrap->base64[length] = 0;
            *out = (FrCom *)(void *)wrap;
        }
    }
    return result;
}
static HRESULT STDMETHODCALLTYPE fr_address_local(FrWrap *self, FrCom **out) {
    HRESULT result = fr_address_from(self, fr_local_base64, out);
    static volatile LONG logged;
    if (!InterlockedExchange(&logged, 1)) fr_log_hr("SecureDeviceAddress.GetLocal ->", result);
    return result;
}
static HRESULT STDMETHODCALLTYPE fr_address_from_base64(FrWrap *self, void *text, FrCom **out) {
    wchar_t base64[96];
    fr_hstring(text, base64, ARRAY_COUNT(base64));
    return fr_address_from(self, base64, out);
}

/* fr_build_vtables (freeroam.c): the device address and association template statics, and their objects. */
void fr_world_vtables(void **address_statics, void **template_statics) {
    fr_vtable_base(address_statics);
    address_statics[9] = (void *)(uintptr_t)fr_address_local;
    address_statics[11] = (void *)(uintptr_t)fr_address_from_base64;
    fr_vtable_base(fr_address_vtable);
    fr_address_vtable[10] = (void *)(uintptr_t)fr_address_base64;
    fr_vtable_base(template_statics);
    template_statics[6] = (void *)(uintptr_t)fr_template_by_name;
    fr_vtable_base(fr_template_vtable);
    fr_template_vtable[WINRT_TEMPLATE_CREATE] = (void *)(uintptr_t)fr_template_create;
}

/* azimuth_apply_freeroam: [hook] FreeRoamWorld (cut to fit); 1 when one is set. */
int fr_world_set_override(const wchar_t *world) {
    size_t n = 0;
    while (world[n] && n + 1 < ARRAY_COUNT(fr_world_override)) {
        fr_world_override[n] = world[n];
        ++n;
    }
    fr_world_override[n] = 0;
    return fr_world_override[0] != 0;
}

/* azimuth_apply_freeroam: what GetLocal's addresses answer, the base64 of `text`. */
void fr_world_set_local(const char *text) {
    fr_base64_encode(text, fr_local_base64, ARRAY_COUNT(fr_local_base64));
}
