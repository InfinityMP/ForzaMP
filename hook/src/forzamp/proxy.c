/* ForzaMP hook, GPL-3.0-or-later (see LICENSE). */
/* FH2Online free roam over the Internet: the joining player's side, in a launcher session only
   (OD-208: the launcher is the only way online; there is no Beta punch exchange any more).

   The game talks NerdCore from its socket ([::]:5100) to the address the association gives it.
   For a world on another PC that address becomes this proxy's, [::1]:<port>, and the proxy's own
   dual-stack socket reaches the world (an official world, or another player's lobby, OD-253 CR-L54):
   1. STUN (RFC 5389) to two public servers: this socket's public addresses, for the seat's network
      hint (the launcher's SeatNetworkRequest; the world agent or the host's Lobby Engine punches
      towards them).
   2. The grant's FIUP socket proof (UDP_SOCKET_PROOF.md) picks the world among its candidates
      (the host's endpoint and the RelayCandidates the launcher passes on).
   3. A player host's grant that names a relay also gets a RelayLeg: when the direct path does not
      prove within 3 s (or at once for a relay-born seat) the world is reached through that relay
      as FIR1 data (below, CR-S57). An official world never has one.
   4. Packets from any other address never reach the game (the source filter), and only the
      game's packets (from loopback) go to the world.
   Nothing proved within 30 s (and no relay leg still trying) ends the attempt with the "direct
   connection" notice. Outside the seat route (below), a world on this PC (loopback: this PC hosts
   an OD-253 Lobby Engine that admits loopback as the host) needs no proxy.

   4.0 (FI_V4, the ForzaMP launcher's docs/HOOK.md 3.1, H2): 1 and 3 are not built, nor the candidate spray, the
   punching probes and keep-alives, the network hint (0x17) or RelayCandidates (0x18). The world is the one udpEndpoint
   of the launcher's lobby seat (the M1 DEV path), proved with FIUP (2) and kept by its re-proofs; 4 stays.
   A seat's udpEndpoint on loopback (PLAYER_HOSTED.md 1.3: the host plays on its own forzamp-server, or the link
   serves a friend's server as 127.0.0.1:<port>) is proxied and proven like any other: the engine admits no
   unproven loopback peer. The world's own replies then come from loopback too, so a loopback sender is the game
   only when it is not one of the world's candidates, and the proxy never names its own socket as the world. */
#include "forzamp.h"
#include "../core/logging.h"
#include "../core/support.h"

#define PX_AF_INET 2
#define PX_AF_INET6 23
#define PX_SOCK_DGRAM 2
#define PX_IPPROTO_UDP 17
#define PX_IPPROTO_IPV6 41
#define PX_IPV6_V6ONLY 27
#define PX_SOL_SOCKET 0xffff
#define PX_SO_RCVTIMEO 0x1006
#define PX_INVALID ((UINT_PTR)~(UINT_PTR)0)
#define PX_MAGIC 0x2112A442u
#define PX_CANDIDATES 8
#define PX_STUN_SERVERS 4
#define PX_PACKET 2048
#define PX_PROBE_MS 250u
#define PX_GIVE_UP_MS 15000u
/* Before a world answers, the game's packets go to every candidate for this long at most, then
   only to the session's address (a host naming someone else's address cannot aim the players'
   traffic at it for longer). */
#define PX_SPRAY_MS 30000u
/* a world that has not answered a proof for this long is lost: every address of the seat is tried again */
#ifndef PX_SILENT_MS
#define PX_SILENT_MS 45000u
#endif
#define PX_STUN_WAIT_MS 1500u
#define PX_KEEPALIVE_MS 15000u

typedef struct {
    unsigned short family, port; /* port in network order */
    unsigned flow;
    unsigned char address[16];
    unsigned scope;
} PxAddr;

typedef struct {
    int flags, family, socktype, protocol;
    size_t addrlen;
    wchar_t *canonname;
    void *addr;
    void *next;
} PxAddrInfo;

typedef UINT_PTR(WINAPI *PxSocketFn)(int, int, int);
typedef int(WINAPI *PxBindFn)(UINT_PTR, const void *, int);
typedef int(WINAPI *PxSetOptionFn)(UINT_PTR, int, int, const char *, int);
typedef int(WINAPI *PxRecvFromFn)(UINT_PTR, char *, int, int, void *, int *);
typedef int(WINAPI *PxSendToFn)(UINT_PTR, const char *, int, int, const void *, int);
typedef int(WINAPI *PxCloseFn)(UINT_PTR);
typedef int(WINAPI *PxNameFn)(UINT_PTR, void *, int *);
typedef int(WINAPI *PxStartupFn)(WORD, void *);
typedef int(WINAPI *PxGetAddrInfoFn)(const wchar_t *, const wchar_t *, const void *, PxAddrInfo **);
typedef void(WINAPI *PxFreeAddrInfoFn)(PxAddrInfo *);
typedef int(WINAPI *PxPtonFn)(int, const wchar_t *, void *);
typedef const wchar_t *(WINAPI *PxNtopFn)(int, const void *, wchar_t *, size_t);

