/* ForzaMP hook, GPL-3.0-or-later (see LICENSE).

   Host test for src/forzamp/net/net_buffer.c (W10), built for Windows by tests/net_buffer_test.py and run
   there or under wine. Checked: the two zero bytes after every buffer's content; the case-blind wide prefix;
   the JSON string appenders (quotes, backslashes and control characters escaped, wide text as UTF-8, an
   empty text as ""); base64 (RFC 4648's vectors, padding included); decimal numbers up to 2^64 - 1; the
   quoted HRESULT; net_log_once's single line. */
#include <windows.h>
#include <stdio.h>
#include <string.h>

#include "../src/forzamp/net/net_buffer.c"

static char test_log[4096];
static unsigned test_lines;
void log_append(const char *message) {
    ++test_lines;
    strncat(test_log, message, sizeof(test_log) - strlen(test_log) - 1);
}
void memory_copy(void *destination, const void *source, size_t size) { memcpy(destination, source, size); }
size_t text_length(const char *text) { return strlen(text); }

static int failures;
static void check(int ok, const char *what) {
    printf("  %-74s %s\n", what, ok ? "ok" : "FAIL");
    failures += !ok;
}

/* The buffer holds exactly `want` (and two zero bytes after it); the buffer is freed. */
static int holds(Buffer *buffer, const char *want) {
    size_t n = strlen(want);
    int ok = buffer->size == n && (!n || !memcmp(buffer->data, want, n)) && buffer->data && !buffer->data[n] &&
             !buffer->data[n + 1];
    if (!ok) printf("    got %.*s\n", (int)buffer->size, buffer->data ? (const char *)buffer->data : "");
    buffer_free(buffer);
    return ok;
}

int main(void) {
    Buffer b = {0};
    check(*buffer_wide(&b) == 0, "an empty buffer reads as the empty wide text");
    check(buffer_append_text(&b, "abc") && holds(&b, "abc"), "text appended, two zero bytes after it");
    for (int i = 0; i < 600; ++i) buffer_append(&b, "x", 1);
    check(b.size == 600 && b.capacity >= 602 && !b.data[600] && !b.data[601], "growth keeps the content and the zero bytes");
    buffer_free(&b);
    check(!b.data && !b.size && !b.capacity, "buffer_free leaves an empty buffer");
    buffer_append_wide(&b, L"Wide");
    check(b.size == 8 && !wcscmp(buffer_wide(&b), L"Wide"), "wide text appended, terminated");
    buffer_free(&b);

    check(wide_length(L"abc") == 3 && wide_length(0) == 0, "wide_length (null is 0)");
    check(wide_starts_ignore_case(L"Content-Length: 5", 17, L"content-length:"), "wide prefix, case ignored");
    check(!wide_starts_ignore_case(L"Content", 7, L"content-length:"), "a prefix longer than the text is no match");
    check(!wide_starts_ignore_case(L"Host: x", 7, L"hosts"), "a different prefix is no match");

    static const unsigned char raw[] = {'a', '"', 'b', '\\', 'c', '\n', 0x01, 0x1f, 0xc3, 0xa9};
    buffer_append_json_utf8(&b, raw, sizeof(raw));
    check(holds(&b, "\"a\\\"b\\\\c\\u000a\\u0001\\u001f\xc3\xa9\""), "JSON bytes: quote, backslash, controls escaped");
    buffer_append_json_wide(&b, L"x\"\x00e9", 3);
    check(holds(&b, "\"x\\\"\xc3\xa9\""), "JSON wide text as UTF-8");
    buffer_append_json_wide(&b, L"", 0);
    check(holds(&b, "\"\""), "JSON empty wide text");
    buffer_append_json_wide(&b, L"abcdef", 2);
    check(holds(&b, "\"ab\""), "JSON wide text: only `length` characters");

    static const char *const plain[] = {"", "f", "fo", "foo", "foob", "fooba", "foobar"};
    static const char *const coded[] = {"\"\"", "\"Zg==\"", "\"Zm8=\"", "\"Zm9v\"", "\"Zm9vYg==\"", "\"Zm9vYmE=\"",
                                        "\"Zm9vYmFy\""};
    int base64 = 1;
    for (unsigned i = 0; i < 7; ++i) {
        buffer_append_base64(&b, (const unsigned char *)plain[i], strlen(plain[i]));
        base64 &= holds(&b, coded[i]);
    }
    static const unsigned char high[] = {0xff, 0xfe, 0x00};
    buffer_append_base64(&b, high, 3);
    base64 &= holds(&b, "\"//4A\"");
    check(base64, "base64: RFC 4648 vectors, high bytes and zeros");

    buffer_append_number(&b, 0);
    int numbers = holds(&b, "0");
    buffer_append_number(&b, 1234567890);
    numbers &= holds(&b, "1234567890");
    buffer_append_number(&b, 18446744073709551615ull);
    numbers &= holds(&b, "18446744073709551615");
    check(numbers, "decimal numbers: 0, ten digits, 2^64 - 1");

    buffer_append_hresult(&b, (HRESULT)0x800C0005L);
    int hresults = holds(&b, "\"0x800C0005\"");
    buffer_append_hresult(&b, S_OK);
    hresults &= holds(&b, "\"0x00000000\"");
    buffer_append_hresult(&b, (HRESULT)0x80072F76L);
    hresults &= holds(&b, "\"0x80072F76\"");
    check(hresults, "HRESULT: quoted, 0x and eight upper-case hex digits");

    static volatile LONG flag;
    net_log_once(&flag, "NETWORK: once.\r\n");
    net_log_once(&flag, "NETWORK: once.\r\n");
    check(test_lines == 1 && !strcmp(test_log, "NETWORK: once.\r\n"), "net_log_once: one line per flag");

    static const unsigned char guid[16] = {0x09, 0x6a, 0xd9, 0x88, 0x92, 0xf1, 0xd4, 0x11,
                                           0xa6, 0x5f, 0x00, 0x40, 0x96, 0x32, 0x51, 0xe5};
    test_log[0] = 0;
    net_log_guid("NETWORK: CLSID ", guid);
    check(!strcmp(test_log, "NETWORK: CLSID 096ad98892f1d411a65f0040963251e5 (raw GUID bytes)\r\n"),
          "net_log_guid: the raw bytes in lower-case hex");

    printf(failures ? "net_buffer_test: %d FAILED\n" : "net_buffer_test: ok\n", failures);
    return failures != 0;
}
