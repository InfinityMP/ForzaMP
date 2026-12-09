#include "../test_declarations.h"
#include "../../../src/forzamp/cfg.c"
/* tests/net_tier_test.c: the defaults with this Server (NetMode=Proxy). */
/* tests/launch_test.c, capture_test.c: FI_LAUNCH as DllMain classifies it (no files read). */
__declspec(dllexport) int Fh2TestCfgLaunch(void) {
    AcquireSRWLockExclusive(&cfg_lock);
    cfg_launch();
    ReleaseSRWLockExclusive(&cfg_lock);
    return cfg_values.launch;
}

void fi_test_cfg_server(const wchar_t *server) {
    cfg_defaults(&cfg_values);
    wcopy(cfg_values.server, ARRAY_COUNT(cfg_values.server), server, wlen(server));
}

/* tests/net_tier_test.c: the start's FI_LAUNCH kind as cfg_launch would classify it (FI_LAUNCH_PROTOCOL: a launcher start). */
void fi_test_cfg_set_launch(int kind) {
    AcquireSRWLockExclusive(&cfg_lock);
    cfg_values.launch = kind;
    ReleaseSRWLockExclusive(&cfg_lock);
}
