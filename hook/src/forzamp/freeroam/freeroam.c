/* ForzaMP hook, GPL-3.0-or-later (see LICENSE). */
/* FH2Online free roam online.

   FH2's live game ran on a dedicated server: each console joins an Xbox Live
   session (MPSD), is handed the server's SecureDeviceAddress, opens a
   SecureDeviceAssociation to it and talks NerdCore over UDP from its socket
   [::]:5100. A player's dedicated_server.exe plays that server (a relay); the
   ForzaMP server answers the session calls. Azimuth answers every piece
   on the console side offline, so this module stands in for them, as the
   fh2-mods "fh2net" probe showed (github.com/conner-mcvay/fh2-mods,
   tools/online, MIT):

     QualityOfService      MeasureQualityOfServiceAsync completes, 20 ms each.
     SecureDeviceAddress   GetLocal / FromBase64String objects answer their
                           base64 (Azimuth's answer an empty string, and XSAPI
                           then never writes the session member).
     SecureDeviceAssociation  CreateAssociationAsync completes with an
                           association whose remote socket address is the
                           world the server put in the session.
     Party                 Register{Game,Match}SessionAsync complete; every other
                           Party and SystemUI statics call is observed (logged
                           without its arguments) and forwarded unchanged.
     Winsock               the game's ws2_32 imports go to Windows' ws2_32
                           (Azimuth's WSASocketW fails with WSAENETDOWN), and
                           its IPv6 socket is made dual-stack.
     Game patches          the free roam entry does not wait for the server's
                           weather or traffic, which no one sends yet.

   The world's address travels in the session as the server's
   secureDeviceAddress: base64 of "fh2inf:<host>:<port>" (an IPv6 host in
   brackets). [hook] FreeRoamWorld=<host>:<port> (ForzaMP.cfg) overrides it for tests. A world on
   another PC is reached through proxy.c (STUN, the FIUP proof, the source filter; a launcher
   session only, OD-208). FreeRoamWorld is every profile's (OD-140: no tier gate).

   [hook] FreeRoam=0 turns all of it off (on by default since fh2online.46). */
#include "../forzamp.h"
#include "../../core/logging.h"
#include "../../core/support.h"
#include "freeroam_line.h"
#include "freeroam_com.h"
#include "freeroam_sockets.h"
#include "freeroam_world.h"
#include "freeroam_qos.h"
#include "freeroam_observe.h"
#include "freeroam_ready.h"

static int fr_enabled;

/* -------------------------------------------------------------- vtables */

static void *fr_qos_statics_vtable[FR_SLOTS], *fr_address_statics_vtable[FR_SLOTS],
    *fr_template_statics_vtable[FR_SLOTS], *fr_party_statics_vtable[FR_SLOTS],
    *fr_observed_vtable[FR_SLOTS], *fr_system_ui_vtable[FR_SLOTS], *fr_party_1594_vtable[FR_SLOTS];
static volatile LONG fr_vtables_ready;

static void fr_build_vtables(void) {
    if (InterlockedCompareExchange(&fr_vtables_ready, 1, 0)) {
        return;
    }
    fr_qos_vtables(fr_qos_statics_vtable);
    fr_world_vtables(fr_address_statics_vtable, fr_template_statics_vtable);
    fr_observe_vtables(fr_party_statics_vtable, fr_observed_vtable, fr_party_1594_vtable, fr_system_ui_vtable);
    /* W7b: GameSessionReady add_/remove_; each is fr_observe16/17 unless the selected game has party_session_ready */
    fr_ready_vtables(fr_party_statics_vtable);
    InterlockedExchange(&fr_vtables_ready, 2);
}

