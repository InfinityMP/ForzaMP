#include "../../test_declarations.h"
#include "../../../../src/forzamp/net/net_http.c"
/* The tests' spies on the WinHTTP pointers (net_http.c's own net_http_state). The requests they drive are the net.c
   adapter's. */
__declspec(dllexport) unsigned Fh2TestNetRequest(const wchar_t *method, const wchar_t *url, const wchar_t *headers,
                                                 unsigned char *body, unsigned capacity, unsigned *size);

/* The signed pipe test calls this only after terminal suspension. Spy on the first HTTP
   operation, so a missing gate fails without making any real request or DNS lookup. */
static unsigned test_http_opens;
static HINTERNET WINAPI test_count_http_open(LPCWSTR agent, DWORD access, LPCWSTR proxy, LPCWSTR bypass, DWORD flags) {
    (void)agent; (void)access; (void)proxy; (void)bypass; (void)flags;
    ++test_http_opens;
    return 0;
}
__declspec(dllexport) unsigned Fh2TestNetSuspendedProbe(void) {
    if (!fi_launch_suspended()) return 0;
    WinHttpOpenFn previous = http_open;
    int previous_state = net_http_state;
    net_http_state = 1;
    http_open = test_count_http_open;
    test_http_opens = 0;
    static char reply[32];
    unsigned size = 0;
    unsigned status = Fh2TestNetRequest(L"GET", L"https://sessiondirectory.xboxlive.com/synthetic", L"",
                               (unsigned char *)reply, sizeof(reply), &size);
    http_open = previous;
    net_http_state = previous_state;
    return !status && !test_http_opens;
}
/* tests/offline_network_test.c: a start that is not Infinity Launcher's (no INFINITY_LAUNCHER=1 with a good online.ini) with
   every old network option on, read by the real start (fi_cfg_load of <root>\ForzaMP.cfg and <bin>\FH2_ExtraOptions.ini).
   0 when nothing can reach a network; else a bit per gate that let something through:
   1 classified online (a launcher start), 2 the network mode not Off (the HTTP hook would be installed), 4 proxy on (events, free roam),
   16 world/relay/STUN/livery/UDP proof allowed, 32 an identity of the hook's set (none is named),
   256 a game request forwarded (with real WinHTTP: the test's listener is the Server), 512 WinHTTP opened at all (the
   same call again with it spied on). Bits 8 and 128 (AutoUpdate, the GitHub fetch) are retired with the self-update, 64
   (the hook's own call) with the hook's own calls (W12).
   The backstops are checked with the mode forced back to Proxy, as if a later setting turned it on. */
static unsigned test_offline_calls(void) {
    unsigned bad = 0;
    static unsigned char fetched[64];
    unsigned size = 0;
    if (Fh2TestNetRequest(L"GET", L"https://sessiondirectory.xboxlive.com/synthetic", L"", fetched, sizeof(fetched), &size))
        bad |= 256;
    return bad;
}

__declspec(dllexport) unsigned Fh2TestOfflineNetwork(const wchar_t *root, const wchar_t *bin) {
    unsigned bad = 0;
    fi_cfg_load(root, bin);
    if (fi_launch_protocol() || fi_cfg()->launch == FI_LAUNCH_PROTOCOL) bad |= 1;
    net_read_settings(root);
    if (net_mode != NET_MODE_OFF) bad |= 2;
    if (azimuth_net_proxy_enabled()) bad |= 4;
    if (fi_launch_network_allowed()) bad |= 16;
    if (fi_test_account_apply(root)) bad |= 32;
    net_mode = NET_MODE_PROXY;
    bad |= test_offline_calls(); /* real WinHTTP: a gap would reach the listener */
    WinHttpOpenFn previous = http_open;
    int previous_state = net_http_state;
    net_http_state = 1;
    http_open = test_count_http_open;
    test_http_opens = 0;
    test_offline_calls();
    if (test_http_opens) bad |= 512;
    http_open = previous;
    net_http_state = previous_state;
    net_mode = NET_MODE_OFF;
    return bad;
}

/* tests/net_deadline_test.c: a transport that never answers and ignores the close (as a synchronous WinHTTP call
   can on Wine): `on` 1 puts it in place of WinHttpReceiveResponse, 0 lets every blocked call return (failing)
   and puts the real one back. Returns how many calls are blocked in it. */
static WinHttpReceiveResponseFn test_real_receive;
static HANDLE test_receive_release;
static volatile LONG test_receive_blocked;
static BOOL WINAPI test_receive_forever(HINTERNET http, LPVOID reserved) {
    (void)http; (void)reserved;
    InterlockedIncrement(&test_receive_blocked);
    WaitForSingleObject(test_receive_release, INFINITE);
    InterlockedDecrement(&test_receive_blocked);
    SetLastError(ERROR_WINHTTP_OPERATION_CANCELLED);
    return FALSE;
}
__declspec(dllexport) int Fh2TestNetReceiveForever(int on) {
    if (!net_load_winhttp()) return -1;
    if (on) {
        if (!test_receive_release || WaitForSingleObject(test_receive_release, 0) == WAIT_OBJECT_0) {
            test_receive_release = CreateEventW(0, TRUE, FALSE, 0); /* a released one stays signalled: a new one */
        }
        if (!test_real_receive) test_real_receive = http_receive;
        http_receive = test_receive_forever;
    } else if (test_real_receive) {
        http_receive = test_real_receive;
        SetEvent(test_receive_release);
    }
    return (int)test_receive_blocked;
}

/* tests/net_deadline_test.c: the options the forwards set on their request handles since the last call (1 the
   response-header timeout, with `*receive_ms` its value; 2 keep-alive disabled). */
static WinHttpSetOptionFn test_real_set_option;
static volatile LONG test_options_seen;
static volatile DWORD test_option_receive_ms;
static BOOL WINAPI test_spy_set_option(HINTERNET http, DWORD option, LPVOID value, DWORD size) {
    if (option == WINHTTP_OPTION_RECEIVE_RESPONSE_TIMEOUT && value && size == sizeof(DWORD)) {
        test_option_receive_ms = *(DWORD *)value;
        InterlockedOr(&test_options_seen, 1);
    }
    if (option == WINHTTP_OPTION_DISABLE_FEATURE && value && size == sizeof(DWORD) &&
        (*(DWORD *)value & WINHTTP_DISABLE_KEEP_ALIVE)) {
        InterlockedOr(&test_options_seen, 2);
    }
    return test_real_set_option(http, option, value, size);
}
__declspec(dllexport) int Fh2TestNetOptions(unsigned *receive_ms) {
    if (!net_load_winhttp()) return -1;
    if (!test_real_set_option) {
        test_real_set_option = http_set_option;
        http_set_option = test_spy_set_option;
    }
    *receive_ms = test_option_receive_ms;
    return (int)InterlockedExchange(&test_options_seen, 0);
}

