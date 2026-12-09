#include "../test_declarations.h"
/* The pipe harness has no mapped game. Override only this translation unit's readiness
   sampling, keeping the production receiver and its tests separate. */
static volatile LONG test_receiver_ready;
static int test_livery_remote_ready(void) { return test_receiver_ready != 0; }
#define fi_livery_remote_ready test_livery_remote_ready
/* tests/game_parity_test.c (W8): the answers to the lobby intents (POST /local/v1/lobby/moved) are kept here while a test asks
   for them; every other local API call goes to lapi.c as before. */
unsigned test_lapi_send(const wchar_t *method, const wchar_t *path, const char *body, size_t body_size, char *out, size_t cap,
                        size_t *size);
#define fi_lapi_send test_lapi_send
#include "../../../src/forzamp/launch.c"
#undef fi_lapi_send
#undef fi_livery_remote_ready

static volatile LONG test_moved_kept;
static char test_moved[256];
unsigned test_lapi_send(const wchar_t *method, const wchar_t *path, const char *body, size_t body_size, char *out, size_t cap,
                        size_t *size) {
    static const wchar_t moved[] = L"/local/v1/lobby/moved";
    size_t i = 0;
    while (moved[i] && path[i] == moved[i]) ++i;
    if (test_moved_kept && !moved[i] && !path[i]) {
        size_t n = body_size < sizeof(test_moved) - 1 ? body_size : sizeof(test_moved) - 1;
        memory_copy(test_moved, body, n);
        test_moved[n] = 0;
        if (cap) out[0] = 0;
        *size = 0;
        return 204;
    }
    return fi_lapi_send(method, path, body, body_size, out, cap, size);
}

/* tests/game_parity_test.c (W8): one lobby intent (the launcher's JSON) as the intents' thread carries it out
   (launch_v4_intent), its answer's body into `out` ("" when none was sent). */
__declspec(dllexport) void Fh2TestV4Intent(const char *json, unsigned long long seq, char *out, unsigned cap) {
    size_t n = text_length(json);
    if (n >= sizeof(launch_v4_intent_answer)) n = sizeof(launch_v4_intent_answer) - 1;
    memory_copy(launch_v4_intent_answer, json, n);
    launch_v4_intent_answer[n] = 0;
    test_moved[0] = 0;
    InterlockedExchange(&test_moved_kept, 1);
    launch_v4_intent(n, seq);
    InterlockedExchange(&test_moved_kept, 0);
    out[0] = 0;
    launch_text_add(out, cap, test_moved);
}

/* tests/game_parity_test.c (W8): the game state body as the state thread would post it now (launch_v4_state_input,
   fi_state_of, fi_state_json), "" when the game reports nothing; `seat_kind` the launcher's lobby seat kind. */
__declspec(dllexport) void Fh2TestV4StateBody(const char *seat_kind, char *out, unsigned cap) {
    size_t n = text_length(seat_kind);
    if (n >= sizeof(launch_v4_seat_kind)) n = sizeof(launch_v4_seat_kind) - 1;
    AcquireSRWLockExclusive(&launch_dev_lock);
    memory_copy(launch_v4_seat_kind, seat_kind, n);
    launch_v4_seat_kind[n] = 0;
    ReleaseSRWLockExclusive(&launch_dev_lock);
    FiState state;
    char kind[8], body[FI_STATE_BODY_MAX];
    out[0] = 0;
    if (!launch_v4_state_now(&state, kind, sizeof(kind))) return;
    if (fi_state_json(&state, body, sizeof(body))) launch_text_add(out, cap, body);
}

/* tests/game_parity_test.c (W8): the game's own matchmaking request just went out (net.c's momatch note). */
__declspec(dllexport) void Fh2TestV4Momatch(int recent) {
    InterlockedExchange64(&launch_v4_momatch_at, recent ? (LONG64)GetTickCount64() : 0);
}

/* tests/game_parity_test.c (W8): the capability bits launch_go_online sends the launcher (Capture{what, 1}), the shared ones
   included: bit `what` set when it would be sent with ok 1. */
__declspec(dllexport) unsigned long long Fh2TestLaunchCaptureSet(void) {
    unsigned long long set = 1ull << 6 | 1ull << LAUNCH_CAPTURE_RELAY_JOINER | 1ull << LAUNCH_CAPTURE_PRIVATE_CREATE;
    if (fi_game_ops()->livery_receiver_ready && fi_game_ops()->livery_receiver_ready()) set |= 1ull << 5;
    return set | fi_game_profile()->launcher_captures;
}

__declspec(dllexport) void Fh2TestLaunchReceiverReady(int ready) {
    InterlockedExchange(&test_receiver_ready, ready != 0);
}

