/* ForzaMP hook, GPL-3.0-or-later (see LICENSE).

   Host test for src/games/fh2/carstate_hook.c and src/games/fh2/carstate.c, built for Windows by
   tests/carstate_test.py and run there or under wine. A synthetic image stands in for the game:
   at the RVAs the hook uses it has a car update and an animation event function with the
   prologues the hook expects (and small bodies of ours that count their calls), the local-car
   getters, the headlight and signal setters (they write the car's +0x51a1 / +0x51a2 and
   +0x51bb..+0x51bd) and the rest. Cars are plain memory laid out as the hook reads them; the
   clock and "is FH2ANNA.dll loaded" are the test's (CS_NOW, CS_MODULE_LOADED).
   Checked: with ExtraOptions off nothing is sent, recorded or shown; with it on the local car's
   headlights read 0/1/2 from +0x51a1/+0x51a2, its roof follows roof:open/close/toggle (and a
   reloaded car is closed), changes go out at most every 100 ms and the state every second, and
   another player's state heard from the relay is shown on the car at its position, only on a
   network car (kind 2 or 5); the local car is looked up once per frame, not once per car.
   CR-L53 (MATCHMAKING_API §5f): 0xC0F1 stays layout 1 byte for byte; 0xC0FC (parts, signals) is
   encoded and decoded with §5f's refusals, sent only while FH2 ANNA is loaded and applied only
   while it is loaded here; 0xC0FD blobs: encode/decode edges (L 1, 40, 64, 65, padding, two blobs,
   a repeated id), the mods' registry (Register / Publish / Get, a received blob kept only for a
   registered id, forgotten after 5 s), at most two per datagram. */
#include <windows.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static unsigned long long test_now = 100000;
static int test_anna;
#define CS_NOW() test_now
#define CL_NOW() test_now
#define CS_MODULE_LOADED(name) ((void)(name), test_anna)

#define FH2_TWEAKS_TEST 1
#include "adapters/games/fh2/carstate_hook.c"
#include "../src/games/fh2/carstate.c"
#include "../src/games/fh2/carlights.c"
#include "../src/core/detour.c"

