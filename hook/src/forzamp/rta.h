/* ForzaMP hook, GPL-3.0-or-later (see LICENSE).

   4.0 (FH3, the FH3 list W7): the pure half of the hook's fake Xbox Live RTA (real-time activity) websocket.
   rta.c wraps Windows.Networking.Sockets.MessageWebSocket and answers, in the hook, the one socket the game's XSAPI opens
   to wss://rta.xboxlive.com/connect (sub-protocol rta.xboxlive.com.V2); this header holds what does not touch COM: which
   Uri is that socket, and the reply to each frame the game writes (JSON arrays: [1,seq,uri] subscribe, [2,seq,subId]
   unsubscribe). Header only, no dependency but <stddef.h>: tests include it as it is, the way game_profile.h's pure helpers
   are. Nothing here allocates; every buffer is the caller's. */
#ifndef FI_RTA_H
#define FI_RTA_H
#include <stddef.h>

/* The websocket the hook answers (ConnectAsync's Uri, scheme and host in any case, nothing after the path). */
#define FI_RTA_URI L"wss://rta.xboxlive.com/connect"
/* The one subscription it grants: the multiplayer service's connection (its ConnectionId goes into the session writes). */
#define FI_RTA_CONNECTIONS_URI "https://sessiondirectory.xboxlive.com/connections/"
#define FI_RTA_GUID_CAPACITY 37 /* "8-4-4-4-12" and the terminator */
/* No reply is longer than this (the guid, two integers of at most 18 digits and the fixed text); callers size their buffer so. */
#define FI_RTA_REPLY_MAX 160

/* What fi_rta_handle made of a frame. */
enum {
    FI_RTA_MALFORMED = 0,    /* not a frame the game's XSAPI writes: no reply */
    FI_RTA_SUBSCRIBED = 1,   /* [1,seq,connections uri]: [1,seq,0,subId,{"ConnectionId":"..."}] */
    FI_RTA_REFUSED = 2,      /* [1,seq,any other uri]: [1,seq,1,"not supported"] */
    FI_RTA_UNSUBSCRIBED = 3  /* [2,seq,subId]: [2,seq,0] */
};

/* One socket's state: the ConnectionId it answers (one per socket) and the next subscription id (small, from 1, unique per socket). */
typedef struct {
    unsigned next_subscription;
    char connection_id[FI_RTA_GUID_CAPACITY];
} FiRtaSession;

static inline int fi_rta_lower(int c) { return c >= 'A' && c <= 'Z' ? c + ('a' - 'A') : c; }

/* ConnectAsync's Uri `uri` is the RTA endpoint: wss://rta.xboxlive.com/connect, the scheme and host in any case, the path as is, and
   nothing after it (no query, fragment, port or trailing slash). Anything else, and null, is another socket: Azimuth's. Pure. */
static inline int fi_rta_uri_is(const wchar_t *uri) {
    static const wchar_t want[] = FI_RTA_URI;
    const size_t authority = 22; /* "wss://rta.xboxlive.com" */
    if (!uri) return 0;
    for (size_t i = 0; i < sizeof(want) / sizeof(want[0]); ++i) {
        wchar_t have = uri[i];
        if (i < authority ? (have > 127 || fi_rta_lower((int)have) != fi_rta_lower((int)want[i])) : have != want[i]) return 0;
        if (!have) return 1; /* both ended together */
    }
    return 0;
}

/* The guid text of 16 bytes (a version 4 guid: the version and variant bits are set in the text, `bytes` is not changed). */
static inline void fi_rta_guid_text(const unsigned char bytes[16], char out[FI_RTA_GUID_CAPACITY]) {
    static const char hex[] = "0123456789abcdef";
    size_t o = 0;
    for (unsigned i = 0; i < 16; ++i) {
        unsigned value = bytes[i];
        if (i == 6) value = (value & 0x0fu) | 0x40u;
        if (i == 8) value = (value & 0x3fu) | 0x80u;
        if (i == 4 || i == 6 || i == 8 || i == 10) out[o++] = '-';
        out[o++] = hex[value >> 4];
        out[o++] = hex[value & 15u];
    }
    out[o] = 0;
}

