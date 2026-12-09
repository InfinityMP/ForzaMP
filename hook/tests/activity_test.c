/* OD-121 (CR-L37): the activity report (src/games/fh2/activity.c) on a synthetic game image: the
   build and slot guards, the thunks forwarding every register argument and the return value, the
   odometer (banks, other instances, absurd steps), the idle sources, the X-Fi-Activity line and
   the X-Fi-Activity-State answer. No game file, install or live process. */
#include <windows.h>
#include <stdio.h>
#include <string.h>
#include "../src/games/fh2/activity.c"

void memory_copy(void *to, const void *from, size_t size) { memcpy(to, from, size); }
int memory_read(const void *at, void *out, size_t size) {
    SIZE_T got = 0;
    return at && ReadProcessMemory(GetCurrentProcess(), at, out, size, &got) && got == size;
}
int float_is_finite(float value) {
    uint32_t bits;
    memcpy(&bits, &value, sizeof(bits));
    return (bits & 0x7f800000) != 0x7f800000;
}
static unsigned logged;
static char last_log[256];
void log_append(const char *s) {
    ++logged;
    strncpy(last_log, s, sizeof(last_log) - 1);
}
static int protocol = 1;
int fi_launch_protocol(void) { return protocol; }
int azimuth_net_proxy_enabled(void) { return 1; }
static unsigned events;
static char event_detail[64];
static unsigned event_kind;
void fi_launch_event(unsigned kind, const char *detail) {
    ++events;
    event_kind = kind;
    strncpy(event_detail, detail, sizeof(event_detail) - 1);
}

static unsigned failures;
#define CHECK(x) do { if (!(x)) { ++failures; printf("FAIL line %u: %s\n", __LINE__, #x); } } while (0)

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
    put(image + ACT_STATS_SLOT_RVA, image + ACT_STATS_UPDATE_RVA);
    put(image + ACT_INACTIVITY_SLOT_RVA, image + ACT_INACTIVITY_UPDATE_RVA);
    put(image + ACT_PRESENCE_SLOT_RVA, image + ACT_PRESENCE_UPDATE_RVA);
    return image;
}

static void *slot(unsigned char *image, unsigned rva) {
    void *value;
    memcpy(&value, image + rva, sizeof(value));
    return value;
}

static void reset(void) {
    act_ready = act_has_inactivity = act_has_presence = 0;
    act_odometer = 0;
    act_car = 0;
    act_car_at = 0;
    act_seen_count = act_seen_overflow = 0;
    act_skipped_ticks = act_rejected_ticks = 0;
    act_skipped_m = 0;
    act_odometer_m = act_idle_ms = act_idle_at = act_input_at = act_presence_at = act_started_at = 0;
    act_screen = 0;
    act_seq = 0;
    act_last_state[0] = 0;
    act_reports = 0;
}

/* A stats component: +0x160 is the distance since the last bank. */
typedef struct { unsigned char bytes[0x200]; } Component;
static float distance_of(Component *c) { float v; memcpy(&v, c->bytes + ACT_DISTANCE, 4); return v; }
static void set_distance(Component *c, float v) { memcpy(c->bytes + ACT_DISTANCE, &v, 4); }

/* the game's update, as the thunk calls it: float, double and integer arguments must arrive */
static float seen_dt;
static double seen_c, seen_d;
static double float_original(void *self, float dt, double c, double d) {
    seen_dt = dt;
    seen_c = c;
    seen_d = d;
    set_distance(self, distance_of(self) + 12.5f);
    return 42.25;
}
static uintptr_t seen_a, seen_b, seen_e;
static uintptr_t integer_original(void *self, uintptr_t a, uintptr_t b, uintptr_t e) {
    seen_a = a;
    seen_b = b;
    seen_e = e;
    set_distance(self, distance_of(self) + 7.0f);
    return 0x1234567890abcdefull;
}
static void bank_original(void *self) { set_distance(self, 0.0f); }

