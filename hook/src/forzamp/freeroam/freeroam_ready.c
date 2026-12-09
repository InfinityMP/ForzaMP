/* ForzaMP hook, GPL-3.0-or-later (see LICENSE). */
/* The game's GameSessionReady (freeroam_ready.h; W7b, for a profile with party_session_ready): the delegate it adds at
   IPartyStatics 16 kept, and fired with the hook's own MultiplayerSessionReference on the launcher's SessionReady
   (fi_party_session_ready). */
#include "freeroam_ready.h"
#include "../forzamp.h"
#include "../../core/support.h"
#include "session_ready.h"
#include "freeroam_line.h"
#include "freeroam_com.h"
#include "freeroam_observe.h"
#include "../winrt/winrt_abi.h"
#include "../winrt/winrt_com.h"

/* ------------------------------------------------------ GameSessionReady */
/* W7b (OD-206, CR-S99 4, lobby spec 11.3-11.4, route 1; FM5 only, by the profile's party_session_ready): the game adds its
   GameSessionReady delegate at IPartyStatics slot 16 (add_, handler and &token; FM5's caller 0x140be6550). The add_ still goes
   to Azimuth (for its token); the hook keeps one reference to the handler. On a lobby move that names the host's session (4.0:
   the lobby intent's gameSession, the game's FiGameOps lobby_intent) fi_party_session_ready invokes it: delegate slot 3,
   Invoke(delegate, sender NULL, args), args a hook-owned IInspectable whose slot 6 get_GameSession hands out an AddRef'd
   MultiplayerSessionReference of the host's session, the hook's own (fm5-11, fr_ready_own_reference).
   The game (0x140bd64e0) reads the ref from args under PartyManager's lock and shows its own Join popup; a person accepts it.
   VERIFIED (lobby spec 11.9): the reference's getters (slot 6 SessionName, 7 ServiceConfigurationId, 8
   SessionTemplateName); FM5 never calls slot 17 (no site reaches +0x88), so the latest
   add_ is the one kept, every add_ is logged, and nothing relies on 17 (its handler stays for a token that matches).
   VERIFIED by T3 (fm5-11, spec 11.4 item 5, still logged on every call): a raw args pointer without a QueryInterface first,
   a NULL sender, and a call from a thread that is not the game's. OPEN: whether the game adds at slot 16 again after boot. */
static SRWLOCK fr_ready_lock = SRWLOCK_INIT;
static FrCom *fr_ready_delegate;      /* one reference of ours, or null */
static unsigned long long fr_ready_token; /* the token Azimuth's add_ wrote, 0 when none */
/* W-13: no COM call under fr_ready_lock, so a SessionReady takes the kept reference out (borrowed) and puts it back after; a
   remove_ of its token meanwhile marks it dropped, and an add_ meanwhile keeps the newer one. */
static int fr_ready_borrowed, fr_ready_dropped;

static void fr_ready_line(const char *text) {
    FR_LINE(line);
    fr_text(&line, "FREEROAM: GameSessionReady (W7b): ");
    fr_text(&line, text);
    fr_end(&line);
}

/* fm5-9 (T3, 2026-11-07): FM5's GameSessionReady delegate is a C++/CX object whose vtable and code are in the
   game image Azimuth maps by hand, which Windows knows as no module, so fr_obs_com refused it ("add_ passed no COM handler").
   Its QueryInterface also counts when it lies inside the selected game's image; the null and readable checks stay. W7b only:
   FH2's observer keeps fr_obs_com. Fills the vtable and QueryInterface read, for the log; 1 in the image, 2 in a module. */
static int fr_ready_handler(void *object, const unsigned char *image, size_t image_size, void **vtable_out, void **query_out) {
    void *vtable = 0, *query = 0;
    *vtable_out = 0;
    *query_out = 0;
    if (!object || !memory_read(object, &vtable, sizeof(vtable)) || !vtable || !memory_read(vtable, &query, sizeof(query)) ||
        !query) {
        return 0;
    }
    *vtable_out = vtable;
    *query_out = query;
    if (image && image_size && (const unsigned char *)query >= image && (size_t)((const unsigned char *)query - image) < image_size) {
        return 1;
    }
    return fr_obs_com(object) ? 2 : 0;
}

