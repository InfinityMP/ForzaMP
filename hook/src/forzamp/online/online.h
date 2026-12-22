/* ForzaMP hook, GPL-3.0-or-later (see LICENSE).

   The mod's own online session for a start by Infinity Launcher (docs/contracts/MOD_ONLINE.md): Infinity Launcher writes
   <Azimuth>\data\forzamp\online.ini and sets INFINITY_LAUNCHER=1, then never talks to the game again. The hook signs in at
   the Identity Provider, takes and keeps the seat on the ForzaMP server and follows the lobby seat (what the ForzaMP
   launcher did), and answers the local API routes launch.c asks (lapi.c) in-process. */
#ifndef FI_ONLINE_H
#define FI_ONLINE_H
#include "../../core/forzamp_base.h"

/* online_ini.c: online.ini as read (the secret `pin` included: zeroed by the caller once used). */
typedef struct {
    char server[256];   /* the seat server's base URL, no trailing '/' (also the identity token's audience) */
    char identity[256]; /* the Identity Provider's base URL; "" the server itself */
    char name[20];      /* pin_name: the gamertag */
    char pin[48];       /* pin: this device's key (never logged) */
    int consent;        /* consent18=1 */
    int discord;        /* pin_discord=1 */
} FiOnlineIni;

/* online.ini's text (`size` bytes) into `out`: 0 when it has a valid server, pin_name and pin; else what is wrong, as a
   short English phrase naming the key, never its value (static text). */
const char *fi_online_ini_parse(const char *text, size_t size, FiOnlineIni *out);

/* cfg.c: 1 when this is Infinity Launcher's start (INFINITY_LAUNCHER=1 and <root>\data\forzamp\online.ini
   reads as MOD_ONLINE.md 2 says); the session then starts on its own thread. 0 otherwise, with `*why` "" when
   INFINITY_LAUNCHER is not 1, else what is wrong (static text, no value of the file). */
int fi_online_load(const wchar_t *root, const char **why);
/* The <root> fi_online_load took ("" before): the in-game overlay is loaded from its data\forzamp folder (lapi.c). */
const wchar_t *fi_online_root(void);

/* online_session.c: takes the settings (copied; the caller zeroes its own) and starts the session thread, once. */
void fi_online_begin(const FiOnlineIni *ini);
/* 1 once fi_online_begin ran: fi_lapi_call / fi_lapi_send are answered by fi_online_local. */
int fi_online_active(void);
/* One local API request answered in-process (MOD_ONLINE.md 4): the HTTP status, the answer NUL-terminated in `out`, its
   length in `*size` (0 when it did not fit). */
unsigned fi_online_local(const wchar_t *method, const wchar_t *path, const char *body, size_t body_size, char *out, size_t cap,
                         size_t *size);
/* Ends the server session and presence (best effort, 2 s each); nothing more is asked afterwards. */
void fi_online_end(void);
/* launch.c: the game read its identity before the seat came (the server full: the session still queued, or seated a moment
   too late), so this process plays offline. The session thread keeps the place in the queue in the background (MOD_ONLINE.md
   3.9): toasts with the place, and once a seat is granted a toast to start the game again (the identity a running game read
   cannot change), the seat held a while for that next start. 1 when the place is held, 0 when there is none to hold. */
int fi_online_queue_hold(void);

/* online_http.c: one HTTP request to an origin (http or https, no proxy). */
typedef struct {
    wchar_t host[256];
    unsigned short port;
    int secure;
    char prefix[128]; /* the base URL's path, no trailing '/' ("" none) */
} FiOnlineOrigin;
/* `url` (http[s]://host[:port][/path], printable ASCII) into `out`: 1 when it is that shape. */
int fi_online_origin(const char *url, FiOnlineOrigin *out);
typedef struct {
    unsigned status;      /* 0: no answer */
    size_t size;          /* the body's length in `out` (0 when it did not fit) */
    unsigned retry_after; /* Retry-After in seconds, 0 none */
} FiOnlineReply;
/* `method` origin+prefix+`path` (ASCII) with Authorization: Bearer `bearer` and X-Fi-Game: `game` when not 0, a JSON body when
   `body` is not 0; `timeout_ms` bounds the answer (connect at most 5 s). The status (0: none). */
unsigned fi_online_http(const FiOnlineOrigin *origin, const wchar_t *method, const char *path, const char *bearer, const char *game,
                        const char *body, size_t body_size, unsigned timeout_ms, char *out, size_t cap, FiOnlineReply *reply);
#endif