static char logged[4096];
void log_append(const char *message) {
    fputs(message, stdout);
    strncat(logged, message, sizeof(logged) - strlen(logged) - 1);
}
void log_append_value(const char *label, int value) {
    printf("%s%d\n", label, value);
}
size_t text_length(const char *text) {
    return strlen(text);
}
void memory_copy(void *destination, const void *source, size_t size) {
    memmove(destination, source, size);
}
int memory_equal(const void *left, const void *right, size_t size) {
    return !memcmp(left, right, size);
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
int float_is_finite(float value) {
    unsigned bits;
    memcpy(&bits, &value, 4);
    return (bits & 0x7f800000) != 0x7f800000;
}
static int sync_on, callbacks;
int fi_eo_sync_enabled(void) {
    return sync_on;
}
void fi_game_callback(void) {
    ++callbacks;
}
static FiConfig config = {.net_mode = FI_NET_PROXY, .freeroam = 1};
const FiConfig *fi_cfg(void) {
    return &config;
}
int azimuth_net_proxy_enabled(void) {
    return 1;
}
unsigned long long azimuth_account_xuid_value(void) {
    return 42;
}
static int sends, sent_len;
static unsigned char sent[600];
int azimuth_proxy_send_world(const void *data, int size) {
    ++sends;
    sent_len = size;
    memcpy(sent, data, size < (int)sizeof(sent) ? (size_t)size : sizeof(sent));
    return 1;
}
/* a world on this network reached directly (livery_world.c's socket): the proxy sends here */
int azimuth_world_lan_send(const void *data, int size) {
    (void)data;
    (void)size;
    return 0;
}

static int failures;
#define CHECK(c)                                                                                   \
    do {                                                                                           \
        int ok_ = (c);                                                                             \
        printf("  %-74s %s\n", #c, ok_ ? "ok" : "FAIL");                                           \
        failures += !ok_;                                                                          \
    } while (0)

#define IMAGE_SIZE 0x34ac000u
static unsigned char *image;

static void code(unsigned rva, const unsigned char *bytes, size_t n) {
    memcpy(image + rva, bytes, n);
}

static void code_mov_rax(unsigned rva, const void *value, const unsigned char *tail, size_t n) {
    unsigned long long v = (unsigned long long)(uintptr_t)value;
    image[rva] = 0x48, image[rva + 1] = 0xb8;
    memcpy(image + rva + 2, &v, 8);
    memcpy(image + rva + 10, tail, n);
}

typedef struct {
    unsigned char *car, *animator, *animation, *body;
} Car;

static Car make_car(float x, unsigned kind) {
    Car c;
    c.car = calloc(1, 0x6000);
    c.animator = calloc(1, 0x400);
    c.animation = calloc(1, 0x400);
    c.body = calloc(1, 0x400);
    void *vtable = image + CS_PLAYER_CAR_VTABLE_RVA, *target = image + CS_TARGET_VTABLE_RVA;
    memcpy(c.car, &vtable, 8);
    memcpy(c.car + 0x20, &target, 8);
    float position[4] = {x, 2.0f, 3.0f, 0.0f};
    memcpy(c.car + 0x20 + 0x100, position, sizeof(position));
    void *body_vtable = image + 0x3000;
    memcpy(c.body, &body_vtable, 8);
    memcpy(c.car + 0x20 + 0x4be8, &c.body, 8);
    void *present = c.car;
    memcpy(c.car + 0x4d38, &present, 8);
    memcpy(c.car + 0x51c0, &present, 8);
    memcpy(c.car + 0x4d40, &c.animator, 8);
    memcpy(c.car + 0x4d08, &kind, 4);
    memcpy(c.animator + 0x1c8, &c.animation, 8);
    uintptr_t map[7] = {(uintptr_t)c.animation, 1, 1, 0, 0, 1, 1};
    memcpy(c.animation + 0x268, map, sizeof(map));
    return c;
}

static unsigned counter(const unsigned char *at) {
    unsigned v;
    memcpy(&v, at, 4);
    return v;
}

static void update_frame(Car c, unsigned frame) {
    ((CarUpdateFn)(uintptr_t)(image + CS_CAR_UPDATE_RVA))(c.car, 0.016f, 0.016f, frame);
}

static void update(Car c) {
    static unsigned frame = 100;
    test_now += 120; /* past CS_CHANGE_MS: a change may go out */
    update_frame(c, ++frame); /* a frame of its own: the local car is looked up again */
}

static void event(Car c, const char *name) {
    ((AnimationEventFn)(uintptr_t)(image + CS_ANIMATION_EVENT_RVA))(c.car, name);
}

static void set_local(Car c) {
    static const unsigned char store_and_return[] = {0x48, 0x89, 0x02, 0xc3}; /* mov [rdx],rax ; ret */
    code_mov_rax(CS_GET_PLAYER_CAR_RVA, c.car, store_and_return, sizeof(store_and_return));
}

static void anna(int loaded) {
    test_anna = loaded;
    cs_anna_at = 0; /* looked at again at once */
}

static void put16(unsigned char *p, unsigned v) {
    p[0] = (unsigned char)(v >> 8), p[1] = (unsigned char)v;
}

static void put_float(unsigned char *p, float f) {
    unsigned bits;
    memcpy(&bits, &f, 4);
    p[0] = (unsigned char)(bits >> 24), p[1] = (unsigned char)(bits >> 16), p[2] = (unsigned char)(bits >> 8),
    p[3] = (unsigned char)bits;
}

/* A down datagram: player 7's core (lights, roof, its car at x) then `extra` (whole attributes,
   already padded); its length. */
static int down(unsigned char *d, int lights, int roof, float x, const unsigned char *extra, int extra_len) {
    memset(d, 0, 20 + 4 + CS_DOWN_LEN + extra_len);
    put16(d, CS_KIND);
    put16(d + 2, 4 + CS_DOWN_LEN + extra_len);
    d[4] = 0x21, d[5] = 0x12, d[6] = 0xa4, d[7] = 0x42;
    put16(d + 20, CS_ATTR);
    put16(d + 22, CS_DOWN_LEN);
    unsigned char *v = d + 24;
    v[0] = CS_VERSION, v[1] = (unsigned char)lights, v[2] = (unsigned char)roof, v[6] = 1;
    v[15] = 7;
    put_float(v + 16, x), put_float(v + 20, 2.0f), put_float(v + 24, 3.0f);
    memcpy(d + 20 + 4 + CS_DOWN_LEN, extra, (size_t)extra_len);
    return 20 + 4 + CS_DOWN_LEN + extra_len;
}

/* 0xC0FC: version, signals, parts */
static int parts_attr(unsigned char *a, int version, int signals, unsigned parts) {
    memset(a, 0, 12);
    put16(a, CS_PARTS_ATTR);
    put16(a + 2, CS_PARTS_LEN);
    a[4] = (unsigned char)version, a[5] = (unsigned char)signals;
    put16(a + 6, parts);
    return 12;
}

/* 0xC0FD: id, version, `length` bytes of `fill` (declared length `declared`), padded to 4 */
static int mod_attr(unsigned char *a, int id, int version, int length, int declared, unsigned char fill) {
    int padded = 4 + ((4 + length + 3) & ~3);
    memset(a, 0, (size_t)padded);
    put16(a, CS_MOD_ATTR);
    put16(a + 2, 4u + (unsigned)length);
    a[4] = (unsigned char)id, a[5] = (unsigned char)version, a[6] = (unsigned char)declared;
    memset(a + 8, fill, (size_t)length);
    return padded;
}

/* What the relay passes: player 7's headlights and roof, and its car's position. */
static void heard(int lights, int roof, float x) {
    unsigned char d[64];
    azimuth_carstate_received(d, down(d, lights, roof, x, 0, 0));
}

/* The attribute `type` of the last datagram sent (NULL if none) and its length. */
static const unsigned char *sent_attr(unsigned type, int *len) {
    for (int at = 20; at + 4 <= sent_len;) {
        unsigned t = (unsigned)(sent[at] << 8 | sent[at + 1]), n = (unsigned)(sent[at + 2] << 8 | sent[at + 3]);
        if (t == type) {
            *len = (int)n;
            return sent + at + 4;
        }
        at += 4 + (int)((n + 3) & ~3u);
    }
    return 0;
}

static void check_wire(void) {
    printf("0xC0F1 up stays layout 1 byte for byte; 0xC0FC and 0xC0FD follow it\n");
    unsigned char m[CS_UP_MAX];
    FiCarState s;
    memset(&s, 0, sizeof(s));
    s.lights = 1, s.roof = 1, s.sequence = 0x0102, s.xuid = 0x1122334455667788ull;
    int n = fi_carstate_encode_up(m, sizeof(m), &s);
    static const unsigned char core[20] = {0xc0, 0xf1, 0x00, 0x10, 1, 1, 1, 0, 0x01, 0x02, 0, 0,
                                           0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88};
    CHECK(n == 40 && m[0] == 0x3e && m[1] == 0x91 && m[2] == 0 && m[3] == 20 && !memcmp(m + 20, core, 20));
    s.has_parts = 1, s.signals = 3, s.parts = 0x0fff;
    n = fi_carstate_encode_up(m, sizeof(m), &s);
    static const unsigned char parts[12] = {0xc0, 0xfc, 0, 8, 1, 3, 0x0f, 0xff, 0, 0, 0, 0};
    CHECK(n == 52 && !memcmp(m + 20, core, 20) && !memcmp(m + 40, parts, 12));
    s.parts = 0x1fff;
    CHECK(fi_carstate_encode_up(m, sizeof(m), &s) == 0); /* bit 12 */
    s.parts = 0x0ffe;
    CHECK(fi_carstate_encode_up(m, sizeof(m), &s) == 0); /* bit 0 is not the roof */
    s.parts = 1, s.signals = 4;
    CHECK(fi_carstate_encode_up(m, sizeof(m), &s) == 0);
    s.signals = 0, s.blob_count = 2;
    s.blobs[0] = (FiCarBlob){1, 1, 40, {0}};
    memset(s.blobs[0].bytes, 0xaa, 40);
    s.blobs[1] = (FiCarBlob){9, 3, 1, {0x5a}};
    n = fi_carstate_encode_up(m, sizeof(m), &s);
    CHECK(n == 52 + 4 + 44 + 4 + 8 && m[52] == 0xc0 && m[53] == 0xfd && m[55] == 44 && m[56] == 1 && m[58] == 40 &&
          m[59] == 0 && m[60] == 0xaa && m[99] == 0xaa && m[100] == 0xc0 && m[103] == 5 && m[104] == 9 && m[106] == 1 &&
          m[108] == 0x5a && m[109] == 0 && m[111] == 0);
    s.blobs[1].id = 1;
    CHECK(fi_carstate_encode_up(m, sizeof(m), &s) == 0); /* a repeated id */
    s.blobs[1].id = 2;
    CHECK(fi_carstate_encode_up(m, sizeof(m), &s) == 0); /* 2 is ANNA's, not a blob */
    s.blob_count = 1, s.blobs[0].length = 65;
    CHECK(fi_carstate_encode_up(m, sizeof(m), &s) == 0);
    s.blobs[0].length = 64;
    CHECK(fi_carstate_encode_up(m, sizeof(m), &s) == 52 + 4 + 68);
    s.blob_count = 2, s.blobs[1] = s.blobs[0], s.blobs[1].id = 3;
    CHECK(fi_carstate_encode_up(m, sizeof(m), &s) == 52 + 2 * 72 && 52 + 2 * 72 <= CS_UP_MAX);

    printf("0xC0FC down: every signals value and the parts edges; refusals keep the core\n");
    unsigned char d[300], a[160];
    FiCarState r;
    for (int signals = 0; signals <= 3; ++signals) {
        int k = parts_attr(a, 1, signals, 0x0fff);
        CHECK(fi_carstate_decode_down(d, down(d, 1, 1, 5.0f, a, k), &r) && r.has_parts && r.signals == signals &&
              r.parts == 0x0fff && r.lights == 1 && r.roof == 1 && r.xuid == 7 && r.has_position);
    }
    int k = parts_attr(a, 1, 0, 0);
    CHECK(fi_carstate_decode_down(d, down(d, 0, 0, 5.0f, a, k), &r) && r.has_parts && r.parts == 0);
    k = parts_attr(a, 1, 0, 0x1001);
    CHECK(fi_carstate_decode_down(d, down(d, 0, 1, 5.0f, a, k), &r) && !r.has_parts); /* bit 12 */
    k = parts_attr(a, 1, 0, 0x0002);
    CHECK(fi_carstate_decode_down(d, down(d, 0, 1, 5.0f, a, k), &r) && !r.has_parts); /* bit 0 != roof */
    k = parts_attr(a, 1, 4, 1);
    CHECK(fi_carstate_decode_down(d, down(d, 0, 1, 5.0f, a, k), &r) && !r.has_parts && r.roof == 1);
    k = parts_attr(a, 2, 0, 1);
    CHECK(fi_carstate_decode_down(d, down(d, 0, 1, 5.0f, a, k), &r) && !r.has_parts);
    k = parts_attr(a, 1, 0, 1);
    put16(a + 2, 12); /* another length: 16 bytes of attribute */
    memset(a + 12, 0, 4);
    CHECK(fi_carstate_decode_down(d, down(d, 0, 1, 5.0f, a, 16), &r) && !r.has_parts);

    printf("0xC0FD down: L 1, 40, 64 kept with their padding; 65, a repeated id, id 0 or 2 dropped\n");
    int lengths[3] = {1, 40, 64};
    for (int i = 0; i < 3; ++i) {
        k = mod_attr(a, 1, 2, lengths[i], lengths[i], 0x33);
        CHECK(fi_carstate_decode_down(d, down(d, 0, 0, 5.0f, a, k), &r) && r.blob_count == 1 && r.blobs[0].id == 1 &&
              r.blobs[0].version == 2 && r.blobs[0].length == lengths[i] && r.blobs[0].bytes[lengths[i] - 1] == 0x33);
    }
    for (int length = 2; length <= 5; ++length) { /* padding at every remainder */
        k = mod_attr(a, 1, 1, length, length, 0x44);
        k += parts_attr(a + k, 1, 2, 0);
        CHECK(fi_carstate_decode_down(d, down(d, 0, 0, 5.0f, a, k), &r) && r.blob_count == 1 &&
              r.blobs[0].length == length && r.has_parts && r.signals == 2);
    }
    k = mod_attr(a, 1, 1, 65, 65, 0x55);
    CHECK(fi_carstate_decode_down(d, down(d, 0, 0, 5.0f, a, k), &r) && r.blob_count == 0);
    k = mod_attr(a, 1, 1, 10, 9, 0x55); /* L and the attribute's length disagree */
    CHECK(fi_carstate_decode_down(d, down(d, 0, 0, 5.0f, a, k), &r) && r.blob_count == 0);
    k = mod_attr(a, 1, 1, 8, 8, 0x11);
    k += mod_attr(a + k, 1, 1, 8, 8, 0x22);
    k += mod_attr(a + k, 5, 1, 8, 8, 0x66);
    CHECK(fi_carstate_decode_down(d, down(d, 0, 0, 5.0f, a, k), &r) && r.blob_count == 1 && r.blobs[0].id == 5 &&
          r.blobs[0].bytes[0] == 0x66); /* a repeated id: every blob of it dropped */
    k = mod_attr(a, 0, 1, 8, 8, 0x11);
    k += mod_attr(a + k, 2, 1, 8, 8, 0x11);
    CHECK(fi_carstate_decode_down(d, down(d, 0, 0, 5.0f, a, k), &r) && r.blob_count == 0);
    k = parts_attr(a, 1, 1, 0x0009);
    k += mod_attr(a + k, 1, 1, 40, 40, 0x77);
    k += mod_attr(a + k, 200, 1, 64, 64, 0x78);
    int full = down(d, 1, 1, 5.0f, a, k);
    CHECK(full == 20 + 32 + 12 + 48 + 72); /* (the largest, two 64-byte blobs, is 208 bytes) */
    CHECK(fi_carstate_decode_down(d, full, &r) && r.has_parts && r.blob_count == 2 && r.blobs[1].id == 200);

    printf("an old-layout reader given the new datagram finds 0xC0F1 alone (it walks past the rest)\n");
    {
        int found = 0;
        for (int at = 20; at + 4 <= full;) {
            unsigned type = (unsigned)(d[at] << 8 | d[at + 1]), len = (unsigned)(d[at + 2] << 8 | d[at + 3]);
            found += type == CS_ATTR && len == CS_DOWN_LEN;
            at += 4 + (int)((len + 3) & ~3u);
        }
        CHECK(found == 1);
    }
    CHECK(!fi_carstate_decode_down(d, full - 1, &r)); /* the STUN length must match */
}

static void check_registry(void) {
    printf("the mods' API: version, registry, publish\n");
    CHECK(InfinityCarSync_Version() == 1);
    InfinityCarSyncInfo info = {sizeof(info), 0, 0, 0, 0};
    CHECK(InfinityCarSync_Info(&info) == 1 && info.version == 1 && info.blob_max == 64 && info.mods_max == 4 &&
          info.size == sizeof(info));
    CHECK(InfinityCarSync_Register(2, 1, 1) == INFINITY_CARSYNC_E_VERSION);
    CHECK(InfinityCarSync_Register(1, 0, 1) == INFINITY_CARSYNC_E_ID);
    CHECK(InfinityCarSync_Register(1, 2, 1) == INFINITY_CARSYNC_E_ID);
    unsigned char blob[65] = {0};
    CHECK(InfinityCarSync_Publish(1, blob, 4) == INFINITY_CARSYNC_E_UNREGISTERED);
    CHECK(InfinityCarSync_Register(1, 1, 1) == 1);
    CHECK(InfinityCarSync_Register(1, 1, 1) == 1 && cs_mod_count == 1); /* again: the same entry */
    CHECK(InfinityCarSync_Publish(1, blob, 65) == INFINITY_CARSYNC_E_LENGTH);
    CHECK(InfinityCarSync_Publish(1, 0, 4) == INFINITY_CARSYNC_E_LENGTH);
    CHECK(InfinityCarSync_Publish(1, blob, 0) == INFINITY_CARSYNC_E_LENGTH); /* "off" is a blob of its own */
    CHECK(InfinityCarSync_Register(1, 3, 1) == 1 && InfinityCarSync_Register(1, 4, 1) == 1 &&
          InfinityCarSync_Register(1, 5, 1) == 1);
    CHECK(InfinityCarSync_Register(1, 6, 1) == INFINITY_CARSYNC_E_FULL);
}

int main(void) {
    image = VirtualAlloc(0, IMAGE_SIZE, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE);
    if (!image) {
        return 2;
    }
    static const unsigned char ret[] = {0xc3};
    code(0x1000, ret, 1);
    /* the car update: the real prologue, then a body of ours: inc dword [rcx+8], undo, ret */
    static const unsigned char update_body[] = {0xff, 0x41, 0x08, 0x48, 0x81, 0xc4, 0xa0, 0x00, 0x00, 0x00,
                                                0x5f, 0x48, 0x8b, 0x5c, 0x24, 0x18, 0xc3};
    code(CS_CAR_UPDATE_RVA, cs_car_update_bytes, sizeof(cs_car_update_bytes));
    code(CS_CAR_UPDATE_RVA + sizeof(cs_car_update_bytes), update_body, sizeof(update_body));
    /* the animation event: the real prologue (rcx = the animator), inc dword [rcx+0x40], undo */
    static const unsigned char event_body[] = {0xff, 0x41, 0x40, 0x48, 0x83, 0xc4, 0x20, 0x5b, 0xc3};
    code(CS_ANIMATION_EVENT_RVA, cs_animation_event_bytes, sizeof(cs_animation_event_bytes));
    code(CS_ANIMATION_EVENT_RVA + sizeof(cs_animation_event_bytes), event_body, sizeof(event_body));
    static const unsigned char set_manual[] = {0x88, 0x91, 0xa1, 0x51, 0x00, 0x00, 0xc3}; /* mov [rcx+0x51a1],dl */
    static const unsigned char set_value[] = {0x88, 0x91, 0xa2, 0x51, 0x00, 0x00, 0xc3};  /* mov [rcx+0x51a2],dl */
    static const unsigned char set_hazards[] = {0x88, 0x91, 0xbb, 0x51, 0x00, 0x00, 0xc3};
    static const unsigned char set_left[] = {0x88, 0x91, 0xbc, 0x51, 0x00, 0x00, 0xc3};
    static const unsigned char set_right[] = {0x88, 0x91, 0xbd, 0x51, 0x00, 0x00, 0xc3};
    code(CS_HEADLIGHT_MANUAL_RVA, set_manual, sizeof(set_manual));
    code(CS_HEADLIGHT_VALUE_RVA, set_value, sizeof(set_value));
    code(CS_HAZARDS_RVA, set_hazards, sizeof(set_hazards));
    code(CS_LEFT_SIGNAL_RVA, set_left, sizeof(set_left));
    code(CS_RIGHT_SIGNAL_RVA, set_right, sizeof(set_right));
    static const unsigned char lights_update[] = {0xff, 0x81, 0x00, 0x53, 0x00, 0x00, 0xc3}; /* inc [rcx+0x5300] */
    code(CS_LIGHTS_UPDATE_RVA, lights_update, sizeof(lights_update));
    code(CS_ANIMATION_DETAIL_RVA, ret, 1);
    static const unsigned char found[] = {0x48, 0xc7, 0x02, 0x01, 0x00, 0x00, 0x00, 0xc3}; /* mov qword [rdx],1 */
    code(CS_FIND_ANIMATION_EVENT_RVA, found, sizeof(found));
    static const unsigned char position[] = {0x0f, 0x10, 0x81, 0x00, 0x01, 0x00, 0x00, 0x0f, 0x11, 0x02, 0xc3};
    code(CS_POSITION_GETTER_RVA, position, sizeof(position));
    void *game_object = image + 0x2000, *release = image + 0x1000, *getter = image + CS_POSITION_GETTER_RVA;
    memcpy(image + CS_PLAYER_MANAGER_RVA, &game_object, 8);
    memcpy(image + CS_PLAYER_CAR_VTABLE_RVA + 0x18, &release, 8);
    memcpy(image + CS_TARGET_VTABLE_RVA, &getter, 8);
    memcpy(image + 0x3000 + 0x270, &release, 8);
    /* the local player getter counts its calls at image+0x2800: mov rax,&counter; inc dword [rax];
       mov rax,player; ret */
    {
        unsigned char getter_code[23] = {0x48, 0xb8};
        unsigned long long at = (unsigned long long)(uintptr_t)(image + 0x2800),
                           player = (unsigned long long)(uintptr_t)(image + 0x2400);
        memcpy(getter_code + 2, &at, 8);
        getter_code[10] = 0xff, getter_code[11] = 0x00;
        getter_code[12] = 0x48, getter_code[13] = 0xb8;
        memcpy(getter_code + 14, &player, 8);
        getter_code[22] = 0xc3;
        code(CS_GET_LOCAL_PLAYER_RVA, getter_code, sizeof(getter_code));
    }

    check_wire();

    Car local = make_car(100.0f, 0), other = make_car(500.0f, 2);
    set_local(local);
    printf("the detours go in on the expected prologues\n");
    CHECK(fi_test_carstate_game(image) == 1);
    CHECK(image[CS_CAR_UPDATE_RVA] == 0xff && image[CS_CAR_UPDATE_RVA + 1] == 0x25);
    CHECK(image[CS_ANIMATION_EVENT_RVA] == 0xff && image[CS_ANIMATION_EVENT_RVA + 1] == 0x25);
    /* the start's line names the build's supported ExtraOptions (tests/carstate_test.py builds both) */
    logged[0] = 0;
    fi_carstate_apply(image);
#ifdef FI_EO_BUILD
    CHECK(strstr(logged, "runs only with ExtraOptions.ForzaMP (ExtraOptions 0.6.1+dae2380) active.") != 0);
#else
    CHECK(strstr(logged, "runs only with ExtraOptions 0.2.98 active.") != 0);
#endif
    CHECK(strstr(logged, "player's") == 0);

    printf("without ExtraOptions: the game's update and events run, nothing else\n");
    sync_on = 0;
    local.car[0x51a1] = 1, local.car[0x51a2] = 1;
    update(local);
    event(local, "roof:open");
    heard(1, 1, 500.0f);
    update(other);
    CHECK(counter(local.car + 8) == 1 && counter(other.car + 8) == 1);
    CHECK(counter(local.animator + 0x40) == 1);
    CHECK(sends == 0);
    CHECK(!azimuth_carstate_any());
    CHECK(other.car[0x51a1] == 0 && other.car[0x51a2] == 0 && counter(other.car + 0x5300) == 0);
    CHECK(callbacks == 2);

    printf("with " FI_EO_NAME " active: the local car's headlights from +0x51a1/+0x51a2\n");
    sync_on = 1;
    local.car[0x51a1] = 0, local.car[0x51a2] = 0;
    update(local);
    CHECK(sends == 1 && sent[24] == CS_VERSION && sent[25] == 0 && sent[26] == 0 && sent[24 + 15] == 42);
    CHECK(sent_len == 40); /* FH2 ANNA not loaded: 0xC0F1 alone, as ever */
    local.car[0x51a1] = 1, local.car[0x51a2] = 1;
    update(local);
    CHECK(sends == 2 && sent[25] == 1);
    local.car[0x51a2] = 0;
    update(local);
    CHECK(sends == 3 && sent[25] == 2);
    update(local);
    CHECK(sends == 3); /* the same state again within a second: not resent */

    printf("a change goes out at most every 100 ms; the state every second\n");
    local.car[0x51a2] = 1;
    test_now += 120;
    update_frame(local, 50);
    CHECK(sends == 4 && sent[25] == 1);
    local.car[0x51a2] = 0;
    test_now += 40;
    update_frame(local, 51);
    CHECK(sends == 4); /* 40 ms after the last: waits */
    test_now += 70;
    update_frame(local, 52);
    CHECK(sends == 5 && sent[25] == 2); /* then the newest state */
    test_now += 990;
    update_frame(local, 53);
    CHECK(sends == 5);
    test_now += 20;
    update_frame(local, 54);
    CHECK(sends == 6 && sent[25] == 2); /* the 1 s refresh */

    printf("its roof from the roof:* events (the roof:open seen with ExtraOptions off does not count)\n");
    int base = sends;
    event(local, "roof:open");
    update(local);
    CHECK(sends == base + 1 && sent[26] == 1);
    event(local, "roof:toggle");
    update(local);
    CHECK(sends == base + 2 && sent[26] == 0);
    event(local, "roof:toggle");
    update(local);
    CHECK(sends == base + 3 && sent[26] == 1);
    event(local, "headlightL:open");
    update(local);
    CHECK(sends == base + 3); /* a part but the roof: without FH2 ANNA nothing new goes out */
    event(local, "roof:close");
    update(local);
    CHECK(sends == base + 4 && sent[26] == 0);
    event(local, "roof:open");
    unsigned char *reloaded = calloc(1, 0x400);
    memcpy(local.animator + 0x1c8, &reloaded, 8); /* the car's model was loaded again */
    update(local);
    CHECK(sent[26] == 0);
    CHECK(counter(local.animator + 0x40) == 7); /* each of the 7 events still reached the game */

    printf("with FH2 ANNA loaded: 0xC0FC after the core, parts and signals from the car\n");
    anna(1);
    event(local, "doorLF:open");
    event(local, "active_aero:toggle");
    local.car[0x51bc] = 1; /* left */
    update(local);
    int len = 0;
    const unsigned char *p = sent_attr(CS_PARTS_ATTR, &len);
    CHECK(p && len == 8 && p[0] == 1 && p[1] == 2 && p[2] == 0x08 && p[3] == 0x08 && sent_len == 52);
    CHECK(!memcmp(sent + 20, "\xc0\xf1\x00\x10", 4)); /* the core first, layout 1 */
    local.car[0x51bc] = 0, local.car[0x51bb] = 1; /* hazards */
    event(local, "roof:open");
    update(local);
    p = sent_attr(CS_PARTS_ATTR, &len);
    CHECK(p && p[1] == 1 && p[2] == 0x08 && p[3] == 0x09 && sent[26] == 1); /* roof = parts bit 0 */
    local.car[0x51bb] = 0;
    anna(0);
    update(local);
    CHECK(!sent_attr(CS_PARTS_ATTR, &len) && sent_len == 40); /* ANNA gone: 0xC0F1 alone again */

    printf("another player's state, heard from the relay, on the car at its position\n");
    heard(1, 1, 500.0f);
    CHECK(azimuth_carstate_any());
    update(other);
    CHECK(other.car[0x51a1] == 1 && other.car[0x51a2] == 1);
    CHECK(counter(other.car + 0x5300) == 1);
    CHECK(counter(other.animator + 0x40) == 1); /* roof:open sent to its animation */
    heard(2, 1, 500.0f);
    update(other);
    CHECK(other.car[0x51a1] == 1 && other.car[0x51a2] == 0 && counter(other.car + 0x5300) == 2);
    heard(0, 0, 500.0f);
    update(other);
    CHECK(other.car[0x51a1] == 0 && counter(other.animator + 0x40) == 2); /* roof:close */
    CHECK(local.car[0x51a2] == 0); /* the local car is never given another's state */

    printf("only a network car (kind 2 or 5) is another player's: traffic and AI never\n");
    {
        Car traffic = make_car(501.0f, 4), drivatar = make_car(501.0f, 1), lost = make_car(5000.0f, 5);
        heard(1, 1, 501.0f);
        update(traffic);
        update(drivatar);
        CHECK(traffic.car[0x51a1] == 0 && drivatar.car[0x51a1] == 0 && counter(traffic.animator + 0x40) == 0);
        update(other);
        CHECK(other.car[0x51a1] == 1); /* the matched network car still is */
        heard(1, 1, 5000.0f);
        update(lost); /* kind 5 too, but the player's car is matched already: until it moves away */
        CHECK(lost.car[0x51a1] == 0);
        heard(0, 0, 500.0f);
        update(other);
    }

    printf("kind 3 is another player's too (live, 2026-11-17); kind 0 never; the match is by position\n");
    {
        unsigned char d[64];
        Car human = make_car(900.0f, 3), parked = make_car(1500.0f, 0);
        int n = down(d, 1, 0, 901.0f, 0, 0);
        d[24 + 15] = 8; /* player 8 */
        azimuth_carstate_received(d, n);
        update(human);
        CHECK(human.car[0x51a1] == 1 && human.car[0x51a2] == 1);
        unsigned char out[64];
        CHECK(fi_car_remote_kind(human.car, 0) && !fi_car_remote_kind(parked.car, 0) &&
              InfinityCarSync_Get(parked.car, 1, out, sizeof(out), 0) <= 0);
        n = down(d, 1, 0, 1501.0f, 0, 0);
        d[24 + 15] = 9;
        azimuth_carstate_received(d, n);
        update(parked);
        CHECK(parked.car[0x51a1] == 0);

        printf("the diagnostic line: per peer, on a change and every 5 s, with the nearest car when unmatched\n");
        Car traffic = make_car(2001.0f, 4);
        logged[0] = 0;
        n = down(d, 2, 0, 2000.0f, 0, 0);
        d[24 + 15] = 10, d[24 + 3] = 5; /* player 10, the world's peer 5 */
        azimuth_carstate_received(d, n); /* new: a line */
        CHECK(strstr(logged, "CARSTATE: peer 5 lights=2 roof=0 position=yes since_previous_ms=-1 fresh_ms=300 matched=no "
                             "nearest=none") != 0);
        update(traffic); /* a traffic car 1 m from it: seen as the nearest */
        logged[0] = 0;
        test_now += 200;
        azimuth_carstate_received(d, n); /* same state within 5 s: no line */
        CHECK(strstr(logged, "peer 5") == 0);
        update(traffic);
        test_now += 5000;
        azimuth_carstate_received(d, n); /* the 5 s line: still no match, the traffic car named */
        CHECK(strstr(logged, "peer 5 lights=2 roof=0 position=yes since_previous_ms=5120") != 0 &&
              strstr(logged, "matched=no nearest_kind=4 nearest_m=1 radius_m=15") != 0);
        CHECK(traffic.car[0x51a1] == 0);
        logged[0] = 0;
        d[24 + 1] = 1; /* lights changed: a line at once */
        azimuth_carstate_received(d, n);
        CHECK(strstr(logged, "peer 5 lights=1") != 0);
        CHECK(strstr(logged, "192.168.") == 0);
    }
    printf("parts and signals from another player: only with FH2 ANNA loaded here\n");
    {
        unsigned char d[128], a[16];
        int k = parts_attr(a, 1, 3, 0x0008 | 0x0002); /* right signal, hood and door LF open */
        anna(0);
        azimuth_carstate_received(d, down(d, 0, 0, 500.0f, a, k));
        update(other);
        CHECK(other.car[0x51bd] == 0 && cs_parts_open(other.car) == 0); /* dropped unread */
        anna(1);
        azimuth_carstate_received(d, down(d, 0, 0, 500.0f, a, k));
        update(other);
        CHECK(other.car[0x51bd] == 1 && other.car[0x51bb] == 0 && other.car[0x51bc] == 0);
        CHECK(cs_parts_open(other.car) == 0x000a); /* hood:open and doorLF:open went to its animation */
        k = parts_attr(a, 1, 1, 0x0601); /* hazards, roof and both pop-ups */
        azimuth_carstate_received(d, down(d, 0, 1, 500.0f, a, k));
        update(other);
        CHECK(other.car[0x51bb] == 1 && other.car[0x51bd] == 0 && cs_parts_open(other.car) == 0x0601);
        azimuth_carstate_received(d, down(d, 0, 1, 500.0f, 0, 0)); /* the sender's ANNA went away */
        update(other);
        CHECK(other.car[0x51bb] == 0 && cs_parts_open(other.car) == 0x0001); /* back to the core's roof */
        anna(0);
    }

    printf("mod blobs: kept only for a mod registered here, read by car, forgotten after 5 s\n");
    {
        check_registry();
        unsigned char d[300], a[200], out[64], version = 0;
        int k = mod_attr(a, 1, 7, 40, 40, 0xab);
        k += mod_attr(a + k, 9, 1, 8, 8, 0xcd); /* a mod not registered here */
        azimuth_carstate_received(d, down(d, 0, 0, 500.0f, a, k));
        update(other);
        CHECK(InfinityCarSync_Get(other.car, 1, out, sizeof(out), &version) == 40 && version == 7 && out[39] == 0xab);
        CHECK(InfinityCarSync_Get(other.car, 9, out, sizeof(out), 0) == INFINITY_CARSYNC_E_UNREGISTERED);
        CHECK(InfinityCarSync_Get(other.car, 1, out, 39, 0) == INFINITY_CARSYNC_E_CAPACITY);
        CHECK(InfinityCarSync_Get(local.car, 1, out, sizeof(out), 0) == 0);
        int stored9 = 0;
        for (int i = 0; i < CS_REMOTES; ++i) {
            for (int j = 0; j < CS_MODS; ++j) {
                stored9 |= cs_remotes[i].used && cs_remotes[i].blobs[j].length && cs_remotes[i].blobs[j].id == 9;
            }
        }
        CHECK(!stored9); /* dropped unread */
        for (int i = 0; i < 4; ++i) { /* core only for 4.8 s: the blob is still the last one */
            test_now += 1200;
            heard(0, 0, 500.0f);
            update(other);
        }
        CHECK(InfinityCarSync_Get(other.car, 1, out, sizeof(out), 0) == 0); /* 5 s after it was sent */

        printf("the local car's blobs go out with the state, two at most per datagram\n");
        unsigned char mine[40];
        memset(mine, 0x11, sizeof(mine));
        int before = sends;
        CHECK(InfinityCarSync_Publish(1, mine, 40) == 1);
        update(local);
        CHECK(sends == before + 1);
        p = sent_attr(CS_MOD_ATTR, &len);
        CHECK(p && len == 44 && p[0] == 1 && p[1] == 1 && p[2] == 40 && p[3] == 0 && p[4] == 0x11);
        update(local);
        CHECK(sends == before + 1); /* unchanged: nothing until the refresh */
        CHECK(InfinityCarSync_Publish(1, mine, 40) == 1);
        update(local);
        CHECK(sends == before + 1); /* the same bytes again cost nothing */
        unsigned char small[3] = {1, 2, 3};
        CHECK(InfinityCarSync_Publish(3, small, 3) == 1 && InfinityCarSync_Publish(4, small, 3) == 1 &&
              InfinityCarSync_Publish(5, small, 3) == 1);
        update(local);
        int blobs = 0;
        for (int at = 20; at + 4 <= sent_len;) {
            unsigned t = (unsigned)(sent[at] << 8 | sent[at + 1]), n = (unsigned)(sent[at + 2] << 8 | sent[at + 3]);
            blobs += t == CS_MOD_ATTR;
            at += 4 + (int)((n + 3) & ~3u);
        }
        CHECK(blobs == 2 && sent_len <= CS_UP_MAX);
        update(local);
        CHECK(sends == before + 3); /* the third changed one goes in the next datagram */
        unsigned char off[1] = {0};
        CHECK(InfinityCarSync_Publish(1, off, 1) == 1); /* an explicit off blob still goes out */
        update(local);
        int has_off = 0, seen1 = 0;
        for (int at = 20; at + 4 <= sent_len;) {
            unsigned t = (unsigned)(sent[at] << 8 | sent[at + 1]), n = (unsigned)(sent[at + 2] << 8 | sent[at + 3]);
            has_off |= t == CS_MOD_ATTR && sent[at + 4] == 1 && sent[at + 6] == 1 && sent[at + 8] == 0;
            at += 4 + (int)((n + 3) & ~3u);
        }
        CHECK(has_off); /* a changed blob goes first */
        for (int refresh = 0; refresh < 2; ++refresh) { /* and every registered mod's within two refreshes */
            test_now += 1000;
            update(local);
            for (int at = 20; at + 4 <= sent_len;) {
                unsigned t = (unsigned)(sent[at] << 8 | sent[at + 1]), n = (unsigned)(sent[at + 2] << 8 | sent[at + 3]);
                seen1 |= t == CS_MOD_ATTR && sent[at + 4] == 1;
                at += 4 + (int)((n + 3) & ~3u);
            }
        }
        CHECK(seen1);
    }

    printf("what a player's car showed goes back: the player gone, the car not a network car, a new car\n");
    {
        unsigned char d[128], a[64], out[64];
        anna(1);
        int k = parts_attr(a, 1, 1, 0x0002); /* hazards, hood open */
        k += mod_attr(a + k, 1, 1, 8, 8, 0x99);
        azimuth_carstate_received(d, down(d, 1, 0, 500.0f, a, k));
        update(other);
        CHECK(other.car[0x51a1] == 1 && other.car[0x51bb] == 1 && cs_parts_open(other.car) == 0x0002);
        CHECK(InfinityCarSync_Get(other.car, 1, out, sizeof(out), 0) == 8);
        test_now += 5000; /* the last player times out */
        update(other);
        CHECK(!azimuth_carstate_any() && other.car[0x51a1] == 0 && other.car[0x51bb] == 0 && cs_parts_open(other.car) == 0);
        azimuth_carstate_received(d, down(d, 1, 0, 500.0f, a, k));
        update(other);
        CHECK(other.car[0x51a1] == 1 && cs_parts_open(other.car) == 0x0002);
        unsigned kind = 4; /* the object is another car now (an address reused by traffic) */
        memcpy(other.car + 0x4d08, &kind, 4);
        CHECK(InfinityCarSync_Get(other.car, 1, out, sizeof(out), 0) == 0); /* never a traffic car's */
        update(other);
        CHECK(other.car[0x51a1] == 0 && other.car[0x51bb] == 0 && cs_parts_open(other.car) == 0);
        int still = 0;
        for (int i = 0; i < CS_REMOTES; ++i) {
            still |= cs_remotes[i].used && cs_remotes[i].car == other.car;
        }
        CHECK(!still); /* the player is free to match its new car */
        kind = 2;
        memcpy(other.car + 0x4d08, &kind, 4);
        Car changed = make_car(800.0f, 2); /* the player changed car; the old one is never updated again */
        azimuth_carstate_received(d, down(d, 1, 0, 500.0f, a, k));
        update(other);
        CHECK(other.car[0x51a1] == 1);
        test_now += 1100;
        azimuth_carstate_received(d, down(d, 1, 0, 800.0f, a, k));
        update(changed);
        CHECK(changed.car[0x51a1] == 1 && InfinityCarSync_Get(changed.car, 1, out, sizeof(out), 0) == 8);
        CHECK(InfinityCarSync_Get(other.car, 1, out, sizeof(out), 0) == 0);
        heard(0, 0, 800.0f);
        update(changed);
        test_now += 1100;
        heard(0, 0, 500.0f);
        update(other); /* matched back for the tests below */
        anna(0);
    }
    printf("the local car is looked up once per frame, not once per car\n");
    heard(0, 0, 500.0f);
    unsigned lookups = counter(image + 0x2800);
    for (int i = 0; i < 20; ++i) {
        update_frame(other, 7);
    }
    update_frame(local, 7);
    CHECK(counter(image + 0x2800) == lookups + 1);
    update_frame(other, 8);
    CHECK(counter(image + 0x2800) == lookups + 2);
    /* the player gets into the other car: the next frame knows it */
    set_local(other);
    test_now += 1000;
    int sent_before = sends;
    other.car[0x51a1] = 1, other.car[0x51a2] = 1;
    update_frame(other, 9);
    CHECK(sends == sent_before + 1 && sent[25] == 1);
    set_local(local);
    other.car[0x51a1] = 0, other.car[0x51a2] = 0;

    printf("ExtraOptions off again (CarState=off, or it refused): nothing sent, nothing shown\n");
    sync_on = 0;
    int before = sends;
    local.car[0x51a2] = 1;
    update(local);
    heard(1, 1, 500.0f);
    update(other);
    CHECK(sends == before);
    CHECK(other.car[0x51a1] == 0);

    printf(failures ? "carstate_test: %d failure(s)\n" : "carstate_test: ok\n", failures);
    return failures != 0;
}
