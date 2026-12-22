/* ForzaMP hook, GPL-3.0-or-later (see LICENSE).

   The online session's HTTP (docs/contracts/MOD_ONLINE.md 3): one synchronous WinHTTP request per call, through the network
   layer's lazily loaded WinHTTP (net_http.c), no proxy, http or https as the origin says, bounded (connect 5 s, the answer
   `timeout_ms`, the response headers included). Nothing here logs; the bearer is zeroed after use. */
#include "online.h"
#include "../forzamp.h"
#include "../net/net_http.h"
#include "../../core/support.h"

int fi_online_origin(const char *url, FiOnlineOrigin *out) {
    size_t n = text_length(url), at;
    unsigned port = 0;
    out->host[0] = 0;
    out->prefix[0] = 0;
    out->port = 0;
    out->secure = n >= 8 && memory_equal(url, "https://", 8);
    at = out->secure ? 8 : n >= 7 && memory_equal(url, "http://", 7) ? 7 : 0;
    if (!at) return 0;
    size_t host = at, host_end;
    if (at < n && url[at] == '[') { /* an IPv6 literal, kept with its brackets */
        while (at < n && url[at] != ']') ++at;
        if (at >= n) return 0;
        ++at;
    } else {
        while (at < n && url[at] != ':' && url[at] != '/') ++at;
    }
    host_end = at;
    if (host_end == host || host_end - host >= ARRAY_COUNT(out->host)) return 0;
    if (at < n && url[at] == ':') {
        size_t digits = ++at;
        while (at < n && url[at] >= '0' && url[at] <= '9' && at - digits < 6) port = port * 10u + (unsigned)(url[at++] - '0');
        if (at == digits || !port || port > 65535u) return 0;
    } else {
        port = out->secure ? 443u : 80u;
    }
    if (at < n && url[at] != '/') return 0;
    size_t path = at, path_end = n;
    while (path_end > path && url[path_end - 1] == '/') --path_end;
    if (path_end - path >= sizeof(out->prefix)) return 0;
    for (size_t i = 0; i < n; ++i) {
        if (url[i] <= 0x20 || url[i] >= 0x7f) return 0;
    }
    for (size_t i = host; i < host_end; ++i) out->host[i - host] = (wchar_t)url[i];
    out->host[host_end - host] = 0;
    memory_copy(out->prefix, url + path, path_end - path);
    out->prefix[path_end - path] = 0;
    out->port = (unsigned short)port;
    return 1;
}

static size_t http_put(wchar_t *out, size_t at, const char *text) {
    for (size_t i = 0; text[i]; ++i) out[at++] = (wchar_t)(unsigned char)text[i];
    out[at] = 0;
    return at;
}