static struct {
    PxSocketFn socket;
    PxBindFn bind;
    PxSetOptionFn setsockopt;
    PxRecvFromFn recvfrom;
    PxSendToFn sendto;
    PxCloseFn closesocket;
    PxNameFn getsockname;
    PxStartupFn startup;
    PxGetAddrInfoFn getaddrinfo;
    PxFreeAddrInfoFn freeaddrinfo;
    PxPtonFn pton;
    PxNtopFn ntop;
} px;

static SRWLOCK px_lock = SRWLOCK_INIT;
/* px_generation: each proxy thread stops once it changes. */
static volatile LONG px_generation, px_loaded;
static UINT_PTR px_socket = PX_INVALID;
static PxAddr px_candidates[PX_CANDIDATES];
static volatile LONG px_candidate_count;
static PxAddr px_world;
static volatile LONG px_have_world;
static unsigned short px_local_port;
typedef struct { unsigned char hello[104], response[147]; unsigned phase;
    unsigned long long started,next_send,proved; } PxProof;
static PxProof px_proofs[2][PX_CANDIDATES];
static volatile LONG px_game_proved,px_hook_proved;
static unsigned long px_proof_serial;
static unsigned long long px_game_at,px_hook_at;
static int px_proof_required(void) { return fi_launch_protocol(); }
/* Actor-owned, fixed-enum diagnostics. Never queue packet text or credential-derived ids. */
static unsigned char px_diag_attempt[16],px_diag_queue[64][3];
static unsigned px_diag_head,px_diag_size,px_diag_dropped;
static unsigned long px_diag_seen[3],px_diag_tx,px_diag_rx;
static unsigned long long px_diag_started,px_diag_last;
static int px_diag_enabled,px_diag_final;
static void px_diag(unsigned phase,unsigned kind,unsigned candidate) {
    if(!px_diag_enabled || phase<1 || phase>28 || kind>2 || candidate>4 || (px_diag_seen[kind]&(1UL<<phase)))return;
    px_diag_seen[kind]|=1UL<<phase;
    if(px_diag_size==64) {if(px_diag_dropped!=0xffffffffu)px_diag_dropped++;return;}
    unsigned at=(px_diag_head+px_diag_size++)%64;
    px_diag_queue[at][0]=(unsigned char)phase;px_diag_queue[at][1]=(unsigned char)kind;px_diag_queue[at][2]=(unsigned char)candidate;
}
static void px_diag_tick(int final) {
    unsigned long long now=GetTickCount64();
    if(!px_diag_enabled || (final ? px_diag_final : !px_diag_size || (px_diag_last && now-px_diag_last<1000)))return;
    unsigned char p[32]={1,23,2,0};memory_copy(p+4,px_diag_attempt,16);
    if(final)px_diag_final=1;
    else {memory_copy(p+1,px_diag_queue[px_diag_head],3);px_diag_head=(px_diag_head+1)%64;px_diag_size--;}
    unsigned long long elapsed=now-px_diag_started;
    unsigned long values[3]={elapsed>0xffffffffULL?0xffffffffUL:(unsigned long)elapsed,px_diag_tx,px_diag_rx};
    for(unsigned k=0;k<3;++k)for(unsigned b=0;b<4;++b)p[20+k*4+b]=(unsigned char)(values[k]>>(24-b*8));
    if(!fi_launch_udp_diagnostic(p,sizeof(p)) && px_diag_dropped!=0xffffffffu)px_diag_dropped++;
    px_diag_last=now;
}
static PxAddr px_initial;

/* ------------------------------------------------------------------ helpers */

typedef struct {
    char text[256];
    size_t size;
} PxLine;

static void px_text(PxLine *l, const char *t) {
    while (t && *t && l->size + 1 < sizeof(l->text)) {
        l->text[l->size++] = *t++;
    }
    l->text[l->size] = 0;
}

static void px_number(PxLine *l, unsigned long long v) {
    char d[24];
    unsigned n = 0;
    do {
        d[n++] = (char)('0' + v % 10);
        v /= 10;
    } while (v && n < sizeof(d));
    char t[24];
    for (unsigned i = 0; i < n; ++i) {
        t[i] = d[n - 1 - i];
    }
    t[n] = 0;
    px_text(l, t);
}

