/* 4.0 (H8, CR-S174): FM5's lobby intents (src/games/fm5/session_join.c, FiGameOps lobby_intent) as the intents' thread carries
   them out (launch.c launch_v4_intent): the intent's gameSession read, the game's GameSessionReady fired with exactly it, and the
   answer POST /local/v1/lobby/moved {seq, ok, reason} carrying the real result. The test hook has no game mapped:
   adapters/games/fm5/session_join.c makes GameSessionReady answer as each case says (or the real one, which finds no
   delegate), adapters/forzamp/launch.c keeps the moved answer. Synthetic sessions only.

   fm5_intent_test.exe <forzamp-test.dll> <work>   (forzamp.log goes to <work>; tests/fm5_intent_test.py reads it) */
#include <windows.h>
#include <stdio.h>
#include <string.h>

typedef const char *(*SelectFn)(int);
typedef void (*IntentFn)(const char *, unsigned long long, char *, unsigned);
typedef void (*AnswerFn)(int);
typedef int (*CallsFn)(char *, unsigned);
typedef void (*LogToFn)(const wchar_t *);

enum { INVOKED = 0, NO_DELEGATE = 1, NO_REFERENCE = 2, FAILED = 3, REAL = -1 };

static int failures;
#define CHECK(condition)                                          \
    do {                                                          \
        if (!(condition)) {                                       \
            printf("FAILED line %d: %s\n", __LINE__, #condition); \
            ++failures;                                           \
        }                                                         \
    } while (0)

static FARPROC need(HMODULE dll, const char *name) {
    FARPROC f = GetProcAddress(dll, name);
    if (!f) {
        printf("missing=%s\n", name);
        ExitProcess(3);
    }
    return f;
}

static IntentFn intent;
static AnswerFn answer;
static CallsFn calls;
static unsigned long long seq;

#define SCID "a72e0e3d-0000-4000-8000-000000000001"
#define TEMPLATE "defaultTemplate_qos"
#define NAME "0192F0C4-0000-7000-8000-0000000000EE"
#define SESSION ",\"gameSession\":{\"scid\":\"" SCID "\",\"templateName\":\"" TEMPLATE "\",\"name\":\"" NAME "\"}"
#define MOVE "\"action\":\"move\",\"via\":\"invite\",\"game\":\"fm5\",\"lobbyId\":\"0192f0c4-0000-7000-8000-0000000000cc\"," \
             "\"activity\":\"race\",\"kind\":\"private\""

/* One intent (its JSON after the seq) with GameSessionReady answering `ready`: 1 when the moved answer is
   {"seq":N,"ok":<ok>,"reason":"<reason>"} and GameSessionReady was fired `fired` times (with exactly SCID, TEMPLATE, NAME). */
static int expect(const char *label, const char *rest, int ready, const char *ok, const char *reason, int fired) {
    char json[1024], out[256], want[256], got[512];
    snprintf(json, sizeof(json), "{\"seq\":%llu,%s}", ++seq, rest);
    answer(ready);
    intent(json, seq, out, sizeof(out));
    answer(REAL);
    int n = calls(got, sizeof(got));
    snprintf(want, sizeof(want), "{\"seq\":%llu,\"ok\":%s,\"reason\":\"%s\"}", seq, ok, reason);
    int good = !strcmp(out, want) && n == fired && (!fired || !strcmp(got, SCID "|" TEMPLATE "|" NAME));
    printf("%-28s %s  moved %s, GameSessionReady fired %d%s%s\n", label, good ? "ok  " : "FAIL", out, n, n ? " with " : "",
           n ? got : "");
    if (!good) ++failures;
    return good;
}

int main(int argc, char **argv) {
    if (argc < 3) return 2;
    setvbuf(stdout, 0, _IONBF, 0);
    HMODULE dll = LoadLibraryA(argv[1]);
    if (!dll) {
        printf("load=%lu\n", GetLastError());
        return 3;
    }
    wchar_t directory[MAX_PATH];
    MultiByteToWideChar(CP_UTF8, 0, argv[2], -1, directory, MAX_PATH);
    ((LogToFn)(void *)need(dll, "Fh2TestLogTo"))(directory);
    intent = (IntentFn)(void *)need(dll, "Fh2TestV4Intent");
    answer = (AnswerFn)(void *)need(dll, "Fh2TestFm5SessionReady");
    calls = (CallsFn)(void *)need(dll, "Fh2TestFm5SessionReadyCalls");
    printf("game=%s\n", ((SelectFn)(void *)need(dll, "Fh2TestSelectGame"))(1)); /* the FM5 row (tests/game_parity_test.c) */

    /* intent -> GameSessionReady -> moved: ok only when the game's delegate was invoked and answered S_OK */
    expect("move.invoked", MOVE SESSION, INVOKED, "true", "started", 1);
    expect("move.refused", MOVE SESSION, FAILED, "false", "failed", 1);
    expect("move.no_delegate", MOVE SESSION, NO_DELEGATE, "false", "not_ready", 1);
    expect("move.no_reference", MOVE SESSION, NO_REFERENCE, "false", "failed", 1);
    expect("move.real_no_game", MOVE SESSION, REAL, "false", "not_ready", 1);
    /* no gameSession to join (an open lobby, an older server, one that does not check out): the player's, nothing fired */
    expect("move.no_session", MOVE, INVOKED, "false", "manual", 0);
    expect("move.session_null", MOVE ",\"gameSession\":null", INVOKED, "false", "manual", 0);
    expect("move.session_bad_char", MOVE ",\"gameSession\":{\"scid\":\"" SCID "\",\"templateName\":\"" TEMPLATE
                                         "\",\"name\":\"0192F0C4 0000\"}",
           INVOKED, "false", "manual", 0);
    expect("move.session_no_name", MOVE ",\"gameSession\":{\"scid\":\"" SCID "\",\"templateName\":\"" TEMPLATE "\"}", INVOKED,
           "false", "manual", 0);
    /* a leave (the game's own Leave ends the seat) and a cancel are the player's */
    expect("leave", "\"action\":\"leave\",\"via\":\"leave\",\"game\":\"fm5\"", INVOKED, "false", "manual", 0);
    expect("cancel", "\"action\":\"cancel\",\"game\":\"fm5\"", INVOKED, "false", "manual", 0);
    /* another game's intent is never this game's move */
    expect("move.other_game", "\"action\":\"move\",\"via\":\"invite\",\"game\":\"fh2\"" SESSION, INVOKED, "false", "manual", 0);
    /* "none" is answered with nothing */
    char out[256];
    intent("{\"seq\":99,\"action\":\"none\"}", 99, out, sizeof(out));
    CHECK(out[0] == 0);

    printf(failures ? "fm5_intent_test: %d failed\n" : "fm5_intent_test: cases ok\n", failures);
    return failures != 0;
}