#include <windows.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include "../src/forzamp/watchdog.c"

/* W-13: the hang watchdog on its own. A thread holds a watched lock and blocks, another waits for
   it, the heartbeat stops: one dump within ~3 s with every thread's stack as module+offset, the
   holder and the waiter of the lock, never the watchdog's own thread; a second dump only after
   WD_REPEAT_MS; the beat's return is said. Synthetic, no game. */

static HANDLE out;
HANDLE log_open_append(void) { return out; }
void log_raw(HANDLE file, const char *line) {
    DWORD written;
    WriteFile(file, line, (DWORD)strlen(line), &written, 0);
}
void log_append(const char *text) { log_raw(out, text); }
void memory_copy(void *to, const void *from, size_t size) { memmove(to, from, size); }

static unsigned failures;
#define CHECK(x) do { if (!(x)) { ++failures; printf("FAIL line %u: %s\n", __LINE__, #x); } } while (0)

static SRWLOCK test_lock = SRWLOCK_INIT;
static HANDLE release_holder;
static volatile LONG holder_id, waiter_id;

static __declspec(noinline) void holder_blocks(void) {
    fi_lock_exclusive(&test_lock, "&test_lock");
    WaitForSingleObject(release_holder, INFINITE); /* a hook lock held across a wait: the F-6 suspect */
    fi_unlock_exclusive(&test_lock);
}

static DWORD WINAPI holder(void *unused) {
    (void)unused;
    InterlockedExchange(&holder_id, (LONG)GetCurrentThreadId());
    holder_blocks();
    return 0;
}

static DWORD WINAPI waiter(void *unused) {
    (void)unused;
    InterlockedExchange(&waiter_id, (LONG)GetCurrentThreadId());
    fi_lock_exclusive(&test_lock, "&test_lock");
    fi_unlock_exclusive(&test_lock);
    return 0;
}

static char *read_all(const char *path) {
    FILE *f = fopen(path, "rb");
    if (!f) return 0;
    fseek(f, 0, SEEK_END);
    long n = ftell(f);
    fseek(f, 0, SEEK_SET);
    char *text = calloc((size_t)n + 1, 1);
    if (text && fread(text, 1, (size_t)n, f) != (size_t)n) text[0] = 0;
    fclose(f);
    return text;
}

static unsigned count(const char *text, const char *needle) {
    unsigned n = 0;
    for (const char *at = text; (at = strstr(at, needle)); ++at) ++n;
    return n;
}

/* a thread that keeps running and keeps rewriting its stack while the dump walks it (review H1) */
static volatile LONG busy_stop;
static __declspec(noinline) unsigned churn(unsigned depth, volatile unsigned char *spill) {
    volatile unsigned char frame[512];
    for (unsigned i = 0; i < sizeof(frame); ++i) frame[i] = (unsigned char)(i * 37u + depth);
    spill[depth & 63u] = frame[depth & 511u];
    return depth ? churn(depth - 1u, spill) + frame[3] : frame[5];
}
static DWORD WINAPI busy(void *unused) {
    (void)unused;
    volatile unsigned char spill[64];
    unsigned sum = 0;
    while (!busy_stop) sum += churn(40u + (sum & 31u), spill);
    return sum;
}