static HRESULT STDMETHODCALLTYPE fr_party_add_session_ready(FrWrap *self, uintptr_t a, uintptr_t b, uintptr_t c,
                                                            uintptr_t d, uintptr_t e, uintptr_t f) {
    if (!fi_game_profile()->party_session_ready) return fr_observe16(self, a, b, c, d, e, f); /* FH2: observed, as before */
    FrCall6 call = (FrCall6)((void *const *)(const void *)self->inner->lpVtbl)[WINRT_PARTY_SESSION_READY_ADD];
    HRESULT result = call(self->inner, a, b, c, d, e, f);
    fr_observed(self, WINRT_PARTY_SESSION_READY_ADD, fr_obs_next(self->observe, WINRT_PARTY_SESSION_READY_ADD), result, "forwarded (W7b: GameSessionReady add_, its delegate is kept)",
                a, b, c, d, e, f);
    FrCom *handler = (FrCom *)a;
    void *vtable = 0, *query = 0;
    const int where = fr_ready_handler(handler, fi_game_selected_image, fi_game_profile()->image_size, &vtable, &query);
    {
        FR_LINE(seen);
        fr_text(&seen, "FREEROAM: GameSessionReady (W7b): add_ handler 0x");
        fr_hex(&seen, (unsigned long long)a, 16);
        fr_text(&seen, ", vtable 0x");
        fr_hex(&seen, (unsigned long long)(uintptr_t)vtable, 16);
        fr_text(&seen, ", QueryInterface 0x");
        fr_hex(&seen, (unsigned long long)(uintptr_t)query, 16);
        fr_text(&seen, where == 1 ? " (in the game image)." : where == 2 ? " (in a loaded module)." : " (not code we know).");
        fr_end(&seen);
    }
    if (!where) {
        fr_ready_line("add_ passed no COM handler; nothing kept.");
        return result;
    }
    unsigned long long token = 0;
    if (SUCCEEDED(result) && b) memory_read((const void *)b, &token, sizeof(token));
    handler->lpVtbl->AddRef(handler);
    AcquireSRWLockExclusive(&fr_ready_lock);
    FrCom *old = fr_ready_delegate;
    fr_ready_delegate = handler;
    fr_ready_token = token;
    ReleaseSRWLockExclusive(&fr_ready_lock);
    if (old) old->lpVtbl->Release(old);
    FR_LINE(line);
    fr_text(&line, "FREEROAM: GameSessionReady (W7b): delegate kept from IPartyStatics.16 (Azimuth's add_ 0x");
    fr_hex(&line, (unsigned)result, 8);
    fr_text(&line, token ? ", token set" : ", no token");
    fr_text(&line, old ? "; it replaces the one kept before)." : ").");
    fr_end(&line);
    return result;
}

static HRESULT STDMETHODCALLTYPE fr_party_remove_session_ready(FrWrap *self, uintptr_t a, uintptr_t b, uintptr_t c,
                                                               uintptr_t d, uintptr_t e, uintptr_t f) {
    if (!fi_game_profile()->party_session_ready) return fr_observe17(self, a, b, c, d, e, f); /* FH2: observed, as before */
    FrCall6 call = (FrCall6)((void *const *)(const void *)self->inner->lpVtbl)[WINRT_PARTY_SESSION_READY_REMOVE];
    HRESULT result = call(self->inner, a, b, c, d, e, f);
    fr_observed(self, WINRT_PARTY_SESSION_READY_REMOVE, fr_obs_next(self->observe, WINRT_PARTY_SESSION_READY_REMOVE), result, "forwarded (W7b: GameSessionReady remove_, INFERRED)",
                a, b, c, d, e, f);
    AcquireSRWLockExclusive(&fr_ready_lock);
    FrCom *old = fr_ready_delegate && (unsigned long long)a == fr_ready_token ? fr_ready_delegate : 0;
    if (old) fr_ready_delegate = 0, fr_ready_token = 0;
    int dropped = !old && fr_ready_borrowed && (unsigned long long)a == fr_ready_token;
    if (dropped) fr_ready_dropped = 1, fr_ready_token = 0;
    ReleaseSRWLockExclusive(&fr_ready_lock);
    if (old) old->lpVtbl->Release(old);
    fr_ready_line(old || dropped ? "the kept delegate's token was removed (IPartyStatics.17); it is no longer kept."
                                 : "IPartyStatics.17 named another token; the kept delegate stays.");
    return result;
}