/* "a.b.c.d:port" or "[v6]:port" (n characters) -> `out` (IPv4 as ::ffff:a.b.c.d). */
static int px_parse(const char *text, size_t n, PxAddr *out) {
    wchar_t host[64];
    size_t start = 0, end = 0, colon = 0;
    if (n < 4 || n >= ARRAY_COUNT(host)) {
        return 0;
    }
    if (text[0] == '[') {
        start = 1;
        for (end = 1; end < n && text[end] != ']'; ++end) {
        }
        colon = end + 1;
    } else {
        for (end = 0; end < n && text[end] != ':'; ++end) {
        }
        colon = end;
    }
    if (colon >= n || text[colon] != ':') {
        return 0;
    }
    unsigned port = 0;
    for (size_t i = colon + 1; i < n; ++i) {
        if (text[i] < '0' || text[i] > '9' || port > 65535) {
            return 0;
        }
        port = port * 10 + (unsigned)(text[i] - '0');
    }
    if (!port || port > 65535) {
        return 0;
    }
    for (size_t i = start; i < end; ++i) {
        host[i - start] = (wchar_t)(unsigned char)text[i];
    }
    host[end - start] = 0;
    PxAddr a;
    a.family = PX_AF_INET6;
    a.port = (unsigned short)(((port & 0xff) << 8) | (port >> 8));
    a.flow = 0;
    a.scope = 0;
    for (int i = 0; i < 16; ++i) {
        ((volatile unsigned char *)a.address)[i] = 0;
    }
    unsigned char v4[4];
    if (text[0] != '[' && px.pton(PX_AF_INET, host, v4) == 1) {
        a.address[10] = a.address[11] = 0xff;
        memory_copy(a.address + 12, v4, 4);
    } else if (text[0] != '[' || px.pton(PX_AF_INET6, host, a.address) != 1) {
        return 0;
    }
    *out = a;
    return 1;
}

/* A sockaddr from recvfrom (IPv6, or IPv4 on a dual-stack socket's IPv4 path) as PxAddr. */
static void px_from(const unsigned char *raw, PxAddr *out) {
    memory_copy(out, raw, sizeof(*out));
    if (out->family == PX_AF_INET) {
        unsigned char v4[4];
        memory_copy(v4, raw + 4, 4);
        out->family = PX_AF_INET6;
        out->flow = 0;
        out->scope = 0;
        for (int i = 0; i < 16; ++i) {
            ((volatile unsigned char *)out->address)[i] = 0;
        }
        out->address[10] = out->address[11] = 0xff;
        memory_copy(out->address + 12, v4, 4);
    }
    out->flow = 0;
    out->scope = 0;
}

static int px_same(const PxAddr *a, const PxAddr *b) {
    return a->port == b->port && memory_equal(a->address, b->address, 16);
}

static int px_loopback(const PxAddr *a) {
    static const unsigned char v6[16] = {0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1};
    return memory_equal(a->address, v6, 16) ||
           (a->address[10] == 0xff && a->address[11] == 0xff && a->address[12] == 127);
}

/* One of the world's candidates (a world on loopback sends from loopback, as the game does). */
static int px_is_candidate(const PxAddr *a) {
    int known = 0;
    AcquireSRWLockShared(&px_lock);
    for (LONG i = 0; i < px_candidate_count && i < PX_CANDIDATES && !known; ++i) known = px_same(&px_candidates[i], a);
    ReleaseSRWLockShared(&px_lock);
    return known;
}

/* 4.0: every datagram for the world goes to it as it is (no relay mode). */
static int px_send_on(UINT_PTR s,const void *data,int size,const PxAddr *to) {
    if(!fi_launch_network_allowed())return 0;
    return px.sendto(s,(const char *)data,size,0,to,(int)sizeof(*to))==size;
}
static void px_send(const void *data, int size, const PxAddr *to) {
    px_send_on(px_socket,data,size,to);
}

/* A STUN message (RFC 5389): kind, txid and its (XOR-)MAPPED-ADDRESS. 0: not STUN. */
static int px_stun_parse(const unsigned char *d, int n, unsigned *kind, const unsigned char **txid, PxAddr *mapped,
                         int *has_mapped) {
    if (n < 20 || (d[0] & 0xc0) || d[4] != 0x21 || d[5] != 0x12 || d[6] != 0xa4 || d[7] != 0x42 ||
        ((d[2] << 8) | d[3]) + 20 != n || (n & 3)) {
        return 0;
    }
    *kind = (unsigned)((d[0] << 8) | d[1]);
    *txid = d + 8;
    *has_mapped = 0;
    for (int at = 20; at + 4 <= n;) {
        unsigned type = (unsigned)((d[at] << 8) | d[at + 1]);
        int len = (d[at + 2] << 8) | d[at + 3];
        if (at + 4 + len > n) {
            break;
        }
        const unsigned char *v = d + at + 4;
        int x = type == 0x0020 || type == 0x8020;
        if ((x || (type == 0x0001 && !*has_mapped)) && len >= 8) {
            PxAddr a;
            a.family = PX_AF_INET6;
            a.flow = 0;
            a.scope = 0;
            for (int i = 0; i < 16; ++i) ((volatile unsigned char *)a.address)[i] = 0;
            unsigned char p0 = v[2], p1 = v[3];
            if (x) p0 ^= 0x21, p1 ^= 0x12;
            ((unsigned char *)&a.port)[0] = p0;
            ((unsigned char *)&a.port)[1] = p1;
            if (v[1] == 1) {
                a.address[10] = a.address[11] = 0xff;
                for (int i = 0; i < 4; ++i) a.address[12 + i] = (unsigned char)(v[4 + i] ^ (x ? d[4 + i] : 0));
                *mapped = a, *has_mapped = 1;
            } else if (v[1] == 2 && len >= 20) {
                for (int i = 0; i < 16; ++i) a.address[i] = (unsigned char)(v[4 + i] ^ (x ? d[4 + i] : 0));
                *mapped = a, *has_mapped = 1;
            }
        }
        at += 4 + ((len + 3) & ~3);
    }
    return 1;
}

