/* ForzaMP hook, GPL-3.0-or-later (see LICENSE).

   W11: the Windows.Xbox WinRT ABI the free roam stand-ins answer (freeroam/): the vtable slots, fixed by each
   interface's IID and so the same for every game, and which argument of an observed Party or SystemUI slot is its out.
   Slots 0 to 5 are IUnknown's and IInspectable's. Header only. */
#ifndef FI_WINRT_ABI_H
#define FI_WINRT_ABI_H

/* A WinRT interface's slots the stand-ins know (freeroam_com.h FR_SLOTS is the vtables' size). */
#define WINRT_SLOTS 32

enum {
    /* SecureDeviceAssociation (freeroam_world.c): the game (SecureIPResolver) reads GetRemoteSocketAddressBytes(length,
       bytes) and calls DestroyAsync when it leaves */
    WINRT_ASSOC_DESTROY = 8,
    WINRT_ASSOC_REMOTE_BYTES = 9,
    /* SecureDeviceAssociationTemplate: CreateAssociationAsync(remote SecureDeviceAddress, behavior, out) */
    WINRT_TEMPLATE_CREATE = 8,
    /* IPartyStatics (e6110c4c): Register{Game,Match}SessionAsync(user, session reference, out), and GameSessionReady's
       add_(handler, &token) and remove_(token) (freeroam_ready.c) */
    WINRT_PARTY_REGISTER_GAME = 6,
    WINRT_PARTY_REGISTER_MATCH = 7,
    WINRT_PARTY_SESSION_READY_ADD = 16,
    WINRT_PARTY_SESSION_READY_REMOVE = 17,
    /* Party statics (15946429): the action on the local users' party (User.Users, &out) */
    WINRT_PARTY_1594_LOCAL_USERS = 6,
    /* ISystemUIStatics (1a0dd80e): the system "invite to party" UI (user, &out action) */
    WINRT_SYSTEM_UI_INVITE = 9,
};

/* The interfaces freeroam_observe.c observes (FR_OBS_* are these). */
enum {
    WINRT_OBSERVED_PARTY,      /* IPartyStatics(e6110c4c) */
    WINRT_OBSERVED_PARTY_4B90, /* Party statics(4b907f32) */
    WINRT_OBSERVED_PARTY_1594, /* Party statics(15946429) */
    WINRT_OBSERVED_PARTY_8752, /* Party statics(87521843) */
    WINRT_OBSERVED_SYSTEM_UI,  /* ISystemUIStatics(1a0dd80e) */
    WINRT_OBSERVED_KINDS
};

/* An observed slot's out: the argument it is (1 = the first after `this`, in the low 4 bits; 0 none) and what it is. */
#define WINRT_OUT_OBJECT 0x10 /* an interface: only "set" is logged, never touched */
#define WINRT_OUT_ASYNC 0x20  /* an async operation: its IAsyncInfo status is read */
#define WINRT_OUT_TOKEN 0x40  /* an event token: only "set" is logged */

/* The out of `slot` of observed interface `kind` (WINRT_OBSERVED_*), only where the game's own call site shows it (the
   vtable call in the supported FH2 executable: each passes the address of a zeroed local, then AddRefs what it got, or for
   add_ passes a token pointer; the interfaces are the same for every game):
     IPartyStatics  6 0x1417B47EA, 7 0x1417B4BEA (a, b, &out; Register{Game,Match}SessionAsync,
                    async), 10 0x14179A18A, 11 0x1417B290A, 12 0x1417B2B6A (a, b, &out),
                    13 0x1417A5970 (a, &out); add_ 16 0x1417CD02C, 18 0x1417CD20C,
                    20 0x1417CD16C, 22 0x1417CD0CC, 24 0x1417CCF8C (handler, &token);
                    remove_ 25 0x1417CEB04 (token) has no out.
     4b907f32       8 0x1409EBAFA, 10 0x1409ECADA (a, b, &out)
     15946429       6 0x1417B57A0 (User.Users, &out; an action on the local users' party, async:
                    when it ends the game's party manager resets its party state, game+0x17adf10,
                    and a search waiting for its ticket deletes it and leaves its own session,
                    game+0x17ade10), 8 0x1417A34EA (a, b, &out)
     87521843       6 0x1417A680E (int, &out)
     ISystemUIStatics 9 0x1417B98B0 (a, &out action; the invite UI, async)
   Every other slot logs its HRESULT only. Only the async slots are asked for IAsyncInfo. 0 past the table. */
static inline unsigned winrt_observed_out(unsigned kind, unsigned slot) {
    static const unsigned char outs[WINRT_OBSERVED_KINDS][WINRT_SLOTS] = {
        [WINRT_OBSERVED_PARTY] = {[6] = WINRT_OUT_ASYNC | 3, [7] = WINRT_OUT_ASYNC | 3,
                                  [10] = WINRT_OUT_OBJECT | 3, [11] = WINRT_OUT_OBJECT | 3,
                                  [12] = WINRT_OUT_OBJECT | 3, [13] = WINRT_OUT_OBJECT | 2,
                                  [16] = WINRT_OUT_TOKEN | 2, [18] = WINRT_OUT_TOKEN | 2,
                                  [20] = WINRT_OUT_TOKEN | 2, [22] = WINRT_OUT_TOKEN | 2,
                                  [24] = WINRT_OUT_TOKEN | 2},
        [WINRT_OBSERVED_PARTY_4B90] = {[8] = WINRT_OUT_OBJECT | 3, [10] = WINRT_OUT_OBJECT | 3},
        [WINRT_OBSERVED_PARTY_1594] = {[6] = WINRT_OUT_ASYNC | 2, [8] = WINRT_OUT_OBJECT | 3},
        [WINRT_OBSERVED_PARTY_8752] = {[6] = WINRT_OUT_OBJECT | 2},
        [WINRT_OBSERVED_SYSTEM_UI] = {[9] = WINRT_OUT_ASYNC | 2},
    };
    return kind < WINRT_OBSERVED_KINDS && slot < WINRT_SLOTS ? outs[kind][slot] : 0;
}
#endif
