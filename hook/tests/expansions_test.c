/* ForzaMP hook, GPL-3.0-or-later (see LICENSE).

   Host test for src/games/fh2/expansions.c, built for Windows by tests/expansions_test.py and run
   there or under wine, on a synthetic image (the lea, the statement and a zero cave at their
   RVAs): the statement's byte as the game ships it ('0') and as the player's ExtraOptions 0.2.98
   makes it with UnlockDLC ('1', its site 0x1e03795) are both accepted, the lea follows the byte
   when ExtraOptions patches after us, and that byte is never written by the hook. */
#include <windows.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define FH2_TWEAKS_TEST 1
#include "adapters/games/fh2/expansions.c"

static int lines;
void log_append(const char *message) {
    ++lines;
    fputs(message, stdout);
}
void memory_copy(void *destination, const void *source, size_t size) {
    memmove(destination, source, size);
}
int memory_equal(const void *left, const void *right, size_t size) {
    return !memcmp(left, right, size);
}
int memory_read(const void *address, void *output, size_t size) {
    memcpy(output, address, size);
    return 1;
}
static int storm_island;
int azimuth_account_storm_island(void) {
    return storm_island;
}

static int failures;
#define CHECK(c)                                                                                   \
    do {                                                                                           \
        int ok_ = (c);                                                                             \
        printf("  %-72s %s\n", #c, ok_ ? "ok" : "FAIL");                                           \
        failures += !ok_;                                                                          \
    } while (0)

#define IMAGE_SIZE (EXPANSIONS_CAVE_RVA + 0x1000u)

static unsigned char *fresh_image(char byte) {
    static unsigned char *image;
    if (!image) {
        image = VirtualAlloc(0, IMAGE_SIZE, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE);
    }
    memset(image, 0xcc, IMAGE_SIZE);
    unsigned char *lea = image + EXPANSIONS_RESET_LEA_RVA;
    int32_t to_sql = (int32_t)((image + EXPANSIONS_RESET_SQL_RVA) - (lea + 7));
    lea[0] = 0x4c, lea[1] = 0x8d, lea[2] = 0x05;
    memcpy(lea + 3, &to_sql, 4);
    memcpy(image + EXPANSIONS_RESET_SQL_RVA, expansions_reset_sql, sizeof(expansions_reset_sql));
    image[EXPANSIONS_RESET_SQL_RVA + EXPANSIONS_EO_BYTE] = (unsigned char)byte;
    memset(image + EXPANSIONS_CAVE_RVA, 0, EXPANSIONS_CAVE_SIZE);
    InterlockedExchange(&expansions_done, 0);
    InterlockedExchange(&expansions_variant, 0);
    expansions_game = 0;
    return image;
}

static const char *lea_target(unsigned char *image) {
    int32_t displacement;
    memcpy(&displacement, image + EXPANSIONS_RESET_LEA_RVA + 3, 4);
    return (const char *)(image + EXPANSIONS_RESET_LEA_RVA + 7 + displacement);
}

int main(void) {
    printf("the game as shipped ('0'), a profile with Storm Island\n");
    unsigned char *image = fresh_image('0');
    storm_island = 1;
    azimuth_apply_expansions(image);
    CHECK(fi_test_expansions_variant() == 1);
    CHECK(!strcmp(lea_target(image), expansions_unlock_sql));
    CHECK(image[EXPANSIONS_RESET_SQL_RVA + EXPANSIONS_EO_BYTE] == '0');

    printf("ExtraOptions then patches its byte ('1'); the first game callback follows it\n");
    image[EXPANSIONS_RESET_SQL_RVA + EXPANSIONS_EO_BYTE] = '1';
    azimuth_expansions_after_eo();
    CHECK(fi_test_expansions_variant() == 2);
    CHECK(!strcmp(lea_target(image), expansions_unlock_with_eo_sql));
    CHECK(image[EXPANSIONS_RESET_SQL_RVA + EXPANSIONS_EO_BYTE] == '1');

    printf("the profile's expansion arrives after ExtraOptions ran (the account thread, /me)\n");
    image = fresh_image('1');
    storm_island = 0;
    azimuth_apply_expansions(image);
    CHECK(fi_test_expansions_variant() == 0);
    CHECK(lea_target(image) == (const char *)image + EXPANSIONS_RESET_SQL_RVA);
    azimuth_expansions_granted();
    CHECK(fi_test_expansions_variant() == 2);
    CHECK(!strcmp(lea_target(image), expansions_unlock_with_eo_sql));
    azimuth_expansions_after_eo();
    CHECK(fi_test_expansions_variant() == 2);

    printf("no expansion: the game's statement is never touched, whatever ExtraOptions does\n");
    image = fresh_image('0');
    azimuth_apply_expansions(image);
    image[EXPANSIONS_RESET_SQL_RVA + EXPANSIONS_EO_BYTE] = '1';
    azimuth_expansions_after_eo();
    CHECK(fi_test_expansions_variant() == 0);
    CHECK(lea_target(image) == (const char *)image + EXPANSIONS_RESET_SQL_RVA);

    printf("a statement neither the game's nor ExtraOptions' ('2'): left locked\n");
    image = fresh_image('2');
    storm_island = 1;
    azimuth_apply_expansions(image);
    CHECK(fi_test_expansions_variant() == 0);
    CHECK(lea_target(image) == (const char *)image + EXPANSIONS_RESET_SQL_RVA);
    CHECK(fi_test_expansions_reset_value(image) == 0);

    printf(failures ? "expansions_test: %d failure(s)\n" : "expansions_test: ok\n", failures);
    return failures != 0;
}
