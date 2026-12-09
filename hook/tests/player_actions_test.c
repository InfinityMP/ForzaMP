/* OD-193 F-2: the game's PLAYER ACTIONS friend and report items (src/games/fh2/player_actions.c) on a
   synthetic game image: the build, byte and slot guards (each refuses on its own, and nothing is
   written then), what is written, the labels, the items for each launcher state, the selection of
   our ids (never to the game's dispatch), the REPORT reasons sub-list, the answers in the game's
   message popup and FriendsModule's refresh. With a path to forza_durango_release_final.exe it also
   maps that file (read only, relocated in this process) and checks that every guard accepts the real
   bytes. Synthetic XUIDs only; no install, no live game. */
#include <windows.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include "../src/games/fh2/player_actions.c"
#include "../src/core/detour.c"

void memory_copy(void *to, const void *from, size_t size) { memmove(to, from, size); }
int memory_equal(const void *a, const void *b, size_t size) { return memcmp(a, b, size) == 0; }
int memory_read(const void *at, void *out, size_t size) {
    if (!at) return 0;
    memcpy(out, at, size);
    return 1;
}
int memory_read_pointer(const void *at, void **value) { return memory_read(at, value, sizeof(*value)) && *value; }
static char test_log[4096];
void log_append(const char *s) { strncat(test_log, s, sizeof(test_log) - strlen(test_log) - 1); }
static int portuguese;
int azimuth_lang_portuguese(void) { return portuguese; }
static unsigned long long own_xuid = 2535100000000001ull;
unsigned long long azimuth_account_xuid_value(void) { return own_xuid; }

/* the overlay: absent, started without the player exports, or with them */
static int overlay_started, overlay_players;
static uint32_t answer_state;
static unsigned state_asks;
static uint32_t act_answer = 77, acts, act_kind, act_reason;
static uint64_t act_xuid;
static int32_t result_got;
static uint32_t result_value, result_state;
static uint32_t test_state(uint64_t xuid) { (void)xuid; ++state_asks; return answer_state; }
static uint32_t test_act(uint64_t xuid, uint32_t kind, uint32_t reason) {
    ++acts;
    act_xuid = xuid;
    act_kind = kind;
    act_reason = reason;
    return act_answer;
}
static int32_t test_result(uint32_t id, uint32_t *result, uint32_t *state) {
    if (id != act_answer) return -1;
    if (result_got == 1) {
        *result = result_value;
        *state = result_state;
    }
    return result_got;
}
static void test_start(void) {}
void *fi_launch_overlay_export(const char *name) {
    if (!overlay_started) return 0;
    if (!strcmp(name, "fi_overlay_start")) return (void *)(uintptr_t)test_start;
    if (!overlay_players) return 0;
    if (!strcmp(name, "fi_overlay_player_state")) return (void *)(uintptr_t)test_state;
    if (!strcmp(name, "fi_overlay_player_action")) return (void *)(uintptr_t)test_act;
    if (!strcmp(name, "fi_overlay_player_result")) return (void *)(uintptr_t)test_result;
    return 0;
}

static unsigned failures;
#define CHECK(x) do { if (!(x)) { ++failures; printf("FAIL line %u: %s\n", __LINE__, #x); } } while (0)

static void put(void *at, const void *pointer) { memcpy(at, &pointer, sizeof(pointer)); }

