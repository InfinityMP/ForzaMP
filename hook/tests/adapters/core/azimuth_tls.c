#include "../test_declarations.h"
#define fi_process_attach fi_process_attach_production
#include "../../../src/core/azimuth_tls.c"
#undef fi_process_attach
void fi_process_attach(HINSTANCE instance) { (void)instance; azimuth_tls_attached = GetCurrentThreadId(); }
__declspec(dllexport) void *Fh2TestFindAzimuthImage(void) {
    return azimuth_find_game_image();
}
