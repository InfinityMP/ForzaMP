#include "../../test_declarations.h"
/* The real fi_online_load reads Infinity Launcher's online.ini. The tests that drive launch.c without an online session\r\n   (v4_launch_test, v4_intent_test, v4_state_test, v4_overlay_load_test) start the hook against a fake local API instead:\r\n   <root>\data\forzamp\forzamp.toml (see adapters/forzamp/lapi.c) makes this start a seat session, as an online.ini would. */
#define fi_online_load real_online_load
#include "../../../../src/forzamp/online/online_ini.c"
#undef fi_online_load
int fi_test_lapi_load(const wchar_t *root);

int fi_online_load(const wchar_t *root, const char **why) {
    int loaded = real_online_load(root, why);
    if (loaded || (*why)[0]) return loaded;
    *why = "";
    return fi_test_lapi_load(root);
}
