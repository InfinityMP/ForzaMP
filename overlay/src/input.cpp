// Copyright (C) 2026 Alexandre and contributors. GPL-3.0-only; see LICENSE and NOTICE.
// ForzaMP overlay: input.
//
// - Keyboard and mouse: the game window is subclassed. Shift+Tab toggles the sidebar (Steam's
//   chord); while it is open, arrows / Enter / Esc navigate and every keyboard and mouse message
//   goes to ImGui instead of the game.
// - Controller: Azimuth reads pads through Windows.Gaming.Input; IGamepad::GetCurrentReading is
//   hooked once a pad exists, and the overlay sees the same reading the game does (whatever Steam
//   Input or another remapper made of the pad).
//   - LB + RB held together for 1 s toggle the sidebar (OD-125 follow-up, 2026-10-27: Azimuth 1.0
//     opens its own menu with View held about 3 s, so View is the game's and Azimuth's again; OD-50
//     had View held 1 s). Both are driving buttons, so the game keeps seeing them: only the chord
//     held that long toggles, once per hold. Steam and the Xbox Game Bar take the Xbox button, and
//     Steam's desktop layout takes View + Menu, before any game sees them.
//   - While the sidebar is open the game reads an idle pad ("connected, neutral", never
//     "disconnected"); after it closes, until every button is up, so the B that closed it never
//     reaches the game. The D-pad / left stick / A / B of that reading navigate, with repeat.
//   The hook only records; the render thread (PollController, once per frame) acts on it.
// - The Xbox (Guide) button also toggles, through XInputGetStateEx (xinput1_4 ordinal 100), for
//   players without Steam or the Game Bar on it; WGI never reports it. XInput navigates only
//   until the WGI hook is in.
// - Invite toasts (INVITE_UX, invite.cpp), with the guide closed: Y held (or F6, kHoldKey) fills the hold ring. While a toast is on
//   screen the game's reading has Y taken out and F6 never reaches the game; a Y or F6 held back stays held back until it is released
//   (so the Y that accepted never becomes a press, FH2's rewind, when the toast goes).
// - Join request toasts (OD-253, lobby_requests.cpp), with the guide closed: Y (F6) held accepts, X (F7, kDeclineKey) held declines; while
//   one is on screen the game's reading has Y and X taken out and F6/F7 never reach the game, held back until released, as above.
// - 4.0: the mouse works on the overlay page as on the launcher's (overlay_v4.cpp); while the page is open
//   the game sees none of it, whatever Azimuth does with its cursor, and gets its clip, place and shape back at close (PollMouse).
#include "overlay.h"
#include "style.h"

#include <MinHook.h>
#include <roapi.h>
#include <windows.gaming.input.h>
#include <wrl/client.h>
#include <wrl/wrappers/corewrappers.h>

#include <atomic>
#include <chrono>
#include <cstdlib>

#include "imgui.h"

#include <windowsx.h>

#include <climits>
#include <mutex>

#include "v4/toasts_v4.h"

#pragma comment(lib, "runtimeobject.lib")

extern IMGUI_IMPL_API LRESULT ImGui_ImplWin32_WndProcHandler(HWND, UINT, WPARAM, LPARAM);

