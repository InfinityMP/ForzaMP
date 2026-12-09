/* ForzaMP hook, GPL-3.0-or-later (see LICENSE). */
/* freeroam_line.c: free roam's log lines ("FREEROAM: ...", ASCII only, bounded) and text helpers. */
#ifndef FI_FREEROAM_LINE_H
#define FI_FREEROAM_LINE_H
#include "../../core/forzamp_base.h"

#define FR_HSTRING_MAGIC 0x32485346u

typedef struct {
    char text[384];
    size_t size;
} FrLine;

/* Declared without an initializer: zeroing the whole buffer would call memset. */
#define FR_LINE(name) \
    FrLine name;      \
    name.size = 0;    \
    name.text[0] = 0

void fr_text(FrLine *line, const char *text);
/* Wide text, characters outside printable ASCII as '?'. */
void fr_wide(FrLine *line, const wchar_t *text, size_t length);
void fr_number(FrLine *line, unsigned long long value);
void fr_hex(FrLine *line, unsigned long long value, unsigned digits);
/* The line plus a line break, into forzamp.log. */
void fr_end(FrLine *line);
/* "FREEROAM: <message>", and with " 0x<result>". */
void fr_log(const char *message);
void fr_log_hr(const char *message, HRESULT result);
/* An Azimuth HSTRING's text into `out` (its length; null and non-HSTRINGs are empty). */
size_t fr_hstring(void *value, wchar_t *out, size_t capacity);
size_t fr_wide_length(const wchar_t *text);
int fr_wide_equal(const wchar_t *left, const wchar_t *right);
/* Standard base64 of `text` into `out`; and back (padding optional): the decoded length, or -1. */
void fr_base64_encode(const char *text, wchar_t *out, size_t capacity);
int fr_base64_decode(const wchar_t *text, char *out, size_t capacity);
#endif
