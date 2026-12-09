/* ForzaMP hook, GPL-3.0-or-later (see LICENSE).

   Every byte the hook writes at start, checked on the player's real files (read only): built
   for Windows by tests/game_patch_test.py and run there or under wine.
   azimuth.exe and the game's forza_durango_release_final.exe are laid out as Windows maps them
   (sections at their RVAs, base relocations applied for the address they land at, the game's
   ws2_32 imports bound), a copy of each is kept, and the --test build of the hook
   (forzamp-test.dll) writes into them what it writes at start (Fh2TestApplyHost,
   Fh2TestApplyGame). Then:
   - every step found the bytes it expects and wrote (the patch verification against the
     real images);
   - every changed byte lies in a site of tests/fi-sites.tsv (nothing written that is not
     declared) and every declared start site changed;
   - no changed byte lies in a site of ExtraOptions 0.2.98 (tests/eo098-sites.tsv), host or
     game: ExtraOptions, which patches after us and refuses everything on one unexpected byte,
     always finds its own sites as the game shipped them.
   Usage: game_patch_test.exe <forzamp-test.dll> <azimuth.exe> <game exe> <eo098-sites.tsv>
          <fi-sites.tsv> [<dump file>] */
#include <windows.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

typedef unsigned (*ApplyFn)(void *);

static int failures;

static void check(int ok, const char *what) {
    printf("  %-70s %s\n", what, ok ? "ok" : "FAIL");
    if (!ok) {
        ++failures;
    }
}

typedef struct {
    char image[16]; /* game, host (1.0.4, OD-143), host-0.9.x (older builds: not mapped by this test) */
    unsigned rva, size;
    char kind[40], id[80];
} Site;

static Site *load_sites(const char *path, unsigned *count) {
    FILE *f = fopen(path, "rb");
    unsigned capacity = 512;
    Site *sites = calloc(capacity, sizeof(Site));
    char line[512];
    *count = 0;
    if (!f) {
        return sites;
    }
    while (fgets(line, sizeof(line), f)) {
        Site s;
        memset(&s, 0, sizeof(s));
        if (line[0] == '#' || line[0] == '\r' || line[0] == '\n') {
            continue;
        }
        if (sscanf(line, "%15s %x %x %39s %79s", s.image, &s.rva, &s.size, s.kind, s.id) < 4) {
            continue;
        }
        if (*count == capacity) {
            capacity *= 2;
            sites = realloc(sites, capacity * sizeof(Site));
        }
        sites[(*count)++] = s;
    }
    fclose(f);
    return sites;
}

/* The file laid out at its RVAs in fresh memory, relocated to that address; the game's ws2_32
   imports bound to Windows' own (freeroam.c redirects some of them). */
