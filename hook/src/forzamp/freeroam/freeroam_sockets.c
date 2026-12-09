/* ForzaMP hook, GPL-3.0-or-later (see LICENSE). */
/* The game's Winsock (freeroam_sockets.h): its ws2_32 imports pointed at Windows' ws2_32, its IPv6 socket made
   dual-stack, the bound sockets' quarantine and the world traffic cut. fr_socket_lock is taken after launch.c's lock,
   never under it, and never held across a ws2_32 call. */
#include "freeroam_sockets.h"
#include "../forzamp.h"
#include "../../core/support.h"
#include "freeroam_line.h"

#define FR_IPPROTO_IPV6 41
#define FR_IPV6_V6ONLY 27

static unsigned char *fr_game;

/* ------------------------------------------------------------- winsock */
/* Windows' ws2_32, loaded on first use (the mod imports Kernel32 only). */

typedef int(WINAPI *FrBindFn)(UINT_PTR, const void *, int);
typedef int(WINAPI *FrSendToFn)(UINT_PTR, const char *, int, int, const void *, int);
typedef int(WINAPI *FrWsaSendToFn)(UINT_PTR, void *, DWORD, DWORD *, DWORD, const void *, int, void *, void *);
typedef int(WINAPI *FrRecvFromFn)(UINT_PTR, char *, int, int, void *, int *);
typedef int(WINAPI *FrWsaRecvFromFn)(UINT_PTR, void *, DWORD, DWORD *, DWORD *, void *, int *, void *, void *);
typedef int(WINAPI *FrSendFn)(UINT_PTR, const char *, int, int);
typedef int(WINAPI *FrWsaSendFn)(UINT_PTR, void *, DWORD, DWORD *, DWORD, void *, void *);
typedef int(WINAPI *FrRecvFn)(UINT_PTR, char *, int, int);
typedef int(WINAPI *FrWsaRecvFn)(UINT_PTR, void *, DWORD, DWORD *, DWORD *, void *, void *);
typedef int(WINAPI *FrSocketFn)(UINT_PTR);
typedef int(WINAPI *FrShutdownFn)(UINT_PTR, int);
typedef void(WINAPI *FrSetErrorFn)(int);
typedef BOOL(WINAPI *FrCancelIoFn)(HANDLE, LPOVERLAPPED);
typedef int(WINAPI *FrSetOptionFn)(UINT_PTR, int, int, const char *, int);
typedef int(WINAPI *FrPtonFn)(int, const wchar_t *, void *);

static HMODULE fr_ws2;
static FrBindFn fr_real_bind;
static FrSendToFn fr_real_sendto;
static FrWsaSendToFn fr_real_wsa_sendto;
static FrRecvFromFn fr_real_recvfrom;
static FrWsaRecvFromFn fr_real_wsa_recvfrom;
static FrSendFn fr_real_send;
static FrWsaSendFn fr_real_wsa_send;
static FrRecvFn fr_real_recv;
static FrWsaRecvFn fr_real_wsa_recv;
static FrSocketFn fr_real_close;
static FrShutdownFn fr_real_shutdown;
static FrSetErrorFn fr_set_error;
static FrCancelIoFn fr_cancel_io;
/* T32: the bound sockets, for the quarantine (azimuth_freeroam_suspend). fr_socket_lock guards the
   table and fr_game_socket only: it is never held across a ws2_32 call (a receive, close, bind,
   shutdown or cancel can block under Proton while the peer vanishes, and the game's closesocket
   would wait on the lock behind it). A slot the quarantine is working on is `busy`; a close or a
   failed bind meanwhile only marks it (`pending`), and the quarantine closes or forgets it when it
   is done, so a handle is never shut down after it was closed and reused. */