/* --------------------------------------------------------------- candidates */

static void px_add_candidate(const PxAddr *a) {
    AcquireSRWLockExclusive(&px_lock);
    int known = 0;
    for (LONG i = 0; i < px_candidate_count; ++i) {
        known |= px_same(&px_candidates[i], a);
    }
    if (!known && px_candidate_count < PX_CANDIDATES) {
        px_candidates[px_candidate_count] = *a;
        InterlockedIncrement(&px_candidate_count);
    }
    ReleaseSRWLockExclusive(&px_lock);
}


/* ----------------------------------------------------------------- the loop */

static void px_pick(const PxAddr *a, const char *how, DWORD started) {
    if (!px_have_world) {
        px_world = *a;
        InterlockedExchange(&px_have_world,1);
        (void)how;(void)started;
        log_append("PROXY: authenticated UDP route selected.\r\n");
    }
}

static void px_proof_reset(void) {
    fi_udp_zero(px_proofs,sizeof(px_proofs));
    InterlockedExchange(&px_game_proved,0);InterlockedExchange(&px_hook_proved,0);px_game_at=px_hook_at=0;
}
/* The seat's addresses: its udpEndpoint first, then every udpCandidates entry (a lobby on a player's PC answers at
   the PC's own addresses too; the first to prove itself is the world). */
static void px_seat_candidates(void) {
    if(fi_launch_dev()) {
        char text[512];PxAddr at;size_t n=fi_launch_dev_endpoint(text,80);
        if(n && px_parse(text,n,&at))px_initial=at;
        px_add_candidate(&px_initial);
        n=fi_launch_dev_candidates(text,sizeof(text));
        for(size_t from=0;from<n;) {
            size_t end=from;while(end<n && text[end]!=',')++end;
            if(px_parse(text+from,end-from,&at))px_add_candidate(&at);
            from=end+1;
        }
    } else px_add_candidate(&px_initial);
}
/* The relay's question to a new address: 38 bytes a player sends back as they are, so that nobody can aim a lobby's
   traffic at an address that did not ask for it. Only to where this seat's lobby may be. */