/* The args object (GameSessionReadyEventArgs as FUN_14014cda0 reads it; T3 VERIFIED, fm5-11): IInspectable, then slot 6 get_GameSession. */
typedef struct {
    void *const *lpVtbl;
    volatile LONG references;
    FrCom *reference;
} FrReadyArgs;
static volatile LONG fr_ready_queries;

static void fr_guid_text(FrLine *line, const GUID *guid) {
    fr_hex(line, guid->Data1, 8);
    fr_text(line, "-");
    fr_hex(line, guid->Data2, 4);
    fr_text(line, "-");
    fr_hex(line, guid->Data3, 4);
    fr_text(line, "-");
    for (unsigned i = 0; i < 8; ++i) {
        if (i == 2) fr_text(line, "-");
        fr_hex(line, guid->Data4[i], 2);
    }
}

static HRESULT STDMETHODCALLTYPE fr_ready_args_query(FrReadyArgs *self, REFIID iid, void **out) {
    if (!out) return E_POINTER;
    /* generous (spec 11.4 item 5): every interface is this object; each asked IID is logged, the first 16 */
    if (iid && InterlockedIncrement(&fr_ready_queries) <= 16) {
        FR_LINE(line);
        fr_text(&line, "FREEROAM: GameSessionReady (W7b): args QueryInterface {");
        fr_guid_text(&line, iid);
        fr_text(&line, "} answered with the args object.");
        fr_end(&line);
    }
    InterlockedIncrement(&self->references);
    *out = self;
    return S_OK;
}
static ULONG STDMETHODCALLTYPE fr_ready_args_add_ref(FrReadyArgs *self) { return (ULONG)InterlockedIncrement(&self->references); }
static ULONG STDMETHODCALLTYPE fr_ready_args_release(FrReadyArgs *self) {
    LONG left = InterlockedDecrement(&self->references);
    if (!left) {
        if (self->reference) self->reference->lpVtbl->Release(self->reference);
        fr_free(self);
    }
    return (ULONG)left;
}
static HRESULT STDMETHODCALLTYPE fr_ready_args_session(FrReadyArgs *self, FrCom **out) {
    if (!out) return E_POINTER;
    *out = self->reference;
    if (self->reference) self->reference->lpVtbl->AddRef(self->reference);
    fr_ready_line("the game read args slot 6 (get_GameSession): the session reference was handed out.");
    return self->reference ? S_OK : E_FAIL;
}
static HRESULT STDMETHODCALLTYPE fr_ready_args_other(FrReadyArgs *self) {
    (void)self;
    fr_ready_line("the game called an args slot past 6 (not in the spec): E_NOTIMPL.");
    return FR_E_NOTIMPL;
}
static void *const fr_ready_args_vtable[12] = {
    (void *)(uintptr_t)fr_ready_args_query,   (void *)(uintptr_t)fr_ready_args_add_ref,
    (void *)(uintptr_t)fr_ready_args_release, (void *)(uintptr_t)fr_iids,
    (void *)(uintptr_t)fr_class_name,         (void *)(uintptr_t)fr_trust,
    (void *)(uintptr_t)fr_ready_args_session, (void *)(uintptr_t)fr_ready_args_other,
    (void *)(uintptr_t)fr_ready_args_other,   (void *)(uintptr_t)fr_ready_args_other,
    (void *)(uintptr_t)fr_ready_args_other,   (void *)(uintptr_t)fr_ready_args_other};

static void fr_ascii_wide(const char *text, wchar_t *out, size_t capacity) {
    size_t n = 0;
    while (text && text[n] && n + 1 < capacity) {
        out[n] = (wchar_t)(unsigned char)text[n];
        ++n;
    }
    out[n] = 0;
}

/* fm5-10, fm5-11 (W7b, OD-206, lobby spec 11.9). T3, 2026-11-07, VERIFIED: Azimuth's own MultiplayerSessionReference
   (vtable 0x1408596e0 in azimuth.exe) ignores factory 9cf4368e slot 6's strings and its getters return null, whatever made the
   strings, so the game sent GET .../sessiontemplates//sessions/ (400). The hook's own reference (below) worked: the game used it,
   GET 200 with 2 members, member PUT 200, the lobby 5 s later. So it is the only reference W7b hands out; the factory is not
   called. Its HSTRINGs come from the game's own resolved WindowsCreateString, the pointer in its IAT slot at image RVA
   hstring_create_rva (FM5 0x101bca0, called through 0x140136a80; T3: 0x14017f370 in azimuth.exe, Azimuth's FSH2 layout, the one
   fr_hstring reads), and from Azimuth's maker when that pointer is unusable. */