static SRWLOCK fr_socket_lock = SRWLOCK_INIT;
#define FR_SOCKET_LIMIT 64u
enum { FR_PENDING_NONE, FR_PENDING_DROP, FR_PENDING_CLOSE };
typedef struct {
    UINT_PTR socket; /* 0 free */
    LONG busy;       /* quarantines working on it */
    int pending;     /* FR_PENDING_* once busy ends */
} FrSocketSlot;
static FrSocketSlot fr_bound_sockets[FR_SOCKET_LIMIT];
static volatile LONG fr_quarantined; /* azimuth_freeroam_suspend ran: a bind that ends later is shut */
/* Set when the car database changed during the session (azimuth_world.c): from then on the
   game's socket sends to [::1]:9, so the world stops hearing this player and drops it, and
   the game, hearing nothing back, leaves the world. Only a copy of the destination is
   changed; the game's buffers and its overlapped sends stay as they are. */
static volatile LONG fr_cut;
static const FrSockaddrIn6 fr_nowhere = {FR_AF_INET6, 0x0900, 0, {0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1}, 0};
static FrSetOptionFn fr_real_setsockopt;
static FrPtonFn fr_real_pton;
static volatile LONG fr_sockets_state; /* 0 not yet, 1 done, 2 gave up */
static volatile UINT_PTR fr_game_socket;
static int fr_game_socket_on_port; /* 4.0: fr_game_socket is on one of the game's own UDP ports (under fr_socket_lock) */

int fr_load_ws2(void) {
    if (!fr_ws2) {
        fr_ws2 = LoadLibraryExW(L"ws2_32.dll", 0, LOAD_LIBRARY_SEARCH_SYSTEM32);
        if (!fr_ws2) {
            return 0;
        }
        fr_real_bind = (FrBindFn)(uintptr_t)GetProcAddress(fr_ws2, "bind");
        fr_real_sendto = (FrSendToFn)(uintptr_t)GetProcAddress(fr_ws2, "sendto");
        fr_real_wsa_sendto = (FrWsaSendToFn)(uintptr_t)GetProcAddress(fr_ws2, "WSASendTo");
        fr_real_recvfrom = (FrRecvFromFn)(uintptr_t)GetProcAddress(fr_ws2, "recvfrom");
        fr_real_wsa_recvfrom = (FrWsaRecvFromFn)(uintptr_t)GetProcAddress(fr_ws2, "WSARecvFrom");
        fr_real_send = (FrSendFn)(uintptr_t)GetProcAddress(fr_ws2, "send");
        fr_real_wsa_send = (FrWsaSendFn)(uintptr_t)GetProcAddress(fr_ws2, "WSASend");
        fr_real_recv = (FrRecvFn)(uintptr_t)GetProcAddress(fr_ws2, "recv");
        fr_real_wsa_recv = (FrWsaRecvFn)(uintptr_t)GetProcAddress(fr_ws2, "WSARecv");
        fr_real_close = (FrSocketFn)(uintptr_t)GetProcAddress(fr_ws2, "closesocket");
        fr_real_shutdown = (FrShutdownFn)(uintptr_t)GetProcAddress(fr_ws2, "shutdown");
        fr_set_error = (FrSetErrorFn)(uintptr_t)GetProcAddress(fr_ws2, "WSASetLastError");
        fr_cancel_io = (FrCancelIoFn)(uintptr_t)GetProcAddress(GetModuleHandleW(L"kernel32.dll"), "CancelIoEx");
        fr_real_setsockopt = (FrSetOptionFn)(uintptr_t)GetProcAddress(fr_ws2, "setsockopt");
        fr_real_pton = (FrPtonFn)(uintptr_t)GetProcAddress(fr_ws2, "InetPtonW");
    }
    return fr_real_bind && fr_real_setsockopt && fr_real_pton && fr_real_sendto && fr_real_wsa_sendto &&
           fr_real_recvfrom && fr_real_wsa_recvfrom && fr_real_send && fr_real_wsa_send && fr_real_recv &&
           fr_real_wsa_recv && fr_real_close && fr_real_shutdown && fr_set_error && fr_cancel_io;
}

/* The game's socket is IPv6 ([::]:5100, the manifest's SecureConsoleSocket) and Windows makes
   those IPv6-only: clearing IPV6_V6ONLY lets it reach IPv4 worlds as ::ffff:a.b.c.d. */