/* 4.0: there is no outbox, so nothing is ever queued (tests/m1_dev_test.py's --dev --v4 case reads 0). */
__declspec(dllexport) unsigned Fh2TestLaunchOutbox(unsigned char *out, unsigned cap) {
    (void)out;
    (void)cap;
    return 0;
}

/* forzamp.log goes to `directory` (the test reads it after). */
__declspec(dllexport) void Fh2TestLogTo(const wchar_t *directory) {
    log_set_directory(directory);
}

/* As account.c does for a launcher start: the launch thread (FI_LAUNCH classified first). */
__declspec(dllexport) int Fh2TestLaunchStart(const wchar_t *bin) {
    return fi_launch_protocol() && fi_launch_start(bin);
}

/* As the game's identity getters wait (account_wait): at most `ms`, then fi_launch_late. */
__declspec(dllexport) int Fh2TestLaunchWait(unsigned ms) {
    for (unsigned waited = 0; launch_state == LAUNCH_WAITING; waited += 10) {
        if (waited >= ms) {
            fi_launch_late();
            break;
        }
        Sleep(10);
    }
    return (int)launch_state;
}

/* The session as the test checks it, "key=value" lines (the token too: a test token). */
__declspec(dllexport) void Fh2TestLaunchState(char *out, unsigned cap) {
    out[0] = 0;
    launch_text_add(out, cap, "state=");
    launch_number(out, cap, (unsigned long long)launch_state);
    launch_text_add(out, cap, "\nwhy=");
    launch_number(out, cap, (unsigned long long)launch_why);
    launch_text_add(out, cap, "\nlive=");
    launch_number(out, cap, (unsigned long long)fi_launch_live());
    launch_text_add(out, cap, "\nsuspended=");
    launch_number(out, cap, (unsigned long long)fi_launch_suspended());
    launch_text_add(out, cap, "\nnetwork=");
    launch_number(out, cap, (unsigned long long)fi_launch_network_allowed());
    launch_text_add(out, cap, "\nrefresh_wanted=");
    launch_number(out, cap, (unsigned long long)launch_refresh_wanted);
    launch_text_add(out, cap, "\nxuid=");
    launch_text_add(out, cap, launch_state == LAUNCH_ONLINE ? launch_claims.xuid : "");
    launch_text_add(out, cap, "\ngamertag=");
    launch_text_add(out, cap, launch_state == LAUNCH_ONLINE ? launch_claims.gamertag : "");
    launch_text_add(out, cap, "\ntier=");
    launch_text_add(out, cap, launch_state == LAUNCH_ONLINE ? launch_claims.tier : "");
    launch_text_add(out, cap, "\nserver=");
    launch_text_add(out, cap, launch_state == LAUNCH_ONLINE ? launch_claims.server : "");
    launch_text_add(out, cap, "\nstorm=");
    launch_number(out, cap, (unsigned long long)launch_claims.storm_island);
    AcquireSRWLockExclusive(&launch_lock);
    launch_text_add(out, cap, "\ntoken=");
    launch_text_add(out, cap, launch_token);
    ReleaseSRWLockExclusive(&launch_lock);
    launch_text_add(out, cap, "\ntoken_left=");
    launch_number(out, cap, launch_token_left_ms() / 1000u);
    launch_text_add(out, cap, "\nfree=");
    launch_number(out, cap, (unsigned long long)(fi_tier() == FI_TIER_FREE)); /* the badge's tier, display only */
    launch_text_add(out, cap, "\n");
}

__declspec(dllexport) unsigned Fh2TestLaunchHeaders(wchar_t *out, unsigned cap) {
    return (unsigned)fi_launch_headers(out, cap);
}

__declspec(dllexport) int Fh2TestLaunchRefused(unsigned status) {
    return fi_launch_refused(status);
}

__declspec(dllexport) void Fh2TestLaunchEvent(unsigned kind, const char *detail) {
    fi_launch_event(kind, detail);
}

__declspec(dllexport) void Fh2TestLaunchCapture(unsigned what, int ok) {
    fi_launch_capture(what, ok);
}


/* CR-L41.3: Progress and Car as progress.c and game_ready.c queue them (1 queued); `now_ms` is the
   test's own clock, so the Car hold and spacing run without waiting. */
__declspec(dllexport) int Fh2TestLaunchProgress(unsigned level, unsigned long long credits) {
    return fi_launch_progress(level, credits);
}
__declspec(dllexport) int Fh2TestLaunchCar(int key, unsigned long long now_ms) {
    return fi_launch_car(key, now_ms);
}

