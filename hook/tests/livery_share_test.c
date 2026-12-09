/* T19 (OD-138): the livery share's preview (src/games/fh2/livery_share.c) and the game-stream helper
   it uses (src/games/fh2/game_stream.c), on a synthetic game image and synthetic streams: the build
   and byte guards, the two detours, the <= 409,600 passthrough, the fitted RGBA stream replacing the
   original, the §4a no-preview path (popup state 6, "preview ready" 1, preview null), the Create
   stub's log and the FiPngFit layout shared with the overlay. No game file, install or live process. */
#include <windows.h>
#include <stddef.h>
#include <stdio.h>
#include <string.h>
#include "../../overlay/include/fi_overlay.h"
#include "../src/games/fh2/game_stream.c"
#include "../src/games/fh2/livery_share.c"

void memory_copy(void *to, const void *from, size_t size) { memcpy(to, from, size); }
int memory_equal(const void *a, const void *b, size_t size) { return memcmp(a, b, size) == 0; }
int memory_read(const void *at, void *out, size_t size) {
    SIZE_T got = 0;
    return at && ReadProcessMemory(GetCurrentProcess(), at, out, size, &got) && got == size;
}
static unsigned logged;
static char last_line[256];
void log_append(const char *s) {
    ++logged;
    strncpy(last_line, s, sizeof(last_line) - 1);
}

static unsigned failures;
#define CHECK(x) do { if (!(x)) { ++failures; printf("FAIL line %u: %s\n", __LINE__, #x); } } while (0)

/* the hook's FiPngFitV1 is the overlay's FiPngFit, field for field */
_Static_assert(sizeof(FiPngFitV1) == sizeof(FiPngFit) && sizeof(FiPngFit) == 92, "FiPngFit size");
_Static_assert(offsetof(FiPngFitV1, max_bytes) == offsetof(FiPngFit, max_bytes) &&
               offsetof(FiPngFitV1, hard_cap_bytes) == offsetof(FiPngFit, hard_cap_bytes) &&
               offsetof(FiPngFitV1, keep_alpha) == offsetof(FiPngFit, keep_alpha) &&
               offsetof(FiPngFitV1, min_width) == offsetof(FiPngFit, min_width) &&
               offsetof(FiPngFitV1, step_count) == offsetof(FiPngFit, step_count) &&
               offsetof(FiPngFitV1, steps_permille) == offsetof(FiPngFit, steps_permille) &&
               FI_PNG_FIT_V1 == FI_PNG_FIT_VERSION && FI_PNG_FIT_V1_STEPS == FI_PNG_FIT_MAX_STEPS, "FiPngFit layout");

/* ------------------------------------------------- a fake CDynamicMemoryStream (game layout) */

typedef struct {
    void **vtable;       /* +0x00 */
    LONG refs;           /* +0x08 */
    unsigned char pad[0x24];
    unsigned char *data; /* +0x30 */
    int size, pos;       /* +0x38, +0x3c */
    unsigned char rest[0x20];
    unsigned char owns;  /* +0x60 */
    unsigned char pad2[3];
    int capacity;        /* +0x64 */
} FakeStream;
_Static_assert(offsetof(FakeStream, data) == 0x30 && offsetof(FakeStream, size) == 0x38 &&
               offsetof(FakeStream, owns) == 0x60 && offsetof(FakeStream, capacity) == 0x64 &&
               sizeof(FakeStream) == 0x68, "game layout");

static unsigned destroyed;
static int read_fails, write_drops;
static int fake_add_ref(void *o) { return (int)InterlockedIncrement(&((FakeStream *)o)->refs); }
static int fake_release(void *o) {
    FakeStream *s = o;
    LONG left = InterlockedDecrement(&s->refs);
    if (!left) { ++destroyed; free(s->data); s->data = 0; }
    return (int)left;
}
static unsigned char fake_seek(void *o, int offset, int origin) {
    FakeStream *s = o;
    int base = origin == 0 ? 0 : origin == 1 ? s->pos : s->size;
    if (base + offset > s->size) return 0;
    s->pos = base + offset;
    return 1;
}
static int fake_read(void *o, void *buffer, int size) {
    FakeStream *s = o;
    if (read_fails) return 0;
    int n = s->size - s->pos < size ? s->size - s->pos : size;
    if (n > 65536) n = 65536; /* partial reads, as a stream may answer */
    memcpy(buffer, s->data + s->pos, (size_t)n);
    s->pos += n;
    return n;
}
static int fake_write(void *o, const void *buffer, int size) {
    FakeStream *s = o;
    if (write_drops) size /= 2;
    if (s->pos + size > s->capacity) {
        s->data = realloc(s->data, (size_t)(s->pos + size));
        s->capacity = s->pos + size;
    }
    memcpy(s->data + s->pos, buffer, (size_t)size);
    s->pos += size;
    if (s->pos > s->size) s->size = s->pos;
    return size;
}
static int fake_size(void *o) { return ((FakeStream *)o)->size; }
static void *fake_vtable[32];

