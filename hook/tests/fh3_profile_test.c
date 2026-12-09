/* FH3 1.0.125.0 basic support (the FH3 list W1; T-1109-FH3EO ported to the 4.0 line): src/core/game_profile.h's
   FH3 row and src/forzamp/net/game_patches.c's map rows, on synthetic images. No game files. */
#include "../src/forzamp/forzamp.h"
#include "../src/core/logging.h"
#include "../src/core/support.h"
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

/* what game_patches.c calls besides game_profile.h */
static char logged[8192];
void log_append(const char *message) {
    size_t used = strlen(logged), length = strlen(message);
    if (used + length < sizeof(logged)) memcpy(logged + used, message, length + 1);
}
void log_append_value(const char *label, int value) { (void)label; (void)value; }
int memory_read(const void *address, void *output, size_t size) {
    /* a fault-free read of a committed page; an address in a reserved, uncommitted page reads as a failure */
    MEMORY_BASIC_INFORMATION info;
    if (!VirtualQuery(address, &info, sizeof(info)) || info.State != MEM_COMMIT || (info.Protect & (PAGE_NOACCESS | PAGE_GUARD)))
        return 0;
    memcpy(output, address, size);
    return 1;
}
void memory_copy(void *destination, const void *source, size_t size) { memcpy(destination, source, size); }
int memory_equal(const void *left, const void *right, size_t size) { return !memcmp(left, right, size); }
void fi_launch_event(unsigned kind, const char *detail) { (void)kind; (void)detail; }
void fi_game_ready_polled(int ready, void *first, void *second) { (void)ready; (void)first; (void)second; }

#include "../src/forzamp/net/game_patches.c"

#define FH3_TIMESTAMP 0x5b16eccau
#define FH3_IMAGE_SIZE 0x5495000u

/* A synthetic mapped image of FH3's size: only its header page and the two factories' pages committed, the rest reserved.
   The header holds FH3's PE identity (as azimuth_tls.c fi_eo_game_mapped reads it), the factories their bytes from
   0x1427aed00 and 0x1417b2240 (listing, matched by the installed exe). */
static const unsigned char logon_site[] = {0x89, 0x5c, 0x24, 0x48, 0x48, 0x89, 0x74, 0x24, 0x50, 0x48, 0x89, 0x7c, 0x24, 0x58,
                                           0x48, 0x8b, 0xf1, 0x45, 0x84, 0xc9, 0x74, 0x74, 0xb9, 0x90, 0x00, 0x00, 0x00};
static const unsigned char lsp_site[] = {0x89, 0x5c, 0x24, 0x48, 0x48, 0x89, 0x74, 0x24, 0x50, 0x48, 0x89, 0x7c, 0x24, 0x58,
                                         0x48, 0x8b, 0xf1, 0x45, 0x84, 0xc9, 0x74, 0x6f, 0xb9, 0x70, 0x00, 0x00, 0x00};
#define LOGON_AT 0x27aed00u /* logon_site[0x11] is 0x1427aed11 */
#define LSP_AT 0x17b2240u   /* lsp_site[0x11] is 0x1417b2251 */

static unsigned char *image_new(void) {
    unsigned char *image = VirtualAlloc(0, FH3_IMAGE_SIZE, MEM_RESERVE, PAGE_NOACCESS);
    if (!image) return 0;
    if (!VirtualAlloc(image, 0x1000, MEM_COMMIT, PAGE_READWRITE) ||
        !VirtualAlloc(image + (LOGON_AT & ~0xfffu), 0x1000, MEM_COMMIT, PAGE_READWRITE) ||
        !VirtualAlloc(image + (LSP_AT & ~0xfffu), 0x1000, MEM_COMMIT, PAGE_READWRITE)) {
        VirtualFree(image, 0, MEM_RELEASE);
        return 0;
    }
    IMAGE_DOS_HEADER *dos = (IMAGE_DOS_HEADER *)image;
    dos->e_magic = IMAGE_DOS_SIGNATURE;
    dos->e_lfanew = 0x100;
    IMAGE_NT_HEADERS64 *nt = (IMAGE_NT_HEADERS64 *)(image + 0x100);
    nt->Signature = IMAGE_NT_SIGNATURE;
    nt->FileHeader.Machine = IMAGE_FILE_MACHINE_AMD64;
    nt->FileHeader.TimeDateStamp = FH3_TIMESTAMP;
    nt->OptionalHeader.Magic = IMAGE_NT_OPTIONAL_HDR64_MAGIC;
    nt->OptionalHeader.SizeOfImage = FH3_IMAGE_SIZE;
    return image;
}