/* The row's matchmaking ticket matcher (its FI_HOPPER_* kind, 0 none). */
__declspec(dllexport) int Fh2TestLaunchFreeRoamRequest(const wchar_t *method, const wchar_t *url) {
    return fi_launch_free_roam_request(method, url);
}
/* T-L6: the private create predicate (3, 0 none). */
__declspec(dllexport) unsigned Fh2TestLaunchPrivateKind(const wchar_t *method, const wchar_t *url, const char *body) {
    return fi_launch_private_kind(method, url, (const unsigned char *)body, body ? text_length(body) : 0);
}
/* W-10 (tests/v4_launch_test.c, W1): "a lobby is pending" for Party(15946429).6, from the launcher's seat answer. */
__declspec(dllexport) int Fh2TestLaunchLobbyPending(void) { return fi_launch_lobby_pending(); }
/* T-L4: the game's Invite friends (SystemUI slot 9): 1 completed here (InviteFriends 0x29 queued), 0 forwarded to Azimuth. */
__declspec(dllexport) int Fh2TestLaunchInviteFriends(void) { return fi_launch_invite_friends(); }
/* T34: the seat a lobby kind's last handshake left (4.0: always -1, no handshake). */
__declspec(dllexport) int Fh2TestLaunchSeat(unsigned kind) {
    return fi_launch_seat(kind);
}

__declspec(dllexport) void Fh2TestLaunchRelaunch(unsigned reason) {
    fi_launch_relaunch(reason);
}

/* Event 6's detail for `utf8` (out: at least 253 bytes): its length. */
__declspec(dllexport) unsigned Fh2TestLaunchNoticeDetail(unsigned level, const char *utf8, char *out) {
    return (unsigned)launch_notice_detail(level, utf8, out);
}

/* tests/m1_dev_test.c (M1 DEV, OD-254), tests/v4_launch_test.c (4.0): the seat's endpoint, the seat refusal and the FIUP context the seat file set. */
__declspec(dllexport) unsigned Fh2TestDevEndpoint(char *out, unsigned cap) {
    return (unsigned)fi_launch_dev_endpoint(out, cap);
}
__declspec(dllexport) int Fh2TestDevRefused(unsigned status, const char *body) {
    return fi_launch_dev_refused(status, (const unsigned char *)body, body ? text_length(body) : 0);
}
__declspec(dllexport) int Fh2TestUdpContext(unsigned char *out) {
    return fi_udp_context_get(out, 0);
}
__declspec(dllexport) unsigned long long Fh2TestServerUnix(void) {
    return fi_launch_server_unix();
}

/* tests/v4_launch_test.c (4.0): the start as runtime.c makes it, minus the game: ForzaMP.cfg and FI_LAUNCH (fi_cfg_load,
   which reads <root>\data\forzamp\forzamp.toml), then the network settings (azimuth_apply_network's net_read_settings). */
int fi_test_net_read(void);
__declspec(dllexport) int Fh2TestV4Load(const wchar_t *root) {
    fi_cfg_load(root, root);
    fi_cfg_flush_log(); /* its CFG: lines, as runtime.c writes them once the log is open */
    return fi_cfg()->launch * 10 + fi_cfg()->launch_dev;
}
__declspec(dllexport) int Fh2TestV4Net(void) {
    return fi_test_net_read();
}
/* FH3 (the FH3 list W1): whether the map rows (FH3's cleartext web services) go in on this start */
int fi_test_net_map_rows(void);
__declspec(dllexport) int Fh2TestV4MapRows(void) {
    return fi_test_net_map_rows();
}
/* The identity the LocalUser getters answer (account.c), as decimal XUID: 0 without one. */
__declspec(dllexport) unsigned long long Fh2TestAccountXuid(void) {
    return azimuth_account_xuid_value();
}

/* tests/net_tier_test.c (Fh2TestNetLaunchSetup): the launcher's session as launch_go_online leaves it, without a pipe or
   a signed ticket. state 1: live (ONLINE, the token good for 10 minutes); 2: ONLINE with the token expired; 0: the
   handshake ended offline (LAUNCH_OFFLINE, no token). Never latches launch_suspended, so the test can go live again. */
void fi_test_launch_session(const char *token, int state) {
    size_t n = text_length(token);
    if (n > LAUNCH_MAX_TOKEN) n = LAUNCH_MAX_TOKEN;
    AcquireSRWLockExclusive(&launch_lock);
    memory_copy(launch_token, token, n);
    launch_token[n] = 0;
    if (state == 0) launch_token[0] = 0;
    launch_deadline_ms = GetTickCount64() + (state == 1 ? 600000ull : 0ull);
    ReleaseSRWLockExclusive(&launch_lock);
    InterlockedExchange(&launch_ended, 0);
    InterlockedExchange(&launch_state, state ? LAUNCH_ONLINE : LAUNCH_OFFLINE);
}
