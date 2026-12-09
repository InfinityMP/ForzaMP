/* ForzaMP hook, GPL-3.0-or-later (see LICENSE). */
/* The network layer's buffers (net_buffer.h): growing heap blocks that keep two zero bytes after their
   content, the wide-text helpers, the JSON, base64, number and HRESULT appenders of the capture and the
   log lines, and the once-only log line. */
#include "net_buffer.h"
#include "../forzamp.h"
#include "../../core/logging.h"
#include "../../core/support.h"

/* ---------------------------------------------------------------- buffers */

void *net_alloc(size_t size) {
    return HeapAlloc(GetProcessHeap(), HEAP_ZERO_MEMORY, size);
}

void net_free(void *pointer) {
    if (pointer) {
        HeapFree(GetProcessHeap(), 0, pointer);
    }
}

/* Keeps two zero bytes after the content so text buffers stay terminated. */
int buffer_reserve(Buffer *buffer, size_t extra) {
    if (extra > (size_t)-1 - buffer->size - 2) {
        return 0;
    }
    size_t need = buffer->size + extra + 2, capacity = buffer->capacity ? buffer->capacity : 256;
    if (need <= buffer->capacity) {
        return 1;
    }
    while (capacity < need) {
        if (capacity > (size_t)-1 / 2) {
            return 0;
        }
        capacity *= 2;
    }
    unsigned char *data = net_alloc(capacity);
    if (!data) {
        return 0;
    }
    if (buffer->size) {
        memory_copy(data, buffer->data, buffer->size);
    }
    net_free(buffer->data);
    buffer->data = data;
    buffer->capacity = capacity;
    return 1;
}

int buffer_append(Buffer *buffer, const void *source, size_t size) {
    if (!buffer_reserve(buffer, size)) {
        return 0;
    }
    if (size) {
        memory_copy(buffer->data + buffer->size, source, size);
    }
    buffer->size += size;
    buffer->data[buffer->size] = 0;
    buffer->data[buffer->size + 1] = 0;
    return 1;
}

int buffer_append_text(Buffer *buffer, const char *text) {
    return buffer_append(buffer, text, text_length(text));
}

void buffer_free(Buffer *buffer) {
    net_free(buffer->data);
    buffer->data = 0;
    buffer->size = buffer->capacity = 0;
}

size_t wide_length(const wchar_t *text) {
    size_t length = 0;
    while (text && text[length]) {
        ++length;
    }
    return length;
}

int buffer_append_wide(Buffer *buffer, const wchar_t *text) {
    return buffer_append(buffer, text, wide_length(text) * sizeof(wchar_t));
}

const wchar_t *buffer_wide(const Buffer *buffer) {
    return buffer->data ? (const wchar_t *)buffer->data : L"";
}

wchar_t wide_lower(wchar_t c) {
    return c >= L'A' && c <= L'Z' ? (wchar_t)(c + (L'a' - L'A')) : c;
}

int wide_starts_ignore_case(const wchar_t *text, size_t length, const wchar_t *prefix) {
    size_t prefix_length = wide_length(prefix);
    if (prefix_length > length) {
        return 0;
    }
    for (size_t i = 0; i < prefix_length; ++i) {
        if (wide_lower(text[i]) != wide_lower(prefix[i])) {
            return 0;
        }
    }
    return 1;
}

/* ------------------------------------------------------------ JSON capture */

int buffer_append_json_utf8(Buffer *out, const unsigned char *text, size_t size) {
    static const char hex[] = "0123456789abcdef";
    if (!buffer_append(out, "\"", 1)) {
        return 0;
    }
    for (size_t i = 0; i < size; ++i) {
        unsigned char c = text[i];
        char escaped[7] = {'\\', 'u', '0', '0', hex[c >> 4], hex[c & 15], 0};
        int ok;
        if (c == '"' || c == '\\') {
            char pair[2] = {'\\', (char)c};
            ok = buffer_append(out, pair, 2);
        } else if (c < 0x20) {
            ok = buffer_append(out, escaped, 6);
        } else {
            ok = buffer_append(out, &c, 1);
        }
        if (!ok) {
            return 0;
        }
    }
    return buffer_append(out, "\"", 1);
}

int buffer_append_json_wide(Buffer *out, const wchar_t *text, size_t length) {
    if (!length) {
        return buffer_append_text(out, "\"\"");
    }
    int bytes = WideCharToMultiByte(CP_UTF8, 0, text, (int)length, 0, 0, 0, 0);
    if (bytes <= 0) {
        return buffer_append_text(out, "\"\"");
    }
    unsigned char *utf8 = net_alloc((size_t)bytes);
    if (!utf8) {
        return 0;
    }
    WideCharToMultiByte(CP_UTF8, 0, text, (int)length, (char *)utf8, bytes, 0, 0);
    int ok = buffer_append_json_utf8(out, utf8, (size_t)bytes);
    net_free(utf8);
    return ok;
}

int buffer_append_base64(Buffer *out, const unsigned char *data, size_t size) {
    static const char alphabet[] =
        "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    if (!buffer_append(out, "\"", 1)) {
        return 0;
    }
    for (size_t i = 0; i < size; i += 3) {
        unsigned value = (unsigned)data[i] << 16;
        size_t remaining = size - i;
        if (remaining > 1) {
            value |= (unsigned)data[i + 1] << 8;
        }
        if (remaining > 2) {
            value |= data[i + 2];
        }
        char quad[4] = {alphabet[(value >> 18) & 63], alphabet[(value >> 12) & 63],
                        remaining > 1 ? alphabet[(value >> 6) & 63] : '=',
                        remaining > 2 ? alphabet[value & 63] : '='};
        if (!buffer_append(out, quad, 4)) {
            return 0;
        }
    }
    return buffer_append(out, "\"", 1);
}

int buffer_append_number(Buffer *out, unsigned long long value) {
    char digits[24];
    unsigned count = 0;
    do {
        digits[sizeof(digits) - 1 - count++] = (char)('0' + value % 10);
        value /= 10;
    } while (value && count < sizeof(digits));
    return buffer_append(out, digits + sizeof(digits) - count, count);
}

int buffer_append_hresult(Buffer *out, HRESULT value) {
    static const char hex[] = "0123456789ABCDEF";
    char text[13] = {'"', '0', 'x'};
    unsigned bits = (unsigned)value;
    for (unsigned i = 0; i < 8; ++i) {
        text[3 + i] = hex[(bits >> (28 - 4 * i)) & 15];
    }
    text[11] = '"';
    return buffer_append(out, text, 12);
}

/* Diagnostics in forzamp.log: a line once per flag. */
void net_log_once(volatile LONG *flag, const char *message) {
    if (!InterlockedCompareExchange(flag, 1, 0)) {
        log_append(message);
    }
}

void net_log_guid(const char *prefix, const unsigned char *guid) {
    static const char digits[] = "0123456789abcdef";
    Buffer line = {0};
    char hex[33];
    for (unsigned i = 0; i < 16; ++i) {
        hex[2 * i] = digits[guid[i] >> 4];
        hex[2 * i + 1] = digits[guid[i] & 15];
    }
    hex[32] = 0;
    if (buffer_append_text(&line, prefix) && buffer_append_text(&line, hex) &&
        buffer_append_text(&line, " (raw GUID bytes)\r\n")) {
        log_append((const char *)line.data);
    }
    buffer_free(&line);
}