static FakeStream *fake_stream(unsigned size, unsigned char fill) {
    FakeStream *s = calloc(1, sizeof(FakeStream));
    s->vtable = fake_vtable;
    s->refs = 1;
    s->data = malloc(size ? size : 1);
    memset(s->data, fill, size);
    s->size = s->capacity = (int)size;
    return s;
}

/* the game allocator and the stream base constructor */
static int alloc_fails;
static void *fake_alloc(size_t size) { return alloc_fails ? 0 : calloc(1, size); }
static void *fake_ctor(void *o) { FakeStream *s = o; s->refs = 0; s->vtable = (void **)0x1; return o; }

/* --------------------------------------------------------------------- the overlay exports */

static int overlay_present = 1, overlay_version = 1, fit_result, fit_calls;
static size_t fit_bytes = 120000;
static unsigned fit_width = 816, fit_height = 459, fit_colour = 6;
static FiPngFitV1 seen_fit;
static size_t seen_in_size, seen_out_cap;
static unsigned char seen_first;
static int test_fit(const void *in, size_t in_size, const FiPngFitV1 *fit, void *out, size_t out_cap, size_t *out_size,
                    unsigned *out_width, unsigned *out_height) {
    ++fit_calls;
    seen_in_size = in_size;
    seen_out_cap = out_cap;
    seen_fit = *fit;
    seen_first = *(const unsigned char *)in;
    if (fit_result) return fit_result;
    unsigned char *png = out;
    static const unsigned char head[16] = {0x89, 'P', 'N', 'G', 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 13, 'I', 'H', 'D', 'R'};
    memset(png, 0x5a, fit_bytes < out_cap ? fit_bytes : out_cap); /* an overlay may claim more than it wrote */
    memcpy(png, head, 16);
    png[16] = (unsigned char)(fit_width >> 24); png[17] = (unsigned char)(fit_width >> 16);
    png[18] = (unsigned char)(fit_width >> 8); png[19] = (unsigned char)fit_width;
    png[20] = (unsigned char)(fit_height >> 24); png[21] = (unsigned char)(fit_height >> 16);
    png[22] = (unsigned char)(fit_height >> 8); png[23] = (unsigned char)fit_height;
    png[24] = 8; png[25] = (unsigned char)fit_colour; png[26] = png[27] = png[28] = 0;
    *out_size = fit_bytes;
    *out_width = fit_width;
    *out_height = fit_height;
    return 0;
}
static unsigned test_fit_version(void) { return (unsigned)overlay_version; }
void *fi_launch_overlay_export(const char *name) {
    if (!overlay_present) return 0;
    if (!strcmp(name, "fi_overlay_fit_png")) return (void *)(uintptr_t)test_fit;
    if (!strcmp(name, "fi_overlay_png_fit_version")) return (void *)(uintptr_t)test_fit_version;
    return 0;
}

/* --------------------------------------------------------------------- the original completion */

static unsigned originals;
static FakeStream *original_stream;
static unsigned char original_bytes[4];
static int original_size;
static void test_original(void **self, void **stream) {
    ++originals;
    original_stream = stream ? *stream : 0;
    (void)self;
    if (original_stream) {
        original_size = original_stream->size;
        memcpy(original_bytes, original_stream->data, 4);
        fake_release(original_stream); /* the by-value reference, as the game does */
    }
}

/* ---------------------------------------------------------------------------- the image */

static void put(void *at, const void *pointer) { memcpy(at, &pointer, sizeof(pointer)); }