/* A session for one socket: `connection_id` is the text it answers (at most 36 characters, copied); null makes it the empty string. */
static inline void fi_rta_session_init(FiRtaSession *session, const char *connection_id) {
    size_t n = 0;
    session->next_subscription = 1;
    while (connection_id && connection_id[n] && n + 1 < sizeof(session->connection_id)) {
        session->connection_id[n] = connection_id[n];
        ++n;
    }
    session->connection_id[n] = 0;
}

/* ---- the frame reader: a JSON array of three elements, the first two unsigned integers ---- */

typedef struct {
    const char *at, *end;
} FiRtaCursor;

static inline void fi_rta_skip(FiRtaCursor *c) {
    while (c->at < c->end && (*c->at == ' ' || *c->at == '\t' || *c->at == '\r' || *c->at == '\n')) ++c->at;
}

static inline int fi_rta_expect(FiRtaCursor *c, char want) {
    fi_rta_skip(c);
    if (c->at >= c->end || *c->at != want) return 0;
    ++c->at;
    return 1;
}

/* An unsigned JSON integer of 1 to 18 digits (no sign, fraction or exponent): the digits stay where they are, in `*digits`. */
static inline int fi_rta_number(FiRtaCursor *c, const char **digits, size_t *count) {
    fi_rta_skip(c);
    const char *p = c->at;
    while (p < c->end && *p >= '0' && *p <= '9') ++p;
    size_t n = (size_t)(p - c->at);
    if (!n || n > 18 || (n > 1 && *c->at == '0')) return 0;
    if (p < c->end && (*p == '.' || *p == 'e' || *p == 'E')) return 0;
    *digits = c->at;
    *count = n;
    c->at = p;
    return 1;
}

/* A JSON string into `out` (capacity `capacity`, with its terminator), escapes decoded (a \u escape above 0x7f becomes '?', the
   text is only compared). 0 for anything that is not a complete string or does not fit. */
static inline int fi_rta_string(FiRtaCursor *c, char *out, size_t capacity) {
    size_t n = 0;
    if (!fi_rta_expect(c, '"')) return 0;
    while (c->at < c->end && *c->at != '"') {
        int ch = (unsigned char)*c->at++;
        if (ch < 0x20) return 0;
        if (ch == '\\') {
            if (c->at >= c->end) return 0;
            ch = (unsigned char)*c->at++;
            switch (ch) {
            case '"': case '\\': case '/': break;
            case 'b': ch = '\b'; break;
            case 'f': ch = '\f'; break;
            case 'n': ch = '\n'; break;
            case 'r': ch = '\r'; break;
            case 't': ch = '\t'; break;
            case 'u': {
                unsigned value = 0;
                if (c->end - c->at < 4) return 0;
                for (int i = 0; i < 4; ++i) {
                    int h = (unsigned char)*c->at++;
                    int digit = h >= '0' && h <= '9' ? h - '0' : h >= 'a' && h <= 'f' ? h - 'a' + 10 : h >= 'A' && h <= 'F' ? h - 'A' + 10 : -1;
                    if (digit < 0) return 0;
                    value = value * 16u + (unsigned)digit;
                }
                ch = value < 0x80u && value >= 0x20u ? (int)value : '?';
                break;
            }
            default: return 0;
            }
        }
        if (n + 1 >= capacity) return 0;
        out[n++] = (char)ch;
    }
    if (c->at >= c->end) return 0; /* no closing quote */
    ++c->at;
    out[n] = 0;
    return 1;
}

typedef struct {
    char *out;
    size_t capacity, size;
    int overflow;
} FiRtaWriter;

static inline void fi_rta_put(FiRtaWriter *w, const char *text, size_t length) {
    if (w->size + length + 1 > w->capacity) {
        w->overflow = 1;
        return;
    }
    for (size_t i = 0; i < length; ++i) w->out[w->size++] = text[i];
    w->out[w->size] = 0;
}