namespace fi {

namespace {

WNDPROC g_game_proc = nullptr;
HWND g_hwnd = nullptr;
std::atomic<bool> g_key_hold{false}; // F6 is down (the invite toasts' hold, the keyboard's way)
bool g_key_held_back = false;        // the window thread's: this F6 press went to the toasts, so its release does too
std::atomic<bool> g_decline_key{false}; // OD-253: F7 is down (a join request's decline, the keyboard's way)
bool g_decline_held_back = false;

// --- 4.0: the mouse while the overlay page is open (overlay_v4.cpp draws its cursor and acts on it)
// What Azimuth does with the cursor while the game runs cannot be seen from here beyond "it hides it": it may also clip it, put it
// back in the middle, poll it, read raw input. Whatever it does, while the page is open none of it matters and the game sees none of
// the page's mouse, and at close the game has its own state back:
//  - the system's cursor is hidden over the client area (WM_SETCURSOR answered here) and the page draws its own;
//  - the mouse's messages and WM_INPUT never reach the game's window procedure;
//  - the game's ClipCursor and SetCursorPos are recorded, not applied; its GetCursorPos reads where the cursor was when the page
//    opened (or where it last put it); GetAsyncKeyState / GetKeyState read every key and mouse button as up (a key down at close stays up
//    until released); GetRawInputBuffer reads nothing;
//  - a cursor the game had clipped stays in its window (a click beside a full-screen game would leave it), else it is free;
//  - at close: the clip the game asked for last (or had), the cursor where the game last put it (or where it was), the cursor shape
//    it had and its own answer to WM_SETCURSOR.
// Only user32 functions Wine has (Proton): the same path on both.
using SetCursorPosFn = BOOL(WINAPI *)(int, int);
using ClipCursorFn = BOOL(WINAPI *)(const RECT *);
using GetCursorPosFn = BOOL(WINAPI *)(POINT *);
using KeyStateFn = SHORT(WINAPI *)(int);
using RawBufferFn = UINT(WINAPI *)(PRAWINPUT, PUINT, UINT);
// the real ones (MinHook's trampolines once hooked)
SetCursorPosFn g_set_cursor_pos = ::SetCursorPos;
ClipCursorFn g_clip_cursor = ::ClipCursor;
GetCursorPosFn g_get_cursor_pos = ::GetCursorPos;
KeyStateFn g_async_key_state = ::GetAsyncKeyState;
KeyStateFn g_key_state = ::GetKeyState;
RawBufferFn g_raw_buffer = ::GetRawInputBuffer;

std::atomic<bool> g_mouse_owned{false}; // the page has the mouse (the render thread takes it and gives it back)
std::mutex g_mouse_lock;                // the game's state below, and the hand-overs
struct GameMouse {
    bool clipped = false;
    RECT clip{};
    POINT pos{};
} g_game_mouse;                 // what the game had when the page opened, then what it asked for since
POINT g_last_poll{LONG_MIN, LONG_MIN}; // render thread: the cursor as last read
UINT g_nudge = 0;               // a message of ours: the window thread hides or gives back the cursor shape now
bool g_cursor_hidden = false;   // window thread: the shape is the page's (none)
HCURSOR g_game_cursor = nullptr; // window thread: the game's shape, to give back
bool g_legacy_mouse = false;    // window thread: the window gets the mouse's own messages (raw input is then not read for clicks)

BOOL WINAPI HookSetCursorPos(int x, int y) {
    if (g_mouse_owned.load()) {
        std::lock_guard<std::mutex> lock(g_mouse_lock);
        if (g_mouse_owned.load()) {
            g_game_mouse.pos = POINT{x, y};
            return TRUE;
        }
    }
    return g_set_cursor_pos(x, y);
}

BOOL WINAPI HookClipCursor(const RECT *rect) {
    if (g_mouse_owned.load()) {
        std::lock_guard<std::mutex> lock(g_mouse_lock);
        if (g_mouse_owned.load()) {
            g_game_mouse.clipped = rect != nullptr;
            if (rect) g_game_mouse.clip = *rect;
            return TRUE;
        }
    }
    return g_clip_cursor(rect);
}

BOOL WINAPI HookGetCursorPos(POINT *point) {
    if (point && g_mouse_owned.load()) {
        std::lock_guard<std::mutex> lock(g_mouse_lock);
        if (g_mouse_owned.load()) {
            *point = g_game_mouse.pos;
            return TRUE;
        }
    }
    return g_get_cursor_pos(point);
}

// The keyboard while the page is open (owner-adjacent, 2026-11-24): Azimuth polls GetAsyncKeyState, so the page's arrows and Enter
// reached the game although its window messages did not. While the page is open every key (the mouse's buttons too) reads as up for
// the game, through both functions (GetKeyState keeps only the toggle bit: Caps Lock stays what it is); the page reads its keys from
// the window's messages, and the overlay's own reads go to the real functions (RealKeyState). A key still down when the page closes
// (the Enter that pressed Back to Game) stays up for the game until it is released, as the pad's gate holds a held button.
std::atomic<uint32_t> g_keys_back[8]; // 256 bits: down when the page closed, not released since

bool KeyHeldBack(int vk) { return vk > 0 && vk < 256 && (g_keys_back[vk >> 5].load() >> (vk & 31) & 1u); }
void HoldKeyBack(int vk) { g_keys_back[vk >> 5].fetch_or(1u << (vk & 31)); }
void LetKeyGo(int vk) { g_keys_back[vk >> 5].fetch_and(~(1u << (vk & 31))); }

SHORT WINAPI HookAsyncKeyState(int vk) {
    if (g_mouse_owned.load()) return 0; // the page's, never the game's
    const SHORT real = g_async_key_state(vk);
    if (!KeyHeldBack(vk)) return real;
    if (real & static_cast<SHORT>(0x8000)) return 0;
    LetKeyGo(vk); // released: the game's again (the press it never saw is not reported either)
    return 0;
}
SHORT WINAPI HookKeyState(int vk) {
    const SHORT real = g_key_state(vk);
    if (g_mouse_owned.load()) return static_cast<SHORT>(real & 1);
    if (!KeyHeldBack(vk)) return real;
    if (real & static_cast<SHORT>(0x8000)) return static_cast<SHORT>(real & 1);
    // GetKeyState follows the thread's messages: the async state says whether the key is really up
    if (!(g_async_key_state(vk) & static_cast<SHORT>(0x8000))) LetKeyGo(vk);
    return real;
}

// The page closed: every key down now is held back from the game until it is released.
void HoldDownKeysBack() {
    int held = 0;
    for (int vk = 1; vk < 256; ++vk) {
        if (g_async_key_state(vk) & static_cast<SHORT>(0x8000)) {
            HoldKeyBack(vk);
            ++held;
        }
    }
    if (held) Log("4.0 overlay: %d key(s) still down at close: kept from the game until released", held);
}

UINT WINAPI HookRawBuffer(PRAWINPUT data, PUINT size, UINT header) {
    if (!g_mouse_owned.load()) return g_raw_buffer(data, size, header);
    if (!data) { // what came while the page is open was the page's: nothing to read
        if (size) *size = 0;
        return 0;
    }
    for (int i = 0; i < 64; ++i) { // drained, never handed over
        const UINT n = g_raw_buffer(data, size, header);
        if (n == 0 || n == static_cast<UINT>(-1)) break;
    }
    return 0;
}

void HookMouseApis() {
    struct Api { const char *name; void *detour; void **original; };
    const Api apis[] = {{"SetCursorPos", reinterpret_cast<void *>(&HookSetCursorPos), reinterpret_cast<void **>(&g_set_cursor_pos)},
                        {"ClipCursor", reinterpret_cast<void *>(&HookClipCursor), reinterpret_cast<void **>(&g_clip_cursor)},
                        {"GetCursorPos", reinterpret_cast<void *>(&HookGetCursorPos), reinterpret_cast<void **>(&g_get_cursor_pos)},
                        {"GetAsyncKeyState", reinterpret_cast<void *>(&HookAsyncKeyState), reinterpret_cast<void **>(&g_async_key_state)},
                        {"GetKeyState", reinterpret_cast<void *>(&HookKeyState), reinterpret_cast<void **>(&g_key_state)},
                        {"GetRawInputBuffer", reinterpret_cast<void *>(&HookRawBuffer), reinterpret_cast<void **>(&g_raw_buffer)}};
    int hooked = 0;
    for (const Api &a : apis) {
        void *original = nullptr, *target = nullptr;
        if (MH_CreateHookApiEx(L"user32", a.name, a.detour, &original, &target) == MH_OK && MH_EnableHook(target) == MH_OK) {
            *a.original = original;
            ++hooked;
        } else {
            Log("input: %s could not be hooked: the game may see the overlay page's mouse there", a.name);
        }
    }
    Log("input: %d of %zu cursor functions hooked (kept from the game while the overlay page is open)", hooked, std::size(apis));
}

// The client area's fraction of a point of the client area.
void Fraction(HWND hwnd, POINT p, float &x, float &y) {
    RECT c{};
    GetClientRect(hwnd, &c);
    x = static_cast<float>(p.x) / static_cast<float>(c.right > 0 ? c.right : 1);
    y = static_cast<float>(p.y) / static_cast<float>(c.bottom > 0 ? c.bottom : 1);
}

// Render thread, every frame: the page takes the mouse as it opens and gives it back as it closes; while it has it, where the
// cursor is (the window's own messages say it too; this also covers a game whose window gets none, RIDEV_NOLEGACY).
void PollMouse() {
    const bool want = SidebarOpen() && g_hwnd;
    if (want != g_mouse_owned.load()) {
        std::lock_guard<std::mutex> lock(g_mouse_lock);
        if (want) {
            POINT pos{};
            g_get_cursor_pos(&pos);
            RECT clip{};
            const RECT screen{GetSystemMetrics(SM_XVIRTUALSCREEN), GetSystemMetrics(SM_YVIRTUALSCREEN),
                              GetSystemMetrics(SM_XVIRTUALSCREEN) + GetSystemMetrics(SM_CXVIRTUALSCREEN),
                              GetSystemMetrics(SM_YVIRTUALSCREEN) + GetSystemMetrics(SM_CYVIRTUALSCREEN)};
            const bool clipped = GetClipCursor(&clip) && !EqualRect(&clip, &screen);
            g_game_mouse.clipped = clipped;
            g_game_mouse.clip = clip;
            g_game_mouse.pos = pos;
            if (clipped) { // in the game's window, not less (a clip to its middle, a point)
                RECT client{};
                GetClientRect(g_hwnd, &client);
                MapWindowPoints(g_hwnd, nullptr, reinterpret_cast<POINT *>(&client), 2);
                g_clip_cursor(&client);
            }
            g_mouse_owned = true;
            g_last_poll = POINT{LONG_MIN, LONG_MIN};
            Log("4.0 overlay: the page has the mouse (the game's cursor was %s)", clipped ? "clipped: the page's stays in the game's window" : "free");
        } else {
            g_mouse_owned = false;
            HoldDownKeysBack();
            g_clip_cursor(g_game_mouse.clipped ? &g_game_mouse.clip : nullptr);
            g_set_cursor_pos(g_game_mouse.pos.x, g_game_mouse.pos.y);
            Log("4.0 overlay: the mouse is the game's again (its clip and its cursor's place put back)");
        }
        PostMessageW(g_hwnd, g_nudge, 0, 0); // the cursor's shape: on the window's own thread
    }
    // the development host's cursor is the developer's: its tests move the page's with the window's messages only
    if (!g_mouse_owned.load() || DevHost()) return;
    POINT p{};
    if (!g_get_cursor_pos(&p) || (p.x == g_last_poll.x && p.y == g_last_poll.y)) return;
    g_last_poll = p;
    if (!ScreenToClient(g_hwnd, &p)) return;
    float x = 0, y = 0;
    Fraction(g_hwnd, p, x, y);
    PointerInput(Pointer::Move, x, y, 0);
}

// Window thread: the cursor's shape follows who has the mouse.
void SyncCursorShape(HWND hwnd) {
    if (g_mouse_owned.load()) {
        if (!g_cursor_hidden) {
            g_game_cursor = SetCursor(nullptr);
            g_cursor_hidden = true;
            g_legacy_mouse = false;
        }
        return;
    }
    if (!g_cursor_hidden) return;
    g_cursor_hidden = false;
    SetCursor(g_game_cursor);
    // and the game's own answer where the cursor is (a game that sets its shape in WM_SETCURSOR sets it again)
    POINT p{};
    if (g_get_cursor_pos(&p) && WindowFromPoint(p) == hwnd) {
        CallWindowProcW(g_game_proc, hwnd, WM_SETCURSOR, reinterpret_cast<WPARAM>(hwnd), MAKELPARAM(HTCLIENT, WM_MOUSEMOVE));
    }
}

// Window thread, the page open: the mouse's message, to the page (never to the game).
void PageMouse(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    POINT p{GET_X_LPARAM(lp), GET_Y_LPARAM(lp)};
    if (msg == WM_MOUSEWHEEL || msg == WM_MOUSEHWHEEL) ScreenToClient(hwnd, &p); // the wheel's point is the screen's
    float x = 0, y = 0;
    Fraction(hwnd, p, x, y);
    g_legacy_mouse = true;
    switch (msg) {
    case WM_MOUSEMOVE: PointerInput(Pointer::Move, x, y, 0); break;
    case WM_LBUTTONDOWN:
    case WM_LBUTTONDBLCLK: PointerInput(Pointer::LeftDown, x, y, 0); break;
    case WM_LBUTTONUP: PointerInput(Pointer::LeftUp, x, y, 0); break;
    case WM_MOUSEWHEEL: PointerInput(Pointer::Wheel, x, y, GET_WHEEL_DELTA_WPARAM(wp)); break;
    case WM_XBUTTONDOWN:
        if (GET_XBUTTON_WPARAM(wp) == XBUTTON1) PointerInput(Pointer::Back, x, y, 0);
        break;
    default: break;
    }
}

// Window thread, the page open: WM_INPUT. A game that registered the mouse with RIDEV_NOLEGACY gets no mouse messages: its clicks
// and its wheel are read here (where: the cursor, as PollMouse reads it).
void PageRawInput(LPARAM lp) {
    if (g_legacy_mouse) return; // the window's own messages say it all
    RAWINPUT raw{};
    UINT size = sizeof(raw);
    if (GetRawInputData(reinterpret_cast<HRAWINPUT>(lp), RID_INPUT, &raw, &size, sizeof(RAWINPUTHEADER)) == static_cast<UINT>(-1) ||
        raw.header.dwType != RIM_TYPEMOUSE) {
        return;
    }
    constexpr float kHere = -1e9f; // overlay_v4.cpp: where the cursor last was
    const USHORT flags = raw.data.mouse.usButtonFlags;
    if (flags & RI_MOUSE_LEFT_BUTTON_DOWN) PointerInput(Pointer::LeftDown, kHere, kHere, 0);
    if (flags & RI_MOUSE_LEFT_BUTTON_UP) PointerInput(Pointer::LeftUp, kHere, kHere, 0);
    if (flags & RI_MOUSE_BUTTON_4_DOWN) PointerInput(Pointer::Back, kHere, kHere, 0);
    if (flags & RI_MOUSE_WHEEL) PointerInput(Pointer::Wheel, kHere, kHere, static_cast<SHORT>(raw.data.mouse.usButtonData));
}

LRESULT CALLBACK OverlayProc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    if (!InPassthrough()) {
        if (g_nudge && msg == g_nudge) {
            SyncCursorShape(hwnd);
            return 0;
        }
        if (msg == WM_SETCURSOR && g_mouse_owned.load() && LOWORD(lp) == HTCLIENT) {
            if (!g_cursor_hidden) SyncCursorShape(hwnd);
            else SetCursor(nullptr);
            return TRUE; // the page draws its own
        }
        if ((msg == WM_KEYDOWN || msg == WM_KEYUP || msg == WM_SYSKEYDOWN || msg == WM_SYSKEYUP) && wp == kHoldKey) {
            const bool down = msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN;
            g_key_hold = down;
            if (down && !SidebarOpen() && (InviteToastsOnScreen() || LobbyRequestsOnScreen())) g_key_held_back = true;
            if (g_key_held_back) {
                if (!down) g_key_held_back = false;
                return 0;
            }
        }
        if ((msg == WM_KEYDOWN || msg == WM_KEYUP || msg == WM_SYSKEYDOWN || msg == WM_SYSKEYUP) && wp == kDeclineKey) {
            const bool down = msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN;
            g_decline_key = down;
            if (down && !SidebarOpen() && LobbyRequestsOnScreen()) g_decline_held_back = true;
            if (g_decline_held_back) {
                if (!down) g_decline_held_back = false;
                return 0;
            }
        }
        if (msg == WM_KILLFOCUS) { g_key_hold = false; g_decline_key = false; }
        if (msg == WM_KEYDOWN && wp == VK_TAB && (g_key_state(VK_SHIFT) & 0x8000)) { // the real state: the game's reads Shift as up while open
            ToggleSidebar();
            Log("guide: %s by Shift+Tab", SidebarOpen() ? "opened" : "closed");
            return 0;
        }
        if (SidebarOpen()) {
            if (msg == WM_CHAR && FriendsTyping()) FriendsChar(static_cast<char16_t>(wp)); // W15: the Add friend keyboard types too
            if (msg == WM_KEYDOWN && FriendsKeyDown(static_cast<unsigned>(wp))) {
                // consumed by the Add friend keyboard (backspace, enter, escape, space)
            } else if (msg == WM_KEYDOWN) {
                switch (wp) {
                case VK_UP: Navigate(Nav::Up); break;
                case VK_DOWN: Navigate(Nav::Down); break;
                case VK_LEFT: Navigate(Nav::Left); break;
                case VK_RIGHT: Navigate(Nav::Right); break;
                case VK_RETURN:
                case VK_SPACE: Navigate(Nav::Accept); break;
                case VK_ESCAPE:
                case VK_BACK: Navigate(Nav::Back); break;
                default: break;
                }
            }
            if (msg >= WM_MOUSEFIRST && msg <= WM_MOUSELAST) { // the page's, never the game's (ImGui draws nothing that reads it)
                PageMouse(hwnd, msg, wp, lp);
                return 0;
            }
            if (msg == WM_INPUT) {
                PageRawInput(lp);
                return DefWindowProcW(hwnd, msg, wp, lp); // read, freed, never the game's
            }
            const bool keyboard = msg >= WM_KEYFIRST && msg <= WM_KEYLAST;
            const bool mouse = (msg >= WM_MOUSEFIRST && msg <= WM_MOUSELAST) || msg == WM_INPUT;
            if (keyboard || mouse) {
                ImGui_ImplWin32_WndProcHandler(hwnd, msg, wp, lp);
                return msg == WM_INPUT ? DefWindowProcW(hwnd, msg, wp, lp) : 0;
            }
        }
    }
    return CallWindowProcW(g_game_proc, hwnd, msg, wp, lp);
}

// --- XInput (ours, not the game's)
// XINPUT_STATE plus the DWORD XInputGetStateEx (ordinal 100) also writes: 20 bytes, not 16.
struct XState {
    DWORD packet;
    WORD buttons;
    BYTE lt, rt;
    SHORT lx, ly, rx, ry;
    DWORD reserved;
};
static_assert(sizeof(XState) == 20, "XInputGetStateEx writes 20 bytes");
std::atomic<bool> g_hold_until_release{false}; // after the guide closes: the game sees an idle pad until every button is up
using GetStateExFn = DWORD(WINAPI *)(DWORD, XState *);
GetStateExFn g_get_state = nullptr;
WORD g_previous = 0;
Nav g_held = Nav::None;
std::chrono::steady_clock::time_point g_next_repeat;

constexpr WORD kUp = 0x0001, kDown = 0x0002, kLeft = 0x0004, kRight = 0x0008, kStart = 0x0010, kBack = 0x0020, kRThumb = 0x0080, kLB = 0x0100, kRB = 0x0200,
               kGuide = 0x0400, kA = 0x1000, kB = 0x2000, kX = 0x4000, kY = 0x8000;
Nav Direction(const XState &s) {
    constexpr SHORT dead = 16000;
    if ((s.buttons & kUp) || s.ly > dead) return Nav::Up;
    if ((s.buttons & kDown) || s.ly < -dead) return Nav::Down;
    if ((s.buttons & kLeft) || s.lx < -dead) return Nav::Left;
    if ((s.buttons & kRight) || s.lx > dead) return Nav::Right;
    return Nav::None;
}

// --- Windows.Gaming.Input
using ABI::Windows::Gaming::Input::GamepadReading;
using ReadingFn = HRESULT(STDMETHODCALLTYPE *)(void *, GamepadReading *);
ReadingFn g_reading = nullptr;
std::atomic<bool> g_pad_hooked{false};
std::atomic<bool> g_open_seen{false}; // the render thread's SidebarOpen(), for the game's input thread
std::atomic<bool> g_toasts_seen{false}; // the render thread's InviteToastsOnScreen() or LobbyRequestsOnScreen(), for the game's input thread
std::atomic<bool> g_requests_seen{false}; // OD-253: the render thread's LobbyRequestsOnScreen() (X declines), for the game's input thread
std::atomic<bool> g_pad_seen{false};    // a controller was read (XInput or WGI): the toasts show Y, else F6

// GamepadButtons
constexpr UINT32 kWMenu = 0x1, kWView = 0x2, kWA = 0x4, kWB = 0x8, kWX = 0x10, kWY = 0x20, kWLB = 0x400, kWRB = 0x800, kWUp = 0x40, kWDown = 0x80, kWLeft = 0x100, kWRight = 0x200,
                 kWRThumb = 0x2000;
constexpr auto kTriggerHold = std::chrono::milliseconds(1000); // LB + RB held this long toggles the guide

// Each pad's latest raw reading, for the render thread's navigation: merged, since an idle second
// pad (a virtual one, a wheel) is read too and must not hide the one in the player's hands.
std::atomic<UINT32> g_w_buttons[4]{};
std::atomic<int> g_w_lx[4]{}, g_w_ly[4]{}; // thumbstick x 32767
std::atomic<bool> g_trigger_toggle{false};

// A chord held for kTriggerHold: true once per hold, when it gets there.
struct Chord {
    bool held = false, fired = false;
    std::chrono::steady_clock::time_point since{};
    bool Update(bool down, std::chrono::steady_clock::time_point now) {
        if (!down) { held = fired = false; return false; }
        if (!held) { held = true; fired = false; since = now; return false; }
        if (fired || now - since < kTriggerHold) return false;
        fired = true;
        return true;
    }
};
Chord g_xinput_shoulders; // the render thread's, from XInput, until the WGI hook is in

// 4.0: the shortcut the player chose in the launcher (OverlayShortcut.cs, its wire names). WGI bits; XInput is mapped to them.
enum Combo : int { kComboBumpersHold, kComboGuideOrSelectStart, kComboGuide, kComboSelectStart, kComboSelectHold, kComboStartHold,
                   kComboSticks, kComboBumpersStart, kComboSelectLb, kComboSelectRb };
std::atomic<int> g_combo{kComboBumpersHold};
constexpr UINT32 kWLThumb = 0x1000;
struct ComboState {
    Chord hold{};
    bool pressed_prev = false;
};
// A press combo fires when all its buttons are down and were not all down before; a hold combo after kTriggerHold.
bool ComboFires(UINT32 w, ComboState &s, std::chrono::steady_clock::time_point now) {
    auto press = [&](UINT32 m) {
        const bool all = (w & m) == m;
        const bool fire = all && !s.pressed_prev;
        s.pressed_prev = all;
        return fire;
    };
    switch (g_combo.load()) {
    case kComboSelectHold: return s.hold.Update((w & kWView) != 0, now);
    case kComboStartHold: return s.hold.Update((w & kWMenu) != 0, now);
    case kComboGuide: return false; // the Xbox button only (PollController)
    case kComboGuideOrSelectStart: return press(kWView | kWMenu) || s.hold.Update((w & kWView) != 0 && !(w & kWMenu), now);
    case kComboSelectStart: return press(kWView | kWMenu);
    case kComboSticks: return press(kWLThumb | kWRThumb);
    case kComboBumpersStart: return press(kWLB | kWRB | kWMenu);
    case kComboSelectLb: return press(kWView | kWLB);
    case kComboSelectRb: return press(kWView | kWRB);
    default: return s.hold.Update((w & (kWLB | kWRB)) == (kWLB | kWRB), now);
    }
}
bool GuideOpens() {
    const int c = g_combo.load();
    return c == kComboGuide || c == kComboGuideOrSelectStart;
}
ComboState g_xinput_combo; // the render thread's, from XInput, until the WGI hook is in
// The LB + RB chord's state, on the game's input thread only. Several pads share one vtable slot: one state per pad.
struct Trigger {
    void *pad = nullptr;
    Chord shoulders{};
    ComboState combo{};
    bool y_held_back = false; // INVITE_UX: this Y went to an invite toast; the game sees no Y until it is released
    bool x_held_back = false; // OD-253: this X went to a join request toast (its decline), the same way
};
Trigger g_triggers[4];

Trigger &TriggerOf(void *pad) {
    for (auto &t : g_triggers) {
        if (t.pad == pad) return t;
    }
    for (auto &t : g_triggers) {
        if (!t.pad) { t.pad = pad; return t; }
    }
    return g_triggers[0];
}

HRESULT STDMETHODCALLTYPE HookReading(void *self, GamepadReading *value) {
    const HRESULT hr = g_reading(self, value);
    if (FAILED(hr) || !value || InPassthrough()) {
        return hr;
    }
    const auto raw = static_cast<UINT32>(value->Buttons);
    Trigger &trigger = TriggerOf(self);
    const size_t slot = static_cast<size_t>(&trigger - g_triggers);
    g_w_buttons[slot] = raw;
    g_w_lx[slot] = static_cast<int>(value->LeftThumbstickX * 32767);
    g_w_ly[slot] = static_cast<int>(value->LeftThumbstickY * 32767);
    const auto now = std::chrono::steady_clock::now();
    if (ComboFires(raw, trigger.combo, now)) g_trigger_toggle = true;
    if (!(raw & kWY)) trigger.y_held_back = false;
    else if (g_toasts_seen.load()) trigger.y_held_back = true;
    if (!(raw & kWX)) trigger.x_held_back = false;
    else if (g_requests_seen.load()) trigger.x_held_back = true;
    const UINT32 held_back = (trigger.y_held_back ? kWY : 0) | (trigger.x_held_back ? kWX : 0);
    if (held_back) value->Buttons = static_cast<ABI::Windows::Gaming::Input::GamepadButtons>(raw & ~held_back);
    if (g_open_seen.load() || g_hold_until_release.load()) {
        const UINT64 stamp = value->Timestamp;
        *value = GamepadReading{};
        value->Timestamp = stamp;
        return hr;
    }
    // View is never held back: Azimuth 1.0's own menu opens with View held (OD-125 follow-up)
    return hr;
}

bool TryHookGamepad() {
    using namespace ABI::Windows::Gaming::Input;
    using namespace ABI::Windows::Foundation::Collections;
    Microsoft::WRL::ComPtr<IGamepadStatics> statics;
    Microsoft::WRL::Wrappers::HStringReference name(RuntimeClass_Windows_Gaming_Input_Gamepad);
    if (FAILED(RoGetActivationFactory(name.Get(), IID_PPV_ARGS(&statics)))) {
        return false;
    }
    Microsoft::WRL::ComPtr<IVectorView<Gamepad *>> pads;
    unsigned count = 0;
    if (FAILED(statics->get_Gamepads(&pads)) || FAILED(pads->get_Size(&count)) || count == 0) {
        return false;
    }
    Microsoft::WRL::ComPtr<IGamepad> pad;
    if (FAILED(pads->GetAt(0, &pad))) {
        return false;
    }
    // IInspectable (6 slots), then IGamepad: get_Vibration, put_Vibration, GetCurrentReading
    void **vtable = *reinterpret_cast<void ***>(pad.Get());
    return MH_CreateHook(vtable[8], reinterpret_cast<void *>(&HookReading), reinterpret_cast<void **>(&g_reading)) == MH_OK &&
           MH_EnableHook(vtable[8]) == MH_OK;
}

DWORD WINAPI GamepadThread(void *) {
    RoInitialize(RO_INIT_MULTITHREADED);
    // a pad may be plugged in later: look every few seconds until one can be hooked
    for (int i = 0; i < 2400 && !InPassthrough(); ++i) {
        if (TryHookGamepad()) {
            g_pad_hooked = true;
            Log("controller: the game's reading is gated while the sidebar is open");
            break;
        }
        Sleep(3000);
    }
    RoUninitialize();
    return 0;
}

} // namespace

