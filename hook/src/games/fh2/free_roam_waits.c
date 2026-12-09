/* ForzaMP hook, GPL-3.0-or-later (see LICENSE).

   FH2's free roam entry without the waits the server cannot end (freeroam.c azimuth_apply_freeroam, through fh2_ops.c
   install_free_roam, with free roam on). */
#include "../../forzamp/forzamp.h"
#include "../../core/logging.h"
#include "../../core/support.h"
#include "fh2.h"

typedef struct {
    unsigned rva;
    unsigned char size;
    unsigned char original[3], patched[3];
    const char *what;
} FrPatch;

/* The free roam entry (media\stateflow.zip, network.xml) waits for the server's weather
   (WaitForFullWeatherReady, update 0x1409641D0: jump to the transition at 0x140964234;
   ApplyFullWeatherFromServer skips itself without a weather object, 0x140865A31) and for its
   traffic (NetworkWaitForAllPendingTraffic, update 0x1408E05E0: drop the jne on the traffic
   manager's pending flag). Without the second, the players' cars are never unghosted. */
static const FrPatch fr_patches[] = {
    {0x9641ea, 2, {0x48, 0x8b, 0x0d}, {0xeb, 0x48, 0}, "weather wait"},
    {0x8e0658, 2, {0x75, 0x0d, 0}, {0x90, 0x90, 0}, "traffic wait"},
};

/* One "FREEROAM: skip the <what><how>" line, as freeroam.c writes its lines. */
static void fr_wait_log(const char *what, const char *how) {
    char line[160];
    size_t n = 0;
    for (const char *part[] = {"FREEROAM: skip the ", what, how, "\r\n"}, **p = part; p < part + 4; ++p) {
        for (const char *c = *p; *c && n + 1 < sizeof(line); ++c) line[n++] = *c;
    }
    line[n] = 0;
    log_append(line);
}

void fi_free_roam_waits_apply(unsigned char *game) {
    for (unsigned i = 0; i < ARRAY_COUNT(fr_patches); ++i) {
        const FrPatch *patch = &fr_patches[i];
        unsigned char *at = game + patch->rva;
        unsigned char current[3];
        /* The weather patch checks the whole 3-byte mov it overwrites. */
        unsigned checked = patch->original[2] ? 3u : patch->size;
        if (!memory_read(at, current, checked) || !memory_equal(current, patch->original, checked)) {
            fr_wait_log(patch->what, ": unexpected bytes, left as is.");
            continue;
        }
        DWORD old_protection, ignored;
        if (!VirtualProtect(at, patch->size, PAGE_EXECUTE_READWRITE, &old_protection)) {
            fr_wait_log(patch->what, ": not writable.");
            continue;
        }
        memory_copy(at, patch->patched, patch->size);
        FlushInstructionCache(GetCurrentProcess(), at, patch->size);
        VirtualProtect(at, patch->size, old_protection, &ignored);
        fr_wait_log(patch->what, ".");
    }
}