typedef HRESULT(WINAPI *FrCreateStringFn)(const wchar_t *text, unsigned length, void **out);
static const char *const fr_ready_part_names[3] = {"session name", "scid", "template"};
static const char *const fr_ready_getter_names[3] = {"SessionName", "ServiceConfigurationId", "SessionTemplateName"};

/* Where code lies: 1 in the selected game's image, 2 in a loaded module, 0 neither. */
static int fr_ready_code_where(const void *code, const unsigned char *image, size_t image_size) {
    HMODULE module = 0;
    if (!code) return 0;
    if (image && image_size && (const unsigned char *)code >= image && (size_t)((const unsigned char *)code - image) < image_size) {
        return 1;
    }
    return GetModuleHandleExW(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, (LPCWSTR)code,
                              &module) &&
                   module
               ? 2
               : 0;
}

/* The game's WindowsCreateString: the pointer in its IAT slot at image + rva, read without faulting. Null unless the slot lies
   in the image and holds a pointer to code of the image or of a loaded module. *slot_out is the pointer read, *where_out as
   fr_ready_code_where. */
static FrCreateStringFn fr_ready_creator(const unsigned char *image, size_t image_size, unsigned rva, void **slot_out,
                                         int *where_out) {
    void *pointer = 0;
    *slot_out = 0;
    *where_out = 0;
    if (!image || !rva || image_size < sizeof(pointer) || rva > image_size - sizeof(pointer) ||
        !memory_read(image + rva, &pointer, sizeof(pointer))) {
        return 0;
    }
    *slot_out = pointer;
    *where_out = fr_ready_code_where(pointer, image, image_size);
    return *where_out ? (FrCreateStringFn)(uintptr_t)pointer : 0;
}

/* fm5-12 (W7b): freeing the hook's own HSTRINGs. The game's import table holds Azimuth's WindowsCreateString (T3: 0x14017f370 in
   azimuth.exe) and the game's WindowsDeleteString import is not in the row, so the delete is found from the create: Azimuth
   builds the two next to each other, and its delete starts (after int3 padding) with `test rcx,rcx; je; cmp dword [rcx],"FSH2"`
   (azimuth.exe 0.9.10 FM5: 0x14017f460, 0xf0 after the create; it drops the reference and HeapFrees a heap string). The signature
   (W11: the Azimuth build's, AzimuthOffsets hstring_delete_*, offsets.c) is searched in the hstring_delete_scan (0x300) bytes
   after the create, read without faulting; nothing found (a build that differs, a fake create, no build known) means the string
   is left as before, never a guess. */
typedef HRESULT(WINAPI *FrDeleteStringFn)(void *hstring);
#define FR_DELETE_READ_MAX 0x400u
static FrDeleteStringFn fr_ready_deleter(FrCreateStringFn create, const AzimuthOffsets *azimuth) {
    unsigned char code[FR_DELETE_READ_MAX];
    const unsigned char *signature = azimuth ? azimuth->hstring_delete_signature : 0;
    unsigned size = signature ? azimuth->hstring_delete_signature_size : 0, scan = signature ? azimuth->hstring_delete_scan : 0;
    if (!create || !size || scan + size > sizeof(code) || !memory_read((const void *)(uintptr_t)create, code, scan + size)) return 0;
    for (unsigned i = 0; i < scan; ++i) {
        int same = 1;
        for (unsigned j = 0; same && j < size; ++j) {
            same = j == azimuth->hstring_delete_any || code[i + j] == signature[j]; /* the jump distance, any */
        }
        if (!same) continue;
        unsigned start = i;
        while (start > 0 && i - start < 0x40 && code[start - 1] != 0xcc) --start; /* the function starts after int3 padding */
        if (start == 0 || code[start - 1] != 0xcc || start == i) return 0;
        return (FrDeleteStringFn)(uintptr_t)((const unsigned char *)(uintptr_t)create + start);
    }
    return 0;
}

