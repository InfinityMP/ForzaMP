/* ForzaMP hook, GPL-3.0-or-later (see LICENSE).

   The games the hook knows, by PE identity (OD-206): the types of a game's profile row and the shared helpers that read
   it. The rows are the games' own (src/games/<game>/profile.h, listed by src/games/registry.h); what a game does beyond its
   row is its FiGameOps (src/games/game_ops.h). ExtraOptions.ForzaMP's game-map callback (azimuth_tls.c) selects the row
   once, before anything else runs; nothing selected means the registry's first row.
   Header only: every module, and every test that includes a module's source, gets it as it is. */
#ifndef FI_GAME_PROFILE_H
#define FI_GAME_PROFILE_H

/* A row's id: one of src/games/registry.h's FI_GAME_*. */
typedef unsigned FiGameId;

/* In memory only, and only over its exact original bytes: `patches` from the game's first IXMLHTTPRequest2,
   `azimuth_save_patches` from every session's start (OD-239 8), before the game reads its identity. */
typedef struct {
    unsigned rva;
    unsigned char size;
    unsigned char original[15], replacement[15];
    const char *what;
} FiGamePatch;

/* How a watch row logs. */
enum {
    FI_WATCH_VALUE = 0,        /* the value (bytes 1 to 4), at each change */
    FI_WATCH_NONNULL = 1,      /* a pointer (bytes 8): 1 set, 0 null, at each change */
    FI_WATCH_HEARTBEAT = 2,    /* a counter (bytes 4): 1 while it changed within the last second, 0 when it stopped */
    FI_WATCH_POINTER_ONCE = 3, /* the pointer at `global` itself, in hex, once it is set (offset and bytes unused) */
    FI_WATCH_CHAIN = 4         /* a pointer chain (W16): the value (bytes 1 to 4), at each change; see FiGameWatch */
};

/* Read only, for reverse engineering: a pointer at `global`, then `bytes` at `offset` in what it points to.
   FI_WATCH_CHAIN: `chain_count` (1 to FI_WATCH_CHAIN_MAX) offsets, `offset` unused. Starting from the pointer at `global`,
   each offset but the last is added and the pointer there read (null stops the walk, nothing is logged); the last offset
   addresses the `bytes` that are logged at each change. Other kinds leave chain_count 0. */
enum { FI_WATCH_CHAIN_MAX = 6 };
/* OD-223 (T-1108-M): a row whose value also goes to the launcher as the game's screen, Event 9 (forzamp.h FI_EVENT_SCREEN, detail the
   decimal id 0..255), at each change; a value past 255 or a walk that fails reads FI_WATCH_SCREEN_UNKNOWN (the launcher then knows no
   screen it accepts invites on). For a game whose screen activity.c does not report (FM5). 0: logged only. */
#define FI_WATCH_EVENT_SCREEN 9u
#define FI_WATCH_SCREEN_UNKNOWN 255u
/* OD-224 (T-1108-L): a row whose value also goes to the launcher as the game's lobby kind, Event 10 (forzamp.h FI_EVENT_LOBBY_KIND,
   detail the decimal kind 0..255), at each change: the value of the walk, 0 when the row's global is null (no lobby object), 255 past
   254; a read that faults reports nothing (a transient fault must never read as "left the lobby"). The launcher ends a private
   lobby's seat when the kind leaves its GameDefinition.PrivateLobbyKind (FM5: 5). 0: logged only. */
#define FI_WATCH_EVENT_LOBBY_KIND 10u

/* OD-224: the kind an FI_WATCH_EVENT_LOBBY_KIND row reports: `global_ok` the read of its global succeeded, `object_set` it is not
   null, `read_ok` the walk succeeded with `value`. 1 and `*kind` when there is something to report, 0 when nothing is. Pure, for
   tests. */
static inline int fi_watch_lobby_kind_of(int global_ok, int object_set, int read_ok, unsigned value, unsigned *kind) {
    if (!global_ok) return 0;
    if (!object_set) {
        *kind = 0;
        return 1;
    }
    if (!read_ok) return 0;
    *kind = value < FI_WATCH_SCREEN_UNKNOWN ? value : FI_WATCH_SCREEN_UNKNOWN;
    return 1;
}
typedef struct {
    const char *label;
    unsigned global, offset, bytes, kind;
    unsigned chain_count, chain[FI_WATCH_CHAIN_MAX];
    unsigned event;
} FiGameWatch;

/* OD-223: the screen an FI_WATCH_EVENT_SCREEN row reports from a read: its value when the read succeeded and fits 0..254, else
   FI_WATCH_SCREEN_UNKNOWN. Pure, for tests. */