bool InstallWindowHook(HWND hwnd) {
    if (g_game_proc || !hwnd) {
        return g_game_proc != nullptr;
    }
    g_hwnd = hwnd;
    g_nudge = RegisterWindowMessageW(L"ForzaMPOverlayV4Mouse");
    HookMouseApis();
    g_game_proc = reinterpret_cast<WNDPROC>(SetWindowLongPtrW(hwnd, GWLP_WNDPROC, reinterpret_cast<LONG_PTR>(&OverlayProc)));
    if (HMODULE xinput = LoadLibraryW(L"xinput1_4.dll")) {
        g_get_state = reinterpret_cast<GetStateExFn>(GetProcAddress(xinput, reinterpret_cast<LPCSTR>(100)));
    }
    Log("input: window subclassed; Xbox button %s", g_get_state ? "available" : "unavailable (xinput1_4 missing)");
    return g_game_proc != nullptr;
}

bool InstallGamepadHook() {
    HANDLE thread = CreateThread(nullptr, 0, GamepadThread, nullptr, 0, nullptr);
    if (thread) {
        CloseHandle(thread);
    }
    return thread != nullptr;
}

bool PadPresent() { return g_pad_seen.load(); }

void SetOverlayShortcut(const char *name) {
    static const struct { const char *name; int combo; } kNames[] = {
        {"lb_rb_hold", kComboBumpersHold}, {"guide_or_select_start", kComboGuideOrSelectStart}, {"guide", kComboGuide},
        {"select_start", kComboSelectStart}, {"select_hold", kComboSelectHold}, {"start_hold", kComboStartHold},
        {"l3_r3", kComboSticks}, {"lb_rb_start", kComboBumpersStart}, {"select_lb", kComboSelectLb}, {"select_rb", kComboSelectRb}};
    int combo = kComboBumpersHold; // an empty or newer name: the launcher's default
    for (const auto &n : kNames) {
        if (name && _stricmp(name, n.name) == 0) combo = n.combo;
    }
    if (g_combo.exchange(combo) != combo) Log("4.0 overlay: the shortcut is %s", name && *name ? name : "lb_rb_hold");
}