static unsigned char *synthetic_game(void) {
    unsigned char *image = VirtualAlloc(0, FI_FH2_IMAGE_SIZE, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE);
    if (!image) return 0;
    IMAGE_DOS_HEADER *dos = (IMAGE_DOS_HEADER *)image;
    dos->e_magic = IMAGE_DOS_SIGNATURE;
    dos->e_lfanew = 0x80;
    IMAGE_NT_HEADERS64 *nt = (IMAGE_NT_HEADERS64 *)(image + 0x80);
    nt->Signature = IMAGE_NT_SIGNATURE;
    nt->FileHeader.Machine = IMAGE_FILE_MACHINE_AMD64;
    nt->FileHeader.TimeDateStamp = FI_FH2_TIMESTAMP;
    nt->OptionalHeader.Magic = IMAGE_NT_OPTIONAL_HDR64_MAGIC;
    nt->OptionalHeader.SizeOfImage = FI_FH2_IMAGE_SIZE;
    memcpy(image + PA_TEXT_RVA, pa_text_bytes, sizeof(pa_text_bytes));
    memcpy(image + PA_COMMIT_RVA, pa_commit_bytes, sizeof(pa_commit_bytes));
    memcpy(image + PA_SELECT_RVA, pa_select_bytes, sizeof(pa_select_bytes));
    memcpy(image + PA_FRAME_RVA, pa_frame_bytes, sizeof(pa_frame_bytes));
    memcpy(image + PA_ITEM_RVA, pa_item_bytes, sizeof(pa_item_bytes));
    memcpy(image + PA_APPEND_RVA, pa_append_bytes, sizeof(pa_append_bytes));
    memcpy(image + PA_LOC_RVA, pa_loc_bytes, sizeof(pa_loc_bytes));
    memcpy(image + PA_MESSAGE_RVA, pa_message_bytes, sizeof(pa_message_bytes));
    memcpy(image + PA_REBUILD_RVA, pa_rebuild_bytes, sizeof(pa_rebuild_bytes));
    memcpy(image + PA_FRIENDS_UPDATE_RVA, pa_friends_bytes, sizeof(pa_friends_bytes));
    put(image + PA_FRAME_SLOT_RVA, image + PA_FRAME_RVA);
    put(image + PA_ANSWER_SLOT_RVA, image + PA_ANSWER_RVA);
    put(image + PA_FRIENDS_SLOT_RVA, image + PA_FRIENDS_UPDATE_RVA);
    return image;
}

static void check_guard_byte(unsigned char *image, unsigned rva) {
    image[rva] ^= 0x5a;
    CHECK(!pa_image_ok(image));
    image[rva] ^= 0x5a;
    CHECK(pa_image_ok(image));
}

static int is_jump_to(const unsigned char *at, const void *target) {
    uintptr_t to = 0;
    memcpy(&to, at + 6, sizeof(to));
    return at[0] == 0xff && at[1] == 0x25 && !at[2] && !at[3] && !at[4] && !at[5] && to == (uintptr_t)target;
}

/* ---- the game's objects and functions, in place of the synthetic image's code */

/* a refcounted object: vtable, then a count (CLocString: table name and key; item: id) */
typedef struct {
    void **vtable;
    volatile LONG refs;
    const char *table;
    unsigned key;
    int id;
    void *held; /* an item's label */
} TestObject;
static unsigned releases, live_objects;
static void test_release(void *object) {
    ++releases;
    if (--((TestObject *)object)->refs == 0) {
        --live_objects;
        if (((TestObject *)object)->held) test_release(((TestObject *)object)->held);
        free(object);
    }
}
static void *test_object_vtable[8] = {0, 0, 0, (void *)(uintptr_t)test_release};
static TestObject *test_new(const char *table, unsigned key, int id) {
    TestObject *o = calloc(1, sizeof(*o));
    o->vtable = test_object_vtable;
    o->refs = 1;
    o->table = table;
    o->key = key;
    o->id = id;
    ++live_objects;
    return o;
}