static unsigned char *synthetic_game(void) {
    unsigned char *image = VirtualAlloc(0, FI_FH2_IMAGE_SIZE, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE);
    if (!image) return 0;
    IMAGE_DOS_HEADER *dos = (IMAGE_DOS_HEADER *)image;
    dos->e_magic = IMAGE_DOS_SIGNATURE;
    dos->e_lfanew = 0x80;
    IMAGE_NT_HEADERS64 *nt = (IMAGE_NT_HEADERS64 *)(image + 0x80);
    nt->Signature = IMAGE_NT_SIGNATURE;
    nt->FileHeader.Machine = IMAGE_FILE_MACHINE_AMD64;
    nt->FileHeader.TimeDateStamp = FI_FH2_TIMESTAMP;
    nt->OptionalHeader.Magic = IMAGE_NT_OPTIONAL_HDR64_MAGIC;
    nt->OptionalHeader.SizeOfImage = FI_FH2_IMAGE_SIZE;
    memcpy(image + LS_COMPLETE_RVA, ls_complete_bytes, sizeof(ls_complete_bytes));
    memcpy(image + LS_CREATE_RVA, ls_create_bytes, sizeof(ls_create_bytes));
    memcpy(image + LS_CREATE_CALL_RVA, ls_create_call_bytes, sizeof(ls_create_call_bytes));
    memcpy(image + GS_BUILD_RVA, gs_build_bytes, sizeof(gs_build_bytes));
    for (unsigned i = 0; i < ARRAY_COUNT(gs_slots); ++i)
        put(image + GS_VTABLE_RVA + gs_slots[i].slot, image + gs_slots[i].rva);
    return image;
}

static void reset_install(void) {
    ls_image = 0; ls_complete_original = 0; ls_create_original = 0; ls_create_return = 0;
    gs_image = 0; gs_alloc = 0; gs_ctor = 0; gs_vtable = 0;
}

/* A fresh popup (state 5, "preview ready" 0) with an earlier preview reference in +0xe0658. */
static unsigned char *popup;
static FakeStream *earlier, *admin; /* +0xe0658 and +0xe0650 (adminLiveryTexture, §4e) */
static void popup_reset(void) {
    memset(popup + LS_POPUP_STATE, 0, 4);
    memset(popup + LS_POPUP_READY, 0, 4);
    popup[LS_POPUP_STATE] = 5;
    earlier = fake_stream(10, 1);
    put(popup + LS_POPUP_PREVIEW, earlier);
    admin = fake_stream(273000, 2);
    put(popup + LS_POPUP_ADMIN, admin);
}
static unsigned popup_u32(unsigned at) { unsigned v; memcpy(&v, popup + at, 4); return v; }
static void *popup_preview(void) { void *p; memcpy(&p, popup + LS_POPUP_PREVIEW, sizeof(p)); return p; }
static void *popup_admin(void) { void *p; memcpy(&p, popup + LS_POPUP_ADMIN, sizeof(p)); return p; }
/* the admin texture released exactly once (refs 1 -> 0; a second release would go below 0) and nulled */
static int admin_dropped(void) { return admin->refs == 0 && popup_admin() == 0; }

static const unsigned char png_head[8] = {0x89, 'P', 'N', 'G', 0x0d, 0x0a, 0x1a, 0x0a};
static int preview_not_png, preview_bad_ihdr;
/* The preview's IHDR (T-S2 §8.11: the game's own are 816x459 and 192x108, 8-bit RGBA, not interlaced) */
static unsigned src_width = 816, src_height = 459, src_depth = 8, src_colour = 6, src_interlace = 0;

/* One completion with a preview stream of `size` bytes (a PNG signature and an IHDR of src_* first,
   unless preview_not_png: then the stock picture's "burG"). */
static FakeStream *complete(unsigned size) {
    FakeStream *s = fake_stream(size, 0x33);
    if (size >= 8) memcpy(s->data, preview_not_png ? (const unsigned char *)"burG\0\0\0\0" : png_head, 8);
    if (size >= 33 && !preview_not_png) {
        static const unsigned char ihdr[8] = {0, 0, 0, 13, 'I', 'H', 'D', 'R'};
        unsigned char *p = s->data + 8;
        memcpy(p, ihdr, 8);
        if (preview_bad_ihdr) p[7] = 'X';
        p[8] = (unsigned char)(src_width >> 24); p[9] = (unsigned char)(src_width >> 16);
        p[10] = (unsigned char)(src_width >> 8); p[11] = (unsigned char)src_width;
        p[12] = (unsigned char)(src_height >> 24); p[13] = (unsigned char)(src_height >> 16);
        p[14] = (unsigned char)(src_height >> 8); p[15] = (unsigned char)src_height;
        p[16] = (unsigned char)src_depth; p[17] = (unsigned char)src_colour; p[18] = p[19] = 0;
        p[20] = (unsigned char)src_interlace;
    }
    void *self = popup;
    void *reference = s;
    originals = 0; original_stream = 0; fit_calls = 0; logged = 0; last_line[0] = 0;
    ls_complete(&self, &reference);
    return s;
}