static inline void fi_rta_puts(FiRtaWriter *w, const char *text) {
    size_t n = 0;
    while (text[n]) ++n;
    fi_rta_put(w, text, n);
}

static inline int fi_rta_same(const char *left, const char *right) {
    while (*left && *left == *right) ++left, ++right;
    return *left == *right;
}

/* The reply to one frame the game wrote (`length` bytes of UTF-8 text, not null terminated).
   - [1,seq,"https://sessiondirectory.xboxlive.com/connections/"] -> [1,seq,0,subId,{"ConnectionId":"<this socket's guid>"}] (FI_RTA_SUBSCRIBED)
   - [1,seq,"<any other uri>"] -> [1,seq,1,"not supported"] (FI_RTA_REFUSED; the game reads element 3 of an error as a string)
   - [2,seq,subId] -> [2,seq,0] (FI_RTA_UNSUBSCRIBED)
   - anything else: FI_RTA_MALFORMED, nothing written (an unknown kind, another number of elements, a bad number, text after the array).
   `reply` is the caller's buffer (FI_RTA_REPLY_MAX is enough); *reply_length is the text's length, 0 for no reply. The sequence number
   is echoed digit for digit. No events and no keepalive exist: this is the whole conversation. Pure (the session's subscription counter
   is the only state). */
static inline int fi_rta_handle(FiRtaSession *session, const char *frame, size_t length, char *reply, size_t capacity,
                                size_t *reply_length) {
    FiRtaCursor c = {frame, frame + length};
    FiRtaWriter w = {reply, capacity, 0, 0};
    const char *kind, *seq, *third;
    size_t kind_n, seq_n, third_n;
    char uri[256];
    int result;
    *reply_length = 0;
    if (capacity) reply[0] = 0;
    if (!frame || !capacity || !fi_rta_expect(&c, '[') || !fi_rta_number(&c, &kind, &kind_n) || !fi_rta_expect(&c, ',') ||
        !fi_rta_number(&c, &seq, &seq_n) || !fi_rta_expect(&c, ',')) {
        return FI_RTA_MALFORMED;
    }
    if (kind_n == 1 && *kind == '1') {
        if (!fi_rta_string(&c, uri, sizeof(uri))) return FI_RTA_MALFORMED;
        result = fi_rta_same(uri, FI_RTA_CONNECTIONS_URI) ? FI_RTA_SUBSCRIBED : FI_RTA_REFUSED;
    } else if (kind_n == 1 && *kind == '2') {
        if (!fi_rta_number(&c, &third, &third_n)) return FI_RTA_MALFORMED;
        result = FI_RTA_UNSUBSCRIBED;
    } else {
        return FI_RTA_MALFORMED;
    }
    if (!fi_rta_expect(&c, ']')) return FI_RTA_MALFORMED;
    fi_rta_skip(&c);
    if (c.at != c.end) return FI_RTA_MALFORMED;
    fi_rta_puts(&w, result == FI_RTA_UNSUBSCRIBED ? "[2," : "[1,");
    fi_rta_put(&w, seq, seq_n);
    if (result == FI_RTA_SUBSCRIBED) {
        char id[12];
        unsigned value = session->next_subscription++, digits = 0;
        char reversed[12];
        do {
            reversed[digits++] = (char)('0' + value % 10u);
            value /= 10u;
        } while (value && digits < sizeof(reversed));
        for (unsigned i = 0; i < digits; ++i) id[i] = reversed[digits - 1 - i];
        id[digits] = 0;
        fi_rta_puts(&w, ",0,");
        fi_rta_puts(&w, id);
        fi_rta_puts(&w, ",{\"ConnectionId\":\"");
        fi_rta_puts(&w, session->connection_id);
        fi_rta_puts(&w, "\"}]");
    } else if (result == FI_RTA_REFUSED) {
        fi_rta_puts(&w, ",1,\"not supported\"]");
    } else {
        fi_rta_puts(&w, ",0]");
    }
    if (w.overflow) {
        if (capacity) reply[0] = 0;
        return FI_RTA_MALFORMED;
    }
    *reply_length = w.size;
    return result;
}

#endif