static inline unsigned fi_watch_screen_of(int read_ok, unsigned value) {
    return read_ok && value < FI_WATCH_SCREEN_UNKNOWN ? value : FI_WATCH_SCREEN_UNKNOWN;
}

/* The chain walk of a FI_WATCH_CHAIN row, with the reader passed in so a test can run it on a fake heap
   (game_patches.h passes memory_read). 1 and the value (little endian, `bytes` wide) when every pointer was readable and set. */
typedef int (*FiWatchReader)(const void *address, void *output, size_t size);
static inline int fi_watch_chain_read(FiWatchReader read, const unsigned char *root, const FiGameWatch *watch,
                                      unsigned long long *value) {
    const unsigned char *at = root;
    *value = 0;
    if (watch->kind != FI_WATCH_CHAIN || !at || !watch->chain_count || watch->chain_count > FI_WATCH_CHAIN_MAX ||
        watch->bytes < 1 || watch->bytes > sizeof(*value)) {
        return 0;
    }
    for (unsigned i = 0; i + 1 < watch->chain_count; ++i) {
        if (!read(at + watch->chain[i], &at, sizeof(at)) || !at) {
            return 0;
        }
    }
    return read(at + watch->chain[watch->chain_count - 1], value, watch->bytes);
}

/* The value a VALUE, NONNULL or CHAIN row logs, from `object` (the pointer read at `global`): VALUE the `bytes` (1 to 4) at
   `offset`; NONNULL 1 when the 8 bytes at `offset` are set; CHAIN the walk's last value (8-byte rows: 1 set, 0 null). 0 when a
   read failed or a chain link was null (nothing logged). A CHAIN row never reads `object + offset`: live FM5 (W16) logged
   the low half of *(CLobby+0) and *(U+0), the objects' vftables (310387240 = 0x1280c9e8, 310543072), when the watch thread fell
   through from the walk to that read. HEARTBEAT and POINTER_ONCE stay the thread's own (they keep state). */
static inline int fi_watch_value(FiWatchReader read, const unsigned char *object, const FiGameWatch *watch, unsigned *value) {
    unsigned long long wide = 0;
    *value = 0;
    if (watch->kind == FI_WATCH_CHAIN) {
        if (!fi_watch_chain_read(read, object, watch, &wide)) return 0;
        *value = watch->bytes > sizeof(*value) ? wide != 0 : (unsigned)wide;
        return 1;
    }
    if (watch->kind == FI_WATCH_NONNULL) {
        if (watch->bytes > sizeof(wide) || !read(object + watch->offset, &wide, watch->bytes)) return 0;
        *value = wide != 0;
        return 1;
    }
    if (watch->kind != FI_WATCH_VALUE || watch->bytes < 1 || watch->bytes > sizeof(*value)) return 0;
    return read(object + watch->offset, value, watch->bytes);
}

/* A game whose main update the hook does not detour has its readiness (the launcher's Event 5) polled from
   these terms: each reads a pointer at `global`, then `bytes` (1 to 8) at `offset`, and compares it with `value`. */
enum { FI_READY_EQ = 0, FI_READY_NE = 1, FI_READY_GE = 2 };
typedef struct {
    unsigned global, offset, bytes, op;
    unsigned long long value;
} FiReadyTerm;

/* The launcher capabilities a game itself may have (Capture{what, 1} at every handshake, launch.c), bit `what` of its row's
   launcher_captures. Capture.what 8 (CR-L40): this hook asks the launcher for a lobby before FREE ROAM ONLINE's
   matchmaking request (FreeRoamNeed/FreeRoamReady). */
#define FI_CAPTURE_FREE_ROAM 8u
/* AC-2: this hook takes Watch (0x25) and sends Observed (0x26); the launcher sends Watch only after it */
#define FI_CAPTURE_WATCH 9u
/* NR-6: this hook sends PlayerParts (0x27) after a Watch with flags bit 1; the launcher sets it only after this */
#define FI_CAPTURE_PARTS 10u
/* NR-5: this hook takes a Watch with flags bit 2 (the per-car speed floor) and then sends Observed layout 2
   (the held speed and the car); the launcher sets that flag only after this */
#define FI_CAPTURE_WATCH_PER_CAR 11u
/* T-L5 (OD-204, WORLDS_OFFICIAL 12.5): this hook takes FollowHost's optional third byte, flags with bit 0 (launch.c
   LAUNCH_FOLLOW_MOVE): an accepted invite's move, which starts the game's matchmaking even when it is already in online free
   roam (follow.c). A launcher sends the flag only after it, and an older launcher ignores an unknown Capture. */
