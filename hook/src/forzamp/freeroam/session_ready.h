/* ForzaMP hook, GPL-3.0-or-later (see LICENSE).

   W7b (OD-206, CR-S99 4, lobby spec 11.3-11.4, route 1), 4.0 (H8, CR-S174): the session a lobby move names for the game's
   GameSessionReady (freeroam_ready.c fi_party_session_ready): the lobby intent's gameSession {scid, templateName, name} (the
   launcher's docs/contracts/LAUNCHER_API.md "Lobby move-in"), each part 1 to 128 of [A-Za-z0-9._-]. Header only and pure:
   launch.c reads the intent with it, tests/session_ready_test.c checks it. */
#ifndef FI_SESSION_READY_H
#define FI_SESSION_READY_H

#define FI_SESSION_READY_PART 128u

/* fi_party_session_ready's result. */
enum {
    FI_SESSION_READY_INVOKED = 0,      /* the kept GameSessionReady delegate was invoked and answered S_OK */
    FI_SESSION_READY_NO_DELEGATE = 1,  /* the game never added one (or removed it): nothing was invoked */
    FI_SESSION_READY_NO_REFERENCE = 2, /* the MultiplayerSessionReference could not be made: nothing was invoked */
    FI_SESSION_READY_FAILED = 3        /* the delegate was invoked and answered a failure HRESULT */
};

typedef struct {
    char scid[FI_SESSION_READY_PART + 1], template_name[FI_SESSION_READY_PART + 1], name[FI_SESSION_READY_PART + 1];
} FiSessionReadyRef;

static inline int fi_session_ready_char(unsigned char c) {
    return (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') || (c >= '0' && c <= '9') || c == '-' || c == '_' || c == '.';
}

/* One part, `size` bytes at `text` (not NUL-terminated), into `out` (FI_SESSION_READY_PART + 1 bytes). 0: empty, too long or
   another character (`out` then holds "", never a part of it). */
static inline int fi_session_ready_part(const char *text, size_t size, char *out) {
    out[0] = 0;
    if (!text || !size || size > FI_SESSION_READY_PART) return 0;
    for (size_t i = 0; i < size; ++i) {
        if (!fi_session_ready_char((unsigned char)text[i])) return 0;
    }
    for (size_t i = 0; i < size; ++i) out[i] = text[i];
    out[size] = 0;
    return 1;
}
#endif