/* The factories' pages as code is mapped (execute-read), with `wrong` (an offset into the 0x1b bytes of site `which`, 1 Logon,
   2 Lsp; 0 none) set to `value`. */
static void image_sites(unsigned char *image, int which, unsigned wrong, unsigned char value) {
    DWORD old;
    VirtualProtect(image + (LOGON_AT & ~0xfffu), 0x1000, PAGE_READWRITE, &old);
    VirtualProtect(image + (LSP_AT & ~0xfffu), 0x1000, PAGE_READWRITE, &old);
    memcpy(image + LOGON_AT, logon_site, sizeof(logon_site));
    memcpy(image + LSP_AT, lsp_site, sizeof(lsp_site));
    if (which == 1) image[LOGON_AT + wrong] = value;
    if (which == 2) image[LSP_AT + wrong] = value;
    VirtualProtect(image + (LOGON_AT & ~0xfffu), 0x1000, PAGE_EXECUTE_READ, &old);
    VirtualProtect(image + (LSP_AT & ~0xfffu), 0x1000, PAGE_EXECUTE_READ, &old);
}

/* The PE identity at `image`, looked up as azimuth_tls.c fi_eo_game_mapped does. */
static const FiGameProfile *select_from(const unsigned char *image) {
    IMAGE_DOS_HEADER dos;
    IMAGE_NT_HEADERS64 nt;
    if (!memory_read(image, &dos, sizeof(dos)) || dos.e_magic != IMAGE_DOS_SIGNATURE ||
        !memory_read(image + dos.e_lfanew, &nt, sizeof(nt)))
        return 0;
    return fi_game_profile_lookup(nt.FileHeader.TimeDateStamp, nt.OptionalHeader.SizeOfImage);
}

static int is(const unsigned char *at, const unsigned char *bytes, unsigned size) { return !memcmp(at, bytes, size); }