static int px_echo(const unsigned char *packet,int n,const PxAddr *from) {
    if(n!=38 || !memory_equal(packet,"FLNK\x01\x07",6) || !px_is_candidate(from))return 0;
    px_send(packet,n,from);return 1;
}
/* 4.0: a new seat's context starts the proof again, towards its own addresses only. */
static int px_proof_context(unsigned char *context) {
    unsigned long serial=0;if(!fi_udp_context_get(context,&serial))return 0;
    if(serial!=px_proof_serial) {
        px_proof_reset();px_have_world=0;px_proof_serial=serial;
        px_candidate_count=0;px_seat_candidates();
    }return 1;
}
/* recvfrom blocks: a pipe revocation may replace the context while it sleeps. */
static int px_proof_current(void) {
    unsigned char context[89]; unsigned long serial=0;
    int ready=fi_udp_context_get(context,&serial);fi_udp_zero(context,sizeof(context));
    if(!ready || serial!=px_proof_serial) {px_proof_reset();px_have_world=0;return 0;}
    unsigned long long now=GetTickCount64();
    if(now-px_game_at>=45000)InterlockedExchange(&px_game_proved,0);
    if(now-px_hook_at>=45000)InterlockedExchange(&px_hook_proved,0);
    return 1;
}
static void px_proof_tick(const unsigned char *context) {
    unsigned long long now=GetTickCount64();
    if(px_game_proved && now-px_game_at>=45000)InterlockedExchange(&px_game_proved,0);
    if(px_hook_proved && now-px_hook_at>=45000)InterlockedExchange(&px_hook_proved,0);
    for(LONG i=0;i<px_candidate_count && i<PX_CANDIDATES;++i) {
        if(px_have_world && !px_same(&px_candidates[i],&px_world))continue;
        for(unsigned kind=0;kind<2;++kind) {
            PxProof *proof=&px_proofs[kind][i];
            if(proof->phase==3 && now-proof->proved<15000)continue;
            if(!proof->phase || proof->phase==3 || now-proof->started>=5000) {
                fi_udp_zero(proof->hello,sizeof(proof->hello));memory_copy(proof->hello,"FIUP",4);
                proof->hello[4]=1;proof->hello[5]=1;proof->hello[6]=(unsigned char)kind;memory_copy(proof->hello+8,context+1,48);
                if(!fi_udp_random(proof->hello+56,16))continue;
                fi_udp_sign(proof->hello,104,context+57);proof->phase=1;proof->started=now;proof->next_send=0;
            }
            if(now<proof->next_send)continue;
            proof->next_send=now+500;px_send(proof->phase==2 ? proof->response : proof->hello,proof->phase==2 ? 147 : 104,&px_candidates[i]);
            if(px_diag_tx!=0xffffffffUL)px_diag_tx++;px_diag(proof->phase==2?17:15,kind,i==0?3:0);
        }
    }
}
static int px_proof_received(const unsigned char *packet,int n,const PxAddr *from,const unsigned char *context,DWORD started) {
    if(n<4 || !memory_equal(packet,"FIUP",4))return 0;
    if(n!=147 || (packet[5]!=2 && packet[5]!=4) || !fi_udp_verify(packet,(size_t)n,context+57)
        || !memory_equal(packet+8,context+1,48) || fi_udp_u64(packet+107)>fi_udp_u64(context+49)
        || fi_udp_u64(packet+107)<=fi_launch_server_unix()) {px_diag(19,2,0);return 1;}
    LONG candidate=-1;
    for(LONG i=0;i<px_candidate_count && i<PX_CANDIDATES;++i)if(px_same(from,&px_candidates[i])) {candidate=i;break;}
    if(candidate<0 || (px_have_world && !px_same(from,&px_world)))return 1;
    PxProof *proof=&px_proofs[packet[6]][candidate];unsigned long long now=GetTickCount64();
    if((proof->phase!=1 && proof->phase!=2) || now-proof->started>=5000 || !memory_equal(packet+56,proof->hello+56,16))return 1;
    if(packet[5]==2) {
        px_diag(16,packet[6],candidate==0?3:0);
        if(proof->phase==2 && !memory_equal(packet+6,proof->response+6,109))return 1;
        memory_copy(proof->response,packet,147);proof->response[5]=3;fi_udp_sign(proof->response,147,context+57);
        proof->phase=2;proof->next_send=now+500;px_send(proof->response,147,from);
        if(px_diag_tx!=0xffffffffUL)px_diag_tx++;px_diag(17,packet[6],candidate==0?3:0);return 1;
    }
    if(proof->phase!=2 || !memory_equal(packet+6,proof->response+6,109))return 1;
    proof->phase=3;proof->proved=now;
    px_diag(18,packet[6],candidate==0?3:0);
    if(packet[6]==0) {
        px_game_at=now;InterlockedExchange(&px_game_proved,1);px_pick(from,"authenticated UDP",started);px_diag(21,0,candidate==0?3:0);
        PxProof *hook=&px_proofs[1][candidate];
        if(hook->proved && now-hook->proved<45000) {px_hook_at=hook->proved;InterlockedExchange(&px_hook_proved,1);}
        else {px_hook_at=0;InterlockedExchange(&px_hook_proved,0);}
    } else if(px_have_world && px_same(from,&px_world)) { px_hook_at=now;InterlockedExchange(&px_hook_proved,1); }return 1;
}

/* ------------------------------------------------- relay leg (proxy thread only) */