#define FI_CAPTURE_FOLLOW_MOVE 13u
/* W7b (OD-206, CR-S99 4, lobby spec 11.3-11.4, route 1): this hook moves an accepted invite into the host's session by the
   game's Party GameSessionReady (freeroam.c; a row with party_session_ready), 4.0: for the lobby intent's gameSession (the
   game's FiGameOps lobby_intent). */
#define FI_CAPTURE_SESSION_READY 14u

/* W11: the SmartMatch hoppers the hook tells apart (POST momatch.xboxlive.com .../hoppers/<name>, launch.c
   fi_launch_free_roam_request; a ticket's GET .../hoppers/<name>/tickets/<id>, ticket_guard.c fi_ticket_hopper; any case):
   a kind, its name the row's hoppers[kind - 1] (lower case, 0 none). */
enum { FI_HOPPER_FREE_ROAM = 1, FI_HOPPER_CAR_MEET = 2, FI_HOPPER_ROAD_TRIP = 3, FI_HOPPER_KINDS = 3 };

typedef struct {
    FiGameId id;
    char name[4];
    unsigned timestamp, image_size;   /* PE TimeDateStamp and SizeOfImage, as Azimuth maps it */
    const wchar_t *title_section;     /* its section in data\azimuth.ini */
    const wchar_t *car_db;            /* the car database, relative to Mount */
    int private_hopper;               /* constants.custom.hopperId of its private session write */
    const FiGamePatch *patches;
    unsigned patch_count;
    const FiGameWatch *watches;
    unsigned watch_count;
    /* Polled readiness (none: the game's own detour, FH2's game_ready.c, or no readiness at all). Ready while
       every term holds and the 4 bytes at heartbeat_offset of *heartbeat_global changed within the last
       heartbeat_window_ms (fi_ready_heartbeat_fresh). The generation changes with ready and with the two identity pointers. */
    const FiReadyTerm *ready_terms;
    unsigned ready_term_count;
    unsigned heartbeat_global, heartbeat_offset;
    unsigned ready_identity[2];
    unsigned heartbeat_window_ms;
    /* W7b (OD-206, CR-S99 4, lobby spec 11.3-11.4, route 1): the game takes an invite by Party GameSessionReady. The hook keeps
       the delegate the game adds at IPartyStatics slot 16 (freeroam.c), reports Capture 14, and fires it for a lobby move's
       gameSession (the game's FiGameOps lobby_intent). 0: slot 16 is only observed, as for FH2. */
    int party_session_ready;
    /* fm5-10, fm5-11 (W7b, OD-206, lobby spec 11.9): the image RVA of the game's own IAT slot for combase!WindowsCreateString
       (FM5: 0x101bca0, read through 0x140136a80; T3 VERIFIED it holds 0x14017f370 in azimuth.exe, Azimuth's FSH2 layout). The
       hook's own session reference makes its HSTRINGs with the function stored there, so the game frees them with its own
       WindowsDeleteString. 0: none (FH2). */
    unsigned hstring_create_rva;
    /* fm5-12 (W7b): the same for combase!WindowsDeleteString (FM5: 0x101bcf8 verified; it holds Azimuth's delete, 0x14017f460
       in azimuth.exe 1.0.4, which throws on a non-FSH2 string, so only strings the game's create made are passed). 0: none (FH2);
       the hook then falls back to finding the delete next to the create. */
    unsigned hstring_delete_iat_rva;
    /* OD-223 (T-1108-M): the terms (as ready_terms) the game's screen row (FI_WATCH_EVENT_SCREEN) needs besides its walk: while one fails
       Event 9 reports FI_WATCH_SCREEN_UNKNOWN, so the launcher takes no invite there. FM5: its hopper cloud config loaded. */
    const FiReadyTerm *screen_terms;
    unsigned screen_term_count;
    /* OD-239 8 (T-1111-AZIMUTH; owner, 2026-12-04: online always plays the player's main Azimuth save): the rows every session
       writes, online (launch.c launch_go_online, once its ticket checked out) and offline (account.c), whatever the profile's
       mode, before the game may read its identity, so the game opens Azimuth's main save container User_9000000000000 (Azimuth's
       offline XUID, User_%I64X) while its online identity stays the session's everywhere else. All or nothing
       (fi_game_patches_apply). 0: none (every game has one today): the game then plays on its per-XUID container User_<xuid>, logged. */
    const FiGamePatch *azimuth_save_patches;
    unsigned azimuth_save_patch_count;
    /* 4.0 (FH3, the FH3 list W1): the rows written when the image is mapped (fi_runtime_initialize, right after
       azimuth_apply_network, before the game's first instruction), for sites the game reaches before its first request: all or
       nothing (fi_game_patches_apply), and only while the game's requests are meant for the ForzaMP server
       (fi_game_map_rows_wanted). 0: none (FH2, FM5). */
    const FiGamePatch *map_patches;
    unsigned map_patch_count;
    /* The game's own UDP ports (its SecureConsoleSocket and the like), in host order: freeroam.c's game socket is the IPv6
       socket bound to one of them (fi_game_socket_takes). FH2 5100; FH3 5001 and 5000; 0 none known (FM5: any IPv6 bind). */
    unsigned short udp_ports[2];
    /* W7 (FH3, the FH3 list): two services the ForzaMP server cannot give the game itself, answered in the hook.
       fake_rta: Windows.Networking.Sockets.MessageWebSocket is wrapped and the one socket to wss://rta.xboxlive.com/connect is answered
       here (rta.c, rta.h); qos_echo: a UDP echo on 127.0.0.1:3075 answers the game's QoS probes (qos_echo.c). 0: neither (FH2, FM5). */
    int fake_rta, qos_echo;
    /* azimuth_tls.c: a data\azimuth.ini without the title's [<title_section>] folder falls back to [launcher] game_folder (the
       Azimuth launcher's own key, written for FH2 only). 0: no fallback. */
    int launcher_folder;
    /* The launcher capabilities the game has besides the hook's own (FI_CAPTURE_* bits, sent in Capture.what order). */
    unsigned launcher_captures;
    /* W11: its hoppers' names by kind (FI_HOPPER_*): FREE ROAM ONLINE's, a car meet's and an online Road Trip's. */
    const wchar_t *hoppers[FI_HOPPER_KINDS];
    /* W11: the log ExtraOptions writes for this game next to azimuth.exe (eo_detect.c's "installed but not active" says
       to read it). */
    const wchar_t *eo_log_name;
    /* The in-game overlay of an Infinity Launcher start (docs/contracts/MOD_OVERLAY.md, the C# InviteRules): the game's name as
       the page and the toasts write it, and the lobby kinds (FI_LOBBY_*) a player can invite friends into. A game with
       FI_LOBBY_PRIVATE has private lobbies: the page offers Join with a PIN and shows a private lobby's PIN. */
    const char *display_name;
    unsigned invite_lobbies;
} FiGameProfile;
#define FI_LOBBY_OPEN 1u
#define FI_LOBBY_PRIVATE 2u

