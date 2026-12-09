/* ForzaMP hook, GPL-3.0-or-later (see LICENSE). */
/* Azimuth's WinRT activation (winrt_activation.h): its GetActivationFactory detoured to net_get_activation_factory,
   which hands each class to its filter (DataWriter, DataReader, NetworkInformation, free roam, RTA) and writes the
   activation trace; the guarded jump both detours use; Azimuth's HSTRINGs. */
#include "winrt_activation.h"
#include "winrt_com.h"
#include "winrt_streams.h"
#include "winrt_connectivity.h"
#include "winrt_xbl_token.h"
#include "../forzamp.h"
#include "../../core/logging.h"
#include "../../core/sha256.h"
#include "../../core/support.h"

#define NET_HOOK_JUMP_BYTES 14u

/* ------------------------------------------------------------ WinRT trace */
/* Diagnostics for the offline gates: which WinRT classes the game activates
   (Azimuth's vccorlib110!GetActivationFactoryByPCWSTR) and whether it asks
   User for an Xbox Live token. Written to forzamp.log. */

#define NET_TRACE_MAX_LINES 400
/* The activation (0.9.7: FUN_14006da50) asks its providers (net_offsets) in order;
   REGDB_E_CLASSNOTREG means "next". */
typedef HRESULT (*NetActivationProvider)(const wchar_t *, const void *, void **);

static volatile LONG net_trace_lines;
SRWLOCK net_trace_lock = SRWLOCK_INIT;
static unsigned net_trace_seen[512];
static unsigned net_trace_seen_count;

static int net_trace_first(const wchar_t *name, HRESULT result) {
    unsigned hash = 2166136261u ^ (unsigned)result;
    for (const wchar_t *p = name; p && *p; ++p) {
        hash = (hash ^ (unsigned)*p) * 16777619u;
    }
    int first = 1;
    AcquireSRWLockExclusive(&net_trace_lock);
    for (unsigned i = 0; i < net_trace_seen_count; ++i) {
        if (net_trace_seen[i] == hash) {
            first = 0;
            break;
        }
    }
    if (first && net_trace_seen_count < ARRAY_COUNT(net_trace_seen)) {
        net_trace_seen[net_trace_seen_count++] = hash;
    }
    ReleaseSRWLockExclusive(&net_trace_lock);
    return first;
}

void net_trace_line(Buffer *line) {
    if (InterlockedIncrement(&net_trace_lines) <= NET_TRACE_MAX_LINES &&
        buffer_append_text(line, "\r\n")) {
        log_append((const char *)line->data);
    }
    buffer_free(line);
}

HRESULT net_activate_raw(const wchar_t *name, const void *iid, void **out,
                                unsigned *provider_out) {
    HRESULT result = REGDB_E_CLASSNOTREG;
    unsigned provider = 0;
    *out = 0;
    for (; provider < ARRAY_COUNT(net_offsets->net_activation_providers); ++provider) {
        NetActivationProvider call = (NetActivationProvider)(uintptr_t)(
            net_azimuth_base + net_offsets->net_activation_providers[provider]);
        result = call(name, iid, out);
        if (result != REGDB_E_CLASSNOTREG) {
            break;
        }
    }
    if (provider_out) {
        *provider_out = provider;
    }
    return result;
}

static int net_wide_equal(const wchar_t *left, const wchar_t *right) {
    while (*left && *left == *right) {
        ++left;
        ++right;
    }
    return *left == *right;
}

static HRESULT net_get_activation_factory(const wchar_t *name, const void *iid, void **out) {
    if (!name || !out) {
        return E_POINTER;
    }
    unsigned provider = 0;
    HRESULT result = net_activate_raw(name, iid, out, &provider);
    if (SUCCEEDED(result) && *out && iid && memory_equal(iid, net_iid_activation_factory, 16) &&
        net_wide_equal(name, L"Windows.Storage.Streams.DataWriter")) {
        net_writer_filter(out);
    }
    if (SUCCEEDED(result) && *out && iid && memory_equal(iid, net_iid_data_reader_statics, 16) &&
        net_wide_equal(name, L"Windows.Storage.Streams.DataReader")) {
        net_reader_filter(out);
    }
    if (SUCCEEDED(result) && *out && iid &&
        memory_equal(iid, net_iid_network_information_statics, 16) &&
        net_wide_equal(name, L"Windows.Networking.Connectivity.NetworkInformation")) {
        net_netinfo_filter(out);
    }
    if (SUCCEEDED(result) && *out) {
        azimuth_freeroam_filter(name, iid, out);
    }
    /* 4.0: the RTA websocket is answered here (rta.c), for a game whose profile has fake_rta */
    if (SUCCEEDED(result) && *out) {
        azimuth_rta_filter(name, iid, out);
    }
    if (net_trace_first(name, result)) {
        Buffer line = {0};
        if (buffer_append_text(&line, "WINRT: activate ") &&
            buffer_append_json_wide(&line, name, wide_length(name)) &&
            buffer_append_text(&line, " provider=") &&
            buffer_append_number(&line, provider) && buffer_append_text(&line, " -> ")) {
            buffer_append_hresult(&line, result);
        }
        net_trace_line(&line);
    }
    /* Azimuth terminates the process here on failure; the log line above is
       the point of this build, so hand the failure back instead. */
    return result;
}

typedef HRESULT (*NetCreateStringFn)(const wchar_t *, unsigned, void **);

HRESULT net_make_hstring(const wchar_t *text, void **out) {
    if (!out) {
        return E_POINTER;
    }
    NetCreateStringFn create = (NetCreateStringFn)(uintptr_t)(net_azimuth_base + net_offsets->hstring_create);
    return create(text, (unsigned)wide_length(text), out);
}
HRESULT azimuth_net_make_hstring(const wchar_t *text, void **out) {
    return net_azimuth_base && net_offsets ? net_make_hstring(text, out) : E_FAIL;
}

int net_write_jump(unsigned char *at, const void *target, const unsigned char *hash,
                          unsigned hashed) {
    unsigned char current[32], digest[32];
    unsigned char jump[NET_HOOK_JUMP_BYTES] = {0xff, 0x25, 0x00, 0x00, 0x00, 0x00};
    uintptr_t value = (uintptr_t)target;
    for (unsigned i = 0; i < 8; ++i) {
        jump[6 + i] = (unsigned char)(value >> (8 * i));
    }
    if (hashed > sizeof(current) || !memory_read(at, current, hashed)) {
        return 0;
    }
    if (memory_equal(current, jump, sizeof(jump))) {
        return 2;
    }
    Sha256Context context;
    sha256_initialize(&context);
    sha256_update(&context, current, hashed);
    sha256_finalize(&context, digest);
    if (!memory_equal(digest, hash, sizeof(digest))) {
        return 0;
    }
    DWORD old_protection, ignored;
    if (!VirtualProtect(at, sizeof(jump), PAGE_EXECUTE_READWRITE, &old_protection)) {
        return -1;
    }
    memory_copy(at, jump, sizeof(jump));
    FlushInstructionCache(GetCurrentProcess(), at, sizeof(jump));
    VirtualProtect(at, sizeof(jump), old_protection, &ignored);
    return 1;
}

void net_install_trace(void) {
    int activation = net_write_jump(net_azimuth_base + net_offsets->net_activation,
                                    (const void *)net_get_activation_factory,
                                    net_offsets->net_activation_hash, 0x20);
    log_append(activation > 0 ? "WINRT: activation trace installed.\r\n"
                              : "WINRT: activation trace NOT installed (unexpected bytes).\r\n");
    xbl_token_install();
}