int azimuth_freeroam_filter(const wchar_t *name, const void *iid, void **out) {
    if (!fr_enabled || !name || !out || !*out || !iid) {
        return 0;
    }
    /* The game's network classes are activated after its imports are bound. */
    fr_sockets();
    while (fr_vtables_ready != 2) {
        fr_build_vtables();
    }
    void *const *vtable = 0;
    const GUID *guid = 0;
    const char *what = 0;
    /* the game activates some of these every frame: each activation is wrapped, only the first few are logged */
    static volatile LONG wrapped_logs[4], observed_logs[FR_OBS_KINDS];
    int kind = 0, observe = -1;
    if (fr_guid_is(iid, &fr_iid_qos_statics) &&
        fr_wide_equal(name, L"Windows.Xbox.Networking.QualityOfService")) {
        vtable = fr_qos_statics_vtable, guid = &fr_iid_qos_statics, what = "QualityOfService";
    } else if (fr_guid_is(iid, &fr_iid_address_statics) &&
               fr_wide_equal(name, L"Windows.Xbox.Networking.SecureDeviceAddress")) {
        vtable = fr_address_statics_vtable, guid = &fr_iid_address_statics, what = "SecureDeviceAddress", kind = 1;
    } else if (fr_guid_is(iid, &fr_iid_template_statics) &&
               fr_wide_equal(name, L"Windows.Xbox.Networking.SecureDeviceAssociationTemplate")) {
        vtable = fr_template_statics_vtable, guid = &fr_iid_template_statics, what = "SecureDeviceAssociationTemplate", kind = 2;
    } else if (fr_guid_is(iid, &fr_iid_party_statics) &&
               fr_wide_equal(name, L"Windows.Xbox.Multiplayer.Party")) {
        vtable = fr_party_statics_vtable, guid = &fr_iid_party_statics, what = "Party", kind = 3;
        observe = FR_OBS_PARTY;
    } else if (fr_wide_equal(name, L"Windows.Xbox.Multiplayer.Party")) {
        /* observed only: the three other statics interfaces the game asks this class for */
        if (fr_guid_is(iid, &fr_iid_party_4b90)) {
            guid = &fr_iid_party_4b90, observe = FR_OBS_PARTY_4B90;
        } else if (fr_guid_is(iid, &fr_iid_party_1594)) {
            guid = &fr_iid_party_1594, observe = FR_OBS_PARTY_1594;
        } else if (fr_guid_is(iid, &fr_iid_party_8752)) {
            guid = &fr_iid_party_8752, observe = FR_OBS_PARTY_8752;
        }
        if (guid) vtable = observe == FR_OBS_PARTY_1594 ? fr_party_1594_vtable : fr_observed_vtable;
    } else if (fr_guid_is(iid, &fr_iid_system_ui_statics) && fr_wide_equal(name, L"Windows.Xbox.UI.SystemUI")) {
        vtable = fr_system_ui_vtable, guid = &fr_iid_system_ui_statics, observe = FR_OBS_SYSTEM_UI;
    }
    if (!vtable) {
        return 0;
    }
    FrWrap *wrap = fr_wrap((FrCom *)*out, vtable, guid);
    if (!wrap) {
        return 0;
    }
    *out = wrap;
    if (observe >= 0) wrap->observe = observe;
    if (observe > FR_OBS_PARTY) {
        if (!InterlockedExchange(&observed_logs[observe], 1)) {
            FR_LINE(line);
            fr_text(&line, "FREEROAM: ");
            fr_text(&line, fr_obs_names[observe]);
            fr_text(&line, " wrapped for observation (class ");
            fr_wide(&line, name, fr_wide_length(name));
            fr_text(&line, ").");
            fr_end(&line);
        }
        return 1;
    }
    if (InterlockedIncrement(&wrapped_logs[kind]) <= 4) {
        FR_LINE(line);
        fr_text(&line, "FREEROAM: ");
        fr_text(&line, what);
        fr_text(&line, " statics wrapped.");
        fr_end(&line);
    }
    return 1;
}

/* ------------------------------------------------------------------ setup */

/* ForzaMP.cfg [hook] FreeRoam and FreeRoamWorld (cfg.c, read at start). */
void azimuth_apply_freeroam(unsigned char *game_image) {
    const FiConfig *config = fi_cfg();
    fr_enabled = config->freeroam != 0;
    if (!fr_enabled) {
        log_append("FREEROAM: off (ForzaMP.cfg [hook] FreeRoam=0).\r\n");
        return;
    }
    if (!azimuth_net_proxy_enabled()) {
        fr_enabled = 0;
        log_append("FREEROAM: off; it needs an online start from Infinity Launcher.\r\n");
        return;
    }
    fr_sockets_set_game(game_image);
    /* the car database is hashed from azimuth_apply_network (runtime.c), free roam on or off */
    int world_set = fr_world_set_override(config->freeroam_world);
    fr_world_set_local(FI_WIRE_FR_LOCAL_ADDRESS);
    fr_build_vtables();
    /* OD-206: the game's own free roam patches (games/<game>/<game>_ops.c install_free_roam), at its addresses */
    const FiGameOps *game = fi_game_ops();
    if (game->install_free_roam) {
        game->install_free_roam(game_image);
    }
    /* The Winsock imports are redirected on the first WinRT activation, on a game thread:
       loading ws2_32 here would happen under the loader lock. */
    log_append(world_set ? "FREEROAM: on; the world is [hook] FreeRoamWorld.\r\n"
                                    : "FREEROAM: on; the world comes from the session.\r\n");
}