static DWORD WINAPI px_thread(void *argument) {
    LONG generation = (LONG)(intptr_t)argument;
    /* this thread's own socket: a restart (azimuth_proxy_stop, then a new one) may set
       px_socket to the next one before this thread is done, and closing that one too would
       close it twice (on Wine a socket's number can be a file of the game's by then) */
    UINT_PTR own = px_socket;
    static unsigned char packet[PX_PACKET], from_raw[64];
    PxAddr game, from;
    memory_copy(&game, &px_candidates[0], sizeof(game));
    int have_game = 0;
    DWORD started = (DWORD)GetTickCount64();
    px_diag_enabled=px_proof_required() && fi_udp_random(px_diag_attempt,16);px_diag_started=GetTickCount64();
    px_diag_last=0;px_diag_head=px_diag_size=px_diag_dropped=0;px_diag_tx=px_diag_rx=0;px_diag_final=0;
    for(unsigned i=0;i<3;++i)px_diag_seen[i]=0;
    px_diag(5,2,0);px_diag(fi_launch_server_unix()?3:4,2,0);
    while (px_generation == generation && fi_launch_network_allowed()) {
        DWORD now = (DWORD)GetTickCount64();
        px_diag_tick(0);
        if(px_proof_required() && !px_have_world && now-started>=30000) {
            log_append("PROXY: direct connection could not be established within 30 seconds.\r\n");
            fi_launch_event(6,"2|connection.direct_failed");break;
        }
        unsigned char proof_context[89];
        if(px_proof_required()) {
            /* e.g. the PC that runs the lobby has another address now: the relay knows it, the old path is dead */
            if(px_have_world && px_game_at && GetTickCount64()-px_game_at>=PX_SILENT_MS)px_proof_serial=0;
            unsigned long seat=px_proof_serial;
            int seated=px_proof_context(proof_context);
            if(seat!=px_proof_serial)started=now; /* another seat: its own 30 seconds */
            if(!seated) {px_diag(2,2,0);fi_udp_zero(proof_context,89);px_proof_reset();break;}
            px_diag(1,2,0);
            px_proof_tick(proof_context); /* the FIUP hello and its re-proofs keep the path; no probes or keep-alives */
        }
        int from_size = (int)sizeof(from_raw);
        int n = px.recvfrom(own, (char *)packet, sizeof(packet), 0, from_raw, &from_size);
        if (px_generation != generation || !fi_launch_network_allowed()) {fi_udp_zero(proof_context,89);break;}
        if(px_proof_required() && !px_proof_current()) {fi_udp_zero(proof_context,89);continue;}
        if (n <= 0) {
            fi_udp_zero(proof_context,89);
            continue;
        }
        px_from(from_raw, &from);
        if(px_diag_rx!=0xffffffffUL)px_diag_rx++;
        if(px_echo(packet,n,&from)) {fi_udp_zero(proof_context,89);continue;}
        if(px_proof_required() && px_proof_received(packet,n,&from,proof_context,started)) {fi_udp_zero(proof_context,89);continue;}
        fi_udp_zero(proof_context,89);
        unsigned kind = 0;
        const unsigned char *txid = 0;
        PxAddr mapped;
        int has_mapped = 0;
        if (px_stun_parse(packet, n, &kind, &txid, &mapped, &has_mapped)) {
            if (kind == 0x3E91) {
                /* the relay passing another player's headlights and roof (azimuth_carstate.c) */
                if (px_have_world && px_hook_proved && px_same(&from, &px_world) && fi_game_ops()->relay_carstate) {
                    fi_game_ops()->relay_carstate(packet, n);
                }
            } else if (kind == 0x3E95) {
                /* the world's watch roster (watch.c, AC-2), with car state's source checks */
                if (px_have_world && px_hook_proved && px_same(&from, &px_world) && fi_game_ops()->relay_roster) {
                    fi_game_ops()->relay_roster(packet, n);
                }
            }
            /* anything else the relay sends here is dropped unread: the retired livery channel (0x3E92, OD-66, CR-S59)
               and an older relay's voice chat (0x3E93/0x3E94, removed: players use Discord) */
            continue;
        }
        if (px_loopback(&from) && !px_is_candidate(&from)) {
            /* the game (the first loopback sender that is not the world is it: nobody else knows this port) */
            if (!have_game) {
                game = from;
                have_game = 1;
            } else if (!px_same(&from, &game)) {
                continue;
            }
            if(px_proof_required() && (!px_proof_current() || !px_game_proved))continue;
            /* the game's own reading of what it sends its world (FH2: an OpenConnection's lobby type, follow.c) */
            if (fi_game_ops()->game_datagram) fi_game_ops()->game_datagram(packet, (size_t)n);
            if (px_have_world) {
                px_send(packet, n, &px_world);
            }
            continue;
        }
        /* from the Internet: only the world reaches the game */
        if (px_have_world && px_proof_current() && px_game_proved && px_same(&from, &px_world) && have_game) {
            /* AC-2 (FH2's watch.c): the other players' cars, measured in a Hardcore world */
            if (fi_game_ops()->world_datagram) fi_game_ops()->world_datagram(packet, (size_t)n);
            px_send(packet, n, &game);
        }
    }
    if(!px_game_proved)px_diag(20,0,0);
    px_diag_tick(1);px_diag_enabled=0;
    if(px_proof_required()) {
        /* Terminal-only file write: preserve all coalesced transitions after network work ends. */
        PxLine summary;summary.size=0;summary.text[0]=0;
        px_text(&summary,"PROXY: UDP final game_ack=");px_number(&summary,(px_diag_seen[0]&(1UL<<18))!=0);
        px_text(&summary," hook_ack=");px_number(&summary,(px_diag_seen[1]&(1UL<<18))!=0);
        px_text(&summary," game_phases=");px_number(&summary,px_diag_seen[0]);
        px_text(&summary," hook_phases=");px_number(&summary,px_diag_seen[1]);
        px_text(&summary," shared_phases=");px_number(&summary,px_diag_seen[2]);
        px_text(&summary," tx=");px_number(&summary,px_diag_tx);px_text(&summary," rx=");px_number(&summary,px_diag_rx);
        px_text(&summary," dropped=");px_number(&summary,px_diag_dropped);px_text(&summary,"\r\n");log_append(summary.text);
    }
    px_proof_reset();
    InterlockedCompareExchangePointer((void *volatile *)&px_socket, (void *)PX_INVALID, (void *)own);
    px.closesocket(own);
    return 0;
}

