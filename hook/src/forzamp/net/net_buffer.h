/* ForzaMP hook, GPL-3.0-or-later (see LICENSE). */
/* net_buffer.c: the network layer's buffers and the text helpers its modules share. */
#ifndef FI_NET_BUFFER_H
#define FI_NET_BUFFER_H
#include "../../core/forzamp_base.h"

typedef struct {
    unsigned char *data;
    size_t size, capacity;
} Buffer;

/* HeapAlloc'd, zeroed; net_free takes null. */
void *net_alloc(size_t size);
void net_free(void *pointer);
/* Room for `extra` more bytes (plus the two zero bytes); 0 when it cannot grow. */
int buffer_reserve(Buffer *buffer, size_t extra);
int buffer_append(Buffer *buffer, const void *source, size_t size);
int buffer_append_text(Buffer *buffer, const char *text);
int buffer_append_wide(Buffer *buffer, const wchar_t *text);
void buffer_free(Buffer *buffer);
/* The content as wide text ("" when empty). */
const wchar_t *buffer_wide(const Buffer *buffer);
size_t wide_length(const wchar_t *text);
wchar_t wide_lower(wchar_t c);
/* `text` (`length` characters) starts with `prefix`, ASCII letters' case ignored. */
int wide_starts_ignore_case(const wchar_t *text, size_t length, const wchar_t *prefix);
/* A JSON string of the bytes (", \ and control characters escaped) or of the wide text (as UTF-8). */
int buffer_append_json_utf8(Buffer *out, const unsigned char *text, size_t size);
int buffer_append_json_wide(Buffer *out, const wchar_t *text, size_t length);
/* A JSON string of the bytes in base64; the decimal number; "0x<8 hex digits>" (quoted). */
int buffer_append_base64(Buffer *out, const unsigned char *data, size_t size);
int buffer_append_number(Buffer *out, unsigned long long value);
int buffer_append_hresult(Buffer *out, HRESULT value);
/* `message` in forzamp.log the first time `flag` is set. */
void net_log_once(volatile LONG *flag, const char *message);
/* "<prefix><32 hex digits> (raw GUID bytes)" in forzamp.log. */
void net_log_guid(const char *prefix, const unsigned char *guid);
#endif
