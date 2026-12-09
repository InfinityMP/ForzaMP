/* ForzaMP hook, GPL-3.0-or-later (see LICENSE).

   Host test for src/games/fh2/carlights.c (CR-L53: the player's daylight headlights on presets of
   its own car), built for Windows by tests/carlights_test.py. A synthetic image holds, at the
   RVAs carlights.c calls, jumps to this test's stand-ins for the game's preset allocators
   (0x10be480 beams, 0x10be5f0 glows) and attaches (0x10f1eb0, 0x10f1e20), written from the static
   RE (the attach moves the users count and sets the beams' +0x100); a scene's beam and glow
   systems, its light manager and a car's renderer, asset and headlight instances are plain memory
   laid out as the game's. Checked: only amount types 13 and 17 get copies; two lights of one
   preset share one copy; the copy carries the definition and the texture handle (one reference
   more) with a zero threshold, and the shared preset is never written; lights off, another car,
   or no update for 1 s put the originals back and the copies are reused; a used-up pool or a
   record the game rebuilt is left alone. */
#include <windows.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static unsigned long long test_now = 100000;
#define CL_NOW() test_now
#include "../src/games/fh2/carlights.c"

void log_append(const char *message) {
    fputs(message, stdout);
}
void memory_copy(void *destination, const void *source, size_t size) {
    memmove(destination, source, size);
}
int memory_read(const void *address, void *output, size_t size) {
    SIZE_T got = 0;
    return ReadProcessMemory(GetCurrentProcess(), address, output, size, &got) && got == size;
}
int memory_read_pointer(const void *address, void **value) {
    return memory_read(address, value, sizeof(*value)) && *value;
}
int memory_is_writable(const void *address, size_t size) {
    (void)address;
    (void)size;
    return 1;
}

