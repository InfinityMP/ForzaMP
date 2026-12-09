/* src/core/game_profile.h (OD-206). No game files. */
#include "../src/core/forzamp_base.h"
#include <stdio.h>
#include <string.h>
#include <wchar.h>

static int failures;
#define CHECK(condition)                                        \
    do {                                                        \
        if (!(condition)) {                                     \
            printf("FAILED line %d: %s\n", __LINE__, #condition); \
            ++failures;                                         \
        }                                                       \
    } while (0)

static int fake_read(const void *address, void *output, size_t size) {
    memcpy(output, address, size);
    return 1;
}
static int fail_read(const void *address, void *output, size_t size) {
    (void)address; (void)output; (void)size;
    return 0;
}
static unsigned writes;
static int fake_write(unsigned char *address, const unsigned char *bytes, size_t size) {
    memcpy(address, bytes, size);
    ++writes;
    return 1;
}
static int fail_write(unsigned char *address, const unsigned char *bytes, size_t size) {
    (void)address; (void)bytes; (void)size;
    return 0;
}
static int parse(const char *text, int *value) {
    const unsigned char *p = (const unsigned char *)text;
    return fi_hopper_parse(p, p + strlen(text), value);
}

int main(void) {
    /* nothing selected: FH2, whatever else exists */
    CHECK(fi_game_profile()->id == FI_GAME_FH2);
    CHECK(fi_game_profile()->launcher_folder);
    CHECK(fi_game_profile()->timestamp == 0x565501edu && fi_game_profile()->image_size == 0x3a18000u);
    CHECK(!wcscmp(fi_game_profile()->title_section, L"title-1a96545b"));
    CHECK(!wcscmp(fi_game_profile()->car_db, L"media\\stripped\\gamedbRC.slt"));
    CHECK(fi_game_profile()->private_hopper == 2);

    /* identity needs both values */
    const FiGameProfile *fm5 = fi_game_profile_lookup(0x53d8d1f2u, 0x279d000u);
    CHECK(fm5 && fm5->id == FI_GAME_FM5);
    CHECK(fi_game_profile_lookup(0x565501edu, 0x3a18000u)->id == FI_GAME_FH2);
    CHECK(!fi_game_profile_lookup(0x53d8d1f2u, 0x3a18000u));
    CHECK(!fi_game_profile_lookup(0x565501edu, 0x279d000u));
    CHECK(!fi_game_profile_lookup(0, 0));

    fi_game_selected = fm5;
    CHECK(!fi_game_profile()->launcher_folder);
    CHECK(!wcscmp(fi_game_profile()->title_section, L"title-7b35d917"));
    CHECK(!wcscmp(fi_game_profile()->car_db, L"media\\db\\gamedb.slt"));
    CHECK(fi_game_profile()->private_hopper == -1);
    fi_game_selected = 0;
    CHECK(fi_game_profile()->launcher_folder);

    /* FH2 has everything and no table; FM5 nothing of FH2's, and its patches are well formed */
    CHECK(fi_game_profiles[0].launcher_captures != 0);
    CHECK(!fi_game_profiles[0].patch_count && !fi_game_profiles[0].watch_count);
    CHECK(fm5->launcher_captures == 1u << FI_CAPTURE_SESSION_READY && !fm5->launcher_folder);
    CHECK(fm5->patch_count == 4 && fm5->watch_count == 19);
    for (unsigned i = 0; i < fm5->patch_count; ++i) {
        const FiGamePatch *patch = &fm5->patches[i];
        CHECK(patch->size > 0 && patch->size <= sizeof(patch->original));
        CHECK(patch->rva + patch->size <= fm5->image_size);
        CHECK(memcmp(patch->original, patch->replacement, patch->size));
        CHECK(patch->what && patch->what[0]);
        /* no two rows of a game touch the same byte */
        for (unsigned j = 0; j < i; ++j) {
            const FiGamePatch *other = &fm5->patches[j];
            CHECK(patch->rva + patch->size <= other->rva || other->rva + other->size <= patch->rva);
        }
    }
    /* W7b (lobby spec 11.4 Option A): the roster check's "no member" store, 0x19 -> 0x18 at 0x140be51a8 and nothing else */
    {
        static const unsigned char original[7] = {0xc7, 0x47, 0x0c, 0x19, 0x00, 0x00, 0x00};
        const FiGamePatch *roster = 0;
        for (unsigned i = 0; i < fm5->patch_count; ++i) {
            if (fm5->patches[i].rva == 0xbe51a5u) roster = &fm5->patches[i];
        }
        CHECK(roster && roster->size == 7 && !memcmp(roster->original, original, 7));
        if (roster) {
            unsigned changed = 0;
            for (unsigned i = 0; i < 7; ++i) changed += roster->original[i] != roster->replacement[i];
            CHECK(changed == 1 && roster->replacement[3] == 0x18);
        }
    }
    /* W7b: only FM5 keeps Party's GameSessionReady (route 1); FH2's slot 16 stays observed */
    CHECK(fm5->party_session_ready == 1);
    CHECK(fi_game_profiles[0].party_session_ready == 0);
    /* fm5-10: FM5's IAT slot for combase!WindowsCreateString (image RVA 0x101bca0, read via 0x140136a80); FH2 has none */
    CHECK(fm5->hstring_create_rva == 0x101bca0u);
    CHECK(fm5->hstring_create_rva % 8 == 0 && fm5->hstring_create_rva + 8 <= fm5->image_size);
    CHECK(fi_game_profiles[0].hstring_create_rva == 0);
    /* FH2 and FM5 (FH3's slots are for freeroam.c's session reference: fh3_profile_test) */
    for (unsigned i = 0; i < 2; ++i) {
        CHECK(!fi_game_profiles[i].hstring_create_rva || fi_game_profiles[i].party_session_ready); /* only W7b reads it */
    }
    for (unsigned i = 0; i < fm5->watch_count; ++i) {
        const FiGameWatch *watch = &fm5->watches[i];
        CHECK(watch->global < fm5->image_size && watch->label && watch->kind <= FI_WATCH_CHAIN);
        CHECK(watch->kind == FI_WATCH_CHAIN ? watch->chain_count >= 1 && watch->chain_count <= FI_WATCH_CHAIN_MAX : !watch->chain_count);
        CHECK(watch->kind == FI_WATCH_NONNULL ? watch->bytes == 8
              : watch->kind == FI_WATCH_POINTER_ONCE ? watch->bytes == 0
              : watch->kind == FI_WATCH_HEARTBEAT ? watch->bytes == 4 : watch->bytes >= 1 && watch->bytes <= (watch->kind == FI_WATCH_CHAIN ? 8u : 4u));
    }
    /* W16: the CLobby singleton rows (global 0x25e6e40), as verified */
    {
        static const struct { unsigned count, a, b, bytes; } want[] = {
            {2, 0x130, 0x38, 4}, {2, 0x130, 0x40, 4}, {1, 0x148, 0, 8}, {1, 0x38, 0, 4}, {1, 0x40, 0, 4}};
        unsigned found = 0;
        for (unsigned i = 0; i < fm5->watch_count; ++i) {
            const FiGameWatch *watch = &fm5->watches[i];
            if (watch->kind != FI_WATCH_CHAIN || watch->global != 0x25e6e40u) continue;
            for (unsigned j = 0; j < 5; ++j) {
                if (watch->chain_count == want[j].count && watch->chain[0] == want[j].a &&
                    (want[j].count == 1 || watch->chain[1] == want[j].b) && watch->bytes == want[j].bytes) ++found;
            }
        }
        CHECK(found == 5);
    }
    /* W16: the chain walk, on a fake heap. root -> A(+0x10 ->) B(+0x20 ->) C: value at C+0x38 (-2 = owned) and C+0x40 */
    {
        static unsigned char root[0x100], a[0x100], b[0x100], c[0x100];
        const FiGameWatch go38 = {"go+38", 0, 0, 4, FI_WATCH_CHAIN, 3, {0x10u, 0x20u, 0x38u}, 0};
        const FiGameWatch go40 = {"go+40", 0, 0, 4, FI_WATCH_CHAIN, 3, {0x10u, 0x20u, 0x40u}, 0};
        const FiGameWatch one = {"one", 0, 0, 4, FI_WATCH_CHAIN, 1, {0x8u}, 0};
        const FiGameWatch bad = {"bad", 0, 0, 4, FI_WATCH_VALUE, 0, {0}, 0};
        unsigned long long chained = 7;
        const unsigned char *pa = a, *pb = b;
        memcpy(root + 0x10, &pa, sizeof(pa));
        memcpy(a + 0x20, &pb, sizeof(pb));
        int owned = -2;
        memcpy(b + 0x38, &owned, sizeof(owned));
        CHECK(fi_watch_chain_read(fake_read, root, &go38, &chained) && (int)chained == -2);
        CHECK(fi_watch_chain_read(fake_read, root, &go40, &chained) && chained == 0);
        memset(c, 0, sizeof(c));
        CHECK(fi_watch_chain_read(fake_read, root, &one, &chained) && chained == 0);
        memset(a, 0, sizeof(a));                                           /* a null link: nothing is logged */
        chained = 7;
        CHECK(!fi_watch_chain_read(fake_read, root, &go38, &chained) && chained == 0);
        {   /* an 8-byte chain row reads a whole pointer */
            const FiGameWatch wide = {"wide", 0, 0, 8, FI_WATCH_CHAIN, 1, {0x10u}, 0};
            CHECK(fi_watch_chain_read(fake_read, root, &wide, &chained) && chained == (unsigned long long)(uintptr_t)pa);
        }
        CHECK(!fi_watch_chain_read(fake_read, 0, &go38, &chained));
        CHECK(!fi_watch_chain_read(fake_read, root, &bad, &chained));      /* only chain rows */
        CHECK(!fi_watch_chain_read(fail_read, root, &one, &chained));      /* an unreadable address */
    }
    /* ITEM5 fix (live FM5 run: all four CLobby rows logged 310387240 = 0x1280c9e8 and the top-screen row 310543072, the
       low halves of the objects' vftables): every FM5 row, run as game_watch_thread runs it (the pointer at image+global, then
       fi_watch_value), on a synthetic image whose objects all start with a vftable pointer. Each CHAIN row's value is the i32 at
       its last offset, never *(object+0) nor *(object+offset). */
    {
        static unsigned char image[0x25f88a0u + 0x10], lobby[0x200], options[0x80], session[0x10];
        static unsigned char ui[0x80], top[0x40], node[0x40], entry[0x20], idbox[0x10];
        /* relocated image: the low halves are the live values */
        unsigned long long lobby_vftable = 0x7ff700000000ull | 310387240u, ui_vftable = 0x7ff700000000ull | 310543072u,
                           options_vftable = 0x7ff712a00000ull;
        const unsigned char *p;
        memcpy(lobby, &lobby_vftable, 8);
        memcpy(options, &options_vftable, 8);
        memcpy(ui, &ui_vftable, 8);
        p = lobby;
        memcpy(image + 0x25e6e40u, &p, sizeof(p));                         /* the CLobby singleton global */
        p = options;
        memcpy(lobby + 0x130, &p, sizeof(p));                              /* go = *(CLobby+0x130) */
        int owned = -2, granted = -2, kind = 6, race = 1, screen = 0x6e;
        memcpy(options + 0x38, &owned, 4);
        memcpy(options + 0x40, &granted, 4);
        memcpy(lobby + 0x38, &kind, 4);
        memcpy(lobby + 0x40, &race, 4);
        p = session;
        memcpy(lobby + 0x148, &p, sizeof(p));
        /* U = *(image+0x25f88a0); id = **(*(*(*(U+0x58)+0x20)+8)+0x10) */
        p = ui;
        memcpy(image + 0x25f88a0u, &p, sizeof(p));
        p = top;
        memcpy(ui + 0x58, &p, sizeof(p));
        p = node;
        memcpy(top + 0x20, &p, sizeof(p));
        p = entry;
        memcpy(node + 0x8, &p, sizeof(p));
        p = idbox;
        memcpy(entry + 0x10, &p, sizeof(p));
        memcpy(idbox, &screen, 4);
        static const struct { const char *label; unsigned value; } want[] = {
            {"FM5 WATCH go+38 (-2 = local options owner)", 0xfffffffeu},
            {"FM5 WATCH go+40 (-2 too after the grant)", 0xfffffffeu},
            {"FM5 WATCH lobby session +148 (non-zero)", 1u},
            {"FM5 WATCH lobby kind +38 (5/6/7)", 6u},
            {"FM5 WATCH lobby race +40 (1 from race load to end)", 1u},
            {"FM5 WATCH top screen id", 0x6eu},
            {"FM5 WATCH ready L+38", 6u}, /* a VALUE row on the same global: object+offset */
            {"FM5 WATCH ready L+40 (1 race)", 1u}};
        unsigned seen = 0;
        for (unsigned i = 0; i < fm5->watch_count; ++i) {
            const FiGameWatch *watch = &fm5->watches[i];
            for (unsigned j = 0; j < sizeof(want) / sizeof(want[0]); ++j) {
                if (strcmp(watch->label, want[j].label) != 0) continue;
                const unsigned char *object = 0;
                unsigned value = 7;
                CHECK(fake_read(image + watch->global, &object, sizeof(object)) && object);
                CHECK(fi_watch_value(fake_read, object, watch, &value));
                if (value != want[j].value) printf("  %s: %u, want %u\n", watch->label, value, want[j].value);
                CHECK(value == want[j].value);
                CHECK(value != 310387240u && value != 310543072u && value != (unsigned)options_vftable);
                ++seen;
            }
        }
        CHECK(seen == sizeof(want) / sizeof(want[0]));
        {   /* a null link logs nothing (go gone after the lobby is left); NONNULL and narrow VALUE rows as before */
            const FiGameWatch *go38 = 0;
            for (unsigned i = 0; i < fm5->watch_count; ++i) {
                if (!strcmp(fm5->watches[i].label, "FM5 WATCH go+38 (-2 = local options owner)")) go38 = &fm5->watches[i];
            }
            unsigned value = 7;
            memset(lobby + 0x130, 0, 8);
            CHECK(go38 && !fi_watch_value(fake_read, lobby, go38, &value) && value == 0);
            const FiGameWatch nonnull = {"n", 0, 0x148u, 8, FI_WATCH_NONNULL, 0, {0}, 0};
            const FiGameWatch narrow = {"b", 0, 0x38u, 1, FI_WATCH_VALUE, 0, {0}, 0};
            const FiGameWatch heartbeat = {"h", 0, 0x38u, 4, FI_WATCH_HEARTBEAT, 0, {0}, 0};
            CHECK(fi_watch_value(fake_read, lobby, &nonnull, &value) && value == 1);
            CHECK(fi_watch_value(fake_read, lobby, &narrow, &value) && value == 6);
            CHECK(!fi_watch_value(fake_read, lobby, &heartbeat, &value)); /* the thread's own */
            CHECK(!fi_watch_value(fail_read, lobby, &narrow, &value));
        }
    }
    /* OD-223 (T-1108-M): FM5's top screen row alone goes to the launcher as Event 9, gated on the hoppers' cloud config (S+0x11510 == 3);
       FH2 has no such row (activity.c reports its screen) and no screen term */
    {
        unsigned rows = 0, kind_rows = 0;
        for (unsigned i = 0; i < fm5->watch_count; ++i) {
            const FiGameWatch *watch = &fm5->watches[i];
            CHECK(watch->event == 0 || watch->event == FI_WATCH_EVENT_SCREEN || watch->event == FI_WATCH_EVENT_LOBBY_KIND);
            if (watch->event == FI_WATCH_EVENT_LOBBY_KIND) {
                ++kind_rows; /* OD-224 (T-1108-L): the lobby kind row goes to the launcher as Event 10 */
                CHECK(!strcmp(watch->label, "FM5 WATCH lobby kind +38 (5/6/7)") && watch->kind == FI_WATCH_CHAIN && watch->global == 0x25e6e40u &&
                      watch->chain_count == 1 && watch->chain[0] == 0x38u);
            }
            if (watch->event != FI_WATCH_EVENT_SCREEN) continue;
            ++rows;
            CHECK(!strcmp(watch->label, "FM5 WATCH top screen id") && watch->kind == FI_WATCH_CHAIN && watch->global == 0x25f88a0u);
        }
        CHECK(rows == 1);
        CHECK(kind_rows == 1);
        CHECK(FI_WATCH_EVENT_SCREEN == 9u && FI_WATCH_SCREEN_UNKNOWN == 255u && FI_WATCH_EVENT_LOBBY_KIND == 10u);
        {
            unsigned kind = 77;
            CHECK(fi_watch_lobby_kind_of(1, 1, 1, 5, &kind) && kind == 5);   /* the private match */
            CHECK(fi_watch_lobby_kind_of(1, 1, 1, 7, &kind) && kind == 7);
            CHECK(fi_watch_lobby_kind_of(1, 0, 0, 0, &kind) && kind == 0);   /* no lobby object: none (the leave, 5 -> 0) */
            kind = 77;
            CHECK(!fi_watch_lobby_kind_of(0, 0, 0, 0, &kind) && kind == 77); /* a faulting global read: nothing reported */
            CHECK(!fi_watch_lobby_kind_of(1, 1, 0, 0, &kind) && kind == 77); /* a faulting walk: nothing, never a leave */
            CHECK(fi_watch_lobby_kind_of(1, 1, 1, 310387240u, &kind) && kind == 255); /* past 254: 255, never clamped to a kind */
        }
        CHECK(!fi_game_profiles[0].watch_count && !fi_game_profiles[0].screen_term_count && !fi_game_profiles[0].screen_terms);
        CHECK(fm5->screen_term_count == 1 && fm5->screen_terms[0].global == 0x261d1a0u && fm5->screen_terms[0].offset == 0x11510u &&
              fm5->screen_terms[0].bytes == 4 && fm5->screen_terms[0].op == FI_READY_EQ && fm5->screen_terms[0].value == 3);
        CHECK(fi_watch_screen_of(1, 67) == 67 && fi_watch_screen_of(1, 0) == 0 && fi_watch_screen_of(1, 101) == 101);
        CHECK(fi_watch_screen_of(0, 67) == 255);         /* a failed walk: unknown */
        CHECK(fi_watch_screen_of(1, 310543072u) == 255); /* a vftable's low half (ITEM5): unknown, never clamped to an id */
        CHECK(fi_watch_screen_of(1, 255) == 255);
        static unsigned char image[0x261d1a0u + 0x10], s[0x11520];
        const unsigned char *p = s;
        memcpy(image + 0x261d1a0u, &p, sizeof(p));
        static const unsigned config[] = {0, 1, 3, 4};
        static const unsigned want[] = {255, 255, 67, 255};
        for (unsigned i = 0; i < 4; ++i) {
            memcpy(s + 0x11510, &config[i], 4);
            CHECK(fi_watch_screen_gated(fake_read, image, fm5, 1, 67) == want[i]); /* the hoppers screen: only once loaded */
            CHECK(fi_watch_screen_gated(fake_read, image, fm5, 1, 101) == (config[i] == 3 ? 101u : 255u));
            CHECK(fi_watch_screen_gated(fake_read, image, fm5, 0, 67) == 255);
        }
        CHECK(fi_watch_screen_gated(fail_read, image, fm5, 1, 67) == 255); /* an unreadable S: unknown */
        memset(image + 0x261d1a0u, 0, 8);
        CHECK(fi_watch_screen_gated(fake_read, image, fm5, 1, 67) == 255); /* S not made yet */
        CHECK(fi_watch_screen_gated(fail_read, image, &fi_game_profiles[0], 1, 18) == 18); /* no terms: the walk alone */
    }
    /* W9: FM5's polled readiness is R8's predicate; FH2 has none (its own detour) */
    CHECK(!fi_game_profiles[0].ready_term_count && !fi_game_profiles[0].ready_terms);
    CHECK(fm5->ready_term_count == 6 && fm5->heartbeat_global == 0x25d0398u && fm5->heartbeat_offset == 0x5cu);
    CHECK(fm5->ready_identity[0] == 0x25d0398u && fm5->ready_identity[1] == 0x261d1a0u);
    for (unsigned i = 0; i < fm5->ready_term_count; ++i) {
        const FiReadyTerm *term = &fm5->ready_terms[i];
        CHECK(term->global < fm5->image_size && term->bytes >= 1 && term->bytes <= 8 && term->op <= FI_READY_GE);
    }
    /* the heartbeat window is the row's: FM5's 3000 ms (a frame clamps at 4000 ms, 0x14013f841); FH2 polls nothing */
    CHECK(fm5->heartbeat_window_ms == 3000u);
    CHECK(fi_game_profiles[0].heartbeat_window_ms == 0);
    for (unsigned i = 0; i < sizeof(fi_game_profiles) / sizeof(fi_game_profiles[0]); ++i) {
        CHECK(!fi_game_profiles[i].ready_term_count || fi_game_profiles[i].heartbeat_window_ms);
    }
    {
        const unsigned window = fm5->heartbeat_window_ms;
        const unsigned long long beat = 100000;
        CHECK(fi_ready_heartbeat_fresh(beat, beat, window));           /* changed this poll */
        CHECK(fi_ready_heartbeat_fresh(beat, beat + 1500, window));    /* a 1.5 s stall stays ready (T2's was just over 1 s) */
        CHECK(fi_ready_heartbeat_fresh(beat, beat + 3000, window));    /* the window's edge still holds */
        CHECK(!fi_ready_heartbeat_fresh(beat, beat + 3001, window));   /* a stall over 3 s drops it */
        CHECK(!fi_ready_heartbeat_fresh(beat, beat + 4000, window));
        CHECK(!fi_ready_heartbeat_fresh(0, 5000, window));             /* never seen change */
        CHECK(!fi_ready_heartbeat_fresh(beat + 10, beat, window));     /* a clock read before the change */
        CHECK(!fi_ready_heartbeat_fresh(beat, beat + 1001, 1000));     /* the old fixed second, for comparison */
    }

    /* OD-239 8 (T-1111-AZIMUTH): the Azimuth save rows, exact bytes (RE, checked on the real images), for every session
       whatever its mode (owner, 2026-12-04), all or nothing over their original bytes; FH3 has none yet */
    {
        static const struct {
            FiGameId id;
            unsigned rva, size;
            unsigned char original[13];
        } want[] = {
            {FI_GAME_FH2, 0x2e3a96u, 13, {0x49, 0x8b, 0x04, 0x24, 0x49, 0x8b, 0xcc, 0xff, 0x50, 0x40, 0x4c, 0x8b, 0xc0}},
            {FI_GAME_FM5, 0x1a06f9u, 12, {0x49, 0x8b, 0x06, 0x49, 0x8b, 0xce, 0xff, 0x50, 0x40, 0x4c, 0x8b, 0xc0}},
            {FI_GAME_FH3, 0x325df4u, 13, {0x49, 0x8b, 0x04, 0x24, 0x49, 0x8b, 0xcc, 0xff, 0x50, 0x48, 0x4c, 0x8b, 0xc0}},
        };
        /* mov r8, 0x0009000000000000 (Azimuth's own offline XUID, the launcher's AzimuthSaves.OfflineXuid), then nops */
        static const unsigned char mov_r8[10] = {0x49, 0xb8, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x09, 0x00};
        CHECK(sizeof(fi_game_profiles) / sizeof(fi_game_profiles[0]) == 3); /* FH2, FM5, FH3: each with its row */
        for (unsigned g = 0; g < 3; ++g) {
            const FiGameProfile *game = &fi_game_profiles[g];
            CHECK(game->id == want[g].id && game->azimuth_save_patch_count == 1 && game->azimuth_save_patches);
            const FiGamePatch *rows = (const FiGamePatch *)1;
            CHECK(fi_game_azimuth_save_rows(game, &rows) == 1 && rows == game->azimuth_save_patches);
            if (!rows) continue;
            const FiGamePatch *row = &rows[0];
            CHECK(row->rva == want[g].rva && row->size == want[g].size && !memcmp(row->original, want[g].original, row->size));
            CHECK(!memcmp(row->replacement, mov_r8, sizeof(mov_r8)));
            unsigned long long xuid = 0;
            memcpy(&xuid, row->replacement + 2, 8);
            CHECK(xuid == 0x9000000000000ull);
            for (unsigned i = sizeof(mov_r8); i < row->size; ++i) CHECK(row->replacement[i] == 0x90);
            CHECK(row->rva + row->size <= game->image_size && row->what && row->what[0]);
            /* the next instruction stays: the original ends with mov r8, rax (4c 8b c0), the lea rdx after it is untouched */
            CHECK(!memcmp(row->original + row->size - 3, "\x4c\x8b\xc0", 3));
            /* no byte shared with the game's other rows */
            for (unsigned j = 0; j < game->patch_count; ++j) {
                const FiGamePatch *other = &game->patches[j];
                CHECK(row->rva + row->size <= other->rva || other->rva + other->size <= row->rva);
            }
        }
        /* applied over a synthetic image: the exact replacement, nothing around it */
        static unsigned char image[0x325df4u + 0x40], before[sizeof(image)];
        for (unsigned g = 0; g < 3; ++g) {
            const FiGamePatch *rows = 0;
            unsigned count = fi_game_azimuth_save_rows(&fi_game_profiles[g], &rows), failed = 9;
            if (!rows) continue;
            memset(image, 0xcc, sizeof(image));
            memcpy(image + rows[0].rva, rows[0].original, rows[0].size);
            memcpy(before, image, sizeof(image));
            CHECK(fi_game_patches_apply(fake_read, fake_write, image, rows, count, &failed) == 1 && failed == 0);
            CHECK(!memcmp(image + rows[0].rva, rows[0].replacement, rows[0].size));
            CHECK(!memcmp(image, before, rows[0].rva));
            CHECK(!memcmp(image + rows[0].rva + rows[0].size, before + rows[0].rva + rows[0].size,
                          sizeof(image) - rows[0].rva - rows[0].size));
            CHECK(writes == 1);
            /* applied twice: the bytes are no longer the original, nothing is written */
            CHECK(fi_game_patches_apply(fake_read, fake_write, image, rows, count, &failed) == 0 && writes == 1);
            /* one unexpected byte anywhere in the range: refused, nothing written */
            for (unsigned i = 0; i < rows[0].size; ++i) {
                memcpy(image, before, sizeof(image));
                image[rows[0].rva + i] ^= 0x01;
                failed = 9;
                CHECK(fi_game_patches_apply(fake_read, fake_write, image, rows, count, &failed) == 0 && failed == 0);
                CHECK(writes == 1 && image[rows[0].rva + i] == (before[rows[0].rva + i] ^ 0x01));
            }
            memcpy(image, before, sizeof(image));
            CHECK(fi_game_patches_apply(fail_read, fake_write, image, rows, count, &failed) == 0 && writes == 1); /* unreadable */
            CHECK(fi_game_patches_apply(fake_read, fail_write, image, rows, count, &failed) == -1 && failed == 0); /* write refused */
            writes = 0;
        }
        /* all or nothing: a second row that does not match keeps the first one unwritten */
        {
            FiGamePatch two[2];
            memcpy(&two[0], &fi_game_profiles[0].azimuth_save_patches[0], sizeof(two[0]));
            memcpy(&two[1], &fi_game_profiles[1].azimuth_save_patches[0], sizeof(two[1]));
            unsigned failed = 9;
            memset(image, 0xcc, sizeof(image));
            memcpy(image + two[0].rva, two[0].original, two[0].size); /* the second's range holds 0xcc */
            CHECK(fi_game_patches_apply(fake_read, fake_write, image, two, 2, &failed) == 0 && failed == 1 && writes == 0);
            CHECK(!memcmp(image + two[0].rva, two[0].original, two[0].size));
        }
    }

    /* every row has its own identity */
    for (unsigned i = 0; i < sizeof(fi_game_profiles) / sizeof(fi_game_profiles[0]); ++i) {
        CHECK(fi_game_profile_lookup(fi_game_profiles[i].timestamp, fi_game_profiles[i].image_size) == &fi_game_profiles[i]);
    }

    /* the hopper value, as launch.c parsed FH2's before, plus a sign */
    int value = 99;
    CHECK(parse("2", &value) && value == 2);
    CHECK(parse(" \t\r\n2,", &value) && value == 2);
    CHECK(parse("-1", &value) && value == -1);
    CHECK(parse(" -1}", &value) && value == -1);
    CHECK(parse("999999", &value) && value == 999999);
    CHECK(!parse("1000000", &value));
    CHECK(!parse("", &value));
    CHECK(!parse("-", &value));
    CHECK(!parse("- 1", &value));
    CHECK(!parse("x", &value));
    /* never reads past the end */
    const unsigned char cut[] = {'-', '1', '2'};
    CHECK(fi_hopper_parse(cut, cut + 2, &value) && value == -1);
    CHECK(!fi_hopper_parse(cut, cut + 1, &value));

    printf(failures ? "game_profile_test: %d failed\n" : "game_profile_test: ok\n", failures);
    return failures != 0;
}