/* The game's own WindowsDeleteString: the pointer in its IAT slot at image + rva (fm5-12, : FM5 0x101bcf8), under the same
   rule as the create (code of the image or of a loaded module); the signature scan above only when the row has none or the read
   fails. Logs the pointer and where it came from once. */
static volatile LONG fr_ready_delete_logged;
static FrDeleteStringFn fr_ready_delete_for(FrCreateStringFn create) {
    const FiGameProfile *game = fi_game_profile();
    void *slot = 0;
    int where = 0;
    FrDeleteStringFn found = 0;
    const char *how = "the row's IAT slot";
    if (game->hstring_delete_iat_rva) {
        found = (FrDeleteStringFn)(uintptr_t)fr_ready_creator(fi_game_selected_image, game->image_size, game->hstring_delete_iat_rva,
                                                              &slot, &where);
    }
    if (!found) {
        found = fr_ready_deleter(create, net_offsets);
        how = "the signature scan after the create (no usable row slot)";
    }
    if (!InterlockedExchange(&fr_ready_delete_logged, 1)) {
        FR_LINE(line);
        fr_text(&line, "FREEROAM: GameSessionReady (W7b): HSTRINGs are freed by ");
        if (found) {
            fr_text(&line, "0x");
            fr_hex(&line, (unsigned long long)(uintptr_t)found, 16);
            fr_text(&line, ", found by ");
            fr_text(&line, how);
            fr_text(&line, ".");
        } else {
            fr_text(&line, "nothing (no delete found); they are left.");
        }
        fr_end(&line);
    }
    return found;
}

/* Frees one HSTRING made by the game's `create` (fm5-12): a no-op for null, for a null create (Azimuth's maker, stack or reference
   strings are never passed) or when no delete is found. */
static void fr_ready_free_string(FrCreateStringFn create, void *text) {
    FrDeleteStringFn drop = text && create ? fr_ready_delete_for(create) : 0;
    if (drop) (void)drop(text);
}

/* One HSTRING: the game's WindowsCreateString when there is one, else Azimuth's maker (fm5-10). */
static HRESULT fr_ready_string(FrCreateStringFn create, const wchar_t *text, void **out) {
    if (!out) return E_POINTER;
    *out = 0;
    return create ? create(text, (unsigned)fr_wide_length(text), out) : azimuth_net_make_hstring(text, out);
}

/* The hook's own MultiplayerSessionReference (fm5-11: the only one W7b hands out; T3 VERIFIED that the game takes it): an
   IInspectable whose slots 6, 7 and 8 answer SessionName, ServiceConfigurationId and SessionTemplateName (lobby spec 11.9 getter
   order), each a new HSTRING made by the game's WindowsCreateString when usable (so the game can free it with its own
   WindowsDeleteString), else Azimuth's maker. The class's own IID is not known, so QueryInterface answers every interface but the
   classic COM ones, IUnknown aside, with this object, and logs the first 16 others it was asked: a game that asks for another
   interface shows up there. */
typedef struct {
    void *const *lpVtbl;
    volatile LONG references;
    FrCreateStringFn create;
    wchar_t parts[3][FI_SESSION_READY_PART + 1]; /* name, scid, template */
} FrReadyReference;
static volatile LONG fr_ready_reference_queries;

