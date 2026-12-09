/* ForzaMP hook, GPL-3.0-or-later (see LICENSE).

   FH2's economy probe (a diagnostic of ForzaEconomyModule's offline defaults) and its game clip recorder turned off (no
   ApplicationClipCapture under Azimuth); both installed by fh2_ops.c install_modules, at FH2's addresses. */
#include "../../forzamp/forzamp.h"
#include "../../core/logging.h"
#include "../../core/support.h"
#include "fh2.h"

/* A growing text, as net.c's buffers: two zero bytes always follow the content. */
typedef struct {
    unsigned char *data;
    size_t size, capacity;
} EcBuffer;

static int ec_append(EcBuffer *buffer, const void *source, size_t size) {
    if (size > (size_t)-1 - buffer->size - 2) {
        return 0;
    }
    size_t need = buffer->size + size + 2, capacity = buffer->capacity ? buffer->capacity : 256;
    if (need > buffer->capacity) {
        while (capacity < need) {
            if (capacity > (size_t)-1 / 2) {
                return 0;
            }
            capacity *= 2;
        }
        unsigned char *data = HeapAlloc(GetProcessHeap(), HEAP_ZERO_MEMORY, capacity);
        if (!data) {
            return 0;
        }
        if (buffer->size) {
            memory_copy(data, buffer->data, buffer->size);
        }
        if (buffer->data) {
            HeapFree(GetProcessHeap(), 0, buffer->data);
        }
        buffer->data = data;
        buffer->capacity = capacity;
    }
    if (size) {
        memory_copy(buffer->data + buffer->size, source, size);
    }
    buffer->size += size;
    buffer->data[buffer->size] = 0;
    buffer->data[buffer->size + 1] = 0;
    return 1;
}

static int ec_append_text(EcBuffer *buffer, const char *text) {
    return ec_append(buffer, text, text_length(text));
}

static int ec_append_number(EcBuffer *out, unsigned long long value) {
    char digits[24];
    unsigned count = 0;
    do {
        digits[sizeof(digits) - 1 - count++] = (char)('0' + value % 10);
        value /= 10;
    } while (value && count < sizeof(digits));
    return ec_append(out, digits + sizeof(digits) - count, count);
}

static void ec_free(EcBuffer *buffer) {
    if (buffer->data) {
        HeapFree(GetProcessHeap(), 0, buffer->data);
    }
    buffer->data = 0;
    buffer->size = buffer->capacity = 0;
}

/* ------------------------------------------------------- economy probe */
/* Diagnostic: the offline defaults of ForzaEconomyModule (CreditsPerKm, XPPerKm*,
   TombolaPrizeScale...), needed to answer User.GetEconomySettings without changing
   the game's economy. The property getters are tiny (CreditsPerKm at game+0x3ee230
   is "mov eax,[rdx+0x288]; ret"), so the getter is redirected to this function with
   the same signature: it logs the object it is asked about (first few distinct
   ones, since identical getters are folded across classes) and returns the same
   value the original would. */

#define NET_ECONOMY_GETTER_RVA 0x3ee230u
#define NET_ECONOMY_MAX_LOGGED 4
static const unsigned char net_economy_getter_bytes[16] = {0x8b, 0x82, 0x88, 0x02, 0x00, 0x00,
                                                          0xc3, 0xcc, 0xcc, 0xcc, 0xcc, 0xcc,
                                                          0xcc, 0xcc, 0xcc, 0xcc};
static unsigned char *volatile net_economy_seen[NET_ECONOMY_MAX_LOGGED];
static volatile LONG net_economy_count;

static int ec_append_hex(EcBuffer *out, unsigned long long value, unsigned digits) {
    static const char hex[] = "0123456789abcdef";
    char text[16];
    if (digits > sizeof(text)) {
        digits = sizeof(text);
    }
    for (unsigned i = 0; i < digits; ++i) {
        text[i] = hex[(value >> (4 * (digits - 1 - i))) & 15];
    }
    return ec_append(out, text, digits);
}