void PollController() {
    g_open_seen = SidebarOpen();
    g_toasts_seen = (InviteToastsOnScreen() || LobbyRequestsOnScreen()) && !SidebarOpen();
    g_requests_seen = LobbyRequestsOnScreen() && !SidebarOpen();
    SetInviteHold(g_key_hold.load());
    SetLobbyHolds(g_key_hold.load(), g_decline_key.load());
    if (g_trigger_toggle.exchange(false)) {
        ToggleSidebar();
        Log("guide: %s by the overlay shortcut", SidebarOpen() ? "opened" : "closed");
        g_hold_until_release = true;
        g_open_seen = SidebarOpen();
    }
    PollMouse();
    // the reading to navigate with: the game's own (WGI) once hooked, else ours (XInput)
    XState state{};
    bool any = false;
    if (g_get_state) {
        for (DWORD user = 0; user < 4 && !any; ++user) {
            any = g_get_state(user, &state) == ERROR_SUCCESS;
        }
    }
    const bool guide = any && (state.buttons & kGuide) && !(g_previous & kGuide);
    const UINT32 xw = !any ? 0u
        : ((state.buttons & kStart) ? kWMenu : 0u) | ((state.buttons & kBack) ? kWView : 0u) | ((state.buttons & kLB) ? kWLB : 0u) |
          ((state.buttons & kRB) ? kWRB : 0u) | ((state.buttons & 0x0040) ? kWLThumb : 0u) | ((state.buttons & kRThumb) ? kWRThumb : 0u);
    if (!g_pad_hooked.load() && ComboFires(xw, g_xinput_combo, std::chrono::steady_clock::now())) {
        ToggleSidebar();
        Log("guide: %s by holding LB + RB", SidebarOpen() ? "opened" : "closed");
        g_hold_until_release = true;
        g_open_seen = SidebarOpen();
        return;
    }
    if (g_pad_hooked.load()) {
        UINT32 w = 0;
        int lx = 0, ly = 0;
        for (size_t i = 0; i < 4; ++i) {
            w |= g_w_buttons[i].load();
            const int x = g_w_lx[i].load(), y = g_w_ly[i].load();
            if (std::abs(x) > std::abs(lx)) lx = x;
            if (std::abs(y) > std::abs(ly)) ly = y;
        }
        state.buttons = static_cast<WORD>((state.buttons & kGuide) | ((w & kWUp) ? kUp : 0) | ((w & kWDown) ? kDown : 0) |
                                          ((w & kWLeft) ? kLeft : 0) | ((w & kWRight) ? kRight : 0) | ((w & kWA) ? kA : 0) |
                                          ((w & kWB) ? kB : 0) | ((w & kWX) ? kX : 0) | ((w & kWY) ? kY : 0) |
                                          ((w & kWMenu) ? kStart : 0) | ((w & kWView) ? kBack : 0) |
                                          ((w & kWLB) ? kLB : 0) | ((w & kWRB) ? kRB : 0) | ((w & kWRThumb) ? kRThumb : 0));
        state.lx = static_cast<SHORT>(lx);
        state.ly = static_cast<SHORT>(ly);
        state.lt = state.rt = 0;
        any = true;
    }
    if (!any) {
        g_previous = 0;
        return;
    }
    g_pad_seen = true;
    SetInviteHold(g_key_hold.load() || (state.buttons & kY) != 0); // INVITE_UX: the toasts' hold (the guide closed)
    SetLobbyHolds(g_key_hold.load() || (state.buttons & kY) != 0, g_decline_key.load() || (state.buttons & kX) != 0); // OD-253
    const WORD pressed = state.buttons & static_cast<WORD>(~g_previous);
    g_previous = state.buttons;
    const bool idle = state.buttons == 0 && std::abs(state.lx) < 8000 && std::abs(state.ly) < 8000 && state.lt < 30 && state.rt < 30;
    if (idle) {
        g_hold_until_release = false;
    }
    if (guide && (SidebarOpen() || GuideOpens())) { // the Xbox button opens only when it is the chosen shortcut; it always closes
        ToggleSidebar();
        Log("guide: %s by the Xbox button", SidebarOpen() ? "opened" : "closed");
        g_hold_until_release = true;
        g_open_seen = SidebarOpen();
        return;
    }
    if (!SidebarOpen()) {
        g_held = Nav::None;
        return;
    }
    if (pressed & kA) Navigate(Nav::Accept);
    if (pressed & kX) Navigate(Nav::X);
    if (pressed & kY) Navigate(Nav::Y);
    if (pressed & kStart) Navigate(Nav::Menu);
    if (pressed & kLB) Navigate(Nav::TabLeft);
    if (pressed & kRB) Navigate(Nav::TabRight);
    if (pressed & kB) {
        Navigate(Nav::Back);
        g_hold_until_release = true; // the B that closed the guide never reaches the game
    }
    const auto now = std::chrono::steady_clock::now();
    const Nav dir = Direction(state);
    if (dir != g_held) {
        g_held = dir;
        if (dir != Nav::None) {
            Navigate(dir);
            g_next_repeat = now + std::chrono::milliseconds(380);
        }
    } else if (dir != Nav::None && now >= g_next_repeat) {
        Navigate(dir);
        g_next_repeat = now + std::chrono::milliseconds(110);
    }
}

} // namespace fi