static HRESULT STDMETHODCALLTYPE fr_ready_ref_query(FrReadyReference *self, REFIID iid, void **out) {
    if (!out) return E_POINTER;
    *out = 0;
    if (!iid) return E_POINTER;
    if (fr_is_classic_com(iid)) return E_NOINTERFACE;
    if (!fr_guid_is(iid, &fr_iid_unknown) && !fr_guid_is(iid, &fr_iid_inspectable) && !fr_guid_is(iid, &fr_iid_agile) &&
        InterlockedIncrement(&fr_ready_reference_queries) <= 16) {
        FR_LINE(line);
        fr_text(&line, "FREEROAM: GameSessionReady (W7b): the hook's own reference QueryInterface {");
        fr_guid_text(&line, iid);
        fr_text(&line, "} answered with the reference (its IID is not known).");
        fr_end(&line);
    }
    InterlockedIncrement(&self->references);
    *out = self;
    return S_OK;
}
static ULONG STDMETHODCALLTYPE fr_ready_ref_add_ref(FrReadyReference *self) {
    return (ULONG)InterlockedIncrement(&self->references);
}
static ULONG STDMETHODCALLTYPE fr_ready_ref_release(FrReadyReference *self) {
    LONG left = InterlockedDecrement(&self->references);
    if (!left) fr_free(self);
    return (ULONG)left;
}
static HRESULT STDMETHODCALLTYPE fr_ready_ref_name(FrReadyReference *self, void **out) {
    return fr_ready_string(self->create, self->parts[0], out); /* slot 6 SessionName */
}
static HRESULT STDMETHODCALLTYPE fr_ready_ref_scid(FrReadyReference *self, void **out) {
    return fr_ready_string(self->create, self->parts[1], out); /* slot 7 ServiceConfigurationId (by elimination, spec 11.9) */
}
static HRESULT STDMETHODCALLTYPE fr_ready_ref_template(FrReadyReference *self, void **out) {
    return fr_ready_string(self->create, self->parts[2], out); /* slot 8 SessionTemplateName */
}
static HRESULT STDMETHODCALLTYPE fr_ready_ref_other(FrReadyReference *self) {
    (void)self;
    fr_ready_line("the game called the hook's own reference past slot 8 (not in the spec): E_NOTIMPL.");
    return FR_E_NOTIMPL;
}
static void *const fr_ready_reference_vtable[16] = {
    (void *)(uintptr_t)fr_ready_ref_query,    (void *)(uintptr_t)fr_ready_ref_add_ref,
    (void *)(uintptr_t)fr_ready_ref_release,  (void *)(uintptr_t)fr_iids,
    (void *)(uintptr_t)fr_class_name,         (void *)(uintptr_t)fr_trust,
    (void *)(uintptr_t)fr_ready_ref_name,     (void *)(uintptr_t)fr_ready_ref_scid,
    (void *)(uintptr_t)fr_ready_ref_template, (void *)(uintptr_t)fr_ready_ref_other,
    (void *)(uintptr_t)fr_ready_ref_other,    (void *)(uintptr_t)fr_ready_ref_other,
    (void *)(uintptr_t)fr_ready_ref_other,    (void *)(uintptr_t)fr_ready_ref_other,
    (void *)(uintptr_t)fr_ready_ref_other,    (void *)(uintptr_t)fr_ready_ref_other};

/* One reference of the caller's, or null when out of memory. */
static FrCom *fr_ready_own_reference(FrCreateStringFn create, const wchar_t parts[3][FI_SESSION_READY_PART + 1]) {
    FrReadyReference *self = fr_alloc(sizeof(*self));
    if (!self) return 0;
    self->lpVtbl = fr_ready_reference_vtable;
    self->references = 1;
    self->create = create;
    memory_copy(self->parts, parts, sizeof(self->parts));
    return (FrCom *)self;
}

/* The hook's own reference's three HSTRING getters (slots 6 to 8, lobby spec 11.9) against what was passed, for the log: one
   line per getter (its HRESULT and text; session name, scid and template are not personal), then which slot answers which
   part. 1 when slots 6, 7 and 8 read back name, scid and template. */
static int fr_ready_reference_log(FrCom *reference, FrCreateStringFn create, const wchar_t parts[3][FI_SESSION_READY_PART + 1]) {
    int matched = 1;
    FR_LINE(line);
    fr_text(&line, "FREEROAM: GameSessionReady (W7b): the hook's own reference reads back");
    for (unsigned slot = 6; slot <= 8; ++slot) {
        typedef HRESULT(STDMETHODCALLTYPE * GetFn)(FrCom *, void **);
        void *text = 0; /* freed below with the delete found from the create (fm5-12) */
        wchar_t got[FI_SESSION_READY_PART + 1];
        HRESULT result = ((GetFn)((void *const *)(const void *)reference->lpVtbl)[slot])(reference, &text);
        size_t n = SUCCEEDED(result) ? fr_hstring(text, got, ARRAY_COUNT(got)) : 0;
        if (!n) got[0] = 0;
        fr_ready_free_string(create, text);
        {
            FR_LINE(one);
            fr_text(&one, "FREEROAM: GameSessionReady (W7b): the hook's own reference slot ");
            fr_number(&one, slot);
            fr_text(&one, " ");
            fr_text(&one, fr_ready_getter_names[slot - 6]);
            fr_text(&one, " -> 0x");
            fr_hex(&one, (unsigned)result, 8);
            fr_text(&one, ", text \"");
            fr_wide(&one, got, n);
            fr_text(&one, "\".");
            fr_end(&one);
        }
        fr_text(&line, slot == 6 ? ": slot " : ", slot ");
        fr_number(&line, slot);
        fr_text(&line, " ");
        const char *which = 0;
        for (unsigned i = 0; n && i < 3 && !which; ++i) {
            if (fr_wide_equal(got, parts[i])) which = fr_ready_part_names[i];
        }
        if (FAILED(result)) {
            fr_text(&line, "0x");
            fr_hex(&line, (unsigned)result, 8);
        } else {
            fr_text(&line, which ? which : n ? "another text" : "empty");
        }
        matched &= SUCCEEDED(result) && n && fr_wide_equal(got, parts[slot - 6]);
    }
    fr_text(&line, ".");
    fr_end(&line);
    return matched;
}