int main(void) {
    char path[MAX_PATH], dir[MAX_PATH];
    GetTempPathA(sizeof(dir), dir);
    snprintf(path, sizeof(path), "%swatchdog_test_%lu.log", dir, GetCurrentProcessId());
    out = CreateFileA(path, FILE_APPEND_DATA, FILE_SHARE_READ | FILE_SHARE_WRITE, 0, CREATE_ALWAYS, FILE_ATTRIBUTE_NORMAL, 0);
    CHECK(out != INVALID_HANDLE_VALUE);
    release_holder = CreateEventA(0, TRUE, FALSE, 0);
    CHECK(fi_watchdog_start() == 1);
    CHECK(fi_watchdog_start() == 1); /* once */

    HANDLE busy_thread = CreateThread(0, 0, busy, 0, 0, 0);
    HANDLE a = CreateThread(0, 0, holder, 0, 0, 0);
    while (!holder_id || !wd_locks[((uintptr_t)&test_lock >> 3) % WD_LOCKS].owner) Sleep(5);
    HANDLE b = CreateThread(0, 0, waiter, 0, 0, 0);
    Sleep(100);

    /* a disarmed watchdog says nothing, however long */
    Sleep(WD_STALL_MS + 500);
    char *text = read_all(path);
    CHECK(text && count(text, "no launcher heartbeat") == 0);
    free(text);

    fi_watchdog_beat(); /* armed: the pipe thread's lease went out once */
    Sleep(WD_STALL_MS + 1000);
    text = read_all(path);
    CHECK(text != 0);
    if (text) {
        CHECK(count(text, "no launcher heartbeat for ") == 1);
        CHECK(count(text, "dump 1 of 3") == 1);
        CHECK(count(text, "dump 2 of 3") == 0);
        char needle[96];
        snprintf(needle, sizeof(needle), "lock &test_lock held by thread %ld for ", holder_id);
        CHECK(strstr(text, needle) != 0);
        snprintf(needle, sizeof(needle), "waited for by thread %ld", waiter_id);
        CHECK(strstr(text, needle) != 0);
        /* every thread but the watchdog: the holder, the waiter and this one, each with frames */
        snprintf(needle, sizeof(needle), "WATCHDOG: thread %ld start ", holder_id);
        const char *line = strstr(text, needle);
        CHECK(line != 0);
        if (line) {
            const char *end = strstr(line, "\r\n");
            size_t n = end ? (size_t)(end - line) : strlen(line);
            char copy[1024];
            n = n < sizeof(copy) - 1 ? n : sizeof(copy) - 1;
            memcpy(copy, line, n);
            copy[n] = 0;
            CHECK(strstr(copy, ":") != 0);
            CHECK(count(copy, "+0x") >= 3); /* start, the wait in the system, and more frames up the stack */
            CHECK(strstr(copy, "ntdll") != 0 || strstr(copy, "image@") != 0 || strstr(copy, "KERNEL") != 0);
            printf("%s\n", copy);
        }
        snprintf(needle, sizeof(needle), "WATCHDOG: thread %ld start ", waiter_id);
        CHECK(strstr(text, needle) != 0);
        snprintf(needle, sizeof(needle), "WATCHDOG: thread %lu (the pipe thread) start ", GetCurrentThreadId()); /* it beat */
        CHECK(strstr(text, needle) != 0);
        snprintf(needle, sizeof(needle), "WATCHDOG: thread %lu ", wd_self);
        CHECK(strstr(text, needle) == 0); /* never itself */
        CHECK(strstr(text, "hook lock(s) watched") != 0);
        CHECK(strstr(text, "[UTC ") != 0);
        /* the locks come before the first stack (written before any thread is suspended) */
        CHECK(strstr(text, "lock &test_lock") && strstr(text, "WATCHDOG: thread ") && strstr(text, "lock &test_lock") < strstr(text, "WATCHDOG: thread "));
    }
    free(text);

    fi_watchdog_beat(); /* the heartbeat comes back */
    Sleep(WD_POLL_MS * 3);
    text = read_all(path);
    CHECK(text && count(text, "the launcher heartbeat is back after ") == 1);
    CHECK(text && count(text, "no launcher heartbeat for ") == 1);
    free(text);

    fi_watchdog_disarm();
    InterlockedExchange(&busy_stop, 1);
    WaitForSingleObject(busy_thread, 5000);
    SetEvent(release_holder);
    WaitForSingleObject(a, 5000);
    WaitForSingleObject(b, 5000);
    CHECK(wd_locks[((uintptr_t)&test_lock >> 3) % WD_LOCKS].owner == 0);
    CloseHandle(out);
    DeleteFileA(path);
    if (failures) printf("watchdog_test: %u failure(s)\n", failures);
    else printf("watchdog_test: all ok\n");
    return failures ? 1 : 0;
}
