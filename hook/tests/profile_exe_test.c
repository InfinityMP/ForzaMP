/* src/core/game_profile.h against the real game executables, read only (T-1109-FH3EO, ported to the 4.0 line for
   the FH3 list): each file's PE identity selects its row, and every patch row of that row (first request,
   Azimuth save and, in the 4.0 hook, map rows) finds its exact original bytes at its RVA in the file; applied with
   fi_game_patches_apply to a copy of the bytes around it, the copy reads the replacement and nothing else changes, and a
   second time is refused. FH3's HSTRING IAT slots name combase's WindowsCreateString and WindowsDeleteString. Built with
   -DFI_V4=1 (tests/profile_exe_test.py): the 4.0 hook, the only one with an FH3 row. The files are only read; nothing is
   launched. */
#include "../src/core/forzamp_base.h"
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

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
static int fake_write(unsigned char *address, const unsigned char *bytes, size_t size) {
    memcpy(address, bytes, size);
    return 1;
}

static unsigned char *read_file(const char *path, size_t *size) {
    FILE *file = fopen(path, "rb");
    if (!file) return 0;
    fseek(file, 0, SEEK_END);
    long length = ftell(file);
    fseek(file, 0, SEEK_SET);
    unsigned char *data = length > 0 ? malloc((size_t)length) : 0;
    if (data && fread(data, 1, (size_t)length, file) != (size_t)length) {
        free(data);
        data = 0;
    }
    fclose(file);
    *size = data ? (size_t)length : 0;
    return data;
}

/* The file offset of `rva` with at least `size` bytes of raw data there, or 0. */
static size_t file_offset(size_t length, const IMAGE_NT_HEADERS64 *nt, unsigned rva, unsigned size) {
    const IMAGE_SECTION_HEADER *section = IMAGE_FIRST_SECTION(nt);
    for (unsigned i = 0; i < nt->FileHeader.NumberOfSections; ++i, ++section) {
        if (rva >= section->VirtualAddress && rva + size <= section->VirtualAddress + section->SizeOfRawData) {
            size_t offset = section->PointerToRawData + (rva - section->VirtualAddress);
            return offset + size <= length ? offset : 0;
        }
    }
    return 0;
}

static void check_rows(const char *kind, const unsigned char *data, size_t length, const IMAGE_NT_HEADERS64 *nt,
                       const FiGamePatch *rows, unsigned count) {
    for (unsigned i = 0; i < count; ++i) {
        const FiGamePatch *patch = &rows[i];
        enum { AROUND = 32 };
        size_t offset = file_offset(length, nt, patch->rva - AROUND, patch->size + 2 * AROUND);
        int found = offset && !memcmp(data + offset + AROUND, patch->original, patch->size);
        printf("  %s 0x%08x +%u %s: %s\n", kind, patch->rva, patch->size, patch->what,
               found ? "original bytes found" : "NOT the original bytes");
        CHECK(found);
        if (!found) continue;
        unsigned char copy[15 + 2 * AROUND];
        unsigned failed = 0;
        memcpy(copy, data + offset, patch->size + 2 * AROUND);
        /* the row alone, at its place in the copy (the image pointer is the copy minus the row's RVA) */
        FiGamePatch row = *patch;
        row.rva = AROUND;
        CHECK(fi_game_patches_apply(fake_read, fake_write, copy, &row, 1, &failed) == 1);
        CHECK(!memcmp(copy + AROUND, patch->replacement, patch->size));
        CHECK(!memcmp(copy, data + offset, AROUND) &&
              !memcmp(copy + AROUND + patch->size, data + offset + AROUND + patch->size, AROUND));
        CHECK(fi_game_patches_apply(fake_read, fake_write, copy, &row, 1, &failed) == 0); /* a second time: refused */
    }
}

/* the import name the IAT slot at `rva` names in the unbound file (hint, then the name), or "" */
static const char *iat_name(const unsigned char *data, size_t length, const IMAGE_NT_HEADERS64 *nt, unsigned rva) {
    size_t offset = file_offset(length, nt, rva, 8);
    if (!offset) return "";
    unsigned long long thunk = 0;
    memcpy(&thunk, data + offset, 8);
    if (!thunk || thunk >> 63 || thunk > 0xffffffffull) return "";
    size_t name = file_offset(length, nt, (unsigned)thunk + 2, 32);
    return name ? (const char *)data + name : "";
}

static void check_exe(const char *path) {
    size_t length = 0;
    unsigned char *data = read_file(path, &length);
    CHECK(data && length > 0x1000);
    if (!data || length <= 0x1000) return;
    const IMAGE_DOS_HEADER *dos = (const IMAGE_DOS_HEADER *)data;
    CHECK(dos->e_magic == IMAGE_DOS_SIGNATURE && dos->e_lfanew > 0 && (size_t)dos->e_lfanew + sizeof(IMAGE_NT_HEADERS64) < length);
    const IMAGE_NT_HEADERS64 *nt = (const IMAGE_NT_HEADERS64 *)(data + dos->e_lfanew);
    const FiGameProfile *game = fi_game_profile_lookup(nt->FileHeader.TimeDateStamp, nt->OptionalHeader.SizeOfImage);
    printf("%s: TimeDateStamp 0x%08x SizeOfImage 0x%x -> %s\n", path, (unsigned)nt->FileHeader.TimeDateStamp,
           (unsigned)nt->OptionalHeader.SizeOfImage, game ? game->name : "no row");
    CHECK(game != 0);
    if (game) {
        check_rows("first request", data, length, nt, game->patches, game->patch_count);
        check_rows("azimuth save", data, length, nt, game->azimuth_save_patches, game->azimuth_save_patch_count);
        check_rows("map", data, length, nt, game->map_patches, game->map_patch_count);
        if (game->id == FI_GAME_FH3) {
            const char *create = iat_name(data, length, nt, game->hstring_create_rva);
            const char *destroy = iat_name(data, length, nt, game->hstring_delete_iat_rva);
            printf("  IAT 0x%08x %s, 0x%08x %s\n", game->hstring_create_rva, create, game->hstring_delete_iat_rva, destroy);
            CHECK(!strcmp(create, "WindowsCreateString") && !strcmp(destroy, "WindowsDeleteString"));
            CHECK(game->map_patch_count == 2);
        }
    }
    free(data);
}

int main(int argc, char **argv) {
    CHECK(argc >= 2);
    for (int i = 1; i < argc; ++i) check_exe(argv[i]);
    printf(failures ? "profile_exe_test: %d failed\n" : "profile_exe_test: ok\n", failures);
    return failures != 0;
}
