#include "../test_declarations.h"
#include "../../../src/forzamp/lapi.c"
#include "../../../src/forzamp/online/online.h"

/* tests/online_flow_test.c: one local API request as launch.c sends it (fi_lapi_send: in-process for an Infinity Launcher
   start), its status and its answer (NUL-terminated) in `out`. */
__declspec(dllexport) unsigned Fh2TestLapiSend(const wchar_t *method, const wchar_t *path, const char *body, char *out, unsigned cap) {
    size_t size = 0;
    return fi_lapi_send(method, path, body, body ? text_length(body) : 0, out, cap, &size);
}

/* tests/online_flow_test.c: the end of the online session (fi_online_end), as the hook's exit paths call it. */
__declspec(dllexport) void Fh2TestOnlineEnd(void) {
    fi_online_end();
}