static size_t header(const wchar_t *request, char *out) {
    wchar_t line[96];
    size_t n = fi_activity_header(request, line, 96);
    for (size_t i = 0; i <= n; ++i) out[i] = (char)line[i];
    return n;
}

static void test_install(void) {
    unsigned char *image = synthetic_game();
    CHECK(image != 0);
    if (!image) return;

    reset();
    protocol = 0;
    fi_activity_apply(image); /* no launcher session: nothing is taken */
    CHECK(slot(image, ACT_STATS_SLOT_RVA) == image + ACT_STATS_UPDATE_RVA && !act_ready);
    protocol = 1;

    IMAGE_NT_HEADERS64 *nt = (IMAGE_NT_HEADERS64 *)(image + 0x80);
    nt->FileHeader.TimeDateStamp ^= 1;
    fi_activity_apply(image); /* another build */
    CHECK(slot(image, ACT_STATS_SLOT_RVA) == image + ACT_STATS_UPDATE_RVA && !act_ready);
    nt->FileHeader.TimeDateStamp ^= 1;

    put(image + ACT_STATS_SLOT_RVA, image + ACT_STATS_UPDATE_RVA + 16);
    fi_activity_apply(image); /* the odometer slot holds something else: no report at all */
    CHECK(slot(image, ACT_STATS_SLOT_RVA) == image + ACT_STATS_UPDATE_RVA + 16 && !act_ready);
    CHECK(slot(image, ACT_INACTIVITY_SLOT_RVA) == image + ACT_INACTIVITY_UPDATE_RVA);
    put(image + ACT_STATS_SLOT_RVA, image + ACT_STATS_UPDATE_RVA);

    put(image + ACT_INACTIVITY_SLOT_RVA, 0);
    put(image + ACT_PRESENCE_SLOT_RVA, 0);
    fi_activity_apply(image); /* no idle source: still no report */
    CHECK(!act_ready && slot(image, ACT_STATS_SLOT_RVA) == (void *)(uintptr_t)fi_activity_stats_thunk);
    CHECK(header(L"X-ClassName: Xls.WebServices.Notifications\r\nX-Method: RetrieveForUser\r\n", (char[96]){0}) == 0);

    image = synthetic_game();
    reset();
    fi_activity_apply(image);
    CHECK(act_ready && act_has_inactivity && act_has_presence);
    CHECK(slot(image, ACT_STATS_SLOT_RVA) == (void *)(uintptr_t)fi_activity_stats_thunk);
    CHECK(slot(image, ACT_INACTIVITY_SLOT_RVA) == (void *)(uintptr_t)fi_activity_inactivity_thunk);
    CHECK(slot(image, ACT_PRESENCE_SLOT_RVA) == (void *)(uintptr_t)fi_activity_presence_thunk);
    CHECK(fi_activity_stats_original == (uintptr_t)(image + ACT_STATS_UPDATE_RVA));

    /* the thunks: every register argument reaches the original, its return value comes back */
    Component car = {{0}};
    set_distance(&car, 100.0f);
    fi_activity_stats_original = (uintptr_t)float_original;
    double (*as_float)(void *, float, double, double) = (double (*)(void *, float, double, double))(uintptr_t)fi_activity_stats_thunk;
    double r = as_float(&car, 0.25f, -3.5, 1e9);
    CHECK(r == 42.25 && seen_dt == 0.25f && seen_c == -3.5 && seen_d == 1e9);
    CHECK(act_odometer_m == 12 && act_odometer == 12.5);
    fi_activity_stats_original = (uintptr_t)integer_original;
    uintptr_t (*as_int)(void *, uintptr_t, uintptr_t, uintptr_t) = (uintptr_t (*)(void *, uintptr_t, uintptr_t, uintptr_t))(uintptr_t)fi_activity_stats_thunk;
    uintptr_t q = as_int(&car, 0x1111, 0x2222222222ull, 0x33);
    CHECK(q == 0x1234567890abcdefull && seen_a == 0x1111 && seen_b == 0x2222222222ull && seen_e == 0x33);
    CHECK(act_odometer_m == 19);
    fi_activity_stats_original = (uintptr_t)bank_original;
    ((void (*)(void *))(uintptr_t)fi_activity_stats_thunk)(&car); /* a bank zeroes +0x160: nothing lost, nothing added */
    CHECK(act_odometer_m == 19 && distance_of(&car) == 0.0f);

    /* idle from the game's inactivity component; the screen and the input byte from presence */
    Component inactivity = {{0}}, presence = {{0}};
    float seconds = 73.9f;
    memcpy(inactivity.bytes + ACT_IDLE_SECONDS, &seconds, 4);
    fi_activity_inactivity_original = (uintptr_t)bank_original; /* any original: it is called */
    ((void (*)(void *, float))(uintptr_t)fi_activity_inactivity_thunk)(&inactivity, 0.016f);
    int screen = 13;
    memcpy(presence.bytes + ACT_SCREEN, &screen, 4);
    unsigned char *manager = VirtualAlloc(0, 0x10000, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE);
    put(image + ACT_INPUT_MANAGER_RVA, manager);
    fi_activity_presence_original = (uintptr_t)bank_original;
    ((void (*)(void *, float))(uintptr_t)fi_activity_presence_thunk)(&presence, 0.016f);
    CHECK(act_screen == 13 && act_input_at == 0);

    char text[96];
    CHECK(header(L"X-ClassName: Xls.WebServices.Notifications\r\nX-Method: GetUserData\r\n", text) == 0);
    CHECK(header(L"X-Method: RetrieveForUserX\r\n", text) == 0);
    size_t n = header(L"X-ClassName: Xls.WebServices.Notifications\r\nx-method:  RetrieveForUser \r\n", text);
    CHECK(n && !strcmp(text, "X-Fi-Activity: v1.1.19.73.13"));
    n = header(L"X-ClassName: Xls.WebServices.Notifications, Xls.WebServices\r\nX-Method: RetrieveForUser\n", text); /* seq strictly increases */
    CHECK(n && !strcmp(text, "X-Fi-Activity: v1.2.19.73.13"));

    /* the component stopped ticking: idle from the input byte (seconds since the newest input) */
    act_idle_at = (LONG64)(GetTickCount64() - 60000);
    manager[ACT_INPUT_BYTE] = 1;
    ((void (*)(void *, float))(uintptr_t)fi_activity_presence_thunk)(&presence, 0.016f);
    CHECK(act_input_at != 0);
    act_input_at -= 9000;
    act_started_at -= 60000;
    header(L"X-ClassName: Xls.WebServices.Notifications, Xls.WebServices\r\nX-Method: RetrieveForUser\r\n", text);
    CHECK(!strcmp(text, "X-Fi-Activity: v1.3.19.9.13") || !strcmp(text, "X-Fi-Activity: v1.3.19.8.13"));
    /* another class's RetrieveForUser carries nothing */
    CHECK(header(L"X-ClassName: Forza.WebServices.Notifications, Forza.WebServices\r\nX-Method: RetrieveForUser\r\n", text) == 0);
    CHECK(header(L"X-Method: RetrieveForUser\r\n", text) == 0);
    /* the game's timer ticks again but the screen does not: idle from the game, rp 0 */
    act_idle_at = (LONG64)GetTickCount64();
    act_presence_at = (LONG64)(GetTickCount64() - 60000);
    header(L"X-ClassName: Xls.WebServices.Notifications, Xls.WebServices\r\nX-Method: RetrieveForUser\r\n", text);
    CHECK(!strcmp(text, "X-Fi-Activity: v1.4.19.73.0"));
    /* neither idle source ticks (paused, loading, or the timer gated without a screen): no ping */
    act_idle_at = (LONG64)(GetTickCount64() - 60000);
    LONG64 seq = act_seq;
    CHECK(header(L"X-ClassName: Xls.WebServices.Notifications, Xls.WebServices\r\nX-Method: RetrieveForUser\r\n", text) == 0 && act_seq == seq);
    act_presence_at = (LONG64)GetTickCount64();

    char tiny[8];
    wchar_t small[20];
    CHECK(fi_activity_header(L"X-ClassName: Xls.WebServices.Notifications, Xls.WebServices\r\nX-Method: RetrieveForUser\r\n", small, 20) == 0);
    (void)tiny;
}