static int WINAPI fr_bind(UINT_PTR socket, const void *address, int length) {
    unsigned short family = 0;
    unsigned slot = FR_SOCKET_LIMIT;
    int fresh = 0;
    if (address && length >= 2) memory_read(address, &family, sizeof(family));
    /* 4.0: the bound port (network order in the address), against the game's own UDP ports (game_profile.h udp_ports) */
    unsigned short raw_port = 0;
    if (address && length >= 4) memory_read((const unsigned char *)address + 2, &raw_port, sizeof(raw_port));
    unsigned port = ((raw_port & 0xffu) << 8) | (raw_port >> 8);
    int on_port = fi_game_udp_port(fi_game_profile(), port);
    if (family == FR_AF_INET6 || family == FR_AF_INET) {
        /* launch.c's lock, before ours and never under it */
        if (fr_quarantined || !fi_launch_network_allowed()) {
            fr_set_error(10050); /* WSAENETDOWN: never replace the quarantined world socket */
            return -1;
        }
        /* the slot is claimed before the bind, so a quarantine meanwhile shuts this socket too */
        AcquireSRWLockExclusive(&fr_socket_lock);
        unsigned free_slot = FR_SOCKET_LIMIT;
        for (slot = 0; slot < FR_SOCKET_LIMIT && fr_bound_sockets[slot].socket != socket; ++slot) {
            if (free_slot == FR_SOCKET_LIMIT && !fr_bound_sockets[slot].socket) free_slot = slot;
        }
        if (slot == FR_SOCKET_LIMIT && free_slot < FR_SOCKET_LIMIT) {
            slot = free_slot;
            fr_bound_sockets[slot].socket = socket;
            fr_bound_sockets[slot].pending = FR_PENDING_NONE;
            fresh = 1;
        }
        ReleaseSRWLockExclusive(&fr_socket_lock);
        if (slot == FR_SOCKET_LIMIT) {
            fr_set_error(10055); /* WSAENOBUFS: never leave a bound socket outside quarantine */
            return -1;
        }
    }
    if (family == FR_AF_INET6) {
        DWORD off = 0;
        fr_real_setsockopt(socket, FR_IPPROTO_IPV6, FR_IPV6_V6ONLY, (const char *)&off, sizeof(off));
    }
    int result = fr_real_bind(socket, address, length);
    if (slot < FR_SOCKET_LIMIT) {
        AcquireSRWLockExclusive(&fr_socket_lock);
        FrSocketSlot *entry = &fr_bound_sockets[slot];
        if (result != 0 && fresh && entry->socket == socket) {
            /* the quarantine forgets it when done; a close the game already asked for still runs */
            if (entry->busy) { if (!entry->pending) entry->pending = FR_PENDING_DROP; }
            else entry->socket = 0;
        }
        /* the game's socket is the one on its own port (FH3 binds 5001 and 5000); any IPv6 bind until one is */
        if (result == 0 && family == FR_AF_INET6 && fi_game_socket_takes(on_port, fr_game_socket && fr_game_socket_on_port)) {
            fr_game_socket = socket;
            fr_game_socket_on_port = on_port;
        }
        ReleaseSRWLockExclusive(&fr_socket_lock);
        if (result == 0 && fr_quarantined) {
            /* the quarantine came during the bind: this socket is shut as the others were */
            fr_real_shutdown(socket, 2 /* SD_BOTH */);
            fr_cancel_io((HANDLE)socket, NULL);
            fr_set_error(10050);
            result = -1;
        }
    }
    FR_LINE(line);
    fr_text(&line, "FREEROAM: game socket bound, family ");
    fr_number(&line, family);
    fr_text(&line, ", port ");
    fr_number(&line, port);
    if (on_port) fr_text(&line, " (the game's own)");
    fr_text(&line, result == 0 ? " (dual-stack)." : " FAILED.");
    fr_end(&line);
    return result;
}

static int fr_is_cut(UINT_PTR socket) {
    return fr_cut && socket == fr_game_socket;
}

