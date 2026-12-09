/* W8 (per-game modules): what the hook decides per game, against the test hook with no game mapped, printed one line per
   decision so tests/game_parity_test.py can hold it to tests/fixtures/game-parity-golden.txt (the decisions the hook made
   before its games became modules). For each game row (and none selected, the default):
   - plan.*: the start's, the network's and the launcher link's decisions (Fh2TestStartupPlan), and plan.row.*: the row's
     text values those decisions read (W11);
   - captures: the capability bits the launcher is told;
   - state.*: the POST /local/v1/game/state body after the game's inputs moved (FH2's rich presence, the watch rows' Event 9
     and 10, the momatch note, the seat's kind); "" when the game reports nothing;
   - intent.*: the answer (POST /local/v1/lobby/moved) to every lobby intent kind for an intent game fh2, fm5, fh3 or none named.

   game_parity_test.exe <forzamp-test.dll> */
#include <windows.h>
#include <stdio.h>
#include <string.h>

typedef const char *(*SelectFn)(int);
typedef void (*PlanFn)(char *, unsigned);
typedef unsigned long long (*CapturesFn)(void);
typedef void (*StateFn)(const char *, char *, unsigned);
typedef void (*IntentFn)(const char *, unsigned long long, char *, unsigned);
typedef void (*EventFn)(unsigned, const char *);
typedef void (*ScreenFn)(int);
typedef void (*LogToFn)(const wchar_t *);

static FARPROC need(HMODULE dll, const char *name) {
    FARPROC f = GetProcAddress(dll, name);
    if (!f) {
        printf("missing=%s\n", name);
        fflush(stdout);
        ExitProcess(3);
    }
    return f;
}

static SelectFn select_game;
static PlanFn plan;
static CapturesFn captures;
static StateFn state;
static IntentFn intent;
static EventFn event;
static ScreenFn activity, momatch;

static void print_state(const char *game, const char *label, const char *seat) {
    static char body[1024];
    state(seat, body, sizeof(body));
    printf("%s.state.%s=%s\n", game, label, body);
}

static void print_plan(const char *game) {
    static char text[4096];
    plan(text, sizeof(text));
    for (char *line = text, *end; *line; line = end + 1) {
        end = strchr(line, '\n');
        if (!end) break;
        *end = 0;
        printf("%s.plan.%s\n", game, line);
    }
}

static unsigned long long seq = 100;

static void print_intent(const char *game, const char *label, const char *json_body) {
    static char json[1024], out[512];
    snprintf(json, sizeof(json), "{\"seq\":%llu,%s}", ++seq, json_body);
    intent(json, seq, out, sizeof(out));
    /* the seq is the test's own counter: left out so the golden does not depend on the order */
    const char *rest = strstr(out, ",\"ok\"");
    printf("%s.intent.%s=%s\n", game, label, rest ? rest + 1 : out);
}

static void intents(const char *game) {
    static const char *const games[] = {"\"game\":\"fh2\",", "\"game\":\"fm5\",", "\"game\":\"fh3\",", ""};
    static const char *const names[] = {"fh2", "fm5", "fh3", "none"};
    static const char session[] =
        ",\"gameSession\":{\"scid\":\"a72e0e3d-0000-4000-8000-000000000001\",\"templateName\":\"defaultTemplate_qos\","
        "\"name\":\"0192F0C4-0000-7000-8000-0000000000EE\"}";
    static const char lobby[] = "\"lobbyId\":\"0192f0c4-0000-7000-8000-0000000000cc\"";
    char label[64], body[768];
    for (unsigned g = 0; g < 4; ++g) {
        static const struct {
            const char *label, *action, *activity;
            int session;
        } cases[] = {
            {"move.freeroam", "move", "\"activity\":\"freeroam\",", 0},
            {"move.free_roam", "move", "\"activity\":\"free_roam\",", 0},
            {"move.roadtrip", "move", "\"activity\":\"roadtrip\",", 0},
            {"move.none", "move", "", 0},
            {"move.carmeet", "move", "\"activity\":\"carmeet\",", 0},
            {"move.carmeet.session", "move", "\"activity\":\"carmeet\",", 1},
            {"move.freeroam.session", "move", "\"activity\":\"freeroam\",", 1},
            {"leave", "leave", "", 0},
            {"cancel", "cancel", "", 0},
        };
        for (unsigned c = 0; c < sizeof(cases) / sizeof(cases[0]); ++c) {
            snprintf(label, sizeof(label), "%s.%s", names[g], cases[c].label);
            snprintf(body, sizeof(body), "\"action\":\"%s\",\"via\":\"invite\",%s%s%s", cases[c].action, games[g],
                     cases[c].activity, lobby);
            if (cases[c].session) strncat(body, session, sizeof(body) - strlen(body) - 1);
            print_intent(game, label, body);
        }
    }
}

int main(int argc, char **argv) {
    if (argc < 2) return 2;
    setvbuf(stdout, 0, _IONBF, 0);
    HMODULE dll = LoadLibraryA(argv[1]);
    if (!dll) {
        printf("load=%lu\n", GetLastError());
        return 3;
    }
    select_game = (SelectFn)(void *)need(dll, "Fh2TestSelectGame");
    plan = (PlanFn)(void *)need(dll, "Fh2TestStartupPlan");
    captures = (CapturesFn)(void *)need(dll, "Fh2TestLaunchCaptureSet");
    state = (StateFn)(void *)need(dll, "Fh2TestV4StateBody");
    intent = (IntentFn)(void *)need(dll, "Fh2TestV4Intent");
    event = (EventFn)(void *)need(dll, "Fh2TestLaunchEvent");
    activity = (ScreenFn)(void *)need(dll, "Fh2TestActivityScreen");
    momatch = (ScreenFn)(void *)need(dll, "Fh2TestV4Momatch");
    if (argc > 2) {
        wchar_t directory[MAX_PATH];
        MultiByteToWideChar(CP_UTF8, 0, argv[2], -1, directory, MAX_PATH);
        ((LogToFn)(void *)need(dll, "Fh2TestLogTo"))(directory);
    }
    /* FM5 first: the watch rows' screen and lobby are still unset (-1) */
    static const int order[] = {1, 2, 0, -1};
    static const char *const ids[] = {"fm5", "fh3", "fh2", "default"};
    for (unsigned i = 0; i < 4; ++i) {
        const char *game = ids[i];
        printf("%s.name=%s\n", game, select_game(order[i]));
        print_plan(game);
        printf("%s.captures=0x%llx\n", game, captures());
        momatch(0);
        /* after the first game: the rich presence a game before left is renewed (SPLASH), so no line depends on time */
        if (i) activity(1);
        print_state(game, "start", "");
        event(9, "67");
        event(10, "0");
        print_state(game, "watch.67.0", "");
        event(10, "5");
        print_state(game, "watch.67.5", "open");
        event(9, "68");
        event(10, "7");
        print_state(game, "watch.68.7.open", "open");
        event(9, "999");
        event(10, "0");
        print_state(game, "watch.unknown", "");
        activity(15);
        print_state(game, "presence.15", "");
        activity(18);
        print_state(game, "presence.18", "private");
        activity(2);
        momatch(1);
        print_state(game, "presence.2.momatch", "");
        momatch(0);
        intents(game);
    }
    printf("rows=%s\n", select_game(3)[0] ? "more than 3" : "3");
    fflush(stdout);
    return 0;
}
