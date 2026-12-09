#include "../test_declarations.h"
static int protection_failure = -1;
static int protection_calls;
static BOOL test_virtual_protect(void *at, SIZE_T size, DWORD protection, DWORD *old) {
    if (protection == PAGE_EXECUTE_READWRITE && protection_calls++ == protection_failure) {
        SetLastError(ERROR_ACCESS_DENIED); return 0;
    }
    return VirtualProtect(at, size, protection, old);
}
#define VirtualProtect test_virtual_protect
#include "../../../src/core/azimuth_host.c"
#undef VirtualProtect
__declspec(dllexport) void Fh2TestAzimuthHostProtectFailure(int index) {
    protection_failure = index;
    protection_calls = 0;
}