static int fr_is_suspended(void) {
    /* All game import traffic is denied, including an unbound send or a late new socket. */
    if (!fi_launch_network_allowed()) {
        fr_set_error(10050); /* WSAENETDOWN */
        return 1;
    }
    return 0;
}

/* The table forgets the socket first, then the real close runs without the lock: a receive blocked
   on it ends with Winsock's own error, as without the hook. A slot the quarantine is shutting
   down is closed by the quarantine right after (a handle is never shut down once reused). */
static int WINAPI fr_close(UINT_PTR socket) {
    int deferred = 0;
    AcquireSRWLockExclusive(&fr_socket_lock);
    if (fr_game_socket == socket) fr_game_socket = 0;
    for (unsigned i = 0; i < FR_SOCKET_LIMIT; ++i) {
        FrSocketSlot *entry = &fr_bound_sockets[i];
        if (!socket || entry->socket != socket) continue;
        if (entry->busy) {
            entry->pending = FR_PENDING_CLOSE;
            deferred = 1;
        } else {
            entry->socket = 0;
        }
    }
    ReleaseSRWLockExclusive(&fr_socket_lock);
    return deferred ? 0 : fr_real_close(socket);
}

static int WINAPI fr_sendto(UINT_PTR socket, const char *data, int size, int flags, const void *to, int to_size) {
    if (fr_is_suspended()) return -1;
    if (fr_is_cut(socket)) {
        return fr_real_sendto(socket, data, size, flags, &fr_nowhere, sizeof(fr_nowhere));
    }
    return fr_real_sendto(socket, data, size, flags, to, to_size);
}

static int WINAPI fr_wsa_sendto(UINT_PTR socket, void *buffers, DWORD count, DWORD *sent, DWORD flags,
                                const void *to, int to_size, void *overlapped, void *completion) {
    if (fr_is_suspended()) return -1;
    if (fr_is_cut(socket)) {
        return fr_real_wsa_sendto(socket, buffers, count, sent, flags, &fr_nowhere, sizeof(fr_nowhere), overlapped,
                                  completion);
    }
    return fr_real_wsa_sendto(socket, buffers, count, sent, flags, to, to_size, overlapped, completion);
}

static int WINAPI fr_recvfrom(UINT_PTR socket, char *data, int size, int flags, void *from, int *from_size) {
    if (fr_is_suspended()) return -1;
    int result = fr_real_recvfrom(socket, data, size, flags, from, from_size);
    return fr_is_suspended() ? -1 : result;
}

static int WINAPI fr_wsa_recvfrom(UINT_PTR socket, void *buffers, DWORD count, DWORD *received, DWORD *flags,
                                 void *from, int *from_size, void *overlapped, void *completion) {
    /* No lock (T32): the quarantine shuts a socket before it cancels its I/O, so a receive
       registered before the shutdown is cancelled and one after it fails. Never replace
       WSA_IO_PENDING with an immediate failure: its caller must retain buffers until the
       cancellation completes. */
    if (fr_is_suspended()) return -1;
    int result = fr_real_wsa_recvfrom(socket, buffers, count, received, flags, from, from_size, overlapped, completion);
    if (overlapped) return result;
    return fr_is_suspended() ? -1 : result;
}

static int WINAPI fr_send(UINT_PTR socket, const char *data, int size, int flags) {
    return fr_is_suspended() ? -1 : fr_real_send(socket, data, size, flags);
}

static int WINAPI fr_wsa_send(UINT_PTR socket, void *buffers, DWORD count, DWORD *sent, DWORD flags,
                             void *overlapped, void *completion) {
    return fr_is_suspended() ? -1 : fr_real_wsa_send(socket, buffers, count, sent, flags, overlapped, completion);
}

static int WINAPI fr_recv(UINT_PTR socket, char *data, int size, int flags) {
    if (fr_is_suspended()) return -1;
    int result = fr_real_recv(socket, data, size, flags);
    return fr_is_suspended() ? -1 : result;
}

