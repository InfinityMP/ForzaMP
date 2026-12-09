/* ForzaMP hook, GPL-3.0-or-later (see LICENSE).

   Host test for src/games/fh2/watch.c (AC-2), built for Windows by tests/watch_test.py and run there or
   under wine. Synthetic world datagrams (a NerdCore header, then a relayed CarPredictionFull: owner
   peer index, position, velocity, universe, the sender's timestamp) and synthetic watch rosters stand
   in for the world server; the receive clock is the test's. The same cases as ForzaMP.Core.Tests'
   AntiCheatWatchTests on PeerWatch, with WatchRules v1 as the server serves it (speed over 480 km/h
   for 4000 ms, climb over 170 km/h for 4000 ms, jump 250 m). Checked: nothing without rules; a steady
   run over the limit past its sustain is one speed report when it ends, a shorter one none; a teleport
   is a jump only; a universe change, a gap, an event start (a starting grid) and clocks or a velocity
   that disagree are never counted; a climb; the clock ratio once; a car without a roster XUID (or with
   this player's own) is never measured; the roster's golden vectors (MATCHMAKING_API 5e: 0, 1, 2, 3 and
   12 entries, every padding remainder) and the refusal of a wrong version or length; a clear and a stop end episodes in flight; the test-only
   forced episode; malformed rules refused; foreign, short or inconsistent datagrams ignored. NR-5 (WatchRules
   v1 as amended: 451 km/h and 150 km/h for 3000 ms, jump 200 m, per-car floor 311.3 km/h, flags bit 2):
   speed is measured against the floor (an episode at 350 km/h, which the flat limit never sees), the held
   speed on a plateau, a spike and a sawtooth, the car ordinal from the peer's own player object (or none),
   Observed layout 2, the forced episode held throughout, malformed per-car rules refused.
   AntiCheatWatchTests runs the same cases on PeerWatch. */
#include <windows.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static ULONGLONG test_now = 1000000;
static ULONGLONG test_tick(void) { return test_now; }
#define GetTickCount64 test_tick

#include "../src/games/fh2/watch.c"

static char test_log[1 << 18];
void log_append(const char *message) {
    if (strlen(test_log) + strlen(message) + 1 < sizeof(test_log)) strcat(test_log, message);
}
void memory_copy(void *destination, const void *source, size_t size) { memmove(destination, source, size); }
int float_is_finite(float value) { return value == value && value - value == 0.0f; }
#define OWN_XUID 0x00090000000000ffull
#define OTHER_XUID 0x0009000012345678ull
unsigned long long azimuth_account_xuid_value(void) { return OWN_XUID; }

typedef struct {
    unsigned long long xuid;
    unsigned kind, value, sustain, version, peer;
    int per_car;
    unsigned held, car;
} Report;
static Report reports[64];
static int report_count;
static int test_live = 1;
int fi_launch_peer_observation(unsigned long long xuid, unsigned kind, unsigned value, unsigned sustain_ms, unsigned rules_version,
                               unsigned peer_index, int per_car, unsigned held, unsigned car) {
    if (!test_live) return 0;
    if (report_count < 64) reports[report_count] = (Report){xuid, kind, value, sustain_ms, rules_version, peer_index, per_car, held, car};
    ++report_count;
    return 1;
}

typedef struct {
    unsigned long long xuid;
    unsigned peer, flags, model, parts[43];
} PartsSent;
static PartsSent parts_sent[16];
static int parts_count;
int fi_launch_player_parts(unsigned long long xuid, unsigned peer_index, unsigned flags, unsigned model, const unsigned *parts) {
    if (!test_live) return 0;
    if (parts_count < 16) {
        parts_sent[parts_count].xuid = xuid;
        parts_sent[parts_count].peer = peer_index;
        parts_sent[parts_count].flags = flags;
        parts_sent[parts_count].model = model;
        memcpy(parts_sent[parts_count].parts, parts, sizeof(parts_sent[0].parts));
    }
    ++parts_count;
    return 1;
}

static int failures;
static void check(int ok, const char *what) {
    printf("  %-86s %s\n", what, ok ? "ok" : "FAIL");
    failures += !ok;
}

/* ------------------------------------------------------------------ synthetic datagrams */

typedef struct {
    unsigned char b[256];
    size_t bits;
} Bits;
static void put(Bits *w, unsigned long long value, unsigned width) {
    for (unsigned i = 0; i < width; ++i, ++w->bits) {
        if ((value >> i) & 1u) w->b[w->bits >> 3] |= (unsigned char)(1u << (w->bits & 7u));
    }
}
static unsigned f32(float f) {
    unsigned u;
    memcpy(&u, &f, 4);
    return u;
}
static unsigned short s16(double metres_per_second) {
    double units = metres_per_second / (200.0 / 32767.0);
    return (unsigned short)(short)(units < 0 ? units - 0.5 : units + 0.5);
}

