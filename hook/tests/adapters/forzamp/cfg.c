#include "../test_declarations.h"
#include "../../../src/forzamp/cfg.c"
/* tests/v4_launch_test.c (a build without --v4): the start as DllMain classifies it (INFINITY_LAUNCHER and online.ini; no
   ForzaMP.cfg read). */
__declspec(dllexport) int Fh2TestCfgLaunch(void) {
    AcquireSRWLockExclusive(&cfg_lock);
    cfg_launch();
    ReleaseSRWLockExclusive(&cfg_lock);
    return cfg_values.launch;
}

/* Test-only (never in the shipped hook): the network layer on, as on Infinity Launcher's start, for the tests that drive it
   against a local server without a seat session (net/net.c Fh2TestNetSetup). */
void fi_test_cfg_network_on(void) {
    AcquireSRWLockExclusive(&cfg_lock);
    cfg_defaults(&cfg_values);
    cfg_values.net_mode = FI_NET_PROXY;
    ReleaseSRWLockExclusive(&cfg_lock);
}

/* tests/net_tier_test.c: the start's kind as cfg_launch would classify it (FI_LAUNCH_PROTOCOL: Infinity Launcher's start). */
void fi_test_cfg_set_launch(int kind) {
    AcquireSRWLockExclusive(&cfg_lock);
    cfg_values.launch = kind;
    ReleaseSRWLockExclusive(&cfg_lock);
}