static int failures;
#define CHECK(c)                                                                                   \
    do {                                                                                           \
        int ok_ = (c);                                                                             \
        printf("  %-74s %s\n", #c, ok_ ? "ok" : "FAIL");                                           \
        failures += !ok_;                                                                          \
    } while (0)

#define PRESETS 64
#define RECORDS 32
static unsigned char *image;
static unsigned char beams[0x400], glows[0x800], manager[0x40], context[0x400];
static unsigned char *beam_presets, *glow_presets, *beam_records, *glow_records, *mappings;
static unsigned next_beam = 20, next_glow = 20, allocs, pool_empty;

static void vector(unsigned char *at, void *begin, size_t bytes) {
    uintptr_t range[2] = {(uintptr_t)begin, (uintptr_t)begin + bytes};
    memcpy(at, range, sizeof(range));
}
static unsigned u32(const unsigned char *at) {
    unsigned v;
    memcpy(&v, at, 4);
    return v;
}
static void set32(unsigned char *at, unsigned v) {
    memcpy(at, &v, 4);
}
static float f32(const unsigned char *at) {
    float v;
    memcpy(&v, at, 4);
    return v;
}
static void setf(unsigned char *at, float v) {
    memcpy(at, &v, 4);
}

/* the game's functions as the static RE has them */
static unsigned alloc_beam(void *pool) {
    ++allocs;
    return pool == beams + 0x38 && !pool_empty && next_beam < PRESETS ? next_beam++ : 0xffffffffu;
}
static unsigned alloc_glow(void *pool) {
    ++allocs;
    return pool == glows + 0x6b0 && !pool_empty && next_glow < PRESETS ? next_glow++ : 0xffffffffu;
}
static void attach_beam(void *system, unsigned record, unsigned preset) {
    unsigned char *r = beam_records + record * 0x40, *old = beam_presets + u32(r + 0x30) * 0xc0;
    if (system != beams) {
        return;
    }
    set32(old + 0x30, u32(old + 0x30) - 1);
    set32(beam_presets + preset * 0xc0 + 0x30, u32(beam_presets + preset * 0xc0 + 0x30) + 1);
    set32(r + 0x30, preset);
    beams[0x100] = 1;
}
static void attach_glow(void *system, unsigned record, unsigned preset) {
    unsigned char *r = glow_records + record * 0x40, *old = glow_presets + (u32(r + 0xc) & 0x7fff) * 0x120;
    if (system != glows) {
        return;
    }
    set32(old + 0xec, u32(old + 0xec) - 1);
    set32(glow_presets + preset * 0x120 + 0xec, u32(glow_presets + preset * 0x120 + 0xec) + 1);
    set32(r + 0xc, (u32(r + 0xc) & 0xffff8000u) | (preset & 0x7fff));
}

static void jump(unsigned rva, const void *target) {
    unsigned long long v = (unsigned long long)(uintptr_t)target;
    image[rva] = 0x48, image[rva + 1] = 0xb8; /* mov rax, target ; jmp rax */
    memcpy(image + rva + 2, &v, 8);
    image[rva + 10] = 0xff, image[rva + 11] = 0xe0;
}

typedef struct {
    unsigned char *car, *renderer, *asset;
} Car;

/* A car whose instances are `types` (amount types), light i on mapping i+base, beam record
   i+base with beam preset `presets[i]`, glow record i+base with glow preset `presets[i]`. */
static Car make_car(const unsigned short *types, const unsigned *presets, int n, unsigned base) {
    Car c;
    c.car = calloc(1, 0x6000);
    c.renderer = calloc(1, 0x2000);
    c.asset = calloc(1, 0x5000);
    unsigned char *proxy = calloc(1, 0x40);
    void *vtable = image + CL_RENDERER_VTABLE_A_RVA, *ctx = context, *asset = c.asset;
    memcpy(c.car + 0x4d38, &proxy, 8);
    memcpy(proxy + 8, &c.renderer, 8);
    memcpy(c.renderer, &vtable, 8);
    memcpy(c.renderer + 0x10, &ctx, 8);
    memcpy(c.renderer + 0x1278, &asset, 8);
    unsigned char **list = calloc((size_t)n, sizeof(*list));
    for (int i = 0; i < n; ++i) {
        unsigned char *instance = calloc(1, 0x60);
        memcpy(instance + 4, &types[i], 2);
        set32(instance + 0x50, base + (unsigned)i);
        list[i] = instance;
        set32(mappings + (base + i) * 24, base + (unsigned)i);
        set32(mappings + (base + i) * 24 + 4, base + (unsigned)i);
        set32(beam_records + (base + i) * 0x40 + 0x30, presets[i]);
        set32(glow_records + (base + i) * 0x40 + 0xc, 0x00010000u | presets[i]);
        set32(beam_presets + presets[i] * 0xc0 + 0x30, u32(beam_presets + presets[i] * 0xc0 + 0x30) + 1);
        set32(glow_presets + presets[i] * 0x120 + 0xec, u32(glow_presets + presets[i] * 0x120 + 0xec) + 1);
    }
    vector(c.asset + 0x4be0, list, (size_t)n * 8);
    return c;
}

static unsigned beam_of(unsigned record) {
    return u32(beam_records + record * 0x40 + 0x30);
}
static unsigned glow_of(unsigned record) {
    return u32(glow_records + record * 0x40 + 0xc) & 0x7fff;
}
static void upload(void) {
    fi_carlights_upload(beams, 0);
    fi_carlights_upload(glows, 1);
}

int main(void) {
    image = VirtualAlloc(0, 0x2f00000, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE);
    if (!image) {
        return 2;
    }
    jump(CL_ALLOC_BEAM_PRESET_RVA, (const void *)(uintptr_t)alloc_beam);
    jump(CL_ALLOC_GLOW_PRESET_RVA, (const void *)(uintptr_t)alloc_glow);
    jump(CL_ATTACH_BEAM_RVA, (const void *)(uintptr_t)attach_beam);
    jump(CL_ATTACH_GLOW_RVA, (const void *)(uintptr_t)attach_glow);
    beam_presets = calloc(PRESETS, 0xc0);
    glow_presets = calloc(PRESETS, 0x120);
    beam_records = calloc(RECORDS, 0x40);
    glow_records = calloc(RECORDS, 0x40);
    mappings = calloc(RECORDS, 24);
    vector(beams + 0, beam_records, RECORDS * 0x40);
    vector(beams + 0x38, beam_presets, PRESETS * 0xc0);
    vector(glows + 0x678, glow_records, RECORDS * 0x40);
    vector(glows + 0x6b0, glow_presets, PRESETS * 0x120);
    vector(manager + 0x28, mappings, RECORDS * 24);
    void *b = beams, *g = glows, *m = manager;
    memcpy(manager + 8, &b, 8);
    memcpy(manager + 0x18, &g, 8);
    memcpy(context + 0x380, &m, 8);
    /* the shared presets 3 and 4: a definition, a threshold, a texture handle */
    unsigned char *control = calloc(1, 0x20);
    set32(control + 8, 5);
    for (unsigned p = 3; p <= 4; ++p) {
        unsigned char *beam = beam_presets + p * 0xc0, *glow = glow_presets + p * 0x120;
        for (int i = 0x40; i < 0x78; ++i) beam[i] = (unsigned char)(i + p);
        memset(beam + 0x78, 0xee, 0x20); /* its name: never copied */
        for (int i = 0x98; i < 0xb0; ++i) beam[i] = (unsigned char)(i + p);
        setf(beam + 0x9c, 0.4f), setf(beam + 0xa0, 0.6f);
        void *texture = (void *)(uintptr_t)0x1234;
        memcpy(beam + 0xb0, &texture, 8);
        memcpy(beam + 0xb8, &control, 8);
        for (int i = 0; i < 0xec; ++i) glow[i] = (unsigned char)(i ^ p);
        setf(glow + 0x44, 0.5f), setf(glow + 0x48, 0.7f);
    }
    fi_carlights_bind(image);

    static const unsigned short types[4] = {13, 13, 17, 5};
    static const unsigned presets[4] = {3, 3, 4, 3};
    Car car = make_car(types, presets, 4, 0), next = make_car(types, presets, 4, 8);

    printf("headlights off: nothing changes\n");
    fi_carlights_local(car.car, 0);
    upload();
    CHECK(beam_of(0) == 3 && beam_of(2) == 4 && glow_of(0) == 3 && allocs == 0);

    printf("forced on: its headlight lights (13, 17) on copies of their own, the shared presets untouched\n");
    beams[0x100] = 0;
    fi_carlights_local(car.car, 1);
    upload();
    unsigned ours3 = beam_of(0), ours4 = beam_of(2), glow3 = glow_of(0);
    CHECK(ours3 >= 20 && ours4 >= 20 && ours3 != ours4 && beam_of(1) == ours3); /* one copy for preset 3 */
    CHECK(beam_of(3) == 3 && glow_of(3) == 3); /* amount type 5: the game's */
    CHECK(glow3 >= 20 && glow_of(1) == glow3 && glow_of(2) != glow3 && glow_of(2) >= 20);
    CHECK(beams[0x100] == 1 && allocs == 4);
    unsigned char *copy = beam_presets + ours3 * 0xc0, *shared = beam_presets + 3 * 0xc0;
    CHECK(!memcmp(copy + 0x40, shared + 0x40, 0x38) && !memcmp(copy + 0x98, shared + 0x98, 4) &&
          !memcmp(copy + 0xa4, shared + 0xa4, 0x0c) && !memcmp(copy + 0xb0, shared + 0xb0, 16));
    CHECK(f32(copy + 0x9c) == 0 && f32(copy + 0xa0) == 0 && copy[0x78] == 0);
    CHECK(f32(shared + 0x9c) == 0.4f && f32(shared + 0xa0) == 0.6f && f32(beam_presets + 4 * 0xc0 + 0x9c) == 0.4f);
    CHECK(u32(copy + 0x30) == 2 && u32(shared + 0x30) == 4); /* users moved: 6 at the start, 2 of them now ours */
    CHECK(u32(control + 8) == 7); /* one reference per copy */
    unsigned char *gcopy = glow_presets + glow3 * 0x120, *gshared = glow_presets + 3 * 0x120;
    CHECK(!memcmp(gcopy, gshared, 0x44) && !memcmp(gcopy + 0x4c, gshared + 0x4c, 0xec - 0x4c));
    CHECK(f32(gcopy + 0x44) == 0 && f32(gcopy + 0x48) == 0 && f32(gshared + 0x44) == 0.5f);
    upload();
    CHECK(beam_of(0) == ours3 && allocs == 4); /* the next frames: nothing more */

    printf("off again: the originals back, the copies kept for later\n");
    fi_carlights_local(car.car, 0);
    upload();
    CHECK(beam_of(0) == 3 && beam_of(1) == 3 && beam_of(2) == 4 && glow_of(0) == 3 && glow_of(2) == 4);
    CHECK(u32(shared + 0x30) == 6 && u32(copy + 0x30) == 0);
    fi_carlights_local(car.car, 1);
    upload();
    CHECK(beam_of(0) == ours3 && allocs == 4); /* reused, no new preset */

    printf("the player changes car: the old one goes back, the new one gets the copies\n");
    fi_carlights_local(next.car, 1);
    upload();
    CHECK(beam_of(0) == 3 && glow_of(0) == 3 && beam_of(8) >= 20 && beam_of(10) >= 20 && glow_of(8) >= 20 && allocs == 4);

    printf("no update of the car for a second: back to the game's\n");
    test_now += 1001;
    upload();
    CHECK(beam_of(8) == 3 && beam_of(10) == 4 && glow_of(8) == 3);

    printf("a record the game rebuilt meanwhile is left alone\n");
    fi_carlights_local(next.car, 1);
    upload();
    CHECK(beam_of(8) >= 20);
    attach_beam(beams, 8, 4); /* the game put preset 4 on it (with its own attach) */
    fi_carlights_local(next.car, 0);
    upload();
    CHECK(beam_of(8) == 4 && beam_of(9) == 3);

    printf("a used-up pool: the light stays as the game has it, never the shared preset changed\n");
    fi_carlights_local(car.car, 0);
    upload();
    pool_empty = 1;
    Car third = make_car(types, presets, 4, 16);
    fi_carlights_local(third.car, 1);
    upload();
    CHECK(beam_of(16) >= 20); /* the copies kept are used first */
    {
        /* the two copies kept are all there is: a third original of the next car finds none */
        static const unsigned short three[3] = {13, 13, 13};
        static const unsigned originals[3] = {3, 4, 5};
        setf(beam_presets + 5 * 0xc0 + 0x9c, 0.4f);
        Car lone = make_car(three, originals, 3, 24);
        fi_carlights_local(lone.car, 1);
        upload();
        CHECK(beam_of(24) >= 20 && beam_of(25) >= 20 && beam_of(26) == 5);
        CHECK(f32(beam_presets + 5 * 0xc0 + 0x9c) == 0.4f && f32(beam_presets + 3 * 0xc0 + 0x9c) == 0.4f);
        CHECK(beam_of(16) == 3); /* the car before gave its copies back */
    }
    printf("the car's renderer is followed only just after an update of it\n");
    fi_carlights_local(car.car, 1);
    test_now += 300; /* no update of the car since: it may be gone */
    unsigned char *saved_renderer = car.renderer;
    upload();
    CHECK(beam_of(0) == 3 && glow_of(0) == 3);
    (void)saved_renderer;

    printf("a scene made again at the same address: ours are forgotten, nothing written into it\n");
    pool_empty = 0;
    fi_carlights_local(car.car, 1);
    upload();
    unsigned held = beam_of(0);
    CHECK(held >= 20);
    unsigned char *new_presets = calloc(PRESETS, 0xc0), *new_records = calloc(RECORDS, 0x40);
    memcpy(new_presets, beam_presets, PRESETS * 0xc0);
    memcpy(new_records, beam_records, RECORDS * 0x40);
    unsigned char *old_presets = beam_presets, *old_records = beam_records;
    beam_presets = new_presets, beam_records = new_records;
    vector(beams + 0, beam_records, RECORDS * 0x40);
    vector(beams + 0x38, beam_presets, PRESETS * 0xc0);
    set32(beam_records + 0 * 0x40 + 0x30, 3); /* the new scene's record 0 holds its own preset */
    set32(beam_records + 1 * 0x40 + 0x30, 3);
    set32(beam_records + 2 * 0x40 + 0x30, 4);
    memset(beam_presets + held * 0xc0, 0x5c, 0xc0); /* a preset of the new scene where ours was */
    unsigned before = allocs;
    fi_carlights_local(car.car, 0);
    upload();
    CHECK(beam_presets[held * 0xc0 + 0x40] == 0x5c && beam_presets[held * 0xc0 + 0x9c] == 0x5c); /* never written */
    CHECK(beam_of(0) == 3 && beam_of(2) == 4);
    set32(beam_presets + held * 0xc0 + 0x30, 0);
    fi_carlights_local(car.car, 1);
    upload();
    CHECK(allocs > before && beam_of(0) != held); /* a new copy from the new pool, the old index not reused */
    (void)old_presets, (void)old_records;

    printf("a scene never uploaded again: what was in it is dropped unwritten after 2 s\n");
    unsigned char other_scene[0x400];
    memset(other_scene, 0, sizeof(other_scene));
    vector(other_scene + 0, beam_records, RECORDS * 0x40);
    vector(other_scene + 0x38, calloc(4, 0xc0), 4 * 0xc0);
    fi_carlights_local(car.car, 0);
    test_now += 2100;
    unsigned before_records = beam_of(0);
    fi_carlights_upload(other_scene, 0); /* only another scene uploads */
    int left = 0;
    for (int i = 0; i < CL_CARS; ++i) {
        left |= cl_cars[i].count[0] != 0;
    }
    CHECK(!left && beam_of(0) == before_records);
    printf(failures ? "carlights_test: %d failure(s)\n" : "carlights_test: ok\n", failures);
    return failures != 0;
}