/* A world datagram whose first message is the car prediction of peer `owner`. handle: 1 relayed, 0 own. */
static size_t car_datagram(unsigned char *out, unsigned owner, float x, float y, float z, double vx, double vy, double vz,
                           unsigned universe, unsigned stamp, int relayed) {
    Bits w;
    memset(&w, 0, sizeof(w));
    put(&w, 15, 7);
    put(&w, 0, 1);
    put(&w, relayed ? 1 : 0, 1);
    put(&w, 3, 7);
    if (relayed) put(&w, owner, 8);
    size_t start = w.bits;
    put(&w, f32(x), 32);
    put(&w, f32(y), 32);
    put(&w, f32(z), 32);
    put(&w, s16(vx), 16);
    put(&w, s16(vy), 16);
    put(&w, s16(vz), 16);
    w.bits = start + 395;
    put(&w, universe, 5);
    w.bits = start + 678;
    put(&w, stamp, 32);
    size_t size = 11 + (w.bits + 7) / 8;
    memset(out, 0, 11);
    out[0] = out[1] = 0xff;
    out[8] = 1;
    out[9] = (unsigned char)size;
    out[10] = (unsigned char)(size >> 8);
    memcpy(out + 11, w.b, size - 11);
    return size;
}

static size_t grid_datagram(unsigned char *out) {
    Bits w;
    memset(&w, 0, sizeof(w));
    put(&w, 39, 7); /* MsgStartingGrid: the event's key, then the cars (not read) */
    put(&w, 0, 4 + 4);
    size_t size = 11 + (w.bits + 7) / 8;
    memset(out, 0, 11);
    out[8] = 1;
    out[9] = (unsigned char)size;
    memcpy(out + 11, w.b, size - 11);
    return size;
}

/* NR-6: object messages (7 create, 8 update) carrying player-object (router 1) writes */
typedef struct {
    unsigned char b[1024];
    size_t bits;
} Big;
static void bput(Big *w, unsigned long long value, unsigned width) {
    for (unsigned i = 0; i < width; ++i, ++w->bits) {
        if ((value >> i) & 1u) w->b[w->bits >> 3] |= (unsigned char)(1u << (w->bits & 7u));
    }
}
static void object_message(Big *w, int create, unsigned router, int relayed, unsigned owner, const Big *payload) {
    bput(w, create ? 7 : 8, 7);
    bput(w, router, 4);
    bput(w, 0, 1);
    bput(w, relayed ? 1 : 0, 1);
    bput(w, 2, 7); /* routers 1-3: a 7-bit id, no type */
    if (relayed) bput(w, owner, 8);
    bput(w, 5, 8);
    bput(w, payload->bits, 14);
    for (size_t i = 0; i < payload->bits; ++i) bput(w, (payload->b[i >> 3] >> (i & 7u)) & 1u, 1);
}
static size_t object_datagram(unsigned char *out, const Big *w, unsigned count) {
    size_t size = 11 + (w->bits + 7) / 8;
    memset(out, 0, 11);
    out[8] = (unsigned char)count;
    out[9] = (unsigned char)size;
    out[10] = (unsigned char)(size >> 8);
    memcpy(out + 11, w->b, size - 11);
    return size;
}
static unsigned test_parts[43];
/* A full car-choice write (map): every PlayerChoices variable 81-107 in order, each value its
   own index (103 the model, 107 the part rows); with `tail`, then 121 GearRatios (9 x f32) and 161.
   PartsWatchTests.ChoiceWrite builds the same bits. */
static void choice_write(Big *p, unsigned model, int tail) {
    static const unsigned extra[2] = {121, 161};
    memset(p, 0, sizeof(*p));
    for (unsigned k = 0; k < 27u + (tail ? 2u : 0u); ++k) {
        unsigned index = k < 27u ? 81u + k : extra[k - 27u];
        int width = wt_player_width(index);
        bput(p, index, 8);
        if (index == 103) bput(p, model, 32);
        else if (index == 107) for (unsigned i = 0; i < 43; ++i) bput(p, test_parts[i], 32);
        else if (index == 121) for (unsigned i = 0; i < 9; ++i) bput(p, 121, 32);
        else bput(p, width == 64 ? index : index & ((1ull << width) - 1u), (unsigned)width);
    }
}
static void parts_payload(Big *p, unsigned model) { choice_write(p, model, 0); }
static size_t player_datagram(unsigned char *out, int create, unsigned owner, unsigned model, int relayed) {
    Big p, w;
    parts_payload(&p, model);
    memset(&w, 0, sizeof(w));
    object_message(&w, create, 1, relayed, owner, &p);
    return object_datagram(out, &w, 1);
}

static size_t parse_hex(const char *hex, unsigned char *out) {
    size_t n = 0;
    for (; hex[0] && hex[1]; hex += 2) {
        unsigned v;
        if (sscanf(hex, "%2x", &v) != 1) break;
        out[n++] = (unsigned char)v;
    }
    return n;
}