static int WINAPI fr_wsa_recv(UINT_PTR socket, void *buffers, DWORD count, DWORD *received, DWORD *flags,
                             void *overlapped, void *completion) {
    if (fr_is_suspended()) return -1; /* no lock, as fr_wsa_recvfrom */
    int result = fr_real_wsa_recv(socket, buffers, count, received, flags, overlapped, completion);
    if (overlapped) return result;
    return fr_is_suspended() ? -1 : result;
}

/* Shutdown retains game ownership of its handle (no descriptor reuse/double close). Existing
   receives are released by Winsock; all subsequent sends/receives and binds fail closed.
   T32: the table is copied under the lock (each slot marked busy), the shutdowns and cancels run
   without it (shutdown first, so a receive registered between the two still fails), and a close
   or failed bind that came meanwhile is carried out after. */
void azimuth_freeroam_suspend(void) {
    InterlockedExchange(&fr_quarantined, 1);
    if (!fr_real_shutdown || !fr_cancel_io || !fr_real_close) return;
    unsigned slots[FR_SOCKET_LIMIT], count = 0;
    UINT_PTR sockets[FR_SOCKET_LIMIT], closing[FR_SOCKET_LIMIT];
    unsigned closes = 0;
    AcquireSRWLockExclusive(&fr_socket_lock);
    for (unsigned i = 0; i < FR_SOCKET_LIMIT; ++i) {
        if (!fr_bound_sockets[i].socket || fr_bound_sockets[i].pending) continue;
        ++fr_bound_sockets[i].busy;
        slots[count] = i;
        sockets[count++] = fr_bound_sockets[i].socket;
    }
    ReleaseSRWLockExclusive(&fr_socket_lock);
    for (unsigned k = 0; k < count; ++k) {
        fr_real_shutdown(sockets[k], 2 /* SD_BOTH */);
        fr_cancel_io((HANDLE)sockets[k], NULL);
    }
    AcquireSRWLockExclusive(&fr_socket_lock);
    for (unsigned k = 0; k < count; ++k) {
        FrSocketSlot *entry = &fr_bound_sockets[slots[k]];
        if (--entry->busy || !entry->pending) continue;
        if (entry->pending == FR_PENDING_CLOSE) closing[closes++] = entry->socket;
        entry->socket = 0;
        entry->pending = FR_PENDING_NONE;
    }
    ReleaseSRWLockExclusive(&fr_socket_lock);
    for (unsigned k = 0; k < closes; ++k) fr_real_close(closing[k]);
}

/* Cuts this game off the world it is in (see fr_cut). */
void azimuth_freeroam_cut(void) {
    if (!InterlockedExchange(&fr_cut, 1)) {
        fr_log("the game's world traffic is cut (the car database changed).");
    }
}

/* Points every ws2_32 import of the game at Windows' ws2_32 (bind at fr_bind, sendto and
   WSASendTo through fr_sendto / fr_wsa_sendto). Returns 1 when
   done, 0 while Azimuth has not bound the imports yet, -1 when it cannot be done. */
