/* ForzaMP hook, GPL-3.0-or-later (see LICENSE).

   A stand-in for ExtraOptions' winmm.dll, for tests/eo_detect_test only: built by
   tests/eo_detect_test.py with or without the Fh2TweaksStatus export (WITH_STATUS) and with a
   version resource of its choice. It contains nothing of ExtraOptions. */
#include <windows.h>

#ifdef WITH_STATUS
__declspec(dllexport) const char *Fh2TweaksStatus(void) {
    return FAKE_STATUS;
}
#endif

__declspec(dllexport) unsigned timeBeginPeriod(unsigned period) {
    (void)period;
    return 0;
}

BOOL WINAPI DllMain(HINSTANCE instance, DWORD reason, LPVOID reserved) {
    (void)instance, (void)reason, (void)reserved;
    return TRUE;
}