static void test_distance(void) {
    reset();
    Component a, b, c;
    unsigned long long t = 1000000;
    fi_activity_add_distance(&a, 0.0f, 10.0f, t);
    fi_activity_add_distance(&b, 0.0f, 99.0f, t + 100); /* another instance while a ticks: skipped */
    fi_activity_add_distance(&a, 10.0f, 10.4f, t + 200);
    fi_activity_add_distance(&a, 10.4f, 10.7f, t + 300);
    CHECK(act_odometer_m == 10 && act_skipped_ticks == 1 && act_skipped_m == 99.0 && act_seen_count == 2);
    fi_activity_add_distance(&a, 10.7f, 5000.0f, t + 400); /* no car moves a kilometre in one tick */
    CHECK(act_rejected_ticks == 1 && act_odometer_m == 10);
    fi_activity_add_distance(&a, 10.7f, 3.0f, t + 500); /* a bank between: nothing */
    fi_activity_add_distance(&a, 3.0f, 3.0f, t + 600);  /* parked: nothing */
    float nan;
    uint32_t bits = 0x7fc00000;
    memcpy(&nan, &bits, 4);
    fi_activity_add_distance(&a, 3.0f, nan, t + 650);
    CHECK(act_odometer_m == 10);
    /* a parked counted car keeps its role while it ticks: another moving component stays skipped */
    for (unsigned k = 1; k <= 10; ++k) {
        fi_activity_add_distance(&a, 3.0f, 3.0f, t + 650 + k * 1000);
        fi_activity_add_distance(&b, 0.0f, 60.0f, t + 700 + k * 1000);
    }
    CHECK(act_car == &a && act_odometer_m == 10 && act_skipped_ticks == 11 && act_seen_count == 2);
    unsigned long long u = t + 10650; /* a's last tick */
    fi_activity_add_distance(&c, 0.0f, 20.0f, u + ACT_SWITCH_MS - 1); /* still within a's window */
    CHECK(act_car == &a && act_odometer_m == 10 && act_skipped_ticks == 12);
    fi_activity_add_distance(&c, 0.0f, 20.0f, u + ACT_SWITCH_MS); /* a swapped car once a stopped ticking */
    CHECK(act_car == &c && act_odometer_m == 30 && act_seen_count == 3);
    fi_activity_add_distance(&a, 3.0f, 4.0f, u + ACT_SWITCH_MS + 100);
    CHECK(act_skipped_ticks == 13 && act_odometer_m == 30);
    act_odometer = 9007199254740990.0;
    fi_activity_add_distance(&c, 0.0f, 500.0f, u + ACT_SWITCH_MS + 200);
    CHECK((unsigned long long)act_odometer_m == ACT_MAX_ODO);
}