static int fr_install_sockets(void) {
    if (!fr_load_ws2()) {
        return -1;
    }
    IMAGE_DOS_HEADER dos;
    IMAGE_NT_HEADERS64 nt;
    if (!memory_read(fr_game, &dos, sizeof(dos)) || !memory_read(fr_game + dos.e_lfanew, &nt, sizeof(nt))) {
        return -1;
    }
    IMAGE_DATA_DIRECTORY directory = nt.OptionalHeader.DataDirectory[IMAGE_DIRECTORY_ENTRY_IMPORT];
    if (!directory.VirtualAddress) {
        return -1;
    }
    unsigned patched = 0, from_azimuth = 0;
    unsigned char *azimuth = (unsigned char *)GetModuleHandleW(NULL);
    for (IMAGE_IMPORT_DESCRIPTOR *d = (IMAGE_IMPORT_DESCRIPTOR *)(fr_game + directory.VirtualAddress);
         d->Name; ++d) {
        if (!text_equal_ignore_case((const char *)(fr_game + d->Name), "ws2_32.dll")) {
            continue;
        }
        ULONGLONG *names = (ULONGLONG *)(fr_game + (d->OriginalFirstThunk ? d->OriginalFirstThunk : d->FirstThunk));
        void **table = (void **)(fr_game + d->FirstThunk);
        for (unsigned k = 0; names[k]; ++k) {
            int by_ordinal = IMAGE_SNAP_BY_ORDINAL64(names[k]) != 0;
            if ((ULONGLONG)(uintptr_t)table[k] == names[k] || !table[k]) {
                return 0; /* not bound yet */
            }
            const char *name = by_ordinal ? 0 : (const char *)((IMAGE_IMPORT_BY_NAME *)(fr_game + names[k]))->Name;
            void *real = by_ordinal
                             ? (void *)(uintptr_t)GetProcAddress(fr_ws2, (LPCSTR)(uintptr_t)IMAGE_ORDINAL64(names[k]))
                             : (void *)(uintptr_t)GetProcAddress(fr_ws2, name);
            if (!real) {
                continue;
            }
            if (real == (void *)(uintptr_t)fr_real_bind) {
                real = (void *)(uintptr_t)fr_bind;
            } else if (real == (void *)(uintptr_t)fr_real_sendto) {
                real = (void *)(uintptr_t)fr_sendto;
            } else if (real == (void *)(uintptr_t)fr_real_wsa_sendto) {
                real = (void *)(uintptr_t)fr_wsa_sendto;
            } else if (real == (void *)(uintptr_t)fr_real_recvfrom) {
                real = (void *)(uintptr_t)fr_recvfrom;
            } else if (real == (void *)(uintptr_t)fr_real_wsa_recvfrom) {
                real = (void *)(uintptr_t)fr_wsa_recvfrom;
            } else if (real == (void *)(uintptr_t)fr_real_send) {
                real = (void *)(uintptr_t)fr_send;
            } else if (real == (void *)(uintptr_t)fr_real_wsa_send) {
                real = (void *)(uintptr_t)fr_wsa_send;
            } else if (real == (void *)(uintptr_t)fr_real_recv) {
                real = (void *)(uintptr_t)fr_recv;
            } else if (real == (void *)(uintptr_t)fr_real_wsa_recv) {
                real = (void *)(uintptr_t)fr_wsa_recv;
            } else if (real == (void *)(uintptr_t)fr_real_close) {
                real = (void *)(uintptr_t)fr_close;
            }
            if (table[k] == real) {
                continue;
            }
            MEMORY_BASIC_INFORMATION info;
            if (VirtualQuery(table[k], &info, sizeof(info)) && info.AllocationBase == azimuth) {
                ++from_azimuth;
            }
            DWORD old_protection, ignored;
            if (VirtualProtect(&table[k], sizeof(void *), PAGE_READWRITE, &old_protection)) {
                table[k] = real;
                VirtualProtect(&table[k], sizeof(void *), old_protection, &ignored);
                ++patched;
            }
        }
    }
    FR_LINE(line);
    fr_text(&line, "FREEROAM: ");
    fr_number(&line, patched);
    fr_text(&line, " ws2_32 imports of the game go to Windows' ws2_32 (");
    fr_number(&line, from_azimuth);
    fr_text(&line, " were Azimuth's).");
    fr_end(&line);
    return 1;
}

void fr_sockets(void) {
    if (fr_sockets_state) {
        return;
    }
    int result = fr_install_sockets();
    if (result) {
        if (!InterlockedExchange(&fr_sockets_state, result > 0 ? 1 : 2) && result < 0) {
            fr_log("the game's Winsock imports could not be redirected.");
        }
    }
}

/* azimuth_apply_freeroam: the game image whose imports fr_install_sockets redirects. */
void fr_sockets_set_game(unsigned char *game_image) {
    fr_game = game_image;
}

/* Windows' InetPtonW (once fr_load_ws2 answered 1), for the world's address. */
int fr_pton(int family, const wchar_t *host, void *address) {
    return fr_real_pton(family, host, address);
}
