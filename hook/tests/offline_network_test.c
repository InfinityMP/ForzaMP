/* ForzaMP hook, GPL-3.0-or-later (see LICENSE).

   A start without Infinity Launcher's online.ini (or with a bad one) never reaches a network. Loads the --test hook
   (forzamp-test.dll) in the environment tests/offline_network_test.py gives it and calls Fh2TestOfflineNetwork on the folders
   it prepared: <root>\ForzaMP.cfg and <bin>\FH2_ExtraOptions.ini with every old network option on, the Server at its
   listener on 127.0.0.1. Built for Windows.
   Usage: offline_network_test.exe <forzamp-test.dll> <root> <bin>
   Output: "bad <bits>" (0: every gate held; Fh2TestOfflineNetwork names the bits). */
#include <windows.h>
#include <stdio.h>

typedef unsigned (*OfflineFn)(const wchar_t *, const wchar_t *);

static void widen(const char *in, wchar_t *out, int cap) {
    int n = MultiByteToWideChar(CP_UTF8, 0, in, -1, out, cap);
    out[n > 0 ? n - 1 : 0] = 0;
}

int main(int argc, char **argv) {
    if (argc != 4) {
        return 2;
    }
    HMODULE dll = LoadLibraryA(argv[1]);
    OfflineFn offline = dll ? (OfflineFn)(uintptr_t)GetProcAddress(dll, "Fh2TestOfflineNetwork") : 0;
    if (!offline) {
        printf("the test DLL has no Fh2TestOfflineNetwork\n");
        return 1;
    }
    static wchar_t root[MAX_PATH], bin[MAX_PATH];
    widen(argv[2], root, MAX_PATH);
    widen(argv[3], bin, MAX_PATH);
    printf("bad %u\n", offline(root, bin));
    return 0;
}
