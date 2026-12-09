#include "../test_declarations.h"
#include "../../../src/forzamp/runtime.c"
/* tests/game_parity_test.c (W8): the game this hook runs as, as azimuth_tls.c fi_eo_game_mapped selects it: row `index` of the
   profiles (-1: none selected, the default). Its name ("" past the last row). */
__declspec(dllexport) const char *Fh2TestSelectGame(int index) {
    if (index >= (int)ARRAY_COUNT(fi_game_profiles)) return "";
    fi_game_selected = index < 0 ? 0 : &fi_game_profiles[index];
    return fi_game_profile()->name;
}

static void test_plan_line(char *out, unsigned cap, const char *name, int on) {
    size_t n = text_length(out), k = text_length(name);
    if (n + k + 4 > cap) return;
    memory_copy(out + n, name, k);
    out[n + k] = '=';
    out[n + k + 1] = on ? '1' : '0';
    out[n + k + 2] = '\n';
    out[n + k + 3] = 0;
}

/* tests/game_parity_test.c (W11): one text value of the selected game's row, "row.<name>=<value>" (the golden's
   <game>.plan.row.<name> lines; a null value is ""). */
static inline void test_plan_text(char *out, unsigned cap, const char *name, const char *value) {
    if (!value) value = "";
    size_t n = text_length(out), k = text_length(name), v = text_length(value);
    if (n + 4 + k + 1 + v + 2 > cap) return;
    memory_copy(out + n, "row.", 4);
    memory_copy(out + n + 4, name, k);
    out[n + 4 + k] = '=';
    memory_copy(out + n + 4 + k + 1, value, v);
    out[n + 4 + k + 1 + v] = '\n';
    out[n + 4 + k + 1 + v + 1] = 0;
}

/* The same for a wide value, as ASCII ('?' past it; cut at 255 characters). */
static inline void test_plan_wide(char *out, unsigned cap, const char *name, const wchar_t *value) {
    char ascii[256];
    size_t i = 0;
    for (; value && value[i] && i + 1 < sizeof(ascii); ++i) ascii[i] = value[i] < 128 ? (char)value[i] : '?';
    ascii[i] = 0;
    test_plan_text(out, cap, name, ascii);
}

/* tests/game_parity_test.c (W8): what the start, the network and the launcher link do for the selected game, one
   "<step>=<0|1>" line per decision the shared code makes for it. */
