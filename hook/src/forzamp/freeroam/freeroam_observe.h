/* ForzaMP hook, GPL-3.0-or-later (see LICENSE). */
/* freeroam_observe.c: the observed statics (azimuth_freeroam_observe_tick and _pending_log are forzamp.h's). */
#ifndef FI_FREEROAM_OBSERVE_H
#define FI_FREEROAM_OBSERVE_H
#include "freeroam_com.h"
#include "../winrt/winrt_abi.h"

/* The observed interfaces (winrt_abi.h WINRT_OBSERVED_*). */
enum {
    FR_OBS_PARTY = WINRT_OBSERVED_PARTY,
    FR_OBS_PARTY_4B90 = WINRT_OBSERVED_PARTY_4B90,
    FR_OBS_PARTY_1594 = WINRT_OBSERVED_PARTY_1594,
    FR_OBS_PARTY_8752 = WINRT_OBSERVED_PARTY_8752,
    FR_OBS_SYSTEM_UI = WINRT_OBSERVED_SYSTEM_UI,
    FR_OBS_KINDS = WINRT_OBSERVED_KINDS
};
extern const char *const fr_obs_names[FR_OBS_KINDS];

/* The next call number of an observed slot (saturated). */
LONG fr_obs_next(int kind, unsigned slot);
/* A COM object whose QueryInterface is code of a loaded module, read without faulting. */
int fr_obs_com(void *object);
/* One observed call's line (the first FR_OBS_FIRST, then powers of two), its out read as the slot's row says. */
void fr_observed(FrWrap *self, unsigned slot, LONG call, HRESULT result, const char *note, uintptr_t a, uintptr_t b,
                 uintptr_t c, uintptr_t d, uintptr_t e, uintptr_t f);
/* IPartyStatics' add_ and remove_ at 16 and 17, observed (a game without party_session_ready). */
HRESULT STDMETHODCALLTYPE fr_observe16(FrWrap *self, uintptr_t a, uintptr_t b, uintptr_t c, uintptr_t d, uintptr_t e,
                                       uintptr_t f);
HRESULT STDMETHODCALLTYPE fr_observe17(FrWrap *self, uintptr_t a, uintptr_t b, uintptr_t c, uintptr_t d, uintptr_t e,
                                       uintptr_t f);
void fr_observe_vtables(void **party_statics, void **observed, void **party_1594, void **system_ui);
#endif