#include "../games/registry.h"

/* 4.0: whether the selected game's map rows go in (game_patches.h game_map_patches): the game's requests are meant for the
   ForzaMP server. `proxy_mode` NetMode=Proxy with the network layer written (azimuth_apply_network turns it off for NetMode=Off,
   Play offline and a layer it could not write); then either a server is set ([hook] Server) or this is a launcher start
   (fi_launch_protocol(): a 4.0 start with the launcher's data\forzamp\forzamp.toml, whose server only comes with the seat answer,
   after the image is mapped). Until a seat is live the hook forwards nothing (net.c), so the cleartext reaches no one but our
   server. Pure, for tests. */
static inline int fi_game_map_rows_wanted(int proxy_mode, int server_set, int launch_protocol) {
    return proxy_mode && (server_set || launch_protocol);
}

/* 4.0: `port` (host order) is one of `game`'s own UDP ports. 0 for port 0 and for a game with none. Pure, for tests. */
static inline int fi_game_udp_port(const FiGameProfile *game, unsigned port) {
    return port && (port == game->udp_ports[0] || port == game->udp_ports[1]);
}

/* 4.0 (freeroam.c fr_bind): an IPv6 socket just bound becomes the game socket when it is on one of the game's ports, or when the
   current one is not (a game with no ports: every bind, as before). `on_port` the new socket's, `current_on_port` the current
   game socket's (0 for none). Pure, for tests. */
static inline int fi_game_socket_takes(int on_port, int current_on_port) {
    return on_port || !current_on_port;
}

/* OD-239 8 (owner, 2026-12-04): the rows every session writes for Azimuth's main save, whatever the profile's mode: the game's
   azimuth_save_patches; none (0) for a game that has none yet. Pure, for tests. */