int azimuth_proxy_send_world(const void *data, int size) {
    UINT_PTR s = px_socket;
    if(px_proof_required()) {
        unsigned char context[89];unsigned long serial;
        int ready=fi_udp_context_get(context,&serial);fi_udp_zero(context,89);
        if(!ready || serial!=px_proof_serial)return 0;
    }
    if (!fi_launch_network_allowed() || s == PX_INVALID || !px_have_world
        || (px_proof_required() && (!px_hook_proved || GetTickCount64()-px_hook_at>=45000))) {
        return 0;
    }
    PxAddr world = px_world;
    return px_send_on(s, data, size, &world); /* FIR1 data in relay mode (4.0: never) */
}
int azimuth_proxy_proof_mode(void) {return px_proof_required() && px_socket!=PX_INVALID;}
/* freeroam_observe.c: a world this proxy forwards to (sends may still wait for the hook's proof). */
int azimuth_proxy_world_ready(void) {return px_socket!=PX_INVALID && px_have_world;}
/* --------------------------------------------------------------------- setup */

static int px_load(void) {
    if (px_loaded) {
        return px_loaded > 0;
    }
    HMODULE ws2 = LoadLibraryExW(L"ws2_32.dll", 0, LOAD_LIBRARY_SEARCH_SYSTEM32);
    if (ws2) {
        px.socket = (PxSocketFn)(uintptr_t)GetProcAddress(ws2, "socket");
        px.bind = (PxBindFn)(uintptr_t)GetProcAddress(ws2, "bind");
        px.setsockopt = (PxSetOptionFn)(uintptr_t)GetProcAddress(ws2, "setsockopt");
        px.recvfrom = (PxRecvFromFn)(uintptr_t)GetProcAddress(ws2, "recvfrom");
        px.sendto = (PxSendToFn)(uintptr_t)GetProcAddress(ws2, "sendto");
        px.closesocket = (PxCloseFn)(uintptr_t)GetProcAddress(ws2, "closesocket");
        px.getsockname = (PxNameFn)(uintptr_t)GetProcAddress(ws2, "getsockname");
        px.startup = (PxStartupFn)(uintptr_t)GetProcAddress(ws2, "WSAStartup");
        px.getaddrinfo = (PxGetAddrInfoFn)(uintptr_t)GetProcAddress(ws2, "GetAddrInfoW");
        px.freeaddrinfo = (PxFreeAddrInfoFn)(uintptr_t)GetProcAddress(ws2, "FreeAddrInfoW");
        px.pton = (PxPtonFn)(uintptr_t)GetProcAddress(ws2, "InetPtonW");
        px.ntop = (PxNtopFn)(uintptr_t)GetProcAddress(ws2, "InetNtopW");
    }
    int ok = ws2 && px.socket && px.bind && px.setsockopt && px.recvfrom && px.sendto && px.closesocket &&
             px.getsockname && px.startup && px.getaddrinfo && px.freeaddrinfo && px.pton && px.ntop;
    if (ok) {
        static unsigned char data[512]; /* WSADATA */
        ok = px.startup(0x0202, data) == 0;
    }
    px_loaded = ok ? 1 : -1;
    return ok;
}


/* Called with the world the session named (CreateAssociationAsync). For a world on another PC
   it starts the proxy and returns 1 with `local` = the address the game should use. */
