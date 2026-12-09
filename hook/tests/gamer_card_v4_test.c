/* 4.0 (owner, 2026-11-24): the PLAYER DETAILS intercept (src/games/fh2/gamer_card.c) built FI_V4 on a synthetic game image: the
   game's player card goes to the in-game overlay's gamercard column (fi_overlay_v4_open(2, xuid, NULL)); the game's own card
   when the overlay answers 0 (a XUID its view does not know, no launcher answering), when there is no overlay, or when the XUID
   cannot be read. No game file, install or live process. */
#include <windows.h>
#include <stdio.h>
#include <string.h>
#include "../src/games/fh2/gamer_card.c"

void memory_copy(void *to, const void *from, size_t size) { memcpy(to, from, size); }
int memory_equal(const void *a, const void *b, size_t size) { return memcmp(a, b, size) == 0; }
int memory_read(const void *at, void *out, size_t size) {
    SIZE_T got = 0;
    return at && ReadProcessMemory(GetCurrentProcess(), at, out, size, &got) && got == size;
}
void log_append(const char *s) { (void)s; }

/* the overlay: present or not, and what fi_overlay_v4_open answers */
static int overlay_present, open_answer;
static unsigned opens, legacy;
static unsigned open_kind;
static char open_xuid[32];
static int open_gamertag_null;
static int32_t test_open(uint32_t kind, const char *xuid, const char *gamertag) {
    ++opens;
    open_kind = kind;
    strncpy(open_xuid, xuid ? xuid : "", sizeof(open_xuid) - 1);
    open_gamertag_null = gamertag == 0;
    return open_answer;
}
static void test_player_card(const char *xuid, const char *gamertag) { (void)xuid, (void)gamertag; ++legacy; }
void *fi_launch_overlay_export(const char *name) {
    if (!overlay_present) return 0;
    if (!strcmp(name, "fi_overlay_v4_open")) return (void *)(uintptr_t)test_open;
    if (!strcmp(name, "fi_overlay_player_card")) return (void *)(uintptr_t)test_player_card; /* never asked by the 4.0 hook */
    return 0;
}

typedef struct { const wchar_t *text; UINT32 length; } TestString;
static const wchar_t *WINAPI test_raw_buffer(void *hstring, UINT32 *length) {
    const TestString *s = hstring;
    if (length) *length = s ? s->length : 0;
    return s ? s->text : 0;
}
static unsigned originals;
static void test_original(void *popup) { (void)popup; ++originals; }

static unsigned failures;
#define CHECK(x) do { if (!(x)) { ++failures; printf("FAIL line %u: %s\n", __LINE__, #x); } } while (0)

static void put(void *at, const void *pointer) { memcpy(at, &pointer, sizeof(pointer)); }

int main(void) {
    unsigned char *image = VirtualAlloc(0, FI_FH2_IMAGE_SIZE, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE);
    CHECK(image != 0);
    if (!image) return 1;
    IMAGE_DOS_HEADER *dos = (IMAGE_DOS_HEADER *)image;
    dos->e_magic = IMAGE_DOS_SIGNATURE;
    dos->e_lfanew = 0x80;
    IMAGE_NT_HEADERS64 *nt = (IMAGE_NT_HEADERS64 *)(image + 0x80);
    nt->Signature = IMAGE_NT_SIGNATURE;
    nt->FileHeader.Machine = IMAGE_FILE_MACHINE_AMD64;
    nt->FileHeader.TimeDateStamp = FI_FH2_TIMESTAMP;
    nt->OptionalHeader.Magic = IMAGE_NT_OPTIONAL_HDR64_MAGIC;
    nt->OptionalHeader.SizeOfImage = FI_FH2_IMAGE_SIZE;
    memcpy(image + GC_SHOW_RVA, gc_show_bytes, sizeof(gc_show_bytes));
    put(image + GC_SLOT_RVA, image + GC_SHOW_RVA);
    put(image + GC_RAW_BUFFER_IAT, (const void *)(uintptr_t)test_raw_buffer);

    fi_gamer_card_apply(image);
    void *slot = 0;
    memcpy(&slot, image + GC_SLOT_RVA, sizeof(slot));
    CHECK(slot == (void *)(uintptr_t)gc_show && gc_image == image);
    gc_original = test_original;

    unsigned char popup[0x480] = {0};
    TestString xuid = {L"2535100000000042", 16};
    put(popup + GC_XUID_OFFSET, &xuid);
    void *action = 0;
    /* the overlay opens the column: the game's card is not shown, +0x460 stays null (the popup closes next frame) */
    overlay_present = 1, open_answer = 1;
    gc_show(popup);
    memcpy(&action, popup + 0x460, sizeof(action));
    CHECK(opens == 1 && open_kind == 2 && !strcmp(open_xuid, "2535100000000042") && open_gamertag_null && originals == 0 && action == 0);
    /* the overlay cannot (a XUID its view does not know): the game's own card, as before */
    open_answer = 0;
    gc_show(popup);
    CHECK(opens == 2 && originals == 1);
    /* a XUID that is not 1-20 digits: never sent to the overlay; the game's card */
    open_answer = 1;
    TestString bad = {L"25351x0000000042", 16};
    put(popup + GC_XUID_OFFSET, &bad);
    gc_show(popup);
    CHECK(opens == 2 && originals == 2);
    /* no XUID string, no popup: the game's card (its own handling) */
    put(popup + GC_XUID_OFFSET, 0);
    gc_show(popup);
    CHECK(opens == 2 && originals == 3);
    /* the import gone: the game's card */
    put(popup + GC_XUID_OFFSET, &xuid);
    put(image + GC_RAW_BUFFER_IAT, 0);
    gc_show(popup);
    CHECK(opens == 2 && originals == 4);
    put(image + GC_RAW_BUFFER_IAT, (const void *)(uintptr_t)test_raw_buffer);
    /* no overlay: the game's card; the 3.x export is never used by the 4.0 hook */
    overlay_present = 0;
    gc_show(popup);
    CHECK(opens == 2 && originals == 5 && legacy == 0);

    printf(failures ? "gamer_card_v4_test: %u FAILED\n" : "gamer_card_v4_test: all ok\n", failures);
    return failures ? 1 : 0;
}