static inline unsigned fi_game_azimuth_save_rows(const FiGameProfile *game, const FiGamePatch **rows) {
    *rows = game->azimuth_save_patch_count ? game->azimuth_save_patches : 0;
    return *rows ? game->azimuth_save_patch_count : 0;
}

/* Writes `size` bytes at `address` (game_patches.h: VirtualProtect, copy, instruction cache flush). 1 when written. */
typedef int (*FiPatchWriter)(unsigned char *address, const unsigned char *bytes, size_t size);

/* `rows` over `image`, all or nothing: every row is read and compared with its original bytes first, and one that is unreadable,
   malformed or not its original writes nothing at all (0, *failed its index). Then each row's replacement is written (1; -1 when a
   write failed, *failed its index). Pure, for tests (game_patches.h passes memory_read and game_patch_write). */
static inline int fi_game_patches_apply(FiWatchReader read, FiPatchWriter write, unsigned char *image, const FiGamePatch *rows,
                                        unsigned count, unsigned *failed) {
    *failed = 0;
    for (unsigned i = 0; i < count; ++i) {
        unsigned char current[sizeof(rows[i].original)];
        int same = rows[i].size > 0 && rows[i].size <= sizeof(current) && read(image + rows[i].rva, current, rows[i].size);
        for (unsigned j = 0; same && j < rows[i].size; ++j) same = current[j] == rows[i].original[j];
        if (!same) {
            *failed = i;
            return 0;
        }
    }
    for (unsigned i = 0; i < count; ++i) {
        if (!write(image + rows[i].rva, rows[i].replacement, rows[i].size)) {
            *failed = i;
            return -1;
        }
    }
    return 1;
}

/* OD-223: what the game's screen row reports, the walk's value `value` (`read_ok` when it succeeded) gated by the profile's
   screen_terms read from `image` with `read`: FI_WATCH_SCREEN_UNKNOWN unless the walk succeeded, fits 0..254 and every term holds. Pure,
   for tests (game_patches.h passes memory_read). */
static inline unsigned fi_watch_screen_gated(FiWatchReader read, const unsigned char *image, const FiGameProfile *game, int read_ok,
                                             unsigned value) {
    for (unsigned i = 0; read_ok && i < game->screen_term_count; ++i) {
        const FiReadyTerm *term = &game->screen_terms[i];
        const unsigned char *object = 0;
        unsigned long long seen = 0;
        read_ok = term->bytes <= sizeof(seen) && read(image + term->global, &object, sizeof(object)) && object &&
                  read(object + term->offset, &seen, term->bytes) &&
                  (term->op == FI_READY_EQ ? seen == term->value : term->op == FI_READY_NE ? seen != term->value : seen >= term->value);
    }
    return fi_watch_screen_of(read_ok, value);
}

/* The polled heartbeat's term (game_patches.h game_ready_thread): it changed at `beat_at` (0: never seen change) and is
   fresh while no more than `window_ms` have passed since. Pure, for tests. */
static inline int fi_ready_heartbeat_fresh(unsigned long long beat_at, unsigned long long now, unsigned window_ms) {
    return beat_at && now >= beat_at && now - beat_at <= window_ms;
}

__declspec(selectany) const FiGameProfile *volatile fi_game_selected;
__declspec(selectany) unsigned char *volatile fi_game_selected_image;

static inline const FiGameProfile *fi_game_profile_lookup(unsigned timestamp, unsigned image_size) {
    for (unsigned i = 0; i < sizeof(fi_game_profiles) / sizeof(*fi_game_profiles); ++i) {
        if (fi_game_profiles[i].timestamp == timestamp && fi_game_profiles[i].image_size == image_size) {
            return &fi_game_profiles[i];
        }
    }
    return 0;
}

static inline const FiGameProfile *fi_game_profile(void) {
    const FiGameProfile *selected = fi_game_selected;
    return selected ? selected : fi_game_profiles; /* the registry's first row: the default game */
}

/* A JSON integer at `p`: optional '-', at most 6 digits, after optional white space. */
static inline int fi_hopper_parse(const unsigned char *p, const unsigned char *end, int *value) {
    while (p < end && (*p == ' ' || *p == '\t' || *p == '\r' || *p == '\n')) ++p;
    int negative = p < end && *p == '-', number = 0;
    unsigned digits = 0;
    if (negative) ++p;
    for (; p < end && *p >= '0' && *p <= '9' && digits < 6; ++p, ++digits) number = number * 10 + (*p - '0');
    if (!digits || (p < end && *p >= '0' && *p <= '9')) return 0;
    *value = negative ? -number : number;
    return 1;
}
#endif
