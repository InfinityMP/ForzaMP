/* Synthetic read-only language-manager fixtures, never a live game. */
#include <windows.h>
#include <stdio.h>
#include <string.h>
#include <wchar.h>
#include "../src/forzamp/lang.c"

void log_append(const char *text) { (void)text; }
void log_append_value(const char *text, int value) { (void)text; (void)value; }
size_t text_length(const char *text) { return strlen(text); }
int memory_equal(const void *a, const void *b, size_t n) { return memcmp(a, b, n) == 0; }
int memory_read(const void *at, void *out, size_t size) {
    SIZE_T got = 0;
    return at && ReadProcessMemory(GetCurrentProcess(), at, out, size, &got) && got == size;
}
int memory_read_pointer(const void *at, void **out) { return memory_read(at, out, sizeof(*out)) && *out; }
static unsigned failures;
#define CHECK(x) do { if (!(x)) { ++failures; printf("FAIL line %u\n", __LINE__); } } while (0)
int main(void) {
    unsigned char *image = VirtualAlloc(0, FI_FH2_IMAGE_SIZE, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE);
    unsigned char manager[LANG_CODES_OFFSET + LANG_COUNT * LANG_CODE_STRIDE] = {0};
    CHECK(image != 0); if (!image) return 1;
    azimuth_lang_force(FI_LANG_AUTO);
    azimuth_lang_apply(image);
    CHECK(!azimuth_lang_portuguese());
    void *bad = (void *)1;
    memcpy(image + LANG_MANAGER_RVA, &bad, sizeof(bad));
    CHECK(!azimuth_lang_portuguese());
    void *ptr = manager;
    memcpy(image + LANG_MANAGER_RVA, &ptr, sizeof(ptr));
    int *index = (int *)(manager + LANG_INDEX_OFFSET);
    *index = 11;
    memcpy(manager + LANG_CODES_OFFSET + 11 * LANG_CODE_STRIDE, "BR", 2);
    CHECK(azimuth_lang_portuguese());
#ifndef FI_EO_BUILD
    CHECK(strcmp(azimuth_tr8("ExtraOptions features are now separate. Install ExtraOptions v0.2.98, then reinstall the ForzaMP hook from the launcher."),
                 "Os recursos do ExtraOptions agora são separados. Instale o ExtraOptions v0.2.98 e reinstale o hook ForzaMP pelo launcher.") == 0);
    CHECK(wcscmp(azimuth_tr(L"ExtraOptions v0.2.98 found: headlight and roof sync on."),
                 L"ExtraOptions v0.2.98 encontrado: sincronização de faróis e teto ligada.") == 0);
    CHECK(wcscmp(azimuth_tr(L"ExtraOptions found, not v0.2.98 (headlight and roof sync needs v0.2.98): "),
                 L"ExtraOptions encontrado, mas não é a v0.2.98 (a sincronização de faróis e teto precisa da v0.2.98): ") == 0);
#else
    /* ExtraOptions.ForzaMP: runtime.c never shows the "now separate" notice, and lang.c has no
       text for it; the ExtraOptions summary names the build's own 0.6.1+dae2380 */
    const char *separate = "ExtraOptions features are now separate. Install ExtraOptions v0.2.98, then reinstall the ForzaMP hook from the launcher.";
    CHECK(azimuth_tr8(separate) == separate);
    CHECK(wcscmp(azimuth_tr(L"ExtraOptions.ForzaMP (ExtraOptions v0.6.1+dae2380) found: headlight and roof sync on."),
                 L"ExtraOptions.ForzaMP (ExtraOptions v0.6.1+dae2380) encontrado: sincronização de faróis e teto ligada.") == 0);
    CHECK(wcscmp(azimuth_tr(L"ExtraOptions.ForzaMP (ExtraOptions v0.6.1+dae2380) is installed but not active (its FH2_ExtraOptions.log says why): headlight and roof sync off."),
                 L"O ExtraOptions.ForzaMP (ExtraOptions v0.6.1+dae2380) está instalado, mas não ativo (o FH2_ExtraOptions.log dele diz por quê): sincronização de faróis e teto desligada.") == 0);
    CHECK(wcscmp(azimuth_tr(L"ExtraOptions found, not v0.6.1+dae2380 (headlight and roof sync needs v0.6.1+dae2380): "),
                 L"ExtraOptions encontrado, mas não é a v0.6.1+dae2380 (a sincronização de faróis e teto precisa da v0.6.1+dae2380): ") == 0);
    const wchar_t *old = L"ExtraOptions v0.2.98 found: headlight and roof sync on.";
    CHECK(azimuth_tr(old) == old);
#endif
    *index = 0; memcpy(manager + LANG_CODES_OFFSET, "EN", 2);
    CHECK(!azimuth_lang_portuguese());
    *index = -1; CHECK(lang_game_portuguese() == -1);
    *index = LANG_COUNT; CHECK(lang_game_portuguese() == -1);
    *index = 0;
    azimuth_lang_force(FI_LANG_PT_BR); CHECK(azimuth_lang_portuguese());
    azimuth_lang_force(FI_LANG_EN); *index = 11; CHECK(!azimuth_lang_portuguese());
    azimuth_lang_force(FI_LANG_AUTO); CHECK(azimuth_lang_portuguese());
#ifndef FI_EO_BUILD
    CHECK(strlen(azimuth_tr8("ExtraOptions features are now separate. Update Azimuth to 0.9.10, install ExtraOptions v0.2.98, then reinstall the ForzaMP hook from the launcher.")) <= 250);
#endif
    VirtualFree(image, 0, MEM_RELEASE);
    printf("lang_test: %u failures\n", failures);
    return failures != 0;
}