/* The reference's string maker: the game's WindowsCreateString when the selected row has a usable one and it makes `probe`,
   else Azimuth's (null). Logs which, and why when it is Azimuth's. */
static FrCreateStringFn fr_ready_maker(const wchar_t *probe) {
    const FiGameProfile *game = fi_game_profile();
    void *slot = 0, *made = 0;
    int where = 0;
    FrCreateStringFn create = fr_ready_creator(fi_game_selected_image, game->image_size, game->hstring_create_rva, &slot, &where);
    HRESULT game_result = create ? fr_ready_string(create, probe, &made) : S_OK;
    if (SUCCEEDED(game_result)) fr_ready_free_string(create, made); /* the probe (fm5-12) */
    if (FAILED(game_result)) create = 0;
    FR_LINE(line);
    fr_text(&line, "FREEROAM: GameSessionReady (W7b): strings by ");
    if (create) {
        fr_text(&line, "the game's WindowsCreateString 0x");
        fr_hex(&line, (unsigned long long)(uintptr_t)slot, 16);
        fr_text(&line, " (its IAT slot at image RVA 0x");
        fr_hex(&line, game->hstring_create_rva, 8);
        fr_text(&line, where == 1 ? ", in the game image)." : ", in a loaded module).");
    } else {
        fr_text(&line, "Azimuth's HSTRING maker (fallback): ");
        if (!game->hstring_create_rva) {
            fr_text(&line, "this game's row has no hstring_create_rva.");
        } else if (!fi_game_selected_image) {
            fr_text(&line, "no game image is selected.");
        } else if (FAILED(game_result)) {
            fr_text(&line, "the game's WindowsCreateString 0x");
            fr_hex(&line, (unsigned long long)(uintptr_t)slot, 16);
            fr_text(&line, " answered 0x");
            fr_hex(&line, (unsigned)game_result, 8);
            fr_text(&line, ".");
        } else {
            fr_text(&line, "the IAT slot at image RVA 0x");
            fr_hex(&line, game->hstring_create_rva, 8);
            fr_text(&line, " holds 0x");
            fr_hex(&line, (unsigned long long)(uintptr_t)slot, 16);
            fr_text(&line, ", not code of the game image or a loaded module.");
        }
    }
    fr_end(&line);
    return create;
}

static unsigned fr_ready_fire(FrCom *delegate, const char *scid, const char *template_name, const char *name, unsigned *hresult);