int main(void) {
    unsigned char *image = image_new();
    CHECK(image != 0);
    if (!image) return 1;
    image_sites(image, 0, 0, 0);
    const FiGameProfile *fh3 = select_from(image);
    unsigned rows = sizeof(fi_game_profiles) / sizeof(fi_game_profiles[0]);

    /* 1. detection: FH3's PE identity (TimeDateStamp 0x5b16ecca, SizeOfImage 0x5495000) selects the FH3 row, and only both */
    CHECK(rows == 3);
    CHECK(fh3 && fh3->id == FI_GAME_FH3 && !memcmp(fh3->name, "FH3", 4));
    CHECK(!fi_game_profile_lookup(FH3_TIMESTAMP, 0x3a18000u) && !fi_game_profile_lookup(0x565501edu, FH3_IMAGE_SIZE));
    CHECK(!fi_game_profile_lookup(FH3_TIMESTAMP + 1, FH3_IMAGE_SIZE) && !fi_game_profile_lookup(FH3_TIMESTAMP, FH3_IMAGE_SIZE + 0x1000));
    if (!fh3) return 1;
    CHECK(!wcscmp(fh3->title_section, L"title-4ce1dfab"));
    CHECK(!wcscmp(fh3->car_db, L"media\\stripped\\gamedbRC.slt"));
    CHECK(fh3->private_hopper == -1);
    /* the network, account and the launcher's seat only: no feature, no first-request row, no watch, no readiness, no Party
       GameSessionReady; its one Azimuth save row (OD-239 8) */
    CHECK(!fh3->launcher_captures && !fh3->launcher_folder && !fh3->patch_count && !fh3->watch_count && !fh3->ready_term_count && !fh3->screen_term_count);
    CHECK(!fh3->party_session_ready && fh3->azimuth_save_patch_count == 1);
    CHECK(fh3->hstring_create_rva == 0x2cf0ae0u && fh3->hstring_delete_iat_rva == 0x2cf0af0u);
    CHECK(fh3->udp_ports[0] == 5001 && fh3->udp_ports[1] == 5000);
    fi_game_selected = fh3;
    CHECK(fi_game_profile() == fh3);
    fi_game_selected = 0;
    /* FH2 keeps 5100 and no map row; FM5 no port, no map row */
    CHECK(fi_game_profiles[0].udp_ports[0] == 5100 && !fi_game_profiles[0].udp_ports[1] && !fi_game_profiles[0].map_patch_count);
    CHECK(!fi_game_profiles[1].udp_ports[0] && !fi_game_profiles[1].map_patch_count);

    /* 2. the two factory rows: test r9b,r9b + jz checked (5 bytes), only the jz's opcode changes (74 -> eb) */
    CHECK(fh3->map_patch_count == 2);
    static const struct { unsigned rva; unsigned char original[5], replacement[5]; } want[] = {
        {0x27aed11u, {0x45, 0x84, 0xc9, 0x74, 0x74}, {0x45, 0x84, 0xc9, 0xeb, 0x74}},
        {0x17b2251u, {0x45, 0x84, 0xc9, 0x74, 0x6f}, {0x45, 0x84, 0xc9, 0xeb, 0x6f}},
    };
    for (unsigned i = 0; i < 2 && i < fh3->map_patch_count; ++i) {
        const FiGamePatch *row = &fh3->map_patches[i];
        CHECK(row->rva == want[i].rva && row->size == 5 && row->rva + 3 == want[i].rva + 3);
        CHECK(is(row->original, want[i].original, 5) && is(row->replacement, want[i].replacement, 5));
        CHECK(row->rva + row->size <= fh3->image_size && row->what && row->what[0]);
    }
    CHECK(fh3->map_patches[0].rva + 3 == 0x27aed14u && fh3->map_patches[1].rva + 3 == 0x17b2254u); /* the batch list's jz RVAs */

    /* 3. the decision: NetMode=Proxy with the layer written and a server or a launcher start; never otherwise */
    CHECK(fi_game_map_rows_wanted(1, 1, 0) && fi_game_map_rows_wanted(1, 0, 1) && fi_game_map_rows_wanted(1, 1, 1));
    CHECK(!fi_game_map_rows_wanted(1, 0, 0) && !fi_game_map_rows_wanted(0, 1, 0) && !fi_game_map_rows_wanted(0, 0, 1) &&
          !fi_game_map_rows_wanted(0, 1, 1) && !fi_game_map_rows_wanted(0, 0, 0));

    /* 4. game_map_patches on the synthetic image */
    fi_game_selected = fh3;
    fi_game_selected_image = image;
    /* not towards the ForzaMP server: nothing written, the reason logged */
    logged[0] = 0;
    CHECK(game_map_patches(0) == 0);
    CHECK(strstr(logged, "GAME PATCH NOT APPLIED (not towards the ForzaMP server): FH3's map rows") != 0);
    CHECK(is(image + LOGON_AT, logon_site, sizeof(logon_site)) && is(image + LSP_AT, lsp_site, sizeof(lsp_site)));
    /* no image: nothing */
    fi_game_selected_image = 0;
    logged[0] = 0;
    CHECK(game_map_patches(1) == 0 && strstr(logged, "(no game image)") != 0);
    fi_game_selected_image = image;
    /* wanted: both jz become jmp, one byte each, nothing else; the pages stay execute-read */
    logged[0] = 0;
    CHECK(game_map_patches(1) == 1);
    CHECK(image[0x27aed14u] == 0xeb && image[0x17b2254u] == 0xeb);
    CHECK(is(image + LOGON_AT, logon_site, 0x14) && is(image + LOGON_AT + 0x15, logon_site + 0x15, sizeof(logon_site) - 0x15));
    CHECK(is(image + LSP_AT, lsp_site, 0x14) && is(image + LSP_AT + 0x15, lsp_site + 0x15, sizeof(lsp_site) - 0x15));
    CHECK(strstr(logged, "GAME PATCH: web services: the Logon provider factory") != 0 &&
          strstr(logged, "GAME PATCH: web services: the Lsp provider factory") != 0);
    {
        MEMORY_BASIC_INFORMATION info;
        CHECK(VirtualQuery(image + LOGON_AT, &info, sizeof(info)) && info.Protect == PAGE_EXECUTE_READ);
        CHECK(VirtualQuery(image + LSP_AT, &info, sizeof(info)) && info.Protect == PAGE_EXECUTE_READ);
    }
    /* a second time: already jmp, not the original bytes: refused, unchanged */
    logged[0] = 0;
    CHECK(game_map_patches(1) == 0 && strstr(logged, "GAME PATCH NOT APPLIED (unexpected bytes, none written)") != 0);
    CHECK(image[0x27aed14u] == 0xeb && image[0x17b2254u] == 0xeb);

    /* 5. the guards: any differing byte in either row's 5 (the test or the jz) refuses both rows; neither site is written */
    static const struct { int which; unsigned offset; unsigned char value; } wrong[] = {
        {1, 0x11, 0x44}, {1, 0x12, 0x85}, {1, 0x13, 0xc0}, {1, 0x14, 0x75}, {1, 0x15, 0x73},
        {2, 0x11, 0x44}, {2, 0x12, 0x85}, {2, 0x13, 0xc0}, {2, 0x14, 0xeb}, {2, 0x15, 0x74},
    };
    for (unsigned i = 0; i < sizeof(wrong) / sizeof(wrong[0]); ++i) {
        image_sites(image, wrong[i].which, wrong[i].offset, wrong[i].value);
        unsigned char logon[sizeof(logon_site)], lsp[sizeof(lsp_site)];
        memcpy(logon, image + LOGON_AT, sizeof(logon));
        memcpy(lsp, image + LSP_AT, sizeof(lsp));
        logged[0] = 0;
        CHECK(game_map_patches(1) == 0);
        CHECK(is(image + LOGON_AT, logon, sizeof(logon)) && is(image + LSP_AT, lsp, sizeof(lsp)));
        CHECK(strstr(logged, wrong[i].which == 1 ? "the Logon provider factory" : "the Lsp provider factory") != 0);
    }
    /* an unreadable site (its page reserved only): refused, the other one untouched */
    {
        unsigned char *bare = VirtualAlloc(0, FH3_IMAGE_SIZE, MEM_RESERVE, PAGE_NOACCESS);
        CHECK(bare && VirtualAlloc(bare + (LSP_AT & ~0xfffu), 0x1000, MEM_COMMIT, PAGE_READWRITE));
        if (bare) {
            memcpy(bare + LSP_AT, lsp_site, sizeof(lsp_site));
            fi_game_selected_image = bare;
            CHECK(game_map_patches(1) == 0 && is(bare + LSP_AT, lsp_site, sizeof(lsp_site)));
            VirtualFree(bare, 0, MEM_RELEASE);
        }
        fi_game_selected_image = image;
    }
    /* FH2 and FM5 have no map row: nothing is logged or written for them */
    for (unsigned g = 0; g < 2; ++g) {
        fi_game_selected = &fi_game_profiles[g];
        logged[0] = 0;
        CHECK(game_map_patches(1) == 0 && logged[0] == 0);
    }
    fi_game_selected = fh3;
    /* the first request writes no FH3 row (it has none there) and starts nothing */
    image_sites(image, 0, 0, 0);
    logged[0] = 0;
    game_first_request();
    CHECK(logged[0] == 0 && is(image + LOGON_AT, logon_site, sizeof(logon_site)) && is(image + LSP_AT, lsp_site, sizeof(lsp_site)));

    /* 6. the game's UDP ports and its socket (freeroam.c fr_bind) */
    CHECK(fi_game_udp_port(fh3, 5001) && fi_game_udp_port(fh3, 5000) && !fi_game_udp_port(fh3, 5100) && !fi_game_udp_port(fh3, 0));
    CHECK(fi_game_udp_port(&fi_game_profiles[0], 5100) && !fi_game_udp_port(&fi_game_profiles[0], 5001) &&
          !fi_game_udp_port(&fi_game_profiles[0], 0));
    CHECK(!fi_game_udp_port(&fi_game_profiles[1], 5100) && !fi_game_udp_port(&fi_game_profiles[1], 0));
    /* on a port: always taken; off a port: only while the current one is not on a port (FM5: every bind, as before) */
    CHECK(fi_game_socket_takes(1, 0) && fi_game_socket_takes(1, 1) && fi_game_socket_takes(0, 0) && !fi_game_socket_takes(0, 1));

    /* 7. OD-239 8 (owner, 2026-12-04): every session asks for the Azimuth save rows (one kind of profile, no modes). FH2, FM5
       and FH3: written over their exact bytes (1); no image, or bytes that differ (a build mismatch, or already written):
       refused (-1), nothing written, so the caller ends the game (azimuth_account_azimuth_save_refused). */
    {
        unsigned char *save_image = VirtualAlloc(0, 0x325df4u + 0x40, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE);
        CHECK(save_image != 0);
        for (unsigned g = 0; g < 3 && save_image; ++g) {
            const FiGamePatch *row = fi_game_profiles[g].azimuth_save_patches;
            fi_game_selected = &fi_game_profiles[g];
            fi_game_selected_image = 0;
            logged[0] = 0;
            CHECK(fi_game_azimuth_save() == -1 && strstr(logged, "AZIMUTH SAVE NOT APPLIED: no game image") != 0);
            memset(save_image, 0xcc, 0x325df4u + 0x40);
            memcpy(save_image + row->rva, row->original, row->size);
            save_image[row->rva + row->size - 1] ^= 0x01;
            fi_game_selected_image = save_image;
            logged[0] = 0;
            CHECK(fi_game_azimuth_save() == -1 && strstr(logged, "AZIMUTH SAVE NOT APPLIED (unexpected bytes, nothing written)") != 0);
            CHECK(save_image[row->rva] == row->original[0]);
            save_image[row->rva + row->size - 1] ^= 0x01;
            logged[0] = 0;
            CHECK(fi_game_azimuth_save() == 1 && strstr(logged, "AZIMUTH SAVE: Azimuth save: the profile's container is User_9000000000000") != 0);
            CHECK(is(save_image + row->rva, row->replacement, row->size));
            logged[0] = 0;
            CHECK(fi_game_azimuth_save() == -1 && is(save_image + row->rva, row->replacement, row->size)); /* already written */
        }
        if (save_image) VirtualFree(save_image, 0, MEM_RELEASE);
    }

    fi_game_selected = 0;
    fi_game_selected_image = 0;
    /* every row has its own identity */
    for (unsigned i = 0; i < rows; ++i)
        CHECK(fi_game_profile_lookup(fi_game_profiles[i].timestamp, fi_game_profiles[i].image_size) == &fi_game_profiles[i]);
    VirtualFree(image, 0, MEM_RELEASE);
    printf(failures ? "fh3_profile_test (4.0): %d failed\n" : "fh3_profile_test (4.0): ok\n", failures);
    return failures != 0;
}