unsigned fi_online_http(const FiOnlineOrigin *origin, const wchar_t *method, const char *path, const char *bearer, const char *game,
                        const char *body, size_t body_size, unsigned timeout_ms, char *out, size_t cap, FiOnlineReply *reply) {
    HINTERNET session = 0, connection = 0, request = 0;
    DWORD status = 0, number = 0, field = sizeof(DWORD);
    size_t used = 0;
    int whole = 1;
    reply->status = 0;
    reply->size = 0;
    reply->retry_after = 0;
    if (cap) out[0] = 0;
    if (cap < 2 || body_size > 0x100000u || !net_load_winhttp()) return 0;
    size_t url_size = text_length(origin->prefix) + text_length(path) + 1;
    size_t header_size = 128 + (bearer ? text_length(bearer) : 0) + (game ? text_length(game) : 0);
    size_t bytes = (url_size + header_size) * sizeof(wchar_t);
    HANDLE heap = GetProcessHeap();
    wchar_t *scratch = (wchar_t *)HeapAlloc(heap, 0, bytes);
    if (!scratch) return 0;
    wchar_t *url = scratch, *headers = scratch + url_size;
    http_put(url, http_put(url, 0, origin->prefix), path);
    size_t h = 0;
    headers[0] = 0;
    if (bearer) {
        h = http_put(headers, h, "Authorization: Bearer ");
        h = http_put(headers, h, bearer);
        h = http_put(headers, h, "\r\n");
    }
    if (game) {
        h = http_put(headers, h, "X-Fi-Game: ");
        h = http_put(headers, h, game);
        h = http_put(headers, h, "\r\n");
    }
    if (body) h = http_put(headers, h, "Content-Type: application/json\r\n");
    h = http_put(headers, h, "Accept: application/json\r\n");
    session = http_open(L"ForzaMP-hook/" MOD_VERSION_WIDE, WINHTTP_ACCESS_TYPE_NO_PROXY, WINHTTP_NO_PROXY_NAME,
                        WINHTTP_NO_PROXY_BYPASS, 0);
    connection = session ? http_connect(session, origin->host, origin->port, 0) : 0;
    request = connection ? http_open_request(connection, method, url, NULL, WINHTTP_NO_REFERER, WINHTTP_DEFAULT_ACCEPT_TYPES,
                                             origin->secure ? WINHTTP_FLAG_SECURE : 0)
                         : 0;
    if (!request) goto done;
    {
        /* never followed: a redirect would carry the bearer, and on 307/308 the pin or the identity token, to another
           origin; a request whose redirects cannot be turned off is not sent */
        DWORD never = WINHTTP_OPTION_REDIRECT_POLICY_NEVER, off = WINHTTP_DISABLE_REDIRECTS;
        int policy = http_set_option(session, WINHTTP_OPTION_REDIRECT_POLICY, &never, sizeof(never));
        int disabled = http_set_option(request, WINHTTP_OPTION_DISABLE_FEATURE, &off, sizeof(off));
        if (!policy && !disabled) goto done;
    }
    net_bound_handle(request, timeout_ms < 5000u ? timeout_ms : 5000u, 10000u, timeout_ms, 1);
    if (!http_send(request, headers, (DWORD)-1L, body ? (LPVOID)(uintptr_t)body : WINHTTP_NO_REQUEST_DATA, (DWORD)body_size,
                   (DWORD)body_size, 0) ||
        !http_receive(request, NULL) ||
        !http_query_headers(request, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_HEADER_NAME_BY_INDEX, &status,
                            &field, WINHTTP_NO_HEADER_INDEX)) {
        status = 0;
        goto done;
    }
    if (status >= 300 && status < 400) goto done; /* a redirect is a failure (on_fail: not a success); its body unread */
    {
        /* Retry-After as text: WinHTTP refuses WINHTTP_QUERY_FLAG_NUMBER for it (ERROR_WINHTTP_INVALID_QUERY_REQUEST). Delay
           seconds only (what the server sends); an HTTP-date, or a value that does not read, counts as 1 s. */
        wchar_t text[32];
        DWORD bytes = sizeof(text);
        if (http_query_headers(request, WINHTTP_QUERY_RETRY_AFTER, WINHTTP_HEADER_NAME_BY_INDEX, text, &bytes,
                               WINHTTP_NO_HEADER_INDEX)) {
            size_t chars = bytes / sizeof(wchar_t), i = 0;
            while (i < chars && (text[i] == L' ' || text[i] == L'\t')) ++i;
            for (number = 0; i < chars && text[i] >= L'0' && text[i] <= L'9' && number < 100000u; ++i) {
                number = number * 10u + (DWORD)(text[i] - L'0');
            }
            reply->retry_after = number ? (unsigned)number : 1u;
        }
    }
    for (;;) {
        DWORD available = 0, read = 0;
        if (!http_query_available(request, &available) || !available) break;
        if (used + available >= cap) {
            whole = 0; /* the answer does not fit: drained, not used */
            char chunk[256];
            if (!http_read(request, chunk, available < sizeof(chunk) ? available : sizeof(chunk), &read) || !read) break;
            fi_udp_zero(chunk, sizeof(chunk));
            continue;
        }
        if (!http_read(request, out + used, available, &read) || !read) break;
        used += read;
    }
    if (!whole) {
        fi_udp_zero(out, cap);
        used = 0;
    }
    out[used] = 0;
    reply->size = used;
done:
    if (request) http_close(request);
    if (connection) http_close(connection);
    if (session) http_close(session);
    fi_udp_zero(scratch, bytes); /* the bearer */
    HeapFree(heap, 0, scratch);
    reply->status = status;
    return status;
}