static void roster(const unsigned *index, const unsigned long long *xuid, unsigned count) {
    unsigned char d[160];
    memset(d, 0, sizeof(d));
    unsigned value = 2 + 9 * count, padded = (value + 3) & ~3u, n = 24 + padded;
    d[0] = 0x3e, d[1] = 0x95, d[2] = (unsigned char)((n - 20) >> 8), d[3] = (unsigned char)(n - 20);
    d[4] = 0x21, d[5] = 0x12, d[6] = 0xa4, d[7] = 0x42;
    d[20] = 0xc0, d[21] = 0xf7, d[22] = 0, d[23] = (unsigned char)value;
    d[24] = 1, d[25] = (unsigned char)count;
    for (unsigned i = 0; i < count; ++i) {
        d[26 + 9 * i] = (unsigned char)index[i];
        for (int k = 0; k < 8; ++k) d[27 + 9 * i + k] = (unsigned char)(xuid[i] >> (56 - 8 * k));
    }
    fi_watch_roster(d, (int)n);
}

/* WatchRules v1: AntiCheatWatchTests.GoldenWatchV1's payload */
static const unsigned char rules_v1[26] = {1, 0, 1, 0, 0, 0, 0x00, 0x53, 0x07, 0, 0xa0, 0x0f, 0, 0,
                                           0x10, 0x98, 0x02, 0, 0xa0, 0x0f, 0, 0, 0x90, 0xd0, 0x03, 0};

/* ------------------------------------------------------------------ a driven car */

static double car_x, car_y, sender_ms;
static unsigned car_universe;

/* `kmh` horizontal and `up_kmh` upward for `ms`, 20 samples a second; the sender's clock runs `rate`
   times the receiver's; the velocity field says `velocity_kmh` (< 0: the true speed). */
static void drive(unsigned peer, double kmh, unsigned ms, double up_kmh, double rate, double velocity_kmh) {
    unsigned char d[256];
    for (unsigned t = 0; t < ms; t += 50) {
        test_now += 50;
        sender_ms += 50.0 * rate;
        car_x += kmh / 3.6 * 0.05;
        car_y += up_kmh / 3.6 * 0.05;
        double v = (velocity_kmh < 0 ? kmh : velocity_kmh) / 3.6;
        size_t n = car_datagram(d, peer, (float)car_x, (float)car_y, 0.0f, v, up_kmh / 3.6, 0.0, car_universe, (unsigned)(long long)sender_ms, 1);
        fi_watch_datagram(d, n);
    }
}
static void run(double kmh, unsigned ms) { drive(2, kmh, ms, 0, 1.0, -1); }

static void fresh(void) {
    car_x = car_y = 0;
    sender_ms = 100000;
    car_universe = 0;
    test_now += 10000;
    test_log[0] = 0;
    check(fi_watch_rules(rules_v1, sizeof(rules_v1)) == 1, "the rules are taken");
    report_count = 0;
}

