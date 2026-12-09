#include <windows.h>
#include <stdio.h>
#include <string.h>
#define FH2_TWEAKS_TEST 1
#include "../src/forzamp/game_ready.c"
#include "adapters/games/fh2/main_update.c"

void memory_copy(void *to, const void *from, size_t size) { memcpy(to, from, size); }
int memory_equal(const void *a, const void *b, size_t size) { return memcmp(a, b, size) == 0; }
int memory_read(const void *at, void *out, size_t size) {
    SIZE_T got = 0;
    return at && ReadProcessMemory(GetCurrentProcess(), at, out, size, &got) && got == size;
}
int memory_read_pointer(const void *at, void **out) { return memory_read(at, out, sizeof(*out)) && *out; }
void log_append(const char *s) { (void)s; }
/* freeroam.c's observation tick runs from the main update; it has its own test */
static unsigned observe_ticks;
void azimuth_freeroam_observe_tick(void) { ++observe_ticks; }
/* T38b: race_conn.c is installed from fi_game_ready_apply and sampled with the same tick */
static unsigned race_applied, race_ticks;
void fi_race_conn_apply(unsigned char *image) { (void)image; ++race_applied; }
void fi_race_conn_tick(void) { ++race_ticks; }
int fi_launch_protocol(void) { return 1; }
static unsigned events;
static char detail[24];
void fi_launch_event(unsigned kind, const char *text) { if (kind == 5) { ++events; strcpy(detail, text); } }
/* CR-L41.3: what the readiness sample hands launch.c's Car policy */
static unsigned car_calls;
static int car_key;
int fi_launch_car(int key, unsigned long long now_ms) {
    (void)now_ms; ++car_calls; car_key = key; return 0;
}
static unsigned failures;
#define CHECK(x) do { if (!(x)) { ++failures; printf("FAIL line %u\n", __LINE__); } } while (0)
static void put(void *at, void *pointer) { memcpy(at, &pointer, 8); }