int azimuth_proxy_start(const void *world, void *local) {
    if (!fi_launch_protocol()) {
        /* OD-208: the launcher is the only way online (no Beta punch exchange, no FreeRoamDirect) */
        log_append("PROXY: off: online play needs the launcher.\r\n");
        return -1;
    }
    if (!fi_launch_network_allowed()) return -1;
    PxAddr target, here;
    memory_copy(&target, world, sizeof(target));
    /* M1 DEV (OD-254): the one UDP endpoint of the DEV seat (launch.c, the DEV client's seat file) instead of the
       address the session named; it may arrive just after the game's matchmaking placed the seat, so wait up to 5 s. */
    if (fi_launch_dev()) {
        char text[80];
        size_t n = 0;
        if (!px_load()) return -1;
        for (unsigned waited = 0; !(n = fi_launch_dev_endpoint(text, sizeof(text))) && waited < 5000; waited += 100) Sleep(100);
        if (!n || !px_parse(text, n, &target)) {
            log_append(n ? "PROXY: M1 DEV: the seat's udpEndpoint is not an address literal; refused.\r\n"
                         : "PROXY: M1 DEV: no lobby seat in the seat file within 5 s; refused.\r\n");
            return -1;
        }
        log_append("PROXY: M1 DEV: the world is the seat's udpEndpoint.\r\n");
    }
    int proof_required=px_proof_required();
    /* The seat route (4.0, M1 DEV): the world is the seat's udpEndpoint, loopback or not, always proxied and proven. */
    int seat_route=fi_launch_dev();
    int own_engine=!seat_route && px_loopback(&target);
    if(proof_required && !own_engine) {
        unsigned char context[89];unsigned long serial;
        int ready=fi_udp_context_get(context,&serial);fi_udp_zero(context,sizeof(context));
        if(!ready)return -1;
    }
    if (own_engine) {
        /* REVIEW-WAVE23 L5: a seat's grant (a proof context) names another PC's world; a loopback destination
           while one is held is not this PC's own lobby (the host holds no seat in it): refused, never sent
           unproven to a local port. */
        if(proof_required) {
            unsigned char context[89];unsigned long serial;
            int seated=fi_udp_context_get(context,&serial);fi_udp_zero(context,sizeof(context));
            if(seated) {log_append("PROXY: a loopback world while this PC holds a seat elsewhere; refused.\r\n");return -1;}
        }
        /* OD-253 CR-L54: this PC's own Lobby Engine; the game goes there itself (the engine admits
           loopback as the host). A join's proxy still running from before goes first, so the
           host's own socket (livery_world.c) is not mistaken for a proxied world. */
        azimuth_proxy_stop();
        return 0;
    }
    if(!px_load())return proof_required ? -1 : 0;
    azimuth_proxy_stop();
    if(proof_required && px_socket!=PX_INVALID)return -1; /* No overlapping actor may overwrite proof state. */
    px_proof_reset();px_proof_serial=0;
    if (!fi_launch_network_allowed()) return proof_required ? -1 : 0;
    UINT_PTR s = px.socket(PX_AF_INET6, PX_SOCK_DGRAM, PX_IPPROTO_UDP);
    if (s == PX_INVALID) {
        log_append("PROXY: could not create the world socket.\r\n");
        return proof_required ? -1 : 0;
    }
    DWORD off = 0, timeout = 50;
    px.setsockopt(s, PX_IPPROTO_IPV6, PX_IPV6_V6ONLY, (const char *)&off, sizeof(off));
    px.setsockopt(s, PX_SOL_SOCKET, PX_SO_RCVTIMEO, (const char *)&timeout, sizeof(timeout));
    PxAddr any;
    unsigned char *z = (unsigned char *)&any;
    for (size_t i = 0; i < sizeof(any); ++i) z[i] = 0;
    any.family = PX_AF_INET6;
    int size = (int)sizeof(here);
    if (px.bind(s, &any, (int)sizeof(any)) != 0 || px.getsockname(s, &here, &size) != 0) {
        px.closesocket(s);
        log_append("PROXY: could not bind the world socket.\r\n");
        return proof_required ? -1 : 0;
    }
    if (px_loopback(&target) && target.port == here.port) {
        /* a loopback world on the proxy's own port would be the proxy itself: never a self-loop */
        px.closesocket(s);
        log_append("PROXY: the seat's loopback udpEndpoint is the proxy's own port; refused.\r\n");
        return -1;
    }
    px_local_port = (unsigned short)((here.port >> 8) | ((here.port & 0xff) << 8));
    px_socket = s;
    px_candidate_count = 0;
    px_initial=target;
    px_have_world = 0;
    px_add_candidate(&target);
    if (!fi_launch_network_allowed()) {
        px_socket = PX_INVALID;
        px.closesocket(s);
        return proof_required ? -1 : 0;
    }
    LONG generation = InterlockedIncrement(&px_generation);
    HANDLE t = CreateThread(0, 0, px_thread, (void *)(intptr_t)generation, 0, 0);
    if (!t) {
        px.closesocket(s);
        px_socket = PX_INVALID;
        return proof_required ? -1 : 0;
    }
    CloseHandle(t);
    /* the game sends to [::1]:<our port> */
    PxAddr out;
    for (size_t i = 0; i < sizeof(out); ++i) ((unsigned char *)&out)[i] = 0;
    out.family = PX_AF_INET6;
    out.port = here.port;
    out.address[15] = 1;
    memory_copy(local, &out, sizeof(out));
    PxLine l;
    l.size = 0;
    l.text[0] = 0;
    px_text(&l, "PROXY: on, port ");
    px_number(&l, px_local_port);
    px_text(&l, "; the seat's addresses, no STUN.\r\n");
    log_append(l.text);
    return 1;
}

/* The association ended: the proxy's thread closes its socket and ends. */
void azimuth_proxy_stop(void) {
    if (px_socket != PX_INVALID) {
        InterlockedIncrement(&px_generation);
        for (int i = 0; i < 40 && px_socket != PX_INVALID; ++i) {
            Sleep(10);
        }
    }
}