__declspec(dllexport) void Fh2TestStartupPlan(char *out, unsigned cap) {
    const FiGameOps *game = fi_game_ops();
    out[0] = 0;
    /* runtime.c */
    test_plan_line(out, cap, "runtime.after_extraoptions", game->after_extraoptions != 0);
    test_plan_line(out, cap, "runtime.livery_compatibility", game->livery_compatibility != 0);
    test_plan_line(out, cap, "runtime.game_modules", game->install_modules != 0);
    /* freeroam.c: the free roam patches, car meets and follow */
    test_plan_line(out, cap, "freeroam.game_patches", game->install_free_roam != 0);
    test_plan_line(out, cap, "freeroam.party_session_ready", fi_game_profile()->party_session_ready != 0);
    /* net.c: liveries */
    test_plan_line(out, cap, "net.livery_route", game->livery_request != 0);
    test_plan_line(out, cap, "net.progress_hold", game->profile_sync_held != 0);
    test_plan_line(out, cap, "net.livery_reply", game->livery_answer != 0);
    /* launch.c: the lobby intents the game's own follow carries out */
    test_plan_line(out, cap, "launch.follow_intents", game->lobby_intent != 0);
    /* azimuth_tls.c: data\azimuth.ini [launcher] game_folder when the title has no folder */
    test_plan_line(out, cap, "azimuth.launcher_game_folder", fi_game_profile()->launcher_folder != 0);
    /* W7: the fake RTA websocket and the QoS echo */
    test_plan_line(out, cap, "rta.fake", fi_game_profile()->fake_rta != 0);
    test_plan_line(out, cap, "qos.echo", fi_game_profile()->qos_echo != 0);
    /* data rows */
    test_plan_line(out, cap, "rows.map_patches", fi_game_profile()->map_patch_count != 0);
    test_plan_line(out, cap, "rows.azimuth_save", fi_game_profile()->azimuth_save_patch_count != 0);
    test_plan_line(out, cap, "rows.first_request_patches", fi_game_profile()->patch_count != 0);
    test_plan_line(out, cap, "rows.watches", fi_game_profile()->watch_count != 0);
    test_plan_line(out, cap, "rows.polled_ready", fi_game_profile()->ready_term_count != 0);
    /* W11: the hopper kind (FI_HOPPER_*, 0 none) launch.c's matchmaking ask and ticket_guard.c's ticket read take from the same
       URLs */
    static const struct {
        const char *label;
        const wchar_t *request, *ticket;
    } hoppers[] = {
        {"hopper.FreeRoam_qos", L"https://momatch.xboxlive.com/serviceconfigs/s/hoppers/FreeRoam_qos",
         L"https://momatch.xboxlive.com/serviceconfigs/s/hoppers/FreeRoam_qos/tickets/t"},
        {"hopper.CarMeet_qos", L"https://momatch.xboxlive.com/serviceconfigs/s/hoppers/CarMeet_qos",
         L"https://momatch.xboxlive.com/serviceconfigs/s/hoppers/CarMeet_qos/tickets/t"},
        {"hopper.RoadTrip_qos", L"https://momatch.xboxlive.com/serviceconfigs/s/hoppers/RoadTrip_qos",
         L"https://momatch.xboxlive.com/serviceconfigs/s/hoppers/RoadTrip_qos/tickets/t"},
        {"hopper.Race_qos", L"https://momatch.xboxlive.com/serviceconfigs/s/hoppers/Race_qos",
         L"https://momatch.xboxlive.com/serviceconfigs/s/hoppers/Race_qos/tickets/t"},
    };
    {
        char names[64];
        size_t n = 0;
        for (unsigned kind = FI_HOPPER_FREE_ROAM; kind <= FI_HOPPER_KINDS; ++kind) {
            const wchar_t *name = fi_game_profile()->hoppers[kind - 1];
            if (kind > FI_HOPPER_FREE_ROAM && n + 1 < sizeof(names)) names[n++] = ',';
            for (size_t i = 0; name && name[i] && n + 1 < sizeof(names); ++i) names[n++] = (char)name[i];
        }
        names[n] = 0;
        test_plan_text(out, cap, "hoppers", names);
    }
    /* W11: the ExtraOptions log eo_detect.c's "installed but not active" names */
    test_plan_wide(out, cap, "eo_log_name", fi_game_profile()->eo_log_name);
    for (unsigned i = 0; i < ARRAY_COUNT(hoppers); ++i) {
        /* "<label>=request <kind>, ticket <kind>" */
        char text[] = "request 0, ticket 0";
        text[8] = (char)('0' + fi_launch_free_roam_request(L"POST", hoppers[i].request));
        text[18] = (char)('0' + fi_ticket_hopper(L"GET", hoppers[i].ticket));
        size_t used = text_length(out), k = text_length(hoppers[i].label), m = sizeof(text) - 1;
        if (used + k + 1 + m + 2 > cap) break;
        memory_copy(out + used, hoppers[i].label, k);
        out[used + k] = '=';
        memory_copy(out + used + k + 1, text, m);
        out[used + k + 1 + m] = '\n';
        out[used + k + 1 + m + 1] = 0;
    }
}
/* tests/game_patch_test.c: every write the hook makes at start, on images the test mapped
   itself (no settings, no threads, no network). Bit i set: step i reported success. */
__declspec(dllexport) unsigned Fh2TestApplyHost(void *host) {
    unsigned done = 0;
    done |= (Fh2TestAzimuthPlacementTextures(host) > 0) << 0;
    done |= (fi_test_net_host(host) > 0) << 1;
    done |= (fi_test_account_host(host) == 4) << 2;
    return done;
}

__declspec(dllexport) unsigned Fh2TestApplyGame(void *game) {
    unsigned char *image = game;
    unsigned done = 0;
    done |= (fi_test_expansions_game(image) > 0) << 0;
    azimuth_apply_events(image);
    azimuth_apply_economy_probe(image);
    azimuth_apply_no_game_clips(image);
    done |= (fi_test_freeroam_game(image) > 0) << 1;
    done |= (fi_test_carstate_game(image) > 0) << 2;
    done |= (fi_test_game_ready_install(image) > 0) << 3;
    fi_livery_apply(image);
    done |= (fi_livery_remote_ready() > 0) << 4;
    done |= (fi_livery_share_install(image) == 3) << 5;
    return done;
}
