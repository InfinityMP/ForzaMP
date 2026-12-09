#include "../../test_declarations.h"
/* tests/fm5_intent_test.c: FM5's lobby intents with the game's GameSessionReady made to answer as the test says (no game is
   mapped, so the real one finds no delegate); every other caller of fi_party_session_ready keeps the real one. */
unsigned test_party_session_ready(const char *scid, const char *template_name, const char *name, unsigned *hresult);
#define fi_party_session_ready test_party_session_ready
#include "../../../../src/games/fm5/session_join.c"
#undef fi_party_session_ready

static volatile LONG test_ready_answer = -1; /* -1: the real fi_party_session_ready; else the FI_SESSION_READY_* it returns */
static volatile LONG test_ready_calls;
static char test_ready_got[3 * (FI_SESSION_READY_PART + 1) + 3];

unsigned test_party_session_ready(const char *scid, const char *template_name, const char *name, unsigned *hresult) {
    InterlockedIncrement(&test_ready_calls);
    test_ready_got[0] = 0;
    const char *parts[3] = {scid, template_name, name};
    size_t n = 0;
    for (unsigned i = 0; i < 3; ++i) {
        for (size_t k = 0; parts[i][k] && n + 2 < sizeof(test_ready_got); ++k) test_ready_got[n++] = parts[i][k];
        if (i < 2) test_ready_got[n++] = '|';
    }
    test_ready_got[n] = 0;
    LONG answer = test_ready_answer;
    if (answer < 0) return fi_party_session_ready(scid, template_name, name, hresult);
    if (hresult) *hresult = answer == FI_SESSION_READY_FAILED ? 0x80004005u : 0u;
    return (unsigned)answer;
}

/* The answer the game's GameSessionReady gives from now on (-1: the real one). */
__declspec(dllexport) void Fh2TestFm5SessionReady(int answer) {
    InterlockedExchange(&test_ready_answer, answer);
}

/* How often it was fired since the last ask (reset), and what it was fired with: "scid|templateName|name". */
__declspec(dllexport) int Fh2TestFm5SessionReadyCalls(char *out, unsigned cap) {
    unsigned n = 0;
    for (; cap && test_ready_got[n] && n + 1 < cap; ++n) out[n] = test_ready_got[n];
    if (cap) out[n] = 0;
    test_ready_got[0] = 0;
    return (int)InterlockedExchange(&test_ready_calls, 0);
}