static void test_format(void) {
    char out[96];
    CHECK(fi_activity_format(1, 0, 0, 0, out, sizeof(out)) == 10 && !strcmp(out, "v1.1.0.0.0"));
    CHECK(fi_activity_format(ACT_MAX_ODO + 5, ~0ull, 999999, 9999, out, sizeof(out)) &&
          !strcmp(out, "v1.9007199254740992.9007199254740992.86400.255"));
    CHECK(fi_activity_format(123, 4, 5, 6, out, 10) == 0);
    CHECK(fi_activity_format(123, 4, 5, 6, out, 12) == 0);
    CHECK(fi_activity_format(123, 4, 5, 6, out, 13) == 12 && !strcmp(out, "v1.123.4.5.6"));
}

static int parse(const wchar_t *value, unsigned *evict) {
    char out[48];
    return fi_activity_parse_state(value, wcslen(value), out, sizeof(out), evict);
}

static void test_state(void) {
    unsigned evict = 99;
    CHECK(parse(L"active", &evict) && evict == 0);
    CHECK(parse(L"menu", &evict) && parse(L"idle", &evict) && parse(L"no_signal", &evict));
    CHECK(parse(L"idle;evict_in=45", &evict) && evict == 45);
    CHECK(parse(L"idle;evict_in=999999", &evict) && evict == 999999);
    CHECK(!parse(L"idle;evict_in=1000000", &evict));
    CHECK(!parse(L"idle;evict_in=", &evict) && !parse(L"idle;evict_in=4x", &evict) && !parse(L"idle;evict=4", &evict));
    CHECK(!parse(L"Idle", &evict) && !parse(L"", &evict) && !parse(L"sleeping", &evict) && !parse(L"idle;", &evict));
    CHECK(!parse(L"idle;evict_in=-1", &evict) && !parse(L" idle", &evict));

    /* the answer: a new state goes to the launcher once, every countdown goes */
    reset();
    act_ready = 1;
    events = 0;
    fi_activity_answer(L"Content-Type: application/octet-stream\r\nX-Fi-Activity-State: active\r\n");
    CHECK(events == 1 && event_kind == FI_EVENT_ACTIVITY && !strcmp(event_detail, "active"));
    fi_activity_answer(L"x-fi-activity-state: active\r\n");
    CHECK(events == 1);
    fi_activity_answer(L"X-Fi-Activity-State: idle\r\n");
    CHECK(events == 2 && !strcmp(event_detail, "idle"));
    fi_activity_answer(L"X-Fi-Activity-State: idle;evict_in=50\r\n");
    fi_activity_answer(L"X-Fi-Activity-State: idle;evict_in=20\r\n");
    CHECK(events == 4 && !strcmp(event_detail, "idle;evict_in=20"));
    fi_activity_answer(L"X-Fi-Activity-State: bogus\r\n"); /* ignored, logged without the value */
    CHECK(events == 4 && strstr(last_log, "malformed") && !strstr(last_log, "bogus"));
    fi_activity_answer(L"Content-Type: text/plain\r\n");
    CHECK(events == 4);
    act_ready = 0;
    fi_activity_answer(L"X-Fi-Activity-State: menu\r\n"); /* never without a report */
    CHECK(events == 4);
}