static void **test_loc(void **out, const char *table, unsigned key) {
    *out = test_new(table, key, 0);
    return out;
}
static void **test_item(void **out, int *id, void **label) {
    TestObject *l = *label;
    ++l->refs; /* the item keeps its label */
    TestObject *item = test_new(l->table, l->key, *id);
    item->held = l;
    *out = item;
    return out;
}
/* the collection the builder made: its list at +0x38, refcount at +0x10 */
static unsigned char test_collection[0x80];
static unsigned appended_count;
static int appended_ids[16];
static unsigned appended_keys[16];
static void test_append(void *popup, void **collection, void **item) {
    TestObject *it = *item;
    uint32_t mask = 0;
    memcpy(&mask, (unsigned char *)popup + PA_MASK, 4);
    CHECK(*collection == test_collection);
    if ((mask & (uint32_t)it->id) && appended_count < 16) {
        appended_ids[appended_count] = it->id;
        appended_keys[appended_count++] = it->key;
    }
    --*(volatile LONG *)(test_collection + PA_REFCOUNT);
    test_release(it);
}
static unsigned commits;
static void test_commit_original(void *popup, void *list) {
    (void)popup;
    CHECK(list == 0 || list == test_collection + PA_LIST_IN_COLLECTION);
    ++commits;
}
static unsigned rebuilds;
static void *rebuild_list = test_collection + PA_LIST_IN_COLLECTION;
static void test_rebuild(void *popup, unsigned char first) {
    CHECK(first == 0);
    ++rebuilds;
    appended_count = 0;
    pa_commit(popup, rebuild_list); /* the game's builder ends with the commit */
}
/* the selection: as the game, the chosen item's id goes to +0x4c8; a native one is dispatched */
static int chosen_id;
static unsigned dispatches;
static void test_select_original(void *popup, unsigned char confirmed) {
    (void)confirmed;
    memcpy((unsigned char *)popup + PA_SELECTED, &chosen_id, 4);
    if (chosen_id >= 1 && chosen_id <= 0x1000) ++dispatches;
}
static unsigned frames;
static void test_frame_original(void *popup) { (void)popup; ++frames; }
static unsigned char test_message_popup[0x300];
static unsigned messages;
static unsigned message_title_key, message_body_key;
static const char *message_body_table;
static void *test_message(void *parent, void **title, void **body, int type) {
    (void)parent;
    CHECK(type == 0);
    ++messages;
    message_title_key = ((TestObject *)*title)->key;
    message_body_key = ((TestObject *)*body)->key;
    message_body_table = ((TestObject *)*body)->table;
    memset(test_message_popup, 0, sizeof(test_message_popup));
    return test_message_popup;
}
static unsigned friends_updates;
static void test_friends_original(void *module) { (void)module; ++friends_updates; }

/* the target: entry+0x78 a player whose vtable +0x38 answers its XUID */
typedef struct {
    void **vtable;
    uint64_t xuid;
} TestPlayer;
static uint64_t test_player_xuid(void *player) { return ((TestPlayer *)player)->xuid; }
static void *test_player_vtable[8] = {0, 0, 0, 0, 0, 0, 0, (void *)(uintptr_t)test_player_xuid};

static void reset_counts(void) {
    appended_count = 0;
    commits = rebuilds = dispatches = messages = acts = state_asks = 0;
}

/* The real file mapped as the loader would (sections, then the DIR64 relocations). */
static int real_image_ok(const wchar_t *path) {
    HANDLE file = CreateFileW(path, GENERIC_READ, FILE_SHARE_READ, 0, OPEN_EXISTING, 0, 0);
    if (file == INVALID_HANDLE_VALUE) return -1;
    LARGE_INTEGER size;
    GetFileSizeEx(file, &size);
    unsigned char *raw = VirtualAlloc(0, (SIZE_T)size.QuadPart, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE);
    DWORD got = 0, total = 0;
    while (raw && total < (DWORD)size.QuadPart && ReadFile(file, raw + total, (DWORD)size.QuadPart - total, &got, 0) && got) {
        total += got;
    }
    CloseHandle(file);
    if (!raw || total != (DWORD)size.QuadPart) return -1;
    IMAGE_NT_HEADERS64 *nt = (IMAGE_NT_HEADERS64 *)(raw + ((IMAGE_DOS_HEADER *)raw)->e_lfanew);
    unsigned char *image = VirtualAlloc(0, nt->OptionalHeader.SizeOfImage, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE);
    if (!image) return -1;
    memcpy(image, raw, nt->OptionalHeader.SizeOfHeaders);
    IMAGE_SECTION_HEADER *section = IMAGE_FIRST_SECTION(nt);
    for (unsigned i = 0; i < nt->FileHeader.NumberOfSections; ++i) {
        DWORD n = section[i].SizeOfRawData < section[i].Misc.VirtualSize || !section[i].Misc.VirtualSize
                      ? section[i].SizeOfRawData
                      : section[i].Misc.VirtualSize;
        if (section[i].PointerToRawData && n) memcpy(image + section[i].VirtualAddress, raw + section[i].PointerToRawData, n);
    }
    long long delta = (long long)((uintptr_t)image - nt->OptionalHeader.ImageBase);
    IMAGE_DATA_DIRECTORY reloc = nt->OptionalHeader.DataDirectory[IMAGE_DIRECTORY_ENTRY_BASERELOC];
    unsigned char *block = image + reloc.VirtualAddress, *end = block + reloc.Size;
    while (block < end) {
        IMAGE_BASE_RELOCATION *b = (IMAGE_BASE_RELOCATION *)block;
        if (b->SizeOfBlock < sizeof(*b)) break;
        WORD *entry = (WORD *)(b + 1);
        for (unsigned i = 0; i < (b->SizeOfBlock - sizeof(*b)) / 2; ++i) {
            if ((entry[i] >> 12) == IMAGE_REL_BASED_DIR64) {
                unsigned long long *at = (unsigned long long *)(image + b->VirtualAddress + (entry[i] & 0xfff));
                *at += (unsigned long long)delta;
            }
        }
        block += b->SizeOfBlock;
    }
    int ok = pa_image_ok(image);
    VirtualFree(image, 0, MEM_RELEASE);
    VirtualFree(raw, 0, MEM_RELEASE);
    return ok;
}