int main(void) {
    unsigned peers[3] = {2, 4, 5};
    unsigned long long xuids[3] = {OTHER_XUID, 0, OWN_XUID};
    printf("watch.c (AC-2)\n");

    /* without rules nothing is measured */
    roster(peers, xuids, 1);
    run(520, 6000);
    run(100, 3000);
    check(report_count == 0 && !strstr(test_log, "episode"), "no rules: nothing measured, nothing reported");

    /* a steady run over the limit past its sustain: one speed report, when it ends */
    fresh();
    check(strstr(test_log, "WATCH: on, rules version 1: speed over 480 km/h for 4000 ms, climb over 170 km/h for 4000 ms, jump 250 m (log only).") != 0,
          "the rules are logged");
    run(100, 1000);
    run(520, 5000);
    check(report_count == 0, "nothing reported while the episode lasts");
    run(100, 3000);
    check(report_count == 1 && reports[0].kind == 1 && reports[0].xuid == OTHER_XUID && reports[0].version == 1 && reports[0].peer == 2,
          "one speed report about peer 2 (its roster XUID), rules version 1");
    check(report_count == 1 && reports[0].value > 480000 && reports[0].value <= 520500, "its value: the peak km/h x 1000, over 480");
    check(report_count == 1 && reports[0].sustain >= 4000 && reports[0].sustain <= 5000, "its sustain: the longest run over the limit, ms");
    check(strstr(test_log, "WATCH: peer 2: units check: velocity 100 km/h horizontal") != 0, "one units line for the session");
    check(strstr(test_log, "speed episode starts") && strstr(test_log, ": reported\r\n"), "the episode's start and end are logged");
    check(!strstr(test_log, "2535") && !strstr(test_log, "9000012345678"), "no XUID in the log");

    /* shorter than the sustain: logged, not reported */
    fresh();
    run(100, 1000);
    run(520, 3000);
    run(100, 3000);
    check(report_count == 0 && strstr(test_log, "under the rule, not reported"), "a 3 s run is under the 4000 ms rule: not reported");

    /* a teleport: a jump only */
    fresh();
    run(100, 2000);
    car_x += 300;
    run(100, 3000);
    check(report_count == 1 && reports[0].kind == 3 && reports[0].value >= 299000 && reports[0].value <= 302000 && !reports[0].sustain,
          "a 300 m move in one sample is one jump (mm, no sustain) and never a speed");

    /* a universe change breaks the run */
    fresh();
    run(100, 1000);
    run(520, 2500);
    car_universe = 3;
    run(520, 2500);
    run(100, 3000);
    check(report_count == 0 && strstr(test_log, "universe 0 -> 3; excluded"), "a universe change is excluded: 2.5 s + 2.5 s never count");

    /* a gap: the first sample after it starts over */
    fresh();
    run(520, 3000);
    test_now += 2000;
    sender_ms += 2000;
    run(520, 3500);
    run(100, 3000);
    check(report_count == 0 && strstr(test_log, "first sample after"), "a car reappearing after 2 s starts over");

    /* an event start (a starting grid first in a datagram) restarts every car */
    fresh();
    run(520, 3000);
    {
        unsigned char d[64];
        fi_watch_datagram(d, grid_datagram(d));
    }
    run(520, 3000);
    run(100, 3000);
    check(report_count == 0 && strstr(test_log, "WATCH: a starting grid: every car's measurement restarts; excluded."),
          "a starting grid is an event start: excluded");

    /* clocks that disagree */
    fresh();
    run(100, 1000);
    drive(2, 520, 6000, 0, 1.2, -1);
    drive(2, 100, 3000, 0, 1.2, -1);
    check(report_count == 0, "the sender's clock 20 % fast (433 km/h on it): never counted");
    fresh();
    run(100, 1000);
    drive(2, 400, 6000, 0, 0.8, 400);
    drive(2, 100, 3000, 0, 0.8, -1);
    check(report_count == 0, "the sender's clock slow (500 km/h on it, 400 on the receiver's): never counted");

    /* the velocity field alone, or positions alone */
    fresh();
    run(100, 1000);
    drive(2, 300, 6000, 0, 1.0, 700);
    run(100, 3000);
    check(report_count == 0, "a forged velocity (700 km/h) over positions at 300 km/h: never counted");
    fresh();
    run(100, 1000);
    drive(2, 520, 6000, 0, 1.0, 300);
    run(100, 3000);
    check(report_count == 0, "positions at 520 km/h with a velocity of 300: never counted");

    /* a climb */
    fresh();
    run(100, 1000);
    drive(2, 50, 5000, 200, 1.0, -1);
    run(100, 3000);
    check(report_count == 1 && reports[0].kind == 2 && reports[0].value > 170000 && reports[0].value <= 200500 && reports[0].sustain >= 4000,
          "200 km/h upward for 5 s: one climb report");

    /* the clock ratio, once */
    fresh();
    drive(2, 100, 31000, 0, 1.25, -1);
    drive(2, 100, 31000, 0, 1.25, -1);
    check(report_count == 1 && reports[0].kind == 4 && reports[0].value >= 1240 && reports[0].value <= 1260 && !reports[0].sustain,
          "the clock ratio x 1000 once after 30 s (1.25)");

    /* no XUID: measured, never reported; this player's own XUID never enters the roster */
    roster(peers, xuids, 3);
    fresh();
    car_x = 0;
    drive(4, 100, 1000, 0, 1.0, -1);
    drive(4, 520, 5000, 0, 1.0, -1);
    drive(4, 100, 3000, 0, 1.0, -1);
    check(report_count == 0 && !strstr(test_log, "WATCH: peer 4"), "a peer missing from the roster is not measured");
    fresh();
    drive(5, 100, 1000, 0, 1.0, -1);
    drive(5, 520, 5000, 0, 1.0, -1);
    drive(5, 100, 3000, 0, 1.0, -1);
    check(report_count == 0 && !strstr(test_log, "WATCH: peer 5"), "this player's own XUID is never in the roster: not measured");
    check(wt_roster_count == 1, "the roster keeps only the other player with an XUID");

    /* the roster's golden vectors (ForzaMP.Core.Tests RelayEngineTests.GoldenRoster*) and refusals */
    {
        static const char *head = "2112a442000000000000000000000000";
        char hex[512];
        unsigned char d[260];
        snprintf(hex, sizeof(hex), "3e950008%sc0f7000201000000", head);
        check(parse_hex(hex, d) == 28 && (fi_watch_roster(d, 28), wt_roster_count == 0), "golden: 0 entries (2 padding bytes)");
        snprintf(hex, sizeof(hex), "3e950010%sc0f7000b010102000900001234567800", head);
        check(parse_hex(hex, d) == 36 && (fi_watch_roster(d, 36), wt_roster_count == 1 && wt_roster_index[0] == 2 && wt_roster_xuid[0] == OTHER_XUID),
              "golden: 1 entry (1 padding byte)");
        snprintf(hex, sizeof(hex), "3e950018%sc0f700140102020009000012345678030009000012345679", head);
        check(parse_hex(hex, d) == 44 && (fi_watch_roster(d, 44), wt_roster_count == 2 && wt_roster_xuid[1] == OTHER_XUID + 1),
              "golden: 2 entries (no padding)");
        snprintf(hex, sizeof(hex), "3e950024%sc0f7001d010302000900001234567803000900001234567904000900001234567a000000", head);
        check(parse_hex(hex, d) == 56 && (fi_watch_roster(d, 56), wt_roster_count == 3 && wt_roster_index[2] == 4),
              "golden: 3 entries (3 padding bytes)");
        snprintf(hex, sizeof(hex), "3e950074%sc0f7006e010c%s0000", head,
                 "0100090000000000010200090000000000020300090000000000030400090000000000040500090000000000050600090000000000060700"
                 "090000000000070800090000000000080900090000000000090a000900000000000a0b000900000000000b0c000900000000000c");
        check(parse_hex(hex, d) == 136 && (fi_watch_roster(d, 136), wt_roster_count == 12 && wt_roster_xuid[11] == 0x000900000000000cull),
              "golden: 12 entries (2 padding bytes)");
        /* refused: the roster in hand (12 entries) stays */
        snprintf(hex, sizeof(hex), "3e950010%sc0f7000b020102000900001234567800", head);
        check(parse_hex(hex, d) == 36 && (fi_watch_roster(d, 36), wt_roster_count == 12), "a wrong version is refused");
        snprintf(hex, sizeof(hex), "3e950010%sc0f7000b010202000900001234567800", head);
        check(parse_hex(hex, d) == 36 && (fi_watch_roster(d, 36), wt_roster_count == 12), "a count that does not fit its length is refused");
        snprintf(hex, sizeof(hex), "3e950010%sc0f7000c010102000900001234567800", head);
        check(parse_hex(hex, d) == 36 && (fi_watch_roster(d, 36), wt_roster_count == 12), "a wrong attribute length is refused");
        snprintf(hex, sizeof(hex), "3e950010%sc0f5000b010102000900001234567800", head);
        check(parse_hex(hex, d) == 36 && (fi_watch_roster(d, 36), wt_roster_count == 12), "another attribute (0xC0F5) is not a roster");
        roster(peers, xuids, 1);
        check(wt_roster_count == 1, "a good roster replaces it");
    }

    /* a clear ends an episode in flight (reported), then nothing more */
    fresh();
    run(100, 500);
    run(520, 5000);
    {
        unsigned char clear[26] = {1};
        check(fi_watch_rules(clear, sizeof(clear)) == 1, "the clear is taken");
    }
    check(report_count == 1 && reports[0].kind == 1, "the clear reports the qualifying episode in flight");
    run(520, 6000);
    run(100, 3000);
    check(report_count == 1 && strstr(test_log, "WATCH: off (no Hardcore world); nothing is measured."), "after a clear nothing is measured");

    /* the session's end does the same */
    fresh();
    run(100, 500);
    run(520, 5000);
    fi_watch_stop();
    check(report_count == 1 && !wt_on, "the session's end reports the episode in flight and stops");

    /* the test-only forced episode (the launcher's prerelease FI_TEST_FORCE_OBSERVATION) */
    {
        unsigned char forced[26];
        memcpy(forced, rules_v1, sizeof(forced));
        forced[1] = 1;
        test_now += 10000;
        check(fi_watch_rules(forced, sizeof(forced)) == 1, "the forced rules are taken");
        report_count = 0;
        run(50, 2000);
        check(report_count == 1 && reports[0].kind == 1 && reports[0].value == 530000 && reports[0].sustain == 5000,
              "one forced speed report (max + 50 km/h, sustain + 1000 ms) at the first sample");
    }

    /* malformed rules */
    {
        unsigned char bad[27];
        memcpy(bad, rules_v1, sizeof(rules_v1));
        bad[1] = 8;
        check(!fi_watch_rules(bad, 26), "an unknown flag is refused");
        check(!fi_watch_rules(rules_v1, 25), "a short frame is refused");
        memcpy(bad, rules_v1, 26);
        bad[0] = 2;
        check(!fi_watch_rules(bad, 26), "another layout is refused");
        memcpy(bad, rules_v1, 26);
        bad[2] = 0; /* version 0 with values */
        check(!fi_watch_rules(bad, 26), "a clear with values is refused");
        memcpy(bad, rules_v1, 26);
        bad[6] = bad[7] = bad[8] = 0; /* speed 0 */
        check(!fi_watch_rules(bad, 26), "a zero limit is refused");
    }

    /* foreign, short or inconsistent datagrams */
    fresh();
    {
        unsigned char d[256];
        size_t n = car_datagram(d, 2, 0, 0, 0, 0, 0, 0, 0, 1, 0);
        fi_watch_datagram(d, n);
        n = car_datagram(d, 2, 0, 0, 0, 0, 0, 0, 0, 1, 1);
        fi_watch_datagram(d, n - 4);
        d[9] ^= 1;
        fi_watch_datagram(d, n);
        d[9] ^= 1;
        memcpy(d + 11 + 3, "\xff\xff\xff\x7f", 4); /* a position that is not finite (bits shift, still caught or refused) */
        fi_watch_datagram(d, 11);
        check(!strstr(test_log, "WATCH: peer"), "an own handle, a short or inconsistent datagram: no sample");
    }

    /* NR-6: the relayed player objects' model and part rows, only after a Watch asking for them */
    {
        unsigned char d[1100];
        unsigned char parts_rules[26];
        memcpy(parts_rules, rules_v1, sizeof(parts_rules));
        for (unsigned i = 0; i < 43; ++i) test_parts[i] = 0xffffffffu;
        test_parts[0] = 247000, test_parts[1] = 247000, test_parts[2] = 247000, test_parts[4] = 247001;
        roster(peers, xuids, 1);
        fresh(); /* rules without the parts flag */
        parts_count = 0;
        fi_watch_datagram(d, player_datagram(d, 1, 2, 247, 1));
        check(parts_count == 0, "without the parts flag no player object is read");
        parts_rules[1] = 2;
        test_now += 10000;
        test_log[0] = 0;
        check(fi_watch_rules(parts_rules, sizeof(parts_rules)) == 1 && strstr(test_log, "; the other players' parts are read for the launcher."),
              "the rules with the parts flag (bit 1) are taken");
        fi_watch_datagram(d, player_datagram(d, 1, 2, 247, 1));
        check(parts_count == 1 && parts_sent[0].xuid == OTHER_XUID && parts_sent[0].peer == 2 && parts_sent[0].flags == 7 &&
                  parts_sent[0].model == 247 && parts_sent[0].parts[4] == 247001 && parts_sent[0].parts[42] == 0xffffffffu,
              "a create: the model and the 43 part rows go to the launcher (flags model | parts | new object)");
        check(strstr(test_log, "WATCH: peer 2: parts: a new player object; var 103 = 247; var 107: 39 x 0xFFFFFFFF, 0 x 0, first rows (slot:row) 0:247000 1:247000 2:247000 4:247001; sent to the launcher") != 0,
              "the parts line names the peer index, the model and a count only");
        fi_watch_datagram(d, player_datagram(d, 0, 2, 247, 1));
        check(parts_count == 1, "the same values again: nothing sent");
        test_parts[4] = 248001;
        fi_watch_datagram(d, player_datagram(d, 0, 2, 247, 1));
        check(parts_count == 1, "a change within a second of the last frame waits (the pipe stays free)");
        test_now += 1000;
        fi_watch_datagram(d, player_datagram(d, 0, 2, 247, 1));
        check(parts_count == 2 && parts_sent[1].flags == 3 && parts_sent[1].parts[4] == 248001, "the next write after it sends the change");
        test_now += 1000;
        fi_watch_datagram(d, player_datagram(d, 0, 4, 247, 1));
        fi_watch_datagram(d, player_datagram(d, 0, 5, 247, 1));
        fi_watch_datagram(d, player_datagram(d, 0, 2, 999, 0));
        check(parts_count == 2, "an unrostered peer, this player's own XUID and an own handle are not read");
        {
            Big p, w;
            memset(&p, 0, sizeof(p));
            bput(&p, 50, 8); /* a LobbyPlayer variable (12-80, not mapped), then the model */
            bput(&p, 0, 16);
            bput(&p, 103, 8);
            bput(&p, 300, 32);
            memset(&w, 0, sizeof(w));
            object_message(&w, 0, 1, 1, 2, &p);
            fi_watch_datagram(d, object_datagram(d, &w, 1));
            check(parts_count == 2 && strstr(test_log, "variable 50, whose width is not mapped; nothing past it is read (logged once)"),
                  "an unmapped variable stops the read, logged once");
            /* two objects in one datagram: a car object (router 2) first, then the player object */
            Big q, car;
            memset(&car, 0, sizeof(car));
            bput(&car, 0, 5);
            bput(&car, 0, 32);
            memset(&w, 0, sizeof(w));
            object_message(&w, 0, 2, 1, 2, &car);
            test_parts[4] = 247002;
            test_now += 1000;
            parts_payload(&q, 247);
            object_message(&w, 0, 1, 1, 2, &q);
            fi_watch_datagram(d, object_datagram(d, &w, 2));
            check(parts_count == 3 && parts_sent[2].parts[4] == 247002, "the walk passes another object to reach the player object");
        }
        {
            test_parts[4] = 247003;
            test_now += 1000;
            size_t n = player_datagram(d, 0, 2, 247, 1);
            fi_watch_datagram(d, n - 30);
            check(parts_count == 3, "a datagram shorter than its header says is not read");
        }
        fi_watch_stop();
        test_parts[4] = 247004;
        fi_watch_datagram(d, player_datagram(d, 0, 2, 247, 1));
        check(parts_count == 3 && !wt_parts_on, "after the session's end nothing is read");
    }

    /* NR-5: the per-car floor, the held speed and the car ordinal */
    {
        /* AntiCheatWatchTests.GoldenWatchPerCar's payload: v1 451/3000 150/3000 200, flags 4, floor 311.3 */
        static const unsigned char rules_nr5[30] = {1, 4, 1, 0, 0, 0, 0xb8, 0xe1, 0x06, 0, 0xb8, 0x0b, 0, 0, 0xf0, 0x49, 0x02, 0,
                                                    0xb8, 0x0b, 0, 0, 0x40, 0x0d, 0x03, 0, 0x04, 0xc0, 0x04, 0};
        unsigned char d[1100];
        roster(peers, xuids, 1);
        for (unsigned i = 0; i < 43; ++i) test_parts[i] = 0xffffffffu;

        /* under the flat rules a car at 350 km/h is nothing */
        fresh();
        run(100, 1000);
        run(350, 5000);
        run(100, 3000);
        check(report_count == 0, "flat rules (480 km/h): 350 km/h for 5 s is not an episode");

#define NR5_FRESH()                                                                                         \
    do {                                                                                                    \
        car_x = car_y = 0;                                                                                  \
        sender_ms = 100000;                                                                                 \
        car_universe = 0;                                                                                   \
        test_now += 10000;                                                                                  \
        test_log[0] = 0;                                                                                    \
        check(fi_watch_rules(rules_nr5, sizeof(rules_nr5)) == 1, "the per-car rules are taken");            \
        report_count = 0;                                                                                   \
    } while (0)

        /* a plateau at 350 km/h: over the floor, under the flat limit; the car's own model names it */
        NR5_FRESH();
        check(strstr(test_log, "WATCH: on, rules version 1: speed over 451 km/h for 3000 ms (measured over the per-car floor 311.3 km/h, with the held speed and the car), climb over 150 km/h for 3000 ms, jump 200 m (log only).") != 0,
              "the per-car rules are logged with the floor");
        parts_count = 0;
        fi_watch_datagram(d, player_datagram(d, 1, 2, 247, 1));
        check(parts_count == 0 && strstr(test_log, "WATCH: peer 2: car ordinal 247 (var 103)") != 0,
              "without the parts flag the model is still read (not sent as PlayerParts)");
        run(100, 1000);
        run(350, 4000);
        run(100, 3000);
        check(report_count == 1 && reports[0].kind == 1 && reports[0].per_car && reports[0].value > 349000 && reports[0].value <= 350500,
              "an episode at the floor, not the flat limit: 350 km/h for 4 s is one speed report (layout 2)");
        check(report_count == 1 && reports[0].sustain >= 3000 && reports[0].sustain <= 4250, "its sustain: the time over the floor");
        check(report_count == 1 && reports[0].held >= 349000 && reports[0].held <= reports[0].value, "plateau: held = the plateau, at most the value");
        check(report_count == 1 && reports[0].car == 247, "the car: var 103 of the peer's own player object");
        check(strstr(test_log, ", held 350 km/h, car 247, longest run") != 0, "the episode's end logs the held speed and the car");

        /* a spike: 1 s at 500 inside 320, so the held speed is 320, the peak 500 */
        NR5_FRESH();
        run(100, 1000);
        run(320, 1000);
        run(500, 1000);
        run(320, 2500);
        run(100, 3000);
        check(report_count == 1 && reports[0].value > 499000 && reports[0].value <= 500500 && reports[0].held >= 319000 && reports[0].held <= 320500,
              "spike: the peak is the spike, held the speed kept for 3 s");
        check(report_count == 1 && reports[0].car == 0xffffffffu, "no player object since the rules: the car is unknown");

        /* a sawtooth 330 / 370 every 500 ms: held is the trough */
        NR5_FRESH();
        run(100, 1000);
        for (int k = 0; k < 6; ++k) {
            run(330, 500);
            run(370, 500);
        }
        run(100, 3000);
        check(report_count == 1 && reports[0].value > 369000 && reports[0].value <= 370500 && reports[0].held >= 329000 && reports[0].held <= 330500,
              "sawtooth: the peak is the crest, held the trough");

        /* two plateaus: 400 for 3.5 s then 330 for 3.5 s: held is the higher one (it lasted the sustain) */
        NR5_FRESH();
        run(100, 1000);
        run(400, 3500);
        run(330, 3500);
        run(100, 3000);
        check(report_count == 1 && reports[0].held >= 399000 && reports[0].held <= 400500, "two plateaus: held is the higher, held for 3 s");

        /* a sustain longer than WT_HELD windows: the buffer merges its oldest, a plateau is still held; a dip only lowers it */
        {
            unsigned char long_rules[30];
            memcpy(long_rules, rules_nr5, sizeof(long_rules));
            long_rules[10] = 0x20, long_rules[11] = 0x4e; /* speed sustain 20000 ms: 80 windows */
            car_x = car_y = 0;
            sender_ms = 100000;
            test_now += 10000;
            check(fi_watch_rules(long_rules, sizeof(long_rules)) == 1, "rules with a 20 s speed sustain are taken");
            report_count = 0;
            run(100, 1000);
            run(350, 22000);
            run(100, 3000);
            check(report_count == 1 && reports[0].held >= 349000 && reports[0].held <= 350500 && reports[0].sustain >= 20000,
                  "20 s sustain: a 22 s plateau is held at 350 through the merged windows");
            test_now += 10000;
            check(fi_watch_rules(long_rules, sizeof(long_rules)) == 1, "the 20 s rules again");
            report_count = 0;
            run(100, 1000);
            run(320, 1000);
            run(350, 24000);
            run(100, 3000);
            check(report_count == 1 && reports[0].held >= 319000 && reports[0].held <= 350500,
                  "20 s sustain: a dip merged into the oldest window only lowers the held speed (never above the truth)");
        }

        /* over the floor for less than the sustain: not reported */
        NR5_FRESH();
        run(100, 1000);
        run(400, 2500);
        run(100, 3000);
        check(report_count == 0, "2.5 s over the floor is under the 3000 ms rule: not reported");

        /* a model out of the carId range is never sent; a new object forgets the old model */
        NR5_FRESH();
        fi_watch_datagram(d, player_datagram(d, 1, 2, 2000000, 1));
        run(100, 1000);
        run(350, 4000);
        run(100, 3000);
        check(report_count == 1 && reports[0].car == 0xffffffffu, "a model over 1e6 is not a carId");
        NR5_FRESH();
        fi_watch_datagram(d, player_datagram(d, 1, 2, 247, 1));
        {
            Big p, w;
            memset(&p, 0, sizeof(p));
            bput(&p, 1, 8); /* a create writing only var 1 (no model) */
            bput(&p, 1, 1);
            memset(&w, 0, sizeof(w));
            object_message(&w, 1, 1, 1, 2, &p);
            fi_watch_datagram(d, object_datagram(d, &w, 1));
        }
        run(100, 1000);
        run(350, 4000);
        run(100, 3000);
        check(report_count == 1 && reports[0].car == 0xffffffffu, "a new player object without a model: the car is unknown again");

        /* other kinds under per-car rules: layout 2, no held, no car */
        NR5_FRESH();
        fi_watch_datagram(d, player_datagram(d, 1, 2, 247, 1));
        run(100, 1000);
        drive(2, 50, 4000, 200, 1.0, -1);
        run(100, 3000);
        check(report_count == 1 && reports[0].kind == 2 && reports[0].per_car && !reports[0].held && reports[0].car == 0xffffffffu,
              "a climb under per-car rules: no held speed, no car");

        /* the forced episode: over the flat limit, held throughout, no car (so the server counts it) */
        {
            unsigned char forced[30];
            memcpy(forced, rules_nr5, sizeof(forced));
            forced[1] = 5;
            test_now += 10000;
            check(fi_watch_rules(forced, sizeof(forced)) == 1, "the forced per-car rules are taken");
            report_count = 0;
            fi_watch_datagram(d, player_datagram(d, 1, 2, 247, 1));
            run(50, 2000);
            check(report_count == 1 && reports[0].value == 501000 && reports[0].held == 501000 && reports[0].car == 0xffffffffu &&
                      reports[0].sustain == 4000,
                  "forced: max + 50 km/h, held the same, no car, sustain + 1000 ms");
        }

        /* malformed per-car rules */
        {
            unsigned char bad[30];
            memcpy(bad, rules_nr5, sizeof(bad));
            check(!fi_watch_rules(bad, 26), "flags bit 2 without its floor is refused");
            check(fi_watch_rules(rules_v1, 26) == 1, "the flat rules still parse");
            bad[26] = bad[27] = bad[28] = bad[29] = 0;
            check(!fi_watch_rules(bad, 30), "a zero floor is refused");
            memcpy(bad, rules_nr5, sizeof(bad));
            bad[26] = 0xb9, bad[27] = 0xe1, bad[28] = 0x06, bad[29] = 0; /* 451.001: over the flat limit */
            check(!fi_watch_rules(bad, 30), "a floor over the flat limit is refused");
            unsigned char flat30[30];
            memcpy(flat30, rules_v1, 26);
            memset(flat30 + 26, 0, 4);
            check(!fi_watch_rules(flat30, 30), "a floor without flags bit 2 is refused (30 bytes)");
        }
        fi_watch_stop();
        check(!wt_per_car, "the session's end stops the per-car measurement");
#undef NR5_FRESH
    }

    /* the width tables agree: PartsWatchTests.GoldenChoiceWrite (2491 bits, a write 81-107 then 121 and 161) */
    {
        static const char golden[] =
            "5151000000525200000053530000005454000000555500000056560000005757000000585800000059b56c8d8b0b0000a0ab0b000000000000c0cb0b000000000000e06b30c21233968cb2663ebb0700004043030000484b030000505303000058c3261e00c0261e00c0261e00f8ffffffc7261e00f8ffffffffffffffffffffffffffffffffffffffffffffffffffffff471f0000f8ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff479c0000f8ffffffffffffffffffffffc7261e00f8ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffcfcb030000c8030000c8030000c8030000c8030000c8030000c8030000c8030000c8030000080d05000000";
        unsigned char want[400];
        size_t want_size = parse_hex(golden, want);
        for (unsigned i = 0; i < 43; ++i) test_parts[i] = 0xffffffffu;
        test_parts[0] = test_parts[1] = test_parts[2] = test_parts[4] = test_parts[34] = 247000, test_parts[12] = 1000, test_parts[30] = 5000;
        Big g;
        choice_write(&g, 247, 1);
        check(g.bits == 2491 && want_size == (g.bits + 7) / 8 && !memcmp(g.b, want, want_size), "golden: the car-choice write's bits are the C# test's");
        unsigned model, parts[43];
        int has_model, has_parts;
        int complete = wt_player_read(want, 0, 2491, &model, &has_model, parts, &has_parts);
        check(complete && has_model && model == 247 && has_parts && parts[30] == 5000 && parts[42] == 0xffffffffu,
              "golden: read to its end (past 107 through 121 and 161): model 247 and its part rows");
        check(!wt_player_read(want, 0, 2490, &model, &has_model, parts, &has_parts), "golden: one bit short is not a complete write");
    }

    printf(failures ? "FAILED: %d\n" : "all passed\n", failures);
    return failures ? 1 : 0;
}