/* Floats as fixed point with 4 decimals (no CRT printf here). */
static int ec_append_float(EcBuffer *out, float value) {
    if (value != value) {
        return ec_append_text(out, "nan");
    }
    if (value < 0) {
        if (!ec_append(out, "-", 1)) {
            return 0;
        }
        value = -value;
    }
    if (value > 1e15f) {
        return ec_append_text(out, "huge");
    }
    /* via signed: float -> unsigned 64-bit would need libgcc's __fixunssfdi */
    unsigned long long scaled = (unsigned long long)(long long)(value * 10000.0f + 0.5f);
    char frac[5];
    unsigned long long f = scaled % 10000;
    for (int i = 3; i >= 0; --i) {
        frac[i] = (char)('0' + f % 10);
        f /= 10;
    }
    frac[4] = 0;
    return ec_append_number(out, scaled / 10000) && ec_append(out, ".", 1) &&
           ec_append(out, frac, 4);
}

static void net_economy_log(unsigned char *object) {
    static const struct {
        const char *name;
        unsigned offset;
        char kind; /* i int, f float, b byte */
    } fields[] = {{"RetrievalAttemptInterval", 0x120, 'f'}, {"RetrievalMaxRetryTime", 0x140, 'f'},
                  {"DownloadFailedBackoffRate", 0x160, 'f'}, {"UseServerValues", 0x1e8, 'b'},
                  {"CreditDestinationBonus", 0x208, 'i'},  {"CreditDestinationFalloff", 0x228, 'i'},
                  {"XPPerKmOffline", 0x248, 'i'},           {"XPPerKmOnline", 0x268, 'i'},
                  {"CreditsPerKm", 0x288, 'i'},             {"MinimumFinishlineXP", 0x2a8, 'i'},
                  {"SubmitXpFrequency", 0x2c8, 'i'},        {"TombolaPrizeScale", 0x2e8, 'f'},
                  {"HorizonPromoBonusScale", 0x308, 'f'},   {"TokensEnabled", 0x328, 'b'},
                  {"XboxMusicEnabled", 0x348, 'b'},          {"DownloadedEconomyValues", 0x351, 'b'}};
    EcBuffer line = {0};
    int ok = ec_append_text(&line, "ECONOMY: CreditsPerKm getter called for object 0x") &&
             ec_append_hex(&line, (unsigned long long)(uintptr_t)object, 16) &&
             ec_append_text(&line, "\r\n");
    for (unsigned i = 0; ok && i < ARRAY_COUNT(fields); ++i) {
        unsigned char raw[4] = {0};
        if (!memory_read(object + fields[i].offset, raw, sizeof(raw))) {
            ok = ec_append_text(&line, "ECONOMY:   <unreadable>\r\n");
            break;
        }
        ok = ec_append_text(&line, "ECONOMY:   ") && ec_append_text(&line, fields[i].name) &&
             ec_append_text(&line, " = ");
        if (!ok) {
            break;
        }
        if (fields[i].kind == 'i') {
            int value;
            memory_copy(&value, raw, sizeof(value));
            if (value < 0) {
                ok = ec_append(&line, "-", 1) && ec_append_number(&line, (unsigned)-value);
            } else {
                ok = ec_append_number(&line, (unsigned)value);
            }
        } else if (fields[i].kind == 'f') {
            float value;
            memory_copy(&value, raw, sizeof(value));
            ok = ec_append_float(&line, value);
        } else {
            ok = ec_append_number(&line, raw[0]);
        }
        ok = ok && ec_append_text(&line, "\r\n");
    }
    /* Raw dump of the property block, to check the offsets above. */
    for (unsigned row = 0x100; ok && row < 0x360; row += 0x20) {
        unsigned long long q[4] = {0, 0, 0, 0};
        if (!memory_read(object + row, q, sizeof(q))) {
            break;
        }
        ok = ec_append_text(&line, "ECONOMY:   +") && ec_append_hex(&line, row, 3);
        for (unsigned k = 0; ok && k < 4; ++k) {
            ok = ec_append(&line, " ", 1) && ec_append_hex(&line, q[k], 16);
        }
        ok = ok && ec_append_text(&line, "\r\n");
    }
    if (ok) {
        log_append((const char *)line.data);
    }
    ec_free(&line);
}