int main(int argc, char **argv) {
    unsigned char *image = synthetic_game();
    CHECK(image != 0);
    if (!image) return 1;
    IMAGE_NT_HEADERS64 *nt = (IMAGE_NT_HEADERS64 *)(image + 0x80);

    /* the guards: the build, then every checked byte and slot refuses on its own */
    CHECK(pa_image_ok(image));
    CHECK(!pa_image_ok(0));
    nt->FileHeader.TimeDateStamp ^= 1; CHECK(!pa_image_ok(image)); nt->FileHeader.TimeDateStamp ^= 1;
    nt->OptionalHeader.SizeOfImage += 0x1000; CHECK(!pa_image_ok(image)); nt->OptionalHeader.SizeOfImage -= 0x1000;
    struct { unsigned rva; size_t size; } sites[] = {
        {PA_TEXT_RVA, sizeof(pa_text_bytes)},       {PA_COMMIT_RVA, sizeof(pa_commit_bytes)},
        {PA_SELECT_RVA, sizeof(pa_select_bytes)},   {PA_FRAME_RVA, sizeof(pa_frame_bytes)},
        {PA_ITEM_RVA, sizeof(pa_item_bytes)},       {PA_APPEND_RVA, sizeof(pa_append_bytes)},
        {PA_LOC_RVA, sizeof(pa_loc_bytes)},         {PA_MESSAGE_RVA, sizeof(pa_message_bytes)},
        {PA_REBUILD_RVA, sizeof(pa_rebuild_bytes)}, {PA_FRIENDS_UPDATE_RVA, sizeof(pa_friends_bytes)},
    };
    for (unsigned s = 0; s < sizeof(sites) / sizeof(sites[0]); ++s) {
        for (unsigned i = 0; i < sites[s].size; ++i) check_guard_byte(image, sites[s].rva + i);
    }
    unsigned slots[] = {PA_FRAME_SLOT_RVA, PA_ANSWER_SLOT_RVA, PA_FRIENDS_SLOT_RVA};
    for (unsigned s = 0; s < 3; ++s) {
        void *was = 0;
        memcpy(&was, image + slots[s], sizeof(was));
        put(image + slots[s], (unsigned char *)was + 0x10);
        CHECK(!pa_image_ok(image));
        put(image + slots[s], was);
        CHECK(pa_image_ok(image));
    }

    /* a byte that differs: nothing is written */
    unsigned char before_text[sizeof(pa_text_bytes)], before_commit[sizeof(pa_commit_bytes)];
    memcpy(before_text, image + PA_TEXT_RVA, sizeof(before_text));
    memcpy(before_commit, image + PA_COMMIT_RVA, sizeof(before_commit));
    image[PA_MESSAGE_RVA + 20] ^= 0xff;
    fi_player_actions_apply(image);
    CHECK(strstr(test_log, "not the supported build") != 0);
    image[PA_MESSAGE_RVA + 20] ^= 0xff;
    CHECK(!memcmp(before_text, image + PA_TEXT_RVA, sizeof(before_text)));
    CHECK(!memcmp(before_commit, image + PA_COMMIT_RVA, sizeof(before_commit)));
    CHECK(!memcmp(image + PA_SELECT_RVA, pa_select_bytes, sizeof(pa_select_bytes)));
    void *slot = 0;
    memcpy(&slot, image + PA_FRAME_SLOT_RVA, sizeof(slot));
    CHECK(slot == image + PA_FRAME_RVA);
    CHECK(pa_image == 0);

    /* the supported build: three jumps and two slots, the originals kept */
    CHECK(pa_install(image));
    CHECK(is_jump_to(image + PA_TEXT_RVA, (const void *)(uintptr_t)pa_text));
    CHECK(is_jump_to(image + PA_COMMIT_RVA, (const void *)(uintptr_t)pa_commit));
    CHECK(is_jump_to(image + PA_SELECT_RVA, (const void *)(uintptr_t)pa_select));
    memcpy(&slot, image + PA_FRAME_SLOT_RVA, sizeof(slot));
    CHECK(slot == (void *)(uintptr_t)pa_frame);
    memcpy(&slot, image + PA_FRIENDS_SLOT_RVA, sizeof(slot));
    CHECK(slot == (void *)(uintptr_t)pa_friends_update);
    memcpy(&slot, image + PA_ANSWER_SLOT_RVA, sizeof(slot));
    CHECK(slot == image + PA_ANSWER_RVA); /* checked, never written */
    /* the trampolines start with the 15 moved bytes and go back after them; only 14 bytes changed at each site */
    CHECK(!memcmp((void *)(uintptr_t)pa_text_original, pa_text_bytes, PA_MOVED) &&
          is_jump_to((unsigned char *)(uintptr_t)pa_text_original + PA_MOVED, image + PA_TEXT_RVA + PA_MOVED));
    CHECK(!memcmp((void *)(uintptr_t)pa_commit_original, pa_commit_bytes, PA_MOVED) &&
          is_jump_to((unsigned char *)(uintptr_t)pa_commit_original + PA_MOVED, image + PA_COMMIT_RVA + PA_MOVED));
    CHECK(!memcmp((void *)(uintptr_t)pa_select_original, pa_select_bytes, PA_MOVED) &&
          is_jump_to((unsigned char *)(uintptr_t)pa_select_original + PA_MOVED, image + PA_SELECT_RVA + PA_MOVED));
    CHECK(!memcmp(image + PA_TEXT_RVA + 14, pa_text_bytes + 14, sizeof(pa_text_bytes) - 14));
    CHECK(!memcmp(image + PA_COMMIT_RVA + 14, pa_commit_bytes + 14, sizeof(pa_commit_bytes) - 14));
    CHECK(!memcmp(image + PA_SELECT_RVA + 14, pa_select_bytes + 14, sizeof(pa_select_bytes) - 14));
    CHECK(pa_frame_original == (PaFrameFn)(uintptr_t)(image + PA_FRAME_RVA));

    /* the synthetic image has no code to run: the game's functions are test ones from here */
    pa_commit_original = test_commit_original;
    pa_select_original = test_select_original;
    pa_frame_original = test_frame_original;
    pa_friends_original = test_friends_original;
    pa_item = test_item;
    pa_append = test_append;
    pa_loc = test_loc;
    pa_message = test_message;
    pa_rebuild = test_rebuild;

    /* labels: the full 32-bit key; English, or pt-BR when the game runs in it */
    CHECK(!wcscmp(pa_text_of(0x46490001u), L"ADD FRIEND") && !wcscmp(pa_text_of(0x46490005u), L"REPORT PLAYER"));
    CHECK(!pa_text_of(0x00000001u) && !pa_text_of(0x46480001u) && !pa_text_of(0x46490000u) && !pa_text_of(0x46490013u));
    CHECK(!pa_text_of(0x00010001u)); /* only the 0x4649 half: the game compares the low 16 bits alone */
    portuguese = 1;
    CHECK(!wcscmp(pa_text_of(0x46490001u), L"ADICIONAR AMIGO") && !wcscmp(pa_text_of(0x46490006u), L"TRAPAÇA"));
    portuguese = 0;
    for (unsigned k = 1; k < PA_TEXT_COUNT; ++k) CHECK(pa_texts[k].en && pa_texts[k].pt && pa_texts[k].en[0] && pa_texts[k].pt[0]);

    /* the popup and its target */
    static unsigned char popup[0x520], other_popup[0x520];
    static unsigned char entry[0x100];
    TestPlayer target = {test_player_vtable, 2535100000000042ull};
    put(popup, image + PA_VTABLE_RVA);
    put(other_popup, image + PA_VTABLE_RVA + 0x100); /* another popup class sharing the commit */
    put(popup + PA_ENTRY, entry);
    put(entry + PA_ENTRY_PLAYER, &target);
    uint32_t all = 0xffffffffu;
    memcpy(popup + PA_MASK, &all, 4);
    void *list = test_collection + PA_LIST_IN_COLLECTION;

    /* no overlay, or one without the exports: the game's list as it is */
    reset_counts();
    pa_commit(popup, list);
    CHECK(commits == 1 && appended_count == 0);
    overlay_started = 1;
    pa_commit(popup, list);
    CHECK(commits == 2 && appended_count == 0 && pa_resolved);
    pa_resolved = 0;
    overlay_players = 1;

    /* each launcher state: its friend item, then REPORT PLAYER */
    struct { uint32_t state; int id; unsigned key; } items[] = {
        {PA_STATE_NONE, PA_ID_ADD, PA_KEY_ADD},         {PA_STATE_FRIEND, PA_ID_REMOVE, PA_KEY_REMOVE},
        {PA_STATE_INCOMING, PA_ID_ACCEPT, PA_KEY_ACCEPT}, {PA_STATE_OUTGOING, PA_ID_CANCEL, PA_KEY_CANCEL},
    };
    LONG refs_before = *(volatile LONG *)(test_collection + PA_REFCOUNT);
    for (unsigned i = 0; i < 4; ++i) {
        reset_counts();
        answer_state = items[i].state;
        pa_commit(popup, list);
        CHECK(commits == 1 && appended_count == 2);
        CHECK(appended_ids[0] == items[i].id && appended_keys[0] == (PA_KEY_HIGH | items[i].key));
        CHECK(appended_ids[1] == (int)PA_ID_REPORT && appended_keys[1] == (PA_KEY_HIGH | PA_KEY_REPORT));
    }
    CHECK(*(volatile LONG *)(test_collection + PA_REFCOUNT) == refs_before); /* one reference added per append, consumed */
    CHECK(live_objects == 0);                                                 /* every label and item released */
    reset_counts();
    answer_state = PA_STATE_UNKNOWN; /* the list not read: only REPORT */
    pa_commit(popup, list);
    CHECK(appended_count == 1 && appended_ids[0] == (int)PA_ID_REPORT);
    reset_counts();
    answer_state = PA_STATE_OWN; /* another profile of this account: nothing */
    pa_commit(popup, list);
    CHECK(appended_count == 0 && commits == 1);
    reset_counts();
    answer_state = PA_STATE_NONE;
    target.xuid = own_xuid; /* this profile: never asked */
    pa_commit(popup, list);
    CHECK(appended_count == 0 && state_asks == 0);
    target.xuid = 0;
    pa_commit(popup, list);
    CHECK(appended_count == 0 && state_asks == 0);
    target.xuid = 2535100000000042ull;
    reset_counts();
    pa_commit(other_popup, list); /* another class: untouched */
    pa_commit(popup, 0);          /* no list: untouched */
    CHECK(appended_count == 0 && commits == 2 && state_asks == 0);

    /* the selection: a native id is the game's; ours never reaches its dispatch */
    reset_counts();
    answer_state = PA_STATE_NONE;
    pa_commit(popup, list);
    chosen_id = 2; /* MUTE */
    pa_select(popup, 0);
    CHECK(dispatches == 1 && acts == 0);
    chosen_id = (int)PA_ID_ADD;
    pa_select(popup, 1);
    CHECK(dispatches == 1 && acts == 1 && act_kind == PA_ACT_ADD && act_reason == 0 && act_xuid == target.xuid);
    int selected = -1;
    memcpy(&selected, popup + PA_SELECTED, 4);
    CHECK(selected == 0); /* never left for the dispatch's default */
    pa_select(popup, 1);
    CHECK(acts == 1); /* one action at a time */
    chosen_id = 0x00030000; /* two of our bits: not an item of ours */
    pa_select(popup, 1);
    CHECK(acts == 1);
    pa_select(other_popup, 1); /* another class: the original only */
    CHECK(acts == 1);

    /* the answer: waiting, then the game's message popup with our text, tag 3; the friends refresh */
    result_got = 0;
    pa_frame(popup);
    CHECK(frames == 1 && messages == 0);
    result_got = 1;
    result_value = PA_RESULT_REQUEST_SENT;
    result_state = PA_STATE_OUTGOING;
    pa_frame(popup);
    CHECK(messages == 1 && message_title_key == PA_TITLE_KEY && message_body_key == (PA_KEY_HIGH | 0x0au) &&
          !strcmp(message_body_table, "Lobby"));
    uint64_t tag = 0;
    memcpy(&tag, test_message_popup + PA_POPUP_RESULT, 8);
    CHECK(tag == 3);
    CHECK(!wcscmp(pa_text_of(PA_KEY_HIGH | 0x0au), L"Friend request sent."));
    CHECK(pa_friends_refresh == 1);
    static unsigned char module[0x300];
    pa_friends_update(module);
    CHECK(module[PA_FRIENDS_QUEUE] == 1 && friends_updates == 1 && pa_friends_refresh == 0);
    module[PA_FRIENDS_QUEUE] = 0;
    pa_friends_update(module);
    CHECK(module[PA_FRIENDS_QUEUE] == 0 && friends_updates == 2); /* only once per change */
    CHECK(live_objects == 0);

    /* the answer's state is the one shown; no rebuild under our message (its OK closes the popup) */
    CHECK(pa_find(popup)->shown == PA_STATE_OUTGOING && pa_find(popup)->message_up);
    reset_counts();
    answer_state = PA_STATE_FRIEND;
    pa_frame(popup);
    CHECK(rebuilds == 0);
    pa_find(popup)->message_up = 0; /* as a popup opened again */
    /* the launcher's state changed while the popup is up: rebuilt with the new item */
    pa_frame(popup);
    CHECK(rebuilds == 1 && appended_count == 2 && appended_ids[0] == (int)PA_ID_REMOVE);
    answer_state = PA_STATE_OUTGOING;
    pa_frame(popup);
    CHECK(rebuilds == 2 && appended_count == 2 && appended_ids[0] == (int)PA_ID_CANCEL);
    rebuilds = 1;
    pa_frame(popup);
    CHECK(rebuilds == 1); /* unchanged: no rebuild */

    /* REPORT: the reasons in place (only their mask bits), a reason sends the report and restores the list */
    reset_counts();
    chosen_id = (int)PA_ID_REPORT;
    pa_select(popup, 1);
    uint32_t mask = 0;
    memcpy(&mask, popup + PA_MASK, 4);
    CHECK(acts == 0 && rebuilds == 1 && mask == PA_REASON_BITS && appended_count == 3);
    CHECK(appended_ids[0] == (int)PA_ID_CHEATING && appended_ids[1] == (int)PA_ID_ABUSE && appended_ids[2] == (int)PA_ID_OTHER);
    CHECK(appended_keys[1] == (PA_KEY_HIGH | PA_KEY_ABUSE));
    pa_frame(popup);
    CHECK(rebuilds == 1); /* no state rebuild while the reasons show */
    act_answer = 78;
    chosen_id = (int)PA_ID_ABUSE;
    pa_select(popup, 1);
    memcpy(&mask, popup + PA_MASK, 4);
    CHECK(acts == 1 && act_kind == PA_ACT_REPORT && act_reason == 2 && mask == 0xffffffffu && rebuilds == 2);
    CHECK(appended_count == 2 && appended_ids[1] == (int)PA_ID_REPORT); /* the list as it was */
    result_value = PA_RESULT_REPORT_SUBMITTED;
    result_state = PA_STATE_OUTGOING;
    pa_frame(popup);
    CHECK(messages == 1 && message_body_key == (PA_KEY_HIGH | PA_KEY_REPORT_SUBMITTED) && !strcmp(message_body_table, "Lobby"));
    CHECK(!wcscmp(pa_text_of(PA_KEY_HIGH | PA_KEY_REPORT_SUBMITTED), L"Your report was submitted."));
    portuguese = 1;
    CHECK(!wcscmp(pa_text_of(PA_KEY_HIGH | PA_KEY_REPORT_FAILED), L"Falha ao enviar a sua den\u00fancia."));
    portuguese = 0;
    pa_find(popup)->message_up = 0;
    CHECK(pa_friends_refresh == 0); /* a report changes no friend */
    /* a reason without the sub-list shown is ignored */
    chosen_id = (int)PA_ID_OTHER;
    pa_select(popup, 1);
    CHECK(acts == 1);

    /* the overlay refused to send: the failure shows on the next frame */
    reset_counts();
    act_answer = 0;
    chosen_id = (int)PA_ID_REPORT;
    pa_select(popup, 1);
    chosen_id = (int)PA_ID_CHEATING;
    pa_select(popup, 1);
    pa_frame(popup);
    CHECK(messages == 1 && message_body_key == (PA_KEY_HIGH | PA_KEY_REPORT_FAILED));
    chosen_id = (int)PA_ID_CANCEL;
    pa_select(popup, 1);
    pa_frame(popup);
    CHECK(messages == 2 && message_body_key == (PA_KEY_HIGH | 0x10u));
    /* NONE (the 4.0 overlay: the launcher took it, its notice says how it went): no message, a rebuild and the friends refresh */
    act_answer = 79;
    result_value = PA_RESULT_NONE;
    result_state = PA_STATE_UNKNOWN;
    pa_friends_refresh = 0;
    chosen_id = (int)PA_ID_CANCEL;
    pa_select(popup, 1);
    unsigned rebuilds_before = rebuilds;
    pa_frame(popup);
    CHECK(messages == 2 && rebuilds == rebuilds_before + 1 && pa_friends_refresh == 1);
    pa_friends_refresh = 0;
    /* an answer the overlay forgot (the launcher went away): it failed */
    chosen_id = (int)PA_ID_CANCEL;
    pa_select(popup, 1);
    result_got = -1;
    pa_frame(popup);
    CHECK(messages == 3 && message_body_key == (PA_KEY_HIGH | 0x10u));
    /* a re-commit of the list it shows: ours are there already */
    reset_counts();
    put(popup + PA_COMMITTED, list);
    pa_commit(popup, list);
    CHECK(commits == 1 && appended_count == 0 && state_asks == 0);
    put(popup + PA_COMMITTED, 0);
    /* the target became this profile: the popup's slot is forgotten (no answer or rebuild for the old one) */
    target.xuid = own_xuid;
    pa_commit(popup, list);
    CHECK(pa_find(popup) == 0);
    target.xuid = 2535100000000042ull;
    CHECK(live_objects == 0);

    /* every result's text: the game's report texts, ours for the rest */
    for (uint32_t r = PA_RESULT_TRY_LATER; r <= PA_RESULT_FAILED; ++r) {
        pa_show(popup, r);
        CHECK(message_body_key == (PA_KEY_HIGH | (PA_KEY_MESSAGES + r - PA_RESULT_TRY_LATER)) && pa_text_of(message_body_key));
    }
    unsigned shown = messages;
    pa_show(popup, 11);
    CHECK(messages == shown && live_objects == 0);

    /* optional: the player's own game file */
    if (argc > 1) {
        wchar_t path[MAX_PATH];
        MultiByteToWideChar(CP_UTF8, 0, argv[1], -1, path, MAX_PATH);
        int real = real_image_ok(path);
        printf("  real image %s: %s\n", argv[1], real == 1 ? "every guard accepts it" : real < 0 ? "unreadable" : "REFUSED");
        CHECK(real == 1);
    }

    printf(failures ? "player_actions_test: %u FAILED\n" : "player_actions_test: all ok\n", failures);
    return failures ? 1 : 0;
}