static unsigned char *map_image(const char *path, unsigned *image_size, int bind_ws2) {
    FILE *file = fopen(path, "rb");
    if (!file) {
        return 0;
    }
    fseek(file, 0, SEEK_END);
    long size = ftell(file);
    fseek(file, 0, SEEK_SET);
    unsigned char *raw = malloc((size_t)size);
    if (!raw || fread(raw, 1, (size_t)size, file) != (size_t)size) {
        fclose(file);
        return 0;
    }
    fclose(file);
    IMAGE_NT_HEADERS64 *nt = (IMAGE_NT_HEADERS64 *)(raw + ((IMAGE_DOS_HEADER *)raw)->e_lfanew);
    unsigned char *image = VirtualAlloc(0, nt->OptionalHeader.SizeOfImage, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE);
    if (!image) {
        free(raw);
        return 0;
    }
    memcpy(image, raw, nt->OptionalHeader.SizeOfHeaders);
    IMAGE_SECTION_HEADER *section = IMAGE_FIRST_SECTION(nt);
    for (unsigned i = 0; i < nt->FileHeader.NumberOfSections; ++i, ++section) {
        DWORD n = section->SizeOfRawData < section->Misc.VirtualSize ? section->SizeOfRawData : section->Misc.VirtualSize;
        memcpy(image + section->VirtualAddress, raw + section->PointerToRawData, n);
    }
    unsigned long long delta = (unsigned long long)(uintptr_t)image - nt->OptionalHeader.ImageBase;
    IMAGE_DATA_DIRECTORY relocations = nt->OptionalHeader.DataDirectory[IMAGE_DIRECTORY_ENTRY_BASERELOC];
    for (unsigned at = 0; relocations.VirtualAddress && at + 8 <= relocations.Size;) {
        IMAGE_BASE_RELOCATION *block = (IMAGE_BASE_RELOCATION *)(image + relocations.VirtualAddress + at);
        if (block->SizeOfBlock < 8) {
            break;
        }
        WORD *entries = (WORD *)(block + 1);
        for (unsigned k = 0; k < (block->SizeOfBlock - 8) / 2; ++k) {
            if (entries[k] >> 12 == IMAGE_REL_BASED_DIR64) {
                *(unsigned long long *)(image + block->VirtualAddress + (entries[k] & 0xfff)) += delta;
            }
        }
        at += block->SizeOfBlock;
    }
    IMAGE_DATA_DIRECTORY imports = nt->OptionalHeader.DataDirectory[IMAGE_DIRECTORY_ENTRY_IMPORT];
    for (IMAGE_IMPORT_DESCRIPTOR *d = (IMAGE_IMPORT_DESCRIPTOR *)(image + imports.VirtualAddress);
         bind_ws2 && imports.VirtualAddress && d->Name; ++d) {
        if (_stricmp((const char *)(image + d->Name), "ws2_32.dll")) {
            continue;
        }
        HMODULE ws2 = LoadLibraryA("ws2_32.dll");
        ULONGLONG *names = (ULONGLONG *)(image + (d->OriginalFirstThunk ? d->OriginalFirstThunk : d->FirstThunk));
        ULONGLONG *table = (ULONGLONG *)(image + d->FirstThunk);
        for (unsigned k = 0; names[k]; ++k) {
            FARPROC f = IMAGE_SNAP_BY_ORDINAL64(names[k])
                            ? GetProcAddress(ws2, (LPCSTR)(uintptr_t)IMAGE_ORDINAL64(names[k]))
                            : GetProcAddress(ws2, (const char *)((IMAGE_IMPORT_BY_NAME *)(image + names[k]))->Name);
            table[k] = (ULONGLONG)(uintptr_t)f;
        }
    }
    *image_size = nt->OptionalHeader.SizeOfImage;
    free(raw);
    return image;
}

static int in_sites(const Site *sites, unsigned count, const char *image, unsigned rva, unsigned end, int contained,
                    const Site **hit) {
    for (unsigned i = 0; i < count; ++i) {
        const Site *s = &sites[i];
        if (strcmp(s->image, image)) {
            continue;
        }
        int overlaps = rva < s->rva + s->size && s->rva < end;
        int inside = rva >= s->rva && end <= s->rva + s->size;
        if (contained ? inside : overlaps) {
            if (hit) {
                *hit = s;
            }
            return 1;
        }
    }
    return 0;
}

/* The changed ranges between `before` and `after`, each checked against both lists. */
static void compare(const char *image, const unsigned char *before, const unsigned char *after, unsigned size,
                    const Site *eo, unsigned eo_count, const Site *fi, unsigned fi_count, FILE *dump,
                    unsigned *changed_ranges, int *eo_clean, int *declared) {
    *changed_ranges = 0;
    *eo_clean = 1;
    *declared = 1;
    for (unsigned at = 0; at < size;) {
        if (before[at] == after[at]) {
            ++at;
            continue;
        }
        unsigned end = at + 1;
        while (end < size && before[end] != after[end]) {
            ++end;
        }
        ++*changed_ranges;
        const Site *hit = 0;
        if (in_sites(eo, eo_count, image, at, end, 0, &hit)) {
            *eo_clean = 0;
            printf("    %s 0x%x +%u is inside ExtraOptions' %s\n", image, at, end - at, hit->id);
        }
        if (!in_sites(fi, fi_count, image, at, end, 1, &hit)) {
            *declared = 0;
            printf("    %s 0x%x +%u is not a declared site\n", image, at, end - at);
        }
        if (dump) {
            fprintf(dump, "%s\t0x%x\t0x%x\n", image, at, end - at);
        }
        at = end;
    }
}

/* Every declared site of `image` written at start ("start" in its kind) changed somewhere. */
static int declared_changed(const char *image, const unsigned char *before, const unsigned char *after,
                            const Site *fi, unsigned fi_count) {
    int all = 1;
    for (unsigned i = 0; i < fi_count; ++i) {
        const Site *s = &fi[i];
        if (strcmp(s->image, image) || !strstr(s->kind, "start")) {
            continue;
        }
        int changed = memcmp(before + s->rva, after + s->rva, s->size) != 0;
        if (!changed) {
            printf("    %s 0x%x %s did not change (its bytes were not as expected?)\n", image, s->rva, s->id);
            all = 0;
        }
    }
    return all;
}