namespace fi {
// 4.0's overlay page closed by itself (Back to Game, A or B on it, the launcher gone): the game reads an idle pad until every
// button is up, so the press that closed it never reaches the game.
void HoldPadUntilReleased() { g_hold_until_release = true; }
} // namespace fi

// The 4.0 overlay's tests only (the development host, FI_OVERLAY_DEV): a pad reading of `buttons`
// (GamepadButtons) as the game's own read returns it through the hook above (the LB + RB chord, the idle-pad gate, the merged
// reading the overlay navigates with), as if a pad were there; what the game reads back. 0xFFFFFFFF: not the development host.
extern "C" __declspec(dllexport) uint32_t fi_overlay_v4_dev_pad(uint32_t buttons) {
    using ABI::Windows::Gaming::Input::GamepadButtons;
    using ABI::Windows::Gaming::Input::GamepadReading;
    if (!fi::DevHost() || fi::InPassthrough()) return 0xFFFFFFFFu;
    static thread_local uint32_t t_buttons = 0;
    t_buttons = buttons;
    const fi::ReadingFn real = fi::g_reading;
    fi::g_reading = [](void *, GamepadReading *value) -> HRESULT {
        *value = GamepadReading{};
        value->Buttons = static_cast<GamepadButtons>(t_buttons);
        value->Timestamp = 1;
        return S_OK;
    };
    GamepadReading reading{};
    fi::HookReading(reinterpret_cast<void *>(static_cast<uintptr_t>(0x4F49)), &reading);
    fi::g_reading = real;
    fi::g_pad_hooked = true; // the render thread navigates with this reading, as with a hooked pad
    return static_cast<uint32_t>(reading.Buttons);
}
