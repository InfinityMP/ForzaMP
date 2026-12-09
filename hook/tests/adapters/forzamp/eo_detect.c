#include "../test_declarations.h"
#include "../../../src/forzamp/eo_detect.c"
/* tests/eo_detect_test.c: look again (as a new process would). */
void fi_test_eo_reset(void) {
    InterlockedExchange(&eo_stage, 0);
}
