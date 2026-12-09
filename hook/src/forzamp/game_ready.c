/* ForzaMP hook, GPL-3.0-or-later. Loaded-game world access; no game data leaves this module.

   The game's readiness (the launcher's Event 5, "<generation>:<0|1>"), whoever samples it: a game's own main update detour
   (FH2's, games/fh2/main_update.c) or the polled terms of its profile row (game_patches.h, fi_game_ready_polled). */
#include "forzamp.h"
#include "../core/logging.h"
#include "../core/support.h"

#define GR_PUBLISH_MS 500u
#define GR_FRESH_MS 1500u

static SRWLOCK gr_lock = SRWLOCK_INIT;
static struct {
    unsigned generation;
    unsigned garage_id;
    int ready;
    void *player, *record, *car;
    unsigned long long sampled, published;
} gr_state;

void fi_game_ready_observe(int ready, void *player, void *record, void *car, unsigned garage_id, unsigned long long now) {
    AcquireSRWLockExclusive(&gr_lock);
    if (!gr_state.generation || gr_state.ready != ready || gr_state.player != player ||
        gr_state.record != record || gr_state.car != car || gr_state.garage_id != garage_id) {
        ++gr_state.generation;
        if (!gr_state.generation) ++gr_state.generation;
        gr_state.published = 0;
    }
    gr_state.ready = ready;
    gr_state.player = player; gr_state.record = record; gr_state.car = car;
    gr_state.garage_id = garage_id;
    gr_state.sampled = now;
    unsigned generation = gr_state.generation;
    int publish = !gr_state.published || now - gr_state.published >= GR_PUBLISH_MS;
    if (publish) gr_state.published = now;
    ReleaseSRWLockExclusive(&gr_lock);
    if (publish && fi_launch_protocol()) {
        char text[24], digits[12];
        unsigned n = 0, d = 0;
        do { digits[d++] = (char)('0' + generation % 10); generation /= 10; } while (generation);
        while (d) text[n++] = digits[--d];
        text[n++] = ':'; text[n++] = ready ? '1' : '0'; text[n] = 0;
        fi_launch_event(5, text);
    }
}

unsigned long long fi_game_ready_sampled(void) {
    return gr_state.sampled;
}

void fi_game_ready_polled(int ready, void *first, void *second) {
    fi_game_ready_observe(ready, first, second, 0, 0, GetTickCount64());
}

int fi_game_ready(unsigned *generation) {
    AcquireSRWLockShared(&gr_lock);
    int ready = gr_state.ready && GetTickCount64() - gr_state.sampled <= GR_FRESH_MS;
    if (generation) *generation = gr_state.generation;
    ReleaseSRWLockShared(&gr_lock);
    return ready;
}
