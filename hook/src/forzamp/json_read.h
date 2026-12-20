/* ForzaMP hook, GPL-3.0-or-later (see LICENSE).

   The hook's JSON reader (from launch.c, shared with online/): one flat or nested object read member by member, so a key is
   only ever matched where a key stands, never inside a value. Strings are read as they are: json_text takes no escapes (every
   value the hook reads is plain ASCII or UTF-8 without quotes), so a sender writes its values unescaped. Header only. */
#ifndef FI_JSON_READ_H
#define FI_JSON_READ_H
#include "../core/support.h"

typedef struct {
    const char *at, *end;
} FiJson;

static inline void json_space(FiJson *j) {
    while (j->at < j->end && (*j->at == ' ' || *j->at == '\t' || *j->at == '\r' || *j->at == '\n')) {
        ++j->at;
    }
}

/* Past one string (at its opening quote): 1, or 0 when it does not end. */
static inline int json_skip_string(FiJson *j) {
    for (++j->at; j->at < j->end; ++j->at) {
        if (*j->at == '\\') {
            ++j->at;
        } else if (*j->at == '"') {
            ++j->at;
            return 1;
        }
    }
    return 0;
}

/* Past one value of any kind (nested objects and arrays by depth): 1, or 0 when malformed. */
static inline int json_skip_value(FiJson *j) {
    int depth = 0;
    json_space(j);
    do {
        if (j->at >= j->end) {
            return 0;
        }
        char c = *j->at;
        if (c == '"') {
            if (!json_skip_string(j)) {
                return 0;
            }
        } else if (c == '{' || c == '[') {
            ++depth;
            ++j->at;
        } else if (c == '}' || c == ']') {
            if (--depth < 0) {
                return 0;
            }
            ++j->at;
        } else {
            /* a number or a literal; inside a nested value also a separator or a space */
            const char *start = j->at;
            while (j->at < j->end && *j->at != ',' && *j->at != '}' && *j->at != ']' && *j->at != '"' &&
                   *j->at != '{' && *j->at != '[' && *j->at != ' ' && *j->at != '\t' && *j->at != '\r' &&
                   *j->at != '\n') {
                ++j->at;
            }
            if (j->at == start) {
                if (depth == 0) {
                    return 0;
                }
                ++j->at;
            }
        }
    } while (depth > 0);
    return 1;
}

/* The value of member `key` of the object `json` (`size` bytes): its first byte in `*value`
   and its extent in `*value_end` (a string: from the quote after the opening one to the closing
   one). 1 found, 0 absent or malformed. */
static inline int json_member(const char *json, size_t size, const char *key, const char **value, const char **value_end) {
    FiJson j = {json, json + size};
    size_t key_size = text_length(key);
    json_space(&j);
    if (j.at >= j.end || *j.at++ != '{') {
        return 0;
    }
    for (;;) {
        json_space(&j);
        if (j.at < j.end && *j.at == '}') {
            return 0;
        }
        if (j.at >= j.end || *j.at != '"') {
            return 0;
        }
        const char *name = j.at + 1;
        if (!json_skip_string(&j)) {
            return 0;
        }
        size_t name_size = (size_t)(j.at - 1 - name);
        json_space(&j);
        if (j.at >= j.end || *j.at++ != ':') {
            return 0;
        }
        json_space(&j);
        const char *start = j.at;
        if (!json_skip_value(&j)) {
            return 0;
        }
        if (name_size == key_size && memory_equal(name, key, key_size)) {
            *value = start;
            *value_end = j.at;
            return 1;
        }
        json_space(&j);
        if (j.at < j.end && *j.at == ',') {
            ++j.at;
            continue;
        }
        return 0;
    }
}

/* A string member without escapes (every claim this hook reads is plain ASCII or UTF-8 without
   quotes): its bytes in `*text`, its length in `*size`. */
static inline int json_text(const char *json, size_t size, const char *key, const char **text, size_t *length) {
    const char *value, *end;
    if (!json_member(json, size, key, &value, &end) || end - value < 2 || *value != '"' || end[-1] != '"') {
        return 0;
    }
    for (const char *p = value + 1; p < end - 1; ++p) {
        if (*p == '\\' || (unsigned char)*p < 0x20) {
            return 0;
        }
    }
    *text = value + 1;
    *length = (size_t)(end - value - 2);
    return 1;
}

/* An unsigned integer member (JSON number, digits only, below 2^64; the tickets, and 4.0's lobby intent seq). */
static inline int json_u64(const char *json, size_t size, const char *key, unsigned long long *out) {
    const char *value, *end;
    unsigned long long n = 0;
    if (!json_member(json, size, key, &value, &end) || value == end) {
        return 0;
    }
    for (const char *p = value; p < end; ++p) {
        if (*p < '0' || *p > '9' || n > (~0ull - (unsigned)(*p - '0')) / 10) {
            return 0;
        }
        n = n * 10 + (unsigned)(*p - '0');
    }
    *out = n;
    return 1;
}
#endif