int main(void) {
    unsigned char *image = VirtualAlloc(0, FI_FH2_IMAGE_SIZE, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE);
    CHECK(image != 0); if (!image) return 1;
    unsigned char game[0x400] = {0}, entry[0x20] = {0}, player[0x400] = {0}, record[0x1000] = {0};
    unsigned char manager[0x100] = {0}, context[0x100] = {0}, network[0x500] = {0}, car[0x5400] = {0};
    void *players[] = {entry}, *cars[] = {car};
    gr_image = image;
    void *p = 0, *r = 0, *c = 0; unsigned active_id = 0;
    CHECK(!gr_sample(&p, &r, &c, &active_id)); /* mapped frontend, no player */
    put(image + GR_GAME_RVA, game); game[0x34] = 1;
    put(game + 0x38, players); *(uintptr_t *)(game + 0x40) = 1; put(entry + 0x10, player);
    put(player + 0x348, record); put(player + 0x330, player); *(unsigned *)(record + 0xd48) = 2;
    put(image + GR_SCHEDULER_RVA, image);
    put(image + GR_MANAGER_RVA, manager); put(manager + 0x48, context); put(context + 0x98, network);
    put(network + 0x458, cars); put(network + 0x460, cars + 1);
    put(car, image + GR_CAR_VTABLE_RVA); put(car + 0x4d00, player);
    CHECK(gr_sample(&p, &r, &c, &active_id)); /* stock paint is eligible */
    CHECK(p == player && r == record && c == car);
    unsigned long long now = GetTickCount64();
    fi_game_ready_observe(1, p, r, c, active_id, now);
    unsigned gen = 0;
    CHECK(fi_game_ready(&gen) && gen == 1 && events == 1 && strcmp(detail, "1:1") == 0);
    fi_game_ready_observe(1, p, r, c, active_id, now + 100);
    CHECK(events == 1);
    fi_game_ready_observe(1, p, r, c, active_id, now + 500);
    CHECK(events == 2);
    car[0x530a] = 1; CHECK(!gr_sample(&p, &r, &c, &active_id)); car[0x530a] = 0;
    put(car + 0x4d00, record); CHECK(!gr_sample(&p, &r, &c, &active_id)); put(car + 0x4d00, player);
    *(uintptr_t *)(game + 0x40) = 0; CHECK(!gr_sample(&p, &r, &c, &active_id));
    fi_game_ready_observe(0, 0, 0, 0, 0, now + 750);
    CHECK(!fi_game_ready(&gen) && gen == 2 && strcmp(detail, "2:0") == 0);
    fi_game_ready_observe(1, player, record, car, 2, now);
    unsigned before_change = gr_state.generation;
    fi_game_ready_observe(1, player, record, car, 3, now);
    CHECK(gr_state.generation == before_change + 1); /* reused record/car, different garage car */
    gr_state.sampled = now - GR_FRESH_MS - 1;
    CHECK(!fi_game_ready(0));
    /* A changed prologue refuses installation; exact original gives a runnable main hook. */
    CHECK(!gr_install(image));
    CHECK(!fi_game_ready_ticking()); /* no main update yet: freeroam.c watches nothing */
    /* The real CForza update returns a bool in AL. Preserve both return values across the
       sample callback, including the sample-skipped fast path. */
    const unsigned char body[] = {0x48,0x8b,0xc4,0xc5,0xfa,0x11,0x48,0x10,0x48,0x89,0x48,0x08,0x53,0x56,
                                  0xb0,0x01,0x5e,0x5b,0xc3};
    memcpy(image + GR_UPDATE_RVA, body, sizeof(body));
    typedef unsigned char (*GameUpdate)(void *, float);
    GameUpdate volatile update = (GameUpdate)(uintptr_t)(image + GR_UPDATE_RVA);
    CHECK(update(game, 0.016f) == 1); /* original, before installation */
    CHECK(gr_install(image));
    CHECK(fi_game_ready_ticking());
    unsigned long long stale = gr_state.sampled = GetTickCount64() - GR_SAMPLE_MS;
    CHECK(update(game, 0.016f) == 1);
    CHECK(gr_state.sampled > stale && !fi_game_ready(0)); /* the hook ran and sampled */
    CHECK(car_calls == 0); /* not ready: no car */
    CHECK(update(game, 0.016f) == 1);
    /* CR-L41.3: a ready sample hands the current car's key (record+0xae8+0x40) to Car */
    *(uintptr_t *)(game + 0x40) = 1;
    *(int *)(record + GR_CURRENT_AT + GR_KEY_AT) = 1253000;
    gr_state.sampled = GetTickCount64() - GR_SAMPLE_MS;
    CHECK(update(game, 0.016f) == 1);
    CHECK(fi_game_ready(0) && car_calls == 1 && car_key == 1253000);
    CHECK(update(game, 0.016f) == 1);
    CHECK(car_calls == 1); /* within GR_SAMPLE_MS: no second sample */
    /* the key is re-read only when the garage id (current+0x260) changes */
    *(int *)(record + GR_CURRENT_AT + GR_KEY_AT) = 1350000;
    gr_state.sampled = GetTickCount64() - GR_SAMPLE_MS;
    CHECK(update(game, 0.016f) == 1);
    CHECK(car_calls == 2 && car_key == 1253000); /* same garage id: the cached key */
    *(unsigned *)(record + 0xd48) = 6;
    gr_state.sampled = GetTickCount64() - GR_SAMPLE_MS;
    CHECK(update(game, 0.016f) == 1);
    CHECK(car_calls == 3 && car_key == 1350000); /* garage 2 -> 6: re-read */
    CHECK(gr_read_car_key(0) == 0 && gr_read_car_key((const unsigned char *)8) == 0); /* nothing / unreadable: 0 */
    CHECK(gr_current_car_key((const unsigned char *)8, 7) == 0 && gr_current_car_key(record, 6) == 1350000); /* 0 is re-read */
    *(uintptr_t *)(game + 0x40) = 0;
    image[GR_UPDATE_RVA + 15] = 0; /* original body now returns false */
    gr_state.sampled = GetTickCount64() - GR_SAMPLE_MS;
    CHECK(update(game, 0.016f) == 0);
    CHECK(update(game, 0.016f) == 0);
    CHECK(observe_ticks == 5); /* one observation tick per sample, none on the fast path */
    CHECK(race_ticks == 5); /* T38b: the race connectivity sample rides the same tick */
    printf("game_ready_test: %u failures\n", failures);
    return failures != 0;
}