unsigned fi_party_session_ready(const char *scid, const char *template_name, const char *name, unsigned *hresult) {
    if (hresult) *hresult = S_OK;
    FR_LINE(start);
    fr_text(&start, "FREEROAM: GameSessionReady (W7b): the launcher's SessionReady for session ");
    fr_text(&start, name);
    fr_text(&start, " (template ");
    fr_text(&start, template_name);
    fr_text(&start, "), on thread ");
    fr_number(&start, GetCurrentThreadId());
    fr_text(&start, " (not the game's; T3 took it, fm5-11).");
    fr_end(&start);
    if (!fi_game_profile()->party_session_ready) {
        fr_ready_line("this game does not take it (no party_session_ready); nothing invoked.");
        return FI_SESSION_READY_NO_DELEGATE;
    }
    AcquireSRWLockExclusive(&fr_ready_lock);
    FrCom *delegate = fr_ready_borrowed ? 0 : fr_ready_delegate; /* launch.c fires one at a time */
    if (delegate) fr_ready_delegate = 0, fr_ready_borrowed = 1, fr_ready_dropped = 0;
    ReleaseSRWLockExclusive(&fr_ready_lock);
    if (!delegate) {
        fr_ready_line("no delegate is kept (the game never added one at IPartyStatics.16); nothing invoked.");
        return FI_SESSION_READY_NO_DELEGATE;
    }
    unsigned outcome = fr_ready_fire(delegate, scid, template_name, name, hresult);
    AcquireSRWLockExclusive(&fr_ready_lock);
    int keep = !fr_ready_dropped && !fr_ready_delegate; /* not removed, and no newer add_ meanwhile */
    if (keep) fr_ready_delegate = delegate;
    fr_ready_borrowed = fr_ready_dropped = 0;
    ReleaseSRWLockExclusive(&fr_ready_lock);
    if (!keep) {
        delegate->lpVtbl->Release(delegate);
        fr_ready_line("the delegate was removed or replaced while it was fired; the older one is let go.");
    }
    return outcome;
}

/* fi_party_session_ready's work on the borrowed delegate (its reference stays the caller's). */
static unsigned fr_ready_fire(FrCom *delegate, const char *scid, const char *template_name, const char *name, unsigned *hresult) {
    /* fm5-11: the hook's own reference, always (T3 VERIFIED: Azimuth's ignores the factory's strings). */
    wchar_t parts[3][FI_SESSION_READY_PART + 1];
    fr_ascii_wide(name, parts[0], ARRAY_COUNT(parts[0]));
    fr_ascii_wide(scid, parts[1], ARRAY_COUNT(parts[1]));
    fr_ascii_wide(template_name, parts[2], ARRAY_COUNT(parts[2]));
    FrCreateStringFn create = fr_ready_maker(parts[0]);
    FrCom *reference = fr_ready_own_reference(create, (const wchar_t(*)[FI_SESSION_READY_PART + 1])parts);
    FrReadyArgs *args = reference ? fr_alloc(sizeof(*args)) : 0;
    if (!args) {
        if (reference) reference->lpVtbl->Release(reference);
        fr_ready_line("no session reference (out of memory); nothing invoked.");
        if (hresult) *hresult = (unsigned)E_OUTOFMEMORY;
        return FI_SESSION_READY_NO_REFERENCE;
    }
    fr_ready_reference_log(reference, create, (const wchar_t(*)[FI_SESSION_READY_PART + 1])parts);
    args->lpVtbl = fr_ready_args_vtable;
    args->references = 1;
    args->reference = reference; /* takes the caller's reference */
    FR_LINE(call);
    fr_text(&call, "FREEROAM: GameSessionReady (W7b): Invoke(delegate, sender NULL, args 0x");
    fr_hex(&call, (unsigned long long)(uintptr_t)args, 16);
    fr_text(&call, ") at delegate slot 3, raw args pointer without QueryInterface (both as T3 took them, fm5-11).");
    fr_end(&call);
    typedef HRESULT(STDMETHODCALLTYPE * InvokeFn)(FrCom *, void *, void *);
    HRESULT result = ((InvokeFn)((void *const *)(const void *)delegate->lpVtbl)[3])(delegate, 0, args);
    FR_LINE(done);
    fr_text(&done, "FREEROAM: GameSessionReady (W7b): Invoke returned 0x");
    fr_hex(&done, (unsigned)result, 8);
    fr_text(&done, SUCCEEDED(result) ? "; the game shows its own Join popup if its checks pass (lobby spec 11.3 steps 2-8)."
                                     : "; the game refused it.");
    fr_end(&done);
    fr_ready_args_release(args);
    if (FAILED(result)) {
        if (hresult) *hresult = (unsigned)result;
        return FI_SESSION_READY_FAILED;
    }
    return FI_SESSION_READY_INVOKED;
}

/* fr_build_vtables (freeroam.c): IPartyStatics' add_ and remove_ of GameSessionReady (observed as before for a game
   without party_session_ready). */
void fr_ready_vtables(void **party_statics) {
    party_statics[WINRT_PARTY_SESSION_READY_ADD] = (void *)(uintptr_t)fr_party_add_session_ready;
    party_statics[WINRT_PARTY_SESSION_READY_REMOVE] = (void *)(uintptr_t)fr_party_remove_session_ready;
}