int main(void) {
    fake_vtable[GS_ADD_REF / 8] = (void *)(uintptr_t)fake_add_ref;
    fake_vtable[GS_RELEASE / 8] = (void *)(uintptr_t)fake_release;
    fake_vtable[GS_SEEK / 8] = (void *)(uintptr_t)fake_seek;
    fake_vtable[GS_READ / 8] = (void *)(uintptr_t)fake_read;
    fake_vtable[GS_WRITE / 8] = (void *)(uintptr_t)fake_write;
    fake_vtable[GS_SIZE / 8] = (void *)(uintptr_t)fake_size;

    /* the threshold (owner, OD-253 2026-11-21): the game's own 409,600 field ceiling; the 164-217 KB previews pass */
    CHECK(fi_livery_share_original_fits(0) && fi_livery_share_original_fits(195340) && fi_livery_share_original_fits(217051) &&
          fi_livery_share_original_fits(409600));
    CHECK(!fi_livery_share_original_fits(409601) && !fi_livery_share_original_fits(524371) &&
          !fi_livery_share_original_fits(0xffffffffu));
    /* the livery values (owner 409,600 behind LS_PREVIEW_MAX_BYTES, OD-253 2026-11-21; never over the game's 409,600 field
       ceiling, alpha kept, ONE step at 1000 permille: the sides never change) */
    CHECK(LS_PREVIEW_MAX_BYTES == 409600 && LS_GAME_FIELD_MAX == 409600);
    CHECK(ls_fit.version == 1 && ls_fit.size == 92 && ls_fit.max_bytes == LS_PREVIEW_MAX_BYTES &&
          ls_fit.hard_cap_bytes == 409600 && ls_fit.keep_alpha == 1 && ls_fit.min_width == 1 && ls_fit.step_count == 1 &&
          ls_fit.steps_permille[0] == 1000);
    for (unsigned i = 1; i < FI_PNG_FIT_V1_STEPS; ++i) CHECK(ls_fit.steps_permille[i] == 0);
    /* the IHDR reader: the game's form, and every other form or a broken first chunk */
    {
        unsigned char h[LS_PNG_HEAD] = {0x89, 'P', 'N', 'G', 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 13, 'I', 'H', 'D', 'R',
                                        0, 0, 0x03, 0x30, 0, 0, 0x01, 0xcb, 8, 6, 0, 0, 0};
        unsigned w = 0, hh = 0;
        int form = 0;
        CHECK(ls_png_form(h, &w, &hh, &form) && w == 816 && hh == 459 && form);
        h[19] = 0xc0; h[23] = 0x6c; h[18] = 0; h[22] = 0; /* 192x108 */
        CHECK(ls_png_form(h, &w, &hh, &form) && w == 192 && hh == 108 && form);
        unsigned at[] = {24, 25, 25, 26, 27, 28};
        unsigned char value[] = {16, 2, 3, 1, 1, 1};
        for (unsigned i = 0; i < ARRAY_COUNT(at); ++i) {
            unsigned char keep = h[at[i]];
            h[at[i]] = value[i];
            CHECK(ls_png_form(h, &w, &hh, &form) && !form);
            h[at[i]] = keep;
        }
        h[15] = 'X';
        CHECK(!ls_png_form(h, &w, &hh, &form));
        h[15] = 'R'; h[11] = 14;
        CHECK(!ls_png_form(h, &w, &hh, &form));
        h[11] = 13; h[19] = 0;
        CHECK(!ls_png_form(h, &w, &hh, &form)); /* width 0 */
    }

    /* the pinned bytes: whole instructions, at least the 14 of the jump */
    CHECK(sizeof(ls_complete_bytes) == 22 && sizeof(ls_create_bytes) == 17 && sizeof(gs_build_bytes) == 48);

    unsigned char *image = synthetic_game();
    CHECK(image != 0);
    if (!image) return 1;
    IMAGE_NT_HEADERS64 *nt = (IMAGE_NT_HEADERS64 *)(image + 0x80);

    /* every guard refuses on its own and leaves the preview completion untouched */
    unsigned flips[] = {LS_COMPLETE_RVA + 21, GS_BUILD_RVA + 33, GS_VTABLE_RVA + GS_SIZE, GS_VTABLE_RVA + GS_ADD_REF};
    for (unsigned i = 0; i < ARRAY_COUNT(flips); ++i) {
        reset_install();
        image[flips[i]] ^= 0x10;
        int done = fi_livery_share_install(image);
        CHECK(done == 2);
        CHECK(!memcmp(image + LS_COMPLETE_RVA, ls_complete_bytes, 21));
        image[flips[i]] ^= 0x10;
        memcpy(image + LS_CREATE_RVA, ls_create_bytes, sizeof(ls_create_bytes));
    }
    reset_install();
    image[LS_CREATE_RVA + 16] ^= 1;
    CHECK(fi_livery_share_install(image) == 1);
    image[LS_CREATE_RVA + 16] ^= 1;
    memcpy(image + LS_COMPLETE_RVA, ls_complete_bytes, sizeof(ls_complete_bytes));
    reset_install();
    image[LS_CREATE_CALL_RVA] ^= 1;
    CHECK(fi_livery_share_install(image) == 1 && !memcmp(image + LS_CREATE_RVA, ls_create_bytes, 17));
    image[LS_CREATE_CALL_RVA] ^= 1;
    memcpy(image + LS_COMPLETE_RVA, ls_complete_bytes, sizeof(ls_complete_bytes));
    reset_install();
    nt->FileHeader.TimeDateStamp ^= 1;
    CHECK(fi_livery_share_install(image) == 0 && !memcmp(image + LS_COMPLETE_RVA, ls_complete_bytes, 22) &&
          !memcmp(image + LS_CREATE_RVA, ls_create_bytes, 17));
    nt->FileHeader.TimeDateStamp ^= 1;
    nt->OptionalHeader.SizeOfImage += 0x1000;
    CHECK(fi_livery_share_install(image) == 0);
    nt->OptionalHeader.SizeOfImage -= 0x1000;
    CHECK(fi_livery_share_install(0) == 0);

    /* the supported build: two 14-byte absolute jumps, the rest of each pinned range as it was,
       trampolines with the pinned bytes and a jump back past them */
    reset_install();
    CHECK(fi_livery_share_install(image) == 3);
    void *target = 0, *back = 0;
    memcpy(&target, image + LS_COMPLETE_RVA + 6, 8);
    CHECK(image[LS_COMPLETE_RVA] == 0xff && image[LS_COMPLETE_RVA + 1] == 0x25 && target == (void *)(uintptr_t)ls_complete);
    CHECK(!memcmp(image + LS_COMPLETE_RVA + 14, ls_complete_bytes + 14, 8));
    memcpy(&target, image + LS_CREATE_RVA + 6, 8);
    CHECK(image[LS_CREATE_RVA] == 0xff && target == (void *)(uintptr_t)ls_create);
    CHECK(!memcmp(image + LS_CREATE_RVA + 14, ls_create_bytes + 14, 3));
    unsigned char *trampoline = (unsigned char *)(uintptr_t)ls_complete_original;
    memcpy(&back, trampoline + 22 + 6, 8);
    CHECK(!memcmp(trampoline, ls_complete_bytes, 22) && trampoline[22] == 0xff && back == image + LS_COMPLETE_RVA + 22);
    trampoline = (unsigned char *)(uintptr_t)ls_create_original;
    memcpy(&back, trampoline + 17 + 6, 8);
    CHECK(!memcmp(trampoline, ls_create_bytes, 17) && back == image + LS_CREATE_RVA + 17);
    CHECK(gs_alloc == (GsAllocFn)(uintptr_t)(image + GS_ALLOC_RVA) && gs_ctor == (GsCtorFn)(uintptr_t)(image + GS_CTOR_RVA) &&
          gs_vtable == image + GS_VTABLE_RVA && ls_create_return == image + LS_CREATE_CALL_RVA + 5);
    CHECK(fi_livery_share_install(image) == 3); /* installed once */

    /* the synthetic image has no code: the original, the allocator, the constructor and the vtable
       are the test's */
    ls_complete_original = test_original;
    gs_alloc = fake_alloc;
    gs_ctor = fake_ctor;
    gs_vtable = fake_vtable;
    popup = VirtualAlloc(0, LS_POPUP_PREVIEW + 0x100, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE);
    CHECK(popup != 0);
    if (!popup) return 1;

    /* game_stream: a built stream as the game would have it */
    {
        unsigned char bytes[100];
        for (int i = 0; i < 100; ++i) bytes[i] = (unsigned char)i;
        FakeStream *b = fi_game_stream_new(bytes, 100);
        CHECK(b && b->vtable == fake_vtable && b->refs == 1 && b->size == 100 && b->pos == 0 &&
              !memcmp(b->data, bytes, 100) && b->owns == 0);
        if (b) fake_release(b);
        write_drops = 1; destroyed = 0;
        CHECK(fi_game_stream_new(bytes, 100) == 0 && destroyed == 1); /* a short write: released */
        write_drops = 0;
        alloc_fails = 1;
        CHECK(fi_game_stream_new(bytes, 100) == 0);
        alloc_fails = 0;
        FakeStream *r = fake_stream(200000, 7);
        unsigned char *buffer = malloc(200000);
        r->pos = 1234;
        CHECK(fi_game_stream_read_all(r, buffer, 200000) && buffer[199999] == 7 && fi_game_stream_size(r) == 200000);
        read_fails = 1;
        CHECK(!fi_game_stream_read_all(r, buffer, 200000));
        read_fails = 0;
        free(buffer);
    }

    /* 1. at most 409,600 bytes: untouched (only its signature read, the position back at 0), no overlay
       call; the admin texture released once and nulled */
    popup_reset();
    FakeStream *s = complete(409600);
    CHECK(fit_calls == 0 && originals == 1 && original_stream == s && s->refs == 0 && s->pos == 0);
    CHECK(strstr(last_line, "preview 409600 bytes: passed; admin texture dropped (273000 bytes).") && ls_last_preview == 409600);
    CHECK(admin_dropped() && popup_u32(LS_POPUP_STATE) == 5 && popup_preview() == earlier);
    overlay_present = 0;
    s = complete(195);
    CHECK(fit_calls == 0 && originals == 1 && original_stream == s && strstr(last_line, "195 bytes: passed.")); /* no admin texture left */
    overlay_present = 1;

    /* 1b. OD-253: at most 409,600 bytes but not the game's form (16-bit, RGB, palette, interlaced): re-encoded at
       the same sides, never passed as it is */
    {
        unsigned *knob[] = {&src_depth, &src_colour, &src_colour, &src_interlace};
        unsigned value[] = {16, 2, 3, 1}, keep[] = {8, 6, 6, 0};
        for (unsigned i = 0; i < ARRAY_COUNT(knob); ++i) {
            *knob[i] = value[i];
            popup_reset();
            s = complete(150000);
            CHECK(fit_calls == 1 && seen_in_size == 150000 && seen_fit.steps_permille[0] == 1000 && seen_fit.step_count == 1);
            CHECK(originals == 1 && original_stream != s && original_size == 120000 && s->refs == 0);
            CHECK(strstr(last_line, "preview 150000 bytes: rgba 816x459 120000 bytes;") != 0);
            *knob[i] = keep[i];
        }
    }

    /* 2. larger: re-encoded at the SAME sides (816x459, and the small 192x108) in a new stream, the original
       stream released */
    destroyed = 0;
    s = complete(450000);
    CHECK(fit_calls == 1 && seen_in_size == 450000 && seen_out_cap == 409600 && seen_first == 0x89);
    CHECK(seen_fit.max_bytes == 409600 && seen_fit.hard_cap_bytes == 409600 && seen_fit.steps_permille[0] == 1000 &&
          seen_fit.step_count == 1);
    CHECK(originals == 1 && original_stream && original_stream != s && original_size == 120000 &&
          original_bytes[0] == 0x89 && original_bytes[1] == 'P');
    CHECK(s->refs == 0 && destroyed == 2);
    CHECK(strstr(last_line, "preview 450000 bytes: rgba 816x459 120000 bytes.") != 0 && ls_last_preview == 120000);
    fit_bytes = 409600;
    s = complete(4u << 20);
    CHECK(originals == 1 && strstr(last_line, "rgba 816x459 409600 bytes"));
    src_width = fit_width = 192; src_height = fit_height = 108; fit_bytes = 40000;
    s = complete(450000);
    CHECK(originals == 1 && strstr(last_line, "preview 450000 bytes: rgba 192x108 40000 bytes."));
    src_width = fit_width = 816; src_height = fit_height = 459; fit_bytes = 120000;
    /* the re-encode answering other sides or another form is never sent: no preview, the fitted stream released */
    {
        struct { unsigned width, height, colour; } other[] = {{612, 344, 6}, {816, 458, 6}, {816, 459, 2}};
        for (unsigned i = 0; i < ARRAY_COUNT(other); ++i) {
            fit_width = other[i].width; fit_height = other[i].height; fit_colour = other[i].colour;
            popup_reset();
            destroyed = 0;
            s = complete(450000);
            CHECK(fit_calls == 1 && originals == 0 && s->refs == 0 && destroyed == 4); /* source, fitted, earlier, admin */
            CHECK(popup_u32(LS_POPUP_STATE) == 6 && popup_preview() == 0 && ls_last_preview == 0);
            CHECK(strstr(last_line, "450000 bytes: sent without preview (re-encode changed the sides or the form)"));
        }
        fit_width = 816; fit_height = 459; fit_colour = 6;
    }
    /* REVIEW-WAVE23 L4: only the game's preview sides (816x459, 192x108); any other is never decoded or sent,
       small or large, in the game's form or not */
    {
        struct { unsigned width, height, size; } odd[] = {{612, 344, 1000}, {816, 460, 217051}, {16384, 16384, 300000},
                                                          {108, 192, 1000}};
        for (unsigned i = 0; i < ARRAY_COUNT(odd); ++i) {
            src_width = odd[i].width; src_height = odd[i].height;
            popup_reset();
            s = complete(odd[i].size);
            CHECK(fit_calls == 0 && originals == 0 && popup_u32(LS_POPUP_STATE) == 6 && popup_preview() == 0);
            CHECK(strstr(last_line, "sent without preview (not the game's preview sides)") != 0);
        }
        src_width = 816; src_height = 459;
    }
    /* a PNG whose first chunk is no IHDR: no preview, no overlay call */
    preview_bad_ihdr = 1;
    popup_reset();
    s = complete(1000);
    CHECK(fit_calls == 0 && originals == 0 && popup_u32(LS_POPUP_STATE) == 6 && strstr(last_line, "sent without preview (no IHDR)"));
    preview_bad_ihdr = 0;

    /* 3. §4a, no-preview: a large original and no fit. Not the original; the reference released;
       the earlier preview released and null; state 6, "preview ready" 1 */
    struct { int overlay, version, result, read_fail; size_t bytes; unsigned colour, width; const char *why; } cases[] = {
        {0, 1, 0, 0, 120000, 6, 612, "no overlay fit"},
        {1, 0, 0, 0, 120000, 6, 612, "older overlay fit"},
        {1, 1, -6, 0, 120000, 6, 612, "fit: too big at every step"},
        {1, 1, -4, 0, 120000, 6, 612, "fit: decode failed or over 4096x4096"},
        {1, 1, -5, 0, 120000, 6, 612, "fit: scale or encode failed"},
        {1, 1, 0, 0, 409601, 6, 612, "fit over budget"},
        {1, 1, 0, 0, 0, 6, 612, "fit: empty answer"},
        {1, 1, 0, 1, 120000, 6, 612, "stream read failed"},
        {1, 1, 0, 0, 120000, 3, 612, "not the expected PNG"},
        {1, 1, 0, 0, 120000, 6, 0, "not the expected PNG"},
    };
    for (unsigned i = 0; i < ARRAY_COUNT(cases); ++i) {
        overlay_present = cases[i].overlay; overlay_version = cases[i].version; fit_result = cases[i].result;
        read_fails = cases[i].read_fail; fit_bytes = cases[i].bytes; fit_colour = cases[i].colour;
        fit_width = cases[i].width;
        popup_reset();
        FakeStream *old = earlier;
        destroyed = 0;
        s = complete(450000);
        CHECK(originals == 0 && s->refs == 0 && old->refs == 0 && admin_dropped() && destroyed == 3);
        CHECK(strstr(last_line, "; admin texture dropped (273000 bytes).") != 0);
        CHECK(popup_u32(LS_POPUP_STATE) == 6 && popup_u32(LS_POPUP_READY) == 1 && popup_preview() == 0);
        CHECK(strstr(last_line, "450000 bytes: sent without preview (") && strstr(last_line, cases[i].why));
        CHECK(ls_last_preview == 0);
        if (failures) printf("  case %u: %s", i, last_line);
    }
    overlay_present = 1; overlay_version = 1; fit_result = 0; read_fails = 0; fit_bytes = 120000; fit_colour = 6;
    fit_width = 816; fit_height = 459;
    /* a stream build failure, too large to read (no overlay call), no earlier preview */
    alloc_fails = 1; popup_reset();
    s = complete(450000);
    CHECK(originals == 0 && popup_u32(LS_POPUP_STATE) == 6 && strstr(last_line, "stream build failed"));
    alloc_fails = 0;
    popup_reset();
    s = complete((4u << 20) + 1);
    CHECK(fit_calls == 0 && originals == 0 && popup_u32(LS_POPUP_STATE) == 6 && strstr(last_line, "too large to read"));
    popup_reset(); fake_release(earlier); put(popup + LS_POPUP_PREVIEW, 0);
    overlay_present = 0;
    s = complete(450000);
    CHECK(originals == 0 && popup_u32(LS_POPUP_STATE) == 6 && popup_preview() == 0 && s->refs == 0);
    overlay_present = 1;

    /* 4. no stream (the read failed): the game's own error path; the admin texture still dropped */
    {
        popup_reset();
        void *self = popup, *reference = 0;
        originals = 0; logged = 0;
        ls_complete(&self, &reference);
        CHECK(originals == 1 && original_stream == 0 && logged == 1 && admin_dropped());
        CHECK(strstr(last_line, "no preview stream (the game's own error); admin texture dropped (273000 bytes)."));
    }

    /* 5. not a PNG (the stock swatchbin picture "burG", 524,371 bytes, or a small one): no preview,
       no overlay call, whatever its size */
    preview_not_png = 1;
    unsigned sizes[] = {524371, 1000};
    for (unsigned i = 0; i < 2; ++i) {
        popup_reset();
        FakeStream *old = earlier;
        s = complete(sizes[i]);
        CHECK(fit_calls == 0 && originals == 0 && s->refs == 0 && old->refs == 0 && admin_dropped());
        CHECK(popup_u32(LS_POPUP_STATE) == 6 && popup_u32(LS_POPUP_READY) == 1 && popup_preview() == 0);
        CHECK(strstr(last_line, " bytes: not a PNG: sent without preview; admin texture dropped (273000 bytes)."));
    }
    preview_not_png = 0;
    /* shorter than a signature: no preview */
    popup_reset();
    s = complete(5);
    CHECK(originals == 0 && popup_u32(LS_POPUP_STATE) == 6 && strstr(last_line, "sent without preview (stream read failed)"));

    /* 6. the admin texture: absent (nothing released, no note), not the memory stream (kept), its
       size unknown (dropped, "unknown size") */
    popup_reset();
    fake_release(admin); put(popup + LS_POPUP_ADMIN, 0);
    s = complete(1000);
    CHECK(originals == 1 && popup_admin() == 0 && strstr(last_line, "1000 bytes: passed.") && !strstr(last_line, "admin"));
    {
        static void *other_vtable[32];
        FakeStream other = {0};
        other.vtable = other_vtable; other.refs = 1;
        popup_reset();
        fake_release(admin);
        put(popup + LS_POPUP_ADMIN, &other);
        s = complete(1000);
        CHECK(other.refs == 1 && popup_admin() == &other && strstr(last_line, "passed; admin texture kept (not a memory stream)."));
        put(popup + LS_POPUP_ADMIN, 0);
    }
    popup_reset();
    admin->size = -1; /* the size slot answers nothing usable */
    s = complete(1000);
    CHECK(admin_dropped() && strstr(last_line, "passed; admin texture dropped (unknown size)."));

    /* 7. the Create stub's result: logged only when negative and called by the share step */
    ls_last_preview = 120000; logged = 0;
    ls_create_result(0, ls_create_return);
    ls_create_result((uintptr_t)(unsigned)0x8050000c, (void *)0x1234);
    CHECK(logged == 0);
    ls_create_result((uintptr_t)(unsigned)0x8050000c, ls_create_return);
    CHECK(logged == 1 && strstr(last_line, "refused before sending: 0x8050000C (preview last sent 120000 bytes)"));
    ls_create_result(0xffffffff0000000cull, ls_create_return); /* eax positive: not a refusal */
    CHECK(logged == 1);

    printf(failures ? "livery_share_test: %u FAILED\n" : "livery_share_test: all ok\n", failures);
    return failures ? 1 : 0;
}