int main(int argc, char **argv) {
    if (argc < 6) {
        fprintf(stderr, "usage: game_patch_test <forzamp-test.dll> <azimuth.exe> <game exe> <eo098-sites.tsv> "
                        "<fi-sites.tsv> [dump]\n");
        return 2;
    }
    unsigned eo_count, fi_count;
    Site *eo = load_sites(argv[4], &eo_count), *fi = load_sites(argv[5], &fi_count);
    unsigned eo_host = 0, eo_game = 0;
    for (unsigned i = 0; i < eo_count; ++i) {
        eo_host += !strcmp(eo[i].image, "host");
        eo_game += !strcmp(eo[i].image, "game");
    }
    printf("ExtraOptions 0.2.98 sites: %u game, %u host; ours declared: %u\n", eo_game, eo_host, fi_count);
    check(eo_game == 140, "tests/eo098-sites.tsv has ExtraOptions' 140 game sites");
    check(eo_host >= 7, "and its host sites (IAT, TLS loader, caller, save checks)");
    HMODULE dll = LoadLibraryA(argv[1]);
    ApplyFn apply_host = dll ? (ApplyFn)(uintptr_t)GetProcAddress(dll, "Fh2TestApplyHost") : 0;
    ApplyFn apply_game = dll ? (ApplyFn)(uintptr_t)GetProcAddress(dll, "Fh2TestApplyGame") : 0;
    check(apply_host && apply_game, "forzamp-test.dll loads with its test entry points");
    if (!apply_host || !apply_game) {
        printf("%d failed\n", failures);
        return 1;
    }
    FILE *dump = argc > 6 ? fopen(argv[6], "wb") : 0;

    unsigned host_size = 0, game_size = 0;
    unsigned char *host = map_image(argv[2], &host_size, 0);
    check(host != 0, "azimuth.exe mapped and relocated");
    if (host) {
        unsigned char *before = malloc(host_size);
        memcpy(before, host, host_size);
        unsigned done = apply_host(host);
        check((done & 1) != 0, "host: placement and tiled-write patches found their bytes and applied");
        check((done & 2) != 0, "host: CoCreateInstance hook found its bytes and applied");
        check((done & 4) != 0, "host: the 4 LocalUser getter slots held their functions and were replaced");
        unsigned ranges;
        int clean, declared;
        compare("host", before, host, host_size, eo, eo_count, fi, fi_count, dump, &ranges, &clean, &declared);
        printf("  host: %u changed ranges\n", ranges);
        check(clean, "host: no byte of ExtraOptions' sites changed (IAT, TLS loader, caller, saves)");
        check(declared, "host: every changed byte is a declared site of tests/fi-sites.tsv");
        check(declared_changed("host", before, host, fi, fi_count), "host: every declared start site was written");
        free(before);
    }
    unsigned char *game = map_image(argv[3], &game_size, 1);
    check(game != 0, "the game image mapped, relocated, ws2_32 imports bound");
    if (game) {
        unsigned char *before = malloc(game_size);
        memcpy(before, game, game_size);
        unsigned done = apply_game(game);
        check((done & 1) != 0, "game: Storm Island's licence statement found its bytes and applied");
        check((done & 2) != 0, "game: free roam's Winsock imports redirected");
        check((done & 4) != 0, "game: the car update and animation event prologues as expected; detours in");
        check((done & 8) != 0, "game: main update readiness detour found the expected bytes");
        check((done & 16) != 0, "game: remote livery queue boundary found the expected ABI and bytes");
        check((done & 32) != 0, "game: livery share preview and Create stub detours found their bytes (T19)");
        unsigned ranges;
        int clean, declared;
        compare("game", before, game, game_size, eo, eo_count, fi, fi_count, dump, &ranges, &clean, &declared);
        printf("  game: %u changed ranges\n", ranges);
        check(clean, "game: no byte of ExtraOptions' 140 sites changed");
        check(declared, "game: every changed byte is a declared site of tests/fi-sites.tsv");
        check(declared_changed("game", before, game, fi, fi_count), "game: every declared start site was written");
        free(before);
    }
    if (dump) {
        fclose(dump);
    }
    printf(failures ? "%d failed\n" : "all ok\n", failures);
    return failures != 0;
}