/* OD-211 (CR-S102): Event 9, the rich-presence screen, once per change (the launcher's "no online toast in a race") */
static void test_screen(void) {
    char out[4];
    CHECK(fi_event_decimal(0, out) == 1 && !strcmp(out, "0"));
    CHECK(fi_event_decimal(18, out) == 2 && !strcmp(out, "18"));
    CHECK(fi_event_decimal(255, out) == 3 && !strcmp(out, "255"));
    CHECK(fi_event_decimal(9999, out) == 3 && !strcmp(out, "255"));
    Component presence = {{0}};
    int screen = 18;
    act_screen = 0;
    events = 0;
    memcpy(presence.bytes + ACT_SCREEN, &screen, 4);
    fi_activity_presence_after(&presence, 0);
    CHECK(events == 1 && event_kind == FI_EVENT_SCREEN && !strcmp(event_detail, "18"));
    fi_activity_presence_after(&presence, 0);
    CHECK(events == 1); /* the same screen: nothing */
    screen = 2;
    memcpy(presence.bytes + ACT_SCREEN, &screen, 4);
    fi_activity_presence_after(&presence, 0);
    CHECK(events == 2 && !strcmp(event_detail, "2"));
    screen = 900;
    memcpy(presence.bytes + ACT_SCREEN, &screen, 4);
    fi_activity_presence_after(&presence, 0);
    CHECK(events == 3 && !strcmp(event_detail, "255") && act_screen == 255);
}

int main(void) {
    test_install();
    test_distance();
    test_format();
    test_state();
    test_screen();
    if (failures) {
        printf("activity_test: %u failure(s)\n", failures);
        return 1;
    }
    printf("activity_test: ok\n");
    return 0;
}