/* Same signature as the getter: (rcx = property descriptor, rdx = object). */
static int net_economy_getter(void *descriptor, unsigned char *object) {
    (void)descriptor;
    if (net_economy_count < NET_ECONOMY_MAX_LOGGED) {
        int known = 0;
        for (LONG i = 0; i < NET_ECONOMY_MAX_LOGGED; ++i) {
            if (net_economy_seen[i] == object) {
                known = 1;
                break;
            }
        }
        if (!known) {
            LONG slot = InterlockedIncrement(&net_economy_count) - 1;
            if (slot < NET_ECONOMY_MAX_LOGGED) {
                net_economy_seen[slot] = object;
                net_economy_log(object);
            }
        }
    }
    int value;
    memory_copy(&value, object + 0x288, sizeof(value));
    return value;
}

/* Plan B: the getter above is never called (the game reads the fields directly).
   FUN_140561000 sends User.GetEconomySettings on every retry and gets the module in
   rcx, so its entry jumps to a trampoline that logs the object once, runs the 16
   original bytes (push rbx; sub rsp,20h; mov rbx,rcx; add rcx,168h - nothing
   RIP-relative) and jumps back to game+0x561010. */
#define NET_ECONOMY_REQUEST_RVA 0x561000u
static const unsigned char net_economy_request_bytes[16] = {0x40, 0x53, 0x48, 0x83, 0xec, 0x20,
                                                           0x48, 0x8b, 0xd9, 0x48, 0x81, 0xc1,
                                                           0x68, 0x01, 0x00, 0x00};
static volatile LONG net_economy_dumped;

static void net_economy_dump(unsigned char *module) {
    if (InterlockedCompareExchange(&net_economy_dumped, 1, 0)) {
        return;
    }
    EcBuffer line = {0};
    int ok = ec_append_text(&line, "ECONOMY: GetEconomySettings request from module 0x") &&
             ec_append_hex(&line, (unsigned long long)(uintptr_t)module, 16) &&
             ec_append_text(&line, " (raw +000..+400, qwords)\r\n");
    for (unsigned row = 0; ok && row < 0x400; row += 0x20) {
        unsigned long long q[4] = {0, 0, 0, 0};
        if (!memory_read(module + row, q, sizeof(q))) {
            ok = ec_append_text(&line, "ECONOMY:   <unreadable>\r\n");
            break;
        }
        ok = ec_append_text(&line, "ECONOMY:   +") && ec_append_hex(&line, row, 3);
        for (unsigned k = 0; ok && k < 4; ++k) {
            ok = ec_append(&line, " ", 1) && ec_append_hex(&line, q[k], 16);
        }
        ok = ok && ec_append_text(&line, "\r\n");
    }
    if (ok) {
        log_append((const char *)line.data);
    }
    ec_free(&line);
}

static void net_install_economy_request_probe(unsigned char *game_image) {
    unsigned char *at = game_image + NET_ECONOMY_REQUEST_RVA;
    unsigned char current[16];
    if (!memory_read(at, current, sizeof(current)) ||
        !memory_equal(current, net_economy_request_bytes, sizeof(current))) {
        log_append("ECONOMY: request probe not installed (unexpected bytes).\r\n");
        return;
    }
    unsigned char *tramp = VirtualAlloc(NULL, 4096, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE);
    if (!tramp) {
        log_append("ECONOMY: request probe not installed (no trampoline memory).\r\n");
        return;
    }
    /* entry rsp = 8 mod 16; 4 pushes keep it; sub 28h aligns it with shadow space */
    static const unsigned char save[] = {0x51, 0x52, 0x41, 0x50, 0x41, 0x51, 0x48, 0x83, 0xec, 0x28};
    static const unsigned char restore[] = {0x48, 0x83, 0xc4, 0x28, 0x41, 0x59, 0x41, 0x58, 0x5a, 0x59};
    unsigned n = 0;
    uintptr_t dump = (uintptr_t)net_economy_dump, back = (uintptr_t)(at + sizeof(current));
    memory_copy(tramp + n, save, sizeof(save));
    n += sizeof(save);
    tramp[n++] = 0x48; /* mov rax, imm64 ; call rax */
    tramp[n++] = 0xb8;
    memory_copy(tramp + n, &dump, 8);
    n += 8;
    tramp[n++] = 0xff;
    tramp[n++] = 0xd0;
    memory_copy(tramp + n, restore, sizeof(restore));
    n += sizeof(restore);
    memory_copy(tramp + n, current, sizeof(current)); /* the original 16 bytes */
    n += sizeof(current);
    tramp[n++] = 0x48; /* mov rax, imm64 ; jmp rax */
    tramp[n++] = 0xb8;
    memory_copy(tramp + n, &back, 8);
    n += 8;
    tramp[n++] = 0xff;
    tramp[n++] = 0xe0;
    FlushInstructionCache(GetCurrentProcess(), tramp, n);

    unsigned char jump[16] = {0x48, 0xb8, 0, 0, 0, 0, 0, 0, 0, 0, 0xff, 0xe0, 0x90, 0x90, 0x90, 0x90};
    uintptr_t target = (uintptr_t)tramp;
    memory_copy(jump + 2, &target, sizeof(target));
    DWORD old_protection, ignored;
    if (!VirtualProtect(at, sizeof(jump), PAGE_EXECUTE_READWRITE, &old_protection)) {
        log_append("ECONOMY: request probe not installed (VirtualProtect failed).\r\n");
        return;
    }
    memory_copy(at, jump, sizeof(jump));
    FlushInstructionCache(GetCurrentProcess(), at, sizeof(jump));
    VirtualProtect(at, sizeof(jump), old_protection, &ignored);
    log_append("ECONOMY: request probe installed; the module is dumped on the next GetEconomySettings.\r\n");
}

