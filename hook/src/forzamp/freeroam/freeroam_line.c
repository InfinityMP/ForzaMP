/* ForzaMP hook, GPL-3.0-or-later (see LICENSE). */
/* Free roam's log lines and text helpers (freeroam_line.h): a bounded line on the stack, Azimuth's HSTRINGs, wide
   text and the base64 of the world's address. */
#include "freeroam_line.h"
#include "../forzamp.h"
#include "../../core/logging.h"
#include "../../core/support.h"

void fr_text(FrLine *line, const char *text) {
    while (text && *text && line->size + 3 < sizeof(line->text)) {
        line->text[line->size++] = *text++;
    }
    line->text[line->size] = 0;
}

void fr_wide(FrLine *line, const wchar_t *text, size_t length) {
    for (size_t i = 0; text && i < length && line->size + 3 < sizeof(line->text); ++i) {
        wchar_t c = text[i];
        line->text[line->size++] = c >= 32 && c < 127 ? (char)c : '?';
    }
    line->text[line->size] = 0;
}

void fr_number(FrLine *line, unsigned long long value) {
    char digits[24];
    unsigned count = 0;
    do {
        digits[count++] = (char)('0' + value % 10);
        value /= 10;
    } while (value);
    char text[24];
    for (unsigned i = 0; i < count; ++i) {
        text[i] = digits[count - 1 - i];
    }
    text[count] = 0;
    fr_text(line, text);
}

void fr_hex(FrLine *line, unsigned long long value, unsigned digits) {
    static const char hex[] = "0123456789abcdef";
    char text[20];
    for (unsigned i = 0; i < digits && i < 16; ++i) {
        text[i] = hex[(value >> (4 * (digits - 1 - i))) & 15];
    }
    text[digits < 16 ? digits : 16] = 0;
    fr_text(line, text);
}

void fr_end(FrLine *line) {
    fr_text(line, "\r\n");
    log_append(line->text);
}

void fr_log(const char *message) {
    FR_LINE(line);
    fr_text(&line, "FREEROAM: ");
    fr_text(&line, message);
    fr_end(&line);
}

void fr_log_hr(const char *message, HRESULT result) {
    FR_LINE(line);
    fr_text(&line, "FREEROAM: ");
    fr_text(&line, message);
    fr_text(&line, " 0x");
    fr_hex(&line, (unsigned)result, 8);
    fr_end(&line);
}

/* An HSTRING's text (Azimuth's layout, as in azimuth_net.c); null is the empty string. */
size_t fr_hstring(void *value, wchar_t *out, size_t capacity) {
    struct {
        unsigned magic, length;
        unsigned long long reserved;
        const wchar_t *text;
    } header;
    out[0] = 0;
    if (!value || !memory_read(value, &header, sizeof(header)) || header.magic != FR_HSTRING_MAGIC) {
        return 0;
    }
    size_t length = header.length < capacity - 1 ? header.length : capacity - 1;
    if (length && !memory_read(header.text, out, length * sizeof(wchar_t))) {
        length = 0;
    }
    out[length] = 0;
    return length;
}

size_t fr_wide_length(const wchar_t *text) {
    size_t length = 0;
    while (text && text[length]) {
        ++length;
    }
    return length;
}

int fr_wide_equal(const wchar_t *left, const wchar_t *right) {
    while (*left && *left == *right) {
        ++left;
        ++right;
    }
    return *left == *right;
}

static const char fr_base64_digits[] =
    "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

void fr_base64_encode(const char *text, wchar_t *out, size_t capacity) {
    size_t length = text_length(text), o = 0;
    for (size_t i = 0; i < length && o + 5 < capacity; i += 3) {
        unsigned v = (unsigned)(unsigned char)text[i] << 16;
        if (i + 1 < length) v |= (unsigned)(unsigned char)text[i + 1] << 8;
        if (i + 2 < length) v |= (unsigned char)text[i + 2];
        out[o++] = (wchar_t)fr_base64_digits[(v >> 18) & 63];
        out[o++] = (wchar_t)fr_base64_digits[(v >> 12) & 63];
        out[o++] = i + 1 < length ? (wchar_t)fr_base64_digits[(v >> 6) & 63] : L'=';
        out[o++] = i + 2 < length ? (wchar_t)fr_base64_digits[v & 63] : L'=';
    }
    out[o] = 0;
}

/* Base64 (standard alphabet, padding optional) into `out`; the decoded length, or -1. */
int fr_base64_decode(const wchar_t *text, char *out, size_t capacity) {
    unsigned value = 0, bits = 0;
    size_t o = 0;
    for (; *text && *text != L'='; ++text) {
        int digit = -1;
        for (int d = 0; d < 64; ++d) {
            if ((wchar_t)fr_base64_digits[d] == *text) {
                digit = d;
                break;
            }
        }
        if (digit < 0) {
            return -1;
        }
        value = (value << 6) | (unsigned)digit;
        bits += 6;
        if (bits >= 8) {
            bits -= 8;
            if (o + 1 >= capacity) {
                return -1;
            }
            out[o++] = (char)((value >> bits) & 0xff);
        }
    }
    out[o] = 0;
    return (int)o;
}