void azimuth_apply_economy_probe(unsigned char *game_image) {
    net_install_economy_request_probe(game_image);
    unsigned char *at = game_image + NET_ECONOMY_GETTER_RVA;
    unsigned char current[16];
    if (!memory_read(at, current, sizeof(current)) ||
        !memory_equal(current, net_economy_getter_bytes, sizeof(current))) {
        log_append("ECONOMY: probe not installed (unexpected getter bytes).\r\n");
        return;
    }
    /* mov rax, imm64 ; jmp rax  (12 bytes, inside the 16 the getter + padding own) */
    unsigned char jump[12] = {0x48, 0xb8, 0, 0, 0, 0, 0, 0, 0, 0, 0xff, 0xe0};
    uintptr_t target = (uintptr_t)net_economy_getter;
    memory_copy(jump + 2, &target, sizeof(target));
    DWORD old_protection, ignored;
    if (!VirtualProtect(at, sizeof(jump), PAGE_EXECUTE_READWRITE, &old_protection)) {
        log_append("ECONOMY: probe not installed (VirtualProtect failed).\r\n");
        return;
    }
    memory_copy(at, jump, sizeof(jump));
    FlushInstructionCache(GetCurrentProcess(), at, sizeof(jump));
    VirtualProtect(at, sizeof(jump), old_protection, &ignored);
    log_append("ECONOMY: probe installed on the CreditsPerKm getter; values are logged on first use.\r\n");
}

/* Game DVR clips: at a notable race moment (FUN_140562160, from nine places) the game records
   a clip in a PPL task (FUN_14054e560 -> lambda FUN_140542b70) that activates
   Windows.Xbox.Media.Capture.ApplicationClipCapture. Azimuth has no such class (0x80040154),
   the task throws, nothing observes it and the runtime ends the game (0xc0000409 "an exception
   a PPL task held that nothing observed"). The recorder returns at once instead. */
#define NET_CLIP_RECORD_RVA 0x54e560u
static const unsigned char net_clip_record_bytes[16] = {0x4c, 0x89, 0x4c, 0x24, 0x20, 0x48, 0x89, 0x54,
                                                        0x24, 0x10, 0x55, 0x56, 0x57, 0x41, 0x54, 0x41};

void azimuth_apply_no_game_clips(unsigned char *game_image) {
    unsigned char *at = game_image + NET_CLIP_RECORD_RVA;
    unsigned char current[16];
    if (!memory_read(at, current, sizeof(current)) || !memory_equal(current, net_clip_record_bytes, sizeof(current))) {
        log_append("CLIPS: recorder not as expected; left as is.\r\n");
        return;
    }
    DWORD old_protection, ignored;
    if (!VirtualProtect(at, 1, PAGE_EXECUTE_READWRITE, &old_protection)) {
        return;
    }
    *at = 0xc3; /* ret */
    FlushInstructionCache(GetCurrentProcess(), at, 1);
    VirtualProtect(at, 1, old_protection, &ignored);
    log_append("CLIPS: game clip recording off (no ApplicationClipCapture under Azimuth).\r\n");
}
